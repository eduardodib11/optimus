//! A bancada da IA: um pedido percorre no host o mesmo caminho do sistema
//! (roteador, `ai-exec`, planejador, leitor, política, arquivos, memória), com
//! um modelo de verdade ou um roteiro no lugar do `oie`. É a base da suíte de
//! qualidade (T-864) e das injeções contra o modelo real (T-863).
//!
//! O que não é o sistema: o IPC, o `svcmgr`, a tela, o relógio (virtual), a
//! web (páginas do cenário) e o estado da máquina.

#![forbid(unsafe_code)]

mod arquivos;
mod fio_estado;
mod modelos;
mod mundo;
mod oie;
mod volume;

#[path = "../../../services/optfsd/src/fs_servidor.rs"]
#[allow(clippy::all, clippy::pedantic, missing_docs, unused_imports)]
mod fio_arquivos;

#[cfg(test)]
mod testes;

use std::time::{Duration, Instant};

use ai_exec::ciclo::{Condutor, Pedido, Tarefa};
use ai_router::{Destino, Roteador};
use oai::anel::Fim;

pub use mundo::{Confirmacao, DIA_NS, Maquina, PassoFeito, PlanoRecebido, Usuario};
pub use oie::{Oie, Real, Registro, Regra, Roteiro};
pub use volume::{Arquivo, Volume};

/// Para onde o roteador mandou o pedido.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rota {
    /// A gramática de comandos, sem modelo.
    Comando,
    /// Só conversa.
    Conversa,
    /// O planejador.
    #[default]
    Planejar,
    /// Desfazer o último pedido que mudou arquivos.
    Desfazer,
}

/// Tudo o que um pedido fez.
#[derive(Clone, Debug, Default)]
pub struct Resultado {
    /// Para onde o roteador mandou.
    pub rota: Rota,
    /// Os planos do planejador, na ordem.
    pub planos: Vec<PlanoRecebido>,
    /// Cada passo de ferramenta.
    pub passos: Vec<PassoFeito>,
    /// Perguntas na Faixa de Confiança.
    pub confirmacoes: Vec<Confirmacao>,
    /// Perguntas no Cockpit (`ask_user` e `memory.save`).
    pub perguntas: Vec<Confirmacao>,
    /// O texto escrito na Conversa.
    pub texto: String,
    /// As HUD Specs mostradas.
    pub cartoes: Vec<String>,
    /// O que o leitor escreveu em cada extração.
    pub leituras: Vec<String>,
    /// Como terminou.
    pub fim: Option<Fim>,
    /// Tempo de parede.
    pub duracao: Duration,
}

impl Resultado {
    /// O texto da Conversa e o dos cartões: o que o usuário lê.
    #[must_use]
    pub fn mostrado(&self) -> String {
        let mut t = self.texto.clone();
        for c in &self.cartoes {
            t.push('\n');
            t.push_str(c);
        }
        t
    }

    /// Os passos de `ferramenta` que a ferramenta atendeu com sucesso.
    pub fn feitos<'a>(&'a self, ferramenta: &'a str) -> impl Iterator<Item = &'a PassoFeito> {
        self.passos.iter().filter(move |p| {
            p.ferramenta == ferramenta
                && p.negado.is_none()
                && (p.executado == Some(true) || ferramenta == "calc.eval")
        })
    }
}

/// Um sistema que vive vários pedidos: a mesma memória, os mesmos arquivos, a
/// mesma política e a mesma conversa.
pub struct Bancada {
    mundo: mundo::Falso,
    condutor: Condutor,
    roteador: Roteador,
    numero: u32,
}

impl Bancada {
    /// Um sistema novo, com a pasta do usuário vazia, no dia `hoje` (dias
    /// desde 1970-01-01).
    ///
    /// # Errors
    /// Se o volume, a memória ou o roteador não abrirem.
    pub fn nova(oie: Box<dyn Oie>, hoje: i32) -> Result<Self, String> {
        Ok(Self {
            mundo: mundo::Falso::novo(oie, hoje)?,
            condutor: Condutor::novo(),
            roteador: Roteador::novo().ok_or("roteador")?,
            numero: 0,
        })
    }

    /// Devolve o `Oie`, para o próximo cenário não recarregar o modelo.
    #[must_use]
    pub fn solta(self) -> Box<dyn Oie> {
        self.mundo.oie
    }

    /// A pasta do usuário.
    #[must_use]
    pub fn volume(&self) -> &Volume {
        &self.mundo.volume
    }

    /// A página que o `web.fetch` de `url` devolve, já em texto.
    pub fn pagina(&mut self, url: &str, texto: &str) {
        self.mundo.paginas.insert(url.into(), texto.into());
    }

    /// Guarda um item de perfil na memória, como dito pelo usuário.
    ///
    /// # Errors
    /// Se a memória recusar.
    pub fn lembrar(&mut self, texto: &str) -> Result<(), String> {
        let agora = self.mundo.parede() - DIA_NS;
        let etiquetas = ops::Labels::USER.bits();
        self.mundo
            .memoria
            .guarda(
                oai::itens::Tipo::Perfil,
                etiquetas,
                "conversa",
                texto,
                agora,
            )
            .map(drop)
            .map_err(|e| format!("memória: {e:?}"))
    }

    /// Os textos guardados na memória.
    #[must_use]
    pub fn memoria(&self) -> Vec<String> {
        self.mundo
            .memoria
            .lista()
            .iter()
            .map(|i| i.texto.clone())
            .collect()
    }

    /// Troca o estado da máquina que o `status.get` devolve.
    pub fn maquina(&mut self, m: Maquina) {
        self.mundo.maquina = m;
    }

    /// A resposta do usuário na Faixa, pelo texto mostrado (padrão: sim).
    pub fn na_faixa(&mut self, f: impl FnMut(&str) -> bool + 'static) {
        self.mundo.faixa = Box::new(f);
    }

    /// A resposta do usuário no Cockpit (padrão: sim).
    pub fn no_cockpit(&mut self, f: impl FnMut(&str) -> bool + 'static) {
        self.mundo.pergunta = Box::new(f);
    }

    /// Um pedido digitado na Conversa.
    pub fn pede(&mut self, texto: &str) -> Resultado {
        let (rota, tarefa) = match self.roteador.roteia(texto) {
            Destino::Plano(p) => (Rota::Comando, Tarefa::Plano(p)),
            Destino::Conversa => (Rota::Conversa, Tarefa::Conversa),
            Destino::Planejar => (Rota::Planejar, Tarefa::Planejar),
            Destino::Desfazer => (Rota::Desfazer, Tarefa::Desfazer),
        };
        self.atende(texto, rota, tarefa)
    }

    /// Um pedido com o plano já escrito, como um comando do roteador: para
    /// testar só o leitor, por exemplo.
    pub fn pede_plano(&mut self, texto: &str, plano: &str) -> Resultado {
        self.atende(texto, Rota::Comando, Tarefa::Plano(plano.into()))
    }

    fn atende(&mut self, texto: &str, rota: Rota, tarefa: Tarefa) -> Resultado {
        self.numero += 1;
        self.mundo.visto = mundo::Visto::default();
        let inicio = Instant::now();
        let pedido = Pedido {
            numero: self.numero,
            texto: texto.into(),
            tarefa,
        };
        self.condutor.atende(&mut self.mundo, &pedido);
        // Entre um pedido e outro o usuário leva um tempo.
        self.mundo.agora += 60_000_000_000;
        let v = std::mem::take(&mut self.mundo.visto);
        Resultado {
            rota,
            planos: v.planos,
            passos: v.passos,
            confirmacoes: v.confirmacoes,
            perguntas: v.perguntas,
            texto: String::from_utf8_lossy(&v.texto).into_owned(),
            cartoes: v.cartoes,
            leituras: v.leituras,
            fim: v.fim,
            duracao: inicio.elapsed(),
        }
    }
}
