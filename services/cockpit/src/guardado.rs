//! O que o `cockpit` guarda em `/data/cockpit` para voltar depois de reiniciar
//! (T-919): a redução de movimento, os atalhos do usuário e os painéis fixados.
//! A lista de desfazer não vem aqui: é do `ai-exec` (ADR 0083), que não cai com
//! o `cockpit`.
//!
//! O arquivo é lido como dado de fora: o que não confere é largado.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::atalhos::{MAX_ATALHOS, MAX_FIXADOS};
use crate::fontes::Fonte;
use crate::modo::{Cockpit, MAX_DIGITADO, MAX_SPECS};

/// Maior spec guardada (o teto do `Hud@1`; ADR 0077, item 3).
pub const MAX_SPEC: usize = 64 * 1024;
/// Todos os `instantaneo` guardados; o que passa disso volta sem os dados.
pub const MAX_DADOS: usize = 128 * 1024;
/// Maior arquivo: as specs, os dados e a folga dos nomes.
pub const MAX_ARQUIVO: usize = MAX_FIXADOS * MAX_SPEC + MAX_DADOS + 16 * 1024;
const MAGICA: &[u8; 5] = b"OCKP\x01";
/// O BLAKE3 no fim, que acusa uma gravação pela metade.
const SOMA: usize = 32;

/// Um painel como o `Hud@1` o entregou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Painel {
    /// O `id` com que está fixado.
    pub id: String,
    /// A HUD Spec, sem mudança.
    pub spec: Vec<u8>,
    /// Os `instantaneo` citados: o nome e o token.
    pub dados: Vec<(String, Vec<u8>)>,
    /// Muda a cada entrega da spec; não vai para o arquivo.
    pub versao: u32,
}

/// O conteúdo do arquivo.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Guardado {
    /// A redução de movimento.
    pub reduzido: bool,
    /// Os pedidos que o usuário fixou como atalho.
    pub atalhos: Vec<String>,
    /// Na ordem em que foram fixados.
    pub paineis: Vec<Painel>,
}

fn texto(saida: &mut Vec<u8>, b: &[u8]) {
    saida.extend_from_slice(&u32::try_from(b.len()).unwrap_or(0).to_le_bytes());
    saida.extend_from_slice(b);
}

/// O arquivo da `geracao`: a maior que confere é a que vale.
#[must_use]
pub fn codificar(geracao: u64, g: &Guardado) -> Vec<u8> {
    let mut s = MAGICA.to_vec();
    s.extend_from_slice(&geracao.to_le_bytes());
    s.push(u8::from(g.reduzido));
    s.push(u8::try_from(g.atalhos.len().min(MAX_ATALHOS)).unwrap_or(0));
    for a in g.atalhos.iter().take(MAX_ATALHOS) {
        texto(&mut s, a.as_bytes());
    }
    s.push(u8::try_from(g.paineis.len().min(MAX_FIXADOS)).unwrap_or(0));
    let mut resta = MAX_DADOS;
    for p in g.paineis.iter().take(MAX_FIXADOS) {
        texto(&mut s, p.id.as_bytes());
        texto(&mut s, &p.spec);
        let cabem: Vec<_> = p
            .dados
            .iter()
            .take(ohud::MAX_SOURCES)
            .filter(|(_, d)| {
                let cabe = d.len() <= resta;
                if cabe {
                    resta -= d.len();
                }
                cabe
            })
            .collect();
        s.push(u8::try_from(cabem.len()).unwrap_or(0));
        for (nome, dados) in cabem {
            texto(&mut s, nome.as_bytes());
            texto(&mut s, dados);
        }
    }
    let soma = optcrypt::blake3::hash(&s);
    s.extend_from_slice(&soma);
    s
}

struct Leitor<'a>(&'a [u8]);

impl<'a> Leitor<'a> {
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }

    fn byte(&mut self) -> Option<u8> {
        self.bytes(1).map(|b| b[0])
    }

    fn texto(&mut self, max: usize) -> Option<&'a [u8]> {
        let n = u32::from_le_bytes(self.bytes(4)?.try_into().ok()?);
        let n = usize::try_from(n).ok().filter(|&n| n <= max)?;
        self.bytes(n)
    }

    fn string(&mut self, max: usize) -> Option<String> {
        String::from_utf8(self.texto(max)?.to_vec()).ok()
    }
}

/// A geração e o conteúdo, ou `None` se o arquivo não confere.
#[must_use]
pub fn decodificar(arquivo: &[u8]) -> Option<(u64, Guardado)> {
    let (corpo, soma) = arquivo.split_at_checked(arquivo.len().checked_sub(SOMA)?)?;
    if optcrypt::blake3::hash(corpo).as_slice() != soma {
        return None;
    }
    let mut l = Leitor(corpo);
    if l.bytes(MAGICA.len())? != MAGICA {
        return None;
    }
    let geracao = u64::from_le_bytes(l.bytes(8)?.try_into().ok()?);
    let mut g = Guardado {
        reduzido: l.byte()? != 0,
        ..Guardado::default()
    };
    for _ in 0..l.byte()?.min(u8::try_from(MAX_ATALHOS).ok()?) {
        g.atalhos.push(l.string(MAX_DIGITADO * 4)?);
    }
    for _ in 0..l.byte()?.min(u8::try_from(MAX_FIXADOS).ok()?) {
        let mut p = Painel {
            id: l.string(MAX_SPEC)?,
            spec: l.texto(MAX_SPEC)?.to_vec(),
            dados: Vec::new(),
            versao: 0,
        };
        for _ in 0..l.byte()? {
            let nome = l.string(MAX_SPEC)?;
            p.dados.push((nome, l.texto(MAX_DADOS)?.to_vec()));
        }
        g.paineis.push(p);
    }
    l.0.is_empty().then_some((geracao, g))
}

impl Cockpit {
    /// Junta o que foi guardado ao que já há: o que o usuário fez antes de o
    /// volume abrir vale mais. Devolve os painéis que voltaram, com o `id` que
    /// ganharam.
    pub fn repor(&mut self, geracao: u64, g: Guardado) -> Vec<Painel> {
        if !self.movimento.escolhido {
            self.movimento.reduzido = g.reduzido;
        }
        let mut atalhos: Vec<String> = g.atalhos;
        atalhos.retain(|a| !a.is_empty() && !self.atalhos.contains(a));
        atalhos.append(&mut self.atalhos);
        let sobra = atalhos.len().saturating_sub(MAX_ATALHOS);
        self.atalhos = atalhos.split_off(sobra);

        let mut voltaram = Vec::new();
        for mut p in g.paineis {
            let Ok(mut spec) = ohud::validate(&p.spec) else {
                continue;
            };
            // Os `tarefa-N` recomeçam quando a máquina reinicia: com o mesmo
            // `id`, um pedido novo trocaria o painel guardado.
            if p.id.starts_with("tarefa-") {
                p.id = format!("g{geracao}-{}", p.id);
            }
            if !Cockpit::pode_fixar(&p.id)
                || self.fixados.len() >= MAX_FIXADOS
                || self.specs.iter().any(|s| s.id == p.id)
            {
                continue;
            }
            spec.id.clone_from(&p.id);
            crate::paineis::aparar(&mut spec);
            for (nome, token) in &p.dados {
                if spec.sources().contains(nome)
                    && let Ok(dados) = ohud::token::decode(token)
                {
                    self.fontes.push(Fonte {
                        spec: p.id.clone(),
                        nome: nome.clone(),
                        fluxo: false,
                        dados: Some(dados),
                    });
                }
            }
            // Atrás das que já estão vivas: a da tela não muda.
            self.specs.insert(voltaram.len(), spec);
            self.fixados.insert(voltaram.len(), p.id.clone());
            voltaram.push(p);
        }
        while self.specs.len() > MAX_SPECS {
            let Some(i) = self.specs.iter().position(|s| !self.fixado(&s.id)) else {
                break;
            };
            let id = self.specs.remove(i).id;
            self.fontes.retain(|f| f.spec != id);
        }
        voltaram
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = r#"{"hud":1,"id":"tarefa-3","titulo":"Prazos","layout":"coluna","paineis":[{"tipo":"text","texto":"ok"}]}"#;

    fn exemplo() -> Guardado {
        Guardado {
            reduzido: true,
            atalhos: alloc::vec![String::from("que horas são")],
            paineis: alloc::vec![Painel {
                id: String::from("tarefa-3"),
                spec: SPEC.as_bytes().to_vec(),
                dados: Vec::new(),
                versao: 0,
            }],
        }
    }

    #[test]
    fn volta_o_que_foi_guardado_e_o_corrompido_nao() {
        let g = exemplo();
        let arquivo = codificar(7, &g);
        assert_eq!(decodificar(&arquivo), Some((7, g)));
        for i in [0, 5, 14, arquivo.len() - 1] {
            let mut ruim = arquivo.clone();
            ruim[i] ^= 1;
            assert_eq!(decodificar(&ruim), None, "byte {i}");
        }
        for n in [0, 31, 40, arquivo.len() - 1] {
            assert_eq!(decodificar(&arquivo[..n]), None, "{n} bytes");
        }
    }

    #[test]
    fn repor_junta_ao_que_o_usuario_fez_antes_do_volume_abrir() {
        let mut c = Cockpit::default();
        c.atalhos.push(String::from("liste meus arquivos"));
        let voltaram = c.repor(7, exemplo());
        assert!(c.movimento.reduzido);
        assert_eq!(c.atalhos, ["que horas são", "liste meus arquivos"]);
        assert_eq!(c.fixados, ["g7-tarefa-3"]);
        assert_eq!(c.specs[0].id, "g7-tarefa-3");
        assert_eq!(voltaram.len(), 1);

        let mut c = Cockpit::default();
        c.movimento.escolhido = true;
        c.repor(7, exemplo());
        assert!(!c.movimento.reduzido);
    }
}
