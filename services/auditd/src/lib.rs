//! `auditd` (T-836; ADR 0086, itens 9 e 10): o registro somente-anexo das
//! decisões sobre os passos da IA. Aqui fica tudo o que não toca no kernel,
//! testado no host: a cadeia, as épocas, a conferência e a recuperação.
//!
//! O log são segmentos numerados a partir de 1, um por época. Cada item leva o
//! hash do anterior ([`format`]), inclusive de um segmento para o outro. Uma
//! época fecha com um selo assinado pelo `keyd` a cada [`EPOCH_ITEMS`]
//! registros ou uma hora; o segmento seguinte começa depois dele.
//!
//! O que a conferência pega: bit trocado, registro ou segmento removido,
//! repetido ou reordenado. O que não pega: o fim do log apagado sem deixar
//! nada depois (o contador anti-rollback espera o TPM, M10) e, enquanto a
//! época está aberta, quem reescreve os registros dela e refaz os hashes.
//! Uma queda no meio de uma escrita deixa um item pela metade, que a abertura
//! seguinte descarta e anota.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod acoes;
pub mod format;

use format::{Body, Entry, MAX_ITEM, Parsed, Seal, encode, parse};
use optcrypt::ed25519;
use optcrypt::keyring::audit_message;

/// Registros por época (ADR 0086, item 9).
pub const EPOCH_ITEMS: u64 = 1024;
/// Duração máxima de uma época.
pub const EPOCH_NS: u64 = 3_600_000_000_000;
/// Espera depois de o `keyd` não assinar.
pub const RETRY_NS: u64 = 10_000_000_000;
/// Nome com que o `auditd` assina os próprios avisos no log.
pub const SELF_NAME: &str = "auditd";
/// Bytes lidos do disco de cada vez: cabe qualquer item inteiro.
const WINDOW: usize = 2 * MAX_ITEM;

/// O disco ou o `keyd` não responderam: nada se sabe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unavailable;

/// Onde o log mora e quem o assina.
#[allow(clippy::missing_errors_doc, reason = "todo erro é `Unavailable`")]
pub trait Backend {
    /// O maior número de segmento que existe; 0 se não há nenhum.
    fn newest(&mut self) -> Result<u64, Unavailable>;
    /// Lê de `offset` até encher `buf` ou o segmento acabar. `None`: o
    /// segmento não existe.
    fn read(
        &mut self,
        segment: u64,
        offset: u64,
        buf: &mut [u8],
    ) -> Result<Option<usize>, Unavailable>;
    /// Grava `data` em `offset`, criando o segmento. Só volta com o dado no
    /// disco.
    fn write(&mut self, segment: u64, offset: u64, data: &[u8]) -> Result<(), Unavailable>;
    /// Corta o segmento em `len` bytes.
    fn truncate(&mut self, segment: u64, len: u64) -> Result<(), Unavailable>;
    /// A chave pública das épocas, se o `keyd` a dá.
    fn public_key(&mut self) -> Option<[u8; 32]>;
    /// Assina o fecho da época (ver [`audit_message`]).
    fn sign(&mut self, epoch: u64, first: u64, last: u64, head: &[u8; 32]) -> Option<[u8; 64]>;
}

/// O que há de errado num segmento.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Item pela metade no fim.
    Torn,
    /// Item adulterado.
    Corrupt,
    /// O item não segue o anterior: falta, sobra ou trocou de lugar.
    Chain,
    /// Selo que não descreve o segmento, ou item depois do selo.
    Order,
    /// Assinatura que não confere.
    Signature,
    /// Segmento inteiro sumiu.
    Missing,
    /// Segmento que não é o último e não foi fechado.
    Unsealed,
}

/// O resultado de uma conferência.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Registros íntegros.
    pub entries: u64,
    /// Selos encontrados.
    pub seals: u64,
    /// Selos cuja assinatura não deu para conferir, por falta da chave.
    pub unchecked: u64,
    /// Defeitos achados, no máximo um `Torn`, `Corrupt`, `Chain` ou `Missing`
    /// por segmento.
    pub faults: u64,
    /// O primeiro defeito: segmento, posição e tipo.
    pub first: Option<(u64, u64, Fault)>,
}

impl Report {
    fn fault(&mut self, segment: u64, offset: u64, fault: Fault) {
        self.faults += 1;
        self.first.get_or_insert((segment, offset, fault));
    }
}

/// O último item íntegro da cadeia.
#[derive(Clone, Copy, Debug, Default)]
struct Head {
    seq: u64,
    hash: [u8; 32],
}

/// Como um segmento terminou.
#[derive(Clone, Copy, Default)]
struct Segment {
    /// Bytes íntegros.
    len: u64,
    /// `seq` do primeiro item.
    first: u64,
    entries: u64,
    sealed: bool,
    torn: bool,
    /// Daqui em diante nada se lê.
    broken: bool,
}

/// Percorre o segmento `n`. `chain` é o item de que o primeiro tem de vir;
/// `None` depois de um defeito, quando se aceita o que vier.
fn scan<B: Backend>(
    disk: &mut B,
    n: u64,
    key: Option<&[u8; 32]>,
    chain: &mut Option<Head>,
    last_good: &mut Head,
    report: &mut Report,
) -> Result<Segment, Unavailable> {
    let mut seg = Segment::default();
    let mut window = [0; WINDOW];
    loop {
        let Some(got) = disk.read(n, seg.len, &mut window)? else {
            report.fault(n, 0, Fault::Missing);
            seg.broken = true;
            break;
        };
        if got == 0 {
            break;
        }
        let item = match parse(&window[..got]) {
            Parsed::Item(item) => item,
            Parsed::Short => {
                seg.torn = true;
                report.fault(n, seg.len, Fault::Torn);
                break;
            }
            Parsed::Corrupt => {
                seg.broken = true;
                report.fault(n, seg.len, Fault::Corrupt);
                break;
            }
        };
        if chain.is_some_and(|h| item.seq != h.seq.wrapping_add(1) || item.prev != h.hash) {
            seg.broken = true;
            report.fault(n, seg.len, Fault::Chain);
            break;
        }
        if seg.sealed {
            seg.broken = true;
            report.fault(n, seg.len, Fault::Order);
            break;
        }
        if seg.len == 0 {
            seg.first = item.seq;
        }
        match item.body {
            Body::Entry(_) => {
                seg.entries += 1;
                report.entries += 1;
            }
            Body::Seal(s) => {
                seg.sealed = true;
                report.seals += 1;
                let last = item.seq.wrapping_sub(1);
                if (s.epoch, s.first, s.last) != (n, seg.first, last) || seg.entries == 0 {
                    report.fault(n, seg.len, Fault::Order);
                }
                let message = audit_message(s.epoch, s.first, s.last, &item.prev);
                match key {
                    Some(key) if !ed25519::verify(key, &message, &s.signature) => {
                        report.fault(n, seg.len, Fault::Signature);
                    }
                    Some(_) => {}
                    None => report.unchecked += 1,
                }
            }
        }
        seg.len += item.len as u64;
        *last_good = Head {
            seq: item.seq,
            hash: item.hash,
        };
        *chain = Some(*last_good);
    }
    if seg.broken {
        *chain = None;
    }
    Ok(seg)
}

/// O log conferido: o relatório e o ponto onde ele termina.
struct Checked {
    report: Report,
    newest: u64,
    tail: Segment,
    head: Head,
}

fn check<B: Backend>(disk: &mut B) -> Result<Checked, Unavailable> {
    let key = disk.public_key();
    let newest = disk.newest()?;
    let mut report = Report::default();
    let mut chain = Some(Head::default());
    let mut head = Head::default();
    let mut tail = Segment::default();
    for n in 1..=newest {
        tail = scan(disk, n, key.as_ref(), &mut chain, &mut head, &mut report)?;
        if n != newest && !tail.sealed && !tail.torn && !tail.broken {
            report.fault(n, tail.len, Fault::Unsealed);
        }
    }
    Ok(Checked {
        report,
        newest,
        tail,
        head,
    })
}

/// Confere o log inteiro, sem mudar nada.
///
/// # Errors
/// [`Unavailable`] se o disco não respondeu.
pub fn verify<B: Backend>(disk: &mut B) -> Result<Report, Unavailable> {
    check(disk).map(|c| c.report)
}

/// O log aberto para escrita.
pub struct Log {
    head: Head,
    /// O segmento aberto, onde ele termina, o primeiro `seq` e quantos
    /// registros tem.
    segment: u64,
    len: u64,
    first: u64,
    entries: u64,
    /// Quando o segmento aberto começou a contar a hora.
    since: u64,
    /// Antes disto não se pede outra assinatura.
    retry_at: u64,
    /// Registros por época.
    limit: u64,
    /// Uma escrita falhou: não se sabe o que ficou no disco, e só abrir de
    /// novo resolve.
    lost: bool,
}

impl Log {
    /// Confere o log, descarta um item pela metade no fim e anota no próprio
    /// log o que achou de errado. Um fim adulterado fica como está, e os
    /// registros seguem num segmento novo.
    ///
    /// # Errors
    /// [`Unavailable`] se o disco não respondeu.
    pub fn open<B: Backend>(
        disk: &mut B,
        now: u64,
        limit: u64,
    ) -> Result<(Self, Report), Unavailable> {
        let c = check(disk)?;
        let mut log = Self {
            head: c.head,
            segment: c.newest.max(1),
            len: c.tail.len,
            first: c.tail.first,
            entries: c.tail.entries,
            since: now,
            retry_at: 0,
            limit,
            lost: false,
        };
        if c.tail.broken || c.tail.sealed {
            if c.tail.torn {
                disk.truncate(log.segment, log.len)?;
            }
            log.next_segment();
        } else if c.tail.torn {
            disk.truncate(log.segment, log.len)?;
        }
        if let Some((segment, _, fault)) = c.report.first {
            let mut text = Text::default();
            text.say(format_args!(
                "{} defeito(s) no registro; o primeiro no segmento {segment}: {fault:?}",
                c.report.faults
            ));
            let alert = Entry {
                mono_ns: now,
                writer_name: SELF_NAME,
                tool: "audit.fault",
                summary: text.get(),
                ..Entry::default()
            };
            log.append(disk, now, &alert)?;
        }
        Ok((log, c.report))
    }

    const fn next_segment(&mut self) {
        self.segment += 1;
        self.len = 0;
        self.first = 0;
        self.entries = 0;
    }

    fn put<B: Backend>(&mut self, disk: &mut B, body: &Body<'_>) -> Result<u64, Unavailable> {
        if self.lost {
            return Err(Unavailable);
        }
        let mut item = [0; MAX_ITEM];
        let seq = self.head.seq + 1;
        let (len, hash) = encode(&mut item, seq, &self.head.hash, body);
        if let Err(e) = disk.write(self.segment, self.len, &item[..len]) {
            self.lost = true;
            return Err(e);
        }
        self.head = Head { seq, hash };
        self.len += len as u64;
        Ok(seq)
    }

    /// Grava `entry` e devolve o número dele. Só devolve com o registro no
    /// disco.
    ///
    /// # Errors
    /// [`Unavailable`]: o registro pode ou não ter ficado.
    pub fn append<B: Backend>(
        &mut self,
        disk: &mut B,
        now: u64,
        entry: &Entry<'_>,
    ) -> Result<u64, Unavailable> {
        let empty = self.entries == 0;
        let seq = self.put(disk, &Body::Entry(*entry))?;
        if empty {
            self.first = seq;
            self.since = now;
        }
        self.entries += 1;
        self.tick(disk, now);
        Ok(seq)
    }

    /// Fecha a época se já é hora. Sem assinatura, ela continua aberta.
    pub fn tick<B: Backend>(&mut self, disk: &mut B, now: u64) {
        let old = now.saturating_sub(self.since) >= EPOCH_NS;
        if self.lost || self.entries == 0 || now < self.retry_at {
            return;
        }
        if self.entries < self.limit && !old {
            return;
        }
        let (first, last) = (self.first, self.head.seq);
        let Some(signature) = disk.sign(self.segment, first, last, &self.head.hash) else {
            self.retry_at = now.saturating_add(RETRY_NS);
            return;
        };
        let seal = Seal {
            epoch: self.segment,
            first,
            last,
            signature,
        };
        if self.put(disk, &Body::Seal(seal)).is_ok() {
            self.next_segment();
        }
    }

    /// O número do segmento aberto: o das épocas fechadas é menor.
    #[must_use]
    pub const fn segment(&self) -> u64 {
        self.segment
    }

    /// Uma escrita falhou e o log tem de ser aberto de novo.
    #[must_use]
    pub const fn lost(&self) -> bool {
        self.lost
    }
}

/// Um texto curto montado sem heap.
#[derive(Clone, Copy)]
struct Text {
    bytes: [u8; 160],
    len: usize,
}

impl Default for Text {
    fn default() -> Self {
        Self {
            bytes: [0; 160],
            len: 0,
        }
    }
}

impl core::fmt::Write for Text {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let s = format::clip(s, self.bytes.len() - self.len);
        self.bytes[self.len..self.len + s.len()].copy_from_slice(s.as_bytes());
        self.len += s.len();
        Ok(())
    }
}

impl Text {
    fn say(&mut self, args: core::fmt::Arguments<'_>) {
        let _ = core::fmt::write(self, args);
    }

    fn get(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests;
