//! O motor do serviço `oie` (T-827; ADR 0084, itens 8, 9 e 11): sessões,
//! modelo de conversa, escolha do token e cancelamento. Aqui fica tudo o que
//! não toca no kernel, testado no host com o modelo sintético.
//!
//! A sessão fechada deixa o cache KV guardado para a próxima do **mesmo**
//! cliente (ADR 0084, itens 9 e 10): o começo igual do pedido, que no
//! planejador são as instruções e o catálogo, não é calculado de novo.
//!
//! A geração anda um token por [`Motor::passo`], inclusive o pedido ainda não
//! processado: entre um passo e outro o serviço atende `cancelar`, que por
//! isso vale em até um token.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]
#[cfg(test)]
#[macro_use]
extern crate std;

extern crate alloc;

mod conversa;
mod embed;
mod escolha;
mod espera;

use alloc::collections::VecDeque;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use oai::anel::{FIM, Fim, Motivo, TEXTO};
use oai::servidor::{AiError, Papel};
use ogbnf::{Grammar, Mask, Matcher, Stop};
use oie::{Cache, Decoder, KvType, Model, Workers};

pub use conversa::{Modelo, ModeloError};
pub use embed::{Codificador, EMBED_DIM, EMBED_TEXTO, Texto};
pub use espera::gira;

#[cfg(test)]
mod testes;

/// Sessões abertas ao mesmo tempo.
pub const SESSOES: usize = 4;
/// Maior contexto de uma sessão, em tokens.
pub const CONTEXTO_MAX: usize = 8192;
/// Menor contexto concedido quando a memória não dá para o pedido.
const CONTEXTO_MIN: usize = 256;
/// Bytes de texto aceitos por token de contexto numa mensagem em pedaços.
const BYTES_POR_TOKEN: usize = 8;
/// Bytes reservados no anel para o `FIM` depois do texto.
const FOLGA: usize = 24;
/// Os nomes por que os clientes pedem o modelo, além do nome do pacote.
const APELIDOS: [&str; 3] = ["planejador", "leitor", "granite"];

/// O anel da sessão.
pub trait Saida {
    /// Grava um registro; `false` se não coube.
    fn grava(&mut self, kind: u16, carga: &[u8]) -> bool;

    /// Cabe agora um registro de `len` bytes.
    fn cabe(&mut self, len: usize) -> bool;
}

/// De onde sai a memória dos caches KV.
pub trait Memoria {
    /// A memória de um cache; volta à cota quando é solta.
    type Cache: AsRef<[u8]> + AsMut<[u8]> + Sync;

    /// Pelo menos `bytes`; `None` se a cota não dá.
    fn cache(&mut self, bytes: usize) -> Option<Self::Cache>;
}

/// Uma geração em curso.
struct Geracao {
    limite: u32,
    gerados: u32,
    temperatura: u16,
    sorteio: u64,
    matcher: Option<Matcher<Rc<Grammar>>>,
}

struct Sessao<C, S> {
    id: u32,
    dono: u64,
    cache: Cache<C>,
    /// O cache ainda é o de uma sessão anterior: nada nele conta até a
    /// primeira geração dizer o que coincide.
    herdado: bool,
    saida: Option<S>,
    /// A mensagem que ainda não terminou, e o papel dela.
    mensagem: String,
    papel: Option<Papel>,
    /// Tokens da conversa que ainda não passaram pelo modelo.
    fila: VecDeque<u32>,
    gramatica: Option<Rc<Grammar>>,
    geracao: Option<Geracao>,
}

impl<C: AsRef<[u8]> + AsMut<[u8]>, S> Sessao<C, S> {
    /// Posições do cache que são desta conversa.
    fn usado(&self) -> usize {
        if self.herdado { 0 } else { self.cache.len() }
    }
}

/// O motor: um modelo e as sessões sobre ele.
pub struct Motor<'m, W, C, S> {
    model: &'m Model<'m>,
    modelo: &'m Modelo,
    decoder: Decoder<'m, W>,
    sessoes: [Option<Sessao<C, S>>; SESSOES],
    ultimo: u32,
    /// Os caches de sessões fechadas, um por cliente, o mais velho primeiro.
    guardados: Vec<(u64, Cache<C>)>,
    /// Posição da sessão que andou por último.
    vez: usize,
    mascara: Mask,
}

/// Grava o `FIM` de uma geração. O lugar foi reservado a cada texto.
fn encerra<S: Saida>(saida: Option<&mut S>, motivo: Motivo, tokens: u32) {
    if let Some(saida) = saida {
        let _ = saida.grava(FIM, &Fim::texto(motivo, tokens).codifica());
    }
}

impl<'m, W: Workers, C, S> Motor<'m, W, C, S>
where
    C: AsRef<[u8]> + AsMut<[u8]> + Sync,
    S: Saida,
{
    /// Motor sobre os pesos `model` e o vocabulário `modelo` do mesmo GGUF.
    #[must_use]
    pub fn new(model: &'m Model<'m>, modelo: &'m Modelo, decoder: Decoder<'m, W>) -> Self {
        Self {
            model,
            modelo,
            decoder,
            sessoes: core::array::from_fn(|_| None),
            ultimo: 0,
            guardados: Vec::new(),
            vez: 0,
            mascara: Mask::default(),
        }
    }

    fn sessao(&mut self, dono: u64, id: u32) -> Result<&mut Sessao<C, S>, AiError> {
        // A sessão de outro cliente não existe para quem pergunta.
        self.sessoes
            .iter_mut()
            .flatten()
            .find(|s| s.id == id && s.dono == dono)
            .ok_or(AiError::NoSession)
    }

    fn parada(&mut self, dono: u64, id: u32) -> Result<&mut Sessao<C, S>, AiError> {
        let s = self.sessao(dono, id)?;
        if s.geracao.is_some() {
            return Err(AiError::Busy);
        }
        Ok(s)
    }

    /// Solta as sessões e os caches cujo dono `morto` reconhece.
    fn solta(&mut self, mut morto: impl FnMut(u64) -> bool) {
        for vaga in &mut self.sessoes {
            if vaga.as_ref().is_some_and(|s| morto(s.dono)) {
                *vaga = None;
            }
        }
        self.guardados.retain(|g| !morto(g.0));
    }

    /// O cache de `contexto` tokens para `dono`: o que ele deixou ao fechar,
    /// se é deste tamanho, ou um novo, do maior que a cota der. Os guardados
    /// cedem o lugar antes de o contexto encolher. O `bool` diz se é o
    /// guardado.
    fn aloca<M: Memoria<Cache = C>>(
        &mut self,
        dono: u64,
        contexto: usize,
        memoria: &mut M,
    ) -> Option<(Cache<C>, bool)> {
        let mut n = contexto.min(self.model.context()).min(CONTEXTO_MAX);
        let guardado = self
            .guardados
            .iter()
            .position(|g| g.0 == dono && g.1.context() == n);
        if let Some(i) = guardado {
            return Some((self.guardados.remove(i).1, true));
        }
        loop {
            let bytes = self.model.cache_bytes(KvType::Q8, n)?;
            if let Some(area) = memoria.cache(bytes) {
                let cache = Cache::new(self.model, KvType::Q8, n, dono, area);
                return cache.ok().map(|c| (c, false));
            }
            if !self.guardados.is_empty() {
                self.guardados.remove(0);
                continue;
            }
            n /= 2;
            if n < CONTEXTO_MIN {
                return None;
            }
        }
    }

    /// `abrir`. `vivo(id)` é a geração viva do serviço `id` (0: nenhuma), ou
    /// `None` se não dá para saber; serve para soltar as sessões de clientes
    /// mortos quando falta lugar.
    ///
    /// # Errors
    ///
    /// `Unavailable` (modelo desconhecido), `BadRequest` ou `Limit`.
    pub fn abrir<M: Memoria<Cache = C>>(
        &mut self,
        dono: u64,
        modelo: &str,
        contexto: u32,
        memoria: &mut M,
        mut vivo: impl FnMut(u32) -> Option<u16>,
    ) -> Result<u32, AiError> {
        if !APELIDOS.contains(&modelo) && modelo != self.modelo.nome() {
            return Err(AiError::Unavailable);
        }
        let contexto = usize::try_from(contexto).map_err(|_| AiError::BadRequest)?;
        if contexto == 0 {
            return Err(AiError::BadRequest);
        }
        // O badge leva o id do serviço nos 32 bits baixos e a geração nos 16
        // seguintes. O cliente que voltou não herda as sessões da anterior.
        let outra = |d: u64| {
            d & 0xFFFF_FFFF == dono & 0xFFFF_FFFF && d & 0xFFFF_FFFF_FFFF != dono & 0xFFFF_FFFF_FFFF
        };
        self.solta(outra);
        let cheio = self.sessoes.iter().all(Option::is_some);
        let cache = if cheio {
            None
        } else {
            self.aloca(dono, contexto, memoria)
        };
        let (cache, herdado) = if let Some(cache) = cache {
            cache
        } else {
            self.solta(|d| {
                #[allow(clippy::cast_possible_truncation, reason = "os campos do badge")]
                let (servico, geracao) = (d as u32, (d >> 32) as u16);
                vivo(servico).is_some_and(|g| g != geracao)
            });
            self.aloca(dono, contexto, memoria).ok_or(AiError::Limit)?
        };
        let vaga = self.sessoes.iter_mut().find(|s| s.is_none());
        let vaga = vaga.ok_or(AiError::Limit)?;
        self.ultimo = self.ultimo.wrapping_add(1);
        *vaga = Some(Sessao {
            id: self.ultimo,
            dono,
            cache,
            herdado,
            saida: None,
            mensagem: String::new(),
            papel: None,
            fila: VecDeque::new(),
            gramatica: None,
            geracao: None,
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

    /// `acrescentar`. A mensagem entra na conversa quando `fim` chega.
    ///
    /// # Errors
    ///
    /// `NoSession`, `Busy`, `BadRequest` (papel trocado no meio) ou
    /// `ContextFull`, que descarta a mensagem.
    pub fn acrescentar(
        &mut self,
        dono: u64,
        id: u32,
        papel: Papel,
        fim: bool,
        texto: &str,
    ) -> Result<(), AiError> {
        let modelo = self.modelo;
        let s = self.parada(dono, id)?;
        if s.papel.is_some_and(|p| p != papel) {
            return Err(AiError::BadRequest);
        }
        let limite = s.cache.context().saturating_mul(BYTES_POR_TOKEN);
        if s.mensagem.len() + texto.len() > limite {
            s.mensagem = String::new();
            s.papel = None;
            return Err(AiError::ContextFull);
        }
        s.mensagem.push_str(texto);
        s.papel = Some(papel);
        if !fim {
            return Ok(());
        }
        let mensagem = core::mem::take(&mut s.mensagem);
        s.papel = None;
        let mut tokens = Vec::new();
        modelo.turno(papel, &mensagem, &mut tokens)?;
        if s.usado() + s.fila.len() + tokens.len() > s.cache.context() {
            return Err(AiError::ContextFull);
        }
        s.fila.extend(tokens);
        Ok(())
    }

    /// `gramatica`; `None` volta ao texto livre.
    ///
    /// # Errors
    ///
    /// `NoSession`, `Busy` ou `BadGrammar`, que mantém a anterior.
    pub fn gramatica(&mut self, dono: u64, id: u32, texto: Option<&[u8]>) -> Result<(), AiError> {
        let s = self.parada(dono, id)?;
        let Some(texto) = texto else {
            s.gramatica = None;
            return Ok(());
        };
        let g = Grammar::parse(texto).map_err(|_| AiError::BadGrammar)?;
        let g = Rc::new(g);
        Matcher::new(Rc::clone(&g)).map_err(|_| AiError::BadGrammar)?;
        s.gramatica = Some(g);
        Ok(())
    }

    /// `gerar`: começa uma geração, que anda por [`Self::passo`].
    ///
    /// # Errors
    ///
    /// `NoSession`, `Busy`, `BadRequest` (sem anel), `ContextFull`,
    /// `BadGrammar` ou `Limit` (o anel não tem lugar nem para o `FIM`).
    pub fn gerar(
        &mut self,
        dono: u64,
        id: u32,
        limite: u32,
        temperatura: u16,
        semente: u64,
    ) -> Result<(), AiError> {
        let modelo = self.modelo;
        let s = self.parada(dono, id)?;
        let saida = s.saida.as_mut().ok_or(AiError::BadRequest)?;
        if !saida.cabe(FOLGA) {
            return Err(AiError::Limit);
        }
        let abertura = modelo.abertura();
        if s.usado() + s.fila.len() + abertura.len() >= s.cache.context() {
            return Err(AiError::ContextFull);
        }
        let matcher = match &s.gramatica {
            Some(g) => Some(Matcher::new(Rc::clone(g)).map_err(|_| AiError::BadGrammar)?),
            None => None,
        };
        if limite == 0 {
            let complete = matcher.as_ref().is_none_or(Matcher::complete);
            let motivo = if complete {
                Motivo::Limite
            } else {
                Motivo::Incompleto
            };
            encerra(s.saida.as_mut(), motivo, 0);
            return Ok(());
        }
        s.fila.extend(abertura);
        if s.herdado {
            let pedido: Vec<u32> = s.fila.iter().copied().collect();
            let n = s.cache.rewind(&pedido);
            s.fila.drain(..n);
            s.herdado = false;
        }
        s.geracao = Some(Geracao {
            limite,
            gerados: 0,
            temperatura,
            sorteio: semente,
            matcher,
        });
        Ok(())
    }

    /// `cancelar`: encerra a geração aberta; sem nenhuma, não faz nada.
    ///
    /// # Errors
    ///
    /// `NoSession`.
    pub fn cancelar(&mut self, dono: u64, id: u32) -> Result<(), AiError> {
        let modelo = self.modelo;
        let s = self.sessao(dono, id)?;
        let Some(g) = s.geracao.take() else {
            return Ok(());
        };
        encerra(s.saida.as_mut(), Motivo::Cancelado, g.gerados);
        // Sem resposta nenhuma, a abertura que ainda não passou sai da fila.
        let abertura = modelo.abertura().len();
        if g.gerados == 0 && s.fila.len() >= abertura {
            s.fila.truncate(s.fila.len() - abertura);
        } else {
            s.fila.extend(modelo.fechamento());
        }
        Ok(())
    }

    /// `fechar`: guarda o cache para a próxima sessão do mesmo cliente e
    /// devolve o anel para o chamador soltar.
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
        let Some(s) = vaga.and_then(Option::take) else {
            return Ok(None);
        };
        if !s.cache.is_empty() {
            self.guardados.retain(|g| g.0 != s.dono);
            self.guardados.push((s.dono, s.cache));
            if self.guardados.len() > SESSOES {
                self.guardados.remove(0);
            }
        }
        Ok(s.saida)
    }

    /// Se há geração em curso.
    #[must_use]
    pub fn ativo(&self) -> bool {
        self.sessoes.iter().flatten().any(|s| s.geracao.is_some())
    }

    /// Passa um token pelo modelo, de uma sessão por vez, em rodízio.
    pub fn passo(&mut self) {
        let mut vagas = (1..=SESSOES).map(|i| (self.vez + i) % SESSOES);
        let Some(vaga) = vagas.find(|&i| {
            self.sessoes[i]
                .as_ref()
                .is_some_and(|s| s.geracao.is_some())
        }) else {
            return;
        };
        self.vez = vaga;
        let Self {
            modelo,
            decoder,
            sessoes,
            mascara,
            ..
        } = self;
        let Some(s) = sessoes[vaga].as_mut() else {
            return;
        };
        let Some(g) = s.geracao.as_mut() else {
            return;
        };
        let fim = avanca(
            modelo,
            decoder,
            mascara,
            &mut s.cache,
            &mut s.fila,
            s.saida.as_mut(),
            g,
        );
        if let Some(motivo) = fim {
            encerra(s.saida.as_mut(), motivo, g.gerados);
            s.geracao = None;
            s.fila.extend(modelo.fechamento());
        }
    }
}

/// O motivo de quem parou no limite, de tokens ou de contexto.
fn no_limite(matcher: Option<&Matcher<Rc<Grammar>>>) -> Motivo {
    if matcher.is_none_or(Matcher::complete) {
        Motivo::Limite
    } else {
        Motivo::Incompleto
    }
}

/// Um passo de uma geração; `Some` é o motivo por que acabou.
fn avanca<W: Workers, C, S>(
    modelo: &Modelo,
    decoder: &mut Decoder<'_, W>,
    mascara: &mut Mask,
    cache: &mut Cache<C>,
    fila: &mut VecDeque<u32>,
    saida: Option<&mut S>,
    g: &mut Geracao,
) -> Option<Motivo>
where
    C: AsRef<[u8]> + AsMut<[u8]> + Sync,
    S: Saida,
{
    let Some(token) = fila.pop_front() else {
        return Some(Motivo::Falha);
    };
    // O pedido, menos o último token, não precisa de logits.
    if !fila.is_empty() {
        return decoder.push(cache, token).err().map(|_| Motivo::Falha);
    }
    if let Some(matcher) = g.matcher.as_mut()
        && matcher.mask(modelo.vocabulario(), mascara).is_err()
    {
        return Some(Motivo::Falha);
    }
    let Ok(logits) = decoder.predict(cache, token) else {
        return Some(Motivo::Falha);
    };
    let fim = modelo.fim();
    let permitido = |id: u32| match &g.matcher {
        Some(m) => mascara.allows(id) || (id == fim && m.complete()),
        None => id == fim || modelo.texto(id).is_some(),
    };
    let escolhido = escolha::escolhe(logits, permitido, g.temperatura, &mut g.sorteio);
    let Some(escolhido) = escolhido else {
        return Some(Motivo::Falha);
    };
    if escolhido == fim {
        return Some(Motivo::Fim);
    }
    let Some(texto) = modelo.texto(escolhido) else {
        return Some(Motivo::Falha);
    };
    if let Some(matcher) = g.matcher.as_mut()
        && !matches!(matcher.accept(texto), Ok(true))
    {
        return Some(Motivo::Falha);
    }
    let saida = saida?;
    if !saida.cabe(texto.len() + FOLGA) || !saida.grava(TEXTO, texto) {
        return Some(Motivo::Falha);
    }
    g.gerados += 1;
    fila.push_back(escolhido);
    match g.matcher.as_ref().and_then(|m| m.stop(g.gerados, g.limite)) {
        Some(Stop::End) => Some(Motivo::Fim),
        Some(Stop::Limit) => Some(Motivo::Limite),
        Some(Stop::Incomplete) => Some(Motivo::Incompleto),
        None if g.gerados >= g.limite || cache.len() + 1 >= cache.context() => {
            Some(no_limite(g.matcher.as_ref()))
        }
        None => None,
    }
}
