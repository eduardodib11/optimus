//! Edição dos formulários da HUD Spec (T-748; ADR 0077, itens 4 e 8): o
//! foco, o que foi digitado em cada campo e o [`Pedido`] tipado do envio.
//! O `main.rs` manda ao `ai-router` a resposta de uma pergunta do assistente
//! (T-846); de outros formulários, o pedido não vai a lugar nenhum.
//!
//! Na Tarefa, sobre a spec na tela: Tab e as setas para cima e para baixo
//! movem o foco; para os lados trocam a opção; espaço marca ou troca a opção;
//! Enter envia o formulário com o foco.
//!
//! Com o mouse (T-847), o clique numa linha põe o foco nela; no botão,
//! envia.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write as _;
use ohud::{Body, Field, FieldKind, Number, Spec};

use crate::teclas;

const TAB: u16 = 0x0f;
const ESPACO: u16 = 0x39;
const CIMA: u16 = 0x148;
const ESQUERDA: u16 = 0x14b;
const DIREITA: u16 = 0x14d;
const BAIXO: u16 = 0x150;
/// Caracteres de um número e de uma data digitados.
const MAX_NUMERO: usize = 20;
const MAX_DATA: usize = 10;
/// Campos de um formulário visíveis de uma vez no cartão.
const VISIVEIS: usize = 4;

/// O que está digitado num campo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Valor {
    /// Texto, número ou data, como foi digitado.
    Texto(String),
    /// Caixa de marcar.
    Marca(bool),
    /// Índice da opção escolhida.
    Escolha(Option<usize>),
}

impl Valor {
    fn vazio(kind: &FieldKind) -> Self {
        match kind {
            FieldKind::Check => Self::Marca(false),
            FieldKind::Choice { .. } => Self::Escolha(None),
            _ => Self::Texto(String::new()),
        }
    }
}

/// O valor de um campo no pedido, com o tipo do esquema.
#[derive(Clone, Debug, PartialEq)]
pub enum Resposta {
    /// `texto`.
    Texto(String),
    /// `numero`.
    Numero(Number),
    /// `escolha`: a opção, por extenso.
    Escolha(String),
    /// `marca`.
    Marca(bool),
    /// `data`, `AAAA-MM-DD`.
    Data(String),
}

/// O pedido que o envio gera para o `ai-exec`. Campo opcional em branco não
/// entra.
#[derive(Clone, Debug, PartialEq)]
pub struct Pedido {
    /// `id` da spec.
    pub spec: String,
    /// `id` do painel do formulário.
    pub formulario: String,
    /// Nome do campo e valor.
    pub valores: Vec<(String, Resposta)>,
}

#[derive(Clone, Debug, PartialEq)]
struct Formulario {
    spec: String,
    painel: String,
    campos: Vec<Field>,
    valores: Vec<Valor>,
    /// O resultado do último envio e se foi um erro.
    aviso: Option<(String, bool)>,
}

/// As specs de `ask_user` do `ai-exec`, as únicas cuja resposta ele aceita.
#[must_use]
pub fn pergunta_do_assistente(spec: &str) -> bool {
    spec.starts_with("pergunta-")
}

impl Pedido {
    /// Os valores como um objeto JSON, um campo por nome do formulário.
    #[must_use]
    pub fn valores_json(&self) -> String {
        let mut out = String::from("{");
        for (i, (nome, v)) in self.valores.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            aspas(&mut out, nome);
            out.push(':');
            match v {
                Resposta::Texto(s) | Resposta::Escolha(s) | Resposta::Data(s) => {
                    aspas(&mut out, s);
                }
                Resposta::Marca(b) => out.push_str(if *b { "true" } else { "false" }),
                Resposta::Numero(n) => decimal(&mut out, n.mantissa, n.scale),
            }
        }
        out.push('}');
        out
    }
}

fn aspas(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            _ if c < ' ' => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            _ => out.push(c),
        }
    }
    out.push('"');
}

fn decimal(out: &mut String, mantissa: i64, casas: u8) {
    let casas = usize::from(casas);
    let digitos = format!("{:0>1$}", mantissa.unsigned_abs(), casas + 1);
    let (inteiro, fracao) = digitos.split_at(digitos.len() - casas);
    if mantissa < 0 {
        out.push('-');
    }
    out.push_str(inteiro);
    if casas > 0 {
        out.push('.');
        out.push_str(fracao);
    }
}

/// O que uma tecla fez nos formulários.
#[derive(Debug, PartialEq)]
pub(crate) enum Efeito {
    /// Não era de formulário (ou a spec não tem um).
    Nada,
    /// A tela mudou.
    Mudou,
    /// Enviou um formulário válido.
    Enviou(Pedido),
}

/// Uma linha do cartão de um formulário.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Linha {
    pub texto: String,
    pub foco: bool,
    pub erro: bool,
    /// O item de foco que o clique nesta linha escolhe.
    pub item: Option<usize>,
    /// Entra no trecho que a rolagem mostra quando segue o foco.
    pub segue: bool,
}

/// Os formulários das specs vivas e o foco na spec da tela.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Formularios {
    todos: Vec<Formulario>,
    /// A spec na tela: a mais nova.
    ativa: String,
    /// Item com o foco: cada campo e depois o botão, formulário a formulário.
    foco: usize,
}

impl Formularios {
    /// Acompanha as specs vivas. O digitado fica enquanto os campos do
    /// formulário forem os mesmos; o foco volta ao começo quando a spec da
    /// tela muda.
    pub(crate) fn seguir(&mut self, specs: &[Spec]) {
        let mut antigos = core::mem::take(&mut self.todos);
        for spec in specs {
            for painel in &spec.panels {
                let Body::Form { fields, .. } = &painel.body else {
                    continue;
                };
                let id = painel.id.as_deref().unwrap_or("");
                let mesmo = antigos
                    .iter()
                    .position(|f| f.spec == spec.id && f.painel == id && f.campos == *fields);
                self.todos.push(match mesmo {
                    Some(i) => antigos.swap_remove(i),
                    None => Formulario {
                        spec: spec.id.clone(),
                        painel: String::from(id),
                        campos: fields.clone(),
                        valores: fields.iter().map(|c| Valor::vazio(&c.kind)).collect(),
                        aviso: None,
                    },
                });
            }
        }
        let ativa = specs.last().map_or("", |s| s.id.as_str());
        if self.ativa != ativa {
            self.ativa = String::from(ativa);
            self.foco = 0;
        }
        self.foco = self.foco.min(self.itens().saturating_sub(1));
    }

    /// Itens que recebem foco na spec da tela.
    fn itens(&self) -> usize {
        let da_tela = self.todos.iter().filter(|f| f.spec == self.ativa);
        da_tela.map(|f| f.campos.len() + 1).sum()
    }

    /// O formulário com o foco e o item dentro dele (o botão é o último).
    fn focado(&mut self) -> Option<(&mut Formulario, usize)> {
        let mut resta = self.foco;
        for f in self.todos.iter_mut().filter(|f| f.spec == self.ativa) {
            if resta <= f.campos.len() {
                return Some((f, resta));
            }
            resta -= f.campos.len() + 1;
        }
        None
    }

    /// Uma tecla apertada na Tarefa.
    pub(crate) fn tecla(&mut self, codigo: u16, shift: bool) -> Efeito {
        let n = self.itens();
        if n == 0 {
            return Efeito::Nada;
        }
        match codigo {
            TAB if shift => self.foco = (self.foco + n - 1) % n,
            TAB | BAIXO => self.foco = (self.foco + 1) % n,
            CIMA => self.foco = (self.foco + n - 1) % n,
            _ => {
                let Some((f, item)) = self.focado() else {
                    return Efeito::Nada;
                };
                if teclas::ENTERS.contains(&codigo) {
                    return f.enviar().map_or(Efeito::Mudou, Efeito::Enviou);
                }
                let (Some(campo), Some(valor)) = (f.campos.get(item), f.valores.get_mut(item))
                else {
                    return Efeito::Nada;
                };
                if editar(&campo.kind, valor, codigo, shift).is_none() {
                    return Efeito::Nada;
                }
                f.aviso = None;
            }
        }
        Efeito::Mudou
    }

    /// Um clique no item `item`: o foco vai para ele e, se é um botão, o
    /// formulário é enviado.
    pub(crate) fn clicar(&mut self, item: usize) -> Efeito {
        if item >= self.itens() {
            return Efeito::Nada;
        }
        self.foco = item;
        match self.focado() {
            Some((f, i)) if i == f.campos.len() => f.enviar().map_or(Efeito::Mudou, Efeito::Enviou),
            _ => Efeito::Mudou,
        }
    }

    /// As linhas do cartão do formulário `painel` da spec `spec`, com o
    /// botão `botao`; cada uma cabe em `colunas` caracteres.
    pub(crate) fn linhas(
        &self,
        spec: &str,
        painel: &str,
        botao: &str,
        colunas: usize,
    ) -> Vec<Linha> {
        let mut antes = 0;
        let mut achado = None;
        for f in self.todos.iter().filter(|f| f.spec == spec) {
            if f.painel == painel {
                achado = Some(f);
                break;
            }
            antes += f.campos.len() + 1;
        }
        let Some(f) = achado else {
            return Vec::new();
        };
        let item = |i| (spec == self.ativa).then_some(antes + i);
        let n = f.campos.len();
        let foco = self
            .foco
            .checked_sub(antes)
            .filter(|&i| i <= n && spec == self.ativa);
        // A janela de campos acompanha o foco.
        let primeiro = foco
            .map_or(0, |i| (i + 1).saturating_sub(VISIVEIS))
            .min(n.saturating_sub(VISIVEIS));
        let marca = |i| if foco == Some(i) { "> " } else { "  " };
        let mut linhas = Vec::new();
        for (i, (campo, valor)) in f
            .campos
            .iter()
            .zip(&f.valores)
            .enumerate()
            .skip(primeiro)
            .take(VISIVEIS)
        {
            let obrigatorio = if campo.required { "*" } else { "" };
            let rotulo = format!("{}{}{obrigatorio}: ", marca(i), campo.label);
            let cabe = colunas.saturating_sub(rotulo.chars().count() + 1);
            linhas.push(Linha {
                texto: rotulo + &mostrar(campo, valor, foco == Some(i), cabe),
                foco: foco == Some(i),
                erro: false,
                item: item(i),
                segue: foco == Some(i),
            });
        }
        let mais = if n > VISIVEIS {
            format!("  ({n} campos)")
        } else {
            String::new()
        };
        linhas.push(Linha {
            texto: format!("{}[{botao}]{mais}", marca(n)),
            foco: foco == Some(n),
            erro: false,
            item: item(n),
            segue: foco == Some(n),
        });
        if let Some((texto, erro)) = &f.aviso {
            linhas.push(Linha {
                texto: texto.clone(),
                foco: false,
                erro: *erro,
                item: None,
                segue: foco == Some(n),
            });
        }
        linhas
    }
}

impl Formulario {
    fn enviar(&mut self) -> Option<Pedido> {
        let mut valores = Vec::new();
        for (campo, valor) in self.campos.iter().zip(&self.valores) {
            match resposta(campo, valor) {
                Ok(Some(r)) => valores.push((campo.name.clone(), r)),
                Ok(None) => {}
                Err(motivo) => {
                    self.aviso = Some((format!("{}: {motivo}", campo.label), true));
                    return None;
                }
            }
        }
        let aviso = if pergunta_do_assistente(&self.spec) {
            "Resposta enviada"
        } else {
            "Pronto; sem IA ligada para receber"
        };
        self.aviso = Some((String::from(aviso), false));
        Some(Pedido {
            spec: self.spec.clone(),
            formulario: self.painel.clone(),
            valores,
        })
    }
}

/// Aplica uma tecla ao valor. `None` se ela não muda nada.
fn editar(kind: &FieldKind, valor: &mut Valor, codigo: u16, shift: bool) -> Option<()> {
    match valor {
        Valor::Marca(m) => (codigo == ESPACO).then(|| *m = !*m),
        Valor::Escolha(e) => {
            let FieldKind::Choice { options } = kind else {
                return None;
            };
            let n = options.len();
            *e = Some(match codigo {
                ESPACO | DIREITA => e.map_or(0, |i| (i + 1) % n),
                ESQUERDA => e.map_or(n - 1, |i| (i + n - 1) % n),
                _ => return None,
            });
            Some(())
        }
        Valor::Texto(t) => {
            if codigo == teclas::BACKSPACE {
                return t.pop().map(drop);
            }
            let c = char::from(teclas::ascii(codigo, shift)?);
            let (aceita, max) = match kind {
                FieldKind::Text { max } => (true, *max),
                FieldKind::Number { .. } => (c.is_ascii_digit() || "-,.".contains(c), MAX_NUMERO),
                FieldKind::Date => (c.is_ascii_digit() || c == '-', MAX_DATA),
                _ => (false, 0),
            };
            // Só entra ASCII: um caractere é um byte.
            (aceita && t.len() < max).then(|| t.push(c))
        }
    }
}

/// O campo como aparece no cartão, em até `cabe` caracteres (o fim do que
/// foi digitado, que é onde está o cursor).
fn mostrar(campo: &Field, valor: &Valor, foco: bool, cabe: usize) -> String {
    match (valor, &campo.kind) {
        (Valor::Marca(m), _) => String::from(if *m { "[x]" } else { "[ ]" }),
        (Valor::Escolha(e), FieldKind::Choice { options }) => {
            let opcao = e.and_then(|i| options.get(i)).map_or("-", String::as_str);
            format!("< {opcao} >")
        }
        (Valor::Texto(t), kind) => {
            let cursor = if foco { "_" } else { "" };
            if t.is_empty() && !foco {
                let dica = if *kind == FieldKind::Date {
                    "AAAA-MM-DD"
                } else {
                    "____"
                };
                return String::from(dica);
            }
            let sobra = t.chars().count().saturating_sub(cabe.max(2));
            if sobra == 0 {
                format!("{t}{cursor}")
            } else {
                let fim: String = t.chars().skip(sobra + 1).collect();
                format!("…{fim}{cursor}")
            }
        }
        (Valor::Escolha(_), _) => String::new(),
    }
}

/// O valor tipado de um campo; `Ok(None)` se está em branco e é opcional.
fn resposta(campo: &Field, valor: &Valor) -> Result<Option<Resposta>, &'static str> {
    let resposta = match (&campo.kind, valor) {
        // Uma caixa obrigatória tem de estar marcada.
        (_, Valor::Marca(m)) if *m || !campo.required => Some(Resposta::Marca(*m)),
        (FieldKind::Choice { options }, Valor::Escolha(e)) => e
            .and_then(|i| options.get(i))
            .map(|o| Resposta::Escolha(o.clone())),
        (kind, Valor::Texto(t)) if !t.trim().is_empty() => Some(match kind {
            FieldKind::Number { min, max } => {
                let n = numero(t.trim()).ok_or("número inválido")?;
                if min.is_some_and(|m| escala(n) < escala(m)) {
                    return Err("abaixo do mínimo");
                }
                if max.is_some_and(|m| escala(n) > escala(m)) {
                    return Err("acima do máximo");
                }
                Resposta::Numero(n)
            }
            FieldKind::Date => {
                if !data_valida(t) {
                    return Err("data inválida (AAAA-MM-DD)");
                }
                Resposta::Data(t.clone())
            }
            _ => Resposta::Texto(t.clone()),
        }),
        _ => None,
    };
    if resposta.is_none() && campo.required {
        return Err("obrigatório");
    }
    Ok(resposta)
}

/// `-12,5` ou `-12.5`; até 18 dígitos.
fn numero(t: &str) -> Option<Number> {
    let (sinal, resto) = t.strip_prefix('-').map_or((1, t), |r| (-1, r));
    let (inteiro, fracao) = match resto.split_once([',', '.']) {
        Some((i, f)) if !f.is_empty() => (i, f),
        Some(_) => return None,
        None => (resto, ""),
    };
    let digitos = inteiro.len() + fracao.len();
    if inteiro.is_empty() || digitos > 18 {
        return None;
    }
    let mut mantissa = 0i64;
    for c in inteiro.chars().chain(fracao.chars()) {
        mantissa = mantissa * 10 + i64::from(c.to_digit(10)?);
    }
    Some(Number {
        mantissa: sinal * mantissa,
        scale: u8::try_from(fracao.len()).ok()?,
    })
}

/// `n` em uma escala comum, para comparar.
fn escala(n: Number) -> i128 {
    let casas = 18u32.saturating_sub(u32::from(n.scale));
    i128::from(n.mantissa).saturating_mul(10i128.pow(casas))
}

fn data_valida(t: &str) -> bool {
    let b = t.as_bytes();
    if b.len() != MAX_DATA || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let ler = |a: usize, z: usize| {
        b[a..z].iter().try_fold(0u32, |v, &c| {
            c.is_ascii_digit().then(|| v * 10 + u32::from(c - b'0'))
        })
    };
    let (Some(ano), Some(mes), Some(dia)) = (ler(0, 4), ler(5, 7), ler(8, 10)) else {
        return false;
    };
    let bissexto = ano.is_multiple_of(4) && (!ano.is_multiple_of(100) || ano.is_multiple_of(400));
    let dias = match mes {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + u32::from(bissexto),
        _ => return false,
    };
    (1..=dias).contains(&dia)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENTER: u16 = 0x1c;

    fn spec(id: &str, campos: &str) -> Spec {
        let json = format!(
            r#"{{"hud":1,"id":"{id}","titulo":"t","layout":"coluna","paineis":[
            {{"tipo":"form","id":"f","enviar":"Enviar","campos":[{campos}]}}]}}"#
        );
        ohud::validate(json.as_bytes()).unwrap()
    }

    const CAMPOS: &str = r#"
        {"nome":"nome","rotulo":"Nome","tipo":"texto","max":3,"obrigatorio":true},
        {"nome":"qtd","rotulo":"Qtd","tipo":"numero","min":1,"max":10},
        {"nome":"cor","rotulo":"Cor","tipo":"escolha","opcoes":["azul","verde"]},
        {"nome":"ok","rotulo":"Ok","tipo":"marca"},
        {"nome":"dia","rotulo":"Dia","tipo":"data"}"#;

    fn aberto(campos: &str) -> Formularios {
        let mut f = Formularios::default();
        f.seguir(&[spec("s", campos)]);
        f
    }

    /// Digita `texto` (letras minúsculas, dígitos, `-` e `,`).
    fn digitar(f: &mut Formularios, texto: &str) {
        for c in texto.bytes() {
            let codigo = (0..0x60).find(|&k| teclas::ascii(k, false) == Some(c));
            f.tecla(codigo.unwrap(), false);
        }
    }

    fn enviar(f: &mut Formularios) -> Option<Pedido> {
        match f.tecla(ENTER, false) {
            Efeito::Enviou(p) => Some(p),
            _ => None,
        }
    }

    fn textos(f: &Formularios) -> Vec<String> {
        let linhas = f.linhas("s", "f", "Enviar", 40);
        linhas.into_iter().map(|l| l.texto).collect()
    }

    #[test]
    fn preenche_e_envia_com_os_tipos() {
        let mut f = aberto(CAMPOS);
        digitar(&mut f, "anabela"); // só cabem 3 bytes
        f.tecla(TAB, false);
        digitar(&mut f, "2x,5"); // `x` não é número
        f.tecla(BAIXO, false);
        f.tecla(ESQUERDA, false);
        f.tecla(TAB, false);
        f.tecla(ESPACO, false);
        f.tecla(TAB, false);
        digitar(&mut f, "2024-02-29");
        let pedido = enviar(&mut f).unwrap();
        assert_eq!(
            (pedido.spec.as_str(), pedido.formulario.as_str()),
            ("s", "f")
        );
        let nomes: Vec<&str> = pedido.valores.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(nomes, ["nome", "qtd", "cor", "ok", "dia"]);
        let valores: Vec<Resposta> = pedido.valores.into_iter().map(|(_, v)| v).collect();
        let n = Number {
            mantissa: 25,
            scale: 1,
        };
        assert_eq!(
            valores,
            [
                Resposta::Texto("ana".into()),
                Resposta::Numero(n),
                Resposta::Escolha("verde".into()),
                Resposta::Marca(true),
                Resposta::Data("2024-02-29".into()),
            ]
        );
        assert_eq!(
            textos(&f).last().unwrap(),
            "Pronto; sem IA ligada para receber"
        );
    }

    #[test]
    fn envio_recusa_o_que_nao_cabe_no_campo() {
        let mut f = aberto(CAMPOS);
        assert_eq!(f.tecla(ENTER, false), Efeito::Mudou);
        assert_eq!(textos(&f).last().unwrap(), "Nome: obrigatório");
        digitar(&mut f, "a");
        assert_eq!(textos(&f).len(), 5, "editar apaga o aviso");
        f.tecla(TAB, false);
        for (texto, aviso) in [("11", "acima do máximo"), ("0,5", "abaixo do mínimo")] {
            digitar(&mut f, texto);
            assert_eq!(f.tecla(ENTER, false), Efeito::Mudou);
            assert_eq!(textos(&f).last().unwrap(), &format!("Qtd: {aviso}"));
            for _ in 0..texto.len() {
                f.tecla(teclas::BACKSPACE, false);
            }
        }
        for _ in 0..3 {
            f.tecla(TAB, false);
        }
        digitar(&mut f, "2023-02-29");
        assert_eq!(f.tecla(ENTER, false), Efeito::Mudou);
        assert!(textos(&f).last().unwrap().starts_with("Dia: data inválida"));
        // Opcionais em branco não entram; a caixa entra desmarcada.
        for _ in 0..10 {
            f.tecla(teclas::BACKSPACE, false);
        }
        let pedido = enviar(&mut f).unwrap();
        assert_eq!(pedido.valores.len(), 2);
    }

    #[test]
    fn foco_da_a_volta_e_a_janela_acompanha() {
        let mut f = aberto(CAMPOS);
        assert_eq!(textos(&f)[0], "> Nome*: _");
        assert_eq!(textos(&f).len(), 5);
        f.tecla(TAB, true);
        assert_eq!(textos(&f)[4], "> [Enviar]  (5 campos)");
        assert!(textos(&f)[0].starts_with("  Qtd"));
        f.tecla(TAB, false);
        assert!(textos(&f)[0].starts_with("> Nome"));
    }

    #[test]
    fn o_digitado_fica_se_os_campos_forem_os_mesmos() {
        let mut f = aberto(CAMPOS);
        digitar(&mut f, "bo");
        f.seguir(&[spec("s", CAMPOS)]);
        assert_eq!(textos(&f)[0], "> Nome*: bo_");
        // Outra spec na tela: o foco é dela, e o digitado na primeira fica.
        let outra = r#"{"nome":"x","rotulo":"X","tipo":"marca"}"#;
        f.seguir(&[spec("s", CAMPOS), spec("t", outra)]);
        assert_eq!(textos(&f)[0], "  Nome*: bo");
        f.seguir(&[spec("s", outra)]);
        assert_eq!(textos(&f)[0], "> X: [ ]");
    }

    #[test]
    fn sem_formulario_a_tecla_nao_e_dele() {
        let mut f = Formularios::default();
        f.seguir(&[]);
        assert_eq!(f.tecla(TAB, false), Efeito::Nada);
    }

    #[test]
    fn texto_longo_mostra_o_fim() {
        let mut f = aberto(r#"{"nome":"n","rotulo":"N","tipo":"texto","max":99}"#);
        digitar(&mut f, "abcdefghij");
        let linha = f.linhas("s", "f", "Enviar", 12).remove(0).texto;
        assert_eq!(linha, "> N: …fghij_");
    }
}
