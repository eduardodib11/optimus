//! `optimus.display.Trusted@1` (T-714): o IPC dos pedidos à Faixa de
//! Confiança. As regras estão em `displayd::faixa`.

use displayd::faixa::{self, Secret, Strip};
use ostd::svc::Session;

use crate::trusted_servidor::{Answer, Contexto, Kind, Trusted, TrustedError};
use crate::{Notify, register};

/// O estado visto pelos métodos do contrato durante um pedido.
pub struct Server<'a> {
    /// Para perguntar o nome de quem pede ao `svcmgr`.
    pub session: &'a mut Session,
    /// A faixa.
    pub strip: &'a mut Strip,
    /// As `Notification`s dos pedintes.
    pub notify: &'a mut Notify,
    /// Capability recebida que o serviço guarda.
    pub kept: u64,
    /// A senha que está saindo; apagada com o `Server`.
    pub secret: Option<Secret>,
}

fn wire(e: faixa::Error) -> TrustedError {
    match e {
        faixa::Error::BadRequest => TrustedError::BadRequest,
        faixa::Error::Limit => TrustedError::Limit,
        faixa::Error::NoDisplay => TrustedError::NoDisplay,
    }
}

const fn local(kind: Kind) -> faixa::Kind {
    match kind {
        Kind::Confirm => faixa::Kind::Confirm,
        Kind::Password => faixa::Kind::Password,
        _ => faixa::Kind::Alert,
    }
}

impl Trusted for Server<'_> {
    fn set_notify(&mut self, ctx: &Contexto, notify: u64) -> Result<(), TrustedError> {
        if !register(self.notify, ctx.badge, notify) {
            return Err(TrustedError::Limit);
        }
        self.kept = notify;
        Ok(())
    }

    fn confirm(&mut self, ctx: &Contexto, kind: Kind, summary: &str) -> Result<u32, TrustedError> {
        // O nome vem do `svcmgr`, nunca do pedinte (ADR 0074, item 6).
        let mut name = [0u8; 64];
        let id = (ctx.badge & 0xFFFF_FFFF) as u32;
        let name = self
            .session
            .name_of(id, &mut name)
            .ok()
            .and_then(|n| core::str::from_utf8(&name[..n]).ok())
            .ok_or(TrustedError::BadRequest)?;
        self.strip
            .request(ctx.badge, name, local(kind), summary)
            .map_err(wire)
    }

    fn answer(&mut self, ctx: &Contexto, request: u32) -> Result<Answer, TrustedError> {
        match self.strip.answer(ctx.badge, request).map_err(wire)? {
            faixa::Answer::Pending => Ok(Answer::Pending),
            faixa::Answer::Accepted => Ok(Answer::Accepted),
            faixa::Answer::Refused => Ok(Answer::Refused),
        }
    }

    fn withdraw(&mut self, ctx: &Contexto, kind: Kind) -> Result<(), TrustedError> {
        self.strip.withdraw(ctx.badge, local(kind));
        Ok(())
    }

    fn password(&mut self, ctx: &Contexto, request: u32) -> Result<&[u8], TrustedError> {
        let secret = self.strip.password(ctx.badge, request).map_err(wire)?;
        Ok(self.secret.insert(secret).bytes())
    }
}
