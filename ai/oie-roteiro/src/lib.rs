//! O dublê do `oie` (T-829): o contrato `optimus.ai.Infer@1` com respostas
//! escritas num roteiro, sem modelo. Serve aos testes do planejador, do
//! leitor e do `ai-exec`, no host ([`Oie`]) e na imagem.
//!
//! O roteiro é uma lista de regras. `se TRECHO` abre uma regra, que vale se a
//! última mensagem acrescentada contém o trecho (`se *`: sempre); vale a
//! primeira que casar. Os passos dela, na ordem:
//!
//! - `diga TEXTO`: um token, com o texto como está (`\n` vira quebra de
//!   linha);
//! - `espere`: a geração fica aberta até `cancelar`;
//! - `erro indisponivel`: `gerar` devolve `Unavailable`.
//!
//! Sem regra que case, `gerar` devolve `BadRequest`. Uma falha depois do
//! primeiro token (passo ruim ou anel cheio) encerra a geração com o motivo
//! `Falha`, para o anel nunca ficar com texto sem `FIM`. A gramática não é
//! conferida: quem escreve o roteiro responde por ela; com gramática, o
//! limite dá `Incompleto`. Só os últimos [`MENSAGEM`] bytes da mensagem
//! entram na busca, e o contexto conta um token por 4 bytes.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use oai::anel::{FIM, Fim, Motivo, TEXTO};
use oai::servidor::{AiError, Papel};

#[cfg(test)]
mod testes;

/// Sessões abertas ao mesmo tempo.
pub const SESSOES: usize = 4;
/// Bytes guardados da última mensagem.
pub const MENSAGEM: usize = 1024;
/// Maior gramática (ADR 0084, item 11).
pub const GRAMATICA: u32 = 64 * 1024;
/// Maior texto de um `diga`.
const DIGA: usize = 256;
/// Bytes reservados para o `FIM` além do texto.
const FOLGA: usize = 24;

/// O anel da sessão; `false` se o registro não coube.
pub trait Saida {
    /// Grava um registro.
    fn grava(&mut self, kind: u16, carga: &[u8]) -> bool;

    /// Cabe agora um registro de `len` bytes.
    fn cabe(&mut self, len: usize) -> bool;
}

struct Sessao<S> {
    id: u32,
    dono: u64,
    contexto: u64,
    bytes: u64,
    msg: [u8; MENSAGEM],
    len: usize,
    /// A próxima chamada de `acrescentar` continua a mensagem.
    continua: bool,
    gramatica: bool,
    /// Tokens de uma geração parada em `espere`.
    gerando: Option<u32>,
    saida: Option<S>,
}

/// O estado do dublê.
pub struct Oie<'r, S> {
    roteiro: &'r str,
    sessoes: [Option<Sessao<S>>; SESSOES],
    ultimo: u32,
}

/// Os passos da primeira regra que casa com `msg`.
fn regra<'r>(roteiro: &'r str, msg: &[u8]) -> Option<impl Iterator<Item = &'r str>> {
    let mut linhas = roteiro.lines();
    linhas.find(|l| {
        l.strip_prefix("se ")
            .is_some_and(|t| t == "*" || msg.windows(t.len().max(1)).any(|w| w == t.as_bytes()))
    })?;
    Some(
        linhas
            .take_while(|l| !l.starts_with("se "))
            .filter(|l| !l.is_empty() && !l.starts_with('#')),
    )
}

/// `texto` com `\n` trocado por quebra de linha; `None` se não cabe.
fn solta<'b>(texto: &str, buf: &'b mut [u8; DIGA]) -> Option<&'b [u8]> {
    let mut n = 0;
    for (i, parte) in texto.split("\\n").enumerate() {
        if i > 0 {
            *buf.get_mut(n)? = b'\n';
            n += 1;
        }
        buf.get_mut(n..n + parte.len())?
            .copy_from_slice(parte.as_bytes());
        n += parte.len();
    }
    Some(&buf[..n])
}

fn encerra<S: Saida>(saida: &mut S, motivo: Motivo, tokens: u32) -> Result<(), AiError> {
    let fim = Fim::texto(motivo, tokens).codifica();
    if saida.grava(FIM, &fim) {
        Ok(())
    } else {
        Err(AiError::Limit)
    }
}

/// A geração falhou: sem token nenhum, o erro volta na chamada; com texto já
/// no anel, um `FIM` de falha o encerra.
fn falha<S: Saida>(saida: &mut S, tokens: u32, erro: AiError) -> Result<(), AiError> {
    if tokens == 0 {
        return Err(erro);
    }
    encerra(saida, Motivo::Falha, tokens)
}

impl<'r, S: Saida> Oie<'r, S> {
    /// Dublê que responde por `roteiro`.
    #[must_use]
    pub fn new(roteiro: &'r str) -> Self {
        Self {
            roteiro,
            sessoes: core::array::from_fn(|_| None),
            ultimo: 0,
        }
    }

    fn sessao(&mut self, dono: u64, id: u32) -> Result<&mut Sessao<S>, AiError> {
        // A sessão de outro cliente não existe para quem pergunta.
        self.sessoes
            .iter_mut()
            .flatten()
            .find(|s| s.id == id && s.dono == dono)
            .ok_or(AiError::NoSession)
    }

    fn parada(&mut self, dono: u64, id: u32) -> Result<&mut Sessao<S>, AiError> {
        let s = self.sessao(dono, id)?;
        if s.gerando.is_some() {
            return Err(AiError::Busy);
        }
        Ok(s)
    }

    /// `abrir`. O modelo `ausente` faz as vezes do que não está instalado.
    ///
    /// # Errors
    ///
    /// `Unavailable`, `BadRequest` ou `Limit`.
    pub fn abrir(&mut self, dono: u64, modelo: &str, contexto: u32) -> Result<u32, AiError> {
        if modelo == "ausente" {
            return Err(AiError::Unavailable);
        }
        if modelo.is_empty() || contexto == 0 {
            return Err(AiError::BadRequest);
        }
        let vaga = self.sessoes.iter_mut().find(|s| s.is_none());
        let vaga = vaga.ok_or(AiError::Limit)?;
        self.ultimo = self.ultimo.wrapping_add(1);
        *vaga = Some(Sessao {
            id: self.ultimo,
            dono,
            contexto: u64::from(contexto),
            bytes: 0,
            msg: [0; MENSAGEM],
            len: 0,
            continua: false,
            gramatica: false,
            gerando: None,
            saida: None,
        });
        Ok(self.ultimo)
    }

    /// A posição da sessão (para o chamador escolher onde mapear o anel).
    ///
    /// # Errors
    ///
    /// `NoSession` ou `Busy`.
    pub fn vaga(&mut self, dono: u64, id: u32) -> Result<usize, AiError> {
        self.parada(dono, id)?;
        self.sessoes
            .iter()
            .position(|s| s.as_ref().is_some_and(|s| s.id == id))
            .ok_or(AiError::NoSession)
    }

    /// Tira o anel da sessão, para o chamador soltá-lo antes de mapear outro
    /// no mesmo lugar.
    ///
    /// # Errors
    ///
    /// `NoSession` ou `Busy`.
    pub fn desanexar(&mut self, dono: u64, id: u32) -> Result<Option<S>, AiError> {
        Ok(self.parada(dono, id)?.saida.take())
    }

    /// `anexar`.
    ///
    /// # Errors
    ///
    /// `NoSession` ou `Busy`.
    pub fn anexar(&mut self, dono: u64, id: u32, saida: S) -> Result<(), AiError> {
        self.parada(dono, id)?.saida = Some(saida);
        Ok(())
    }

    /// `acrescentar`.
    ///
    /// # Errors
    ///
    /// `NoSession`, `Busy` ou `ContextFull`.
    pub fn acrescentar(
        &mut self,
        dono: u64,
        id: u32,
        _papel: Papel,
        fim: bool,
        texto: &str,
    ) -> Result<(), AiError> {
        let s = self.parada(dono, id)?;
        let bytes = s.bytes + texto.len() as u64;
        if bytes.div_ceil(4) > s.contexto {
            return Err(AiError::ContextFull);
        }
        s.bytes = bytes;
        if !s.continua {
            s.len = 0;
        }
        s.continua = !fim;
        // Guarda o fim da mensagem.
        let novo = &texto.as_bytes()[texto.len().saturating_sub(MENSAGEM)..];
        let sobra = (s.len + novo.len()).saturating_sub(MENSAGEM);
        s.msg.copy_within(sobra..s.len, 0);
        s.len -= sobra;
        s.msg[s.len..s.len + novo.len()].copy_from_slice(novo);
        s.len += novo.len();
        Ok(())
    }

    /// `gramatica`.
    ///
    /// # Errors
    ///
    /// `NoSession`, `Busy` ou `BadGrammar`.
    pub fn gramatica(&mut self, dono: u64, id: u32, len: u32) -> Result<(), AiError> {
        let s = self.parada(dono, id)?;
        if len > GRAMATICA {
            return Err(AiError::BadGrammar);
        }
        s.gramatica = len != 0;
        Ok(())
    }

    /// `gerar`: grava no anel os tokens da regra que casar.
    ///
    /// # Errors
    ///
    /// `NoSession`, `Busy`, `Unavailable`, `BadRequest` (sem anel, sem regra
    /// ou passo desconhecido) ou `Limit` (o anel encheu).
    pub fn gerar(&mut self, dono: u64, id: u32, limite: u32) -> Result<(), AiError> {
        let roteiro = self.roteiro;
        let s = self.parada(dono, id)?;
        let passos = regra(roteiro, &s.msg[..s.len]).ok_or(AiError::BadRequest)?;
        let saida = s.saida.as_mut().ok_or(AiError::BadRequest)?;
        let mut tokens = 0;
        for passo in passos {
            if passo == "espere" {
                s.gerando = Some(tokens);
                return Ok(());
            }
            let mut buf = [0; DIGA];
            let texto = passo.strip_prefix("diga ");
            let Some(texto) = texto.and_then(|t| solta(t, &mut buf)) else {
                let erro = if passo == "erro indisponivel" {
                    AiError::Unavailable
                } else {
                    AiError::BadRequest
                };
                return falha(saida, tokens, erro);
            };
            if tokens == limite {
                let motivo = if s.gramatica {
                    Motivo::Incompleto
                } else {
                    Motivo::Limite
                };
                return encerra(saida, motivo, tokens);
            }
            // O `FIM` precisa caber depois do texto.
            if !saida.cabe(texto.len() + FOLGA) || !saida.grava(TEXTO, texto) {
                return falha(saida, tokens, AiError::Limit);
            }
            tokens += 1;
        }
        encerra(saida, Motivo::Fim, tokens)
    }

    /// `cancelar`: encerra a geração aberta; sem nenhuma, não faz nada.
    ///
    /// # Errors
    ///
    /// `NoSession` ou `Limit`.
    pub fn cancelar(&mut self, dono: u64, id: u32) -> Result<(), AiError> {
        let s = self.sessao(dono, id)?;
        if let (Some(tokens), Some(saida)) = (s.gerando, s.saida.as_mut()) {
            // A geração só acaba quando o `FIM` entra no anel.
            encerra(saida, Motivo::Cancelado, tokens)?;
            s.gerando = None;
        }
        Ok(())
    }

    /// `fechar`: devolve o anel para o chamador soltar.
    ///
    /// # Errors
    ///
    /// `NoSession`.
    pub fn fechar(&mut self, dono: u64, id: u32) -> Result<Option<S>, AiError> {
        self.sessao(dono, id)?;
        let vaga = self
            .sessoes
            .iter_mut()
            .find(|s| s.as_ref().is_some_and(|s| s.id == id));
        Ok(vaga.and_then(Option::take).and_then(|s| s.saida))
    }
}
