//! Catálogo de ferramentas da IA (T-832; ADR 0085, itens 9 a 11).
//!
//! Lê os `.oidl` que declaram `@tool` e produz o esquema único da imagem em
//! duas formas: o JSON que o planejador vê, sem os parâmetros `auth` e
//! `labels` (são do `ai-exec`), e a tabela Rust que o `policyd` e o `ai-exec`
//! usam (crate `ai/catalogo`).

use std::collections::HashMap;
use std::fmt::Write;
use std::path::Path;

use crate::ast::{Annotation, Decl, Field, File, Origin, Prim, Repr, Risk, Type, Variant};
use crate::ids::{interface_id, rotulo_pedido};
use crate::layout::Layouts;
use crate::lexer::{Error, Pos};

/// Quem preenche um parâmetro.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Papel {
    /// O plano.
    Plano,
    /// A autorização do `policyd` (ADR 0086).
    Auth,
    /// A origem dos dados gravados (ADR 0083, item 4).
    Rotulos,
}

/// Tipo de um parâmetro ou retorno, na ordem do layout de fio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tipo {
    /// `()`.
    Vazio,
    /// `bool`.
    Bool,
    /// Inteiro.
    Inteiro(Prim),
    /// `string<N>`.
    Texto(u64),
    /// `Timestamp`.
    Data,
    /// `enum`: tipo-base, se é `open` e os valores.
    Enum(Repr, bool, Vec<(String, u64)>),
    /// `flags`: tipo-base e bits.
    Bits(Repr, Vec<(String, u64)>),
    /// `vec<T, N>`.
    Lista(Box<Tipo>, u64),
    /// `struct`.
    Registro(Vec<(String, Tipo)>),
}

/// Parâmetro de ferramenta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    /// Nome.
    pub nome: String,
    /// Quem preenche.
    pub papel: Papel,
    /// Tipo.
    pub tipo: Tipo,
}

/// Uma ferramenta do catálogo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ferramenta {
    /// Nome usado no plano.
    pub nome: String,
    /// Descrição para a IA.
    pub desc: String,
    /// Classe de risco.
    pub risco: Risk,
    /// Origem do retorno.
    pub origem: Origin,
    /// `<pacote>.<Interface>@<maior>`.
    pub interface: String,
    /// Rótulo de IPC do pedido (ADR 0033, seção 2).
    pub rotulo: u64,
    /// Parâmetros, na ordem do fio.
    pub params: Vec<Param>,
    /// Sucesso.
    pub saida: Tipo,
    /// Erro.
    pub erro: Tipo,
}

/// Valor JSON mínimo, para não depender de crate externa na ferramenta.
enum Json {
    Nulo,
    Bool(bool),
    Int(i128),
    Texto(String),
    Lista(Vec<Json>),
    Objeto(Vec<(String, Json)>),
}

/// Catálogo dos `.oidl` de `dir`. Só contam os arquivos com `@tool`: um sem
/// ferramentas que não analise é ignorado.
///
/// # Errors
///
/// Leitura, sintaxe ou regra quebrada, com o caminho do arquivo.
pub fn do_diretorio(dir: &Path) -> Result<Vec<Ferramenta>, String> {
    let mut caminhos: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "oidl"))
        .collect();
    caminhos.sort();
    let mut files = Vec::new();
    let mut nomes = Vec::new();
    for p in caminhos {
        let src = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        match crate::parse(&src) {
            Ok(file) => {
                files.push(file);
                nomes.push(p.display().to_string());
            }
            // Um contrato sem ferramentas não é assunto do catálogo.
            Err(_) if !src.contains("@tool") => {}
            Err(e) => return Err(format!("{}:{e}", p.display())),
        }
    }
    gera(&files).map_err(|erros| {
        erros
            .iter()
            .map(|(i, e)| format!("{}:{e}", nomes[*i]))
            .collect::<Vec<_>>()
            .join("\n")
    })
}

/// Junta as ferramentas de `files`, em ordem de nome.
///
/// # Errors
///
/// Todos os erros, cada um com o índice do arquivo: semântica, tamanho de
/// mensagem, nome repetido entre arquivos e tipo sem esquema.
pub fn gera(files: &[File]) -> Result<Vec<Ferramenta>, Vec<(usize, Error)>> {
    let mut todas = Vec::new();
    let mut erros = Vec::new();
    let mut nomes = HashMap::new();
    let mut ids: HashMap<u32, String> = HashMap::new();
    for (i, file) in files.iter().enumerate() {
        if !tem_ferramenta(file) {
            continue;
        }
        let mut daqui = crate::analyze(file);
        if daqui.is_empty() {
            daqui = Layouts::new(file)
                .confere_tamanhos()
                .into_iter()
                .map(|e| Error {
                    pos: e.pos,
                    msg: e.msg,
                })
                .collect();
        }
        if !daqui.is_empty() {
            erros.extend(daqui.into_iter().map(|e| (i, e)));
            continue;
        }
        let pkg = &file.package.name.name;
        let versao = file.package.version;
        for d in &file.decls {
            let Decl::Interface(itf) = d else { continue };
            let interface = format!("{pkg}.{}@{}", itf.name.name, versao.major);
            let id = interface_id(pkg, &itf.name.name, versao.major);
            for (ordinal, m) in itf.methods.iter().enumerate() {
                let Some(Annotation::Tool {
                    risk,
                    desc,
                    name,
                    origin,
                    pos,
                }) = m.annotations.first()
                else {
                    continue;
                };
                if nomes.insert(name.clone(), i).is_some() {
                    let msg = format!("ferramenta '{name}' repetida no catálogo");
                    erros.push((i, Error { pos: *pos, msg }));
                }
                if ids
                    .insert(id, interface.clone())
                    .is_some_and(|outra| outra != interface)
                {
                    let msg = format!("'{interface}' colide com outra interface no id {id:#010x}");
                    erros.push((i, Error { pos: *pos, msg }));
                }
                let mut ctx = Ctx {
                    file,
                    erros: Vec::new(),
                };
                let params = ctx.params(name, *risk, &m.params);
                let (saida, erro) = match &m.ret {
                    Some(r) => (ctx.tipo(&r.ok, m.name.pos), ctx.tipo(&r.err, m.name.pos)),
                    None => (Tipo::Vazio, Tipo::Vazio),
                };
                erros.extend(ctx.erros.into_iter().map(|e| (i, e)));
                let minor = u16::try_from(versao.minor).unwrap_or(u16::MAX);
                let ordinal = u16::try_from(ordinal).unwrap_or(u16::MAX);
                todas.push(Ferramenta {
                    nome: name.clone(),
                    desc: desc.clone(),
                    risco: *risk,
                    origem: *origin,
                    interface: interface.clone(),
                    rotulo: rotulo_pedido(id, minor, ordinal),
                    params,
                    saida,
                    erro,
                });
            }
        }
    }
    if !erros.is_empty() {
        return Err(erros);
    }
    todas.sort_by(|a, b| a.nome.cmp(&b.nome));
    Ok(todas)
}

fn tem_ferramenta(file: &File) -> bool {
    file.decls.iter().any(
        |d| matches!(d, Decl::Interface(i) if i.methods.iter().any(|m| !m.annotations.is_empty())),
    )
}

struct Ctx<'a> {
    file: &'a File,
    erros: Vec<Error>,
}

impl Ctx<'_> {
    fn erro(&mut self, pos: Pos, msg: String) {
        self.erros.push(Error { pos, msg });
    }

    /// Parâmetros da ferramenta `nome`: só valores simples.
    fn params(&mut self, nome: &str, risco: Risk, campos: &[Field]) -> Vec<Param> {
        let mut params = Vec::new();
        for (n, p) in campos.iter().enumerate() {
            let tipo = self.tipo(&p.ty, p.name.pos);
            if matches!(tipo, Tipo::Lista(..) | Tipo::Registro(_) | Tipo::Vazio) {
                let msg = format!("ferramenta '{nome}' só leva valores simples em parâmetro");
                self.erro(p.name.pos, msg);
            }
            let papel = match p.name.name.as_str() {
                "auth" if n == 0 && matches!(risco, Risk::R2 | Risk::R3) => Papel::Auth,
                "labels" => Papel::Rotulos,
                _ => Papel::Plano,
            };
            params.push(Param {
                nome: p.name.name.clone(),
                papel,
                tipo,
            });
        }
        params
    }

    fn tipo(&mut self, t: &Type, pos: Pos) -> Tipo {
        match t {
            Type::Unit => Tipo::Vazio,
            Type::Prim(Prim::Bool, _) => Tipo::Bool,
            Type::Prim(p, _) => Tipo::Inteiro(*p),
            Type::String(n) => Tipo::Texto(n.value),
            Type::Vec(e, n) => Tipo::Lista(Box::new(self.tipo(e, pos)), n.value),
            Type::Handle(_) => {
                self.erro(pos, "handle sem esquema".into());
                Tipo::Vazio
            }
            Type::Named(id) => self.nomeado(&id.name, pos),
        }
    }

    fn nomeado(&mut self, nome: &str, pos: Pos) -> Tipo {
        let simples = match nome.rsplit_once('.') {
            Some((p, s)) if p == self.file.package.name.name => s,
            _ => nome,
        };
        let file = self.file;
        match file.decls.iter().find(|d| nome_decl(d) == simples) {
            Some(Decl::Enum(e)) => Tipo::Enum(e.repr, e.open, valores(&e.variants)),
            Some(Decl::Flags(f)) => Tipo::Bits(f.repr, valores(&f.bits)),
            Some(Decl::Struct(s)) => Tipo::Registro(self.campos(&s.fields, pos)),
            Some(Decl::Alias(a)) => self.tipo(&a.ty, pos),
            None if simples == "Timestamp" => Tipo::Data,
            _ => {
                self.erro(pos, format!("tipo '{nome}' sem esquema"));
                Tipo::Vazio
            }
        }
    }

    fn campos(&mut self, campos: &[Field], pos: Pos) -> Vec<(String, Tipo)> {
        campos
            .iter()
            .map(|c| (c.name.name.clone(), self.tipo(&c.ty, pos)))
            .collect()
    }
}

/// Nomes e valores, completando os implícitos como a análise semântica.
fn valores(v: &[Variant]) -> Vec<(String, u64)> {
    let mut proximo = 0;
    v.iter()
        .map(|x| {
            let valor = x.value.map_or(proximo, |l| l.value);
            proximo = valor.saturating_add(1);
            (x.name.name.clone(), valor)
        })
        .collect()
}

fn nome_decl(d: &Decl) -> &str {
    match d {
        Decl::Alias(a) => &a.name.name,
        Decl::Enum(e) => &e.name.name,
        Decl::Flags(f) => &f.name.name,
        Decl::Struct(s) => &s.name.name,
        Decl::Interface(i) => &i.name.name,
    }
}

/// O esquema que o planejador vê, em JSON com dois espaços.
#[must_use]
pub fn json(catalogo: &[Ferramenta]) -> String {
    let lista = catalogo
        .iter()
        .map(|f| {
            let do_plano: Vec<(&str, &Tipo)> = f
                .params
                .iter()
                .filter(|p| p.papel == Papel::Plano)
                .map(|p| (p.nome.as_str(), &p.tipo))
                .collect();
            let origem = match f.origem {
                Origin::System => "SYSTEM",
                Origin::Local => "LOCAL",
                Origin::External => "EXTERNAL",
                Origin::Stored => "stored",
                Origin::Args => "args",
            };
            Json::Objeto(vec![
                ("nome".into(), Json::Texto(f.nome.clone())),
                ("descricao".into(), Json::Texto(f.desc.clone())),
                ("risco".into(), Json::Texto(format!("{:?}", f.risco))),
                ("origem".into(), Json::Texto(origem.into())),
                ("entrada".into(), objeto(&do_plano)),
                ("saida".into(), esquema(&f.saida)),
                ("erro".into(), esquema(&f.erro)),
            ])
        })
        .collect();
    let mut out = String::new();
    let raiz = Json::Objeto(vec![("ferramentas".into(), Json::Lista(lista))]);
    escreve(&raiz, 0, &mut out);
    out.push('\n');
    out
}

fn objeto(campos: &[(&str, &Tipo)]) -> Json {
    let props = campos
        .iter()
        .map(|(n, t)| ((*n).to_string(), esquema(t)))
        .collect();
    let req = campos
        .iter()
        .map(|(n, _)| Json::Texto((*n).to_string()))
        .collect();
    Json::Objeto(vec![
        ("tipo".into(), Json::Texto("object".into())),
        ("propriedades".into(), Json::Objeto(props)),
        ("obrigatorios".into(), Json::Lista(req)),
        ("adicionais".into(), Json::Bool(false)),
    ])
}

/// Esquema JSON de um tipo.
fn esquema(t: &Tipo) -> Json {
    let texto = |s: &str| Json::Texto(s.into());
    let nomes =
        |v: &[(String, u64)]| Json::Lista(v.iter().map(|(n, _)| Json::Texto(n.clone())).collect());
    match t {
        Tipo::Vazio => Json::Nulo,
        Tipo::Bool => prim(Prim::Bool),
        Tipo::Inteiro(p) => prim(*p),
        Tipo::Texto(n) => Json::Objeto(vec![
            ("tipo".into(), texto("string")),
            ("tamanhoMaximo".into(), Json::Int(i128::from(*n))),
        ]),
        Tipo::Data => Json::Objeto(vec![
            ("tipo".into(), texto("integer")),
            (
                "descricao".into(),
                texto("nanossegundos desde 1970-01-01 UTC"),
            ),
        ]),
        Tipo::Enum(_, aberta, v) => {
            let mut campos = vec![
                ("tipo".into(), texto("string")),
                ("valores".into(), nomes(v)),
            ];
            if *aberta {
                campos.push((
                    "descricao".into(),
                    texto("enumeração aberta: valores novos podem aparecer"),
                ));
            }
            Json::Objeto(campos)
        }
        Tipo::Bits(_, v) => Json::Objeto(vec![
            ("tipo".into(), texto("array")),
            (
                "itens".into(),
                Json::Objeto(vec![
                    ("tipo".into(), texto("string")),
                    ("valores".into(), nomes(v)),
                ]),
            ),
            ("unicos".into(), Json::Bool(true)),
        ]),
        Tipo::Lista(e, n) => Json::Objeto(vec![
            ("tipo".into(), texto("array")),
            ("itens".into(), esquema(e)),
            ("tamanhoMaximo".into(), Json::Int(i128::from(*n))),
        ]),
        Tipo::Registro(c) => {
            let campos: Vec<(&str, &Tipo)> = c.iter().map(|(n, t)| (n.as_str(), t)).collect();
            objeto(&campos)
        }
    }
}

/// A tabela `FERRAMENTAS` em Rust, para a crate `ai/catalogo`.
#[must_use]
pub fn rust(catalogo: &[Ferramenta]) -> String {
    let mut out = String::from(
        "/// O catálogo da imagem, em ordem de nome.\npub static FERRAMENTAS: &[Ferramenta] = &[\n",
    );
    for f in catalogo {
        let params = f.params.iter().fold(String::new(), |mut s, p| {
            let _ = write!(
                s,
                "Param {{ nome: {:?}, papel: Papel::{:?}, tipo: {} }}, ",
                p.nome,
                p.papel,
                tipo_rs(&p.tipo)
            );
            s
        });
        let _ = writeln!(
            out,
            "    Ferramenta {{ nome: {:?}, desc: {:?}, risco: Risco::{:?}, origem: Origem::{:?}, interface: {:?}, rotulo: {:#018x}, params: &[{params}], saida: {}, erro: {} }},",
            f.nome,
            f.desc,
            f.risco,
            f.origem,
            f.interface,
            f.rotulo,
            tipo_rs(&f.saida),
            tipo_rs(&f.erro),
        );
    }
    out.push_str("];\n");
    out
}

fn tipo_rs(t: &Tipo) -> String {
    let base = |r: Repr| match r {
        Repr::U8 => 1,
        Repr::U16 => 2,
        Repr::U32 => 4,
    };
    let valores = |v: &[(String, u64)]| {
        v.iter().fold(String::new(), |mut s, (n, x)| {
            let _ = write!(s, "({n:?}, {x}), ");
            s
        })
    };
    match t {
        Tipo::Vazio => "Tipo::Vazio".into(),
        Tipo::Bool => "Tipo::Bool".into(),
        Tipo::Data => "Tipo::Data".into(),
        Tipo::Inteiro(p) => format!("Tipo::{p:?}"),
        Tipo::Texto(n) => format!("Tipo::Texto({n})"),
        Tipo::Enum(r, aberta, v) => format!(
            "Tipo::Enum {{ bytes: {}, aberta: {aberta}, valores: &[{}] }}",
            base(*r),
            valores(v)
        ),
        Tipo::Bits(r, v) => format!(
            "Tipo::Bits {{ bytes: {}, bits: &[{}] }}",
            base(*r),
            valores(v)
        ),
        Tipo::Lista(e, n) => format!("Tipo::Lista(&{}, {n})", tipo_rs(e)),
        Tipo::Registro(c) => {
            let campos = c.iter().fold(String::new(), |mut s, (n, t)| {
                let _ = write!(s, "({n:?}, {}), ", tipo_rs(t));
                s
            });
            format!("Tipo::Registro(&[{campos}])")
        }
    }
}

fn prim(p: Prim) -> Json {
    let (tipo, min, max): (&str, i128, i128) = match p {
        Prim::Bool => return Json::Objeto(vec![("tipo".into(), Json::Texto("boolean".into()))]),
        Prim::U8 => ("integer", 0, i128::from(u8::MAX)),
        Prim::U16 => ("integer", 0, i128::from(u16::MAX)),
        Prim::U32 => ("integer", 0, i128::from(u32::MAX)),
        Prim::U64 => ("integer", 0, i128::from(u64::MAX)),
        Prim::I8 => ("integer", i128::from(i8::MIN), i128::from(i8::MAX)),
        Prim::I16 => ("integer", i128::from(i16::MIN), i128::from(i16::MAX)),
        Prim::I32 => ("integer", i128::from(i32::MIN), i128::from(i32::MAX)),
        Prim::I64 => ("integer", i128::from(i64::MIN), i128::from(i64::MAX)),
    };
    Json::Objeto(vec![
        ("tipo".into(), Json::Texto(tipo.into())),
        ("minimo".into(), Json::Int(min)),
        ("maximo".into(), Json::Int(max)),
    ])
}

/// Escreve `j` com dois espaços por nível.
fn escreve(j: &Json, nivel: usize, out: &mut String) {
    let pad = "  ".repeat(nivel + 1);
    let fim = "  ".repeat(nivel);
    match j {
        Json::Nulo => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Int(n) => out.push_str(&n.to_string()),
        Json::Texto(s) => escreve_texto(s, out),
        Json::Lista(v) if v.is_empty() => out.push_str("[]"),
        Json::Lista(v) => {
            out.push_str("[\n");
            for (i, x) in v.iter().enumerate() {
                out.push_str(&pad);
                escreve(x, nivel + 1, out);
                if i + 1 < v.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&fim);
            out.push(']');
        }
        Json::Objeto(v) if v.is_empty() => out.push_str("{}"),
        Json::Objeto(v) => {
            out.push_str("{\n");
            for (i, (k, x)) in v.iter().enumerate() {
                out.push_str(&pad);
                escreve_texto(k, out);
                out.push_str(": ");
                escreve(x, nivel + 1, out);
                if i + 1 < v.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&fim);
            out.push('}');
        }
    }
}

fn escreve_texto(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
