//! Os contratos sobre a [`Memoria`], sem IPC: `optimus.memory.Memory@1`, do
//! `ai-exec` (ferramentas e episódica), e `optimus.ai.Recall@1`, do
//! planejador. O `main` só recebe, resgata e devolve.

use alloc::vec::Vec;

use oai::itens;

use crate::fio::{
    self, Contexto, Despacho, Entrada, MemoryError, MemoryItem, MemoryKind, MemoryPage, Origin,
};
use crate::formato::Item;
use crate::{Disco, Erro, Memoria, corta};

/// Itens de uma página de `list` e `search` (`vec<MemoryItem, 3>`).
const PAGINA: usize = 3;
/// Resultados de uma busca.
const ACHADOS: usize = 32;
/// Quanto do texto de um item sai numa resposta (`string<1024>`).
pub const TRECHO: usize = 1024;
/// De onde vem o que o `memory.save` grava.
const FONTE_PEDIDO: &str = "pedido";

/// Ordinal de `record`, o único método que não é ferramenta.
pub const RECORD: u64 = 4;

fn erro(e: Erro) -> MemoryError {
    match e {
        Erro::Trancado => MemoryError::Locked,
        Erro::Cheio => MemoryError::Full,
        Erro::NaoAchado => MemoryError::NotFound,
        Erro::Recusado => MemoryError::Denied,
        Erro::Io => MemoryError::Io,
    }
}

fn no_fio(i: &Item) -> MemoryItem<'_> {
    MemoryItem {
        id: i.id,
        kind: MemoryKind(i.tipo as u8),
        date: i.data,
        origin: Origin(i.etiquetas),
        text: corta(&i.texto, TRECHO),
    }
}

/// `search` e `list`: a página aponta para os textos da memória.
struct Leitura<'m, D: Disco> {
    memoria: &'m Memoria<D>,
    pagina: Vec<MemoryItem<'m>>,
}

impl<'m, D: Disco> Leitura<'m, D> {
    fn pagina(&mut self, todos: &[&'m Item], cursor: u64) -> MemoryPage<'_> {
        let de = usize::try_from(cursor)
            .unwrap_or(usize::MAX)
            .min(todos.len());
        let ate = (de + PAGINA).min(todos.len());
        self.pagina = todos[de..ate].iter().map(|i| no_fio(i)).collect();
        let next = if ate < todos.len() { ate as u64 } else { 0 };
        MemoryPage {
            items: &self.pagina,
            next,
        }
    }
}

impl<D: Disco> fio::Memory for Leitura<'_, D> {
    fn search(
        &mut self,
        _: &Contexto,
        query: &str,
        cursor: u64,
    ) -> Result<MemoryPage<'_>, MemoryError> {
        let mut achados = self.memoria.procura(query);
        achados.truncate(ACHADOS);
        Ok(self.pagina(&achados, cursor))
    }
    fn list(&mut self, _: &Contexto, cursor: u64) -> Result<MemoryPage<'_>, MemoryError> {
        let todos = self.memoria.lista();
        Ok(self.pagina(&todos, cursor))
    }
    fn save(&mut self, _: &Contexto, _: Origin, _: &str) -> Result<u64, MemoryError> {
        Err(MemoryError::Denied)
    }
    fn forget(&mut self, _: &Contexto, _: u64, _: u64) -> Result<(), MemoryError> {
        Err(MemoryError::Denied)
    }
    fn record(&mut self, _: &Contexto, _: Origin, _: &str) -> Result<(), MemoryError> {
        Err(MemoryError::Denied)
    }
}

/// Os métodos que mudam a memória.
struct Escrita<'m, D: Disco> {
    memoria: &'m mut Memoria<D>,
    agora: i64,
    /// A autorização que o `policyd` aceitou para este pedido (ADR 0086, item
    /// 3), se houve.
    resgatada: Option<u64>,
}

impl<D: Disco> fio::Memory for Escrita<'_, D> {
    fn search(&mut self, _: &Contexto, _: &str, _: u64) -> Result<MemoryPage<'_>, MemoryError> {
        Err(MemoryError::Denied)
    }
    fn list(&mut self, _: &Contexto, _: u64) -> Result<MemoryPage<'_>, MemoryError> {
        Err(MemoryError::Denied)
    }
    fn save(&mut self, _: &Contexto, labels: Origin, text: &str) -> Result<u64, MemoryError> {
        self.memoria.expira(self.agora).map_err(erro)?;
        self.memoria
            .guarda(
                itens::Tipo::Perfil,
                labels.0,
                FONTE_PEDIDO,
                text,
                self.agora,
            )
            .map_err(erro)
    }
    fn forget(&mut self, _: &Contexto, auth: u64, id: u64) -> Result<(), MemoryError> {
        if self.resgatada != Some(auth) {
            return Err(MemoryError::Denied);
        }
        self.memoria.esquece(id).map_err(erro)
    }
    fn record(&mut self, _: &Contexto, labels: Origin, text: &str) -> Result<(), MemoryError> {
        self.memoria
            .registra(labels.0, text, self.agora)
            .map(drop)
            .map_err(erro)
    }
}

/// Atende uma chamada de `Memory@1`; `None` se não há resposta. `resgatada`
/// é a autorização que o `policyd` aceitou para esta chamada: sem ela, `forget`
/// é negado.
pub fn atende<D: Disco>(
    memoria: &mut Memoria<D>,
    agora: i64,
    resgatada: Option<u64>,
    chamada: &Entrada<'_>,
    saida: &mut [u8],
) -> Option<Despacho> {
    // `search` e `list` são os dois primeiros métodos.
    if chamada.rotulo & 0xFFFF < 2 {
        // Sem disco, o que venceu fica para a próxima.
        let _ = memoria.expira(agora);
        let mut s = Leitura {
            memoria,
            pagina: Vec::new(),
        };
        return fio::despacha_memory(&mut s, 0, chamada, saida, &mut []);
    }
    let mut s = Escrita {
        memoria,
        agora,
        resgatada,
    };
    fio::despacha_memory(&mut s, 0, chamada, saida, &mut [])
}

/// Responde `erro` a qualquer chamada: a memória não abriu.
pub fn recusa(erro_: Erro, chamada: &Entrada<'_>, saida: &mut [u8]) -> Option<Despacho> {
    let mut s = Fechada(erro(erro_));
    fio::despacha_memory(&mut s, 0, chamada, saida, &mut [])
}

struct Fechada(MemoryError);

impl fio::Memory for Fechada {
    fn search(&mut self, _: &Contexto, _: &str, _: u64) -> Result<MemoryPage<'_>, MemoryError> {
        Err(self.0)
    }
    fn list(&mut self, _: &Contexto, _: u64) -> Result<MemoryPage<'_>, MemoryError> {
        Err(self.0)
    }
    fn save(&mut self, _: &Contexto, _: Origin, _: &str) -> Result<u64, MemoryError> {
        Err(self.0)
    }
    fn forget(&mut self, _: &Contexto, _: u64, _: u64) -> Result<(), MemoryError> {
        Err(self.0)
    }
    fn record(&mut self, _: &Contexto, _: Origin, _: &str) -> Result<(), MemoryError> {
        Err(self.0)
    }
}

/// O retorno de `Recall.lembrar`: os itens no formato de `oai::itens`, até
/// `capacidade` bytes, e quantos externos ficaram de fora.
#[must_use]
pub fn lembra<D: Disco>(
    memoria: &Memoria<D>,
    consulta: &str,
    maximo: u8,
    capacidade: usize,
) -> (Vec<u8>, u32, u32) {
    let (achados, externos) = memoria.lembra(consulta, usize::from(maximo));
    let mut bytes = alloc::vec![0; capacidade];
    let (mut fim, mut n) = (0, 0);
    for i in achados {
        let item = itens::Item {
            id: i.id,
            data: i.data,
            etiquetas: i.etiquetas,
            tipo: i.tipo,
            texto: corta(&i.texto, TRECHO),
        };
        let Some(usados) = itens::grava(&item, &mut bytes[fim..]) else {
            break;
        };
        fim += usados;
        n += 1;
    }
    bytes.truncate(fim);
    (bytes, n, externos)
}
