//! A memória da IA (ADR 0087; T-848 e T-849): episódica e perfil, busca por
//! palavras e por significado e esquecimento de verdade. Só a lógica: o disco
//! é um [`Disco`], que o serviço implementa sobre o `optfs` e os testes, sobre
//! um volume simulado.
//!
//! Os itens ficam todos na memória do processo, até [`MAX_ITENS`] itens e
//! [`MAX_TOTAL`] bytes de texto; passando disso, a episódica mais antiga sai
//! primeiro.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod busca;
/// Servidor gerado de `idl/optimus/memory.oidl`; o teste
/// `tools/oidlc/tests/memory.rs` exige que esteja em dia.
#[rustfmt::skip]
#[allow(clippy::needless_borrow, reason = "código gerado")]
#[allow(clippy::missing_errors_doc, clippy::must_use_candidate, reason = "código gerado")]
#[path = "memory_servidor.rs"]
pub mod fio;
pub mod formato;
pub mod hnsw;
pub mod servico;
#[cfg(test)]
mod testes;
pub mod vetores;

use alloc::collections::BTreeMap;
use alloc::string::ToString;
use alloc::vec::Vec;

use oai::itens::{Tipo, etiqueta};

use formato::{CABECA, Item, MAX_FONTE, MAX_TEXTO};
use hnsw::Vetor;
use vetores::Indice;

/// Maior segmento: uma regravação cabe numa escrita só.
pub const MAX_SEGMENTO: usize = 60 * 1024;
/// Texto e fontes de todos os itens.
pub const MAX_TOTAL: usize = 2 << 20;
/// Itens guardados: limita o que os pequenos custam além do texto, para tudo
/// caber na cota do serviço.
pub const MAX_ITENS: usize = 4096;
/// Itens de uma listagem: o que uma lista do OPS aceita.
pub const MAX_LISTA: usize = 256;
/// Prazo da episódica, se o usuário não mudar (ADR 0087, item 4).
pub const DIAS: u16 = 90;
/// Maior prazo que se pode pedir.
pub const MAX_DIAS: u16 = 3650;
const DIA_NS: i64 = 86_400_000_000_000;
/// Peso das posições na junção das duas buscas.
const RRF: u64 = 60;

/// Por que o disco não fez o pedido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Falha {
    /// O volume está trancado.
    Trancado,
    /// Sem espaço.
    Cheio,
    /// Qualquer outro erro.
    Io,
}

/// Por que a memória não fez o pedido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Erro {
    /// O volume está trancado.
    Trancado,
    /// Sem espaço, nem tirando episódica.
    Cheio,
    /// Não há item com esse número.
    NaoAchado,
    /// Item vazio ou grande demais, ou prazo fora da faixa.
    Recusado,
    /// Erro do disco.
    Io,
}

impl From<Falha> for Erro {
    fn from(f: Falha) -> Self {
        match f {
            Falha::Trancado => Self::Trancado,
            Falha::Cheio => Self::Cheio,
            Falha::Io => Self::Io,
        }
    }
}

/// Onde os segmentos e a configuração moram.
pub trait Disco {
    /// Os números dos segmentos que há.
    ///
    /// # Errors
    /// [`Falha`].
    fn segmentos(&mut self) -> Result<Vec<u32>, Falha>;
    /// O segmento inteiro.
    ///
    /// # Errors
    /// [`Falha`].
    fn le(&mut self, n: u32) -> Result<Vec<u8>, Falha>;
    /// Cria o segmento `n`, que não existe, com `dados`.
    ///
    /// # Errors
    /// [`Falha`].
    fn cria(&mut self, n: u32, dados: &[u8]) -> Result<(), Falha>;
    /// Acrescenta `dados` na posição `em`, o fim do segmento `n`.
    ///
    /// # Errors
    /// [`Falha`].
    fn acrescenta(&mut self, n: u32, em: usize, dados: &[u8]) -> Result<(), Falha>;
    /// Apaga o segmento `n`.
    ///
    /// # Errors
    /// [`Falha`].
    fn apaga(&mut self, n: u32) -> Result<(), Falha>;
    /// A configuração gravada; vazia se não há.
    ///
    /// # Errors
    /// [`Falha`].
    fn le_config(&mut self) -> Result<Vec<u8>, Falha>;
    /// Grava a configuração.
    ///
    /// # Errors
    /// [`Falha`].
    fn grava_config(&mut self, dados: &[u8]) -> Result<(), Falha>;
    /// Até `max` bytes do arquivo do índice a partir de `em`; vazio se não há
    /// arquivo ou ele acabou.
    ///
    /// # Errors
    /// [`Falha`].
    fn le_indice(&mut self, em: usize, max: usize) -> Result<Vec<u8>, Falha>;
    /// Grava no arquivo do índice a partir de `em`, criando-o se preciso.
    ///
    /// # Errors
    /// [`Falha`].
    fn grava_indice(&mut self, em: usize, dados: &[u8]) -> Result<(), Falha>;
    /// Apaga o arquivo do índice, se houver.
    ///
    /// # Errors
    /// [`Falha`].
    fn apaga_indice(&mut self) -> Result<(), Falha>;
    /// Apaga os snapshots automáticos da IA, que ainda teriam o que se esquece
    /// (ADR 0087, item 10).
    ///
    /// # Errors
    /// [`Falha`].
    fn descarta_snapshots(&mut self) -> Result<(), Falha>;
}

/// O que o usuário muda (ADR 0087, item 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// Sem gravar a episódica.
    pub pausada: bool,
    /// Dias que a episódica fica.
    pub dias: u16,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            pausada: false,
            dias: DIAS,
        }
    }
}

impl Config {
    fn grava(self) -> [u8; 4] {
        let [a, b] = self.dias.to_le_bytes();
        [1, u8::from(self.pausada), a, b]
    }

    fn le(b: &[u8]) -> Option<Self> {
        let &[1, pausada @ (0 | 1), a, b] = b else {
            return None;
        };
        let dias = u16::from_le_bytes([a, b]);
        (1..=MAX_DIAS).contains(&dias).then_some(Self {
            pausada: pausada == 1,
            dias,
        })
    }
}

/// Um item e o segmento em que ele está.
struct Guardado {
    seg: u32,
    item: Item,
}

struct Seg {
    n: u32,
    bytes: usize,
}

/// A memória aberta.
pub struct Memoria<D: Disco> {
    disco: D,
    itens: Vec<Guardado>,
    segs: Vec<Seg>,
    /// Os próximos número de segmento e identificador.
    proximo_seg: u32,
    proximo_id: u64,
    config: Config,
    indice: Indice,
    /// Itens que o codificador recusou: ficam só na busca por palavras.
    sem_vetor: Vec<u64>,
}

/// O que falta fazer no índice de significado.
#[derive(Debug, PartialEq, Eq)]
pub enum Passo<'a> {
    /// Nada, ou o codificador ainda não foi conferido.
    Nada,
    /// Um vetor lido do disco entrou no grafo; pode haver mais.
    Ligado,
    /// O texto deste item precisa de um vetor.
    Codificar(u64, &'a str),
}

fn peso(i: &Item) -> usize {
    i.fonte.len() + i.texto.len()
}

/// O começo de `s` com até `max` bytes, sem partir um caractere.
fn corta(s: &str, max: usize) -> &str {
    let mut fim = s.len().min(max);
    while !s.is_char_boundary(fim) {
        fim -= 1;
    }
    &s[..fim]
}

impl<D: Disco> Memoria<D> {
    /// Abre a memória: termina as regravações que uma queda deixou pela metade,
    /// tira o lixo do fim dos segmentos e o que passou do prazo.
    ///
    /// Um arquivo que não é um segmento desta versão fica como está.
    ///
    /// # Errors
    /// [`Erro`] do disco, com o disco de volta para tentar de novo (o volume
    /// pode estar trancado).
    pub fn abre(disco: D, agora: i64) -> Result<Self, (Erro, D)> {
        let mut memoria = Self {
            disco,
            itens: Vec::new(),
            segs: Vec::new(),
            proximo_seg: 1,
            proximo_id: 1,
            config: Config::default(),
            indice: Indice::default(),
            sem_vetor: Vec::new(),
        };
        match memoria.carrega(agora) {
            Ok(()) => Ok(memoria),
            Err(e) => Err((e, memoria.disco)),
        }
    }

    fn carrega(&mut self, agora: i64) -> Result<(), Erro> {
        let disco = &mut self.disco;
        self.config = Config::le(&disco.le_config()?).unwrap_or_default();
        let mut numeros = disco.segmentos()?;
        numeros.sort_unstable();
        let proximo_seg = numeros.last().map_or(1, |n| n.saturating_add(1));
        let mut lidos = Vec::new();
        for n in numeros {
            let dados = disco.le(n)?;
            match formato::le(&dados) {
                Some(s) => lidos.push((n, dados.len(), s)),
                // Criado e nunca escrito.
                None if dados.is_empty() => disco.apaga(n)?,
                None => {}
            }
        }
        let substituidos: Vec<u32> = lidos.iter().map(|l| l.2.substitui).collect();
        for &(n, ..) in lidos.iter().filter(|l| substituidos.contains(&l.0)) {
            disco.apaga(n)?;
        }
        lidos.retain(|l| !substituidos.contains(&l.0));
        // Sobram vazios das regravações; basta o que lembra o maior número.
        let maior = lidos.iter().max_by_key(|l| (l.2.proximo, l.0)).map(|l| l.0);
        self.proximo_seg = proximo_seg;
        let mut sujos = Vec::new();
        for (n, len, s) in lidos {
            self.proximo_id = self.proximo_id.max(s.proximo);
            if s.itens.is_empty() && s.bons == len && Some(n) != maior {
                self.disco.apaga(n)?;
                continue;
            }
            if s.bons != len {
                sujos.push(n);
            }
            self.segs.push(Seg { n, bytes: s.bons });
            for item in s.itens {
                self.proximo_id = self.proximo_id.max(item.id.saturating_add(1));
                self.itens.push(Guardado { seg: n, item });
            }
        }
        for n in sujos {
            self.regrava(n, &[])?;
        }
        let mut ids: Vec<u64> = self.itens.iter().map(|g| g.item.id).collect();
        ids.sort_unstable();
        self.indice = Indice::carrega(&mut self.disco, |id| ids.binary_search(&id).is_ok())?;
        self.expira(agora)
    }

    /// O disco, para quem o implementa usar fora das operações da memória.
    pub fn disco(&mut self) -> &mut D {
        &mut self.disco
    }

    /// A configuração em uso.
    #[must_use]
    pub const fn config(&self) -> Config {
        self.config
    }

    /// Pausa ou retoma a episódica e muda o prazo dela. Encurtar o prazo
    /// apaga como o [`Self::esquece`]: os snapshots da IA também saem (ADR
    /// 0098, item 4).
    ///
    /// # Errors
    /// [`Erro::Recusado`] fora de 1 a [`MAX_DIAS`] dias, ou do disco.
    pub fn configura(&mut self, config: Config, agora: i64) -> Result<(), Erro> {
        if !(1..=MAX_DIAS).contains(&config.dias) {
            return Err(Erro::Recusado);
        }
        // O que já venceu pelo prazo de hoje sai antes, sem contar como apagado
        // pela mudança.
        self.expira(agora)?;
        if self.apagaria(config.dias, agora) > 0 {
            self.disco.descarta_snapshots()?;
        }
        self.disco.grava_config(&config.grava())?;
        self.config = config;
        self.expira(agora)
    }

    /// Quantas conversas o prazo de `dias` apagaria agora, além das que o
    /// prazo de hoje já apaga.
    #[must_use]
    pub fn apagaria(&self, dias: u16, agora: i64) -> usize {
        let hoje = self.vencidos(self.config.dias, agora).len();
        self.vencidos(dias, agora).len().saturating_sub(hoje)
    }

    /// A episódica mais velha que `dias`. Sem relógio (`agora` 0) ou sem data,
    /// nada vence.
    fn vencidos(&self, dias: u16, agora: i64) -> Vec<u64> {
        if agora == 0 {
            return Vec::new();
        }
        let limite = agora.saturating_sub(i64::from(dias).saturating_mul(DIA_NS));
        self.itens
            .iter()
            .filter(|g| g.item.tipo == Tipo::Episodica && g.item.data != 0 && g.item.data < limite)
            .map(|g| g.item.id)
            .collect()
    }

    /// Reescreve o segmento `n` sem os itens de `fora`.
    fn regrava(&mut self, n: u32, fora: &[u64]) -> Result<(), Erro> {
        let novo = self.proximo_seg;
        self.proximo_seg = novo.saturating_add(1);
        let mut dados = formato::cabeca(self.proximo_id, n);
        let ficam = |g: &&Guardado| g.seg == n && !fora.contains(&g.item.id);
        for g in self.itens.iter().filter(ficam) {
            g.item.grava(&mut dados);
        }
        self.disco.cria(novo, &dados)?;
        if let Err(f) = self.disco.apaga(n) {
            // O velho continua valendo.
            let _ = self.disco.apaga(novo);
            return Err(f.into());
        }
        self.itens
            .retain(|g| g.seg != n || !fora.contains(&g.item.id));
        for g in self.itens.iter_mut().filter(|g| g.seg == n) {
            g.seg = novo;
        }
        for s in self.segs.iter_mut().filter(|s| s.n == n) {
            *s = Seg {
                n: novo,
                bytes: dados.len(),
            };
        }
        Ok(())
    }

    /// Tira os itens de `ids`: primeiro os vetores, depois os segmentos.
    fn remove(&mut self, ids: &[u64]) -> Result<(), Erro> {
        for &id in ids {
            self.indice.tira(&mut self.disco, id)?;
        }
        let mut segs: Vec<u32> = self
            .itens
            .iter()
            .filter(|g| ids.contains(&g.item.id))
            .map(|g| g.seg)
            .collect();
        segs.sort_unstable();
        segs.dedup();
        for n in segs {
            self.regrava(n, ids)?;
        }
        Ok(())
    }

    /// Apaga a episódica mais velha que o prazo. Sem relógio (`agora` 0) ou sem
    /// data, nada vence.
    ///
    /// # Errors
    /// [`Erro`] do disco.
    pub fn expira(&mut self, agora: i64) -> Result<(), Erro> {
        let vencidos = self.vencidos(self.config.dias, agora);
        self.remove(&vencidos)
    }

    /// Abre lugar para `precisa` bytes tirando a episódica mais antiga.
    fn abre_lugar(&mut self, precisa: usize) -> Result<(), Erro> {
        let mut total: usize = self.itens.iter().map(|g| peso(&g.item)).sum();
        let mut episodios: Vec<&Item> = self
            .itens
            .iter()
            .map(|g| &g.item)
            .filter(|i| i.tipo == Tipo::Episodica)
            .collect();
        episodios.sort_unstable_by_key(|i| (i.data, i.id));
        let mut saem = Vec::new();
        let mut quantos = self.itens.len();
        for i in episodios {
            if total + precisa <= MAX_TOTAL && quantos < MAX_ITENS {
                break;
            }
            total -= peso(i);
            quantos -= 1;
            saem.push(i.id);
        }
        if total + precisa > MAX_TOTAL || quantos >= MAX_ITENS {
            return Err(Erro::Cheio);
        }
        self.remove(&saem)
    }

    /// Guarda um item e devolve o número dele. Sem etiqueta, vale `EXTERNAL`.
    ///
    /// # Errors
    /// [`Erro`].
    pub fn guarda(
        &mut self,
        tipo: Tipo,
        etiquetas: u8,
        fonte: &str,
        texto: &str,
        agora: i64,
    ) -> Result<u64, Erro> {
        if texto.trim().is_empty() || texto.len() > MAX_TEXTO || fonte.len() > MAX_FONTE {
            return Err(Erro::Recusado);
        }
        let item = Item {
            id: self.proximo_id,
            tipo,
            data: agora,
            etiquetas: match etiquetas {
                0 => etiqueta::EXTERNAL,
                e => e,
            },
            fonte: fonte.to_string(),
            texto: texto.to_string(),
        };
        self.abre_lugar(peso(&item))?;
        let mut dados = Vec::new();
        item.grava(&mut dados);
        // O identificador não volta, mesmo que a escrita falhe no meio.
        self.proximo_id = item.id.saturating_add(1);
        let cabe = |s: &&mut Seg| s.bytes + dados.len() <= MAX_SEGMENTO;
        let ultimo = self.segs.iter_mut().max_by_key(|s| s.n).filter(cabe);
        let seg = if let Some(s) = ultimo {
            self.disco.acrescenta(s.n, s.bytes, &dados)?;
            s.bytes += dados.len();
            s.n
        } else {
            let n = self.proximo_seg;
            self.proximo_seg = n.saturating_add(1);
            let mut novo = formato::cabeca(self.proximo_id, 0);
            novo.extend_from_slice(&dados);
            self.disco.cria(n, &novo)?;
            self.segs.push(Seg {
                n,
                bytes: CABECA + dados.len(),
            });
            n
        };
        let id = item.id;
        self.itens.push(Guardado { seg, item });
        Ok(id)
    }

    /// Grava um episódio, cortado em [`MAX_TEXTO`]; `None` com a gravação
    /// pausada.
    ///
    /// # Errors
    /// [`Erro`].
    pub fn registra(
        &mut self,
        etiquetas: u8,
        texto: &str,
        agora: i64,
    ) -> Result<Option<u64>, Erro> {
        if self.config.pausada {
            return Ok(None);
        }
        self.expira(agora)?;
        let texto = corta(texto, MAX_TEXTO);
        self.guarda(Tipo::Episodica, etiquetas, "conversa", texto, agora)
            .map(Some)
    }

    /// Esquece o item: os snapshots da IA saem e o segmento é regravado sem
    /// ele. Só há `Ok` quando as duas coisas terminaram.
    ///
    /// # Errors
    /// [`Erro::NaoAchado`] ou do disco.
    pub fn esquece(&mut self, id: u64) -> Result<(), Erro> {
        if !self.itens.iter().any(|g| g.item.id == id) {
            return Err(Erro::NaoAchado);
        }
        self.disco.descarta_snapshots()?;
        self.remove(&[id])
    }

    /// Tudo, para "o que você sabe sobre mim?": perfil, documentos e episódica,
    /// o mais novo primeiro, até [`MAX_LISTA`].
    #[must_use]
    pub fn lista(&self) -> Vec<&Item> {
        let mut itens: Vec<&Item> = self.itens.iter().map(|g| &g.item).collect();
        let grupo = |t| match t {
            Tipo::Perfil => 0,
            Tipo::Semantica => 1,
            Tipo::Episodica => 2,
        };
        itens.sort_unstable_by_key(|i| (grupo(i.tipo), core::cmp::Reverse((i.data, i.id))));
        itens.truncate(MAX_LISTA);
        itens
    }

    /// Confere o codificador de agora pelo vetor de [`vetores::CANARIO`];
    /// até lá a busca é só por palavras.
    ///
    /// # Errors
    /// [`Erro`] do disco.
    pub fn confere(&mut self, canario: &Vetor) -> Result<(), Erro> {
        Ok(self.indice.confere(&mut self.disco, canario)?)
    }

    /// O codificador já foi conferido: vale fazer o vetor de uma consulta.
    #[must_use]
    pub fn conferido(&self) -> bool {
        self.indice.conferido()
    }

    /// O próximo trabalho do índice, o item mais novo primeiro.
    pub fn passo(&mut self) -> Passo<'_> {
        if !self.indice.conferido() {
            return Passo::Nada;
        }
        if self.indice.liga_um() {
            return Passo::Ligado;
        }
        let falta = self
            .itens
            .iter()
            .rev()
            .map(|g| &g.item)
            .find(|i| !self.indice.tem(i.id) && !self.sem_vetor.contains(&i.id));
        falta.map_or(Passo::Nada, |i| Passo::Codificar(i.id, &i.texto))
    }

    /// Guarda o vetor de um item, se ele ainda existe.
    pub fn indexa(&mut self, id: u64, v: &Vetor) {
        if self.itens.iter().any(|g| g.item.id == id) {
            self.indice.poe(&mut self.disco, id, v);
        }
    }

    /// O codificador não aceita este item: não pede de novo.
    pub fn recusa(&mut self, id: u64) {
        self.sem_vetor.push(id);
    }

    /// Os itens que têm palavra da consulta, do melhor para o pior.
    fn por_palavras(&self, consulta: &str) -> Vec<&Item> {
        let textos = self.itens.iter().map(|g| g.item.texto.as_str());
        let mut achados: Vec<(u64, &Item)> = busca::notas(consulta, textos)
            .into_iter()
            .zip(self.itens.iter().map(|g| &g.item))
            .filter(|(nota, _)| *nota > 0)
            .collect();
        achados.sort_unstable_by_key(|(nota, i)| core::cmp::Reverse((*nota, i.data, i.id)));
        achados.into_iter().take(MAX_LISTA).map(|a| a.1).collect()
    }

    /// A busca (ADR 0087, item 8): por palavras e, com o vetor da consulta,
    /// também por significado. As duas filas se juntam pela posição de cada
    /// item nelas, do melhor para o pior.
    #[must_use]
    pub fn procura(&self, consulta: &str, vetor: Option<&Vetor>) -> Vec<&Item> {
        let palavras = self.por_palavras(consulta);
        let parecidos = vetor.map(|v| self.indice.parecidos(v)).unwrap_or_default();
        if parecidos.is_empty() {
            return palavras;
        }
        let mut notas: BTreeMap<u64, u64> = BTreeMap::new();
        for fila in [palavras.iter().map(|i| i.id).collect(), parecidos] {
            for (pos, id) in (0u64..).zip(Vec::<u64>::into_iter(fila)) {
                *notas.entry(id).or_default() += (1 << 32) / (RRF + pos);
            }
        }
        let mut achados: Vec<(u64, &Item)> = self
            .itens
            .iter()
            .filter_map(|g| notas.get(&g.item.id).map(|&n| (n, &g.item)))
            .collect();
        achados.sort_unstable_by_key(|(nota, i)| core::cmp::Reverse((*nota, i.data, i.id)));
        achados.into_iter().take(MAX_LISTA).map(|a| a.1).collect()
    }

    /// O que o planejador pode lembrar (ADR 0087, item 3): até `max` itens sem
    /// `EXTERNAL`, primeiro os da busca e depois o perfil, que vale para todo
    /// pedido; e quantos itens externos a busca achou e ficaram de fora.
    #[must_use]
    pub fn lembra(&self, consulta: &str, vetor: Option<&Vetor>, max: usize) -> (Vec<&Item>, u32) {
        let externo = |i: &Item| i.etiquetas & etiqueta::EXTERNAL != 0;
        let achados = self.procura(consulta, vetor);
        let (fora, mut itens): (Vec<&Item>, Vec<&Item>) =
            achados.into_iter().partition(|i| externo(i));
        let perfil = self
            .lista()
            .into_iter()
            .filter(|i| i.tipo == Tipo::Perfil && !externo(i));
        for i in perfil {
            if !itens.iter().any(|j| j.id == i.id) {
                itens.push(i);
            }
        }
        itens.truncate(max);
        (itens, u32::try_from(fora.len()).unwrap_or(u32::MAX))
    }
}
