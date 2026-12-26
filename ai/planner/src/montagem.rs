//! A montagem do contexto. **Nenhum texto `EXTERNAL` cru passa daqui** (ADR
//! 0085, item 7): o `ai-exec` já filtra, e esta é a segunda barreira. De um
//! registro com `EXTERNAL` só entra o campo do leitor (que tem `AI`), o número,
//! data ou lógico, e a forma; o resto vira só tamanho.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use oai::contexto::{self, CABECA, Especie, Registro};
use oai::itens::{self, etiqueta};
use oai::servidor::{AiError, Papel};

use crate::{BYTES_POR_TOKEN, CONTEXTO, CRITICAS, LIMITE, prefixo};

/// Maior campo de texto de um leitor (ADR 0085, item 8).
const CAMPO: usize = 2048;
/// Quanto do pedido vai como consulta à memória.
pub const CONSULTA: usize = 1024;

/// O que vai para o modelo.
#[derive(Debug)]
pub struct Montagem {
    /// As mensagens, na ordem: instruções, conversa, memória, dados e pedido.
    pub mensagens: Vec<(Papel, String)>,
    /// Limite de tokens gerados.
    pub limite: u32,
    /// Autocríticas permitidas.
    pub criticas: u8,
    /// A união das etiquetas do que entrou nas mensagens (ADR 0085, item 6).
    pub etiquetas: u8,
}

/// Os registros depois do cabeçalho; `Err` se algum está malformado.
fn registros(mut resto: &[u8]) -> Result<Vec<Registro<'_>>, AiError> {
    let mut out = Vec::new();
    while !resto.is_empty() {
        let (r, n) = contexto::le(resto).ok_or(AiError::BadRequest)?;
        out.push(r);
        resto = &resto[n..];
    }
    Ok(out)
}

fn externo(etiquetas: u8) -> bool {
    etiquetas & etiqueta::EXTERNAL != 0
}

/// O começo de `s` com até `max` bytes, sem partir um caractere.
pub(crate) fn corta(s: &str, max: usize) -> &str {
    let mut fim = s.len().min(max);
    while !s.is_char_boundary(fim) {
        fim -= 1;
    }
    &s[..fim]
}

/// Nome de variável, campo ou ferramenta: `v.itens[0]`, `files.read`.
fn nome_valido(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.[]".contains(&b))
}

/// Nome de tipo: `texto`, `lista<Pessoa>`.
fn tipo_valido(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_alphabetic() || b"<>".contains(&b))
}

/// `true`, `false`, um decimal do OPS ou uma data `AAAA-MM-DD`.
fn valor_valido(s: &str) -> bool {
    let digitos = |s: &str| (1..=18).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    if s == "true" || s == "false" {
        return true;
    }
    let data = s.len() == 10
        && s.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        });
    let n = s.strip_prefix('-').unwrap_or(s);
    data || match n.split_once('.') {
        Some((a, b)) => digitos(a) && digitos(b),
        None => digitos(n),
    }
}

/// A linha de um dado; `Err` se o `ai-exec` mandou algo fora do formato.
fn dado(r: &Registro<'_>) -> Result<String, AiError> {
    let nome = r.nome;
    if r.especie != Especie::ErroPlano && !nome_valido(nome) {
        return Err(AiError::BadRequest);
    }
    let sujo = externo(r.etiquetas);
    let omitido = || {
        let n = r.texto.chars().count();
        format!("{nome}: texto externo, {n} caracteres (não mostrado)")
    };
    Ok(match r.especie {
        Especie::Texto if sujo => omitido(),
        // Um campo do leitor passou por um modelo: tem `AI`.
        Especie::Leitor if sujo && r.etiquetas & etiqueta::AI == 0 => omitido(),
        Especie::Texto => format!("{nome}: {}", r.texto),
        Especie::Leitor if sujo => {
            format!("{nome} (lido de fonte externa): {}", corta(r.texto, CAMPO))
        }
        Especie::Leitor => format!("{nome}: {}", corta(r.texto, CAMPO)),
        Especie::Valor => {
            if !valor_valido(r.texto) {
                return Err(AiError::BadRequest);
            }
            format!("{nome} = {}", r.texto)
        }
        Especie::Forma => {
            if !tipo_valido(r.texto) {
                return Err(AiError::BadRequest);
            }
            format!("{nome}: {}, tamanho {}", r.texto, r.tamanho)
        }
        Especie::Falha if sujo => format!("o passo {nome} falhou"),
        Especie::Falha => format!("o passo {nome} falhou: {}", corta(r.texto, CAMPO)),
        Especie::ErroPlano if sujo => String::from("o plano anterior foi recusado"),
        Especie::ErroPlano => {
            format!("o plano anterior foi recusado: {}", corta(r.texto, CAMPO))
        }
        Especie::Pedido | Especie::Usuario | Especie::Assistente => {
            return Err(AiError::BadRequest);
        }
    })
}

/// O pedido do contexto: exatamente um, sem `EXTERNAL`.
///
/// # Errors
///
/// `BadRequest`.
pub fn pedido(dados: &[u8]) -> Result<&str, AiError> {
    contexto::le_cabeca(dados).ok_or(AiError::BadRequest)?;
    let todos = registros(&dados[CABECA..])?;
    let mut pedidos = todos.iter().filter(|r| r.especie == Especie::Pedido);
    match (pedidos.next(), pedidos.next()) {
        (Some(p), None) if !p.texto.is_empty() && !externo(p.etiquetas) => Ok(p.texto),
        _ => Err(AiError::BadRequest),
    }
}

/// As lembranças de `Recall@1` (formato de `oai::itens`). O contrato já não
/// devolve `EXTERNAL`; um item assim é descartado aqui de novo.
fn lembrancas(mut buf: &[u8], externos: u32) -> Vec<(u8, String)> {
    let mut out = Vec::new();
    while let Some((item, n)) = itens::le(buf) {
        if !externo(item.etiquetas) {
            // Uma lembrança sem etiqueta não diz de onde veio.
            let etiquetas = match item.etiquetas {
                0 => etiqueta::EXTERNAL,
                e => e,
            };
            out.push((etiquetas, format!("lembrança: {}", item.texto)));
        }
        buf = &buf[n..];
    }
    if externos > 0 {
        let aviso =
            format!("há {externos} lembranças de origem externa; só memory.search as mostra");
        // Só quantas são, como a forma de um valor: não contamina.
        out.push((etiqueta::SYSTEM, aviso));
    }
    out
}

/// Monta o contexto do modelo. `memoria` e `externos` são o retorno de
/// `Recall.lembrar` (vazios se não há memória).
///
/// Se não couber em [`CONTEXTO`], saem primeiro a conversa mais antiga e
/// depois as lembranças; instruções, dados e pedido não saem.
///
/// # Errors
///
/// `BadRequest` (contexto malformado) ou `ContextFull`.
pub fn montar(dados: &[u8], memoria: &[u8], externos: u32) -> Result<Montagem, AiError> {
    let (criticas, limite) = contexto::le_cabeca(dados).ok_or(AiError::BadRequest)?;
    let limite = match limite {
        0 => LIMITE,
        n => n.min(LIMITE),
    };
    let pedido = pedido(dados)?;
    // Cada mensagem com a origem dela.
    let mut conversa = Vec::new();
    let mut fatos = Vec::new();
    let mut origem = etiqueta::USER | etiqueta::SYSTEM;
    for r in registros(&dados[CABECA..])? {
        let papel = match r.especie {
            Especie::Pedido => {
                origem |= r.etiquetas;
                continue;
            }
            Especie::Usuario => Papel::Usuario,
            Especie::Assistente => Papel::Assistente,
            _ => {
                fatos.push((r.lida(), Papel::Dado, dado(&r)?));
                continue;
            }
        };
        // Uma fala antiga com dado externo não volta ao modelo.
        if !externo(r.etiquetas) {
            conversa.push((r.etiquetas, papel, String::from(r.texto)));
        }
    }
    let mut memoria: Vec<(u8, Papel, String)> = lembrancas(memoria, externos)
        .into_iter()
        .map(|(e, t)| (e, Papel::Dado, t))
        .collect();
    let instrucoes = prefixo::instrucoes();
    let teto = (CONTEXTO - limite) as usize * BYTES_POR_TOKEN;
    let bytes = |m: &[(u8, Papel, String)]| m.iter().map(|(_, _, t)| t.len()).sum::<usize>();
    let fixo = instrucoes.len() + pedido.len() + bytes(&fatos);
    while fixo + bytes(&conversa) + bytes(&memoria) > teto {
        if !conversa.is_empty() {
            conversa.remove(0);
        } else if memoria.pop().is_none() {
            return Err(AiError::ContextFull);
        }
    }
    let mut mensagens = Vec::from([(Papel::Sistema, instrucoes)]);
    for (etiquetas, papel, texto) in conversa.into_iter().chain(memoria).chain(fatos) {
        origem |= etiquetas;
        mensagens.push((papel, texto));
    }
    mensagens.push((Papel::Usuario, String::from(pedido)));
    Ok(Montagem {
        mensagens,
        limite,
        criticas: criticas.min(CRITICAS),
        etiquetas: origem,
    })
}
