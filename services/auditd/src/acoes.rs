//! O que o `ai-exec` e o `fetchd` gravam depois de agir (T-885): o que
//! aconteceu com cada passo. A decisão já foi gravada pelo `policyd`; os dois
//! registros se ligam pelo hash dos argumentos.
//!
//! Nada aqui autoriza efeito, então o que o `auditd` não confirma espera numa
//! fila de até [`MAX_FILA`] registros (ADR 0086, item 10). O registro não leva
//! argumento nem resultado: nem caminho, nem URL, nem conteúdo.

use core::fmt::Write;

/// Registros que esperam o `auditd`.
pub const MAX_FILA: usize = 64;
/// A ferramenta do registro que diz quantos se perderam.
pub const PERDIDOS: &str = "audit.lost";

/// Como o passo terminou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fim {
    /// Aconteceu.
    Feito,
    /// Não aconteceu; o erro do contrato da ferramenta mais um, ou zero se
    /// não há código.
    Falhou(u8),
    /// O pedido saiu e não se sabe se aconteceu.
    Incerto,
}

/// Um passo que saiu do processo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Acao {
    /// Quando terminou, em ns desde o boot.
    pub at: u64,
    /// O badge de quem pediu o passo.
    pub caller: u64,
    /// O pedido do usuário, ou zero se quem grava não sabe.
    pub request: u64,
    /// Nome da ferramenta.
    pub tool: &'static str,
    /// Como terminou.
    pub fim: Fim,
    /// As etiquetas de origem somadas.
    pub labels: u8,
    /// O hash dos argumentos, o mesmo do registro do `policyd`.
    pub hash: [u8; 32],
    /// Só no registro [`PERDIDOS`]: quantos.
    pub perdidos: u64,
}

/// Espaço para o resumo de um registro.
pub struct Resumo {
    bytes: [u8; 64],
    len: usize,
}

impl Default for Resumo {
    fn default() -> Self {
        Self {
            bytes: [0; 64],
            len: 0,
        }
    }
}

impl Write for Resumo {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let fim = self.len + s.len();
        let destino = self.bytes.get_mut(self.len..fim).ok_or(core::fmt::Error)?;
        destino.copy_from_slice(s.as_bytes());
        self.len = fim;
        Ok(())
    }
}

impl Acao {
    /// O `Verdict` do contrato `audit.oidl`.
    #[must_use]
    pub const fn verdict(&self) -> u8 {
        match self.fim {
            Fim::Feito => 5,
            Fim::Falhou(_) => 6,
            Fim::Incerto => 7,
        }
    }

    /// O `reason` do contrato.
    #[must_use]
    pub const fn reason(&self) -> u8 {
        match self.fim {
            Fim::Falhou(codigo) => codigo,
            _ => 0,
        }
    }

    /// O resumo, escrito em `r`.
    pub fn resumo<'r>(&self, r: &'r mut Resumo) -> &'r str {
        r.len = 0;
        // Os textos cabem com folga.
        let _ = match self.fim {
            _ if self.perdidos > 0 => {
                write!(
                    r,
                    "{} registro(s) perdido(s): a fila encheu.",
                    self.perdidos
                )
            }
            Fim::Feito => r.write_str("executado"),
            Fim::Falhou(_) => r.write_str("falhou"),
            Fim::Incerto => r.write_str("sem resposta: pode ter acontecido"),
        };
        core::str::from_utf8(&r.bytes[..r.len]).unwrap_or_default()
    }
}

/// A fila, em círculo a partir de `primeiro`.
pub struct Fila {
    itens: [Option<Acao>; MAX_FILA],
    primeiro: usize,
    len: usize,
    perdidos: u64,
}

impl Default for Fila {
    fn default() -> Self {
        Self::new()
    }
}

impl Fila {
    /// A fila vazia.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            itens: [None; MAX_FILA],
            primeiro: 0,
            len: 0,
            perdidos: 0,
        }
    }

    /// Há o que gravar?
    #[must_use]
    pub const fn pendente(&self) -> bool {
        self.len > 0 || self.perdidos > 0
    }

    /// Põe `acao` no fim e grava o que puder. Com a fila cheia, ela é só
    /// contada.
    pub fn grava(&mut self, acao: Acao, envia: impl FnMut(&Acao) -> bool) {
        if self.len == MAX_FILA {
            self.perdidos = self.perdidos.saturating_add(1);
        } else {
            self.itens[(self.primeiro + self.len) % MAX_FILA] = Some(acao);
            self.len += 1;
        }
        self.descarrega(acao.at, envia);
    }

    /// Grava a fila na ordem, até o primeiro que falhar; depois, quantos não
    /// couberam. `envia` devolve `true` só com o registro confirmado.
    pub fn descarrega(&mut self, agora: u64, mut envia: impl FnMut(&Acao) -> bool) {
        while self.len > 0 {
            if let Some(acao) = &self.itens[self.primeiro]
                && !envia(acao)
            {
                return;
            }
            self.itens[self.primeiro] = None;
            self.primeiro = (self.primeiro + 1) % MAX_FILA;
            self.len -= 1;
        }
        if self.perdidos > 0 {
            let nota = Acao {
                at: agora,
                caller: 0,
                request: 0,
                tool: PERDIDOS,
                fim: Fim::Feito,
                labels: 0,
                hash: [0; 32],
                perdidos: self.perdidos,
            };
            if envia(&nota) {
                self.perdidos = 0;
            }
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn acao(request: u64) -> Acao {
        Acao {
            at: request,
            caller: 1,
            request,
            tool: "files.move",
            fim: Fim::Feito,
            labels: 0,
            hash: [7; 32],
            perdidos: 0,
        }
    }

    #[test]
    fn sem_o_auditd_espera_e_depois_grava_na_ordem() {
        let mut fila = Fila::new();
        for i in 0..3 {
            fila.grava(acao(i), |_| false);
        }
        assert!(fila.pendente());
        let mut gravados = Vec::new();
        fila.descarrega(9, |a| {
            gravados.push(a.request);
            true
        });
        assert_eq!(gravados, [0, 1, 2]);
        assert!(!fila.pendente());
    }

    #[test]
    fn fila_cheia_conta_os_perdidos() {
        let mut fila = Fila::new();
        for i in 0..MAX_FILA as u64 + 2 {
            fila.grava(acao(i), |_| false);
        }
        let mut gravados = Vec::new();
        fila.descarrega(9, |a| {
            gravados.push((
                a.tool,
                a.request,
                a.resumo(&mut Resumo::default()).to_string(),
            ));
            true
        });
        assert_eq!(gravados.len(), MAX_FILA + 1);
        assert_eq!(gravados[MAX_FILA - 1].1, MAX_FILA as u64 - 1);
        let (tool, _, resumo) = &gravados[MAX_FILA];
        assert_eq!(*tool, PERDIDOS);
        assert_eq!(resumo, "2 registro(s) perdido(s): a fila encheu.");
        assert!(!fila.pendente());
    }

    #[test]
    fn para_no_primeiro_que_falha_sem_perder_nada() {
        let mut fila = Fila::new();
        fila.grava(acao(1), |_| false);
        fila.grava(acao(2), |a| a.request == 1);
        let mut resto = Vec::new();
        fila.descarrega(9, |a| {
            resto.push(a.request);
            true
        });
        assert_eq!(resto, [2]);
    }

    #[test]
    fn o_fim_vai_no_verdict_e_no_motivo() {
        let falhou = Acao {
            fim: Fim::Falhou(3),
            ..acao(1)
        };
        assert_eq!((falhou.verdict(), falhou.reason()), (6, 3));
        assert_eq!(falhou.resumo(&mut Resumo::default()), "falhou");
        let incerto = Acao {
            fim: Fim::Incerto,
            ..acao(1)
        };
        assert_eq!((incerto.verdict(), incerto.reason()), (7, 0));
    }
}
