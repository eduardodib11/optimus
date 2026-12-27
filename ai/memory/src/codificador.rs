//! O `optimus.ai.Embed@1` visto pelo `ai-memory` (ADR 0087, item 7). Sem ele,
//! ou com ele devagar ou em erro, a busca segue só por palavras.
//!
//! O codificador só é procurado depois da primeira busca: a primeira chamada
//! faz o `modeld` carregar os modelos, o que não é para o boot.

use ai_memory::hnsw::{DIM, Vetor};
use oai::cliente::{AiError, EmbedCliente};
use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::svc::{Session, SvcError};
use ostd::vm::{Mapping, SELF};

use crate::{apaga, hash};

/// Onde o texto é escrito para o `oie` ler.
const TEXTO_VA: u64 = 0x32_0000_0000;
/// O maior texto de um item (ADR 0087, item 2).
const TEXTO: u64 = 4096;
/// Quanto a consulta de quem está esperando pode levar, e quanto o trabalho
/// de fundo, que segura o serviço enquanto dura.
pub const CONSULTA_NS: u64 = 2_000_000_000;
pub const FUNDO_NS: u64 = 5_000_000_000;
const LIGA_NS: u64 = 200_000_000;
/// Depois de uma falha, a próxima tentativa espera o dobro da anterior.
const PAUSA_NS: u64 = 10_000_000_000;
const PAUSA_MAX_NS: u64 = 600_000_000_000;

/// Por que não veio um vetor.
pub enum SemVetor {
    /// O codificador não aceita este texto.
    Texto,
    /// Agora não há codificador.
    Codificador,
}

pub struct Codificador {
    quota: Handle,
    /// A região do texto, criada no primeiro uso.
    regiao: Option<(Handle, Mapping)>,
    ep: Option<Handle>,
    /// Já houve uma busca.
    pub querido: bool,
    ate: u64,
    pausa: u64,
}

impl Codificador {
    pub const fn novo(quota: Handle) -> Self {
        Self {
            quota,
            regiao: None,
            ep: None,
            querido: false,
            ate: 0,
            pausa: 0,
        }
    }

    /// Vale a pena tentar agora?
    pub fn pode(&self) -> bool {
        ostd::time::now_ns() >= self.ate
    }

    /// Adia a próxima tentativa.
    pub fn falhou(&mut self) -> SemVetor {
        self.pausa = (self.pausa * 2).clamp(PAUSA_NS, PAUSA_MAX_NS);
        self.ate = ostd::time::now_ns().saturating_add(self.pausa);
        SemVetor::Codificador
    }

    fn liga(&mut self, s: &mut Session) -> Option<Handle> {
        if self.ep.is_none() {
            let until = ostd::time::now_ns().saturating_add(LIGA_NS);
            match s.connect_svc_until(hash(b"optimus.ai.Embed@1"), 0, until) {
                Ok(Ok(ep)) => self.ep = Some(ep),
                // A imagem não tem codificador: não adianta voltar.
                Ok(Err(SvcError::NotInManifest)) => self.ate = u64::MAX,
                _ => {}
            }
        }
        self.ep
    }

    fn regiao(&mut self) -> Option<&mut (Handle, Mapping)> {
        if self.regiao.is_none() {
            let obj = ostd::cap::create(self.quota, ObjectType::MemoryObject, TEXTO).ok()?;
            let mapa = Mapping::new(SELF, obj, TEXTO_VA, TEXTO, ostd::kabi::vm::WRITE).ok()?;
            self.regiao = Some((obj, mapa));
        }
        self.regiao.as_mut()
    }

    /// O vetor de `texto`, esperando até `espera` ns.
    pub fn vetor(&mut self, s: &mut Session, texto: &str, espera: u64) -> Result<Vetor, SemVetor> {
        let Some(ep) = self.liga(s) else {
            return Err(if self.ate == u64::MAX {
                SemVetor::Codificador
            } else {
                self.falhou()
            });
        };
        let len = u32::try_from(texto.len()).map_err(|_| SemVetor::Texto)?;
        let envio = self.regiao().and_then(|(obj, mapa)| {
            let destino = mapa.bytes_mut()?.get_mut(..texto.len())?;
            destino.copy_from_slice(texto.as_bytes());
            ostd::cap::mint(*obj, Rights::MAP | Rights::READ, 0, None).ok()
        });
        let Some(envio) = envio else {
            return Err(self.falhou());
        };
        let prazo = ostd::time::now_ns().saturating_add(espera);
        let r = EmbedCliente { ep, prazo }.embed(&mut s.buffer, envio, len);
        let _ = ostd::cap::delete(envio);
        match r {
            Ok(Ok(bytes)) => {
                let Ok(bytes) = <[u8; DIM]>::try_from(bytes.as_slice()) else {
                    return Err(self.falhou());
                };
                self.pausa = 0;
                Ok(bytes.map(|b| i8::from_le_bytes([b])))
            }
            Ok(Err(AiError::Limit | AiError::BadRequest)) => Err(SemVetor::Texto),
            Ok(Err(_)) => Err(self.falhou()),
            Err(e) => {
                // O `oie` caiu: o endpoint novo vem do `svcmgr`.
                if e != Error::TimedOut {
                    apaga(u64::from(ep.raw()));
                    self.ep = None;
                }
                Err(self.falhou())
            }
        }
    }
}
