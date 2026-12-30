//! Testes do prazo e do veredito do boot de prova.

use kabi::boot::SLOT_A;

use super::*;

const S: u64 = NS_PER_SEC;
const PROVA: BootOrigin = BootOrigin {
    slot: SLOT_A,
    trial: true,
    number: 1,
    optboot: 1,
};

#[test]
fn prazo_so_no_boot_de_prova_por_slot() {
    assert_eq!(deadline(&PROVA, "", 5 * S), Some(185 * S));
    let confirmado = BootOrigin {
        trial: false,
        ..PROVA
    };
    assert_eq!(deadline(&confirmado, "", 5 * S), None);
    let solto = BootOrigin { slot: 0, ..PROVA };
    assert_eq!(deadline(&solto, "", 5 * S), None);
}

#[test]
fn prazo_da_linha_de_comando() {
    assert_eq!(deadline(&PROVA, "log=debug prova=30", S), Some(31 * S));
    // Zero ou ilegível: vale o padrão, nunca um reinício na hora.
    for ruim in ["prova=0", "prova=", "prova=x", "prova=-1"] {
        assert_eq!(deadline(&PROVA, ruim, 0), Some(180 * S), "{ruim}");
    }
    assert_eq!(
        deadline(&PROVA, "prova=18446744073709551615", S),
        Some(u64::MAX)
    );
}

#[test]
fn resgate_nao_tem_prazo() {
    assert_eq!(deadline(&PROVA, "rescue prova=30", 0), None);
    assert_eq!(deadline(&PROVA, "x=rescue", 0), Some(180 * S));
}

#[test]
fn vence_so_sem_confirmacao() {
    let prazo = Some(10 * S);
    assert_eq!(verdict(0, prazo, 10 * S - 1), Verdict::Wait);
    assert_eq!(verdict(0, prazo, 10 * S), Verdict::Expired);
    assert_eq!(verdict(0, None, u64::MAX), Verdict::Wait);
    // Confirmado, o prazo não vale mais, nem para quem confirma no fim.
    assert_eq!(verdict(BOOT_CONFIRMED, prazo, 0), Verdict::Confirmed);
    assert_eq!(verdict(BOOT_CONFIRMED, prazo, 99 * S), Verdict::Confirmed);
    // Bit desconhecido não confirma nada.
    assert_eq!(verdict(1 << 63, prazo, 10 * S), Verdict::Expired);
}

#[test]
fn reinicio_pedido_vale_sempre() {
    for bits in [BOOT_REBOOT, BOOT_REBOOT | BOOT_CONFIRMED] {
        assert_eq!(verdict(bits, None, 0), Verdict::Reboot);
        assert_eq!(verdict(bits, Some(1), 2), Verdict::Reboot);
    }
}
