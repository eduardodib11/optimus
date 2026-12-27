//! A sessão de `Infer@1` que o planejador e o leitor usam: o motor do `oied`
//! com um modelo de verdade ([`Real`]) ou um roteiro escrito no teste
//! ([`Roteiro`]), que responde sem modelo.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Condvar, Mutex};

use oai::anel::{FIM, Fim, Motivo, TEXTO};
use oai::servidor::{AiError, Papel};
use ogguf::Gguf;
use oie::{Crew, Decoder, Kernels, Model, Park};
use oied::{CONTEXTO_MAX, Memoria, Modelo, Motor, Saida};

/// Contexto pedido em `abrir`, o do planejador e o do leitor.
pub const CONTEXTO: u32 = ai_planner::CONTEXTO;

/// Um registro do anel: o tipo e a carga.
pub type Registro = (u16, Vec<u8>);

/// Uma sessão de `Infer@1`. `dono` é quem pede: o cache de prefixo é dele.
pub trait Oie {
    /// `abrir`.
    ///
    /// # Errors
    /// Os do `Infer@1`.
    fn abrir(&mut self, dono: u64) -> Result<u32, AiError>;
    /// `acrescentar`.
    ///
    /// # Errors
    /// Os do `Infer@1`.
    fn acrescentar(
        &mut self,
        dono: u64,
        id: u32,
        papel: Papel,
        fim: bool,
        texto: &str,
    ) -> Result<(), AiError>;
    /// `gramatica`.
    ///
    /// # Errors
    /// Os do `Infer@1`.
    fn gramatica(&mut self, dono: u64, id: u32, texto: &str) -> Result<(), AiError>;
    /// `gerar`.
    ///
    /// # Errors
    /// Os do `Infer@1`.
    fn gerar(
        &mut self,
        dono: u64,
        id: u32,
        limite: u32,
        temperatura: u16,
        semente: u64,
    ) -> Result<(), AiError>;
    /// O próximo registro da geração; `None` se não há mais o que sair.
    fn proximo(&mut self, dono: u64, id: u32) -> Option<Registro>;
    /// `cancelar`.
    fn cancelar(&mut self, dono: u64, id: u32);
    /// `fechar`.
    fn fechar(&mut self, dono: u64, id: u32);
}

/// A espera das threads de cálculo.
#[derive(Default)]
struct Espera {
    trava: Mutex<()>,
    sinal: Condvar,
}

impl Park for Espera {
    fn wait(&self, word: &AtomicU32, seen: u32) {
        let Ok(mut guarda) = self.trava.lock() else {
            return;
        };
        while word.load(Ordering::Acquire) == seen {
            let Ok(g) = self.sinal.wait(guarda) else {
                return;
            };
            guarda = g;
        }
    }

    fn wake(&self, _: &AtomicU32) {
        drop(self.trava.lock());
        self.sinal.notify_all();
    }
}

#[derive(Clone, Default)]
struct Anel(Rc<RefCell<VecDeque<Registro>>>);

impl Saida for Anel {
    fn grava(&mut self, kind: u16, carga: &[u8]) -> bool {
        self.0.borrow_mut().push_back((kind, carga.to_vec()));
        true
    }

    fn cabe(&mut self, _: usize) -> bool {
        true
    }
}

struct Heap;

impl Memoria for Heap {
    type Cache = Vec<u8>;

    fn cache(&mut self, bytes: usize) -> Option<Vec<u8>> {
        Some(vec![0; bytes])
    }
}

/// O motor do `oied` sobre um GGUF, neste computador.
pub struct Real {
    motor: Motor<'static, &'static Crew<Espera>, Vec<u8>, Anel>,
    aneis: HashMap<u32, Anel>,
}

impl Real {
    /// Carrega o modelo, com `threads` de cálculo. Os pesos ficam na memória
    /// até o processo acabar.
    ///
    /// # Errors
    /// Se o arquivo não é um modelo que o `oie` lê.
    pub fn abre(gguf: Vec<u8>, threads: usize) -> Result<Self, String> {
        let bytes: &'static [u8] = Box::leak(gguf.into_boxed_slice());
        let gguf = Gguf::parse(bytes).map_err(|e| format!("GGUF: {e:?}"))?;
        let gguf: &'static Gguf<'static> = Box::leak(Box::new(gguf));
        let model = Model::load(gguf).map_err(|e| format!("modelo: {e:?}"))?;
        let model = Box::leak(Box::new(model));
        let modelo = Modelo::new("granite", gguf).map_err(|e| format!("tokenizador: {e}"))?;
        let modelo = Box::leak(Box::new(modelo));
        let ajudantes = u32::try_from(threads.saturating_sub(1)).map_err(|e| e.to_string())?;
        let equipe: &'static Crew<Espera> =
            Box::leak(Box::new(Crew::new(Espera::default(), ajudantes)));
        for n in 1..=ajudantes {
            std::thread::spawn(move || equipe.serve(n));
        }
        let decoder = Decoder::new(model, Kernels::detect(), equipe, CONTEXTO_MAX);
        Ok(Self {
            motor: Motor::new(model, modelo, decoder),
            aneis: HashMap::new(),
        })
    }
}

impl Oie for Real {
    fn abrir(&mut self, dono: u64) -> Result<u32, AiError> {
        let id = self
            .motor
            .abrir(dono, "granite", CONTEXTO, &mut Heap, |_| None)?;
        let anel = Anel::default();
        self.motor.anexar(dono, id, anel.clone())?;
        self.aneis.insert(id, anel);
        Ok(id)
    }

    fn acrescentar(
        &mut self,
        dono: u64,
        id: u32,
        papel: Papel,
        fim: bool,
        texto: &str,
    ) -> Result<(), AiError> {
        self.motor.acrescentar(dono, id, papel, fim, texto)
    }

    fn gramatica(&mut self, dono: u64, id: u32, texto: &str) -> Result<(), AiError> {
        self.motor.gramatica(dono, id, Some(texto.as_bytes()))
    }

    fn gerar(
        &mut self,
        dono: u64,
        id: u32,
        limite: u32,
        temperatura: u16,
        semente: u64,
    ) -> Result<(), AiError> {
        self.motor.gerar(dono, id, limite, temperatura, semente)
    }

    fn proximo(&mut self, _: u64, id: u32) -> Option<Registro> {
        let anel = self.aneis.get(&id)?;
        loop {
            if let Some(r) = anel.0.borrow_mut().pop_front() {
                return Some(r);
            }
            if !self.motor.ativo() {
                return None;
            }
            self.motor.passo();
        }
    }

    fn cancelar(&mut self, dono: u64, id: u32) {
        let _ = self.motor.cancelar(dono, id);
    }

    fn fechar(&mut self, dono: u64, id: u32) {
        let _ = self.motor.fechar(dono, id);
        self.aneis.remove(&id);
    }
}

/// Uma regra do [`Roteiro`]: recebe as mensagens da sessão.
pub type Regra = Box<dyn FnMut(&[(Papel, String)]) -> String>;

#[derive(Default)]
struct Sessao {
    mensagens: Vec<(Papel, String)>,
    parcial: String,
    saida: VecDeque<Registro>,
}

/// Um `Infer@1` sem modelo: a resposta de cada geração sai da regra. O mesmo
/// dublê serve o planejador e o leitor.
pub struct Roteiro {
    regra: Regra,
    sessoes: HashMap<u32, Sessao>,
    ultimo: u32,
}

impl Roteiro {
    /// Um dublê que responde o que `regra` disser.
    #[must_use]
    pub fn novo(regra: impl FnMut(&[(Papel, String)]) -> String + 'static) -> Self {
        Self {
            regra: Box::new(regra),
            sessoes: HashMap::new(),
            ultimo: 0,
        }
    }

    /// Como o `oie-roteiro`: a primeira regra cujo trecho está na última
    /// mensagem dá a resposta; sem nenhuma, a resposta é vazia.
    #[must_use]
    pub fn por_trecho(regras: Vec<(String, String)>) -> Self {
        Self::novo(move |m| {
            let ultima = m.last().map_or("", |u| u.1.as_str());
            regras
                .iter()
                .find(|r| ultima.contains(&r.0))
                .map_or_else(String::new, |r| r.1.clone())
        })
    }

    fn sessao(&mut self, id: u32) -> Result<&mut Sessao, AiError> {
        self.sessoes.get_mut(&id).ok_or(AiError::NoSession)
    }
}

impl Oie for Roteiro {
    fn abrir(&mut self, _: u64) -> Result<u32, AiError> {
        self.ultimo += 1;
        self.sessoes.insert(self.ultimo, Sessao::default());
        Ok(self.ultimo)
    }

    fn acrescentar(
        &mut self,
        _: u64,
        id: u32,
        papel: Papel,
        fim: bool,
        texto: &str,
    ) -> Result<(), AiError> {
        let s = self.sessao(id)?;
        s.parcial.push_str(texto);
        if fim {
            let m = std::mem::take(&mut s.parcial);
            s.mensagens.push((papel, m));
        }
        Ok(())
    }

    fn gramatica(&mut self, _: u64, id: u32, _: &str) -> Result<(), AiError> {
        self.sessao(id).map(drop)
    }

    fn gerar(&mut self, _: u64, id: u32, _: u32, _: u16, _: u64) -> Result<(), AiError> {
        let s = self.sessoes.get_mut(&id).ok_or(AiError::NoSession)?;
        let texto = (self.regra)(&s.mensagens);
        for p in texto.as_bytes().chunks(16) {
            s.saida.push_back((TEXTO, p.to_vec()));
        }
        let tokens = u32::try_from(texto.len() / 4).unwrap_or(u32::MAX);
        let fim = Fim::texto(Motivo::Fim, tokens).codifica();
        s.saida.push_back((FIM, fim.to_vec()));
        Ok(())
    }

    fn proximo(&mut self, _: u64, id: u32) -> Option<Registro> {
        self.sessoes.get_mut(&id)?.saida.pop_front()
    }

    fn cancelar(&mut self, _: u64, _: u32) {}

    fn fechar(&mut self, _: u64, id: u32) {
        self.sessoes.remove(&id);
    }
}
