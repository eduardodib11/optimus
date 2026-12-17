//! Uma conexão do `tlsd`: a sessão TLS e os quatro anéis que a cercam.
//!
//! ```text
//!   cliente ──tx(claro)──▶ tlsd ──tx(cifrado)──▶ netd
//!   cliente ◀─rx(claro)─── tlsd ◀─rx(cifrado)─── netd
//! ```
//!
//! Cada anel tem um consumidor que o cria e um produtor que o abre
//! (`socket.oidl`): o `tlsd` cria os dois anéis que consome (o de recepção
//! do `netd` e o de transmissão do cliente) e abre os outros dois.

use ostd::boxed::Box;
use ostd::kabi::Handle;
use ostd::ring::{Consumer, Producer};
use ostd::vec::Vec;
use otls::session::{App, Broken, DATA, Net, Session};

/// Bytes de dados de cada anel (o contrato `socket.oidl` e `tls.oidl`).
pub const RING_BYTES: u32 = 8192;
/// Bit que o `tlsd` sinaliza nas `Notification` dos pares.
pub const WAKE_BIT: u64 = 1;

/// O socket do `netd`: o TCP cifrado.
pub struct NetSide {
    /// Recepção do `netd` (o `tlsd` consome e cria).
    pub rx: Consumer,
    /// Transmissão para o `netd` (o `netd` consome e cria).
    pub tx: Producer,
}

impl Net for NetSide {
    fn pop(&mut self, buf: &mut [u8]) -> Result<Option<(u16, usize)>, Broken> {
        self.rx.pop(buf).map_err(|_| Broken)
    }

    fn push(&mut self, data: &[u8]) -> bool {
        // `push` num anel cheio descarta o registro: confere antes.
        self.tx.fits(data.len()) && self.tx.push(DATA, data).is_ok()
    }
}

/// O cliente: os anéis em texto claro.
pub struct AppSide {
    /// Transmissão do cliente (o `tlsd` consome e cria).
    pub tx: Consumer,
    /// Recepção do cliente (o cliente consome e cria).
    pub rx: Producer,
}

impl App for AppSide {
    fn pop(&mut self, buf: &mut [u8]) -> Result<Option<(u16, usize)>, Broken> {
        self.tx.pop(buf).map_err(|_| Broken)
    }

    fn fits(&mut self, len: usize) -> bool {
        self.rx.fits(len)
    }

    fn push(&mut self, kind: u16, data: &[u8]) -> bool {
        self.rx.fits(data.len()) && self.rx.push(kind, data).is_ok()
    }
}

/// As capabilities que a conexão segura; saem todas com ela.
#[derive(Default)]
pub struct Held(Vec<Handle>);

impl Held {
    /// Passa a guardar `h`.
    pub fn add(&mut self, h: Handle) {
        self.0.push(h);
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        for h in self.0.drain(..) {
            let _ = ostd::cap::delete(h);
        }
    }
}

/// Uma conexão em andamento.
pub struct Conn {
    /// Número que o cliente usa (nunca se repete).
    pub id: u32,
    /// A vaga de mapeamento dos anéis.
    pub slot: usize,
    /// Badge do cliente dono: só ele mexe na conexão.
    pub badge: u64,
    /// O endpoint do `netd` que o cliente entregou (com o badge dele).
    pub net_ep: Handle,
    /// O socket aberto no `netd`.
    pub net_sock: u32,
    /// O anel de transmissão do cliente, para `tx_ring`.
    pub app_tx_obj: Handle,
    /// Quando a sessão acabou (o socket do `netd` já foi fechado); a conexão
    /// fica até o cliente fechar ou o prazo passar, para ele ler os eventos.
    pub ended_at: Option<u64>,
    /// O cliente já pediu `close`.
    pub closed: bool,
    /// A sessão TLS.
    pub sess: Box<Session>,
    /// Os anéis com o `netd`.
    pub net: NetSide,
    /// Os anéis com o cliente.
    pub app: AppSide,
    /// Por último: as capabilities só saem depois dos mapeamentos.
    pub _held: Held,
}
