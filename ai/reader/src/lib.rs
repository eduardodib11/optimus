//! O `ai-reader` (ADR 0085, item 8): tira de um texto um registro de um dos
//! seis esquemas fechados de [`ops::SCHEMAS`].
//!
//! O texto é dado hostil e o modelo que o lê pode ter sido manipulado por
//! ele. Por isso nada do que o modelo escreve sai como está: o JSON é lido
//! com [`ojson`], conferido campo a campo contra o esquema e **escrito de
//! novo** aqui. A saída é sempre o esquema, ou uma [`Falha`]. A gramática
//! mandada ao `oie` só ajuda o modelo a acertar.
//!
//! Texto longo é dividido em blocos ([`divide`]), cada um lido numa sessão
//! nova, e os registros são juntados.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod registro;
#[cfg(test)]
mod testes;

use alloc::string::String;

pub use registro::gramatica;
use registro::{Juncao, Valor};

/// Maior texto de origem aceito, em bytes.
pub const MAX_FONTE: usize = 256 * 1024;
/// Tamanho de um bloco da origem.
pub const BLOCO: usize = 6 * 1024;
/// O menor bloco: se nem ele cabe no contexto, a extração falha.
pub const BLOCO_MIN: usize = 384;
/// Maior texto de um campo (ADR 0085, item 8).
pub const MAX_CAMPO: usize = 2048;
/// Maior lista (ADR 0085, item 2).
pub const MAX_ITENS: usize = 256;
/// Maior registro escrito: cabe no anel do chamador com folga.
pub const MAX_SAIDA: usize = 32 * 1024;
/// Gerações por bloco antes de desistir de um JSON fora do esquema.
const TENTATIVAS: u32 = 2;

/// Por que a extração não deu um registro.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Falha {
    /// O modelo ou o `oie` não respondeu como devia.
    Modelo,
    /// O que o modelo escreveu não é o esquema.
    Formato,
    /// O bloco não cabe no contexto da sessão, ou a resposta dele não coube
    /// no limite de tokens: um bloco menor resolve.
    Contexto,
    /// O chamador cancelou.
    Cancelado,
}

/// Uma geração pedida ao modelo.
#[derive(Clone, Copy, Debug)]
pub struct Pedido<'a> {
    /// Instruções (papel `sistema`).
    pub sistema: &'a str,
    /// A pergunta do chamador (papel `usuario`); vazia fora de `Resposta`.
    pub pergunta: &'a str,
    /// Colunas que a tabela já tem (papel `dado`, vieram do texto).
    pub colunas: &'a str,
    /// O bloco do texto (papel `dado`: nunca é instrução).
    pub dado: &'a str,
    /// A gramática do JSON esperado, em GBNF.
    pub gramatica: &'a str,
    /// 0 na primeira vez; as seguintes mudam a temperatura e a semente.
    pub tentativa: u32,
}

/// Quem gera texto. Cada chamada é uma sessão nova: um bloco não vê o outro.
pub trait Modelo {
    /// O texto inteiro que o modelo gerou para `pedido`.
    ///
    /// # Errors
    ///
    /// [`Falha`].
    fn gerar(&mut self, pedido: &Pedido<'_>) -> Result<String, Falha>;
}

/// Parte `texto` em um bloco de até `max` bytes (ao menos 4) e o resto. O
/// corte cai, se der, num fim de parágrafo, de linha, de frase ou de palavra
/// na segunda metade do bloco.
#[must_use]
pub fn divide(texto: &str, max: usize) -> (&str, &str) {
    if texto.len() <= max {
        return (texto, "");
    }
    let mut fim = max;
    while !texto.is_char_boundary(fim) {
        fim -= 1;
    }
    let corte = ["\n\n", "\n", ". ", " "]
        .iter()
        .find_map(|sep| {
            let i = texto[..fim].rfind(sep)? + sep.len();
            (i >= fim / 2).then_some(i)
        })
        .unwrap_or(fim);
    texto.split_at(corte)
}

/// Extrai de `fonte` o registro do esquema `ordem` (a posição em
/// [`ops::SCHEMAS`], a mesma do `enum Esquema` do contrato) e devolve o JSON.
///
/// # Errors
///
/// [`Falha`]; `Formato` também para `ordem` desconhecida.
pub fn extrair<M: Modelo>(
    modelo: &mut M,
    ordem: usize,
    pergunta: &str,
    fonte: &str,
) -> Result<String, Falha> {
    let esquema = ops::SCHEMAS.get(ordem).ok_or(Falha::Formato)?;
    let mut juncao = Juncao::novo(esquema);
    ler_blocos(modelo, &mut juncao, pergunta, fonte)?;
    // Os resumos de vários blocos, juntos, passam do campo: resume de novo.
    if let Some(resumos) = juncao.resumo_longo() {
        let mut outra = Juncao::novo(esquema);
        match ler_blocos(modelo, &mut outra, "", &resumos) {
            Ok(()) => juncao.troca_resumo(outra),
            Err(Falha::Cancelado) => return Err(Falha::Cancelado),
            // Os blocos já lidos valem: o texto sai cortado no limite.
            Err(_) => {}
        }
    }
    Ok(juncao.escreve())
}

fn ler_blocos<M: Modelo>(
    modelo: &mut M,
    juncao: &mut Juncao,
    pergunta: &str,
    fonte: &str,
) -> Result<(), Falha> {
    let gramatica = gramatica(juncao.esquema());
    let sistema = juncao.instrucoes();
    let mut resto = fonte;
    let mut max = BLOCO;
    while !resto.is_empty() && !juncao.completo() {
        let (bloco, depois) = divide(resto, max);
        if bloco.trim().is_empty() {
            resto = depois;
            continue;
        }
        let colunas = juncao.colunas();
        let pedido = Pedido {
            sistema: &sistema,
            pergunta,
            colunas: &colunas,
            dado: bloco,
            gramatica: &gramatica,
            tentativa: 0,
        };
        match um_bloco(modelo, juncao, pedido) {
            Ok(valor) => juncao.junta(valor),
            Err(Falha::Contexto) if max > BLOCO_MIN => {
                max /= 2;
                continue;
            }
            Err(e) => return Err(e),
        }
        resto = depois;
    }
    Ok(())
}

fn um_bloco<M: Modelo>(
    modelo: &mut M,
    juncao: &Juncao,
    mut pedido: Pedido<'_>,
) -> Result<Valor, Falha> {
    for tentativa in 0..TENTATIVAS {
        pedido.tentativa = tentativa;
        let texto = modelo.gerar(&pedido)?;
        if let Some(valor) = juncao.confere(&texto) {
            return Ok(valor);
        }
    }
    Err(Falha::Formato)
}
