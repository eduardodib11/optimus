//! Os passos de um plano (ADR 0081, 0085 e 0086).
//!
//! Todo passo de ferramenta passa antes pelo `policyd`, e sem a resposta dele
//! não acontece. Uma ferramenta com efeito é chamada **uma vez**: se a resposta
//! se perde, ninguém sabe se a ação aconteceu, e o pedido para ali, sem tentar
//! de novo nem voltar ao planejador.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use ai_memory::MAX_DIAS;
use ai_memory::fio::MemorySettings;
use auditd::acoes::Fim as Desfecho;
use catalogo::Ferramenta;
use oai::anel::{FIM, Fim, Motivo, TEXTO};
use ojson::{Parser, Token};
use ops::{ArgValue, Data, Failed, Host, Labels, Record, SCHEMAS, Step, Type, Value};
use optcrypt::blake3::hash;

use crate::calc;
use crate::mundo::{
    Bilhete, Evento, Modelo, Mundo, Negativa, Passo, Queda, Trabalho, motivo_da_ia,
};
use crate::painel::{self, Cartao, corta, por_extenso};
use crate::ponte::{Chamada, MAX_TEXTO, Pagina, Ponte, Retorno, codifica, erro, tem_efeito};

const SEGUNDO: u64 = 1_000_000_000;
/// Prazo de um pedido, fora o tempo do usuário (ADR 0081, item 6).
pub const PRAZO: u64 = 120 * SEGUNDO;
/// Quanto se espera por uma resposta do usuário.
pub const ESPERA: u64 = 600 * SEGUNDO;
/// Quanto se espera pelo `FIM` de um modelo interrompido.
const DESPEDIDA: u64 = 3 * SEGUNDO;
/// Passo das esperas; um evento as encurta.
const RITMO: u64 = SEGUNDO / 10;
/// Quanto se espera por um serviço que não está no ar: o `svcmgr` põe de volta
/// em 100 ms um que caiu.
const VOLTA: u64 = 2 * SEGUNDO;
/// Intervalo entre duas versões do cartão.
const QUADRO: u64 = SEGUNDO / 5;
/// Bytes que as ferramentas e o leitor devolvem num pedido.
const MAX_DADOS: usize = 1024 * 1024;
/// Páginas de uma ferramenta.
/// A interface das ferramentas de arquivos no catálogo.
const ARQUIVOS: &str = "optimus.fs.Files@1";
const MAX_PAGINAS: usize = 1024;
/// Maior pergunta ao leitor (`string<512>`).
const MAX_PERGUNTA: usize = 512;

/// Por que um passo não deu certo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Parada {
    /// A ferramenta disse por quê: o planejador pode tentar outro caminho.
    Falhou(String),
    /// O pedido acaba aqui.
    Encerrado(String),
    /// O usuário cancelou.
    Cancelado,
}

impl core::fmt::Display for Parada {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Falhou(m) | Self::Encerrado(m) => f.write_str(m),
            Self::Cancelado => f.write_str("cancelado"),
        }
    }
}

/// Um passo com efeito que aconteceu.
pub struct Feito {
    /// A ferramenta.
    pub ferramenta: String,
    /// O primeiro argumento.
    pub sobre: String,
    /// A origem do passo.
    pub origem: Labels,
    /// O plano que o deu.
    plano: u32,
    marca: Marca,
}

/// Um passo com efeito em poucos bytes: um plano pode dar 512.
struct Marca {
    /// A ferramenta e os argumentos, sem a origem, que muda de um plano para o
    /// outro.
    chamada: [u8; 32],
    /// Aquilo em que ele mexe: o arquivo e, se foi movido, o destino.
    alvos: [[u8; 32]; 2],
}

impl Marca {
    fn nova(f: &Ferramenta, step: &Step<'_>) -> Result<Self, String> {
        let mut chamada = codifica(f, &step.args, Labels::NONE, 0)?.corpo;
        chamada.extend_from_slice(f.nome.as_bytes());
        let alvo = |i: usize| match step.args.get(i).map(|a| &a.value) {
            Some(ArgValue::Value(v)) => hash(por_extenso(v, usize::MAX).as_bytes()),
            _ => [0; 32],
        };
        let destino = usize::from(f.nome == "files.move");
        Ok(Self {
            chamada: hash(&chamada),
            alvos: [alvo(0), alvo(destino)],
        })
    }

    fn mexe_no_mesmo(&self, outra: &Self) -> bool {
        self.alvos.iter().any(|a| outra.alvos.contains(a))
    }
}

/// O que um pedido acumula, de um plano para o outro.
pub struct Estado {
    /// O número que o roteador deu.
    pub numero: u32,
    /// O número daqui, que não recomeça se o roteador reinicia.
    pub ordem: u32,
    /// Quantos planos já rodaram.
    pub planos: u32,
    /// O que dado externo já decidiu no que os planos mudaram (`ops::Env`).
    pub mudado: Labels,
    /// O cartão dele.
    pub cartao: Cartao,
    /// Os passos com efeito já dados.
    pub feitos: Vec<Feito>,
    /// O que os passos devolveram, pelo nome no plano.
    pub valores: Vec<(String, Value)>,
    /// A ferramenta do último passo.
    pub ultima: String,
    /// Algum passo leu ou mudou a memória: o pedido não vira episódio, senão a
    /// cópia sobreviveria a um `memory.forget` (ADR 0087, item 10).
    pub usou_memoria: bool,
    /// Algum passo pediu para esquecer: a conversa em RAM também sai, para o
    /// que foi apagado não voltar numa resposta.
    pub esqueceu: bool,
    /// O plano listou a memória: o `ui.show` diz também se as conversas são
    /// gravadas e por quanto tempo.
    listou: bool,
    /// O plano que já pediu o snapshot dos arquivos.
    retratado: Option<u32>,
    /// O snapshot desse plano.
    retrato: u64,
    /// O que o usuário desfaz: o primeiro snapshot do pedido depois do qual
    /// um arquivo mudou (ou pode ter mudado), e se dado de fora decidiu algo.
    pub desfaz: Option<(u64, bool)>,
    prazo: u64,
    perguntas: u32,
    lidos: usize,
    mostrado: u64,
}

impl Estado {
    /// O estado de um pedido que começa em `agora`.
    #[must_use]
    pub fn novo(numero: u32, ordem: u32, agora: u64) -> Self {
        Self {
            numero,
            ordem,
            planos: 0,
            usou_memoria: false,
            esqueceu: false,
            listou: false,
            mudado: Labels::NONE,
            cartao: Cartao::novo(ordem),
            feitos: Vec::new(),
            valores: Vec::new(),
            ultima: String::new(),
            retratado: None,
            retrato: 0,
            desfaz: None,
            prazo: agora.saturating_add(PRAZO),
            perguntas: 0,
            lidos: 0,
            mostrado: agora,
        }
    }

    /// O pedido ainda pode seguir?
    ///
    /// # Errors
    ///
    /// Cancelado, ou sem tempo.
    pub fn segue<M: Mundo>(&self, mundo: &mut M) -> Result<(), Parada> {
        if mundo.cancelado() {
            return Err(Parada::Cancelado);
        }
        if mundo.agora() >= self.prazo {
            let segundos = PRAZO / SEGUNDO;
            let motivo = format!("o pedido passou de {segundos} segundos");
            return Err(Parada::Encerrado(motivo));
        }
        Ok(())
    }

    /// Mostra o cartão; `ja` falso, só se o anterior não é recente.
    pub fn pinta<M: Mundo>(&mut self, mundo: &mut M, ja: bool) {
        let agora = mundo.agora();
        if ja || agora.saturating_sub(self.mostrado) >= QUADRO {
            self.mostrado = agora;
            mundo.mostra(&self.cartao.spec());
        }
    }

    /// Lê o anel de um modelo até o `FIM` e entrega os outros registros a
    /// `recebe`. Se o pedido não pode mais seguir, o modelo é interrompido.
    ///
    /// # Errors
    ///
    /// [`Parada`]; `Falhou` se o modelo caiu.
    pub fn ouve<M: Mundo>(
        &self,
        mundo: &mut M,
        de: Modelo,
        mut recebe: impl FnMut(&mut M, u16, &[u8]),
    ) -> Result<Fim, Parada> {
        loop {
            if let Err(p) = self.segue(mundo) {
                self.interrompe(mundo, de);
                return Err(p);
            }
            match mundo.evento(de) {
                Evento::Registro(FIM, carga) => {
                    return Fim::decodifica(&carga).ok_or_else(|| caiu(mundo, de));
                }
                Evento::Registro(kind, carga) => recebe(mundo, kind, &carga),
                Evento::Nada => mundo.dorme(RITMO),
                Evento::Caiu => return Err(caiu(mundo, de)),
            }
        }
    }

    fn interrompe<M: Mundo>(&self, mundo: &mut M, de: Modelo) {
        mundo.interrompe(de, self.numero);
        let ate = mundo.agora().saturating_add(DESPEDIDA);
        while mundo.agora() < ate {
            match mundo.evento(de) {
                Evento::Registro(FIM, _) => return,
                Evento::Registro(..) => {}
                Evento::Nada => mundo.dorme(RITMO),
                Evento::Caiu => break,
            }
        }
        mundo.larga(de);
    }

    /// Espera o usuário; o tempo dele não conta no prazo do pedido.
    fn espera<M: Mundo, T>(
        &mut self,
        mundo: &mut M,
        mut pronto: impl FnMut(&mut M) -> Result<Option<T>, Parada>,
    ) -> Result<T, Parada> {
        let inicio = mundo.agora();
        let r = loop {
            if mundo.cancelado() {
                break Err(Parada::Cancelado);
            }
            match pronto(mundo) {
                Ok(Some(v)) => break Ok(v),
                Ok(None) => {}
                Err(p) => break Err(p),
            }
            if mundo.agora().saturating_sub(inicio) >= ESPERA {
                let motivo = "você não respondeu em 10 minutos";
                break Err(Parada::Encerrado(motivo.to_string()));
            }
            mundo.dorme(RITMO);
        };
        let gasto = mundo.agora().saturating_sub(inicio);
        self.prazo = self.prazo.saturating_add(gasto);
        r
    }
}

fn caiu<M: Mundo>(mundo: &mut M, de: Modelo) -> Parada {
    mundo.larga(de);
    Parada::Falhou(String::from("o modelo parou no meio"))
}

/// O `Host` de um plano.
pub struct Execucao<'a, M> {
    /// O resto do sistema.
    pub mundo: &'a mut M,
    /// O catálogo.
    pub ponte: &'a Ponte,
    /// O pedido.
    pub estado: &'a mut Estado,
}

type Resultado = Result<Option<Value>, Failed<Parada>>;

/// A falha só depende dos argumentos e do que o sistema sabe.
fn limpa(error: Parada) -> Failed<Parada> {
    let labels = Labels::SYSTEM;
    Failed { error, labels }
}

/// A falha depende do que está gravado: sem dizer a origem, é `EXTERNAL`.
fn da_ferramenta(motivo: String) -> Failed<Parada> {
    let labels = Labels::NONE;
    let error = Parada::Falhou(motivo);
    Failed { error, labels }
}

fn negado(n: Negativa) -> Failed<Parada> {
    limpa(Parada::Encerrado(format!("negado: {}", n.motivo())))
}

/// A ferramenta muda algo nesta máquina? `web.fetch` tem efeito, porque o
/// pedido sai daqui, mas buscar a mesma página de novo não refaz mudança.
fn muda(f: &Ferramenta) -> bool {
    tem_efeito(f) && f.origem == catalogo::Origem::System
}

fn valor<'v>(step: &'v Step<'_>, nome: &str) -> Option<&'v Value> {
    let arg = step.args.iter().find(|a| a.name == nome)?;
    match &arg.value {
        ArgValue::Value(v) => Some(v),
        ArgValue::Schema(_) => None,
    }
}

fn texto<'v>(step: &'v Step<'_>, nome: &str) -> &'v str {
    match valor(step, nome).map(Value::data) {
        Some(Data::Text(t)) => t,
        _ => "",
    }
}

/// O primeiro argumento, para o usuário saber do que se trata.
fn sobre(step: &Step<'_>) -> String {
    let primeiro = step.args.iter().find_map(|a| match &a.value {
        ArgValue::Value(v) => Some(por_extenso(v, 80)),
        ArgValue::Schema(_) => None,
    });
    primeiro.unwrap_or_default()
}

impl<M: Mundo> Host for Execucao<'_, M> {
    type Error = Parada;

    fn step(&mut self, step: &Step<'_>) -> Resultado {
        self.estado.ultima = step.tool.to_string();
        self.estado.usou_memoria |= step.tool.starts_with("memory.");
        self.estado.esqueceu |= step.tool == "memory.forget";
        self.estado.listou |= step.tool == "memory.list";
        self.estado.segue(self.mundo).map_err(limpa)?;
        let alvo = sobre(step);
        let nome = match (step.tool, catalogo::ferramenta(step.tool)) {
            ("ui.show", _) => {
                if core::mem::take(&mut self.estado.listou) {
                    self.mostra_ajustes();
                }
                if let Some(v) = valor(step, "data") {
                    self.estado.cartao.mostra(texto(step, "panel"), v);
                }
                self.estado.pinta(self.mundo, false);
                return Ok(None);
            }
            ("ask_user", _) => "Pergunta a você",
            ("reader.extract", _) => "Lê o texto",
            (_, Some(f)) => f.desc,
            (outra, None) => outra,
        };
        let entre = if alvo.is_empty() { "" } else { ": " };
        self.estado.cartao.passo(&format!("{nome}{entre}{alvo}"));
        self.estado.pinta(self.mundo, false);
        let r = match (step.tool, catalogo::ferramenta(step.tool)) {
            ("ask_user", _) => self.pergunta(step),
            ("reader.extract", _) => self.extrai(step),
            (_, Some(f)) => self.ferramenta(f, step, &alvo),
            (_, None) => Err(limpa(Parada::Falhou("ferramenta desconhecida".to_string()))),
        };
        let situacao = match &r {
            Ok(_) => "feito".to_string(),
            Err(e) => match &e.error {
                Parada::Falhou(m) => format!("falhou: {m}"),
                p => p.to_string(),
            },
        };
        self.estado.cartao.situacao(&situacao);
        self.estado.pinta(self.mundo, false);
        r
    }

    fn bound(&mut self, name: &str, value: &Value) {
        self.estado.valores.retain(|v| v.0 != name);
        self.estado.valores.push((name.to_string(), value.clone()));
    }
}

impl<M: Mundo> Execucao<'_, M> {
    fn ferramenta(&mut self, f: &'static Ferramenta, step: &Step<'_>, alvo: &str) -> Resultado {
        let mut c =
            codifica(f, &step.args, step.labels(), 0).map_err(|m| limpa(Parada::Falhou(m)))?;
        let marca = Marca::nova(f, step).map_err(|m| limpa(Parada::Falhou(m)))?;
        if let Some(antes) = self.repetido(f, &marca) {
            // Um plano novo não refaz o que o anterior fez, mesmo que o modelo
            // não tenha visto.
            let error = Parada::Falhou("já foi feito neste pedido".to_string());
            let labels = step.labels().union(antes).union(Labels::SYSTEM);
            return Err(Failed { error, labels });
        }
        // O perfil só guarda o que o usuário afirma e confirma (ADR 0087, item
        // 5), e quem escreve o texto do plano é um modelo.
        if f.nome == "memory.save" {
            self.confirma_memoria(step)?;
        }
        // Pausar e mudar o prazo também pedem o sim (ADR 0098, item 2).
        let mut apaga = false;
        if matches!(f.nome, "memory.recording" | "memory.retention") {
            apaga = self.confirma_ajuste(f, step)?;
        }
        // Antes do número da autorização: é o hash que o `policyd` grava.
        let pedido = hash(&c.corpo);
        let auth = self.autoriza(f, step.context, &c)?;
        if auth != 0 {
            c.autoriza(auth);
        }
        if f.nome == "calc.eval" {
            let nome = |e| format!("{e:?}");
            return match calc::calcula(texto(step, "expression")) {
                Ok(t) => Ok(Some(Value::text(&t, Labels::NONE))),
                Err(e) => Err(da_ferramenta(crate::ponte::motivo(&nome(e)).to_string())),
            };
        }
        // Antes do primeiro passo de um plano que muda arquivos (ADR 0083,
        // item 5). Sem como desfazer, ele não acontece.
        if f.interface == ARQUIVOS && muda(f) && self.estado.retratado != Some(self.estado.planos) {
            self.estado.retrato = self.retrata()?;
            self.estado.retratado = Some(self.estado.planos);
        }
        let mut desfecho = None;
        let r = self.chama(f, step, c, &mut desfecho);
        if let Some(d) = desfecho {
            let etiquetas = step.labels().union(step.context).bits();
            self.mundo.anota(f.nome, etiquetas, pedido, d);
        }
        // O `forget` descarta os snapshots da IA, o deste plano junto: o
        // próximo passo em arquivos pede outro.
        // Um prazo mais curto também, se apaga alguma conversa.
        if f.nome == "memory.forget" || apaga {
            self.estado.retratado = None;
            self.estado.desfaz = None;
        }
        // Só uma recusa limpa garante que nada mudou.
        let recusado = matches!(&r, Err(e) if matches!(e.error, Parada::Falhou(_)));
        if f.interface == ARQUIVOS && muda(f) && !recusado {
            let de_fora = step.labels().contains(Labels::EXTERNAL);
            let (foto, antes) = self.estado.desfaz.unwrap_or((self.estado.retrato, false));
            self.estado.desfaz = Some((foto, antes || de_fora));
        }
        if r.is_ok() && muda(f) {
            self.estado.feitos.push(Feito {
                ferramenta: f.nome.to_string(),
                sobre: alvo.to_string(),
                origem: step.labels(),
                plano: self.estado.planos,
                marca,
            });
        }
        r
    }

    /// A origem do passo igual a este que um plano anterior deu, se nada mexeu
    /// na mesma coisa depois. Trocar o modo da tela outra vez não muda nada.
    fn repetido(&self, f: &Ferramenta, marca: &Marca) -> Option<Labels> {
        if f.nome == "ui.mode" {
            return None;
        }
        let mut antes = self.estado.feitos.iter().rev();
        let ultimo = antes.find(|a| a.marca.mexe_no_mesmo(marca))?;
        let igual = ultimo.marca.chamada == marca.chamada;
        (igual && ultimo.plano != self.estado.planos).then_some(ultimo.origem)
    }

    /// A autorização do passo; espera o usuário se a Faixa pergunta.
    pub(crate) fn autoriza(
        &mut self,
        f: &Ferramenta,
        contexto: Labels,
        c: &Chamada,
    ) -> Result<u64, Failed<Parada>> {
        let passo = Passo {
            numero: self.estado.numero,
            ferramenta: f.nome,
            corpo: &c.corpo,
            etiquetas: &c.etiquetas,
            contexto: contexto.bits(),
        };
        let Bilhete { auth, esperando } = self.mundo.autoriza(&passo).map_err(negado)?;
        if esperando {
            self.estado
                .cartao
                .situacao("esperando a sua confirmação na Faixa");
            self.estado.pinta(self.mundo, true);
            // Cancelar aqui não fecha a pergunta: sem este passo, o número que
            // o usuário liberar vence sem uso.
            self.estado
                .espera(self.mundo, |m| match m.situacao(auth) {
                    Ok(b) => Ok((!b.esperando).then_some(())),
                    Err(n) => Err(negado(n).error),
                })
                .map_err(limpa)?;
        }
        // O usuário pode ter cancelado enquanto a política respondia.
        self.estado.segue(self.mundo).map_err(limpa)?;
        Ok(auth)
    }

    /// Chama a ferramenta, página a página. `desfecho` fica vazio se nada foi
    /// tentado.
    fn chama(
        &mut self,
        f: &'static Ferramenta,
        step: &Step<'_>,
        mut c: Chamada,
        desfecho: &mut Option<Desfecho>,
    ) -> Resultado {
        let efeito = tem_efeito(f);
        let incerto = |motivo: &str| {
            if efeito {
                let motivo = format!("{motivo}: não sei se aconteceu, e não vou repetir");
                limpa(Parada::Encerrado(motivo))
            } else {
                da_ferramenta(motivo.to_string())
            }
        };
        let mut retorno = Retorno::novo(self.ponte, f);
        let mut saida = Vec::new();
        for _ in 0..MAX_PAGINAS {
            saida.clear();
            let rotulo = match self.liga_e_chama(f, &c.corpo, &mut saida)? {
                Ok(r) => r,
                Err(Queda::Ausente) => {
                    // Numa página seguinte, as anteriores já aconteceram.
                    desfecho.get_or_insert(Desfecho::Falhou(0));
                    let motivo = "o serviço não está disponível".to_string();
                    return Err(limpa(Parada::Falhou(motivo)));
                }
                Err(Queda::SemResposta) => {
                    *desfecho = Some(Desfecho::Incerto);
                    return Err(incerto("o serviço não respondeu"));
                }
            };
            *desfecho = Some(match rotulo >> 62 {
                0 => Desfecho::Feito,
                _ => Desfecho::Incerto,
            });
            self.conta(saida.len())?;
            // Os dois bits de cima do rótulo: 0 é sucesso; 1, o erro do contrato.
            let pagina = match rotulo >> 62 {
                0 => retorno.pagina(&saida),
                1 => match erro(f, &saida) {
                    Some(motivo) => {
                        let codigo = saida.first().map_or(0, |e| e.saturating_add(1));
                        *desfecho = Some(Desfecho::Falhou(codigo));
                        return Err(da_ferramenta(motivo));
                    }
                    None => None,
                },
                _ => None,
            };
            match pagina {
                None => {
                    *desfecho = Some(Desfecho::Incerto);
                    return Err(incerto("o serviço deu uma resposta fora do contrato"));
                }
                Some(Pagina::Fim) => return Ok(retorno.valor()),
                Some(Pagina::Demais) => {
                    let kib = MAX_TEXTO / 1024;
                    return Err(da_ferramenta(format!("o texto passa de {kib} KiB")));
                }
                Some(Pagina::Segue(cursor)) => {
                    self.estado.segue(self.mundo).map_err(limpa)?;
                    c = codifica(f, &step.args, step.labels(), cursor)
                        .map_err(|m| limpa(Parada::Falhou(m)))?;
                }
            }
        }
        Err(da_ferramenta(
            "o serviço devolveu páginas demais".to_string(),
        ))
    }

    /// Chama a ferramenta, e espera um serviço que está voltando. Repetir aqui
    /// não repete passo: com [`Queda::Ausente`], a chamada não saiu.
    pub(crate) fn liga_e_chama(
        &mut self,
        f: &'static Ferramenta,
        corpo: &[u8],
        saida: &mut Vec<u8>,
    ) -> Result<Result<u64, Queda>, Failed<Parada>> {
        let ate = self.mundo.agora().saturating_add(VOLTA);
        loop {
            let r = self.mundo.chama(f, corpo, saida);
            if r != Err(Queda::Ausente) || self.mundo.agora() >= ate {
                return Ok(r);
            }
            self.mundo.dorme(RITMO);
            self.estado.segue(self.mundo).map_err(limpa)?;
        }
    }

    /// Pede o snapshot, e espera o serviço de arquivos que está voltando: o
    /// passo ainda não saiu, então pedir de novo não repete nada.
    fn retrata(&mut self) -> Result<u64, Failed<Parada>> {
        let ate = self.mundo.agora().saturating_add(VOLTA);
        loop {
            if let Ok(foto) = self.mundo.retrato() {
                return Ok(foto);
            }
            if self.mundo.agora() >= ate {
                let motivo = "não consegui guardar o estado para desfazer";
                return Err(da_ferramenta(motivo.to_string()));
            }
            self.mundo.dorme(RITMO);
            self.estado.segue(self.mundo).map_err(limpa)?;
        }
    }

    /// Conta os dados recebidos: um plano em laço não enche a memória.
    fn conta(&mut self, bytes: usize) -> Result<(), Failed<Parada>> {
        self.estado.lidos += bytes;
        if self.estado.lidos > MAX_DADOS {
            let motivo = "o pedido leu dados demais".to_string();
            return Err(limpa(Parada::Encerrado(motivo)));
        }
        Ok(())
    }

    /// `ask_user`: um formulário de sim ou não, numa spec só dele.
    fn pergunta(&mut self, step: &Step<'_>) -> Resultado {
        let de_fora = step.labels().contains(Labels::EXTERNAL);
        let sim = self.pergunte(texto(step, "question"), de_fora)?;
        Ok(Some(Value::bool(sim, Labels::USER)))
    }

    /// Mostra o texto inteiro que o `memory.save` guardaria e espera o sim.
    fn confirma_memoria(&mut self, step: &Step<'_>) -> Result<(), Failed<Parada>> {
        let questao = format!("Quer que eu lembre disto?\n\n{}", texto(step, "text"));
        let de_fora = step.labels().contains(Labels::EXTERNAL);
        if self.pergunte(&questao, de_fora)? {
            return Ok(());
        }
        let motivo = String::from("você não quis que eu guardasse isso");
        Err(limpa(Parada::Encerrado(motivo)))
    }

    /// Pergunta antes de `memory.recording` e `memory.retention`, dizendo o
    /// que vale hoje; diz se a mudança apaga conversas. Sem mudança, não há o
    /// que perguntar.
    fn confirma_ajuste(&mut self, f: &Ferramenta, step: &Step<'_>) -> Result<bool, Failed<Parada>> {
        let prazo = f.nome == "memory.retention";
        let dias = if prazo {
            let n = match valor(step, "days").map(Value::data) {
                Some(Data::Number(n)) => painel::decimal(*n).parse::<u16>().ok(),
                _ => None,
            };
            let Some(n) = n.filter(|n| (1..=MAX_DIAS).contains(n)) else {
                let motivo = format!("o prazo é um número de dias, de 1 a {MAX_DIAS}");
                return Err(limpa(Parada::Falhou(motivo)));
            };
            u32::from(n)
        } else {
            0
        };
        let ligar = matches!(valor(step, "on").map(Value::data), Some(Data::Bool(true)));
        let hoje = self.ajustes(dias).map_err(|_| {
            let motivo = String::from("a memória não respondeu");
            limpa(Parada::Falhou(motivo))
        })?;
        let mudou = if prazo {
            hoje.days != dias
        } else {
            hoje.recording != ligar
        };
        if !mudou {
            return Ok(false);
        }
        let d = hoje.days;
        let questao = if prazo {
            let apaga = match hoje.erases {
                0 => String::new(),
                n => format!(
                    " Isso apaga agora {n} conversa(s) antiga(s), e o que a IA já fez nos \
                     arquivos não poderá mais ser desfeito."
                ),
            };
            format!("Guardar as conversas por {dias} dias? Hoje são {d} dias.{apaga}")
        } else if ligar {
            format!("Voltar a gravar as conversas? Elas ficam guardadas por {d} dias.")
        } else {
            format!(
                "Pausar a gravação das conversas? O que já está guardado continua lá até \
                 completar {d} dias."
            )
        };
        let de_fora = step.labels().contains(Labels::EXTERNAL);
        if self.pergunte(&questao, de_fora)? {
            return Ok(hoje.erases > 0);
        }
        let motivo = String::from("você não quis que eu mudasse isso");
        Err(limpa(Parada::Encerrado(motivo)))
    }

    /// O que vale hoje na memória, esperando o serviço que está voltando.
    fn ajustes(&mut self, dias: u32) -> Result<MemorySettings, Queda> {
        let ate = self.mundo.agora().saturating_add(VOLTA);
        loop {
            let r = self.mundo.ajustes(dias);
            if r != Err(Queda::Ausente) || self.mundo.agora() >= ate {
                return r;
            }
            self.mundo.dorme(RITMO);
        }
    }

    /// A linha do painel "o que você sabe sobre mim?" (ADR 0098, item 5). Sem
    /// resposta, o painel sai sem ela.
    fn mostra_ajustes(&mut self) {
        let Ok(a) = self.ajustes(0) else {
            return;
        };
        let grava = if a.recording { "ligada" } else { "pausada" };
        let linha = format!("{grava}; guardadas por {} dias", a.days);
        let v = Value::text(&linha, Labels::SYSTEM);
        self.estado.cartao.mostra("gravação das conversas", &v);
    }

    pub(crate) fn pergunte(
        &mut self,
        questao: &str,
        de_fora: bool,
    ) -> Result<bool, Failed<Parada>> {
        self.estado.perguntas += 1;
        let id = format!("pergunta-{}-{}", self.estado.ordem, self.estado.perguntas);
        self.mundo.pergunta(&format!("{id}/{}", painel::FORMULARIO));
        let spec = painel::pergunta(&id, questao, de_fora);
        self.mundo.mostra(&spec);
        let r = self.estado.espera(self.mundo, |m| {
            Ok(m.resposta().and_then(|v| painel::resposta(&v)))
        });
        self.mundo.fecha(&id);
        r.map_err(limpa)
    }

    /// `reader.extract`: o texto vai ao leitor isolado, e o que volta só entra
    /// se é o esquema pedido.
    fn extrai(&mut self, step: &Step<'_>) -> Resultado {
        let falhou = |m: &str| limpa(Parada::Falhou(m.to_string()));
        let esquema = step.args.iter().find_map(|a| match &a.value {
            ArgValue::Schema(r) => Some(*r),
            ArgValue::Value(_) => None,
        });
        let ordem = SCHEMAS.iter().position(|s| Some(s) == esquema);
        let (Some(esquema), Some(ordem)) = (esquema, ordem) else {
            return Err(falhou("esquema desconhecido"));
        };
        let fonte = valor(step, "source").map(|v| por_extenso(v, MAX_TEXTO));
        let fonte = fonte.unwrap_or_default();
        let pergunta = texto(step, "question");
        if fonte.trim().is_empty() {
            return Err(falhou("não há texto para ler"));
        }
        if pergunta.len() > MAX_PERGUNTA {
            return Err(falhou("a pergunta é longa demais"));
        }
        let trabalho = Trabalho::Extrair {
            esquema: ordem,
            fonte: corta(&fonte, MAX_TEXTO),
            pergunta,
        };
        let numero = self.estado.numero;
        let inicia = self.mundo.inicia(numero, trabalho);
        inicia.map_err(|e| falhou(&motivo_da_ia(e)))?;
        let mut json = Vec::new();
        let ouvido = self
            .estado
            .ouve(self.mundo, Modelo::Leitor, |_, kind, carga| {
                if kind == TEXTO && json.len() <= ojson::MAX_LEN {
                    json.extend_from_slice(carga);
                }
            });
        let fim = ouvido.map_err(limpa)?;
        self.conta(json.len())?;
        if fim.motivo != Motivo::Fim {
            return Err(falhou("o leitor não conseguiu ler o texto"));
        }
        let lido = registro(&json, esquema);
        lido.map(Some)
            .ok_or_else(|| falhou("o leitor respondeu fora do esquema"))
    }
}

/// O registro de um esquema, do JSON que o leitor escreve com os campos na
/// ordem.
fn registro(json: &[u8], esquema: &'static Record) -> Option<Value> {
    let mut p = Parser::new(json).ok()?;
    let token = p.next_token().ok()??;
    let v = le(&mut p, token, Type::Record(esquema))?;
    p.next_token().ok()?.is_none().then_some(v)
}

/// A recursão segue o tipo, que é fixo na imagem.
fn le(p: &mut Parser<'_>, token: Token<'_>, tipo: Type) -> Option<Value> {
    let de = Labels::AI;
    Some(match (tipo, token) {
        (Type::Text, Token::Str(s)) => Value::text(&s.chars().collect::<String>(), de),
        (Type::Date, Token::Str(s)) => {
            let t: String = s.chars().take(11).collect();
            Value::date(ops::parse_date(&t)?, de)
        }
        (Type::Bool, Token::Bool(b)) => Value::bool(b, de),
        (Type::Number, Token::Num(n)) => Value::number(n, de),
        (Type::List(item), Token::StartArray) => {
            let mut itens = Vec::new();
            loop {
                match p.next_token().ok()?? {
                    Token::EndArray => break,
                    t => itens.push(le(p, t, *item)?),
                }
            }
            Value::list(itens, de)
        }
        (Type::Record(r), Token::StartObject) => {
            let mut campos = Vec::new();
            for (nome, tipo) in r.fields {
                let Token::Key(k) = p.next_token().ok()?? else {
                    return None;
                };
                if !k.eq_str(nome) {
                    return None;
                }
                let t = p.next_token().ok()??;
                campos.push(le(p, t, *tipo)?);
            }
            let Token::EndObject = p.next_token().ok()?? else {
                return None;
            };
            Value::record(r, campos, de)
        }
        _ => return None,
    })
}
