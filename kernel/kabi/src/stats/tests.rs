use super::{CpuStats, HEADER_BYTES, MAX_RECORDS, RECORD_BYTES, record_offset};

#[test]
fn registros_cabem_numa_pagina() {
    assert_eq!((HEADER_BYTES, RECORD_BYTES, MAX_RECORDS), (32, 32, 127));
    assert_eq!(record_offset(0), Some(32));
    assert_eq!(record_offset(126), Some(4096 - 32));
    assert_eq!(record_offset(127), None);
    assert_eq!(record_offset(usize::MAX), None);
}

#[test]
fn registro_ida_e_volta() {
    let s = CpuStats {
        idle: true,
        idle_ns: 0x1_0000_0002,
        on_ns: 0x3_0000_0004,
        switches: 0x5_0000_0006,
    };
    let words = s.to_words(8);
    assert_eq!(words, [8, 1, 2, 1, 4, 3, 6, 5]);
    assert_eq!(CpuStats::from_words(&words), Some(s));
}

#[test]
fn registro_no_meio_da_escrita_e_recusado() {
    let mut words = CpuStats::default().to_words(8);
    words[0] = 9;
    assert_eq!(CpuStats::from_words(&words), None);
}

#[test]
fn ocioso_ate_agora_conta_so_a_cpu_que_dorme() {
    let mut s = CpuStats {
        idle: true,
        idle_ns: 100,
        on_ns: 1000,
        switches: 0,
    };
    assert_eq!(s.idle_at(1500), 600);
    // Relógio lido antes da escrita: não anda para trás.
    assert_eq!(s.idle_at(900), 100);
    s.idle = false;
    assert_eq!(s.idle_at(1500), 100);
}
