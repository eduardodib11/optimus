//! O estado do sistema que o Repouso mostra. Tudo vem de leituras locais
//! (ADR 0041, item 9); o `binário` preenche, o desenho só lê.

use alloc::string::String;
use core::fmt::Write;

/// A rede, como o `netd` a relata.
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
    /// CPUs ligadas. A carga não aparece: o kernel ainda não a publica.
    pub cpus: u32,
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
            "c={} r={} n={rede} d={}",
            self.cpus,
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
        let ram = u8::try_from(campo("r=")?).ok().filter(|&r| r <= 100)?;
        let rede = *Rede::TODAS.get(campo("n=")? as usize)?;
        let dma_isolado = campo("d=")? != 0;
        let minuto = campo("h=").and_then(|m| u16::try_from(m).ok());
        Some(Self {
            cpus,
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
                ram: 100,
                rede,
                dma_isolado: false,
                minuto,
            };
            let l = e.linha();
            assert!(l.len() < 40, "{l}");
            assert_eq!(Estado::ler(&l), Some(e));
        }
        assert_eq!(Estado::ler("c=1 r=101 n=0 d=0"), None);
        assert_eq!(Estado::ler("c=1 r=1 n=9 d=0"), None);
    }
}
