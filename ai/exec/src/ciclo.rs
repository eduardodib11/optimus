//! O caminho de um pedido: planejar, conferir, executar e, se algo falha,
//! replanejar com a falha à vista (ADR 0081, itens 5 a 7).
//!
//! Quem diz que terminou é este módulo, pelo resultado dos passos. O modelo
//! nunca sabe mais do que [`Contexto`] deixa: de um valor que veio de fora, só
//! a forma (ADR 0085, item 7).

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::Write as _;

use auditd::acoes::Fim as Passou;
use optcrypt::blake3::hash;

use oai::anel::{Confianca, FIM, Fim, Forma, Motivo, PLANO, TEXTO};
use oai::contexto::{self, Especie, Registro};
use ops::{Catalog, Data, Env, Labels, Plan, Reason, Value};

use crate::executor::{Estado, Execucao, Feito, Parada};
use crate::mundo::{MAX_EPISODIO, Modelo, Mundo, Queda, Trabalho, motivo_da_ia};
use crate::painel::{corta, decimal, id_do_cartao, por_extenso};
use crate::ponte::{Chamada, Ponte, data_texto};

/// Pedidos que dá para desfazer: os snapshots que o `optfs` guarda
/// (ADR 0083, item 5).
const DESFAZIVEIS: usize = 8;
/// O que o cartão diz quando o pedido pode ser desfeito.
const VOLTAR: &str = " Para voltar atrás, diga \"desfazer\" na Conversa (F2).";
/// A ferramenta que devolve a pasta; nenhum plano a chama.
const DESFAZ: &str = "files.undo";
/// Bytes do pedido no cartão e na resposta do desfazer.
const TITULO: usize = 200;
/// Replanejamentos de um pedido.
pub(crate) const REPLANOS: usize = 3;
/// Falas lembradas, e quanto de cada uma.
const FALAS: usize = 6;
const FALA: usize = 1200;
/// Cartões que ficam na tela.
const CARTOES: usize = 3;
/// O que cabe de dados no contexto do planejador, junto do pedido.
const DADOS: usize = 3000;
/// O menor espaço para os dados, com um pedido longo.
const DADOS_MIN: usize = 400;
/// O que cabe dos passos já dados, além de [`DADOS`].
const FEITOS: usize = 1200;
/// Maior valor que o planejador vê; de um maior, só a forma.
const VALOR: usize = 1024;

/// O que fazer com um pedido.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tarefa {
    /// O roteador acha que é conversa.
    Conversa,
    /// Precisa de um plano, ou não se sabe.
    Planejar,
    /// O roteador já escreveu o plano.
    Plano(String),
    /// Desfazer o último pedido que mudou arquivos (T-889).
    Desfazer,
}

/// Um pedido do usuário.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pedido {
    /// O número que o roteador deu.
    pub numero: u32,
    /// O que o usuário escreveu.
    pub texto: String,
    /// O que fazer.
    pub tarefa: Tarefa,
}

/// Uma fala da conversa.
struct Fala {
    pedido: String,
    resposta: String,
    /// A origem da resposta.
    origem: Labels,
}

/// Um pedido que o usuário pode desfazer.
struct Desfazivel {
    foto: u64,
    /// O pedido e o título do cartão podem vir de fora.
    de_fora: bool,
    pedido: String,
}

/// Conduz os pedidos, um por vez.
pub struct Condutor {
    ponte: Ponte,
    falas: VecDeque<Fala>,
    cartoes: VecDeque<String>,
    /// Do mais antigo para o mais novo. Só em RAM: um `ai-exec` novo não
    /// sabe o que o anterior fez.
    desfaziveis: VecDeque<Desfazivel>,
    /// O número do último pedido, para os nomes no `cockpit`.
    ordem: u32,
}

impl Default for Condutor {
    fn default() -> Self {
        Self::novo()
    }
}

/// Como um pedido terminou.
struct Desfecho {
    motivo: Motivo,
    forma: Forma,
    confianca: Confianca,
    tokens: u32,
    /// A resposta do modelo, que já saiu em fluxo.
    dito: String,
    /// O que falta dizer: quem escreve é o `ai-exec`.
    resta: String,
    origem: Labels,
}

impl Desfecho {
    /// Um pedido que o próprio `ai-exec` responde.
    fn dito(resta: &str) -> Self {
        Self {
            motivo: Motivo::Fim,
            resta: String::from(resta),
            ..Self::falha("")
        }
    }

    fn falha(motivo: &str) -> Self {
        Self {
            motivo: Motivo::Falha,
            forma: Forma::Texto,
            confianca: Confianca::Nenhuma,
            tokens: 0,
            dito: String::new(),
            resta: format!("Não concluí: {motivo}."),
            origem: Labels::SYSTEM,
        }
    }

    /// O texto também conta algo que veio de `origem`.
    fn de(self, origem: Labels) -> Self {
        let origem = self.origem.union(origem);
        Self { origem, ..self }
    }

    fn da_parada(p: &Parada) -> Self {
        let falha = Self::falha(&p.to_string());
        match p {
            Parada::Cancelado => Self {
                motivo: Motivo::Cancelado,
                resta: String::from("Cancelado."),
                ..falha
            },
            _ => falha,
        }
    }
}

/// Como um plano terminou.
enum Fecho {
    Concluido,
    Parou(Desfecho),
    /// O planejador pode tentar de novo.
    Tenta(Falha),
}

/// O que deu errado na tentativa anterior.
struct Falha {
    especie: Especie,
    nome: String,
    motivo: String,
    origem: Labels,
}

/// Um plano que passou na conferência, com o dia que ela viu.
struct Conferido {
    plano: Plan,
    hoje: Option<i32>,
}

/// O que vai para a memória episódica (ADR 0087, item 4): o pedido, o plano
/// com o resultado de cada passo e a resposta.
fn episodio(pedido: &str, estado: &Estado, resposta: &str) -> String {
    let mut t = format!("Pedido: {}", corta(pedido, FALA));
    if let Some(titulo) = estado.cartao.titulo() {
        let _ = write!(t, "\nPlano: {titulo}");
        for (passo, situacao) in estado.cartao.linhas() {
            let _ = write!(t, "\n- {passo}: {situacao}");
        }
    }
    let _ = write!(t, "\nResposta: {}", corta(resposta, FALA));
    corta(&t, MAX_EPISODIO).to_string()
}

fn origem_de(bits: u8) -> Labels {
    match Labels::from_bits(bits) {
        Some(l) if l != Labels::NONE => l,
        _ => Labels::EXTERNAL,
    }
}

impl Condutor {
    /// Sem conversa ainda.
    #[must_use]
    pub fn novo() -> Self {
        Self::da_vida(1)
    }

    /// O condutor da `vida`-ésima partida do processo, a contar de 1. O que a
    /// anterior deixou na tela tem outro nome: a resposta a uma pergunta velha
    /// não vale para uma nova.
    #[must_use]
    pub fn da_vida(vida: u32) -> Self {
        Self {
            ponte: Ponte::nova(),
            falas: VecDeque::new(),
            cartoes: VecDeque::new(),
            desfaziveis: VecDeque::new(),
            ordem: vida.wrapping_sub(1) << 16,
        }
    }

    /// Atende um pedido até o fim. O anel do `cockpit` recebe sempre um `FIM`,
    /// e só um.
    pub fn atende<M: Mundo>(&mut self, mundo: &mut M, pedido: &Pedido) {
        self.ordem = self.ordem.wrapping_add(1);
        let agora = mundo.agora();
        let mut estado = Estado::novo(pedido.numero, self.ordem, agora);
        let d = match &pedido.tarefa {
            Tarefa::Plano(fonte) => self.comando(mundo, &mut estado, fonte),
            Tarefa::Desfazer => self.desfaz(mundo, &mut estado),
            _ => self.planeja(mundo, &mut estado, pedido),
        };
        if estado.cartao.tem_plano() {
            let certo = d.motivo == Motivo::Fim && d.forma == Forma::Plano;
            let resumo = if d.resta.is_empty() {
                "Não concluí a tarefa."
            } else {
                &d.resta
            };
            let volta = estado.desfaz.map_or("", |_| VOLTAR);
            estado.cartao.fecha(certo, &format!("{resumo}{volta}"));
            estado.pinta(mundo, true);
            self.cartoes.push_back(id_do_cartao(self.ordem));
            if self.cartoes.len() > CARTOES
                && let Some(velho) = self.cartoes.pop_front()
            {
                mundo.fecha(&velho);
            }
        }
        // O `forget` descartou os snapshots de antes dele.
        if estado.esqueceu {
            self.desfaziveis.clear();
        }
        if let Some((foto, de_fora)) = estado.desfaz {
            if self.desfaziveis.len() == DESFAZIVEIS {
                self.desfaziveis.pop_front();
            }
            self.desfaziveis.push_back(Desfazivel {
                foto,
                de_fora,
                pedido: corta(&pedido.texto, TITULO).to_string(),
            });
        }
        if !d.resta.is_empty() {
            let sep = if d.dito.is_empty() { "" } else { "\n\n" };
            for parte in format!("{sep}{}", d.resta).as_bytes().chunks(480) {
                mundo.escreve(TEXTO, parte);
            }
        }
        let fim = Fim {
            motivo: d.motivo,
            forma: d.forma,
            confianca: d.confianca,
            etiquetas: d.origem.bits(),
            tokens: d.tokens,
        };
        mundo.escreve(FIM, &fim.codifica());
        let resposta = if d.dito.is_empty() { d.resta } else { d.dito };
        if !estado.usou_memoria {
            let origem = d.origem.union(Labels::USER);
            mundo.registra(&episodio(&pedido.texto, &estado, &resposta), origem);
        }
        if estado.esqueceu {
            self.falas.clear();
            return;
        }
        self.falas.push_back(Fala {
            pedido: corta(&pedido.texto, FALA).to_string(),
            resposta: corta(&resposta, FALA).to_string(),
            origem: d.origem,
        });
        if self.falas.len() > FALAS {
            self.falas.pop_front();
        }
    }

    /// O usuário pediu para desfazer. Quem pergunta é a Faixa, com a hora do
    /// estado guardado: a pasta inteira volta, com o que mudou depois (ADR
    /// 0100, item 2).
    fn desfaz<M: Mundo>(&mut self, mundo: &mut M, estado: &mut Estado) -> Desfecho {
        const SUMIU: &str = "o estado de antes desse pedido não está mais guardado";
        let Some(u) = self.desfaziveis.back() else {
            return Desfecho::dito("Não há ação da IA em arquivos para desfazer.");
        };
        let (foto, pedido) = (u.foto, u.pedido.clone());
        let de_onde = if u.de_fora {
            Labels::USER.union(Labels::EXTERNAL)
        } else {
            Labels::USER
        };
        let hora = match mundo.quando(foto) {
            Ok(Some(hora)) => hora,
            Ok(None) => {
                self.desfaziveis.pop_back();
                return Desfecho::falha(SUMIU);
            }
            Err(_) => return Desfecho::falha("o serviço de arquivos não está disponível"),
        };
        let Some(f) = catalogo::ferramenta(DESFAZ) else {
            return Desfecho::falha("esta imagem não sabe desfazer");
        };
        // `undo_to(auth, snapshot, made)`: três campos de 8 bytes.
        let corpo = [0, foto, hora.cast_unsigned()].map(u64::to_le_bytes);
        let mut chamada = Chamada {
            corpo: corpo.concat(),
            etiquetas: alloc::vec![Labels::SYSTEM.bits(); 2],
        };
        // Antes do número da autorização: é o hash que o `policyd` grava.
        let pedido_hash = hash(&chamada.corpo);
        // O cartão leva a espera e o resultado à Tarefa.
        estado.cartao.plano("desfazer", Confianca::Nenhuma);
        estado.cartao.passo(&format!("Desfaz: \"{pedido}\""));
        let mut host = Execucao {
            mundo,
            ponte: &self.ponte,
            estado,
        };
        let mut saida = Vec::new();
        let r = host.autoriza(f, de_onde, &chamada).and_then(|auth| {
            chamada.autoriza(auth);
            host.liga_e_chama(f, &chamada.corpo, &mut saida)
        });
        let r = match r {
            Ok(r) => r,
            Err(p) => {
                host.estado.cartao.situacao(&p.error.to_string());
                return Desfecho::da_parada(&p.error);
            }
        };
        // Os dois bits de cima do rótulo: 0 é sucesso; 1, um `FilesError`.
        let (terminou, situacao, desfecho) = match (r.map(|r| r >> 62), saida.first()) {
            (Ok(0), _) => (
                Passou::Feito,
                "feito",
                Desfecho {
                    forma: Forma::Plano,
                    ..Desfecho::dito(&format!("Desfeito: \"{pedido}\"."))
                },
            ),
            // `NotFound`: saiu da fila enquanto a Faixa perguntava.
            (Ok(1), Some(1)) => (Passou::Falhou(2), "falhou", Desfecho::falha(SUMIU)),
            (Ok(_), codigo) => (
                Passou::Falhou(codigo.map_or(0, |c| c.saturating_add(1))),
                "falhou",
                Desfecho::falha("o serviço de arquivos recusou"),
            ),
            (Err(Queda::Ausente), _) => (
                Passou::Falhou(0),
                "falhou",
                Desfecho::falha("o serviço de arquivos não está disponível"),
            ),
            (Err(Queda::SemResposta), _) => (
                Passou::Incerto,
                "sem resposta",
                Desfecho::falha("o serviço de arquivos não respondeu: não sei se a pasta voltou"),
            ),
        };
        host.estado.cartao.situacao(situacao);
        mundo.anota(DESFAZ, de_onde.bits(), pedido_hash, terminou);
        if matches!(terminou, Passou::Feito | Passou::Falhou(2)) {
            self.desfaziveis.pop_back();
        }
        desfecho
    }

    /// Lê e confere um plano; nenhum passo rodou ainda.
    fn confere<M: Mundo>(
        &self,
        mundo: &mut M,
        fonte: &[u8],
        catalogo: Catalog<'_>,
    ) -> Result<Conferido, String> {
        let plano = ops::load(fonte, catalogo).map_err(|e| e.to_string())?;
        // Lido uma vez só: o `timed` pode cair entre a conferência e o plano.
        let hoje = mundo.hoje();
        let conferido = self.ponte.confere(&plano, hoje.is_some());
        conferido.map_err(|e| e.to_string())?;
        Ok(Conferido { plano, hoje })
    }

    /// Executa um plano conferido.
    fn executa<M: Mundo>(
        &self,
        mundo: &mut M,
        estado: &mut Estado,
        c: &Conferido,
        contexto: Labels,
    ) -> Fecho {
        let env = Env {
            context: contexto,
            world: estado.mudado,
            // Sem relógio, a conferência já recusou um plano com `today()`.
            today: c.hoje.unwrap_or(0),
        };
        estado.planos += 1;
        estado.ultima = String::from("plano");
        let catalogo = self.ponte.catalogo();
        let mut host = Execucao {
            mundo,
            ponte: &self.ponte,
            estado,
        };
        let Err(parou) = ops::run(&c.plano, catalogo, env, &mut host) else {
            return Fecho::Concluido;
        };
        estado.mudado = parou.world;
        match parou.reason {
            Reason::Host(p @ (Parada::Encerrado(_) | Parada::Cancelado)) => {
                Fecho::Parou(Desfecho::da_parada(&p).de(parou.labels))
            }
            Reason::Host(Parada::Falhou(motivo)) => Fecho::Tenta(Falha {
                especie: Especie::Falha,
                nome: estado.ultima.clone(),
                motivo,
                origem: parou.labels,
            }),
            _ => Fecho::Tenta(Falha {
                especie: Especie::Falha,
                nome: String::from("plano"),
                motivo: parou.to_string(),
                origem: parou.labels,
            }),
        }
    }

    /// Um comando do roteador: o plano saiu de um modelo de frase fixo, então
    /// não há a quem pedir outro.
    fn comando<M: Mundo>(&self, mundo: &mut M, estado: &mut Estado, fonte: &str) -> Desfecho {
        let c = match self.confere(mundo, fonte.as_bytes(), self.ponte.catalogo()) {
            Ok(p) => p,
            Err(e) => return Desfecho::falha(&format!("o comando deu um plano inválido ({e})")),
        };
        estado.cartao.plano(&c.plano.title, Confianca::Nenhuma);
        // O texto é do usuário; o resto da frase, do sistema.
        let contexto = Labels::USER.union(Labels::SYSTEM);
        match self.executa(mundo, estado, &c, contexto) {
            Fecho::Concluido => concluido(&c.plano, Confianca::Nenhuma, 0, contexto),
            Fecho::Parou(d) => com_feitos(d, estado),
            Fecho::Tenta(f) => com_feitos(Desfecho::falha(&f.motivo).de(f.origem), estado),
        }
    }

    fn planeja<M: Mundo>(&self, mundo: &mut M, estado: &mut Estado, pedido: &Pedido) -> Desfecho {
        let mut falha: Option<Falha> = None;
        let mut tokens = 0u32;
        for _ in 0..=REPLANOS {
            let contexto = self.contexto(pedido, estado, falha.as_ref());
            if let Err(e) = mundo.inicia(pedido.numero, Trabalho::Planejar(&contexto.bytes)) {
                let mut motivo = motivo_da_ia(e);
                if e == oai::servidor::AiError::Unavailable {
                    motivo.push_str(" (os comandos do sistema continuam funcionando)");
                }
                return com_feitos(Desfecho::falha(&motivo), estado);
            }
            let (mut dito, mut plano) = (Vec::new(), Vec::new());
            let ouvido = estado.ouve(mundo, Modelo::Planejador, |mundo, kind, carga| match kind {
                TEXTO => {
                    mundo.escreve(TEXTO, carga);
                    if dito.len() <= FALA {
                        dito.extend_from_slice(carga);
                    }
                }
                // Um byte a mais basta para o leitor do OPS recusar.
                PLANO if plano.len() <= ops::MAX_PLAN_LEN => plano.extend_from_slice(carga),
                _ => {}
            });
            let dito = String::from_utf8_lossy(&dito).into_owned();
            let fim = match ouvido {
                Ok(f) => f,
                Err(p) => {
                    let mut d = Desfecho::da_parada(&p);
                    if !dito.is_empty() {
                        // Sem o `FIM`, não se sabe que lembranças ele leu.
                        d = d.de(Labels::AI.union(Labels::EXTERNAL));
                    }
                    return com_feitos(Desfecho { dito, ..d }, estado);
                }
            };
            tokens = tokens.saturating_add(fim.tokens);
            // Tudo o que o modelo leu: o que foi daqui e a memória, que só ele
            // vê.
            let lido = contexto.origem.union(origem_de(fim.etiquetas));
            let origem = lido.union(Labels::AI);
            if fim.forma == Forma::Texto && matches!(fim.motivo, Motivo::Fim | Motivo::Limite) {
                return Desfecho {
                    motivo: fim.motivo,
                    forma: Forma::Texto,
                    confianca: fim.confianca,
                    tokens,
                    dito,
                    resta: String::new(),
                    origem,
                };
            }
            if fim.motivo != Motivo::Fim {
                let d = Desfecho::falha("o modelo não conseguiu responder").de(origem);
                return com_feitos(Desfecho { tokens, dito, ..d }, estado);
            }
            // Um plano do modelo não apaga de vez (ADR 0102).
            let c = match self.confere(mundo, &plano, self.ponte.catalogo_do_modelo()) {
                Ok(c) => c,
                Err(motivo) => {
                    falha = Some(Falha {
                        especie: Especie::ErroPlano,
                        nome: String::new(),
                        motivo,
                        origem,
                    });
                    continue;
                }
            };
            estado.cartao.plano(&c.plano.title, fim.confianca);
            match self.executa(mundo, estado, &c, lido) {
                Fecho::Concluido => return concluido(&c.plano, fim.confianca, tokens, origem),
                Fecho::Parou(d) => {
                    return com_feitos(Desfecho { tokens, ..d }, estado);
                }
                Fecho::Tenta(f) => falha = Some(f),
            }
        }
        let d = match falha {
            Some(f) if f.especie == Especie::Falha => Desfecho::falha(&f.motivo).de(f.origem),
            _ => Desfecho::falha("o modelo não escreveu um plano válido"),
        };
        com_feitos(Desfecho { tokens, ..d }, estado)
    }

    /// O que o planejador vê (ADR 0085, item 7).
    fn contexto(&self, pedido: &Pedido, estado: &Estado, falha: Option<&Falha>) -> Contexto {
        let criticas = u8::from(pedido.tarefa != Tarefa::Conversa);
        let sobra = DADOS.saturating_sub(pedido.texto.len()).max(DADOS_MIN);
        let mut c = Contexto::novo(criticas, sobra);
        for f in &self.falas {
            c.poe(Especie::Usuario, Labels::USER, "", &f.pedido);
            // Uma resposta com dado de fora não volta ao modelo.
            if !f.origem.contains(Labels::EXTERNAL) {
                c.poe(Especie::Assistente, f.origem, "", &f.resposta);
            }
        }
        c.poe(Especie::Pedido, Labels::USER, "", &pedido.texto);
        if let Some(f) = falha {
            c.dado(f.especie, f.origem, &f.nome, corta(&f.motivo, 300), 0);
        }
        c.feitos(&estado.feitos);
        // Os últimos valores são os que mais importam.
        for (nome, v) in estado.valores.iter().rev() {
            c.valor(nome, v);
        }
        c
    }
}

/// `origem` é a do plano: o título é do modelo.
fn concluido(plano: &Plan, confianca: Confianca, tokens: u32, origem: Labels) -> Desfecho {
    Desfecho {
        motivo: Motivo::Fim,
        forma: Forma::Plano,
        confianca,
        tokens,
        dito: String::new(),
        resta: format!("Concluído: {}.", corta(&plano.title, 200)),
        origem: origem.union(Labels::SYSTEM),
    }
}

/// Um pedido que não terminou diz o que ele já mudou. Se dado de fora decidiu
/// uma mudança, a conta, mesmo zero, também veio dele.
fn com_feitos(d: Desfecho, estado: &Estado) -> Desfecho {
    let quem = estado
        .feitos
        .iter()
        .fold(estado.mudado, |o, f| o.union(f.origem));
    let mut d = d.de(quem);
    let aviso = match estado.feitos.len() {
        0 => return d,
        1 => String::from(" Uma mudança já tinha sido feita."),
        n => format!(" {n} mudanças já tinham sido feitas."),
    };
    d.resta.push_str(&aviso);
    d
}

/// Um dado e o que o planejador escreve em volta dele.
fn custo(nome: &str, texto: &str) -> usize {
    nome.len() + texto.len() + 40
}

/// Os bytes de `oai::contexto` e a origem do que o modelo lê neles.
struct Contexto {
    bytes: Vec<u8>,
    origem: Labels,
    sobra: usize,
}

impl Contexto {
    fn novo(criticas: u8, sobra: usize) -> Self {
        let mut bytes = alloc::vec![0; contexto::CABECA];
        // Limite 0: o do planejador.
        let _ = contexto::grava_cabeca(criticas, 0, &mut bytes);
        Self {
            bytes,
            origem: Labels::NONE,
            sobra,
        }
    }

    fn grava(&mut self, r: &Registro<'_>) {
        let antes = self.bytes.len();
        let tamanho = contexto::CABECA + r.nome.len() + r.texto.len() + 8;
        self.bytes.resize(antes + tamanho, 0);
        let n = contexto::grava(r, &mut self.bytes[antes..]).unwrap_or(0);
        self.bytes.truncate(antes + n);
        if n > 0 {
            self.origem = self.origem.union(origem_de(r.lida()));
        }
    }

    fn poe(&mut self, especie: Especie, origem: Labels, nome: &str, texto: &str) {
        self.grava(&Registro {
            especie,
            etiquetas: origem.bits(),
            nome,
            texto,
            tamanho: 0,
        });
    }

    /// Os passos já dados, com lugar próprio: um plano novo os repetiria se não
    /// soubesse deles. Dos que não couberem, vai a conta.
    fn feitos(&mut self, feitos: &[Feito]) {
        let sobra = core::mem::replace(&mut self.sobra, FEITOS);
        let registro = |f: &Feito| {
            if f.origem.contains(Labels::EXTERNAL) {
                (Especie::Forma, String::from("feito"), 1)
            } else {
                (Especie::Texto, format!("já feito: {}", f.sobre), 0)
            }
        };
        // Os últimos são os que mais importam, mas vão na ordem em que foram
        // dados: um arquivo criado e apagado não existe.
        let mut resta = FEITOS;
        let cabe = |f: &&Feito| {
            let custo = custo(&f.ferramenta, &registro(f).1);
            let coube = custo <= resta;
            resta = resta.saturating_sub(custo);
            coube
        };
        let fora = feitos.len() - feitos.iter().rev().take_while(cabe).count();
        if fora > 0 {
            let texto = format!("mais {fora} passos já feitos, que não cabem aqui");
            self.poe(Especie::Texto, Labels::SYSTEM, "feitos", &texto);
        }
        for f in &feitos[fora..] {
            let (especie, texto, tamanho) = registro(f);
            self.dado(especie, f.origem, &f.ferramenta, &texto, tamanho);
        }
        self.sobra = sobra;
    }

    /// Um dado, se ainda cabe.
    fn dado(
        &mut self,
        especie: Especie,
        origem: Labels,
        nome: &str,
        texto: &str,
        tamanho: usize,
    ) -> bool {
        let custo = custo(nome, texto);
        if custo > self.sobra {
            return false;
        }
        self.sobra -= custo;
        self.grava(&Registro {
            especie,
            etiquetas: origem.bits(),
            nome,
            texto,
            tamanho: u16::try_from(tamanho).unwrap_or(u16::MAX),
        });
        true
    }

    /// Um valor de um passo. O que veio de fora só mostra a forma, fora os
    /// números, as datas e os lógicos. O que não cabe inteiro também: o modelo
    /// tomaria o pedaço pelo todo, e gravaria só ele.
    fn valor(&mut self, nome: &str, v: &Value) {
        let de = v.labels();
        let fora = de.contains(Labels::EXTERNAL);
        let (tipo, tamanho) = match v.data() {
            Data::Text(t) => ("texto", t.chars().count()),
            Data::Number(_) => ("numero", 1),
            Data::Bool(_) => ("logico", 1),
            Data::Date(_) => ("data", 1),
            Data::List(itens) => ("lista", itens.len()),
            Data::Record(r, campos) => (r.name, campos.len()),
        };
        let simples = match v.data() {
            Data::Number(n) => Some(decimal(*n)),
            Data::Bool(b) => Some(b.to_string()),
            Data::Date(d) => Some(data_texto(*d)),
            _ => None,
        };
        // Um inteiro de 19 dígitos ou o ano 10000 não são valores do OPS.
        let coube = match simples.filter(|t| t.trim_start_matches('-').len() <= 18) {
            Some(t) => self.dado(Especie::Valor, de, nome, &t, 0),
            None if fora => false,
            None => {
                let t = por_extenso(v, usize::MAX);
                t.len() <= VALOR && self.dado(Especie::Texto, de, nome, &t, 0)
            }
        };
        if !coube {
            self.dado(Especie::Forma, de, nome, tipo, tamanho);
        }
    }
}
