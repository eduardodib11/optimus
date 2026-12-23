//! O servidor `optimus.hud.Hud@1` (ADR 0077): recebe a spec num
//! `MemoryObject`, copia, valida com o `ohud` e entrega ao [`Cockpit`]. Os
//! tokens de leitura ainda não são aceitos (`BadToken`).

use alloc::vec::Vec;

use cockpit::modo::Cockpit;
use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, ObjectType};
use ostd::svc::Session;
use ostd::time::{Duration, now_ns};
use ostd::vm::{Mapping, SELF};

use crate::hud_servidor::{self, Contexto, Hud, HudError, ID_HUD};

/// Onde a spec do cliente fica mapeada enquanto é copiada.
const SPEC_VA: u64 = 0x33_0000_0000;
/// Maior spec (ADR 0077, item 3).
const MAX_SPEC: usize = 64 * 1024;
/// Corpo do maior pedido: o `id` de `fechar`, com folga.
const PEDIDO: usize = 320;

/// O endpoint provido e o objeto `Reply`.
pub struct Servidor {
    endpoint: Handle,
    reply: Handle,
}

struct Atende<'a> {
    cockpit: &'a mut Cockpit,
    mudou: bool,
}

/// Uma cópia dos `len` bytes da spec: o cliente pode continuar escrevendo.
fn copiar(spec: u64, len: u32) -> Option<Vec<u8>> {
    let len = usize::try_from(len)
        .ok()
        .filter(|&n| (1..=MAX_SPEC).contains(&n))?;
    let obj = Handle::from_raw(u32::try_from(spec).ok()?);
    let bytes = (len as u64).next_multiple_of(4096);
    // Sem `LAZY`: o `vm_map` recusa o objeto que poderia faltar (ADR 0079).
    let map = Mapping::new(SELF, obj, SPEC_VA, bytes, 0).ok()?;
    Some(map.bytes().get(..len)?.to_vec())
}

impl Hud for Atende<'_> {
    fn instantaneo(&mut self, _: &Contexto, _: &str, _: u64, _: u32) -> Result<(), HudError> {
        Err(HudError::BadToken)
    }

    fn fluxo(&mut self, _: &Contexto, _: &str, _: u64) -> Result<(), HudError> {
        Err(HudError::BadToken)
    }

    fn mostrar(&mut self, _: &Contexto, spec: u64, len: u32) -> Result<(), HudError> {
        let texto = copiar(spec, len).ok_or(HudError::BadSpec)?;
        let spec = ohud::validate(&texto).map_err(|e| {
            ostd::debug::print_fmt(format_args!("cockpit: spec recusada ({e:?})"));
            HudError::BadSpec
        })?;
        self.cockpit.mostrar(spec);
        self.mudou = true;
        Ok(())
    }

    fn fechar(&mut self, _: &Contexto, id: &str) -> Result<(), HudError> {
        if !self.cockpit.fechar(id) {
            return Err(HudError::BadSpec);
        }
        self.mudou = true;
        Ok(())
    }
}

impl Servidor {
    /// `None` sem o endpoint no descritor de partida.
    pub fn new(s: &Session, quota: Handle) -> Option<Self> {
        Some(Self {
            endpoint: Handle::from_raw(s.boot.provided(ID_HUD)?),
            reply: ostd::cap::create(quota, ObjectType::Reply, 0).ok()?,
        })
    }

    /// Atende no máximo um pedido até `prazo`. `Some(true)` se a tela mudou;
    /// `None` em erro do endpoint.
    pub fn atender(&mut self, s: &mut Session, cockpit: &mut Cockpit, prazo: u64) -> Option<bool> {
        let rec = match ipc::recv(self.endpoint, self.reply, prazo) {
            Ok(rec) => rec,
            Err(Error::TimedOut) => return Some(false),
            // Sem ninguém do outro lado (o desligamento): dorme o resto do
            // prazo, porque o `cockpit` tem prioridade alta e não pode girar.
            Err(Error::PeerClosed) => {
                let resta = prazo.saturating_sub(now_ns());
                ostd::time::sleep(Duration::from_nanos(resta));
                return Some(false);
            }
            Err(_) => return None,
        };
        let mut caps = [0u64; 4];
        let n = usize::from(rec.msg.info.caps).min(caps.len());
        for (d, c) in caps.iter_mut().zip(s.buffer.get().caps.iter()).take(n) {
            *d = u64::from(*c);
        }
        let mut corpo = [0u8; PEDIDO];
        let len = ipc::copia(&mut s.buffer, &rec.msg, &mut corpo).ok();
        let mut atende = Atende {
            cockpit,
            mudou: false,
        };
        let mut saida = [0u8; 8];
        let feito = len.and_then(|len| {
            let pedido = hud_servidor::Entrada {
                rotulo: rec.msg.label,
                badge: rec.badge,
                corpo: &corpo[..len],
                caps: &caps[..n],
            };
            hud_servidor::despacha_hud(&mut atende, 0, &pedido, &mut saida, &mut [])
        });
        let mudou = atende.mudou;
        for &c in &caps[..n] {
            let _ = ostd::cap::delete(Handle::from_raw(u32::try_from(c).unwrap_or(0)));
        }
        let resposta = match feito {
            Some(d) => ipc::monta(&mut s.buffer, d.rotulo, &saida[..d.corpo]).ok()?,
            None => Message::new(osvc::REPLY_BAD_MESSAGE, &[]),
        };
        let _ = ipc::send(self.reply, &resposta, 0);
        Some(mudou)
    }
}
