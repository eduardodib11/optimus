//! O índice HNSW dos vetores dos itens (ADR 0087, item 8), só em inteiros: a
//! semelhança é o produto escalar de vetores em 8 bits.
//!
//! Cada nó mora num número fixo, o mesmo do registro dele no arquivo
//! ([`crate::vetores`]). Um nó pode estar guardado sem estar ligado ao grafo,
//! para a abertura não ligar milhares de uma vez.

use alloc::boxed::Box;
use alloc::collections::BinaryHeap;
use alloc::vec::Vec;
use core::cmp::Reverse;

/// Valores de um vetor do `Embed@1`.
pub const DIM: usize = 384;
/// Um vetor em 8 bits.
pub type Vetor = [i8; DIM];

/// Vizinhos de um nó nas camadas de cima e na de baixo.
const M: usize = 12;
const M0: usize = 24;
/// Candidatos examinados ao ligar um nó.
const EF_LIGAR: usize = 64;
/// Candidatos examinados numa busca.
pub const EF_BUSCA: usize = 128;
/// Camada mais alta.
const TETO: usize = 3;

/// O produto escalar.
#[must_use]
pub fn produto(a: &Vetor, b: &Vetor) -> i32 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| i32::from(x) * i32::from(y))
        .sum()
}

/// O cosseno em milésimos; 0 se um dos dois é nulo.
#[must_use]
pub fn cosseno(a: &Vetor, b: &Vetor) -> i32 {
    let normas = i64::from(produto(a, a)) * i64::from(produto(b, b));
    match normas.unsigned_abs().isqrt() {
        0 => 0,
        r => i32::try_from(i64::from(produto(a, b)) * 1000 / r.cast_signed()).unwrap_or(0),
    }
}

struct No {
    id: u64,
    v: Box<Vetor>,
    /// Os vizinhos em cada camada; vazio: ainda fora do grafo.
    viz: Vec<Vec<u16>>,
}

/// A camada de um nó, tirada do identificador: 1 em 16 sobe cada vez.
fn camada(id: u64) -> usize {
    let h = id.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    ((h >> 32).trailing_zeros() as usize / 4).min(TETO)
}

/// O grafo.
#[derive(Default)]
pub struct Grafo {
    nos: Vec<Option<No>>,
    entrada: Option<u16>,
}

impl Grafo {
    fn no(&self, n: u16) -> Option<&No> {
        self.nos.get(usize::from(n))?.as_ref()
    }

    fn no_mut(&mut self, n: u16) -> Option<&mut No> {
        self.nos.get_mut(usize::from(n))?.as_mut()
    }

    /// O identificador e o vetor do nó `n`.
    #[must_use]
    pub fn get(&self, n: u16) -> Option<(u64, &Vetor)> {
        self.no(n).map(|no| (no.id, &*no.v))
    }

    /// Guarda o vetor no número `n`, que está vago, sem ligá-lo.
    pub fn poe(&mut self, n: u16, id: u64, v: &Vetor) {
        let i = usize::from(n);
        if i >= self.nos.len() {
            self.nos.resize_with(i + 1, || None);
        }
        self.nos[i] = Some(No {
            id,
            v: Box::new(*v),
            viz: Vec::new(),
        });
    }

    /// O primeiro número vago.
    #[must_use]
    pub fn vago(&self) -> u16 {
        let i = self.nos.iter().position(Option::is_none);
        u16::try_from(i.unwrap_or(self.nos.len())).unwrap_or(u16::MAX)
    }

    fn sim(&self, q: &Vetor, n: u16) -> i32 {
        self.no(n).map_or(i32::MIN, |no| produto(q, &no.v))
    }

    /// Os até `ef` nós mais parecidos com `q` na camada `c`, partindo de
    /// `de`, do mais para o menos parecido.
    fn na_camada(&self, q: &Vetor, de: &[u16], ef: usize, c: usize) -> Vec<(i32, u16)> {
        let mut visto = alloc::vec![false; self.nos.len()];
        let mut abertos = BinaryHeap::new();
        let mut achados = BinaryHeap::new();
        for &n in de {
            visto[usize::from(n)] = true;
            let s = self.sim(q, n);
            abertos.push((s, n));
            achados.push(Reverse((s, n)));
        }
        while let Some((s, n)) = abertos.pop() {
            let pior = achados
                .peek()
                .map_or(i32::MIN, |r: &Reverse<(i32, u16)>| r.0.0);
            if achados.len() >= ef && s < pior {
                break;
            }
            let Some(viz) = self.no(n).and_then(|no| no.viz.get(c)) else {
                continue;
            };
            for &v in viz {
                if core::mem::replace(&mut visto[usize::from(v)], true) {
                    continue;
                }
                let s = self.sim(q, v);
                let pior = achados.peek().map_or(i32::MIN, |r| r.0.0);
                if achados.len() < ef || s > pior {
                    abertos.push((s, v));
                    achados.push(Reverse((s, v)));
                    if achados.len() > ef {
                        achados.pop();
                    }
                }
            }
        }
        achados.into_sorted_vec().into_iter().map(|r| r.0).collect()
    }

    /// Escolhe até `max` vizinhos entre `cand` (do mais para o menos
    /// parecido), preferindo os que não se parecem mais com um já escolhido
    /// que com o nó: assim o grafo não se fecha em grupos. O que sobra de
    /// lugar vai para os descartados.
    fn escolhe(&self, cand: &[(i32, u16)], max: usize) -> Vec<u16> {
        let mut fica: Vec<u16> = Vec::new();
        let mut fora = Vec::new();
        for &(s, n) in cand {
            if fica.len() == max {
                break;
            }
            let Some(no) = self.no(n) else { continue };
            if fica.iter().all(|&f| self.sim(&no.v, f) < s) {
                fica.push(n);
            } else {
                fora.push(n);
            }
        }
        let resta = max - fica.len();
        fica.extend(fora.into_iter().take(resta));
        fica
    }

    /// Os candidatos `ns` ordenados pela semelhança com o nó `de`.
    fn ordena(&self, de: u16, ns: &[u16]) -> Vec<(i32, u16)> {
        let Some(no) = self.no(de) else {
            return Vec::new();
        };
        let mut c: Vec<(i32, u16)> = ns.iter().map(|&n| (self.sim(&no.v, n), n)).collect();
        c.sort_unstable_by(|a, b| b.cmp(a));
        c
    }

    /// Liga o nó `n`, guardado e ainda solto, ao grafo.
    pub fn liga(&mut self, n: u16) {
        let Some(no) = self.no(n).filter(|no| no.viz.is_empty()) else {
            return;
        };
        let (topo_no, q) = (camada(no.id), *no.v);
        let viz = alloc::vec![Vec::new(); topo_no + 1];
        let Some(entrada) = self.entrada else {
            if let Some(no) = self.no_mut(n) {
                no.viz = viz;
            }
            self.entrada = Some(n);
            return;
        };
        let topo = self
            .no(entrada)
            .map_or(0, |e| e.viz.len().saturating_sub(1));
        let mut de = alloc::vec![entrada];
        for c in (topo_no + 1..=topo).rev() {
            if let Some(&(_, m)) = self.na_camada(&q, &de, 1, c).first() {
                de = alloc::vec![m];
            }
        }
        let mut meus = viz;
        for c in (0..=topo_no.min(topo)).rev() {
            let achados = self.na_camada(&q, &de, EF_LIGAR, c);
            meus[c] = self.escolhe(&achados, M);
            de = achados.iter().map(|a| a.1).collect();
        }
        if let Some(no) = self.no_mut(n) {
            no.viz.clone_from(&meus);
        }
        // A volta de cada ligação, podando quem passar do máximo.
        for (c, lista) in meus.iter().enumerate() {
            let max = if c == 0 { M0 } else { M };
            for &v in lista {
                let Some(dele) = self.no_mut(v).and_then(|no| no.viz.get_mut(c)) else {
                    continue;
                };
                dele.push(n);
                if dele.len() > max {
                    let todos = dele.clone();
                    let novos = self.escolhe(&self.ordena(v, &todos), max);
                    if let Some(dele) = self.no_mut(v).and_then(|no| no.viz.get_mut(c)) {
                        *dele = novos;
                    }
                }
            }
        }
        if topo_no > topo {
            self.entrada = Some(n);
        }
    }

    /// Tira o nó `n`; quem apontava para ele escolhe de novo entre os que
    /// tinha e os vizinhos de quem saiu.
    pub fn tira(&mut self, n: u16) {
        let Some(saiu) = self.nos.get_mut(usize::from(n)).and_then(Option::take) else {
            return;
        };
        for i in 0..self.nos.len() {
            let Ok(o) = u16::try_from(i) else { break };
            let camadas = self.no(o).map_or(0, |no| no.viz.len());
            for c in 0..camadas {
                let Some(lista) = self.no_mut(o).and_then(|no| no.viz.get_mut(c)) else {
                    continue;
                };
                if !lista.contains(&n) {
                    continue;
                }
                let mut cand = lista.clone();
                cand.extend(saiu.viz.get(c).into_iter().flatten());
                cand.sort_unstable();
                cand.dedup();
                cand.retain(|&v| v != n && v != o);
                let max = if c == 0 { M0 } else { M };
                let novos = self.escolhe(&self.ordena(o, &cand), max);
                if let Some(lista) = self.no_mut(o).and_then(|no| no.viz.get_mut(c)) {
                    *lista = novos;
                }
            }
        }
        if self.entrada == Some(n) {
            let ligados = self.nos.iter().enumerate().filter_map(|(i, no)| {
                let camadas = no.as_ref()?.viz.len();
                (camadas > 0).then_some((camadas, i))
            });
            self.entrada = ligados.max().and_then(|(_, i)| u16::try_from(i).ok());
        }
    }

    /// Os até `k` nós ligados mais parecidos com `q`, do mais para o menos
    /// parecido, examinando `ef` candidatos.
    #[must_use]
    pub fn busca(&self, q: &Vetor, k: usize, ef: usize) -> Vec<(i32, u16)> {
        let Some(entrada) = self.entrada else {
            return Vec::new();
        };
        let topo = self
            .no(entrada)
            .map_or(0, |e| e.viz.len().saturating_sub(1));
        let mut de = alloc::vec![entrada];
        for c in (1..=topo).rev() {
            if let Some(&(_, m)) = self.na_camada(q, &de, 1, c).first() {
                de = alloc::vec![m];
            }
        }
        let mut achados = self.na_camada(q, &de, ef.max(k), 0);
        achados.truncate(k);
        achados
    }
}

#[cfg(test)]
mod tests {
    //! O gate da T-849: o que o grafo acha contra a busca exata, sobre vetores
    //! agrupados como os de textos, com um valor alto igual em todos (como a
    //! dimensão 351 do Granite Embedding).

    extern crate std;

    use alloc::vec::Vec;

    use super::*;

    const ITENS: u16 = 4096;
    const CONSULTAS: usize = 200;
    const K: usize = 10;
    /// Menor fração dos dez mais parecidos que o grafo tem de achar.
    const GATE: usize = 95;

    struct Sorteio(u64);

    impl Sorteio {
        fn prox(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        /// Entre `-max` e `max`.
        fn valor(&mut self, max: i32) -> i32 {
            i32::try_from(self.prox() % u64::try_from(2 * max + 1).unwrap()).unwrap() - max
        }

        /// Um vetor do assunto de `centro`, com norma perto de 160.
        #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
        fn vetor(&mut self, centro: &[i32; DIM]) -> Vetor {
            let mut x: Vec<f64> = centro
                .iter()
                .map(|&c| f64::from(c + self.valor(60)))
                .collect();
            x[351] = -700.0;
            let norma = x.iter().map(|v| v * v).sum::<f64>().sqrt();
            let mut v = [0; DIM];
            for (d, x) in v.iter_mut().zip(x) {
                *d = (x * 160.0 / norma).clamp(-127.0, 127.0) as i8;
            }
            v
        }
    }

    /// A fração, em por cento, dos `K` exatos que o grafo acha.
    fn recall(grafo: &Grafo, consultas: &[Vetor]) -> usize {
        let mut achou = 0;
        for q in consultas {
            let mut todos: Vec<(i32, u16)> = (0..ITENS * 2)
                .filter_map(|n| grafo.get(n).map(|(_, v)| (produto(q, v), n)))
                .collect();
            todos.sort_unstable_by(|a, b| b.cmp(a));
            // Empates com o décimo contam como certos.
            let corte = todos[K - 1].0;
            let meus = grafo.busca(q, K, EF_BUSCA);
            achou += meus.iter().filter(|a| a.0 >= corte).count();
        }
        achou * 100 / (consultas.len() * K)
    }

    #[test]
    fn o_grafo_acha_quase_o_mesmo_que_a_busca_exata() {
        let mut s = Sorteio(0x2545_F491_4F6C_DD1D);
        // Uns 8 itens por assunto: os dez mais parecidos cruzam assuntos.
        let centros: Vec<[i32; DIM]> = (0..512)
            .map(|_| core::array::from_fn(|_| s.valor(40)))
            .collect();
        let um = |s: &mut Sorteio| {
            let c = usize::try_from(s.prox() % 512).unwrap();
            s.vetor(&centros[c])
        };
        let mut grafo = Grafo::default();
        for n in 0..ITENS {
            let v = um(&mut s);
            grafo.poe(n, u64::from(n) + 1, &v);
            grafo.liga(n);
        }
        let consultas: Vec<Vetor> = (0..CONSULTAS).map(|_| um(&mut s)).collect();
        let cheio = recall(&grafo, &consultas);
        // Metade sai, como na episódica que vence, e outros entram.
        for n in (0..ITENS).step_by(2) {
            grafo.tira(n);
        }
        let podado = recall(&grafo, &consultas);
        for i in 0..ITENS / 2 {
            let n = grafo.vago();
            let v = um(&mut s);
            grafo.poe(n, u64::from(ITENS + i) + 1, &v);
            grafo.liga(n);
        }
        let refeito = recall(&grafo, &consultas);
        std::println!("recall@10: cheio {cheio}%, sem metade {podado}%, reposto {refeito}%");
        for r in [cheio, podado, refeito] {
            assert!(r >= GATE, "{r}% < {GATE}%");
        }
    }

    #[test]
    fn cosseno_e_grafo_vazio() {
        let mut a = [0; DIM];
        a[0] = 100;
        assert_eq!(cosseno(&a, &a), 1000);
        assert_eq!(cosseno(&a, &[0; DIM]), 0);
        let mut g = Grafo::default();
        assert!(g.busca(&a, 3, 8).is_empty());
        g.poe(0, 1, &a);
        g.liga(0);
        assert_eq!(g.busca(&a, 3, 8), [(10_000, 0)]);
        g.tira(0);
        assert!(g.busca(&a, 3, 8).is_empty());
        assert_eq!(g.vago(), 0);
    }
}
