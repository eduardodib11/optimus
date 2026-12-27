//! O planejador e o leitor sobre um [`Oie`]: o que o `main.rs` de cada um faz
//! com o IPC, aqui direto. O texto enviado ao modelo é o das bibliotecas.

use ai_planner::ciclo::{Geracao, Motor, Saida};
use ai_planner::montagem;
use ai_reader::{Falha, Modelo as ModeloLeitor, Pedido, extrair};
use oai::anel::{self, FIM, Fim, Motivo};
use oai::servidor::{AiError, Papel};

use crate::oie::{Oie, Registro};

/// Quem pede ao `Infer@1`, como o badge de cada serviço.
pub const PLANEJADOR: u64 = 1;
pub const LEITOR: u64 = 2;
/// Tokens de cada bloco do leitor.
const LIMITE_LEITOR: u32 = 1024;
/// Bytes por `acrescentar` e por registro.
const PEDACO: usize = 3968;

struct Sessao<'a> {
    oie: &'a mut dyn Oie,
    id: u32,
}

impl Motor for Sessao<'_> {
    fn acrescentar(&mut self, papel: Papel, fim: bool, texto: &str) -> Result<(), AiError> {
        self.oie.acrescentar(PLANEJADOR, self.id, papel, fim, texto)
    }

    fn gramatica(&mut self, texto: &str) -> Result<(), AiError> {
        self.oie.gramatica(PLANEJADOR, self.id, texto)
    }

    fn gerar(&mut self, limite: u32) -> Result<(), AiError> {
        // Escolha gulosa, como o serviço: o mesmo pedido dá o mesmo plano.
        self.oie.gerar(PLANEJADOR, self.id, limite, 0, 0)
    }

    fn cancelar(&mut self) -> Result<(), AiError> {
        self.oie.cancelar(PLANEJADOR, self.id);
        Ok(())
    }
}

#[derive(Default)]
struct Registros(Vec<Registro>);

impl Saida for Registros {
    fn grava(&mut self, kind: u16, carga: &[u8]) -> bool {
        self.0.push((kind, carga.to_vec()));
        true
    }
}

/// `Planner.planejar` até o fim: os registros que o `ai-exec` recebe.
/// `lembrancas` é o que `Recall.lembrar` devolveu para o pedido.
///
/// # Errors
/// Os do serviço.
pub fn planeja(
    oie: &mut dyn Oie,
    contexto: &[u8],
    lembrancas: &[u8],
    externos: u32,
) -> Result<Vec<Registro>, AiError> {
    let montagem = montagem::montar(contexto, lembrancas, externos)?;
    let id = oie.abrir(PLANEJADOR)?;
    let mut sessao = Sessao { oie, id };
    let mut saida = Registros::default();
    let r = Geracao::iniciar(&mut sessao, &montagem).map(|mut geracao| {
        loop {
            let Some((kind, carga)) = sessao.oie.proximo(PLANEJADOR, id) else {
                geracao.abandonar(&mut saida);
                break;
            };
            if geracao.registro(&mut sessao, &mut saida, kind, &carga) {
                break;
            }
        }
    });
    sessao.oie.fechar(PLANEJADOR, id);
    r.map(|()| saida.0)
}

struct Leitura<'a> {
    oie: &'a mut dyn Oie,
    tokens: u32,
    pedidos: u64,
}

impl Leitura<'_> {
    fn acrescenta(&mut self, s: u32, papel: Papel, mut texto: &str) -> Result<(), Falha> {
        loop {
            let mut n = texto.len().min(PEDACO);
            while !texto.is_char_boundary(n) {
                n -= 1;
            }
            let (parte, resto) = texto.split_at(n);
            texto = resto;
            self.oie
                .acrescentar(LEITOR, s, papel, resto.is_empty(), parte)
                .map_err(|e| match e {
                    AiError::ContextFull => Falha::Contexto,
                    _ => Falha::Modelo,
                })?;
            if texto.is_empty() {
                return Ok(());
            }
        }
    }

    fn geracao(&mut self, s: u32, p: &Pedido<'_>) -> Result<String, Falha> {
        self.oie
            .gramatica(LEITOR, s, p.gramatica)
            .map_err(|_| Falha::Modelo)?;
        self.acrescenta(s, Papel::Sistema, p.sistema)?;
        self.acrescenta(s, Papel::Usuario, p.pergunta)?;
        if !p.colunas.is_empty() {
            let colunas = format!("Use estas colunas: {}\n", p.colunas);
            self.acrescenta(s, Papel::Dado, &colunas)?;
        }
        self.acrescenta(s, Papel::Dado, p.dado)?;
        self.pedidos += 1;
        let temperatura = if p.tentativa == 0 { 0 } else { 300 };
        self.oie
            .gerar(LEITOR, s, LIMITE_LEITOR, temperatura, self.pedidos)
            .map_err(|e| match e {
                AiError::ContextFull => Falha::Contexto,
                _ => Falha::Modelo,
            })?;
        let mut texto = Vec::new();
        while let Some((kind, carga)) = self.oie.proximo(LEITOR, s) {
            if kind != FIM {
                texto.extend_from_slice(&carga);
                continue;
            }
            let fim = Fim::decodifica(&carga).ok_or(Falha::Modelo)?;
            self.tokens = self.tokens.saturating_add(fim.tokens);
            return match fim.motivo {
                Motivo::Fim => String::from_utf8(texto).map_err(|_| Falha::Formato),
                Motivo::Limite | Motivo::Incompleto => Err(Falha::Contexto),
                _ => Err(Falha::Modelo),
            };
        }
        Err(Falha::Modelo)
    }
}

impl ModeloLeitor for Leitura<'_> {
    fn gerar(&mut self, pedido: &Pedido<'_>) -> Result<String, Falha> {
        let s = self.oie.abrir(LEITOR).map_err(|_| Falha::Modelo)?;
        let r = self.geracao(s, pedido);
        self.oie.fechar(LEITOR, s);
        r
    }
}

/// `Leitor.extrair` até o fim: os registros que o `ai-exec` recebe.
pub fn le(oie: &mut dyn Oie, esquema: usize, pergunta: &str, fonte: &str) -> Vec<Registro> {
    let mut leitura = Leitura {
        oie,
        tokens: 0,
        pedidos: 0,
    };
    let registro = extrair(&mut leitura, esquema, pergunta, fonte);
    let tokens = leitura.tokens;
    let mut saida = Vec::new();
    let motivo = match registro {
        Ok(json) => {
            saida.extend(
                json.as_bytes()
                    .chunks(PEDACO)
                    .map(|p| (anel::TEXTO, p.to_vec())),
            );
            Motivo::Fim
        }
        Err(Falha::Cancelado) => Motivo::Cancelado,
        Err(_) => Motivo::Falha,
    };
    let fim = Fim::texto(motivo, tokens).codifica();
    saida.push((anel::FIM, fim.to_vec()));
    saida
}
