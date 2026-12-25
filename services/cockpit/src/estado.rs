//! O estado do sistema que o Repouso mostra. Tudo vem de leituras locais
//! (ADR 0041, item 9); o `binário` preenche, o desenho só lê.

use alloc::string::String;
use core::fmt::Write;
use ohud::{Cell, Rows};

/// A rede, como o `statd` a publica; a ordem é a dos códigos da coluna
/// `rede` do `Feed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rede {
    /// Sem `netd`, sem dispositivo ou sem endereço.
    Desconectada,
    /// Com endereço e DNS seguro (`DoT`).
    Segura,
    /// Com endereço, mas sem consulta de nomes.
    SemDns,
    /// Com endereço e DNS em claro.
    EmClaro,
}

impl Rede {
    pub(crate) const TODAS: [Self; 4] = [
        Self::Desconectada,
        Self::Segura,
        Self::SemDns,
        Self::EmClaro,
    ];

    /// O que aparece na tela.
    #[must_use]
    pub const fn texto(self) -> &'static str {
        match self {
            Self::Desconectada => "Rede desconectada",
            Self::Segura => "Rede com DNS seguro",
            Self::SemDns => "Rede sem DNS",
            Self::EmClaro => "Rede com DNS em claro",
        }
    }
}

/// Um retrato do sistema.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Estado {
    /// CPUs ligadas.
    pub cpus: u32,
    /// Carga média das CPUs, em por cento (0 a 100).
    pub cpu: u8,
    /// Memória em uso, em por cento (0 a 100).
    pub ram: u8,
    /// A rede.
    pub rede: Rede,
    /// Há IOMMU isolando o DMA (ADR 0044, item 5).
    pub dma_isolado: bool,
    /// Minuto do dia em UTC; `None` sem hora válida no boot.
    pub minuto: Option<u16>,
}

impl Estado {
    /// Passa para o retrato a linha que o `statd` manda no `Feed` (ADR 0089).
    /// `false`, sem mudar nada, se faltar coluna ou o número não couber.
    pub fn aplicar(&mut self, tabela: &Rows) -> bool {
        let numero = |nome: &str| {
            let i = tabela.columns.iter().position(|c| c == nome)?;
            match tabela.rows.first()?.get(i)? {
                Cell::Number(n) if n.scale == 0 => u8::try_from(n.mantissa).ok(),
                _ => None,
            }
        };
        let cento = |nome| numero(nome).filter(|&v| v <= 100);
        let rede = numero("rede").and_then(|r| Rede::TODAS.get(usize::from(r)));
        let (Some(cpu), Some(ram), Some(&rede), Some(dma)) =
            (cento("cpu"), cento("memoria"), rede, numero("dma_isolado"))
        else {
            return false;
        };
        (self.cpu, self.ram, self.rede, self.dma_isolado) = (cpu, ram, rede, dma != 0);
        true
    }

    /// Linha do registro (cabe em 64 bytes) com o retrato que está na tela.
    #[must_use]
    pub fn linha(&self) -> String {
        let mut s = String::new();
        let rede = Rede::TODAS
            .iter()
            .position(|&r| r == self.rede)
            .unwrap_or(0);
        let _ = write!(
            s,
            "c={} u={} r={} n={rede} d={}",
            self.cpus,
            self.cpu,
            self.ram,
            u8::from(self.dma_isolado)
        );
        if let Some(m) = self.minuto {
            let _ = write!(s, " h={m}");
        }
        s
    }

    /// O inverso de [`Estado::linha`].
    #[must_use]
    pub fn ler(linha: &str) -> Option<Self> {
        let mut campos = linha.split_whitespace();
        let mut campo = |k: &str| -> Option<u32> { campos.next()?.strip_prefix(k)?.parse().ok() };
        let cpus = campo("c=")?;
        let cpu = u8::try_from(campo("u=")?).ok().filter(|&u| u <= 100)?;
        let ram = u8::try_from(campo("r=")?).ok().filter(|&r| r <= 100)?;
        let rede = *Rede::TODAS.get(campo("n=")? as usize)?;
        let dma_isolado = campo("d=")? != 0;
        let minuto = campo("h=").and_then(|m| u16::try_from(m).ok());
        Some(Self {
            cpus,
            cpu,
            ram,
            rede,
            dma_isolado,
            minuto,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linha_vai_e_volta() {
        for (rede, minuto) in [(Rede::Desconectada, None), (Rede::EmClaro, Some(1439))] {
            let e = Estado {
                cpus: 4,
                cpu: 100,
                ram: 100,
                rede,
                dma_isolado: false,
                minuto,
            };
            let l = e.linha();
            assert!(l.len() < 40, "{l}");
            assert_eq!(Estado::ler(&l), Some(e));
        }
        assert_eq!(Estado::ler("c=1 u=1 r=101 n=0 d=0"), None);
        assert_eq!(Estado::ler("c=1 u=1 r=1 n=9 d=0"), None);
        assert_eq!(Estado::ler("c=1 u=101 r=1 n=0 d=0"), None);
    }

    #[test]
    fn linha_do_statd() {
        let tabela = |valores: [i64; 4]| Rows {
            columns: ["cpu", "memoria", "rede", "dma_isolado"]
                .map(String::from)
                .to_vec(),
            rows: alloc::vec![valores.map(|v| Cell::Number(ohud::Number::int(v))).to_vec()],
        };
        let mut e = Estado::ler("c=2 u=0 r=0 n=0 d=0").unwrap();
        assert!(e.aplicar(&tabela([37, 41, 3, 1])));
        assert_eq!(
            (e.cpus, e.cpu, e.ram, e.rede, e.dma_isolado),
            (2, 37, 41, Rede::EmClaro, true)
        );
        let antes = e;
        for ruim in [[101, 1, 0, 0], [1, -1, 0, 0], [1, 1, 4, 0]] {
            assert!(!e.aplicar(&tabela(ruim)), "{ruim:?}");
        }
        assert_eq!(e, antes);
    }
}
