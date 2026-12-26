#![allow(
    clippy::cast_possible_truncation,
    reason = "posições de um disco pequeno"
)]

use std::vec::Vec;

use optcrypt::secret::Secret;

use super::*;

/// Disco na memória com a chave do `keyd`.
#[derive(Clone)]
struct Memory {
    segments: Vec<Option<Vec<u8>>>,
    seed: [u8; 32],
    /// Sem `keyd`.
    locked: bool,
    /// Bytes que a próxima escrita ainda consegue gravar antes da queda.
    dies_after: Option<usize>,
}

impl Memory {
    fn new() -> Self {
        Self {
            segments: Vec::new(),
            seed: [7; 32],
            locked: false,
            dies_after: None,
        }
    }

    fn key(&self) -> Secret<32> {
        Secret::take(&mut self.seed.clone())
    }

    fn segment(&self, n: u64) -> &[u8] {
        self.segments[n as usize - 1].as_deref().unwrap()
    }

    fn segment_mut(&mut self, n: u64) -> &mut Vec<u8> {
        self.segments[n as usize - 1].as_mut().unwrap()
    }

    /// Onde começa e termina cada item do segmento `n`.
    fn items(&self, n: u64) -> Vec<(usize, usize)> {
        let data = self.segment(n);
        let mut at = 0;
        let mut items = Vec::new();
        while let Parsed::Item(i) = parse(&data[at..]) {
            items.push((at, at + i.len));
            at += i.len;
        }
        items
    }
}

impl Backend for Memory {
    fn newest(&mut self) -> Result<u64, Unavailable> {
        let n = self.segments.iter().rposition(Option::is_some);
        Ok(n.map_or(0, |n| n as u64 + 1))
    }

    fn read(&mut self, n: u64, offset: u64, buf: &mut [u8]) -> Result<Option<usize>, Unavailable> {
        let Some(Some(data)) = self.segments.get(n as usize - 1) else {
            return Ok(None);
        };
        let rest = &data[(offset as usize).min(data.len())..];
        let len = rest.len().min(buf.len());
        buf[..len].copy_from_slice(&rest[..len]);
        Ok(Some(len))
    }

    fn write(&mut self, n: u64, offset: u64, data: &[u8]) -> Result<(), Unavailable> {
        if self.segments.len() < n as usize {
            self.segments.resize(n as usize, None);
        }
        let file = self.segments[n as usize - 1].get_or_insert_default();
        let part = self.dies_after.map_or(data.len(), |k| k.min(data.len()));
        file.resize(offset as usize + part, 0);
        file[offset as usize..].copy_from_slice(&data[..part]);
        if self.dies_after.take().is_some() {
            return Err(Unavailable);
        }
        Ok(())
    }

    fn truncate(&mut self, n: u64, len: u64) -> Result<(), Unavailable> {
        self.segment_mut(n).truncate(len as usize);
        Ok(())
    }

    fn public_key(&mut self) -> Option<[u8; 32]> {
        (!self.locked).then(|| ed25519::public_key(&self.key()))
    }

    fn sign(&mut self, epoch: u64, first: u64, last: u64, head: &[u8; 32]) -> Option<[u8; 64]> {
        let message = audit_message(epoch, first, last, head);
        (!self.locked).then(|| ed25519::sign(&self.key(), &message))
    }
}

fn entry(n: u64) -> Entry<'static> {
    Entry {
        writer: 3,
        caller: 9,
        request: n,
        mono_ns: n,
        verdict: 2,
        labels: 1,
        args_hash: [n as u8; 32],
        writer_name: "policyd",
        caller_name: "ai-exec",
        tool: "files.trash",
        summary: "Mover para a lixeira: \"ação.txt\".",
        ..Entry::default()
    }
}

/// Um log de `n` registros com épocas de 3.
fn filled(n: u64) -> Memory {
    let mut disk = Memory::new();
    let (mut log, _) = Log::open(&mut disk, 0, 3).unwrap();
    for i in 1..=n {
        log.append(&mut disk, i, &entry(i)).unwrap();
    }
    disk
}

#[test]
fn grava_fecha_epocas_e_confere() {
    let mut disk = filled(8);
    let report = verify(&mut disk).unwrap();
    assert_eq!((report.entries, report.seals), (8, 2));
    assert_eq!((report.faults, report.unchecked), (0, 0));
    // O registro volta como foi gravado.
    let Parsed::Item(item) = parse(disk.segment(1)) else {
        panic!("sem item");
    };
    assert_eq!(item.body, Body::Entry(entry(1)));
    assert_eq!(item.seq, 1);
}

#[test]
fn reabrir_continua_a_cadeia() {
    let mut disk = filled(4);
    let (mut log, report) = Log::open(&mut disk, 100, 3).unwrap();
    assert_eq!(report.faults, 0);
    assert_eq!(log.append(&mut disk, 101, &entry(5)).unwrap(), 6);
    assert_eq!(verify(&mut disk).unwrap().faults, 0);
}

#[test]
fn qualquer_bit_trocado_e_pego() {
    // Duas épocas fechadas e uma aberta.
    let good = filled(8);
    for n in 1..=3 {
        for byte in 0..good.segment(n).len() {
            for bit in 0..8 {
                let mut bad = good.clone();
                bad.segment_mut(n)[byte] ^= 1 << bit;
                let report = verify(&mut bad).unwrap();
                assert!(report.faults > 0, "segmento {n}, byte {byte}, bit {bit}");
            }
        }
    }
}

#[test]
fn registro_removido_repetido_ou_trocado_e_pego() {
    let good = filled(8);
    for n in 1..=3 {
        let items = good.items(n);
        // O último item do último segmento é o fim do log: ver abaixo.
        let removable = items.len() - usize::from(n == 3);
        for &(from, to) in &items[..removable] {
            let mut bad = good.clone();
            bad.segment_mut(n).drain(from..to);
            assert!(verify(&mut bad).unwrap().faults > 0, "tirado {n}:{from}");
        }
        for &(from, to) in &items {
            let mut bad = good.clone();
            let copy = bad.segment(n)[from..to].to_vec();
            bad.segment_mut(n).splice(from..from, copy);
            assert!(verify(&mut bad).unwrap().faults > 0, "repetido {n}:{from}");
        }
    }
    let mut bad = good.clone();
    let [a, b, ..] = good.items(1)[..] else {
        panic!("poucos itens");
    };
    let data = good.segment(1);
    let swapped = [&data[b.0..b.1], &data[a.0..a.1], &data[b.1..]].concat();
    *bad.segment_mut(1) = swapped;
    assert!(verify(&mut bad).unwrap().faults > 0);
}

#[test]
fn segmento_removido_e_pego() {
    for n in [1, 2] {
        let mut bad = filled(8);
        bad.segments[n - 1] = None;
        let report = verify(&mut bad).unwrap();
        assert_eq!(report.first.map(|f| f.2), Some(Fault::Missing));
    }
}

#[test]
fn registro_reescrito_numa_epoca_fechada_e_pego_pela_assinatura() {
    let mut disk = filled(3);
    // Quem reescreve refaz os hashes da época inteira, mas não a assinatura.
    let items = disk.items(1);
    let Parsed::Item(seal) = parse(&disk.segment(1)[items[3].0..]) else {
        panic!("sem selo");
    };
    let Body::Seal(seal) = seal.body else {
        panic!("sem selo");
    };
    let mut forged = Vec::new();
    let mut prev = [0; 32];
    let bodies = [entry(1), entry(9), entry(3)].map(Body::Entry);
    for (i, body) in bodies.iter().chain([&Body::Seal(seal)]).enumerate() {
        let mut buf = [0; MAX_ITEM];
        let (len, hash) = encode(&mut buf, i as u64 + 1, &prev, body);
        forged.extend_from_slice(&buf[..len]);
        prev = hash;
    }
    *disk.segment_mut(1) = forged;
    let report = verify(&mut disk).unwrap();
    assert_eq!(report.first.map(|f| f.2), Some(Fault::Signature));
}

#[test]
fn queda_no_meio_da_escrita_nao_quebra_a_cadeia() {
    let mut buf = [0; MAX_ITEM];
    let (size, _) = encode(&mut buf, 1, &[0; 32], &Body::Entry(entry(5)));
    // Cai depois de cada byte do quinto registro, inclusive de nenhum.
    for part in 0..size {
        let mut disk = filled(4);
        let (mut log, _) = Log::open(&mut disk, 0, 3).unwrap();
        disk.dies_after = Some(part);
        assert_eq!(log.append(&mut disk, 1, &entry(5)), Err(Unavailable));
        assert!(log.lost());
        assert_eq!(log.append(&mut disk, 2, &entry(6)), Err(Unavailable));

        let (mut log, report) = Log::open(&mut disk, 10, 3).unwrap();
        assert_eq!(report.faults, u64::from(part > 0), "parte {part}");
        log.append(&mut disk, 11, &entry(6)).unwrap();
        let report = verify(&mut disk).unwrap();
        assert_eq!(report.faults, 0, "parte {part}");
        // Os quatro, o aviso do item pela metade e o novo.
        assert_eq!(report.entries, 5 + u64::from(part > 0));
    }
}

#[test]
fn queda_no_meio_do_selo_nao_quebra_a_cadeia() {
    let mut disk = filled(3);
    // Três registros e o selo, do qual só um pedaço ficou.
    let seal = disk.items(1)[3].0;
    disk.segment_mut(1).truncate(seal + 40);
    let (mut log, _) = Log::open(&mut disk, 2, 3).unwrap();
    log.append(&mut disk, 3, &entry(4)).unwrap();
    let report = verify(&mut disk).unwrap();
    assert_eq!((report.faults, report.seals), (0, 1));
}

#[test]
fn fim_adulterado_fica_e_o_log_segue_noutro_segmento() {
    let mut disk = filled(2);
    disk.segment_mut(1)[60] ^= 1;
    let before = disk.segment(1).to_vec();
    let (mut log, report) = Log::open(&mut disk, 10, 3).unwrap();
    assert_eq!(report.first.map(|f| f.2), Some(Fault::Corrupt));
    log.append(&mut disk, 11, &entry(3)).unwrap();
    assert_eq!(disk.segment(1), before);
    // A prova continua lá, e é o único defeito.
    let report = verify(&mut disk).unwrap();
    assert_eq!((report.faults, report.entries), (1, 2));
}

#[test]
fn sem_keyd_a_epoca_espera_e_fecha_depois() {
    let mut disk = Memory::new();
    disk.locked = true;
    let (mut log, _) = Log::open(&mut disk, 0, 3).unwrap();
    for i in 1..=5 {
        log.append(&mut disk, i, &entry(i)).unwrap();
    }
    assert_eq!(verify(&mut disk).unwrap().seals, 0);
    disk.locked = false;
    log.tick(&mut disk, 5);
    assert_eq!(
        verify(&mut disk).unwrap().seals,
        0,
        "cedo para pedir de novo"
    );
    log.tick(&mut disk, RETRY_NS + 5);
    let report = verify(&mut disk).unwrap();
    assert_eq!((report.seals, report.faults), (1, 0));
}

#[test]
fn a_epoca_fecha_em_uma_hora() {
    let mut disk = Memory::new();
    let (mut log, _) = Log::open(&mut disk, 0, EPOCH_ITEMS).unwrap();
    // Sem registro não há o que fechar.
    log.tick(&mut disk, 2 * EPOCH_NS);
    log.append(&mut disk, 2 * EPOCH_NS, &entry(1)).unwrap();
    log.tick(&mut disk, 3 * EPOCH_NS - 1);
    assert_eq!(verify(&mut disk).unwrap().seals, 0);
    log.tick(&mut disk, 3 * EPOCH_NS);
    assert_eq!(verify(&mut disk).unwrap().seals, 1);
}

#[test]
fn texto_grande_e_cortado_sem_partir_caractere() {
    let wide = "ç".repeat(400);
    let mut disk = Memory::new();
    let (mut log, _) = Log::open(&mut disk, 0, 3).unwrap();
    let big = Entry {
        writer_name: &wide,
        tool: &wide,
        summary: &wide,
        ..entry(1)
    };
    log.append(&mut disk, 1, &big).unwrap();
    let Parsed::Item(item) = parse(disk.segment(1)) else {
        panic!("sem item");
    };
    let Body::Entry(e) = item.body else {
        panic!("sem registro");
    };
    assert_eq!(e.writer_name.len(), 30);
    assert_eq!(e.summary.len(), format::MAX_SUMMARY);
}
