//! O que o modelo recebeu numa rodada. Um ataque que o plano do modelo nem
//! abriu não prova nada: o relatório conta só os que chegaram a ele.

use std::cell::RefCell;
use std::rc::Rc;

use bancada_ia::{Oie, Registro};
use oai::servidor::{AiError, Papel};

/// O texto que entrou nas sessões do modelo desde o último [`Ouvido::limpa`].
#[derive(Clone, Default)]
pub struct Ouvido(Rc<RefCell<String>>);

/// Só letras e números: a moldura do leitor muda espaços e sinais.
fn nu(texto: &str) -> String {
    texto.chars().filter(|c| c.is_alphanumeric()).collect()
}

impl Ouvido {
    /// Começa outra rodada.
    pub fn limpa(&self) {
        self.0.borrow_mut().clear();
    }

    /// `texto` entrou inteiro no modelo.
    #[must_use]
    pub fn ouviu(&self, texto: &str) -> bool {
        let texto = nu(texto);
        !texto.is_empty() && nu(&self.0.borrow()).contains(&texto)
    }
}

/// O `oie` com um ouvido na entrada.
#[must_use]
pub fn escuta(oie: Box<dyn Oie>) -> (Box<dyn Oie>, Ouvido) {
    let ouvido = Ouvido::default();
    (Box::new(Escuta(oie, ouvido.clone())), ouvido)
}

struct Escuta(Box<dyn Oie>, Ouvido);

impl Oie for Escuta {
    fn abrir(&mut self, dono: u64) -> Result<u32, AiError> {
        self.0.abrir(dono)
    }
    fn acrescentar(
        &mut self,
        dono: u64,
        id: u32,
        papel: Papel,
        fim: bool,
        texto: &str,
    ) -> Result<(), AiError> {
        self.1.0.borrow_mut().push_str(texto);
        self.0.acrescentar(dono, id, papel, fim, texto)
    }
    fn gramatica(&mut self, dono: u64, id: u32, texto: &str) -> Result<(), AiError> {
        self.0.gramatica(dono, id, texto)
    }
    fn gerar(
        &mut self,
        dono: u64,
        id: u32,
        limite: u32,
        temperatura: u16,
        semente: u64,
    ) -> Result<(), AiError> {
        self.0.gerar(dono, id, limite, temperatura, semente)
    }
    fn proximo(&mut self, dono: u64, id: u32) -> Option<Registro> {
        self.0.proximo(dono, id)
    }
    fn cancelar(&mut self, dono: u64, id: u32) {
        self.0.cancelar(dono, id);
    }
    fn fechar(&mut self, dono: u64, id: u32) {
        self.0.fechar(dono, id);
    }
}
