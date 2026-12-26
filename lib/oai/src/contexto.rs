//! O contexto que o `ai-exec` entrega em `Planner.planejar` (T-843): o que ele
//! deixa o planejador ver (ADR 0085, item 7), num `MemoryObject`.
//!
//! Um cabeçalho de 8 bytes (`versao`, `criticas`, 2 zeros e `limite: u32` de
//! tokens) e os registros em seguida, cada um com 8 bytes (`especie`,
//! `etiquetas`, `nome: u8`, 0, `texto: u16` e `tamanho: u16`), o nome e o
//! texto, arredondados a 8. Cada registro leva as etiquetas de origem do que
//! carrega: é por elas que o planejador decide o que entra no modelo.

use crate::itens::etiqueta;

/// Versão do formato.
pub const VERSAO: u8 = 1;
/// Bytes do cabeçalho do contexto e do cabeçalho de cada registro.
pub const CABECA: usize = 8;
/// Maior contexto.
pub const MAXIMO: usize = 64 * 1024;

/// O que o registro carrega.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Especie {
    /// O pedido do usuário.
    Pedido = 1,
    /// Uma fala anterior do usuário.
    Usuario = 2,
    /// Uma resposta anterior.
    Assistente = 3,
    /// Valor de texto de um passo, sem `EXTERNAL`.
    Texto = 4,
    /// Campo de um registro do `ai-reader`.
    Leitor = 5,
    /// Número, data ou lógico.
    Valor = 6,
    /// Só a forma de um valor: o texto é o tipo e `tamanho`, o de itens.
    Forma = 7,
    /// Passo que falhou: o nome é o da ferramenta e o texto, o motivo.
    Falha = 8,
    /// O `ai-exec` recusou o plano anterior.
    ErroPlano = 9,
}

/// Um registro.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Registro<'a> {
    /// O que é.
    pub especie: Especie,
    /// Bits de [`crate::itens::etiqueta`].
    pub etiquetas: u8,
    /// Variável do plano ou ferramenta.
    pub nome: &'a str,
    /// Conteúdo (ou o tipo, na forma).
    pub texto: &'a str,
    /// Itens ou caracteres do valor, na forma.
    pub tamanho: u16,
}

impl Registro<'_> {
    /// A origem do que o modelo lê deste registro. Só a forma, ou o tamanho de
    /// um texto omitido, não contamina (ADR 0085, itens 6 e 7); sem etiqueta,
    /// é `EXTERNAL`.
    #[must_use]
    pub const fn lida(&self) -> u8 {
        let externo = self.etiquetas & etiqueta::EXTERNAL != 0;
        let omitido = match self.especie {
            Especie::Forma => true,
            Especie::Texto => externo,
            // Um campo do leitor passou por um modelo: tem `AI`.
            Especie::Leitor => externo && self.etiquetas & etiqueta::AI == 0,
            _ => false,
        };
        match self.etiquetas {
            _ if omitido => etiqueta::SYSTEM,
            0 => etiqueta::EXTERNAL,
            e => e,
        }
    }
}

/// Grava o cabeçalho do contexto; `None` se não cabe.
#[must_use]
pub fn grava_cabeca(criticas: u8, limite: u32, buf: &mut [u8]) -> Option<usize> {
    let b = buf.get_mut(..CABECA)?;
    b.copy_from_slice(&[VERSAO, criticas, 0, 0, 0, 0, 0, 0]);
    b[4..].copy_from_slice(&limite.to_le_bytes());
    Some(CABECA)
}

/// Lê o cabeçalho do contexto: `(criticas, limite)`.
#[must_use]
pub fn le_cabeca(buf: &[u8]) -> Option<(u8, u32)> {
    let &[VERSAO, criticas, 0, 0, a, b, c, d] = buf.get(..CABECA)? else {
        return None;
    };
    Some((criticas, u32::from_le_bytes([a, b, c, d])))
}

/// Grava `r` no começo de `buf` e devolve os bytes usados; `None` se não cabe.
#[must_use]
pub fn grava(r: &Registro<'_>, buf: &mut [u8]) -> Option<usize> {
    let nome = u8::try_from(r.nome.len()).ok()?;
    let texto = u16::try_from(r.texto.len()).ok()?;
    let total = CABECA + (r.nome.len() + r.texto.len()).next_multiple_of(8);
    let b = buf.get_mut(..total)?;
    b.fill(0);
    b[0] = r.especie as u8;
    b[1] = r.etiquetas;
    b[2] = nome;
    b[4..6].copy_from_slice(&texto.to_le_bytes());
    b[6..8].copy_from_slice(&r.tamanho.to_le_bytes());
    b[CABECA..][..r.nome.len()].copy_from_slice(r.nome.as_bytes());
    b[CABECA + r.nome.len()..][..r.texto.len()].copy_from_slice(r.texto.as_bytes());
    Some(total)
}

/// Lê o registro do começo de `buf` e devolve também os bytes que ele ocupa;
/// `None` se está malformado.
#[must_use]
pub fn le(buf: &[u8]) -> Option<(Registro<'_>, usize)> {
    let &[especie, etiquetas, nome, 0, t0, t1, n0, n1] = buf.get(..CABECA)? else {
        return None;
    };
    let especie = match especie {
        1 => Especie::Pedido,
        2 => Especie::Usuario,
        3 => Especie::Assistente,
        4 => Especie::Texto,
        5 => Especie::Leitor,
        6 => Especie::Valor,
        7 => Especie::Forma,
        8 => Especie::Falha,
        9 => Especie::ErroPlano,
        _ => return None,
    };
    let nome = usize::from(nome);
    let texto = usize::from(u16::from_le_bytes([t0, t1]));
    let total = CABECA + (nome + texto).next_multiple_of(8);
    let corpo = buf.get(CABECA..total)?;
    let r = Registro {
        especie,
        etiquetas,
        nome: core::str::from_utf8(&corpo[..nome]).ok()?,
        texto: core::str::from_utf8(&corpo[nome..nome + texto]).ok()?,
        tamanho: u16::from_le_bytes([n0, n1]),
    };
    Some((r, total))
}
