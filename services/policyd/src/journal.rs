//! Entre as decisões e o `auditd` (T-836; ADR 0086, item 10): o que não
//! autoriza efeito e não pôde ser gravado espera numa fila de até
//! [`MAX_QUEUE`] registros. O que autoriza não espera: sem o registro
//! confirmado, o passo é negado.

use core::fmt::Write;

use opl::Labels;

use crate::summary::Summary;
use crate::{Record, Verdict};

/// Registros que esperam o `auditd`.
pub const MAX_QUEUE: usize = 64;
/// Bytes de um nome de ferramenta no contrato.
const MAX_TOOL: usize = 63;
/// A ferramenta do registro que diz quantos se perderam.
pub const LOST_TOOL: &str = "audit.lost";

/// Quem grava de fato.
pub trait Sink {
    /// Grava `r`, decidido em `at`; `true` só com o registro confirmado.
    fn append(&mut self, r: &Record<'_>, at: u64) -> bool;
}

/// Um registro à espera.
#[derive(Clone, Copy)]
struct Queued {
    at: u64,
    caller: u64,
    request: u64,
    tool: [u8; MAX_TOOL],
    tool_len: usize,
    verdict: Verdict,
    labels: Labels,
    hash: [u8; 32],
    summary: Summary,
}

impl Queued {
    const EMPTY: Self = Self {
        at: 0,
        caller: 0,
        request: 0,
        tool: [0; MAX_TOOL],
        tool_len: 0,
        verdict: Verdict::Free,
        labels: Labels::NONE,
        hash: [0; 32],
        summary: Summary::EMPTY,
    };

    fn record(&self) -> Record<'_> {
        Record {
            caller: self.caller,
            request: self.request,
            tool: core::str::from_utf8(&self.tool[..self.tool_len]).unwrap_or_default(),
            verdict: self.verdict,
            labels: self.labels,
            hash: self.hash,
            summary: self.summary.text(),
        }
    }
}

/// A fila, em círculo a partir de `first`.
pub struct Journal {
    queue: [Queued; MAX_QUEUE],
    first: usize,
    len: usize,
    /// Registros que não couberam e ainda não foram anotados.
    lost: u64,
}

impl Default for Journal {
    fn default() -> Self {
        Self::new()
    }
}

impl Journal {
    /// A fila vazia.
    #[must_use]
    #[allow(clippy::large_stack_arrays, reason = "o serviço a guarda num estático")]
    pub const fn new() -> Self {
        Self {
            queue: [Queued::EMPTY; MAX_QUEUE],
            first: 0,
            len: 0,
            lost: 0,
        }
    }

    /// Grava `r`; se não dá e ele não autoriza nada, guarda para depois.
    /// `true` só com o registro confirmado agora.
    pub fn record(&mut self, r: &Record<'_>, now: u64, sink: &mut dyn Sink) -> bool {
        if sink.append(r, now) {
            return true;
        }
        if matches!(
            r.verdict,
            Verdict::Free | Verdict::Denied(_) | Verdict::Misused
        ) {
            self.push(r, now);
        }
        false
    }

    fn push(&mut self, r: &Record<'_>, at: u64) {
        if self.len == MAX_QUEUE {
            self.lost = self.lost.saturating_add(1);
            return;
        }
        let mut q = Queued {
            at,
            caller: r.caller,
            request: r.request,
            verdict: r.verdict,
            labels: r.labels,
            hash: r.hash,
            ..Queued::EMPTY
        };
        let mut end = r.tool.len().min(MAX_TOOL);
        while !r.tool.is_char_boundary(end) {
            end -= 1;
        }
        q.tool[..end].copy_from_slice(&r.tool.as_bytes()[..end]);
        q.tool_len = end;
        // O resumo de um registro já cabe num `Summary`.
        let _ = q.summary.write_str(r.summary);
        self.queue[(self.first + self.len) % MAX_QUEUE] = q;
        self.len += 1;
    }

    /// Há o que gravar?
    #[must_use]
    pub const fn pending(&self) -> bool {
        self.len > 0 || self.lost > 0
    }

    /// Grava até `max` registros da fila, na ordem, parando no primeiro que
    /// falhar. Depois deles anota quantos não couberam.
    pub fn flush(&mut self, now: u64, max: usize, sink: &mut dyn Sink) {
        for _ in 0..max {
            if self.len > 0 {
                let q = &self.queue[self.first];
                if !sink.append(&q.record(), q.at) {
                    return;
                }
                self.first = (self.first + 1) % MAX_QUEUE;
                self.len -= 1;
            } else if self.lost > 0 {
                let mut text = Summary::EMPTY;
                let lost = self.lost;
                let _ = write!(text, "{lost} registro(s) perdido(s): a fila encheu.");
                let note = Record {
                    caller: 0,
                    request: 0,
                    tool: LOST_TOOL,
                    verdict: Verdict::Free,
                    labels: Labels::NONE,
                    hash: [0; 32],
                    summary: text.text(),
                };
                if !sink.append(&note, now) {
                    return;
                }
                self.lost = 0;
            } else {
                return;
            }
        }
    }
}
