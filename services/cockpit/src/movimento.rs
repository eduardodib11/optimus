//! Movimento e parada (T-878; ADR 0091, itens 3 e 11): quando algo se mexe no
//! núcleo e a que ritmo. Movimento quer dizer trabalho: sem tarefa só os
//! meridianos giram, a 10 quadros por segundo, e param depois de 2 minutos sem
//! entrada; com a IA ativa a atividade gira e a esfera pulsa. Com pedido aberto
//! na Faixa, ou com redução de movimento, nada se mexe. No Lite o Repouso é
//! parado e a atividade vai a até 10 quadros por segundo.

use alloc::string::String;

use forge::TURN;

/// Período de um quadro sem tarefa, e de todo quadro no Lite.
pub const LENTO_NS: u64 = 100_000_000;
/// Período com a IA ativa, fora do Lite.
pub const RAPIDO_NS: u64 = 33_333_333;
/// Sem entrada por este tempo, os meridianos param.
pub const OCIOSO_NS: u64 = 120_000_000_000;
/// A fase volta a zero aqui: 24 s é uma volta dos meridianos e um número
/// inteiro de voltas da atividade e de pulsos.
const CICLO_MS: u32 = 24_000;
/// Uma volta dos arcos de atividade e um pulso da esfera.
const VOLTA_MS: u32 = 4_000;
const PULSO_MS: u32 = 1_200;

/// O que a IA está fazendo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Atividade {
    /// Sem tarefa.
    #[default]
    Nenhuma,
    /// Ouvindo o usuário.
    Ouvindo,
    /// Pensando.
    Pensando,
    /// Executando uma ação.
    Executando,
}

impl Atividade {
    /// O texto que substitui o movimento na redução de movimento.
    #[must_use]
    pub const fn texto(self) -> Option<&'static str> {
        match self {
            Self::Nenhuma => None,
            Self::Ouvindo => Some("Ouvindo"),
            Self::Pensando => Some("Pensando"),
            Self::Executando => Some("Executando"),
        }
    }
}

/// O estado do movimento.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Movimento {
    /// O que a IA faz agora.
    pub atividade: Atividade,
    /// Redução de movimento (acessibilidade).
    pub reduzido: bool,
    /// O usuário já ligou ou desligou a redução: o guardado não a troca.
    pub escolhido: bool,
    /// Há pedido aberto na Faixa de Confiança.
    pub pedido_aberto: bool,
    /// Quanto o movimento já andou, em ms, dentro do ciclo.
    fase_ms: u32,
}

impl Movimento {
    /// De quanto em quanto sai um quadro de animação; `None` é parado.
    /// `nucleo` diz se a tela tem algo que se mexe.
    #[must_use]
    pub fn periodo(self, nucleo: bool, lite: bool, sem_entrada_ns: u64) -> Option<u64> {
        if !nucleo || self.reduzido || self.pedido_aberto {
            return None;
        }
        if self.atividade != Atividade::Nenhuma {
            return Some(if lite { LENTO_NS } else { RAPIDO_NS });
        }
        (!lite && sem_entrada_ns < OCIOSO_NS).then_some(LENTO_NS)
    }

    /// Anda `ns` de movimento. O passo é limitado: depois de uma parada a
    /// esfera continua de onde estava.
    pub fn andar(&mut self, ns: u64) {
        let ms = u32::try_from(ns / 1_000_000).unwrap_or(u32::MAX).min(100);
        self.fase_ms = (self.fase_ms + ms) % CICLO_MS;
    }

    /// Quanto os meridianos giraram, em unidades de [`TURN`].
    pub(crate) fn meridianos(self) -> u32 {
        angulo(self.fase_ms, CICLO_MS)
    }

    /// Quanto os arcos de atividade giraram: parados sem tarefa.
    pub(crate) fn arcos(self) -> u32 {
        if self.atividade == Atividade::Nenhuma {
            0
        } else {
            angulo(self.fase_ms % VOLTA_MS, VOLTA_MS)
        }
    }

    /// O pulso da esfera, de 0 (cheia) a 256 (encolhida): zero sem tarefa.
    pub(crate) fn pulso(self) -> i32 {
        if self.atividade == Atividade::Nenhuma || self.reduzido {
            return 0;
        }
        let meio = PULSO_MS / 2;
        let t = self.fase_ms % PULSO_MS;
        let subida = if t < meio { t } else { PULSO_MS - t };
        i32::try_from(subida * 256 / meio).unwrap_or(0)
    }
}

/// O que o usuário quer da redução de movimento ao digitar `texto`: ligar
/// (`true`), desligar, ou `None` se não é um desses comandos. Atendidos pelo
/// próprio `cockpit` (T-889), com ou sem assistente.
#[must_use]
pub fn comando(texto: &str) -> Option<bool> {
    let dobrado: String = texto
        .trim()
        .trim_end_matches(['.', '!'])
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'ç' => 'c',
            'ã' => 'a',
            c => c,
        })
        .collect();
    match dobrado.as_str() {
        "reduzir movimento"
        | "reduzir o movimento"
        | "reduza o movimento"
        | "ligar reducao de movimento"
        | "reduce motion" => Some(true),
        "restaurar movimento"
        | "voltar o movimento"
        | "desligar reducao de movimento"
        | "restore motion" => Some(false),
        _ => None,
    }
}

/// `t` de `ciclo` como fração de uma volta.
fn angulo(t: u32, ciclo: u32) -> u32 {
    u32::try_from(u64::from(t) * u64::from(TURN) / u64::from(ciclo)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ativo() -> Movimento {
        Movimento {
            atividade: Atividade::Pensando,
            ..Movimento::default()
        }
    }

    #[test]
    fn ritmo_por_estado() {
        let parado = Movimento::default();
        assert_eq!(parado.periodo(true, false, 0), Some(LENTO_NS));
        assert_eq!(parado.periodo(true, false, OCIOSO_NS), None);
        assert_eq!(parado.periodo(false, false, 0), None);
        assert_eq!(parado.periodo(true, true, 0), None, "Lite parado");
        assert_eq!(ativo().periodo(true, false, OCIOSO_NS), Some(RAPIDO_NS));
        assert_eq!(ativo().periodo(true, true, 0), Some(LENTO_NS));
    }

    #[test]
    fn nada_se_move_com_reducao_ou_pedido() {
        for base in [Movimento::default(), ativo()] {
            for (reduzido, pedido_aberto) in [(true, false), (false, true)] {
                let m = Movimento {
                    reduzido,
                    pedido_aberto,
                    ..base
                };
                for lite in [false, true] {
                    assert_eq!(m.periodo(true, lite, 0), None);
                }
            }
        }
    }

    #[test]
    fn comandos_de_reducao_de_movimento() {
        assert_eq!(comando(" Reduzir movimento. "), Some(true));
        assert_eq!(comando("Ligar redução de movimento"), Some(true));
        assert_eq!(comando("desligar redução de movimento"), Some(false));
        assert_eq!(comando("reduzir movimento do arquivo"), None);
    }

    #[test]
    fn fase_anda_e_da_a_volta() {
        let mut m = ativo();
        assert_eq!((m.meridianos(), m.arcos(), m.pulso()), (0, 0, 0));
        m.andar(u64::MAX);
        assert_eq!(m.meridianos(), TURN / 240, "passo limitado a 100 ms");
        assert_eq!(m.arcos(), TURN / 40);
        assert!(m.pulso() > 0);
        for _ in 0..239 {
            m.andar(100_000_000);
        }
        assert_eq!((m.meridianos(), m.arcos(), m.pulso()), (0, 0, 0));
        m.atividade = Atividade::Nenhuma;
        m.andar(100_000_000);
        assert!(m.meridianos() > 0);
        assert_eq!((m.arcos(), m.pulso()), (0, 0));
    }
}
