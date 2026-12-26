//! A soma das cotas da imagem (T-888). Cada serviço recebe o `mem:quota` do
//! manifesto na partida, tirado do que o `root` dá ao `svcmgr`. Soma maior só
//! aparecia no boot, como "não partiu: `QuotaExceeded`" ou um serviço que some,
//! e só nos cenários com todos os serviços; aqui ela para o build e diz
//! quanto passou.

use std::fs;
use std::path::PathBuf;

use crate::Result;

const ROOT: &str = include_str!("../../services/root/src/main.rs");
/// O que o próprio `svcmgr` gasta da cota dele, em KiB: 3 MiB medidos com
/// todos os serviços no ar.
const SVCMGR_KIB: u64 = 3 << 10;

/// O `SVCMGR_QUOTA` do `root`, em KiB.
fn svcmgr_quota() -> Result<u64> {
    ROOT.split_once("const SVCMGR_QUOTA: u64 = ")
        .and_then(|(_, r)| r.split_once(" << 20;"))
        .and_then(|(n, _)| n.parse::<u64>().ok())
        .map(|mib| mib << 10)
        .ok_or_else(|| "services/root sem SVCMGR_QUOTA em MiB".into())
}

/// O `mem:quota` de um manifesto, em KiB.
fn quota(manifesto: &str) -> Option<u64> {
    let (_, r) = manifesto.split_once("\"mem:quota:")?;
    let (valor, _) = r.split_once('"')?;
    if let Some(n) = valor.strip_suffix("MiB") {
        return n.parse::<u64>().ok()?.checked_mul(1 << 10);
    }
    valor.strip_suffix("KiB")?.parse().ok()
}

fn cabe(soma: u64, cota: u64) -> Result {
    if soma + SVCMGR_KIB <= cota {
        return Ok(());
    }
    Err(format!(
        "as cotas dos manifestos somam {soma} KiB e cabem {} KiB (SVCMGR_QUOTA menos {SVCMGR_KIB} \
         KiB do próprio svcmgr): meça e reduza alguma antes de subir SVCMGR_QUOTA, que a RAM da \
         máquina de 512 MiB limita (T-888)",
        cota.saturating_sub(SVCMGR_KIB)
    ))
}

/// Confere que as cotas dos manifestos `inputs` cabem na do `svcmgr`, todos
/// no ar ao mesmo tempo.
pub fn confere(inputs: &[PathBuf]) -> Result {
    let mut soma = 0;
    for p in inputs {
        let texto = fs::read_to_string(p).map_err(|e| format!("lendo {}: {e}", p.display()))?;
        soma += quota(&texto).ok_or_else(|| format!("{}: sem mem:quota", p.display()))?;
    }
    let cota = svcmgr_quota()?;
    cabe(soma, cota)?;
    println!("xtask: cotas dos manifestos: {soma} KiB dos {cota} KiB do svcmgr");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_mib_e_kib() {
        let manifesto = |v: &str| format!("# \nneeds = [\"kernel:debug\", \"mem:quota:{v}\"]\n");
        assert_eq!(quota(&manifesto("24MiB")), Some(24 << 10));
        assert_eq!(quota(&manifesto("768KiB")), Some(768));
        assert_eq!(quota(&manifesto("2GiB")), None);
        assert_eq!(quota("needs = [\"mem:pages:62MiB?\"]"), None);
    }

    #[test]
    fn a_soma_deixa_lugar_ao_svcmgr() {
        let cota = svcmgr_quota().unwrap();
        assert!(cabe(cota - SVCMGR_KIB, cota).is_ok());
        assert!(cabe(cota - SVCMGR_KIB + 1, cota).is_err());
    }
}
