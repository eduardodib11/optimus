//! O serviço `ai-router` (T-842; ADR 0081): `optimus.ai.Chat@1` para o
//! `cockpit`, e cada pedido entregue ao `ai-exec` por `Exec@1`. Sem modelo de
//! linguagem. Um pedido nunca é repetido sozinho: se o `ai-exec` cai, a
//! chamada responde `Unavailable` e o próximo pedido o liga de novo. Só sai
//! outra vez a chamada que não chegou a sair, porque a ligação era com um
//! `ai-exec` que já tinha reiniciado (T-862).

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use ai_router::{Destino, Roteador};
use oai::cliente::{AiError as ErroExec, ExecCliente, Rota};
use oai::servidor::{AiError, Chat, Contexto, Entrada, despacha_chat};
use ostd::ipc;
use ostd::kabi::{Error, Handle, MSG_MAX_CAPS, ObjectType};
use ostd::rt::Start;
use ostd::svc::Session;

ostd::entry!(main);

/// Quem pode falar com o `Chat@1` (ADR 0081, item 3).
const CLIENTE: &[u8] = b"cockpit";
/// Prazo de cada `connect`: curto, para não segurar o `cockpit`.
const CONNECT_NS: u64 = 100_000_000;
/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// O erro do `ai-exec` como o `cockpit` o vê.
fn erro(e: ErroExec) -> AiError {
    match e {
        ErroExec::NoSession => AiError::NoSession,
        ErroExec::Busy => AiError::Busy,
        ErroExec::Limit => AiError::Limit,
        ErroExec::ContextFull => AiError::ContextFull,
        ErroExec::BadGrammar => AiError::BadGrammar,
        ErroExec::BadRequest => AiError::BadRequest,
        ErroExec::Denied => AiError::Denied,
        // `Unavailable` e valores que este lado não conhece.
        _ => AiError::Unavailable,
    }
}

fn handle(c: u64) -> Result<Handle, AiError> {
    u32::try_from(c)
        .map(Handle::from_raw)
        .map_err(|_| AiError::BadRequest)
}

struct Servico {
    s: Session,
    roteador: Roteador,
    exec: Option<Handle>,
    /// O anel e a `Notification` do `cockpit`, guardados para um `ai-exec` novo.
    anel: Option<[Handle; 2]>,
    /// Último badge conferido como o do `cockpit`.
    cockpit: u64,
    proximo: u32,
    /// O pedido em curso ficou com as capabilities recebidas.
    ficou: bool,
}

impl Servico {
    fn confere(&mut self, badge: u64) -> Result<(), AiError> {
        if badge != 0 && badge == self.cockpit {
            return Ok(());
        }
        let mut nome = [0u8; 64];
        let id = (badge & 0xFFFF_FFFF) as u32;
        match self.s.name_of(id, &mut nome) {
            Ok(n) if nome.get(..n) == Some(CLIENTE) => {
                self.cockpit = badge;
                Ok(())
            }
            _ => Err(AiError::Denied),
        }
    }

    fn solta(&mut self) {
        if let Some(h) = self.exec.take() {
            let _ = ostd::cap::delete(h);
        }
    }

    /// O `ai-exec`, ligado na hora se preciso, já com o anel.
    fn liga(&mut self) -> Result<ExecCliente, AiError> {
        if let Some(h) = self.exec {
            return Ok(ExecCliente::new(h));
        }
        let ate = ostd::time::now_ns().saturating_add(CONNECT_NS);
        let iid = hash(b"optimus.ai.Exec@1");
        let Ok(Ok(h)) = self.s.connect_svc_until(iid, 0, ate) else {
            return Err(AiError::Unavailable);
        };
        self.exec = Some(h);
        let cliente = ExecCliente::new(h);
        if let Some([anel, sinal]) = self.anel {
            let r = cliente.anexar(&mut self.s.buffer, anel, sinal);
            self.anexado(r)?;
        }
        Ok(cliente)
    }

    fn resposta(&mut self, r: Result<Result<(), ErroExec>, Error>) -> Result<(), AiError> {
        // O `ai-exec` caiu: a capability velha não serve mais.
        if let Ok(r) = r {
            r.map_err(erro)
        } else {
            self.solta();
            Err(AiError::Unavailable)
        }
    }

    /// A resposta de um `anexar`: se ele falhou, o `ai-exec` ficou sem o
    /// anel e é solto, para o próximo pedido anexar de novo.
    fn anexado(&mut self, r: Result<Result<(), ErroExec>, Error>) -> Result<(), AiError> {
        let r = self.resposta(r);
        if r.is_err() {
            self.solta();
        }
        r
    }

    /// Faz `chamada` ao `ai-exec`. Uma ligação velha (`InvalidHandle`: a
    /// capability foi revogada, e nada foi entregue) é trocada e a chamada
    /// sai pela nova; qualquer outra falha não se repete.
    fn chama(
        &mut self,
        mut chamada: impl FnMut(ExecCliente, &mut ipc::Buffer) -> Result<Result<(), ErroExec>, Error>,
    ) -> Result<(), AiError> {
        let exec = self.liga()?;
        let mut r = chamada(exec, &mut self.s.buffer);
        if matches!(r, Err(Error::InvalidHandle)) {
            self.solta();
            let exec = self.liga()?;
            r = chamada(exec, &mut self.s.buffer);
        }
        self.resposta(r)
    }

    fn numero(&mut self) -> u32 {
        self.proximo = self.proximo.checked_add(1).unwrap_or(1);
        self.proximo
    }
}

impl Chat for Servico {
    fn anexar(&mut self, ctx: &Contexto, anel: u64, sinal: u64) -> Result<(), AiError> {
        self.confere(ctx.badge)?;
        let novo = [handle(anel)?, handle(sinal)?];
        for c in self.anel.replace(novo).into_iter().flatten() {
            let _ = ostd::cap::delete(c);
        }
        self.ficou = true;
        // Um `ai-exec` já ligado recebe o anel novo; um novo o recebe em `liga`.
        if let Some(h) = self.exec {
            let r = ExecCliente::new(h).anexar(&mut self.s.buffer, novo[0], novo[1]);
            if !matches!(r, Err(Error::InvalidHandle)) {
                return self.anexado(r);
            }
            // O `ai-exec` reiniciou: a ligação nova leva o anel.
            self.solta();
        }
        self.liga().map(drop)
    }

    fn perguntar(&mut self, ctx: &Contexto, texto: &str) -> Result<u32, AiError> {
        self.confere(ctx.badge)?;
        let destino = self.roteador.roteia(texto);
        let numero = self.numero();
        self.chama(|exec, buf| match &destino {
            Destino::Plano(p) => exec.executar(buf, numero, texto, p),
            Destino::Conversa => exec.pedir(buf, numero, Rota::Conversa, texto),
            Destino::Planejar => exec.pedir(buf, numero, Rota::Planejar, texto),
            Destino::Desfazer => exec.desfazer(buf, numero, texto),
        })
        .map(|()| numero)
    }

    fn formulario(
        &mut self,
        ctx: &Contexto,
        id: &str,
        valores: u64,
        len: u32,
    ) -> Result<u32, AiError> {
        self.confere(ctx.badge)?;
        let valores = handle(valores)?;
        let numero = self.numero();
        // A capability dos valores é desta chamada: não sai outra vez.
        let exec = self.liga()?;
        let r = exec.formulario(&mut self.s.buffer, numero, id, valores, len);
        self.resposta(r).map(|()| numero)
    }

    fn cancelar(&mut self, ctx: &Contexto, numero: u32) -> Result<(), AiError> {
        self.confere(ctx.badge)?;
        self.chama(|exec, buf| exec.cancelar(buf, numero))
    }
}

fn main(start: Start) -> ! {
    let Ok(mut s) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    if let Some(c) = s
        .boot
        .caps()
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(b"debug"))
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    let ep = s.boot.provided(hash(b"optimus.ai.Chat@1"));
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0);
    let roteador = Roteador::novo();
    let (Some(ep), Ok(reply), Some(roteador), Ok(())) =
        (ep.map(Handle::from_raw), reply, roteador, s.ready())
    else {
        ostd::debug::print("ai-router: não partiu");
        ostd::thread::exit()
    };
    let mut servico = Servico {
        s,
        roteador,
        exec: None,
        anel: None,
        cockpit: 0,
        proximo: 0,
        ficou: false,
    };
    let mut corpo = [0u8; 4032];
    loop {
        let rec = match ipc::recv_corpo(ep, reply, &mut servico.s.buffer, &mut corpo, 0) {
            Ok(r) => r,
            // Um chamador que desistiu não derruba o serviço.
            Err(Error::PeerClosed) => continue,
            Err(_) => break,
        };
        let mut caps = [0u64; MSG_MAX_CAPS];
        let n = rec.caps.min(MSG_MAX_CAPS);
        for (d, c) in caps.iter_mut().zip(servico.s.buffer.get().caps).take(n) {
            *d = u64::from(c);
        }
        servico.ficou = false;
        let entrada = Entrada {
            rotulo: rec.rotulo,
            badge: rec.badge,
            corpo: &corpo[..rec.corpo],
            caps: &caps[..n],
        };
        let mut saida = [0u8; 64];
        if let Some(r) = despacha_chat(&mut servico, 2, &entrada, &mut saida, &mut []) {
            let _ =
                ipc::responde_corpo(reply, &mut servico.s.buffer, r.rotulo, &saida[..r.corpo], 0);
        }
        // O anel fica com as duas primeiras; o resto não se acumula.
        let usadas = if servico.ficou { 2 } else { 0 };
        let sobra = caps.iter().take(n).skip(usadas);
        for c in sobra.filter_map(|&c| u32::try_from(c).ok()) {
            let _ = ostd::cap::delete(Handle::from_raw(c));
        }
    }
    ostd::thread::exit()
}
