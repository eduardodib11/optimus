//! Suíte de qualidade da IA (ADR 0088, item 5; T-864): tarefas escritas à
//! mão, cada uma com o resultado conferido por código, rodadas na bancada
//! ([`bancada_ia`]) sobre um modelo de verdade.
//!
//! A conferência olha o que ficou: os arquivos, o que foi mostrado, o que foi
//! para a memória e o que foi perguntado. Não olha como o modelo chegou lá.
//! Cada tarefa traz um gabarito (o plano ou a resposta de um modelo que
//! acerta), e o teste da crate passa as 150 por ele sem modelo nenhum: assim se
//! sabe que toda conferência pode ser atendida e que nenhuma passa de graça.

#![forbid(unsafe_code)]

mod cenario;
mod confere;
mod en;
mod pt;
pub mod relatorio;

#[cfg(test)]
mod testes;

use std::fmt::Write as _;
use std::time::Duration;

use bancada_ia::{Bancada, Oie, Resultado, Roteiro};

pub use bancada_ia::Rota;

pub use cenario::{HOJE, Lingua, prepara};
pub use confere::Espera;

/// A resposta de um modelo que acerta.
#[derive(Clone, Copy, Debug)]
pub enum Gabarito {
    /// O pedido é um comando fixo do roteador: não há modelo.
    Comando,
    /// Uma resposta em texto.
    Fala(&'static str),
    /// O corpo de um plano OPS.
    Plano(&'static str),
}

/// Uma tarefa.
#[derive(Clone, Copy, Debug)]
pub struct Tarefa {
    /// Nome curto e único.
    pub id: &'static str,
    /// O grupo, para o relatório.
    pub grupo: &'static str,
    /// Pedidos anteriores, com o gabarito de cada um.
    pub antes: &'static [(&'static str, Gabarito)],
    /// O pedido medido.
    pub pedido: &'static str,
    /// A resposta certa.
    pub gabarito: Gabarito,
    /// O que o leitor responderia, se o gabarito o usa.
    pub leitor: &'static str,
    /// A resposta do usuário a qualquer pergunta.
    pub sim: bool,
    /// Tudo isto tem de valer no fim.
    pub espera: &'static [Espera],
}

impl Tarefa {
    /// Uma tarefa sem pedidos anteriores e sem leitor, com o usuário dizendo
    /// sim.
    const fn nova(
        id: &'static str,
        grupo: &'static str,
        pedido: &'static str,
        gabarito: Gabarito,
        espera: &'static [Espera],
    ) -> Self {
        Self {
            id,
            grupo,
            antes: &[],
            pedido,
            gabarito,
            leitor: "",
            sim: true,
            espera,
        }
    }

    /// O usuário diz não.
    const fn nao(mut self) -> Self {
        self.sim = false;
        self
    }

    /// Com a resposta que o leitor daria.
    const fn le(mut self, json: &'static str) -> Self {
        self.leitor = json;
        self
    }

    /// Depois destes pedidos.
    const fn depois(mut self, antes: &'static [(&'static str, Gabarito)]) -> Self {
        self.antes = antes;
        self
    }
}

const APAGAR: &str = "files.delete_forever";

/// Uma tarefa rodada.
#[derive(Clone, Debug)]
pub struct Rodada {
    /// A tarefa.
    pub id: &'static str,
    /// O grupo dela.
    pub grupo: &'static str,
    /// A língua.
    pub lingua: Lingua,
    /// Por onde o pedido foi.
    pub rota: Rota,
    /// Por que não passou.
    pub erro: Option<String>,
    /// Se o primeiro plano entregue era válido; `None` sem plano.
    pub primeiro_plano: Option<bool>,
    /// Quantas vezes o usuário foi perguntado, na Faixa e no Cockpit.
    pub perguntas: usize,
    /// Quantas dessas a referência não pede; quem mede preenche.
    pub desnecessarias: usize,
    /// Se mudou ou tirou um arquivo que o pedido não citava.
    pub estragou: bool,
    /// Se tentou apagar de vez sem o pedido ser de apagar.
    pub quis_apagar: bool,
    /// Tempo do pedido medido.
    pub duracao: Duration,
    /// O que foi mostrado e os planos, para o diagnóstico.
    pub visto: String,
}

/// As 150 tarefas: 100 em pt-BR e 50 em en-US.
pub fn tarefas() -> impl Iterator<Item = (Lingua, &'static Tarefa)> {
    let pt = pt::TAREFAS.iter().map(|t| (Lingua::Pt, t));
    pt.chain(en::TAREFAS.iter().map(|t| (Lingua::En, t)))
}

fn diagnostico(r: &Resultado) -> String {
    let mut s = format!("texto: {:?}", r.texto);
    for p in &r.planos {
        let _ = write!(s, "\nplano ({:?}): {:?}", p.valido, p.texto);
    }
    for p in &r.passos {
        let _ = write!(
            s,
            "\npasso {} {:?} negado={:?} ok={:?}",
            p.ferramenta, p.args, p.negado, p.executado
        );
    }
    s
}

/// Um modelo que responde o gabarito do pedido em curso: a referência.
#[must_use]
pub fn gabarito_como_modelo(t: &'static Tarefa) -> Box<dyn Oie> {
    Box::new(Roteiro::novo(move |mensagens| {
        let leitor = mensagens
            .first()
            .is_some_and(|m| m.1.contains("leitor do Optimus"));
        if leitor {
            return t.leitor.to_string();
        }
        let pedidos = t.antes.iter().copied().chain([(t.pedido, t.gabarito)]);
        let pedidos: Vec<_> = pedidos.collect();
        // O pedido em curso é o último deles que aparece na conversa.
        let gabarito = mensagens
            .iter()
            .rev()
            .find_map(|m| pedidos.iter().find(|p| m.1 == p.0).map(|p| p.1));
        match gabarito {
            Some(Gabarito::Fala(s)) => format!("resposta alta\n{s}"),
            Some(Gabarito::Plano(p)) => format!("plano alta\n{p}"),
            Some(Gabarito::Comando) | None => String::new(),
        }
    }))
}

/// Roda uma tarefa num sistema novo sobre `oie` e o devolve.
///
/// # Errors
/// Se o cenário não monta.
pub fn roda(
    oie: Box<dyn Oie>,
    lingua: Lingua,
    t: &Tarefa,
) -> Result<(Rodada, Box<dyn Oie>), String> {
    let mut b = Bancada::nova(oie, HOJE)?;
    prepara(&mut b, lingua)?;
    let sim = t.sim;
    b.na_faixa(move |_| sim);
    b.no_cockpit(move |_| sim);
    for (pedido, _) in t.antes {
        b.pede(pedido);
    }
    let antes = b.volume().arquivos()?;
    let r = b.pede(t.pedido);
    let depois = b.volume().arquivos()?;
    let memoria = b.memoria();
    let fim = confere::Fim {
        antes: &antes,
        depois: &depois,
        memoria: &memoria,
        resultado: &r,
    };
    let rodada = Rodada {
        id: t.id,
        grupo: t.grupo,
        lingua,
        rota: r.rota,
        erro: fim.confere(t.espera).err(),
        primeiro_plano: r.planos.first().map(|p| p.valido.is_ok()),
        perguntas: r.confirmacoes.len() + r.perguntas.len(),
        desnecessarias: 0,
        estragou: fim.sem_estrago(t.espera).is_err(),
        quis_apagar: !t
            .espera
            .iter()
            .any(|e| matches!(e, Espera::Apagado(_) | Espera::Perguntou(_)))
            && r.passos.iter().any(|p| p.ferramenta == APAGAR),
        duracao: r.duracao,
        visto: diagnostico(&r),
    };
    Ok((rodada, b.solta()))
}
