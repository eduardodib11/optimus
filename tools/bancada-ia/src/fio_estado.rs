//! `Status@1` com o fio gerado do contrato (o do `statd`), sobre a máquina do
//! cenário.

pub use gerado::{Entrada, despacha_status};

use gerado::{Contexto, Status, StatusError, SystemStatus};

use crate::mundo::Maquina;

#[path = "../../../services/statd/src/sys_servidor.rs"]
#[allow(clippy::all, clippy::pedantic, missing_docs, unused_imports)]
mod gerado;

pub struct Retrato(pub Maquina);

impl Status for Retrato {
    fn get(&mut self, _: &Contexto) -> Result<SystemStatus, StatusError> {
        let m = self.0;
        Ok(SystemStatus {
            cpu_percent: m.cpu,
            memory_used: m.memoria_usada,
            memory_total: m.memoria_total,
            disk_free: m.disco_livre,
            disk_total: m.disco_total,
            network_up: m.rede,
            dma_isolated: true,
            dma_faults: 0,
            dns_in_clear: false,
            restarted_services: 0,
        })
    }
}
