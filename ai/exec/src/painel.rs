//! O cartão da Tarefa, em HUD Spec (ADR 0077): os passos com a situação de
//! cada um, o que o plano mostrou e como terminou.
//!
//! O `cockpit` recusa a spec inteira por um campo fora do esquema, e parte do
//! texto vem de fora: por isso todo texto passa por [`texto`], e o cartão tem
//! um teto de bytes que ele não ultrapassa.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::Write as _;

use oai::anel::Confianca;
use ojson::Number;
use ops::{Data, Labels, Record, Value};

use crate::ponte::data_texto;

/// Bytes dos resultados num cartão. Com os passos e os títulos, a spec fica
/// abaixo dos 64 KiB do contrato.
const MAX_RESULTADOS: usize = 40 * 1024;
/// Painéis de resultado; os outros são do próprio cartão.
const MAX_PAINEIS: usize = 26;
/// Passos à vista: os últimos.
const MAX_PASSOS: usize = 40;
/// Bytes de uma célula de resultado e de uma de passo.
const CELULA: usize = 512;
const CELULA_PASSO: usize = 120;
/// Bytes de um painel de texto.
const TEXTO: usize = 4096;
const TITULO: usize = 256;

/// O começo de `s` com até `max` bytes, sem partir um caractere.
pub(crate) fn corta(s: &str, max: usize) -> &str {
    let mut fim = s.len().min(max);
    while !s.is_char_boundary(fim) {
        fim -= 1;
    }
    &s[..fim]
}

/// `s` como texto JSON, com até `max` bytes e sem os caracteres que forjam o
/// que aparece na tela (os que o esquema da HUD Spec proíbe).
fn texto(s: &str, max: usize, linhas: bool) -> String {
    let inteiro = s.len() <= max;
    let visivel = if inteiro { s } else { corta(s, max - 3) };
    let mut out = String::from("\"");
    for c in visivel.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' if linhas => out.push_str("\\n"),
            '\t' if linhas => out.push_str("\\t"),
            _ if c.is_control() => out.push(' '),
            '\u{2028}' | '\u{2029}' => out.push(' '),
            '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}' => {}
            _ => out.push(c),
        }
    }
    if !inteiro {
        out.push('…');
    }
    if out.len() == 1 {
        out.push('-');
    }
    out.push('"');
    out
}

/// Um decimal como o JSON e o OPS o escrevem.
pub(crate) fn decimal(n: Number) -> String {
    let casas = usize::from(n.scale);
    let sinal = if n.mantissa < 0 { "-" } else { "" };
    let digitos = format!("{:0>1$}", n.mantissa.unsigned_abs(), casas + 1);
    let (inteiro, fracao) = digitos.split_at(digitos.len() - casas);
    if casas == 0 {
        format!("{sinal}{inteiro}")
    } else {
        format!("{sinal}{inteiro}.{fracao}")
    }
}

/// A HUD Spec aceita até 18 dígitos.
fn cabe_como_numero(n: Number) -> bool {
    n.mantissa.unsigned_abs() < 1_000_000_000_000_000_000
}

/// Um valor em texto simples, com até uns `max` bytes: é o que o leitor lê e o
/// que cabe numa célula.
pub(crate) fn por_extenso(v: &Value, max: usize) -> String {
    let mut out = String::new();
    escreve(v, max, &mut out);
    out
}

fn escreve(v: &Value, max: usize, out: &mut String) {
    let sobra = max.saturating_sub(out.len());
    match v.data() {
        Data::Text(t) => out.push_str(corta(t, sobra)),
        Data::Number(n) => out.push_str(&decimal(*n)),
        Data::Bool(b) => out.push_str(if *b { "sim" } else { "não" }),
        Data::Date(d) => out.push_str(&data_texto(*d)),
        Data::List(itens) => {
            for i in 0..itens.len() {
                if i > 0 {
                    out.push('\n');
                }
                if out.len() >= max {
                    return;
                }
                if let Some(item) = v.child(i) {
                    escreve(&item, max, out);
                }
            }
        }
        Data::Record(r, _) => {
            for (i, (nome, _)) in r.fields.iter().enumerate() {
                if out.len() >= max {
                    return;
                }
                let sep = if i > 0 { "; " } else { "" };
                let _ = write!(out, "{sep}{}: ", rotulo(nome));
                if let Some(campo) = v.child(i) {
                    escreve(&campo, max, out);
                }
            }
        }
    }
}

/// Como um campo do catálogo aparece para o usuário.
fn rotulo(nome: &str) -> String {
    let conhecido = match nome {
        "name" => "nome",
        "kind" => "tipo",
        "size" => "tamanho",
        "modified" => "modificado",
        "modified_time" | "date_time" | "utc_time" => "hora",
        "date" | "utc" => "data",
        "path" => "caminho",
        "text" => "texto",
        "synced" => "relógio certo",
        "cpu_percent" => "uso da CPU (%)",
        "memory_used" => "memória usada",
        "memory_total" => "memória total",
        "disk_free" => "disco livre",
        "disk_total" => "disco total",
        "network_up" => "rede ligada",
        "dma_isolated" => "DMA isolado",
        "dma_faults" => "faltas de DMA",
        "dns_in_clear" => "DNS sem cifra",
        "restarted_services" => "serviços reiniciados",
        "file" => "arquivo",
        "redirect" => "redirecionado para",
        _ => return nome.replace('_', " "),
    };
    conhecido.to_string()
}

fn simples(v: &Value) -> bool {
    !matches!(v.data(), Data::List(_) | Data::Record(..))
}

fn filhos(v: &Value) -> impl Iterator<Item = Value> + '_ {
    (0..).map_while(|i| v.child(i))
}

/// Os registros do catálogo não têm nome: um item da memória é o que tem
/// tipo, data e texto.
fn e_lembranca(r: &Record) -> bool {
    ["kind", "date", "text"]
        .iter()
        .all(|nome| r.fields.iter().any(|f| f.0 == *nome))
}

/// A linha de um item da memória.
fn lembranca(r: &Record, item: &Value) -> Vec<String> {
    let campos = r.fields.iter().zip(filhos(item));
    let mut linha: Vec<String> = campos
        .map(|(campo, v)| match (campo.0, v.data()) {
            ("kind", Data::Text(t)) => texto(tipo_de_lembranca(t), CELULA, false),
            _ => celula(&v),
        })
        .collect();
    linha.push(texto(&origem(item.labels()), CELULA, false));
    linha
}

fn tipo_de_lembranca(t: &str) -> &str {
    match t {
        "Episodic" => "conversa",
        "Profile" => "perfil",
        "Semantic" => "documento",
        outro => outro,
    }
}

/// De quem veio, em palavras; `sistema` só se não há mais ninguém.
fn origem(l: Labels) -> String {
    let nomes = [
        (Labels::USER, "você"),
        (Labels::LOCAL, "arquivos"),
        (Labels::EXTERNAL, "de fora"),
        (Labels::AI, "IA"),
    ];
    let de: Vec<&str> = nomes
        .iter()
        .filter(|n| l.contains(n.0))
        .map(|n| n.1)
        .collect();
    if de.is_empty() {
        String::from("sistema")
    } else {
        de.join(", ")
    }
}

fn celula(v: &Value) -> String {
    match v.data() {
        Data::Number(n) if cabe_como_numero(*n) => decimal(*n),
        _ => texto(&por_extenso(v, CELULA + 1), CELULA, false),
    }
}

/// Os painéis de resultado e o que ainda cabe.
#[derive(Default)]
struct Resultados {
    paineis: Vec<String>,
    bytes: usize,
    cortado: bool,
}

impl Resultados {
    fn sobra(&self) -> usize {
        MAX_RESULTADOS - self.bytes
    }

    fn poe(&mut self, painel: String) {
        if painel.len() > self.sobra() || self.paineis.len() == MAX_PAINEIS {
            self.cortado = true;
            return;
        }
        self.bytes += painel.len();
        self.paineis.push(painel);
    }

    /// Junta `itens` já em JSON enquanto cabem com o resto do painel; `None`
    /// se nem o primeiro coube.
    fn junta(&mut self, itens: impl Iterator<Item = String>) -> Option<String> {
        let teto = self.sobra().saturating_sub(4 * 1024);
        let mut out = String::new();
        for item in itens {
            if out.len() + item.len() >= teto {
                self.cortado = true;
                break;
            }
            if !out.is_empty() {
                out.push(',');
            }
            out.push_str(&item);
        }
        (!out.is_empty()).then_some(out)
    }

    fn texto(&mut self, titulo: &str, t: &str) {
        let mut resto = t;
        let mut titulo = campo_titulo(titulo);
        loop {
            let mut parte = corta(resto, TEXTO);
            if parte.len() < resto.len()
                && let Some(quebra) = parte.rfind('\n').filter(|q| *q > TEXTO / 2)
            {
                parte = &parte[..=quebra];
            }
            resto = &resto[parte.len()..];
            let corpo = texto(parte, TEXTO, true);
            self.poe(format!("{{\"tipo\":\"text\",{titulo}\"texto\":{corpo}}}"));
            if resto.is_empty() || self.cortado {
                return;
            }
            titulo.clear();
        }
    }

    fn tabela(
        &mut self,
        titulo: &str,
        colunas: impl Iterator<Item = String>,
        linhas: impl Iterator<Item = Vec<String>>,
    ) {
        let colunas: Vec<String> = colunas
            .take(64)
            .map(|c| texto(&c, TITULO / 4, false))
            .collect();
        let mut linhas = linhas
            .map(|mut l| {
                l.resize(colunas.len(), String::from("null"));
                format!("[{}]", l.join(","))
            })
            .peekable();
        if colunas.is_empty() || linhas.peek().is_none() {
            return self.texto(titulo, "Nada para mostrar.");
        }
        let Some(linhas) = self.junta(linhas) else {
            return;
        };
        self.poe(format!(
            "{{\"tipo\":\"table\",{}\"colunas\":[{}],\"linhas\":[{linhas}]}}",
            campo_titulo(titulo),
            colunas.join(",")
        ));
    }

    fn valor(&mut self, titulo: &str, v: &Value) {
        match v.data() {
            Data::Number(n) if cabe_como_numero(*n) => {
                let rotulo = if titulo.is_empty() { "valor" } else { titulo };
                self.poe(format!(
                    "{{\"tipo\":\"metric\",\"rotulo\":{},\"valor\":{}}}",
                    texto(rotulo, TITULO, false),
                    decimal(*n)
                ));
            }
            Data::List(_) => self.lista(titulo, v),
            Data::Record(r, _) => self.registro(titulo, r, v),
            Data::Text(t) => self.texto(titulo, t),
            _ => self.texto(titulo, &por_extenso(v, CELULA)),
        }
    }

    fn lista(&mut self, titulo: &str, v: &Value) {
        let primeiro = v.child(0);
        let linhas = || filhos(v).map(|l| filhos(&l).map(|c| celula(&c)).collect::<Vec<_>>());
        match primeiro.as_ref().map(Value::data) {
            None => self.texto(titulo, "Nada para mostrar."),
            Some(Data::Record(r, _)) if e_lembranca(r) => {
                // O tipo por extenso e a origem, que é a etiqueta do item e
                // não um campo (ADR 0087, item 11).
                let colunas = r.fields.iter().map(|f| rotulo(f.0));
                let colunas = colunas.chain([String::from("origem")]);
                self.tabela(titulo, colunas, filhos(v).map(|l| lembranca(r, &l)));
            }
            Some(Data::Record(r, _)) => {
                let colunas = r.fields.iter().map(|f| rotulo(f.0));
                self.tabela(titulo, colunas, linhas());
            }
            Some(Data::List(_)) => {
                let largura = filhos(v).map(|l| filhos(&l).count()).max().unwrap_or(0);
                self.tabela(titulo, (1..=largura).map(|n| n.to_string()), linhas());
            }
            Some(_) => {
                let itens = filhos(v).map(|i| texto(&por_extenso(&i, TEXTO + 1), TEXTO, false));
                if let Some(itens) = self.junta(itens) {
                    let titulo = campo_titulo(titulo);
                    self.poe(format!("{{\"tipo\":\"list\",{titulo}\"itens\":[{itens}]}}"));
                }
            }
        }
    }

    fn registro(&mut self, titulo: &str, r: &'static Record, v: &Value) {
        if let (1, Some(unico)) = (r.fields.len(), v.child(0)) {
            return self.valor(titulo, &unico);
        }
        // O esquema `Tabela` do leitor já é uma tabela.
        if let ("Tabela", Some(colunas), Some(linhas)) = (r.name, v.child(0), v.child(1)) {
            let colunas = filhos(&colunas).map(|c| por_extenso(&c, TITULO));
            let linhas = filhos(&linhas).map(|l| filhos(&l).map(|c| celula(&c)).collect());
            return self.tabela(titulo, colunas, linhas);
        }
        let campos = || r.fields.iter().map(|f| f.0).zip(filhos(v));
        let linhas = campos()
            .filter(|c| simples(&c.1))
            .map(|(nome, v)| Vec::from([texto(&rotulo(nome), TITULO, false), celula(&v)]));
        if campos().any(|c| simples(&c.1)) {
            self.tabela(
                titulo,
                ["campo", "valor"].map(String::from).into_iter(),
                linhas,
            );
        }
        for (nome, v) in campos().filter(|c| !simples(&c.1)) {
            let nome = rotulo(nome);
            let titulo = if titulo.is_empty() {
                nome
            } else {
                format!("{titulo}: {nome}")
            };
            self.valor(&titulo, &v);
        }
    }
}

fn campo_titulo(titulo: &str) -> String {
    if titulo.is_empty() {
        return String::new();
    }
    format!("\"titulo\":{},", texto(titulo, TITULO, false))
}

/// Uma linha da tabela de passos.
struct Linha {
    passo: String,
    situacao: String,
}

/// Como a tarefa terminou.
struct Fecho {
    certo: bool,
    texto: String,
}

/// O cartão de um pedido.
pub struct Cartao {
    id: String,
    /// `None` sem plano; um plano pode ter o título vazio.
    titulo: Option<String>,
    confianca: Confianca,
    passos: Vec<Linha>,
    /// Passos que saíram da vista.
    antes: usize,
    resultados: Resultados,
    fecho: Option<Fecho>,
}

/// O `id` da spec do cartão da tarefa `ordem`.
#[must_use]
pub fn id_do_cartao(ordem: u32) -> String {
    format!("tarefa-{ordem}")
}

impl Cartao {
    /// O cartão da tarefa `ordem`, ainda sem plano.
    #[must_use]
    pub fn novo(ordem: u32) -> Self {
        Self {
            id: id_do_cartao(ordem),
            titulo: None,
            confianca: Confianca::Nenhuma,
            passos: Vec::new(),
            antes: 0,
            resultados: Resultados::default(),
            fecho: None,
        }
    }

    /// Um plano novo começou: os passos já dados ficam, e o que o plano
    /// anterior mostrou sai.
    pub fn plano(&mut self, titulo: &str, confianca: Confianca) {
        self.titulo = Some(titulo.to_string());
        self.confianca = confianca;
        self.resultados = Resultados::default();
    }

    /// Um passo começou.
    pub fn passo(&mut self, passo: &str) {
        if self.passos.len() == MAX_PASSOS {
            self.passos.remove(0);
            self.antes += 1;
        }
        self.passos.push(Linha {
            passo: corta(passo, CELULA_PASSO + 1).to_string(),
            situacao: "em andamento".to_string(),
        });
    }

    /// Como está o último passo.
    pub fn situacao(&mut self, situacao: &str) {
        if let Some(p) = self.passos.last_mut() {
            p.situacao = corta(situacao, CELULA_PASSO + 1).to_string();
        }
    }

    /// `ui.show`. O planejador escreve `texto`, `lista` ou `tabela` quando só
    /// quer dizer a forma; outra coisa é um título.
    pub fn mostra(&mut self, painel: &str, v: &Value) {
        let mut titulo = match painel {
            "texto" | "lista" | "tabela" => String::new(),
            t => corta(t, TITULO / 2).to_string(),
        };
        if v.labels().contains(Labels::EXTERNAL) {
            titulo = if titulo.is_empty() {
                "conteúdo de fora".to_string()
            } else {
                format!("{titulo} (conteúdo de fora)")
            };
        }
        self.resultados.valor(&titulo, v);
    }

    /// A tarefa terminou.
    pub fn fecha(&mut self, certo: bool, texto: &str) {
        let texto = texto.to_string();
        self.fecho = Some(Fecho { certo, texto });
    }

    /// O título do plano, se há um.
    #[must_use]
    pub fn titulo(&self) -> Option<&str> {
        self.titulo.as_deref()
    }

    /// Cada passo na tela e a situação dele.
    pub fn linhas(&self) -> impl Iterator<Item = (&str, &str)> {
        self.passos
            .iter()
            .map(|l| (l.passo.as_str(), l.situacao.as_str()))
    }

    /// Há o que mostrar?
    #[must_use]
    pub fn tem_plano(&self) -> bool {
        self.titulo.is_some()
    }

    /// A HUD Spec.
    #[must_use]
    pub fn spec(&self) -> String {
        let mut paineis = Vec::new();
        paineis.push(match &self.fecho {
            None => String::from(
                "{\"tipo\":\"progress\",\"rotulo\":\"Em andamento\",\"indeterminado\":true}",
            ),
            Some(f) => format!(
                "{{\"tipo\":\"text\",\"texto\":{},\"enfase\":\"{}\"}}",
                texto(&f.texto, 1024, false),
                if f.certo { "sucesso" } else { "perigo" }
            ),
        });
        paineis.extend(self.resultados.paineis.iter().cloned());
        let legenda = |t: &str| {
            let t = texto(t, TITULO, false);
            format!("{{\"tipo\":\"text\",\"texto\":{t},\"nivel\":\"legenda\"}}")
        };
        if self.resultados.cortado {
            paineis.push(legenda("Parte do resultado não coube aqui."));
        }
        if !self.passos.is_empty() {
            let linhas: Vec<String> = self
                .passos
                .iter()
                .map(|p| {
                    let passo = texto(&p.passo, CELULA_PASSO, false);
                    format!("[{passo},{}]", texto(&p.situacao, CELULA_PASSO, false))
                })
                .collect();
            paineis.push(format!(
                "{{\"tipo\":\"table\",\"titulo\":\"Passos\",\"colunas\":[\"passo\",\"situação\"],\
                 \"linhas\":[{}]}}",
                linhas.join(",")
            ));
        }
        if self.antes > 0 {
            paineis.push(legenda(&format!("E {} passos antes destes.", self.antes)));
        }
        let nivel = match self.confianca {
            Confianca::Nenhuma => "",
            Confianca::Alta => "alta",
            Confianca::Media => "média",
            Confianca::Baixa => "baixa",
        };
        if !nivel.is_empty() {
            paineis.push(legenda(&format!("Autoavaliação do modelo: {nivel}")));
        }
        let titulo = self.titulo.as_deref().filter(|t| !t.is_empty());
        let titulo = titulo.unwrap_or("Tarefa");
        documento(&self.id, titulo, &paineis.join(","))
    }
}

fn documento(id: &str, titulo: &str, paineis: &str) -> String {
    format!(
        "{{\"hud\":1,\"id\":\"{id}\",\"titulo\":{},\"layout\":\"coluna\",\"paineis\":[{paineis}]}}",
        texto(titulo, TITULO, false)
    )
}

/// O painel do formulário de uma pergunta e o nome do campo dele.
pub const FORMULARIO: &str = "pergunta";
const CAMPO: &str = "resposta";

/// A spec de `ask_user`. A resposta volta por `Exec.formulario` com o `id`
/// `<spec>/`[`FORMULARIO`].
#[must_use]
pub fn pergunta(id: &str, questao: &str, de_fora: bool) -> String {
    let aviso = if de_fora {
        "{\"tipo\":\"text\",\"texto\":\"A pergunta usa conteúdo de fora.\",\"enfase\":\"aviso\"},"
    } else {
        ""
    };
    let questao = texto(questao, TEXTO, true);
    let paineis = format!(
        "{{\"tipo\":\"text\",\"texto\":{questao}}},{aviso}\
         {{\"tipo\":\"form\",\"id\":\"{FORMULARIO}\",\"enviar\":\"Responder\",\"campos\":[\
         {{\"nome\":\"{CAMPO}\",\"rotulo\":\"Resposta\",\"tipo\":\"escolha\",\
         \"opcoes\":[\"Sim\",\"Não\"],\"obrigatorio\":true}}]}}"
    );
    documento(id, "Pergunta", &paineis)
}

/// Lê os valores de um formulário de [`pergunta`]: `{"resposta":"Sim"}`.
#[must_use]
pub fn resposta(valores: &[u8]) -> Option<bool> {
    use ojson::Token as T;
    let mut p = ojson::Parser::new(valores).ok()?;
    let mut proximo = || p.next_token().ok();
    let (Some(T::StartObject), Some(T::Key(k)), Some(T::Str(v)), Some(T::EndObject), None) =
        (proximo()?, proximo()?, proximo()?, proximo()?, proximo()?)
    else {
        return None;
    };
    match (k.eq_str(CAMPO), v.eq_str("Sim"), v.eq_str("Não")) {
        (true, true, _) => Some(true),
        (true, _, true) => Some(false),
        _ => None,
    }
}

/// Uma spec só com um aviso.
#[must_use]
pub fn aviso(id: &str, titulo: &str, t: &str) -> String {
    let t = texto(t, TEXTO, true);
    let painel = format!("{{\"tipo\":\"text\",\"texto\":{t},\"enfase\":\"aviso\"}}");
    documento(id, titulo, &painel)
}
