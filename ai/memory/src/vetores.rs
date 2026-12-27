//! Os vetores dos itens e o índice sobre eles (T-849; ADR 0087, itens 7 a 9).
//!
//! O arquivo do índice é uma fila de registros de [`REGISTRO`] bytes: o número
//! do item (`u64`), o vetor e um resumo dos dois. O primeiro é o cabeçalho,
//! com [`MAGIC`] no lugar do número e o vetor de um texto fixo
//! ([`CANARIO`]): se o codificador de hoje não dá mais aquele vetor, os
//! outros também não servem. O registro `n` + 1 é o nó `n` do grafo; tudo
//! zero é lugar vago.
//!
//! O índice é derivado dos itens: o que estiver estragado é zerado e o item é
//! codificado de novo. Apagar um item zera o registro dele antes de qualquer
//! outra coisa.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use crate::hnsw::{DIM, EF_BUSCA, Grafo, Vetor, cosseno};
use crate::{Disco, Falha};

/// Bytes de um registro.
pub const REGISTRO: usize = 8 + DIM + 8;
/// Registros lidos de cada vez.
const LOTE: usize = 160;
const MAGIC: u64 = u64::from_le_bytes(*b"OVEC0001");
/// O texto cujo vetor identifica o codificador.
pub const CANARIO: &str = "O galpão guarda telhas de zinco e bobinas de aço.";
/// Abaixo disto, o vetor do canário é de outro codificador.
const MESMO_CODIFICADOR: i32 = 980;
/// Menor cosseno, em milésimos, para um item ser achado pelo significado, e
/// quanto ele pode ficar atrás do melhor. Saem das frases de referência do
/// Granite Embedding (`ai/oie/testdata/granite-embedding-97m.txt`), em que o
/// documento certo fica de 0,80 a 0,85 e o resto começa em 0,64.
const PISO: i32 = 760;
const MARGEM: i32 = 40;
/// Vizinhos pedidos ao grafo.
const VIZINHOS: usize = 16;

/// O registro de `id` e `v`.
fn registro(id: u64, v: &Vetor) -> [u8; REGISTRO] {
    let mut r = [0; REGISTRO];
    r[..8].copy_from_slice(&id.to_le_bytes());
    for (d, x) in r[8..8 + DIM].iter_mut().zip(v) {
        *d = x.to_le_bytes()[0];
    }
    let resumo = optcrypt::blake3::hash(&r[..8 + DIM]);
    r[8 + DIM..].copy_from_slice(&resumo[..8]);
    r
}

/// O número e o vetor de um registro inteiro.
fn le(r: &[u8]) -> Option<(u64, Vetor)> {
    let id = u64::from_le_bytes(*r.first_chunk()?);
    let mut v = [0; DIM];
    for (d, &b) in v.iter_mut().zip(r.get(8..8 + DIM)?) {
        *d = i8::from_le_bytes([b]);
    }
    (r == registro(id, &v)).then_some((id, v))
}

fn posicao(n: u16) -> usize {
    (usize::from(n) + 1) * REGISTRO
}

/// O índice de significado.
#[derive(Default)]
pub struct Indice {
    grafo: Grafo,
    /// O nó de cada item codificado.
    nos: BTreeMap<u64, u16>,
    /// O vetor do canário gravado no cabeçalho.
    canario: Option<Box<Vetor>>,
    /// O codificador de agora é o do cabeçalho: os vetores servem.
    conferido: bool,
    /// Nós lidos do arquivo que ainda não entraram no grafo.
    soltos: Vec<u16>,
}

impl Indice {
    /// Lê o arquivo, ficando com os vetores dos itens de `existe` e zerando o
    /// resto. Um arquivo que não se lê ou sem cabeçalho é apagado.
    ///
    /// # Errors
    /// [`Falha`] do disco, se nem apagar foi possível.
    pub fn carrega<D: Disco>(disco: &mut D, existe: impl Fn(u64) -> bool) -> Result<Self, Falha> {
        let mut indice = Self::default();
        match indice.le_arquivo(disco, existe) {
            Ok(true) => Ok(indice),
            Ok(false) | Err(Falha::Io) => {
                disco.apaga_indice()?;
                Ok(Self::default())
            }
            Err(f) => Err(f),
        }
    }

    /// `false`: o arquivo existe e o cabeçalho não presta.
    fn le_arquivo<D: Disco>(
        &mut self,
        disco: &mut D,
        existe: impl Fn(u64) -> bool,
    ) -> Result<bool, Falha> {
        let cabeca = disco.le_indice(0, REGISTRO)?;
        if cabeca.is_empty() {
            return Ok(true);
        }
        let Some((MAGIC, canario)) = le(&cabeca) else {
            return Ok(false);
        };
        self.canario = Some(Box::new(canario));
        let mut n = 0u16;
        while usize::from(n) < crate::MAX_ITENS {
            let lote = disco.le_indice(posicao(n), LOTE * REGISTRO)?;
            if lote.is_empty() {
                break;
            }
            for r in lote.chunks(REGISTRO) {
                match le(r).filter(|(id, _)| existe(*id) && !self.nos.contains_key(id)) {
                    Some((id, v)) if usize::from(n) < crate::MAX_ITENS => {
                        self.grafo.poe(n, id, &v);
                        self.nos.insert(id, n);
                    }
                    _ if r.iter().all(|&b| b == 0) => {}
                    _ => disco.grava_indice(posicao(n), &[0; REGISTRO][..r.len()])?,
                }
                n = n.saturating_add(1);
            }
        }
        Ok(true)
    }

    /// Confere o codificador pelo vetor do [`CANARIO`]. Se mudou, ou não havia
    /// índice, começa um novo.
    ///
    /// # Errors
    /// [`Falha`] do disco.
    pub fn confere<D: Disco>(&mut self, disco: &mut D, canario: &Vetor) -> Result<(), Falha> {
        if self.conferido {
            return Ok(());
        }
        if self
            .canario
            .as_ref()
            .is_some_and(|c| cosseno(c, canario) >= MESMO_CODIFICADOR)
        {
            self.soltos = self.nos.values().copied().collect();
        } else {
            disco.apaga_indice()?;
            *self = Self::default();
            disco.grava_indice(0, &registro(MAGIC, canario))?;
            self.canario = Some(Box::new(*canario));
        }
        self.conferido = true;
        Ok(())
    }

    /// Os vetores já podem ser comparados com o de uma consulta.
    #[must_use]
    pub fn conferido(&self) -> bool {
        self.conferido
    }

    /// Liga ao grafo um dos vetores lidos; `false` se não há o que ligar.
    pub fn liga_um(&mut self) -> bool {
        let Some(n) = self.soltos.pop() else {
            return false;
        };
        self.grafo.liga(n);
        true
    }

    /// O item já tem vetor?
    #[must_use]
    pub fn tem(&self, id: u64) -> bool {
        self.nos.contains_key(&id)
    }

    /// Guarda o vetor do item. Se o disco não aceita, o vetor vale até o
    /// processo acabar.
    pub fn poe<D: Disco>(&mut self, disco: &mut D, id: u64, v: &Vetor) {
        if !self.conferido || self.tem(id) {
            return;
        }
        let n = self.grafo.vago();
        if usize::from(n) >= crate::MAX_ITENS {
            return;
        }
        let _ = disco.grava_indice(posicao(n), &registro(id, v));
        self.grafo.poe(n, id, v);
        self.grafo.liga(n);
        self.nos.insert(id, n);
    }

    /// Tira o vetor do item, do disco e do grafo.
    ///
    /// # Errors
    /// [`Falha`] se o registro não foi zerado nem o arquivo apagado.
    pub fn tira<D: Disco>(&mut self, disco: &mut D, id: u64) -> Result<(), Falha> {
        let Some(&n) = self.nos.get(&id) else {
            return Ok(());
        };
        if disco.grava_indice(posicao(n), &[0; REGISTRO]).is_err() {
            // Sem como zerar um registro, sai o arquivo: ele se refaz.
            disco.apaga_indice()?;
            *self = Self::default();
            return Ok(());
        }
        self.nos.remove(&id);
        self.soltos.retain(|&s| s != n);
        self.grafo.tira(n);
        Ok(())
    }

    /// Os itens parecidos com a consulta, do mais para o menos parecido.
    #[must_use]
    pub fn parecidos(&self, q: &Vetor) -> Vec<u64> {
        if !self.conferido {
            return Vec::new();
        }
        let mut achados: Vec<(i32, u64)> = self
            .grafo
            .busca(q, VIZINHOS, EF_BUSCA)
            .into_iter()
            .filter_map(|(_, n)| self.grafo.get(n))
            .map(|(id, v)| (cosseno(q, v), id))
            .collect();
        achados.sort_unstable_by(|a, b| b.cmp(a));
        let corte = achados.first().map_or(0, |a| a.0 - MARGEM).max(PISO);
        achados
            .into_iter()
            .take_while(|a| a.0 >= corte)
            .map(|a| a.1)
            .collect()
    }
}
