//! A ponte entre o catálogo (`ai/catalogo`, tipos do OIDL) e o OPS: as
//! ferramentas como o plano as vê, o corpo de cada chamada (ADR 0033) e a volta
//! dele para um valor com origem.
//!
//! O plano não vê o que não é dele: autorização, etiquetas e paginação são
//! preenchidas aqui, e o campo `origin` de um retorno vira etiqueta.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use catalogo::{Ferramenta, Origem, Papel, Param, Risco, SUFIXO_HORA, Tipo};
use oidl_rt::{Reader, Writer};
use ojson::Number;
use ops::{
    ArgValue, Call, Catalog, Data, Error, ErrorKind, Expr, ExprKind, Labels, Origin, Plan, Pos,
    Record, Ret, StepArg, Stmt, StmtKind, Tool, Type, Value,
};

/// Maior corpo de argumentos que o `policyd` aceita.
pub const MAX_CORPO: usize = 3584;
/// Maior texto que uma ferramenta paginada junta.
pub const MAX_TEXTO: usize = 256 * 1024;
const DIA_NS: i64 = 86_400_000_000_000;

/// O tipo do catálogo como o plano o vê. A memória fica para sempre: o
/// catálogo é fixo, e a ponte é montada uma vez.
fn tipo(t: &Tipo) -> Type {
    match t {
        Tipo::Texto(_) | Tipo::Enum { .. } => Type::Text,
        Tipo::Bool => Type::Bool,
        Tipo::Data => Type::Date,
        Tipo::Lista(item, _) => Type::List(Box::leak(Box::new(tipo(item)))),
        Tipo::Registro(campos) => {
            let mut vistos = Vec::new();
            for (nome, t) in campos.iter().filter(|c| catalogo::campo_do_plano(c.0)) {
                vistos.push((*nome, tipo(t)));
                if *t == Tipo::Data {
                    let hora = String::leak(format!("{nome}{SUFIXO_HORA}"));
                    vistos.push((&*hora, Type::Text));
                }
            }
            Type::Record(Box::leak(Box::new(Record {
                name: "registro",
                fields: Vec::leak(vistos),
            })))
        }
        _ => Type::Number,
    }
}

/// As ferramentas como o plano as vê.
pub struct Ponte {
    todas: Vec<Tool>,
    /// Sem as que o modelo não chama (ADR 0102).
    do_modelo: Vec<Tool>,
}

impl Default for Ponte {
    fn default() -> Self {
        Self::nova()
    }
}

impl Ponte {
    /// Monta a ponte; uma vez por processo.
    #[must_use]
    pub fn nova() -> Self {
        let ferramenta = |f: &'static Ferramenta| Tool {
            name: f.nome,
            params: Vec::leak(
                f.params
                    .iter()
                    .filter(|p| p.do_plano())
                    .map(|p| (p.nome, ops::Param::Value(tipo(&p.tipo))))
                    .collect(),
            ),
            ret: match &f.saida {
                Tipo::Vazio => Ret::Nothing,
                t => Ret::Value(tipo(t)),
            },
            origin: match f.origem {
                Origem::System => Origin::Fixed(Labels::SYSTEM),
                Origem::Local => Origin::Fixed(Labels::LOCAL),
                Origem::External => Origin::Fixed(Labels::EXTERNAL),
                Origem::Stored => Origin::Stored,
                Origem::Args => Origin::Fixed(Labels::NONE),
            },
            effect: tem_efeito(f),
        };
        let todas: Vec<Tool> = catalogo::do_plano().map(ferramenta).collect();
        let do_modelo = todas
            .iter()
            .filter(|t| catalogo::ferramenta(t.name).is_some_and(Ferramenta::do_modelo))
            .copied()
            .collect();
        Self { todas, do_modelo }
    }

    /// O catálogo para o `ops`.
    #[must_use]
    pub fn catalogo(&self) -> Catalog<'_> {
        &self.todas
    }

    /// O catálogo de um plano que o modelo escreveu.
    #[must_use]
    pub fn catalogo_do_modelo(&self) -> Catalog<'_> {
        &self.do_modelo
    }

    fn saida(&self, f: &Ferramenta) -> Option<Type> {
        match self.todas.iter().find(|t| t.name == f.nome)?.ret {
            Ret::Value(t) => Some(t),
            _ => None,
        }
    }

    /// O que só o catálogo do sistema sabe de um plano já aceito pelo `ops`:
    /// textos grandes demais, nomes de enumeração e números fora da faixa
    /// escritos no plano, e `today()` sem relógio.
    ///
    /// # Errors
    ///
    /// O primeiro defeito, para nenhum passo rodar.
    pub fn confere(&self, plano: &Plan, tem_hoje: bool) -> Result<(), Error> {
        bloco(&plano.body, tem_hoje)
    }
}

/// A ferramenta muda algo?
#[must_use]
pub fn tem_efeito(f: &Ferramenta) -> bool {
    f.risco != Risco::R0
}

fn recusa(pos: Pos, motivo: String) -> Error {
    let kind = ErrorKind::Argument(motivo);
    Error { kind, pos }
}

fn bloco(corpo: &[Stmt], tem_hoje: bool) -> Result<(), Error> {
    for s in corpo {
        match &s.kind {
            StmtKind::Let { value, .. } => expressao(value, tem_hoje)?,
            StmtKind::Call(c) => chamada(c, s.pos, tem_hoje)?,
            StmtKind::If {
                branches,
                otherwise,
            } => {
                for (condicao, corpo) in branches {
                    expressao(condicao, tem_hoje)?;
                    bloco(corpo, tem_hoje)?;
                }
                bloco(otherwise, tem_hoje)?;
            }
            StmtKind::For { list, body, .. } => {
                expressao(list, tem_hoje)?;
                bloco(body, tem_hoje)?;
            }
        }
    }
    Ok(())
}

/// A recursão tem o limite de altura que o leitor do OPS já conferiu.
fn expressao(e: &Expr, tem_hoje: bool) -> Result<(), Error> {
    use ExprKind as E;
    let ver = |e: &Expr| expressao(e, tem_hoje);
    match &e.kind {
        E::Text(_) | E::Number(_) | E::Bool(_) | E::Var(_) => Ok(()),
        E::List(v) | E::And(v) | E::Or(v) => v.iter().try_for_each(ver),
        E::Field(a, _) | E::Len(a) | E::Not(a) => ver(a),
        E::Index(a, b) | E::Compare(_, a, b) => ver(a).and_then(|()| ver(b)),
        E::Call(c) => chamada(c, e.pos, tem_hoje),
    }
}

fn chamada(c: &Call, pos: Pos, tem_hoje: bool) -> Result<(), Error> {
    if c.name == "today" && !tem_hoje {
        let motivo = "today(), porque a data de hoje não está disponível";
        return Err(recusa(pos, motivo.to_string()));
    }
    let params = catalogo::ferramenta(&c.name).map_or(&[][..], |f| f.params);
    for (i, a) in c.args.iter().enumerate() {
        expressao(&a.value, tem_hoje)?;
        let mut do_plano = params.iter().filter(|p| p.do_plano());
        let param = match &a.name {
            Some(n) => do_plano.find(|p| p.nome == n),
            None => do_plano.nth(i),
        };
        let escrito = match &a.value.kind {
            ExprKind::Text(t) => Dado::Texto(t),
            ExprKind::Number(n) => Dado::Numero(*n),
            _ => continue,
        };
        if let Some(p) = param {
            no_fio(p, escrito).map_err(|e| recusa(a.value.pos, e))?;
        }
    }
    Ok(())
}

/// Um argumento simples.
#[derive(Clone, Copy)]
enum Dado<'a> {
    Texto(&'a str),
    Numero(Number),
    Logico(bool),
    Data(i32),
}

/// O mesmo argumento como vai no fio.
enum Fio<'a> {
    Texto(&'a str, usize),
    /// Os bits do inteiro e quantos bytes ele tem.
    Inteiro(u64, u8),
}

fn no_fio<'a>(p: &Param, d: Dado<'a>) -> Result<Fio<'a>, String> {
    let nome = p.nome;
    let inteiro = |bytes: u8, sinal: bool| {
        let Dado::Numero(n) = d else {
            return Err(format!("{nome}: esperava um número"));
        };
        let bits = u32::from(bytes) * 8;
        let v = n.to_i64().map(i128::from);
        let faixa = if sinal {
            -(1i128 << (bits - 1))..(1i128 << (bits - 1))
        } else {
            0..(1i128 << bits)
        };
        v.filter(|v| faixa.contains(v))
            .and_then(|_| n.to_i64())
            .map(|v| Fio::Inteiro(v.cast_unsigned(), bytes))
            .ok_or_else(|| format!("{nome}: número fora da faixa"))
    };
    match (&p.tipo, d) {
        (Tipo::Texto(max), Dado::Texto(t)) => {
            let max = usize::try_from(*max).unwrap_or(0);
            if t.len() > max {
                return Err(format!("{nome}: texto com mais de {max} bytes"));
            }
            Ok(Fio::Texto(t, max))
        }
        (Tipo::Enum { bytes, valores, .. }, Dado::Texto(t)) => {
            let valor = valores.iter().find(|v| v.0 == t);
            valor.map(|v| Fio::Inteiro(v.1, *bytes)).ok_or_else(|| {
                let nomes: Vec<&str> = valores.iter().map(|v| v.0).collect();
                format!("{nome}: esperava {}", nomes.join(", "))
            })
        }
        (Tipo::Bool, Dado::Logico(b)) => Ok(Fio::Inteiro(b.into(), 1)),
        (Tipo::Data, Dado::Data(dias)) => {
            let ns = i64::from(dias).checked_mul(DIA_NS);
            let ns = ns.ok_or_else(|| format!("{nome}: data fora da faixa"))?;
            Ok(Fio::Inteiro(ns.cast_unsigned(), 8))
        }
        (Tipo::U8, _) => inteiro(1, false),
        (Tipo::U16, _) => inteiro(2, false),
        (Tipo::U32, _) => inteiro(4, false),
        (Tipo::U64, _) => inteiro(8, false),
        (Tipo::I8, _) => inteiro(1, true),
        (Tipo::I16, _) => inteiro(2, true),
        (Tipo::I32, _) => inteiro(4, true),
        (Tipo::I64, _) => inteiro(8, true),
        _ => Err(format!("{nome}: tipo errado")),
    }
}

/// Alinhamento e tamanho de um tipo na cabeça (ADR 0033).
fn medida(t: &Tipo) -> (usize, usize) {
    match t {
        Tipo::Vazio => (1, 0),
        Tipo::Bool | Tipo::U8 | Tipo::I8 => (1, 1),
        Tipo::U16 | Tipo::I16 => (2, 2),
        Tipo::U32 | Tipo::I32 => (4, 4),
        Tipo::U64 | Tipo::I64 | Tipo::Data => (8, 8),
        Tipo::Texto(_) | Tipo::Lista(..) => (4, 8),
        Tipo::Enum { bytes, .. } | Tipo::Bits { bytes, .. } => {
            (usize::from(*bytes), usize::from(*bytes))
        }
        Tipo::Registro(campos) => {
            let (align, fim) = estrutura(campos.iter().map(|c| &c.1));
            (align, fim.next_multiple_of(align))
        }
    }
}

fn estrutura<'a>(campos: impl Iterator<Item = &'a Tipo>) -> (usize, usize) {
    campos.fold((1, 0), |(maior, fim), t| {
        let (align, tamanho) = medida(t);
        (maior.max(align), fim.next_multiple_of(align) + tamanho)
    })
}

/// Uma chamada pronta: o corpo com `auth` em zero e uma etiqueta por
/// parâmetro do plano, como o `policyd` pede.
pub struct Chamada {
    /// O corpo.
    pub corpo: Vec<u8>,
    /// As etiquetas.
    pub etiquetas: Vec<u8>,
}

impl Chamada {
    /// Põe o número da autorização no corpo; ele é o primeiro parâmetro.
    pub fn autoriza(&mut self, auth: u64) {
        if let Some(b) = self.corpo.first_chunk_mut() {
            *b = auth.to_le_bytes();
        }
    }
}

/// Codifica a chamada de `f`. `origem` são as etiquetas do passo inteiro, que
/// uma ferramenta de gravação guarda junto do dado (ADR 0083, item 4).
///
/// # Errors
///
/// O argumento que não cabe no contrato da ferramenta.
pub fn codifica(
    f: &Ferramenta,
    args: &[StepArg<'_>],
    origem: Labels,
    cursor: u64,
) -> Result<Chamada, String> {
    let grande = |_| String::from("argumentos grandes demais");
    let mut corpo = alloc::vec![0u8; MAX_CORPO];
    let mut etiquetas = Vec::new();
    let (_, cabeca) = estrutura(f.params.iter().map(|p| &p.tipo));
    let mut w = Writer::new(&mut corpo, cabeca).map_err(grande)?;
    for p in f.params {
        let fio = match p.papel {
            Papel::Auth => Fio::Inteiro(0, 8),
            Papel::Rotulos => Fio::Inteiro(origem.bits().into(), 1),
            Papel::Plano if !p.do_plano() => {
                etiquetas.push(Labels::SYSTEM.bits());
                Fio::Inteiro(cursor, 8)
            }
            Papel::Plano => {
                let arg = args.iter().find(|a| a.name == p.nome);
                let Some(ArgValue::Value(v)) = arg.map(|a| &a.value) else {
                    return Err(format!("{}: falta o argumento", p.nome));
                };
                etiquetas.push(v.labels().bits());
                let dado = match v.data() {
                    Data::Text(t) => Dado::Texto(t),
                    Data::Number(n) => Dado::Numero(*n),
                    Data::Bool(b) => Dado::Logico(*b),
                    Data::Date(d) => Dado::Data(*d),
                    Data::List(_) | Data::Record(..) => {
                        return Err(format!("{}: tipo errado", p.nome));
                    }
                };
                no_fio(p, dado)?
            }
        };
        // Os bits de cima de um inteiro menor já foram conferidos.
        #[allow(clippy::cast_possible_truncation)]
        match fio {
            Fio::Texto(t, max) => w.string(t, max),
            Fio::Inteiro(v, 1) => w.u8(v as u8),
            Fio::Inteiro(v, 2) => w.u16(v as u16),
            Fio::Inteiro(v, 4) => w.u32(v as u32),
            Fio::Inteiro(v, _) => w.u64(v),
        }
        .map_err(grande)?;
    }
    let n = w.finish();
    corpo.truncate(n);
    Ok(Chamada { corpo, etiquetas })
}

/// `AAAA-MM-DD`.
#[must_use]
pub fn data_texto(dias: i32) -> String {
    // Calendário civil a partir de 0000-03-01, em eras de 400 anos.
    let z = i64::from(dias) + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (dia, mes) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let ano = yoe + era * 400 + i64::from(mes <= 2);
    format!("{ano:04}-{mes:02}-{dia:02}")
}

/// O dia de um instante em nanossegundos.
#[must_use]
pub fn dia(ns: i64) -> i32 {
    i32::try_from(ns.div_euclid(DIA_NS)).unwrap_or(0)
}

fn hora_texto(ns: i64) -> String {
    let minutos = ns.rem_euclid(DIA_NS) / 60_000_000_000;
    format!("{:02}:{:02} UTC", minutos / 60, minutos % 60)
}

/// Um campo do retorno, que as páginas seguintes completam.
enum Parte {
    Texto(String),
    Lista(Vec<Value>),
    Outra(Value),
}

/// O retorno de uma ferramenta, lido página a página.
pub struct Retorno {
    f: &'static Ferramenta,
    tipo: Option<Type>,
    partes: Vec<Parte>,
    /// A origem gravada que o próprio retorno declarou.
    origem: Labels,
}

/// Para onde a leitura foi.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pagina {
    /// Não há mais nada.
    Fim,
    /// O cursor da próxima página.
    Segue(u64),
    /// Um texto passou de [`MAX_TEXTO`].
    Demais,
}

/// Lê os escalares na posição certa.
struct Fonte<'a>(Reader<'a>);

impl<'a> Fonte<'a> {
    fn sem_sinal(&mut self, bytes: usize) -> Option<u64> {
        match bytes {
            1 => self.0.u8().ok().map(u64::from),
            2 => self.0.u16().ok().map(u64::from),
            4 => self.0.u32().ok().map(u64::from),
            _ => self.0.u64().ok(),
        }
    }

    fn texto(&mut self, max: u64) -> Option<&'a str> {
        self.0.string(usize::try_from(max).ok()?).ok()
    }

    /// Os itens de uma lista; o tamanho dela já foi conferido com o corpo.
    fn lista(&mut self, item: &Tipo, max: u64, tipo: Type) -> Option<Vec<Value>> {
        let Type::List(tipo) = tipo else { return None };
        let (_, tamanho) = medida(item);
        let itens = self.0.vec(usize::try_from(max).ok()?, tamanho).ok()?;
        (0..itens.count())
            .map(|i| self.valor(item, itens.off() + i * tamanho, *tipo))
            .collect()
    }

    fn valor(&mut self, t: &Tipo, em: usize, tipo: Type) -> Option<Value> {
        self.0.seek(em);
        let de = Labels::NONE;
        let numero = |v: i64| Value::number(Number::int(v), de);
        Some(match t {
            Tipo::Bool => Value::bool(self.0.bool().ok()?, de),
            Tipo::Texto(max) => Value::text(self.texto(*max)?, de),
            Tipo::Data => Value::date(dia(self.0.i64().ok()?), de),
            Tipo::Enum { bytes, valores, .. } => {
                let v = self.sem_sinal(usize::from(*bytes))?;
                Value::text(valores.iter().find(|x| x.1 == v)?.0, de)
            }
            Tipo::I8 => numero(self.0.u8().ok()?.cast_signed().into()),
            Tipo::I16 => numero(self.0.u16().ok()?.cast_signed().into()),
            Tipo::I32 => numero(self.0.u32().ok()?.cast_signed().into()),
            Tipo::I64 => numero(self.0.i64().ok()?),
            Tipo::U8 | Tipo::U16 | Tipo::U32 | Tipo::U64 | Tipo::Bits { .. } => {
                let v = self.sem_sinal(medida(t).1)?;
                numero(i64::try_from(v).ok()?)
            }
            Tipo::Lista(item, max) => {
                let itens = self.lista(item, *max, tipo)?;
                let de = uniao(&itens);
                Value::list(itens, de)
            }
            Tipo::Registro(campos) => {
                let Type::Record(registro) = tipo else {
                    return None;
                };
                let mut valores = Vec::new();
                let mut origem = Labels::NONE;
                self.campos(campos, em, registro, |lido| match lido {
                    Lido::Campo(v) => valores.push(v),
                    Lido::Origem(o) => origem = o,
                    Lido::Cursor(_) => {}
                })?;
                Value::record(registro, valores, origem)
            }
            Tipo::Vazio => return None,
        })
    }

    /// Os campos de um registro, na ordem do contrato.
    fn campos(
        &mut self,
        campos: &[(&str, Tipo)],
        em: usize,
        registro: &'static Record,
        mut recebe: impl FnMut(Lido),
    ) -> Option<()> {
        let mut fim = em;
        for (nome, t) in campos {
            let (align, tamanho) = medida(t);
            let aqui = fim.next_multiple_of(align);
            fim = aqui + tamanho;
            if *nome == "origin" {
                self.0.seek(aqui);
                // Origem ausente ou desconhecida é a pior.
                let bits = u8::try_from(self.sem_sinal(tamanho)?).ok();
                let origem = bits.filter(|b| *b != 0).and_then(Labels::from_bits);
                recebe(Lido::Origem(origem.unwrap_or(Labels::EXTERNAL)));
            } else if *nome == "next" {
                self.0.seek(aqui);
                recebe(Lido::Cursor(self.sem_sinal(tamanho)?));
            } else if catalogo::campo_do_plano(nome) {
                recebe(Lido::Campo(self.valor(t, aqui, registro.field(nome)?)?));
                if *t == Tipo::Data {
                    self.0.seek(aqui);
                    let hora = hora_texto(self.0.i64().ok()?);
                    recebe(Lido::Campo(Value::text(&hora, Labels::NONE)));
                }
            }
        }
        Some(())
    }
}

enum Lido {
    Campo(Value),
    Origem(Labels),
    Cursor(u64),
}

/// A origem do que decidiu quais itens há numa lista: a deles. Vazia, só diz
/// que não há nada ali, e isso é do sistema local.
fn uniao(itens: &[Value]) -> Labels {
    if itens.is_empty() {
        return Labels::LOCAL;
    }
    let junta = |l: Labels, v: &Value| l.union(v.labels());
    itens.iter().fold(Labels::NONE, junta)
}

impl Retorno {
    /// Um retorno ainda sem páginas.
    #[must_use]
    pub fn novo(ponte: &Ponte, f: &'static Ferramenta) -> Self {
        Self {
            f,
            tipo: ponte.saida(f),
            partes: Vec::new(),
            origem: Labels::NONE,
        }
    }

    /// Lê a resposta de uma chamada; `None` se ela não segue o contrato.
    pub fn pagina(&mut self, corpo: &[u8]) -> Option<Pagina> {
        let saida = &self.f.saida;
        let mut fonte = Fonte(Reader::new(corpo, medida(saida).1).ok()?);
        let mut lidas = Vec::new();
        let mut cursor = 0;
        match (saida, self.tipo) {
            (Tipo::Vazio, _) => {}
            (Tipo::Registro(campos), Some(Type::Record(registro))) => {
                fonte.campos(campos, 0, registro, |lido| match lido {
                    Lido::Campo(v) => lidas.push(v),
                    Lido::Origem(o) => self.origem = self.origem.union(o),
                    Lido::Cursor(c) => cursor = c,
                })?;
            }
            (t, Some(tipo)) => lidas.push(fonte.valor(t, 0, tipo)?),
            (_, None) => return None,
        }
        fonte.0.finish().ok()?;
        self.junta(&lidas);
        let texto = |p: &Parte| matches!(p, Parte::Texto(t) if t.len() > MAX_TEXTO);
        // Os itens a mais ficam, para o interpretador ver que passou.
        let lista = |p: &Parte| matches!(p, Parte::Lista(v) if v.len() > ops::MAX_LIST);
        Some(match cursor {
            _ if self.partes.iter().any(texto) => Pagina::Demais,
            0 => Pagina::Fim,
            _ if self.partes.iter().any(lista) => Pagina::Fim,
            _ => Pagina::Segue(cursor),
        })
    }

    fn junta(&mut self, lidas: &[Value]) {
        let primeira = self.partes.is_empty();
        for (i, v) in lidas.iter().enumerate() {
            let itens = || (0..).map_while(|i| v.child(i));
            if primeira {
                self.partes.push(match v.data() {
                    Data::Text(t) => Parte::Texto(t.to_string()),
                    Data::List(_) => Parte::Lista(itens().collect()),
                    _ => Parte::Outra(v.clone()),
                });
                continue;
            }
            match (&mut self.partes[i], v.data()) {
                (Parte::Texto(antes), Data::Text(t)) => antes.push_str(t),
                (Parte::Lista(antes), Data::List(_)) => antes.extend(itens()),
                _ => {}
            }
        }
    }

    /// O valor inteiro; `None` numa ferramenta que não devolve nada.
    #[must_use]
    pub fn valor(self) -> Option<Value> {
        let mut valores: Vec<Value> = self
            .partes
            .into_iter()
            .map(|p| match p {
                Parte::Texto(t) => Value::text(&t, Labels::NONE),
                Parte::Lista(v) => {
                    let de = uniao(&v);
                    Value::list(v, de)
                }
                Parte::Outra(v) => v,
            })
            .collect();
        match self.tipo? {
            Type::Record(r) => Some(Value::record(r, valores, self.origem)),
            _ => valores.pop(),
        }
    }
}

/// O motivo que a ferramenta deu para falhar, no lugar do modelo (ADR 0081,
/// item 7); `None` se a resposta não segue o contrato.
#[must_use]
pub fn erro(f: &Ferramenta, corpo: &[u8]) -> Option<String> {
    let mut fonte = Fonte(Reader::new(corpo, medida(&f.erro).1).ok()?);
    let Tipo::Enum { bytes, valores, .. } = &f.erro else {
        return None;
    };
    let v = fonte.sem_sinal(usize::from(*bytes))?;
    fonte.0.finish().ok()?;
    let nome = valores.iter().find(|x| x.1 == v)?.0;
    Some(match motivo(nome) {
        "" => format!("a ferramenta respondeu {nome}"),
        m => String::from(m),
    })
}

/// O que cada erro do catálogo diz ao usuário.
pub(crate) fn motivo(nome: &str) -> &'static str {
    match nome {
        "Locked" => "os dados do usuário ainda estão trancados",
        "NotFound" => "não encontrado",
        "AlreadyExists" => "já existe",
        "NotDirectory" => "não é uma pasta",
        "TooLarge" => "grande demais",
        "Denied" => "sem permissão",
        "Io" => "erro de leitura ou gravação",
        "BadPath" => "caminho inválido",
        "IsDirectory" => "é uma pasta",
        "NotEmpty" => "a pasta não está vazia",
        "NotText" => "o arquivo não é de texto",
        "NoSpace" => "não há espaço no disco",
        "Full" => "a memória está cheia",
        "Unavailable" => "o serviço não está disponível",
        "BadExpression" => "não entendi a conta (escreva 1000, e não 1.000)",
        "DivisionByZero" => "divisão por zero",
        "Overflow" => "o resultado é grande demais",
        "BadUrl" => "endereço inválido",
        "Resolve" => "o endereço não existe",
        "Connect" => "não consegui conectar",
        "Tls" => "a conexão não é segura",
        "Status" => "o site respondeu com erro",
        "BadType" => "tipo de conteúdo não aceito",
        "Timeout" => "o site demorou demais",
        "Storage" => "não consegui guardar a página",
        _ => "",
    }
}
