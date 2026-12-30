//! A geração de um pedido: manda as mensagens ao modelo, lê o cabeçalho,
//! repassa a resposta em fluxo, segura o plano até o fim e faz a autocrítica
//! com orçamento (SDD 12.2; ADR 0081, itens 5 a 7).
//!
//! Um plano só sai **inteiro e aceito pelo leitor do OPS**; senão sai só o
//! `FIM`, com o motivo.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use oai::anel::{Confianca, FIM, Fim, Forma, Motivo, PLANO, TEXTO};
use oai::servidor::{AiError, Papel};

use crate::montagem::{Montagem, corta};
use crate::{completa, gramatica, prefixo};

/// Maior texto de um `acrescentar` (`string<3968>`).
const MENSAGEM: usize = 3968;
/// Maior texto de um registro no anel.
const PEDACO: usize = 480;
/// Maior cabeçalho (`resposta media` e a quebra).
const CABECALHO: usize = 16;

const CRITICA: &str = "Revise o plano acima antes de ele rodar: cada passo é necessário, usa a \
ferramenta certa e atende ao pedido? Devolva o plano corrigido, ou o mesmo plano.";

/// A sessão de `Infer@1` de um pedido, já com o anel anexado.
pub trait Motor {
    /// `acrescentar`.
    ///
    /// # Errors
    ///
    /// Os do `Infer@1`.
    fn acrescentar(&mut self, papel: Papel, fim: bool, texto: &str) -> Result<(), AiError>;
    /// `gramatica`.
    ///
    /// # Errors
    ///
    /// Os do `Infer@1`.
    fn gramatica(&mut self, texto: &str) -> Result<(), AiError>;
    /// `gerar`; a chamada volta antes de o texto sair.
    ///
    /// # Errors
    ///
    /// Os do `Infer@1`.
    fn gerar(&mut self, limite: u32) -> Result<(), AiError>;
    /// `cancelar`: o `FIM` vem pelo anel.
    ///
    /// # Errors
    ///
    /// Os do `Infer@1`.
    fn cancelar(&mut self) -> Result<(), AiError>;
}

/// O anel do `ai-exec`.
pub trait Saida {
    /// Grava um registro; `false` se não coube.
    fn grava(&mut self, kind: u16, carga: &[u8]) -> bool;
}

/// Manda `texto` em quantas chamadas precisar.
fn manda<M: Motor>(m: &mut M, papel: Papel, mut texto: &str) -> Result<(), AiError> {
    loop {
        let parte = corta(texto, MENSAGEM);
        texto = &texto[parte.len()..];
        m.acrescentar(papel, texto.is_empty(), parte)?;
        if texto.is_empty() {
            return Ok(());
        }
    }
}

/// Põe no cache do `oie` o começo de todo pedido (ADR 0084, item 10): manda as
/// instruções e o catálogo e gera um token. Fechada a sessão, a do próximo
/// pedido recomeça dali.
///
/// # Errors
///
/// Os do `Infer@1`.
pub fn preparar<M: Motor>(m: &mut M) -> Result<(), AiError> {
    manda(m, Papel::Sistema, &prefixo::instrucoes())?;
    m.gerar(1)
}

/// `resposta C` ou `plano C`.
fn cabecalho(linha: &[u8]) -> Option<(Forma, Confianca)> {
    let linha = core::str::from_utf8(linha).ok()?;
    let (forma, confianca) = linha.split_once(' ')?;
    let forma = match forma {
        "resposta" => Forma::Texto,
        "plano" => Forma::Plano,
        _ => return None,
    };
    let confianca = match confianca {
        "alta" => Confianca::Alta,
        "media" => Confianca::Media,
        "baixa" => Confianca::Baixa,
        _ => return None,
    };
    Some((forma, confianca))
}

/// Um plano pronto.
struct Plano {
    texto: Vec<u8>,
    confianca: Confianca,
}

/// Uma geração em curso.
pub struct Geracao {
    limite: u32,
    criticas: u8,
    /// A origem do que o modelo leu.
    etiquetas: u8,
    /// Tokens das gerações já fechadas.
    tokens: u32,
    linha: Vec<u8>,
    cabeca: Option<(Forma, Confianca)>,
    corpo: Vec<u8>,
    /// Autocrítica em curso, com a confiança do rascunho: a saída só pode ser
    /// um plano, e o `FIM` sem cabeçalho ainda é o de um plano.
    revisao: Option<Confianca>,
    /// O plano aceito antes da autocrítica em curso.
    aceito: Option<Plano>,
    cancelado: bool,
    /// A saída não presta: esperando o `FIM` do modelo para encerrar.
    falhou: bool,
}

impl Geracao {
    /// Manda o contexto e começa a gerar.
    ///
    /// # Errors
    ///
    /// Os do `Infer@1`; nada foi escrito no anel do `ai-exec`.
    pub fn iniciar<M: Motor>(m: &mut M, montagem: &Montagem) -> Result<Self, AiError> {
        for (papel, texto) in &montagem.mensagens {
            manda(m, *papel, texto)?;
        }
        m.gramatica(&gramatica::completa())?;
        m.gerar(montagem.limite)?;
        Ok(Self {
            limite: montagem.limite,
            criticas: montagem.criticas,
            etiquetas: montagem.etiquetas,
            tokens: 0,
            linha: Vec::new(),
            cabeca: None,
            corpo: Vec::new(),
            revisao: None,
            aceito: None,
            cancelado: false,
            falhou: false,
        })
    }

    /// Grava o `FIM`. Se nem ele cabe, o `ai-exec` parou de ler.
    fn fim<S: Saida>(&self, s: &mut S, motivo: Motivo, forma: Forma, confianca: Confianca) {
        let fim = Fim {
            motivo,
            forma,
            confianca,
            etiquetas: self.etiquetas,
            tokens: self.tokens,
        };
        s.grava(FIM, &fim.codifica());
    }

    /// Interrompe no próximo token; o fim sai quando o modelo confirmar.
    ///
    /// # Errors
    ///
    /// Os do `Infer@1`.
    pub fn cancelar<M: Motor>(&mut self, m: &mut M) -> Result<(), AiError> {
        self.cancelado = true;
        m.cancelar()
    }

    /// A forma e a confiança do pedido até aqui.
    fn lida(&self) -> (Forma, Confianca) {
        let (forma, confianca) = self.cabeca.unwrap_or_default();
        match self.revisao {
            Some(rascunho) => (Forma::Plano, self.cabeca.map_or(rascunho, |_| confianca)),
            None => (forma, confianca),
        }
    }

    /// Encerra sem o modelo (anel inválido ou `oie` caído).
    pub fn abandonar<S: Saida>(&mut self, s: &mut S) {
        let (forma, confianca) = self.lida();
        let motivo = if self.cancelado {
            Motivo::Cancelado
        } else {
            Motivo::Falha
        };
        self.fim(s, motivo, forma, confianca);
    }

    /// Um pedaço de texto do modelo.
    fn pedaco<M: Motor, S: Saida>(&mut self, m: &mut M, s: &mut S, mut carga: &[u8]) {
        if self.falhou || self.cancelado {
            return;
        }
        if self.cabeca.is_none() {
            let quebra = carga.iter().position(|&b| b == b'\n');
            let parte = &carga[..quebra.unwrap_or(carga.len())];
            if self.linha.len() + parte.len() <= CABECALHO {
                self.linha.extend_from_slice(parte);
                let Some(q) = quebra else { return };
                self.cabeca = cabecalho(&self.linha);
                carga = &carga[q + 1..];
            }
            if self.cabeca.is_none() {
                return self.desiste(m);
            }
        }
        match self.cabeca {
            Some((Forma::Texto, _)) => {
                // A autocrítica só pode devolver plano.
                if self.revisao.is_some() || !carga.chunks(PEDACO).all(|p| s.grava(TEXTO, p)) {
                    self.desiste(m);
                }
            }
            _ => {
                if self.corpo.len() + carga.len() > ops::MAX_PLAN_LEN {
                    self.desiste(m);
                } else {
                    self.corpo.extend_from_slice(carga);
                }
            }
        }
    }

    fn desiste<M: Motor>(&mut self, m: &mut M) {
        self.falhou = true;
        let _ = m.cancelar();
    }

    /// Um registro do anel do modelo; `true` quando o pedido acabou.
    pub fn registro<M: Motor, S: Saida>(
        &mut self,
        m: &mut M,
        s: &mut S,
        kind: u16,
        carga: &[u8],
    ) -> bool {
        if kind == TEXTO {
            self.pedaco(m, s, carga);
            return false;
        }
        let Some(do_modelo) = Fim::decodifica(carga).filter(|_| kind == FIM) else {
            self.abandonar(s);
            return true;
        };
        self.tokens = self.tokens.saturating_add(do_modelo.tokens);
        let (forma, confianca) = self.lida();
        let motivo = do_modelo.motivo;
        if self.cancelado {
            self.fim(s, Motivo::Cancelado, forma, confianca);
            return true;
        }
        if let Some((Forma::Texto, _)) = self.cabeca
            && self.revisao.is_none()
        {
            let motivo = if self.falhou { Motivo::Falha } else { motivo };
            self.fim(s, motivo, forma, confianca);
            return true;
        }
        // Daqui em diante, plano.
        let inteiro =
            motivo == Motivo::Fim && !self.falhou && matches!(self.cabeca, Some((Forma::Plano, _)));
        let erro = if inteiro {
            ops::parse(&self.corpo).err().map(|e| format!("{e}"))
        } else {
            None
        };
        if inteiro && self.critica(m, do_modelo.tokens, erro.as_deref()) {
            return false;
        }
        let novo = (inteiro && erro.is_none()).then(|| Plano {
            texto: core::mem::take(&mut self.corpo),
            confianca,
        });
        if let Some(p) = novo.or_else(|| self.aceito.take()) {
            self.entrega(s, &p);
        } else {
            // Nunca um plano pela metade (ADR 0084, item 11).
            let motivo = match motivo {
                _ if self.falhou => Motivo::Falha,
                Motivo::Fim => Motivo::Falha,
                Motivo::Limite => Motivo::Incompleto,
                outro => outro,
            };
            self.fim(s, motivo, forma, confianca);
        }
        true
    }

    /// Começa a autocrítica do plano em `self.corpo`, se há orçamento. Se o
    /// contexto do modelo não a comporta, `acrescentar` falha e ela não roda.
    fn critica<M: Motor>(&mut self, m: &mut M, gastos: u32, erro: Option<&str>) -> bool {
        let sobra = self.limite.saturating_sub(self.tokens);
        // A revisão pede pelo menos o tamanho do rascunho.
        if self.criticas == 0 || sobra < gastos {
            return false;
        }
        self.criticas -= 1;
        let (_, confianca) = self.cabeca.unwrap_or_default();
        let rascunho = String::from_utf8_lossy(&self.corpo);
        let nivel = match confianca {
            Confianca::Alta => "alta",
            Confianca::Baixa => "baixa",
            _ => "media",
        };
        let mut pergunta = String::from(CRITICA);
        if let Some(e) = erro {
            pergunta = format!("{pergunta} O leitor do OPS o recusou: {e}.");
        }
        let comecou = manda(m, Papel::Assistente, &format!("plano {nivel}\n{rascunho}"))
            .and_then(|()| manda(m, Papel::Usuario, &pergunta))
            .and_then(|()| m.gramatica(&gramatica::so_plano()))
            .and_then(|()| m.gerar(sobra))
            .is_ok();
        if comecou {
            self.revisao = Some(confianca);
            if erro.is_none() {
                self.aceito = Some(Plano {
                    texto: core::mem::take(&mut self.corpo),
                    confianca,
                });
            }
            self.corpo.clear();
            self.linha.clear();
            self.cabeca = None;
        }
        comecou
    }

    fn entrega<S: Saida>(&self, s: &mut S, p: &Plano) {
        let completo = completa::completa(&p.texto);
        let texto = completo.as_deref().unwrap_or(&p.texto);
        let coube = texto.chunks(PEDACO).all(|c| s.grava(PLANO, c));
        let motivo = if coube { Motivo::Fim } else { Motivo::Falha };
        self.fim(s, motivo, Forma::Plano, p.confianca);
    }
}
