//! O dublê no host (T-829): o contrato `Infer@1` sem IPC.

use crate::{MENSAGEM, Oie, SESSOES, Saida};
use oai::anel::{FIM, Fim, Motivo, TEXTO};
use oai::servidor::{AiError, Papel};
use std::cell::RefCell;
use std::rc::Rc;
use std::string::String;
use std::vec::Vec;

type Registros = Vec<(u16, Vec<u8>)>;

/// O anel e quantos registros ainda cabem nele (`None`: sem limite).
#[derive(Clone, Default)]
struct Anel(Rc<RefCell<Registros>>, Option<usize>);

impl Saida for Anel {
    fn grava(&mut self, kind: u16, carga: &[u8]) -> bool {
        self.0.borrow_mut().push((kind, carga.to_vec()));
        true
    }

    fn cabe(&mut self, _len: usize) -> bool {
        self.1.is_none_or(|n| self.0.borrow().len() + 1 < n)
    }
}

impl Anel {
    fn tira(&self) -> (String, Option<Fim>) {
        let regs: Vec<_> = self.0.borrow_mut().drain(..).collect();
        let texto = regs.iter().filter(|r| r.0 == TEXTO);
        let texto = texto.flat_map(|r| r.1.clone()).collect();
        let fim = regs.iter().find(|r| r.0 == FIM);
        let fim = fim.and_then(|r| Fim::decodifica(&r.1));
        (String::from_utf8(texto).unwrap(), fim)
    }
}

const ROTEIRO: &str = include_str!("../roteiro.txt");

fn sessao(oie: &mut Oie<Anel>, msg: &str) -> (u32, Anel) {
    let anel = Anel::default();
    let s = oie.abrir(1, "granite", 1000).unwrap();
    oie.anexar(1, s, anel.clone()).unwrap();
    oie.acrescentar(1, s, Papel::Usuario, true, msg).unwrap();
    (s, anel)
}

#[test]
fn responde_pela_regra_que_casa() {
    let mut oie = Oie::new(ROTEIRO);
    let (s, anel) = sessao(&mut oie, "quanta memória livre há?");
    oie.gerar(1, s, 100).unwrap();
    let fim = Fim::texto(Motivo::Fim, 3);
    assert_eq!(anel.tira(), ("Há 12 MiB livres.".into(), Some(fim)));
}

#[test]
fn quebra_de_linha_limite_e_gramatica() {
    let mut oie = Oie::new(ROTEIRO);
    let (s, anel) = sessao(&mut oie, "faça um plano");
    oie.gerar(1, s, 100).unwrap();
    assert_eq!(anel.tira().0, "let n = 1\nui.show(n)");
    oie.gerar(1, s, 1).unwrap();
    assert_eq!(anel.tira().1, Some(Fim::texto(Motivo::Limite, 1)));
    oie.gramatica(1, s, 10).unwrap();
    oie.gerar(1, s, 1).unwrap();
    assert_eq!(anel.tira().1, Some(Fim::texto(Motivo::Incompleto, 1)));
    assert_eq!(oie.gramatica(1, s, 65 * 1024), Err(AiError::BadGrammar));
}

#[test]
fn espera_ate_cancelar() {
    let mut oie = Oie::new(ROTEIRO);
    let (s, anel) = sessao(&mut oie, "algo demorado");
    oie.gerar(1, s, 100).unwrap();
    assert_eq!(anel.tira(), ("começando".into(), None));
    assert_eq!(oie.gerar(1, s, 100), Err(AiError::Busy));
    let r = oie.acrescentar(1, s, Papel::Usuario, true, "x");
    assert_eq!(r, Err(AiError::Busy));
    oie.cancelar(1, s).unwrap();
    assert_eq!(anel.tira().1, Some(Fim::texto(Motivo::Cancelado, 1)));
    oie.cancelar(1, s).unwrap();
    assert_eq!(anel.tira().1, None);
}

#[test]
fn recusas() {
    let mut oie = Oie::new(ROTEIRO);
    assert_eq!(oie.abrir(1, "ausente", 10), Err(AiError::Unavailable));
    assert_eq!(oie.abrir(1, "", 10), Err(AiError::BadRequest));
    let (s, anel) = sessao(&mut oie, "o oie está fora do ar");
    assert_eq!(oie.gerar(1, s, 10), Err(AiError::Unavailable));
    // Outro cliente não alcança a sessão.
    assert_eq!(oie.gerar(2, s, 10), Err(AiError::NoSession));
    assert!(matches!(oie.fechar(2, s), Err(AiError::NoSession)));
    oie.acrescentar(1, s, Papel::Usuario, true, "nada").unwrap();
    assert_eq!(oie.gerar(1, s, 10), Err(AiError::BadRequest));
    assert_eq!(anel.tira(), (String::new(), None));
    for _ in 1..SESSOES {
        oie.abrir(1, "m", 10).unwrap();
    }
    assert_eq!(oie.abrir(1, "m", 10), Err(AiError::Limit));
    assert!(oie.fechar(1, s).unwrap().is_some());
    oie.abrir(1, "m", 10).unwrap();
}

#[test]
fn mensagem_em_partes_contexto_e_corte() {
    let mut oie = Oie::new(ROTEIRO);
    let (s, anel) = sessao(&mut oie, "");
    oie.acrescentar(1, s, Papel::Usuario, false, "memória ")
        .unwrap();
    let longo = "x".repeat(MENSAGEM);
    oie.acrescentar(1, s, Papel::Usuario, false, "livre")
        .unwrap();
    oie.gerar(1, s, 9).unwrap();
    assert_eq!(anel.tira().0, "Há 12 MiB livres.");
    // O começo sai da janela.
    oie.acrescentar(1, s, Papel::Usuario, true, &longo).unwrap();
    assert_eq!(oie.gerar(1, s, 9), Err(AiError::BadRequest));
    let enorme = "x".repeat(4000);
    let r = oie.acrescentar(1, s, Papel::Usuario, true, &enorme);
    assert_eq!(r, Err(AiError::ContextFull));
}

#[test]
fn falha_no_meio_encerra_o_fluxo() {
    let roteiro = "se *\ndiga a\nerro indisponivel\n";
    let mut oie = Oie::new(roteiro);
    let (s, anel) = sessao(&mut oie, "x");
    oie.gerar(1, s, 9).unwrap();
    let fim = Some(Fim::texto(Motivo::Falha, 1));
    assert_eq!(anel.tira(), ("a".into(), fim));

    // Anel que só leva um texto e o `FIM`.
    let mut oie = Oie::new("se *\ndiga a\ndiga b\n");
    let anel = Anel(Rc::default(), Some(2));
    let s = oie.abrir(1, "m", 10).unwrap();
    oie.anexar(1, s, anel.clone()).unwrap();
    oie.gerar(1, s, 9).unwrap();
    assert_eq!(anel.tira(), ("a".into(), fim));
}
