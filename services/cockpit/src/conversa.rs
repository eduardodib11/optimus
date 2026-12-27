//! A Conversa com o assistente (T-846; ADR 0081, itens 3, 5 e 6): as falas na
//! tela, o pedido em curso e o texto que chega em fluxo. Sem IPC: o `main.rs`
//! tira daqui o que enviar e cancelar e devolve o que o anel trouxe.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use oai::anel::{Fim, Motivo};

/// Falas guardadas; as mais antigas saem.
pub const MAX_FALAS: usize = 12;
/// Bytes de uma resposta guardada; o resto se perde (o anel não para).
pub const MAX_RESPOSTA: usize = 2000;

/// De quem é a fala.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quem {
    /// O usuário.
    Voce,
    /// O assistente, ou um aviso sobre ele.
    Assistente,
}

/// Uma fala na tela.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fala {
    /// Quem disse.
    pub quem: Quem,
    /// O que disse.
    pub texto: String,
}

/// O pedido em curso.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Curso {
    /// Zero até o roteador dar o número.
    numero: u32,
    /// Bytes de um caractere UTF-8 partido entre dois registros.
    parcial: Vec<u8>,
    /// Já há texto do assistente.
    falou: bool,
    /// O usuário pediu para parar.
    cancelar: bool,
    /// O `cancelar` já saiu.
    cancelando: bool,
}

/// A conversa.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Conversa {
    /// As falas, da mais antiga para a mais nova.
    pub falas: Vec<Fala>,
    a_enviar: Option<String>,
    curso: Option<Curso>,
    /// Um pedido foi largado sem o `FIM`: o anel tem de ser trocado.
    largado: bool,
}

impl Conversa {
    /// Há um pedido em curso?
    #[must_use]
    pub const fn ocupada(&self) -> bool {
        self.curso.is_some()
    }

    fn fala(&mut self, quem: Quem, texto: String) {
        if self.falas.len() == MAX_FALAS {
            self.falas.remove(0);
        }
        self.falas.push(Fala { quem, texto });
    }

    /// Um pedido novo. Sem nada se já há um.
    pub fn dizer(&mut self, texto: String) -> bool {
        if self.ocupada() {
            return false;
        }
        self.a_enviar = Some(texto.clone());
        self.fala(Quem::Voce, texto);
        self.curso = Some(Curso::default());
        true
    }

    /// Um comando que o próprio `cockpit` atende: a fala e a resposta, sem
    /// pedido ao assistente.
    pub fn local(&mut self, texto: String, resposta: &str) {
        self.fala(Quem::Voce, texto);
        self.fala(Quem::Assistente, String::from(resposta));
    }

    /// O texto a mandar ao assistente, uma vez.
    pub const fn tirar_envio(&mut self) -> Option<String> {
        self.a_enviar.take()
    }

    /// O roteador aceitou o pedido com o número `numero`.
    pub const fn enviado(&mut self, numero: u32) {
        if let Some(c) = &mut self.curso {
            c.numero = numero;
        }
    }

    /// O usuário quer parar. Um segundo aperto, sem o `FIM` ter vindo, larga o
    /// pedido.
    pub fn parar(&mut self) {
        match &mut self.curso {
            Some(c) if c.cancelando => self.falhou("Cancelado."),
            Some(c) => c.cancelar = true,
            None => {}
        }
    }

    /// O número a cancelar, uma vez.
    pub const fn tirar_cancelamento(&mut self) -> Option<u32> {
        match &mut self.curso {
            Some(c) if c.cancelar && !c.cancelando && c.numero != 0 => {
                c.cancelando = true;
                Some(c.numero)
            }
            _ => None,
        }
    }

    /// Um pedaço da resposta.
    pub fn texto(&mut self, bytes: &[u8]) {
        let Some(curso) = &mut self.curso else {
            return;
        };
        curso.parcial.extend_from_slice(bytes);
        let inteiro = match core::str::from_utf8(&curso.parcial) {
            Ok(s) => s.len(),
            // Um caractere cortado no fim espera o resto.
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(_) => curso.parcial.len(),
        };
        let resto = curso.parcial.split_off(inteiro);
        let parte = String::from_utf8_lossy(&curso.parcial).into_owned();
        curso.parcial = resto;
        if parte.is_empty() {
            return;
        }
        if !core::mem::replace(&mut curso.falou, true) {
            self.fala(Quem::Assistente, String::new());
        }
        if let Some(f) = self.falas.last_mut() {
            let mut cabe = MAX_RESPOSTA.saturating_sub(f.texto.len()).min(parte.len());
            while !parte.is_char_boundary(cabe) {
                cabe -= 1;
            }
            f.texto.push_str(&parte[..cabe]);
        }
    }

    /// A geração acabou.
    pub fn fim(&mut self, fim: Fim) {
        let Some(c) = self.curso.take() else {
            return;
        };
        if !c.falou {
            let aviso = match fim.motivo {
                Motivo::Cancelado => "Cancelado.",
                _ => "Sem resposta.",
            };
            self.fala(Quem::Assistente, String::from(aviso));
        }
    }

    /// O pedido não vai terminar: `motivo` é o que o usuário lê.
    pub fn falhou(&mut self, motivo: &str) {
        let Some(c) = self.curso.take() else {
            return;
        };
        self.a_enviar = None;
        self.largado |= c.numero != 0;
        match self.falas.last_mut() {
            Some(f) if c.falou => {
                f.texto.push_str("\n\n");
                f.texto.push_str(motivo);
            }
            _ => self.fala(Quem::Assistente, String::from(motivo)),
        }
    }

    /// `true` uma vez depois de um pedido largado sem `FIM`.
    pub const fn tirar_largado(&mut self) -> bool {
        core::mem::replace(&mut self.largado, false)
    }

    /// A dica sob o campo de texto.
    #[must_use]
    pub const fn dica(&self) -> &'static str {
        match &self.curso {
            Some(c) if c.cancelar => "Cancelando... Esc de novo desiste.",
            Some(_) => "Respondendo... Esc cancela.",
            None => "Enter envia. Esc volta.",
        }
    }

    /// As últimas `maximo` linhas da conversa, cada uma com até `colunas`
    /// caracteres, e de quem são.
    #[must_use]
    pub fn linhas(&self, colunas: usize, maximo: usize) -> Vec<(Quem, String)> {
        let mut linhas = Vec::new();
        for f in &self.falas {
            let nome = match f.quem {
                Quem::Voce => "Você: ",
                Quem::Assistente => "Optimus: ",
            };
            let mut inteiro = String::from(nome);
            inteiro.push_str(&f.texto);
            linhas.extend(quebrar(&inteiro, colunas).map(|l| (f.quem, l)));
        }
        let sobra = linhas.len().saturating_sub(maximo);
        linhas.drain(..sobra);
        linhas
    }
}

/// O campo de entrada: do que não cabe numa linha, aparece o fim.
#[must_use]
pub fn campo(digitado: &str, colunas: usize) -> String {
    let sobra = digitado.chars().count().saturating_sub(colunas - 3);
    let fim: String = digitado.chars().skip(sobra).collect();
    format!("> {fim}_")
}

/// Os pedaços de `texto` com até `colunas` caracteres, quebrando nos espaços
/// quando dá. Linhas em branco saem.
fn quebrar(texto: &str, colunas: usize) -> impl Iterator<Item = String> + '_ {
    let colunas = colunas.max(1);
    texto.lines().flat_map(move |linha| {
        let mut resto = linha.trim_end();
        core::iter::from_fn(move || {
            if resto.is_empty() {
                return None;
            }
            let fim = resto.char_indices().nth(colunas).map(|(i, _)| i);
            let corte = match fim {
                None => resto.len(),
                Some(f) => resto[..=f].rfind(' ').filter(|&i| i > 0).unwrap_or(f),
            };
            let (parte, depois) = resto.split_at(corte);
            resto = depois.trim_start();
            Some(String::from(parte))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fim(motivo: Motivo) -> Fim {
        Fim::texto(motivo, 1)
    }

    #[test]
    fn resposta_em_fluxo_junta_pedacos_e_utf8_partido() {
        let mut c = Conversa::default();
        assert!(c.dizer(String::from("oi")));
        assert!(!c.dizer(String::from("de novo")), "um de cada vez");
        assert_eq!(c.tirar_envio().as_deref(), Some("oi"));
        c.enviado(3);
        let ola = "Olá".as_bytes();
        c.texto(&ola[..3]);
        assert_eq!(c.falas.last().unwrap().texto, "Ol");
        c.texto(&ola[3..]);
        c.fim(fim(Motivo::Fim));
        assert_eq!(c.falas.last().unwrap().texto, "Olá");
        assert!(!c.ocupada() && !c.tirar_largado());
    }

    #[test]
    fn cancelar_sai_uma_vez_e_o_segundo_esc_desiste() {
        let mut c = Conversa::default();
        c.dizer(String::from("x"));
        c.tirar_envio();
        c.parar();
        assert_eq!(c.tirar_cancelamento(), None, "ainda sem número");
        c.enviado(5);
        assert_eq!(c.tirar_cancelamento(), Some(5));
        assert_eq!(c.tirar_cancelamento(), None);
        c.fim(fim(Motivo::Cancelado));
        assert_eq!(c.falas.last().unwrap().texto, "Cancelado.");

        c.dizer(String::from("y"));
        c.enviado(6);
        c.parar();
        c.tirar_cancelamento();
        c.parar();
        assert!(!c.ocupada() && c.tirar_largado());
    }

    #[test]
    fn falha_com_texto_junta_o_motivo() {
        let mut c = Conversa::default();
        c.dizer(String::from("x"));
        c.enviado(1);
        c.texto(b"meio");
        c.falhou("O assistente parou.");
        assert_eq!(c.falas.last().unwrap().texto, "meio\n\nO assistente parou.");
    }

    #[test]
    fn linhas_quebram_e_ficam_as_ultimas() {
        let mut c = Conversa::default();
        for i in 0..MAX_FALAS + 3 {
            c.dizer(alloc::format!("pedido número {i} bem comprido"));
            c.fim(fim(Motivo::Fim));
        }
        assert_eq!(c.falas.len(), MAX_FALAS);
        let l = c.linhas(12, 5);
        assert_eq!(l.len(), 5);
        assert!(l.iter().all(|(_, t)| t.chars().count() <= 12), "{l:?}");
        assert_eq!(l.last().unwrap().0, Quem::Assistente);
    }
}
