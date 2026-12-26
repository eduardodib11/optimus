//! O anel de texto (`ostd::ring`): quem consome o cria com [`BYTES`] e
//! [`KIND`] e entrega ao produtor o objeto e a `Notification`, em que o
//! produtor sinaliza [`SINAL`].

/// Bytes de dados do anel.
pub const BYTES: u32 = 64 * 1024;
/// `kind` do anel.
pub const KIND: u16 = 0x0A11;
/// Bit sinalizado na `Notification` do consumidor.
pub const SINAL: u64 = 1 << 3;
/// Registro com um pedaço de texto.
pub const TEXTO: u16 = 1;
/// Registro que encerra uma geração ([`Fim`]).
pub const FIM: u16 = 2;
/// Registro com um pedaço de um plano OPS (só o `ai-planner`): quem lê não
/// confunde plano com resposta, que segue em fluxo antes de o `FIM` dizer a
/// forma.
pub const PLANO: u16 = 3;

/// Por que a geração acabou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motivo {
    /// O texto terminou.
    Fim,
    /// O limite de tokens acabou.
    Limite,
    /// O limite acabou antes de a frase da gramática fechar (ADR 0084, 11).
    Incompleto,
    /// Alguém chamou `cancelar`.
    Cancelado,
    /// O produtor falhou no meio.
    Falha,
}

/// O que o texto é (só o `ai-planner` usa [`Forma::Plano`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Forma {
    /// Resposta em texto.
    #[default]
    Texto,
    /// Plano OPS.
    Plano,
}

/// Autoavaliação do modelo (ADR 0081, item 7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Confianca {
    /// Não informada.
    #[default]
    Nenhuma,
    /// Alta.
    Alta,
    /// Média.
    Media,
    /// Baixa.
    Baixa,
}

/// Carga do registro [`FIM`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fim {
    /// Por que acabou.
    pub motivo: Motivo,
    /// O que o texto é.
    pub forma: Forma,
    /// Autoavaliação.
    pub confianca: Confianca,
    /// Bits de [`crate::itens::etiqueta`]: a origem de tudo o que o planejador
    /// leu, memória inclusive (ADR 0085, item 6). Zero: não informada.
    pub etiquetas: u8,
    /// Tokens gerados.
    pub tokens: u32,
}

impl Fim {
    /// Fim de um texto simples.
    #[must_use]
    pub const fn texto(motivo: Motivo, tokens: u32) -> Self {
        Self {
            motivo,
            forma: Forma::Texto,
            confianca: Confianca::Nenhuma,
            etiquetas: 0,
            tokens,
        }
    }

    /// Bytes do registro.
    #[must_use]
    pub const fn codifica(self) -> [u8; 8] {
        let t = self.tokens.to_le_bytes();
        [
            self.motivo as u8,
            self.forma as u8,
            self.confianca as u8,
            self.etiquetas,
            t[0],
            t[1],
            t[2],
            t[3],
        ]
    }

    /// Lê o registro; `None` se está malformado.
    #[must_use]
    pub fn decodifica(b: &[u8]) -> Option<Self> {
        let &[motivo, forma, confianca, etiquetas, a, b, c, d] = b else {
            return None;
        };
        if etiquetas >= 32 {
            return None;
        }
        let motivo = match motivo {
            0 => Motivo::Fim,
            1 => Motivo::Limite,
            2 => Motivo::Incompleto,
            3 => Motivo::Cancelado,
            4 => Motivo::Falha,
            _ => return None,
        };
        let forma = match forma {
            0 => Forma::Texto,
            1 => Forma::Plano,
            _ => return None,
        };
        let confianca = match confianca {
            0 => Confianca::Nenhuma,
            1 => Confianca::Alta,
            2 => Confianca::Media,
            3 => Confianca::Baixa,
            _ => return None,
        };
        Some(Self {
            motivo,
            forma,
            confianca,
            etiquetas,
            tokens: u32::from_le_bytes([a, b, c, d]),
        })
    }
}
