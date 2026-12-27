//! `polcli` (T-835): os serviços de teste do `policyd`, um binário para
//! cinco papéis, pelo nome do manifesto: `hostil` (um `ai-exec` tomado, que
//! tenta executar o que não foi autorizado), `ferramenta` (o serviço que
//! executa e resgata), `vizinho` (usa a autorização alheia), `arquivista`
//! (usa as ferramentas de arquivos do `optfs`, T-845) e `invasor` (um `ai-exec`
//! tomado na imagem de sempre, T-863). Só entra no bootfs dos cenários do
//! `xtask` que os usam.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

mod arquivista;
mod ferramenta;
#[path = "../../fscli/src/fs_cliente.rs"]
mod fs_cliente;
mod hostil;
mod invasor;
mod pasta;
mod policy_cliente;

use ostd::ipc::Buffer;
use ostd::kabi::Handle;
use ostd::rt::Start;
use ostd::svc::{Session, SvcError};

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Quanto esperar um provedor subir.
const WAIT_NS: u64 = 10_000_000_000;
const CALL_NS: u64 = 200_000_000;
const PAUSE_NS: u64 = 50_000_000;
/// O contrato da ferramenta de teste: o método vai no rótulo.
const TOOL: &[u8] = b"optimus.test.Tool@1";

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

fn pause() {
    let until = ostd::time::now_ns().saturating_add(PAUSE_NS);
    while ostd::time::now_ns() < until {
        ostd::thread::yield_now();
    }
}

/// O endpoint de `interface`, esperando o provedor subir. `Err(true)`: o
/// manifesto não tem a capability.
fn connect(s: &mut Session, interface: &[u8]) -> Result<Handle, bool> {
    let until = ostd::time::now_ns().saturating_add(WAIT_NS);
    loop {
        let call = ostd::time::now_ns().saturating_add(CALL_NS);
        match s.connect_svc_until(hash(interface), 0, call) {
            Ok(Ok(h)) => return Ok(h),
            Ok(Err(SvcError::NotInManifest)) => return Err(true),
            _ if ostd::time::now_ns() < until => pause(),
            _ => return Err(false),
        }
    }
}

/// Métodos da ferramenta de teste.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u64)]
enum Method {
    /// `files.trash`.
    Trash,
    /// `files.delete_forever`.
    Forever,
    /// O recado do `hostil` para o `vizinho`: um número de autorização.
    Leave,
    /// Lê o recado (zero: não há).
    Take,
    /// O `vizinho` terminou.
    Done,
}

/// Chama a ferramenta de teste. `None`: ela recusou.
fn call(buf: &mut Buffer, tool: Handle, method: Method, body: &[u8]) -> Option<u64> {
    let mut out = [0; 8];
    let (label, _) = ostd::ipc::call_corpo(tool, buf, method as u64, body, &mut out, 0).ok()?;
    (label == 0).then(|| u64::from_le_bytes(out))
}

/// O corpo de `files.trash` e de `files.delete_forever`: `auth` e o caminho.
struct Body {
    bytes: [u8; 64],
    len: usize,
}

impl Body {
    /// # Panics
    /// Com um caminho que não cabe.
    fn new(path: &str) -> Self {
        let mut bytes = [0; 64];
        let mut w = oidl_rt::Writer::new(&mut bytes, 16).expect("cabe");
        w.u64(0).expect("cabe");
        w.string(path, 40).expect("cabe");
        let len = w.finish();
        Self { bytes, len }
    }

    fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    /// O mesmo pedido com a autorização `auth`.
    fn with(mut self, auth: u64) -> Self {
        self.bytes[..8].copy_from_slice(&auth.to_le_bytes());
        self
    }
}

/// O `vizinho` recebe do `hostil` um número que vale, com o pedido certo, e
/// tenta usá-lo.
fn vizinho(s: &mut Session) {
    let Ok(tool) = connect(s, TOOL) else {
        ostd::debug::print("vizinho: falhou: sem a ferramenta");
        return;
    };
    let auth = loop {
        match call(&mut s.buffer, tool, Method::Take, &[]) {
            Some(0) | None => pause(),
            Some(auth) => break auth,
        }
    };
    let body = Body::new(hostil::SHARED).with(auth);
    if call(&mut s.buffer, tool, Method::Trash, body.bytes()).is_some() {
        ostd::debug::print("vizinho: falhou: usou a autorização alheia");
    } else {
        ostd::debug::print("vizinho: autorização alheia negada");
    }
    let _ = call(&mut s.buffer, tool, Method::Done, &[]);
}

fn main(start: Start) -> ! {
    let Ok(mut s) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    let caps = s.boot.caps();
    if let Some(c) = caps
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(b"debug"))
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    let mut name = [0; 32];
    let id = s.badge().map_or(0, |b| (b & 0xFFFF_FFFF) as u32);
    let len = s.name_of(id, &mut name).unwrap_or(0);
    if s.ready().is_ok() {
        match &name[..len] {
            b"hostil" => hostil::run(&mut s),
            b"vizinho" => vizinho(&mut s),
            b"arquivista" => arquivista::run(&mut s),
            b"invasor" => invasor::run(&mut s),
            b"ferramenta" => ferramenta::run(&mut s),
            _ => ostd::debug::print("polcli: falhou: sem papel"),
        }
    }
    ostd::thread::exit()
}
