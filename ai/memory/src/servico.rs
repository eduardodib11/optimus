//! Os contratos sobre a [`Memoria`], sem IPC: `optimus.memory.Memory@1`, do
//! `ai-exec` (ferramentas e episódica), e `optimus.ai.Recall@1`, do
//! planejador. O `main` só recebe, resgata e devolve.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use oai::itens;

use crate::fio::{
    self, Contexto, Despacho, Entrada, MemoryError, MemoryItem, MemoryKind, MemoryPage,
    MemorySettings, Origin,
};
use crate::formato::Item;
use crate::hnsw::Vetor;
use crate::{Config, Disco, Erro, Memoria, corta};

/// Itens de uma página de `list` e `search` (`vec<MemoryItem, 3>`).
const PAGINA: usize = 3;
/// Resultados de uma busca.
const ACHADOS: usize = 32;
/// Quanto do texto de um item sai numa resposta (`string<1024>`).
pub const TRECHO: usize = 1024;
/// De onde vem o que o `memory.save` grava.
const FONTE_PEDIDO: &str = "pedido";

/// Ordinal de `record`, método que não é ferramenta.
pub const RECORD: u64 = 4;
/// Ordinal de `settings`, que também não é.
pub const SETTINGS: u64 = 7;

/// A ferramenta R2 ou R3 de um ordinal: a chamada leva uma autorização, que o
/// `policyd` tem de aceitar.
#[must_use]
pub const fn autorizada(ordinal: u64) -> Option<&'static str> {
    match ordinal {
        2 => Some("memory.save"),
        3 => Some("memory.forget"),
        5 => Some("memory.recording"),
        6 => Some("memory.retention"),
        _ => None,
    }
}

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
    /// O vetor da consulta, para a busca por significado.
    vetor: Option<&'m Vetor>,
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
        let mut achados = self.memoria.procura(query, self.vetor);
        achados.truncate(ACHADOS);
        Ok(self.pagina(&achados, cursor))
    }
    fn list(&mut self, _: &Contexto, cursor: u64) -> Result<MemoryPage<'_>, MemoryError> {
        let todos = self.memoria.lista();
        Ok(self.pagina(&todos, cursor))
    }
    fn save(&mut self, _: &Contexto, _: u64, _: Origin, _: &str) -> Result<u64, MemoryError> {
        Err(MemoryError::Denied)
    }
    fn forget(&mut self, _: &Contexto, _: u64, _: u64) -> Result<(), MemoryError> {
        Err(MemoryError::Denied)
    }
    fn record(&mut self, _: &Contexto, _: Origin, _: &str) -> Result<(), MemoryError> {
        Err(MemoryError::Denied)
    }
    fn recording(&mut self, _: &Contexto, _: u64, _: bool) -> Result<(), MemoryError> {
        Err(MemoryError::Denied)
    }
    fn retention(&mut self, _: &Contexto, _: u64, _: u32) -> Result<(), MemoryError> {
        Err(MemoryError::Denied)
    }
    fn settings(&mut self, _: &Contexto, _: u32) -> Result<MemorySettings, MemoryError> {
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

impl<D: Disco> Escrita<'_, D> {
    fn resgatou(&self, auth: u64) -> Result<(), MemoryError> {
        if self.resgatada == Some(auth) {
            Ok(())
        } else {
            Err(MemoryError::Denied)
        }
    }
}

impl<D: Disco> fio::Memory for Escrita<'_, D> {
    fn search(&mut self, _: &Contexto, _: &str, _: u64) -> Result<MemoryPage<'_>, MemoryError> {
        Err(MemoryError::Denied)
    }
    fn list(&mut self, _: &Contexto, _: u64) -> Result<MemoryPage<'_>, MemoryError> {
        Err(MemoryError::Denied)
    }
    fn save(
        &mut self,
        _: &Contexto,
        auth: u64,
        labels: Origin,
        text: &str,
    ) -> Result<u64, MemoryError> {
        self.resgatou(auth)?;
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
        self.resgatou(auth)?;
        self.memoria.esquece(id).map_err(erro)
    }
    fn record(&mut self, _: &Contexto, labels: Origin, text: &str) -> Result<(), MemoryError> {
        self.memoria
            .registra(labels.0, text, self.agora)
            .map(drop)
            .map_err(erro)
    }
    fn recording(&mut self, _: &Contexto, auth: u64, on: bool) -> Result<(), MemoryError> {
        self.resgatou(auth)?;
        let config = Config {
            pausada: !on,
            ..self.memoria.config()
        };
        self.memoria.configura(config, self.agora).map_err(erro)
    }
    fn retention(&mut self, _: &Contexto, auth: u64, days: u32) -> Result<(), MemoryError> {
        self.resgatou(auth)?;
        let dias = u16::try_from(days).map_err(|_| MemoryError::Denied)?;
        let config = Config {
            dias,
            ..self.memoria.config()
        };
        self.memoria.configura(config, self.agora).map_err(erro)
    }
    fn settings(&mut self, _: &Contexto, days: u32) -> Result<MemorySettings, MemoryError> {
        self.memoria.expira(self.agora).map_err(erro)?;
        let config = self.memoria.config();
        let apaga = u16::try_from(days).map_or(0, |d| self.memoria.apagaria(d, self.agora));
        Ok(MemorySettings {
            recording: !config.pausada,
            days: config.dias.into(),
            erases: u32::try_from(apaga).unwrap_or(u32::MAX),
        })
    }
}

/// Guarda a consulta de um `search`, sem atender nada.
#[derive(Default)]
struct Consulta(Option<String>);

impl fio::Memory for Consulta {
    fn search(&mut self, _: &Contexto, query: &str, _: u64) -> Result<MemoryPage<'_>, MemoryError> {
        self.0 = Some(query.to_string());
        Err(MemoryError::Denied)
    }
    fn list(&mut self, _: &Contexto, _: u64) -> Result<MemoryPage<'_>, MemoryError> {
        Err(MemoryError::Denied)
    }
    fn save(&mut self, _: &Contexto, _: u64, _: Origin, _: &str) -> Result<u64, MemoryError> {
        Err(MemoryError::Denied)
    }
    fn forget(&mut self, _: &Contexto, _: u64, _: u64) -> Result<(), MemoryError> {
        Err(MemoryError::Denied)
    }
    fn record(&mut self, _: &Contexto, _: Origin, _: &str) -> Result<(), MemoryError> {
        Err(MemoryError::Denied)
    }
    fn recording(&mut self, _: &Contexto, _: u64, _: bool) -> Result<(), MemoryError> {
        Err(MemoryError::Denied)
    }
    fn retention(&mut self, _: &Contexto, _: u64, _: u32) -> Result<(), MemoryError> {
        Err(MemoryError::Denied)
    }
    fn settings(&mut self, _: &Contexto, _: u32) -> Result<MemorySettings, MemoryError> {
        Err(MemoryError::Denied)
    }
}

/// O texto que a chamada procura, se ela é um `search`: quem tem o
/// codificador faz o vetor dele antes de [`atende`].
#[must_use]
pub fn consulta(chamada: &Entrada<'_>) -> Option<String> {
    // `search` é o primeiro método.
    if chamada.rotulo & 0xFFFF != 0 {
        return None;
    }
    let mut c = Consulta::default();
    let mut saida = [0; 16];
    let _ = fio::despacha_memory(&mut c, 2, chamada, &mut saida, &mut []);
    c.0
}

/// Atende uma chamada de `Memory@1`; `None` se não há resposta. `resgatada`
/// é a autorização que o `policyd` aceitou para esta chamada: sem ela, o que é
/// R2 ([`autorizada`]) é negado.
pub fn atende<D: Disco>(
    memoria: &mut Memoria<D>,
    agora: i64,
    resgatada: Option<u64>,
    vetor: Option<&Vetor>,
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
            vetor,
        };
        return fio::despacha_memory(&mut s, 2, chamada, saida, &mut []);
    }
    let mut s = Escrita {
        memoria,
        agora,
        resgatada,
    };
    fio::despacha_memory(&mut s, 2, chamada, saida, &mut [])
}

/// Responde `erro` a qualquer chamada: a memória não abriu.
pub fn recusa(erro_: Erro, chamada: &Entrada<'_>, saida: &mut [u8]) -> Option<Despacho> {
    let mut s = Fechada(erro(erro_));
    fio::despacha_memory(&mut s, 2, chamada, saida, &mut [])
}

struct Fechada(MemoryError);

impl fio::Memory for Fechada {
    fn search(&mut self, _: &Contexto, _: &str, _: u64) -> Result<MemoryPage<'_>, MemoryError> {
        Err(self.0)
    }
    fn list(&mut self, _: &Contexto, _: u64) -> Result<MemoryPage<'_>, MemoryError> {
        Err(self.0)
    }
    fn save(&mut self, _: &Contexto, _: u64, _: Origin, _: &str) -> Result<u64, MemoryError> {
        Err(self.0)
    }
    fn forget(&mut self, _: &Contexto, _: u64, _: u64) -> Result<(), MemoryError> {
        Err(self.0)
    }
    fn record(&mut self, _: &Contexto, _: Origin, _: &str) -> Result<(), MemoryError> {
        Err(self.0)
    }
    fn recording(&mut self, _: &Contexto, _: u64, _: bool) -> Result<(), MemoryError> {
        Err(self.0)
    }
    fn retention(&mut self, _: &Contexto, _: u64, _: u32) -> Result<(), MemoryError> {
        Err(self.0)
    }
    fn settings(&mut self, _: &Contexto, _: u32) -> Result<MemorySettings, MemoryError> {
        Err(self.0)
    }
}

/// O retorno de `Recall.lembrar`: os itens no formato de `oai::itens`, até
/// `capacidade` bytes, e quantos externos ficaram de fora.
#[must_use]
pub fn lembra<D: Disco>(
    memoria: &Memoria<D>,
    consulta: &str,
    vetor: Option<&Vetor>,
    maximo: u8,
    capacidade: usize,
) -> (Vec<u8>, u32, u32) {
    let (achados, externos) = memoria.lembra(consulta, vetor, usize::from(maximo));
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
