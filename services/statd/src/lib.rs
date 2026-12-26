//! O núcleo do `statd` (T-819; ADR 0089), sem syscalls: a carga de CPU a
//! partir da página de contadores e o bloco do `Feed`.

#![no_std]
#![forbid(unsafe_code)]

use kabi::stats::{CpuStats, MAX_RECORDS};
use ohud::Number;
use ohud::token::Writer;

/// Bytes que [`bloco`] precisa.
pub const BLOCO_BYTES: usize = 256;

/// Colunas do bloco do `Feed`, na ordem de [`Retrato::valores`].
pub const COLUNAS: [&str; 6] = [
    "cpu",
    "memoria",
    "rede",
    "dma_isolado",
    "faltas_dma",
    "reiniciados",
];

/// Como está a rede. Os códigos são os da coluna `rede` do `Feed`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rede {
    /// Sem `netd`, sem dispositivo ou sem endereço.
    #[default]
    Desconectada = 0,
    /// Com endereço e DNS seguro (`DoT`).
    Segura = 1,
    /// Com endereço, mas sem consulta de nomes.
    SemDns = 2,
    /// Com endereço e DNS em claro.
    EmClaro = 3,
}

/// O estado publicado.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Retrato {
    /// Carga média das CPUs no último período, em por cento.
    pub cpu: u8,
    /// Memória em uso, em bytes.
    pub memoria_usada: u64,
    /// Memória total, em bytes.
    pub memoria_total: u64,
    /// A rede.
    pub rede: Rede,
    /// Há IOMMU isolando o DMA.
    pub dma_isolado: bool,
    /// Drivers parados por falta de DMA.
    pub faltas_dma: u32,
    /// Serviços que reiniciaram.
    pub reiniciados: u32,
}

impl Retrato {
    /// Memória em uso, em por cento.
    #[must_use]
    pub fn memoria(&self) -> u8 {
        por_cento(self.memoria_usada, self.memoria_total)
    }

    /// Os números do bloco, na ordem de [`COLUNAS`].
    #[must_use]
    pub fn valores(&self) -> [i64; COLUNAS.len()] {
        [
            i64::from(self.cpu),
            i64::from(self.memoria()),
            self.rede as i64,
            i64::from(self.dma_isolado),
            i64::from(self.faltas_dma),
            i64::from(self.reiniciados),
        ]
    }
}

fn por_cento(parte: u64, todo: u64) -> u8 {
    let p = u128::from(parte.min(todo)) * 100 / u128::from(todo.max(1));
    u8::try_from(p).unwrap_or(100)
}

/// O ocioso de cada CPU na amostra anterior.
#[derive(Debug)]
pub struct Carga {
    quando: u64,
    ocioso: [u64; MAX_RECORDS],
}

impl Default for Carga {
    /// A primeira amostra mede desde o boot.
    fn default() -> Self {
        Self {
            quando: 0,
            ocioso: [0; MAX_RECORDS],
        }
    }
}

impl Carga {
    /// Carga de 0 a 100 entre a amostra anterior e `agora` (relógio do
    /// kernel, em ns): o que faltou ao ocioso das CPUs ligadas para chegar ao
    /// tempo do relógio (nota da ADR 0089). `ler(cpu)` devolve os contadores;
    /// uma CPU ocupada não escreve, e isso conta como carga.
    pub fn amostra(
        &mut self,
        agora: u64,
        cpus: usize,
        mut ler: impl FnMut(usize) -> Option<CpuStats>,
    ) -> u8 {
        let periodo = agora.saturating_sub(self.quando);
        let (mut ligadas, mut ocioso) = (0u64, 0u64);
        for (i, antes) in self.ocioso.iter_mut().enumerate().take(cpus) {
            // `on_ns` zero: CPU que não ligou.
            let Some(s) = ler(i).filter(|s| s.on_ns != 0) else {
                continue;
            };
            let total = s.idle_at(agora);
            ligadas += 1;
            ocioso = ocioso.saturating_add(total.saturating_sub(*antes).min(periodo));
            *antes = total;
        }
        self.quando = agora;
        let todo = periodo.saturating_mul(ligadas);
        if todo == 0 {
            0
        } else {
            por_cento(todo - ocioso, todo)
        }
    }
}

/// Escreve em `buf` o `retrato` como tabela de uma linha (formato do token
/// `instantaneo`); devolve o tamanho.
#[must_use]
pub fn bloco(retrato: &Retrato, buf: &mut [u8]) -> Option<usize> {
    let colunas = u32::try_from(COLUNAS.len()).ok()?;
    let mut w = Writer::table(buf, colunas, 1);
    for nome in COLUNAS {
        w.name(nome);
    }
    for v in retrato.valores() {
        w.number(Number::int(v));
    }
    w.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ohud::Cell;
    use ohud::token::{Snapshot, decode};

    fn cpu(idle: bool, idle_ns: u64, on_ns: u64) -> CpuStats {
        CpuStats {
            idle,
            idle_ns,
            on_ns,
            switches: 0,
        }
    }

    #[test]
    fn carga_de_uma_ocupada_e_uma_ociosa() {
        let mut c = Carga::default();
        // Até 1000: a CPU 0 dormiu 600 e a 1 dorme desde 200.
        let v = [cpu(false, 600, 900), cpu(true, 0, 200)];
        assert_eq!(c.amostra(1000, 2, |i| v.get(i).copied()), 30);
        // No período seguinte a 0 não escreve (ocupada) e a 1 segue dormindo.
        assert_eq!(c.amostra(2000, 2, |i| v.get(i).copied()), 50);
    }

    #[test]
    fn cpu_desligada_nao_conta_e_sem_periodo_e_zero() {
        let mut c = Carga::default();
        let v = [cpu(false, 0, 500), cpu(false, 0, 0)];
        assert_eq!(c.amostra(1000, 2, |i| v.get(i).copied()), 100);
        assert_eq!(c.amostra(1000, 2, |i| v.get(i).copied()), 0);
        assert_eq!(c.amostra(2000, 0, |_| None), 0);
    }

    #[test]
    fn bloco_e_um_token_valido() {
        let r = Retrato {
            cpu: 7,
            memoria_usada: 3,
            memoria_total: 4,
            rede: Rede::EmClaro,
            dma_isolado: true,
            faltas_dma: 2,
            reiniciados: 1,
        };
        let mut buf = [0; BLOCO_BYTES];
        let n = bloco(&r, &mut buf).unwrap();
        let Ok(Snapshot::Table(t)) = decode(&buf[..n]) else {
            panic!("bloco recusado");
        };
        assert_eq!(t.columns, COLUNAS);
        let lidos: [i64; 6] = core::array::from_fn(|i| match t.rows[0][i] {
            Cell::Number(n) => n.mantissa,
            _ => -1,
        });
        assert_eq!(lidos, [7, 75, 3, 1, 2, 1]);
        // Os piores valores ainda cabem.
        let max = Retrato {
            faltas_dma: u32::MAX,
            reiniciados: u32::MAX,
            ..r
        };
        assert!(bloco(&max, &mut buf).is_some());
    }
}
