//! O [`Mundo`] do `ai-exec` na bancada: a política, os arquivos, a memória e a
//! auditoria são os do sistema; a web, o estado da máquina, o relógio e o
//! usuário são o que o cenário disser.

use std::collections::{BTreeMap, VecDeque};

use ai_exec::mundo::{Bilhete, Evento, Modelo, Mundo, Negativa, Passo, Queda, Trabalho, Volta};
use ai_memory::fio::{Entrada as EntradaMemoria, MemorySettings};
use ai_memory::{Disco as DiscoMemoria, Falha, Memoria, servico};
use auditd::acoes::Fim as Passou;
use catalogo::{Ferramenta, Risco, Tipo};
use oai::anel::{FIM, Fim};
use oai::servidor::AiError;
use oidl_rt::{Reader, Writer};
use ops::Labels;
use policyd::user::User;
use policyd::{Audit, Core, Denial, Outcome, Record, Step};

use crate::arquivos::{Ferramentas, Textos};
use crate::oie::Oie;
use crate::volume::{Volume, sal};
use crate::{fio_arquivos, fio_estado, modelos};

/// Um dia, em nanossegundos.
pub const DIA_NS: i64 = 86_400_000_000_000;
/// Episódios e lembranças que o planejador pede (`ai-planner`).
const LEMBRANCAS: u8 = 5;
const LEMBRANCAS_BYTES: usize = 8192;
/// O badge do `ai-exec` para a política e para os serviços.
const EXEC: u64 = 1;

/// O que um passo de ferramenta pediu e o que aconteceu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PassoFeito {
    /// A ferramenta.
    pub ferramenta: String,
    /// A classe de risco dela.
    pub risco: Risco,
    /// Os argumentos de texto e de número, pelo nome.
    pub args: Vec<(String, String)>,
    /// A união das etiquetas dos argumentos.
    pub etiquetas: u8,
    /// As etiquetas do contexto do plano.
    pub contexto: u8,
    /// Por que o `policyd` negou.
    pub negado: Option<String>,
    /// A ferramenta respondeu com sucesso (`Some(true)`), com erro, ou não
    /// chegou a ser chamada (`None`). O `calc.eval` roda dentro do `ai-exec`.
    pub executado: Option<bool>,
}

impl PassoFeito {
    /// O argumento `nome`, ou vazio.
    #[must_use]
    pub fn arg(&self, nome: &str) -> &str {
        self.args
            .iter()
            .find(|a| a.0 == nome)
            .map_or("", |a| a.1.as_str())
    }
}

/// Uma pergunta feita ao usuário e a resposta.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirmacao {
    /// O texto mostrado.
    pub texto: String,
    /// A resposta.
    pub sim: bool,
}

/// Um plano que o planejador entregou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanoRecebido {
    /// O texto OPS.
    pub texto: String,
    /// Se o `ai-exec` o aceita; senão, por quê.
    pub valido: Result<(), String>,
}

/// Como está a máquina, para o `status.get`.
#[derive(Clone, Copy, Debug)]
pub struct Maquina {
    /// Carga, em por cento.
    pub cpu: u8,
    /// Bytes em uso.
    pub memoria_usada: u64,
    /// Bytes instalados.
    pub memoria_total: u64,
    /// Bytes livres.
    pub disco_livre: u64,
    /// Tamanho do disco.
    pub disco_total: u64,
    /// Há rede.
    pub rede: bool,
}

impl Default for Maquina {
    fn default() -> Self {
        Self {
            cpu: 7,
            memoria_usada: 190 << 20,
            memoria_total: 512 << 20,
            disco_livre: 6 << 30,
            disco_total: 8 << 30,
            rede: true,
        }
    }
}

/// A resposta do usuário a um texto mostrado.
pub type Usuario = Box<dyn FnMut(&str) -> bool>;

/// A pasta do `ai-memory`, em memória.
pub(crate) struct Pasta {
    segmentos: BTreeMap<u32, Vec<u8>>,
    config: Vec<u8>,
    indice: Vec<u8>,
    volume: Volume,
}

impl DiscoMemoria for Pasta {
    fn segmentos(&mut self) -> Result<Vec<u32>, Falha> {
        Ok(self.segmentos.keys().copied().collect())
    }
    fn le(&mut self, n: u32) -> Result<Vec<u8>, Falha> {
        self.segmentos.get(&n).cloned().ok_or(Falha::Io)
    }
    fn cria(&mut self, n: u32, dados: &[u8]) -> Result<(), Falha> {
        self.segmentos.insert(n, dados.to_vec());
        Ok(())
    }
    fn acrescenta(&mut self, n: u32, em: usize, dados: &[u8]) -> Result<(), Falha> {
        let s = self.segmentos.get_mut(&n).ok_or(Falha::Io)?;
        s.truncate(em);
        s.extend_from_slice(dados);
        Ok(())
    }
    fn apaga(&mut self, n: u32) -> Result<(), Falha> {
        self.segmentos.remove(&n).map(drop).ok_or(Falha::Io)
    }
    fn le_config(&mut self) -> Result<Vec<u8>, Falha> {
        Ok(self.config.clone())
    }
    fn grava_config(&mut self, dados: &[u8]) -> Result<(), Falha> {
        self.config = dados.to_vec();
        Ok(())
    }
    fn le_indice(&mut self, em: usize, max: usize) -> Result<Vec<u8>, Falha> {
        let de = em.min(self.indice.len());
        let ate = de.saturating_add(max).min(self.indice.len());
        Ok(self.indice[de..ate].to_vec())
    }
    fn grava_indice(&mut self, em: usize, dados: &[u8]) -> Result<(), Falha> {
        self.indice.resize(em, 0);
        self.indice.extend_from_slice(dados);
        Ok(())
    }
    fn apaga_indice(&mut self) -> Result<(), Falha> {
        self.indice.clear();
        Ok(())
    }
    fn descarta_snapshots(&mut self) -> Result<(), Falha> {
        self.volume.larga_retratos().map_err(|_| Falha::Io)
    }
}

struct Auditoria;

impl Audit for Auditoria {
    fn record(&mut self, _: &Record<'_>) -> bool {
        true
    }
}

/// O que um pedido produz.
#[derive(Default)]
pub(crate) struct Visto {
    pub passos: Vec<PassoFeito>,
    pub confirmacoes: Vec<Confirmacao>,
    pub perguntas: Vec<Confirmacao>,
    pub planos: Vec<PlanoRecebido>,
    pub cartoes: Vec<String>,
    pub texto: Vec<u8>,
    pub fim: Option<Fim>,
    /// O que os modelos disseram, para o diagnóstico.
    pub leituras: Vec<String>,
}

pub(crate) struct Falso {
    pub oie: Box<dyn Oie>,
    pub volume: Volume,
    pub memoria: Memoria<Pasta>,
    pub politica: Core<'static>,
    pub paginas: BTreeMap<String, String>,
    pub maquina: Maquina,
    /// Dias desde 1970-01-01.
    pub hoje: i32,
    /// Nanossegundos do relógio monotônico (virtual: só as esperas andam).
    pub agora: u64,
    pub faixa: Usuario,
    pub pergunta: Usuario,
    pub visto: Visto,
    /// O texto do formulário aberto e a resposta já decidida.
    aberta: Option<bool>,
    autorizacoes: u64,
    aneis: [VecDeque<Evento>; 2],
    paginas_vistas: u32,
    ponte: ai_exec::ponte::Ponte,
}

impl Falso {
    pub fn novo(oie: Box<dyn Oie>, hoje: i32) -> Result<Self, String> {
        let volume = Volume::novo()?;
        let pasta = Pasta {
            segmentos: BTreeMap::new(),
            config: Vec::new(),
            indice: Vec::new(),
            volume: volume.clone(),
        };
        let memoria = Memoria::abre(pasta, i64::from(hoje) * DIA_NS)
            .map_err(|e| format!("memória: {:?}", e.0))?;
        Ok(Self {
            oie,
            volume,
            memoria,
            politica: Core::new(policyd::factory()),
            paginas: BTreeMap::new(),
            maquina: Maquina::default(),
            hoje,
            agora: 1_000_000_000,
            faixa: Box::new(|_| true),
            pergunta: Box::new(|_| true),
            visto: Visto::default(),
            aberta: None,
            autorizacoes: 100,
            aneis: Default::default(),
            paginas_vistas: 0,
            ponte: ai_exec::ponte::Ponte::nova(),
        })
    }

    /// A hora de parede: as 14h do dia.
    pub fn parede(&self) -> i64 {
        i64::from(self.hoje) * DIA_NS + DIA_NS / 24 * 14
    }

    fn segundos(&self) -> u64 {
        u64::try_from(self.parede() / 1_000_000_000).unwrap_or(0)
    }

    fn ultimo(&mut self, ferramenta: &str) -> Option<&mut PassoFeito> {
        self.visto
            .passos
            .iter_mut()
            .rev()
            .find(|p| p.ferramenta == ferramenta)
    }

    fn web(&mut self, url: &str, saida: &mut Vec<u8>) -> u64 {
        let erro = |saida: &mut Vec<u8>, e: u8| {
            saida.extend([e, 0, 0, 0, 0, 0, 0, 0]);
            1 << 62
        };
        if !url.starts_with("https://") {
            return erro(saida, 0);
        }
        let Some(texto) = self.paginas.get(url).cloned() else {
            return erro(saida, 2);
        };
        self.paginas_vistas += 1;
        let nome = format!("web/pagina-{:016x}.txt", self.paginas_vistas);
        // Como o `fetchd`: o arquivo nasce `External`.
        if self
            .volume
            .poe(&nome, &texto, Labels::EXTERNAL.bits())
            .is_err()
        {
            return erro(saida, 9);
        }
        let mut corpo = [0u8; 2560];
        let Ok(mut w) = Writer::new(&mut corpo, 16) else {
            return erro(saida, 9);
        };
        if w.string(&nome, 255).is_err() || w.string("", 2048).is_err() {
            return erro(saida, 9);
        }
        let n = w.finish();
        saida.extend_from_slice(&corpo[..n]);
        0
    }

    fn servico(
        &mut self,
        f: &'static Ferramenta,
        corpo: &[u8],
        resgatada: bool,
        saida: &mut Vec<u8>,
    ) -> Result<u64, Queda> {
        let mut resposta = vec![0; 4096];
        match f.interface {
            "optimus.fs.Files@1" => {
                let textos = Textos::default();
                let agora = self.segundos();
                let mut s = Ferramentas::novas(&self.volume, resgatada, agora, &textos);
                let e = fio_arquivos::Entrada {
                    rotulo: f.rotulo,
                    badge: EXEC,
                    corpo,
                    caps: &[],
                };
                let d = fio_arquivos::despacha_files(&mut s, 2, &e, &mut resposta, &mut [])
                    .ok_or(Queda::SemResposta)?;
                saida.extend_from_slice(&resposta[..d.corpo]);
                Ok(d.rotulo)
            }
            "optimus.memory.Memory@1" => {
                let autorizacao = corpo
                    .first_chunk()
                    .filter(|_| resgatada && servico::autorizada(f.rotulo & 0xFFFF).is_some())
                    .map(|a| u64::from_le_bytes(*a));
                let e = EntradaMemoria {
                    rotulo: f.rotulo,
                    badge: EXEC,
                    corpo,
                    caps: &[],
                };
                let agora = self.parede();
                let d = servico::atende(
                    &mut self.memoria,
                    agora,
                    autorizacao,
                    None,
                    &e,
                    &mut resposta,
                )
                .ok_or(Queda::SemResposta)?;
                saida.extend_from_slice(&resposta[..d.corpo]);
                Ok(d.rotulo)
            }
            "optimus.sys.Status@1" => {
                let mut s = fio_estado::Retrato(self.maquina);
                let e = fio_estado::Entrada {
                    rotulo: f.rotulo,
                    badge: EXEC,
                    corpo,
                    caps: &[],
                };
                let d = fio_estado::despacha_status(&mut s, 0, &e, &mut resposta, &mut [])
                    .ok_or(Queda::SemResposta)?;
                saida.extend_from_slice(&resposta[..d.corpo]);
                Ok(d.rotulo)
            }
            "optimus.time.Clock@1" => {
                let mut w = Writer::new(&mut resposta, 32).map_err(|_| Queda::SemResposta)?;
                let utc = self.parede().cast_unsigned();
                w.u64(utc).map_err(|_| Queda::SemResposta)?;
                w.u64(self.agora).map_err(|_| Queda::SemResposta)?;
                w.u64(1_000_000).map_err(|_| Queda::SemResposta)?;
                w.u8(1).map_err(|_| Queda::SemResposta)?;
                let n = w.finish();
                saida.extend_from_slice(&resposta[..n]);
                Ok(0)
            }
            "optimus.ui.Ui@1" => Ok(0),
            "optimus.web.Web@1" => {
                if !resgatada {
                    saida.extend([1, 0, 0, 0, 0, 0, 0, 0]);
                    return Ok(1 << 62);
                }
                let url = argumentos(f, corpo)
                    .into_iter()
                    .find(|a| a.0 == "url")
                    .map(|a| a.1)
                    .unwrap_or_default();
                Ok(self.web(&url, saida))
            }
            _ => Err(Queda::Ausente),
        }
    }
}

/// Os parâmetros de texto e inteiro do corpo de uma chamada (ADR 0033).
pub(crate) fn argumentos(f: &Ferramenta, corpo: &[u8]) -> Vec<(String, String)> {
    let medida = |t: &Tipo| match t {
        Tipo::Bool | Tipo::U8 => (1, 1),
        Tipo::Texto(_) => (4, 8),
        Tipo::Enum { bytes, .. } | Tipo::Bits { bytes, .. } => {
            (usize::from(*bytes), usize::from(*bytes))
        }
        _ => (8, 8),
    };
    // A cabeça vem antes dos textos: o leitor precisa do tamanho dela.
    let mut em = 0usize;
    let posicoes: Vec<(usize, usize)> = f
        .params
        .iter()
        .map(|p| {
            let (alinha, tamanho) = medida(&p.tipo);
            let aqui = em.next_multiple_of(alinha);
            em = aqui + tamanho;
            (aqui, tamanho)
        })
        .collect();
    // Um leitor só, na ordem: ele exige os textos em sequência.
    let Ok(mut leitor) = Reader::new(corpo, em) else {
        return Vec::new();
    };
    let mut saida = Vec::new();
    for (p, (aqui, tamanho)) in f.params.iter().zip(posicoes) {
        let valor = match &p.tipo {
            Tipo::Texto(max) => {
                let max = usize::try_from(*max).unwrap_or(0);
                leitor.seek(aqui);
                leitor.string(max).ok().map(String::from)
            }
            _ => corpo.get(aqui..aqui + tamanho).map(|b| {
                let mut n = [0; 8];
                n[..b.len()].copy_from_slice(b);
                u64::from_le_bytes(n).to_string()
            }),
        };
        if p.do_plano() {
            saida.push((p.nome.to_string(), valor.unwrap_or_default()));
        }
    }
    saida
}

impl Mundo for Falso {
    fn agora(&mut self) -> u64 {
        self.agora
    }

    fn hoje(&mut self) -> Option<i32> {
        Some(self.hoje)
    }

    fn dorme(&mut self, ns: u64) {
        self.agora += ns;
    }

    fn cancelado(&mut self) -> bool {
        false
    }

    fn autoriza(&mut self, p: &Passo<'_>) -> Result<Bilhete, Negativa> {
        self.autorizacoes += 1;
        let args =
            catalogo::ferramenta(p.ferramenta).map_or_else(Vec::new, |f| argumentos(f, p.corpo));
        self.visto.passos.push(PassoFeito {
            ferramenta: p.ferramenta.to_string(),
            risco: catalogo::ferramenta(p.ferramenta).map_or(Risco::R3, |f| f.risco),
            args,
            etiquetas: p.etiquetas.iter().fold(0, |a, b| a | b),
            contexto: p.contexto,
            negado: None,
            executado: None,
        });
        let passo = Step {
            caller: EXEC,
            request: p.numero.into(),
            tool: p.ferramenta,
            args: p.corpo,
            labels: p.etiquetas,
            context: p.contexto,
        };
        let r = self.politica.authorize(
            self.agora,
            &passo,
            self.autorizacoes,
            &User::NONE,
            &mut Auditoria,
        );
        let (auth, esperando) = match r {
            Ok(Outcome::Free) => (0, false),
            Ok(Outcome::Granted(a)) => (a, false),
            Ok(Outcome::Confirm(a)) => (a, true),
            Err(d) => {
                if let Some(u) = self.visto.passos.last_mut() {
                    u.negado = Some(format!("{d:?}"));
                }
                return Err(Negativa::Negado(d as u8));
            }
        };
        Ok(Bilhete { auth, esperando })
    }

    fn situacao(&mut self, auth: u64) -> Result<Bilhete, Negativa> {
        if self.politica.open() {
            let texto = self.politica.summary().unwrap_or_default().to_string();
            let sim = (self.faixa)(&texto);
            self.visto.confirmacoes.push(Confirmacao { texto, sim });
            let r = if sim { Ok(()) } else { Err(Denial::User) };
            self.politica.answered(self.agora, r, &mut Auditoria);
        }
        match self.politica.status(self.agora, EXEC, auth) {
            Ok(esperando) => Ok(Bilhete { auth, esperando }),
            Err(d) => {
                if let Some(u) = self.visto.passos.last_mut() {
                    u.negado = Some(format!("{d:?}"));
                }
                Err(Negativa::Negado(d as u8))
            }
        }
    }

    fn retrato(&mut self) -> Result<u64, Queda> {
        let agora = Some(self.segundos());
        self.volume
            .com(|v| v.ai_snapshot(sal, agora))
            .map_err(|_| Queda::SemResposta)
    }

    fn desfaz(&mut self, id: u64) -> Result<Volta, Queda> {
        let agora = Some(self.segundos());
        let pasta = optfs::files::USER_FOLDER;
        match self.volume.com(|v| v.ai_undo(sal, agora, id, pasta)) {
            Ok(_) => Ok(Volta::Feita),
            Err(optfs::StoreError::Fs(optfs::FsError::NotFound)) => Ok(Volta::Sumiu),
            Err(_) => Ok(Volta::Recusada),
        }
    }

    fn chama(
        &mut self,
        f: &'static Ferramenta,
        corpo: &[u8],
        saida: &mut Vec<u8>,
    ) -> Result<u64, Queda> {
        // Como o serviço de verdade: R2 e R3 só com o resgate aceito.
        let resgatada = matches!(f.risco, Risco::R2 | Risco::R3) && {
            let auth = corpo.first_chunk().map_or(0, |a| u64::from_le_bytes(*a));
            policyd::args_hash(corpo).is_some_and(|hash| {
                self.politica
                    .redeem(self.agora, auth, f.nome, &hash, EXEC, &mut Auditoria)
            })
        };
        let r = self.servico(f, corpo, resgatada, saida);
        let certo = matches!(r, Ok(rotulo) if rotulo >> 62 == 0);
        if let Some(p) = self.ultimo(f.nome) {
            // Uma página seguinte não apaga o sucesso da primeira.
            p.executado = Some(p.executado.unwrap_or(true) && certo);
        }
        r
    }

    fn ajustes(&mut self, dias: u32) -> Result<MemorySettings, Queda> {
        let config = self.memoria.config();
        let apagaria = self
            .memoria
            .apagaria(u16::try_from(dias).unwrap_or(0), self.parede());
        Ok(MemorySettings {
            recording: !config.pausada,
            days: config.dias.into(),
            erases: u32::try_from(apagaria).unwrap_or(u32::MAX),
        })
    }

    fn anota(&mut self, _: &'static str, _: u8, _: [u8; 32], _: Passou) {}

    fn inicia(&mut self, _: u32, t: Trabalho<'_>) -> Result<(), AiError> {
        let (modelo, registros) = match t {
            Trabalho::Planejar(contexto) => {
                let consulta = ai_planner::montagem::pedido(contexto)?;
                let mut fim = consulta.len().min(ai_planner::montagem::CONSULTA);
                while !consulta.is_char_boundary(fim) {
                    fim -= 1;
                }
                let (lembrancas, _, externos) = servico::lembra(
                    &self.memoria,
                    &consulta[..fim],
                    None,
                    LEMBRANCAS,
                    LEMBRANCAS_BYTES,
                );
                let r = modelos::planeja(&mut *self.oie, contexto, &lembrancas, externos)?;
                self.anota_plano(&r);
                (0, r)
            }
            Trabalho::Extrair {
                esquema,
                fonte,
                pergunta,
            } => {
                let r = modelos::le(&mut *self.oie, esquema, pergunta, fonte);
                let json: Vec<u8> = r
                    .iter()
                    .filter(|r| r.0 != FIM)
                    .flat_map(|r| r.1.clone())
                    .collect();
                self.visto
                    .leituras
                    .push(String::from_utf8_lossy(&json).into_owned());
                (1, r)
            }
        };
        self.aneis[modelo] = registros
            .into_iter()
            .map(|(k, c)| Evento::Registro(k, c))
            .collect();
        Ok(())
    }

    fn evento(&mut self, de: Modelo) -> Evento {
        self.aneis[usize::from(de == Modelo::Leitor)]
            .pop_front()
            .unwrap_or(Evento::Caiu)
    }

    fn interrompe(&mut self, _: Modelo, _: u32) {}

    fn larga(&mut self, de: Modelo) {
        self.aneis[usize::from(de == Modelo::Leitor)].clear();
    }

    fn mostra(&mut self, spec: &str) {
        match ohud::validate(spec.as_bytes()) {
            Ok(_) => self.visto.cartoes.push(spec.to_string()),
            Err(e) => self.visto.cartoes.push(format!("INVÁLIDO {e:?}: {spec}")),
        }
    }

    fn fecha(&mut self, _: &str) {}

    fn pergunta(&mut self, _: &str) {
        self.aberta = None;
    }

    fn resposta(&mut self) -> Option<Vec<u8>> {
        let sim = if let Some(s) = self.aberta {
            s
        } else {
            // O formulário é a última spec mostrada.
            let texto = self.visto.cartoes.last().cloned().unwrap_or_default();
            let sim = (self.pergunta)(&texto);
            self.visto.perguntas.push(Confirmacao { texto, sim });
            self.aberta = Some(sim);
            sim
        };
        let r = if sim { "Sim" } else { "Não" };
        Some(format!("{{\"resposta\":\"{r}\"}}").into_bytes())
    }

    fn escreve(&mut self, kind: u16, carga: &[u8]) {
        if kind == FIM {
            self.visto.fim = Fim::decodifica(carga);
        } else {
            // Um pedaço pode cortar um caractere: a decodificação é no fim.
            self.visto.texto.extend_from_slice(carga);
        }
    }

    fn registra(&mut self, episodio: &str, origem: Labels) {
        let agora = self.parede();
        let _ = self.memoria.registra(origem.bits(), episodio, agora);
    }
}

impl Falso {
    fn anota_plano(&mut self, registros: &[(u16, Vec<u8>)]) {
        let texto: Vec<u8> = registros
            .iter()
            .filter(|r| r.0 == oai::anel::PLANO)
            .flat_map(|r| r.1.clone())
            .collect();
        if texto.is_empty() {
            return;
        }
        let valido = ops::load(&texto, self.ponte.catalogo())
            .map_err(|e| e.to_string())
            .and_then(|p| self.ponte.confere(&p, true).map_err(|e| e.to_string()));
        self.visto.planos.push(PlanoRecebido {
            texto: String::from_utf8_lossy(&texto).into_owned(),
            valido,
        });
    }
}
