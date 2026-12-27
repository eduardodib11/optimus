//! A thread que atende o `Exec@1`: guarda pedidos, cancelamentos e respostas de
//! formulário numa [`Caixa`] e acorda quem conduz. Nunca espera por outro
//! serviço, para o `ai-router` não ficar preso a um pedido em curso.

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use ai_exec::ciclo::{Pedido, Tarefa};
use oai::anel;
use oai::servidor::{AiError, Contexto, Entrada, Exec, Rota, despacha_exec};
use ostd::ipc::{self, Buffer};
use ostd::kabi::{Error, Handle, MSG_MAX_CAPS};
use ostd::ring::{MAX_PAYLOAD, Producer, PushError};
use ostd::sync::Mutex;

use crate::{apaga, le_objeto};

/// Pedidos na fila, fora o que está em curso (ADR 0081, item 6).
const FILA: usize = 8;
/// Maior resposta de formulário.
const VALORES: usize = 16 * 1024;
/// Bytes do anel que só um `FIM` ocupa.
const RESERVA: usize = 1024;
const ANEL_VA: u64 = 0x30_0000_0000;
const VALORES_VA: u64 = 0x34_0000_0000;
/// Bit que acorda quem conduz.
pub const NOVIDADE: u64 = 1 << 1;

/// O anel do `cockpit`.
struct Anel {
    producer: Producer,
    caps: [Handle; 2],
}

/// Um pedido na fila.
struct Espera {
    pedido: Pedido,
    cancelado: bool,
    /// O anel em que ele escreve.
    anel: u32,
}

/// O que as duas threads dividem.
#[derive(Default)]
pub struct Caixa {
    fila: VecDeque<Espera>,
    /// O pedido em curso; zero sem nenhum.
    atual: u32,
    cancelado: bool,
    /// O formulário à espera de resposta e a resposta dele.
    aberta: Option<String>,
    resposta: Option<Vec<u8>>,
    anel: Option<Anel>,
    /// Quantos anéis já vieram, e o do pedido em curso. Um `cockpit` novo não
    /// recebe os registros de um pedido que ele não fez.
    aneis: u32,
    anel_do_atual: u32,
}

impl Caixa {
    /// Tira o próximo pedido da fila, que passa a ser o em curso.
    pub fn proximo(&mut self) -> Option<Pedido> {
        let e = self.fila.pop_front()?;
        self.atual = e.pedido.numero;
        self.cancelado = e.cancelado;
        self.anel_do_atual = e.anel;
        Some(e.pedido)
    }

    /// O pedido em curso terminou.
    pub fn terminou(&mut self) {
        self.atual = 0;
        self.pergunta(None);
    }

    /// O usuário cancelou o pedido em curso?
    pub const fn cancelado(&self) -> bool {
        self.cancelado
    }

    /// Passa a aceitar a resposta do formulário `id`.
    pub fn pergunta(&mut self, id: Option<&str>) {
        self.aberta = id.map(String::from);
        self.resposta = None;
    }

    /// A resposta do formulário aberto.
    pub fn resposta(&mut self) -> Option<Vec<u8>> {
        self.resposta.take()
    }

    /// Grava um registro do pedido em curso. Falso se o anel está cheio.
    pub fn escreve(&mut self, kind: u16, carga: &[u8]) -> bool {
        let Some(a) = &mut self.anel else {
            return true;
        };
        if self.anel_do_atual != self.aneis {
            return true;
        }
        // Quem espera um `FIM` que não vem espera para sempre: o texto deixa
        // lugar para o dele e o de toda a fila.
        if kind != anel::FIM && !a.producer.fits((carga.len() + RESERVA).min(MAX_PAYLOAD)) {
            return false;
        }
        a.producer.push(kind, carga) != Err(PushError::Full)
    }

    fn poe(&mut self, pedido: Pedido) -> Result<(), AiError> {
        if self.anel.is_none() {
            return Err(AiError::NoSession);
        }
        if pedido.numero == 0 {
            return Err(AiError::BadRequest);
        }
        if self.fila.len() >= FILA {
            return Err(AiError::Busy);
        }
        self.fila.push_back(Espera {
            pedido,
            cancelado: false,
            anel: self.aneis,
        });
        Ok(())
    }
}

struct Frente {
    caixa: Arc<Mutex<Caixa>>,
    sinal: Handle,
    /// O pedido em curso ficou com as capabilities recebidas.
    ficou: bool,
}

fn handle(c: u64) -> Result<Handle, AiError> {
    u32::try_from(c)
        .map(Handle::from_raw)
        .map_err(|_| AiError::BadRequest)
}

impl Frente {
    fn poe(&self, numero: u32, texto: &str, tarefa: Tarefa) -> Result<(), AiError> {
        let texto = String::from(texto);
        self.caixa.lock().poe(Pedido {
            numero,
            texto,
            tarefa,
        })?;
        self.avisa();
        Ok(())
    }

    fn avisa(&self) {
        let _ = ostd::cap::ntfy_signal(self.sinal, NOVIDADE);
    }
}

impl Exec for Frente {
    fn anexar(&mut self, _ctx: &Contexto, obj: u64, sinal: u64) -> Result<(), AiError> {
        let caps = [handle(obj)?, handle(sinal)?];
        let mut c = self.caixa.lock();
        // O anel velho sai antes: o novo vai no mesmo endereço.
        if let Some(a) = c.anel.take() {
            drop(a.producer);
            apaga(&a.caps);
        }
        let producer = Producer::open(caps[0], ANEL_VA, anel::BYTES, caps[1], anel::SINAL)
            .map_err(|_| AiError::BadRequest)?;
        c.anel = Some(Anel { producer, caps });
        c.aneis = c.aneis.wrapping_add(1);
        self.ficou = true;
        Ok(())
    }

    fn pedir(
        &mut self,
        _ctx: &Contexto,
        numero: u32,
        rota: Rota,
        texto: &str,
    ) -> Result<(), AiError> {
        let tarefa = match rota {
            Rota::Conversa => Tarefa::Conversa,
            _ => Tarefa::Planejar,
        };
        self.poe(numero, texto, tarefa)
    }

    fn executar(
        &mut self,
        _ctx: &Contexto,
        numero: u32,
        texto: &str,
        plano: &str,
    ) -> Result<(), AiError> {
        self.poe(numero, texto, Tarefa::Plano(String::from(plano)))
    }

    fn desfazer(&mut self, _ctx: &Contexto, numero: u32, texto: &str) -> Result<(), AiError> {
        self.poe(numero, texto, Tarefa::Desfazer)
    }

    fn formulario(
        &mut self,
        _ctx: &Contexto,
        _numero: u32,
        id: &str,
        valores: u64,
        len: u32,
    ) -> Result<(), AiError> {
        let len = len as usize;
        if len > VALORES {
            return Err(AiError::Limit);
        }
        let valores = le_objeto(handle(valores)?, VALORES_VA, len)?;
        let mut c = self.caixa.lock();
        if c.aberta.as_deref() != Some(id) || c.resposta.is_some() {
            return Err(AiError::BadRequest);
        }
        c.resposta = Some(valores);
        drop(c);
        self.avisa();
        Ok(())
    }

    fn cancelar(&mut self, _ctx: &Contexto, numero: u32) -> Result<(), AiError> {
        // Um pedido que já acabou não tem o que cancelar. Um roteador que
        // reiniciou repete números: vale o pedido mais novo.
        let mut c = self.caixa.lock();
        let mut na_fila = c.fila.iter_mut().rev();
        if let Some(e) = na_fila.find(|e| e.pedido.numero == numero) {
            // O `FIM` dele sai na vez dele.
            e.cancelado = true;
        } else if numero != 0 && c.atual == numero {
            c.cancelado = true;
        }
        drop(c);
        self.avisa();
        Ok(())
    }
}

/// Atende até o endpoint morrer.
pub fn atende(
    ep: Handle,
    reply: Handle,
    buffer: &mut Buffer,
    caixa: Arc<Mutex<Caixa>>,
    sinal: Handle,
) {
    let mut f = Frente {
        caixa,
        sinal,
        ficou: false,
    };
    let mut corpo = [0u8; 4032];
    loop {
        let rec = match ipc::recv_corpo(ep, reply, buffer, &mut corpo, 0) {
            Ok(r) => r,
            // Um chamador que desistiu não derruba o serviço.
            Err(Error::PeerClosed) => continue,
            Err(_) => return,
        };
        let mut caps = [0u64; MSG_MAX_CAPS];
        let n = rec.caps.min(MSG_MAX_CAPS);
        for (d, c) in caps.iter_mut().zip(buffer.get().caps).take(n) {
            *d = u64::from(c);
        }
        f.ficou = false;
        let entrada = Entrada {
            rotulo: rec.rotulo,
            badge: rec.badge,
            corpo: &corpo[..rec.corpo],
            caps: &caps[..n],
        };
        let mut saida = [0u8; 16];
        if let Some(r) = despacha_exec(&mut f, 2, &entrada, &mut saida, &mut []) {
            let _ = ipc::responde_corpo(reply, buffer, r.rotulo, &saida[..r.corpo], 0);
        }
        // O anel fica com as duas primeiras; o resto não se acumula.
        let usadas = if f.ficou { 2 } else { 0 };
        for c in caps.iter().take(n).skip(usadas) {
            if let Ok(c) = handle(*c) {
                apaga(&[c]);
            }
        }
    }
}
