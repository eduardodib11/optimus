//! O servidor `optimus.hud.Hud@1` (ADR 0077): recebe os tokens de leitura e a
//! spec, copia e valida com o `ohud` e entrega ao [`Cockpit`]. Também lê os
//! tokens `fluxo` da spec que está na tela.

use alloc::string::String;
use alloc::vec::Vec;

use cockpit::fontes::Fonte;
use cockpit::formulario::pergunta_do_assistente;
use cockpit::guardado::{Guardado, MAX_DADOS, MAX_SPEC, Painel};
use cockpit::modo::{Cockpit, Modo};
use ohud::token::{self, Snapshot};
use oidl_rt::Reader;
use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::svc::Session;
use ostd::time::{Duration, now_ns};
use ostd::vm::{Mapping, SELF};

use crate::hud_servidor::{self, Contexto, Hud, HudError, ID_FEED, ID_HUD};

/// O que o `ai-exec` põe no título de um painel com dado externo.
const MARCA_DE_FORA: &str = "conteúdo de fora";
/// Onde o objeto do cliente fica mapeado enquanto é copiado.
const SPEC_VA: u64 = 0x33_0000_0000;
/// Corpo do maior pedido: o `id` de `fechar`, com folga.
const PEDIDO: usize = 320;
/// Memória de todos os tokens guardados (a cota do `cockpit` é de 12 MiB).
const MEMORIA: usize = 2 * 1024 * 1024;
/// Intervalo entre leituras de um `fluxo` e depois de uma falha.
const LEITURA_NS: u64 = 1_000_000_000;
const FALHA_NS: u64 = 5_000_000_000;
/// Prazo de um `ler`: o provedor não segura a tela.
const PRAZO_NS: u64 = 50_000_000;
/// Resposta do `ler`: o tamanho do vetor e até 4096 bytes.
const RESPOSTA: usize = 4104;

/// Uma capability de endpoint, apagada ao sair.
struct Endpoint(Handle);

impl Drop for Endpoint {
    fn drop(&mut self) {
        let _ = ostd::cap::delete(self.0);
    }
}

/// Um token à espera da spec.
struct Pendente {
    nome: String,
    dados: Option<Snapshot>,
    feed: Option<Endpoint>,
    /// O token como veio, para guardar com o painel (T-919).
    bruto: Option<Vec<u8>>,
}

/// Um `fluxo` de uma spec viva.
struct Fluxo {
    spec: String,
    nome: String,
    ep: Endpoint,
    cursor: u64,
    proximo: u64,
}

/// O endpoint provido, o objeto `Reply` e os tokens.
pub struct Servidor {
    endpoint: Handle,
    reply: Handle,
    /// Quem entregou os `pendentes`.
    dono: u64,
    pendentes: Vec<Pendente>,
    fluxos: Vec<Fluxo>,
    /// As specs vivas como vieram.
    originais: Vec<Painel>,
    /// Numera as entregas, para saber quando gravar de novo.
    versao: u32,
}

struct Atende<'a> {
    cockpit: &'a mut Cockpit,
    dono: &'a mut u64,
    pendentes: &'a mut Vec<Pendente>,
    fluxos: &'a mut Vec<Fluxo>,
    originais: &'a mut Vec<Painel>,
    versao: &'a mut u32,
    /// A capability de `fluxo` que fica guardada.
    guardada: Option<u64>,
    mudou: bool,
}

/// Uma cópia dos `len` bytes do objeto: o cliente pode continuar escrevendo.
fn copiar(obj: u64, len: u32, max: usize) -> Option<Vec<u8>> {
    let len = usize::try_from(len)
        .ok()
        .filter(|&n| (1..=max).contains(&n))?;
    let obj = Handle::from_raw(u32::try_from(obj).ok()?);
    let bytes = (len as u64).next_multiple_of(4096);
    // Sem `LAZY`: o `vm_map` recusa o objeto que poderia faltar (ADR 0079).
    let map = Mapping::new(SELF, obj, SPEC_VA, bytes, 0).ok()?;
    Some(map.bytes().get(..len)?.to_vec())
}

impl Atende<'_> {
    /// Guarda o token `nome` para a próxima spec deste cliente.
    fn guardar(&mut self, ctx: &Contexto, p: Pendente) -> Result<(), HudError> {
        if *self.dono != ctx.badge {
            self.pendentes.clear();
            *self.dono = ctx.badge;
        }
        self.pendentes.retain(|x| x.nome != p.nome);
        if self.pendentes.len() == ohud::MAX_SOURCES {
            return Err(HudError::Limit);
        }
        let memoria = |d: &Option<Snapshot>| d.as_ref().map_or(0, Snapshot::memory);
        let vivos: usize = self.cockpit.fontes.iter().map(|f| memoria(&f.dados)).sum();
        let esperando: usize = self.pendentes.iter().map(|x| memoria(&x.dados)).sum();
        if vivos + esperando + memoria(&p.dados) > MEMORIA {
            return Err(HudError::Limit);
        }
        self.pendentes.push(p);
        Ok(())
    }

    /// Larga os fluxos cujas specs saíram.
    fn esquecer(&mut self) {
        let fontes = &self.cockpit.fontes;
        self.fluxos
            .retain(|x| fontes.iter().any(|f| f.spec == x.spec && f.nome == x.nome));
    }
}

impl Hud for Atende<'_> {
    fn instantaneo(
        &mut self,
        ctx: &Contexto,
        nome: &str,
        dados: u64,
        len: u32,
    ) -> Result<(), HudError> {
        let bytes = copiar(dados, len, token::MAX_SNAPSHOT).ok_or(HudError::BadToken)?;
        let dados = token::decode(&bytes).map_err(|_| HudError::BadToken)?;
        self.guardar(
            ctx,
            Pendente {
                nome: String::from(nome),
                dados: Some(dados),
                feed: None,
                bruto: Some(bytes).filter(|b| b.len() <= MAX_DADOS),
            },
        )
    }

    fn fluxo(&mut self, ctx: &Contexto, nome: &str, feed: u64) -> Result<(), HudError> {
        let ep = u32::try_from(feed).map_err(|_| HudError::BadToken)?;
        let ep = Handle::from_raw(ep);
        let serve = ostd::cap::info(ep).is_ok_and(|i| {
            i.object_type == ObjectType::Endpoint && i.rights.contains(Rights::SEND)
        });
        if !serve {
            return Err(HudError::BadToken);
        }
        // A partir daqui quem apaga a capability é o `Endpoint`.
        self.guardada = Some(feed);
        self.guardar(
            ctx,
            Pendente {
                nome: String::from(nome),
                dados: None,
                feed: Some(Endpoint(ep)),
                bruto: None,
            },
        )
    }

    fn mostrar(&mut self, ctx: &Contexto, spec: u64, len: u32) -> Result<(), HudError> {
        // Os tokens valem para esta spec, aceita ou não.
        let pendentes = if *self.dono == ctx.badge {
            core::mem::take(self.pendentes)
        } else {
            Vec::new()
        };
        let texto = copiar(spec, len, MAX_SPEC).ok_or(HudError::BadSpec)?;
        let spec = ohud::validate(&texto).map_err(|e| {
            ostd::debug::print_fmt(format_args!("cockpit: spec recusada ({e:?})"));
            HudError::BadSpec
        })?;
        let id = spec.id.clone();
        let citados: Vec<Pendente> = pendentes
            .into_iter()
            .filter(|p| spec.sources().contains(&p.nome))
            .collect();
        // Só o fato, para o `xtask` saber o que está na tela; nada do conteúdo.
        if pergunta_do_assistente(&id) {
            ostd::debug::print("cockpit: pergunta do assistente");
        }
        if texto
            .windows(MARCA_DE_FORA.len())
            .any(|w| w == MARCA_DE_FORA.as_bytes())
        {
            ostd::debug::print("cockpit: spec com conteúdo de fora");
        }
        self.cockpit.mostrar(spec);
        self.fluxos.retain(|x| x.spec != id);
        self.esquecer();
        *self.versao += 1;
        let mut original = Painel {
            id: id.clone(),
            spec: texto,
            dados: Vec::new(),
            versao: *self.versao,
        };
        let mut resta = MAX_DADOS;
        for mut p in citados {
            if let Some(b) = p.bruto.take().filter(|b| b.len() <= resta) {
                resta -= b.len();
                original.dados.push((p.nome.clone(), b));
            }
            self.cockpit.fontes.push(Fonte {
                spec: id.clone(),
                nome: p.nome.clone(),
                fluxo: p.feed.is_some(),
                dados: p.dados,
            });
            if let Some(ep) = p.feed {
                self.fluxos.push(Fluxo {
                    spec: id.clone(),
                    nome: p.nome,
                    ep,
                    cursor: 0,
                    proximo: 0,
                });
            }
        }
        let specs = &self.cockpit.specs;
        self.originais
            .retain(|o| o.id != id && specs.iter().any(|s| s.id == o.id));
        self.originais.push(original);
        self.mudou = true;
        Ok(())
    }

    fn sugerir(&mut self, _: &Contexto, texto: &str) -> Result<(), HudError> {
        // Só entra na barra: o clique nela preenche o campo, e o usuário envia.
        if !self.cockpit.sugerir(texto) {
            return Err(HudError::BadSpec);
        }
        self.mudou = true;
        Ok(())
    }

    fn fechar(&mut self, _: &Contexto, id: &str) -> Result<(), HudError> {
        if !self.cockpit.fechar(id) {
            return Err(HudError::BadSpec);
        }
        self.esquecer();
        self.mudou = true;
        Ok(())
    }
}

/// `ler(cursor)` no `Feed`: o cursor novo e os dados (vazios se nada mudou).
pub(crate) fn ler(s: &mut Session, ep: Handle, cursor: u64) -> Option<(u64, Vec<u8>)> {
    let msg = ipc::monta(
        &mut s.buffer,
        u64::from(ID_FEED) << 32,
        &cursor.to_le_bytes(),
    )
    .ok()?;
    let rec = ipc::call(ep, &msg, now_ns().saturating_add(PRAZO_NS)).ok()?;
    // O provedor não tem por que mandar capabilities: apaga o que vier.
    for &c in s
        .buffer
        .get()
        .caps
        .iter()
        .take(usize::from(rec.msg.info.caps))
    {
        let _ = ostd::cap::delete(Handle::from_raw(c));
    }
    if rec.msg.label >> 62 != 0 {
        return None;
    }
    let mut corpo = [0u8; RESPOSTA];
    let n = ipc::copia(&mut s.buffer, &rec.msg, &mut corpo).ok()?;
    let mut r = Reader::new(&corpo[..n], 8).ok()?;
    let v = r.bytes(4096).ok()?;
    let (cursor, dados) = v.split_at_checked(8)?;
    Some((u64::from_le_bytes(cursor.try_into().ok()?), dados.to_vec()))
}

impl Servidor {
    /// `None` sem o endpoint no descritor de partida.
    pub fn new(s: &Session, quota: Handle) -> Option<Self> {
        Some(Self {
            endpoint: Handle::from_raw(s.boot.provided(ID_HUD)?),
            reply: ostd::cap::create(quota, ObjectType::Reply, 0).ok()?,
            dono: 0,
            pendentes: Vec::new(),
            fluxos: Vec::new(),
            originais: Vec::new(),
            versao: 0,
        })
    }

    /// O que há a guardar agora.
    pub fn a_guardar(&self, cockpit: &Cockpit) -> Guardado {
        let paineis = cockpit.fixados.iter();
        Guardado {
            reduzido: cockpit.movimento.reduzido,
            atalhos: cockpit.atalhos.clone(),
            paineis: paineis
                .filter_map(|id| self.originais.iter().find(|o| o.id == *id))
                .cloned()
                .collect(),
        }
    }

    /// Se [`Servidor::a_guardar`] difere de `g`, sem copiar as specs.
    pub fn mudou_desde(&self, cockpit: &Cockpit, g: &Guardado) -> bool {
        let agora = cockpit.fixados.iter().filter_map(|id| {
            let o = self.originais.iter().find(|o| o.id == *id)?;
            Some((&o.id, o.versao))
        });
        cockpit.movimento.reduzido != g.reduzido
            || cockpit.atalhos != g.atalhos
            || !agora.eq(g.paineis.iter().map(|p| (&p.id, p.versao)))
    }

    /// Os painéis que voltaram do disco.
    pub fn repor(&mut self, paineis: Vec<Painel>) {
        for p in paineis {
            self.originais.retain(|o| o.id != p.id);
            self.originais.push(p);
        }
    }

    /// Lê os fluxos das specs na tela, um por segundo cada: a da Tarefa e, na
    /// `cabine`, as fixadas. `true` se algum dado mudou.
    pub fn ler_fluxos(&mut self, s: &mut Session, cockpit: &mut Cockpit, cabine: bool) -> bool {
        let tarefa = cockpit
            .specs
            .last()
            .filter(|_| cockpit.modo == Modo::Tarefa);
        let tarefa = tarefa.map(|s| s.id.clone());
        let fixados = if cabine {
            cockpit.fixados.clone()
        } else {
            Vec::new()
        };
        let mut mudou = false;
        let visivel = |spec: &String| tarefa.as_ref() == Some(spec) || fixados.contains(spec);
        for x in self.fluxos.iter_mut().filter(|x| visivel(&x.spec)) {
            if now_ns() < x.proximo {
                continue;
            }
            let Some(f) = cockpit
                .fontes
                .iter_mut()
                .find(|f| f.spec == x.spec && f.nome == x.nome)
            else {
                continue;
            };
            let novo = match ler(s, x.ep.0, x.cursor) {
                Some((cursor, dados)) if dados.is_empty() => {
                    x.cursor = cursor;
                    f.dados.clone()
                }
                Some((cursor, dados)) => {
                    x.cursor = cursor;
                    token::decode(&dados)
                        .ok()
                        .filter(|d| matches!(d, Snapshot::Table(_)))
                }
                None => None,
            };
            // Falhou: espera mais e pede o estado inteiro na próxima.
            let espera = if novo.is_none() {
                x.cursor = 0;
                FALHA_NS
            } else {
                LEITURA_NS
            };
            x.proximo = now_ns().saturating_add(espera);
            mudou |= f.dados != novo;
            f.dados = novo;
        }
        mudou
    }

    /// Atende no máximo um pedido até `prazo`. `Some(true)` se a tela mudou;
    /// `None` em erro do endpoint.
    pub fn atender(&mut self, s: &mut Session, cockpit: &mut Cockpit, prazo: u64) -> Option<bool> {
        let rec = match ipc::recv(self.endpoint, self.reply, prazo) {
            Ok(rec) => rec,
            Err(Error::TimedOut) => return Some(false),
            // Sem ninguém do outro lado (o desligamento): dorme o resto do
            // prazo, porque o `cockpit` tem prioridade alta e não pode girar.
            Err(Error::PeerClosed) => {
                let resta = prazo.saturating_sub(now_ns());
                ostd::time::sleep(Duration::from_nanos(resta));
                return Some(false);
            }
            Err(_) => return None,
        };
        let mut caps = [0u64; 4];
        let n = usize::from(rec.msg.info.caps).min(caps.len());
        for (d, c) in caps.iter_mut().zip(s.buffer.get().caps.iter()).take(n) {
            *d = u64::from(*c);
        }
        let mut corpo = [0u8; PEDIDO];
        let len = ipc::copia(&mut s.buffer, &rec.msg, &mut corpo).ok();
        let mut atende = Atende {
            cockpit,
            dono: &mut self.dono,
            pendentes: &mut self.pendentes,
            fluxos: &mut self.fluxos,
            originais: &mut self.originais,
            versao: &mut self.versao,
            guardada: None,
            mudou: false,
        };
        let mut saida = [0u8; 8];
        let feito = len.and_then(|len| {
            let pedido = hud_servidor::Entrada {
                rotulo: rec.msg.label,
                badge: rec.badge,
                corpo: &corpo[..len],
                caps: &caps[..n],
            };
            hud_servidor::despacha_hud(&mut atende, 1, &pedido, &mut saida, &mut [])
        });
        let (mudou, guardada) = (atende.mudou, atende.guardada);
        for &c in caps[..n].iter().filter(|&&c| Some(c) != guardada) {
            let _ = ostd::cap::delete(Handle::from_raw(u32::try_from(c).unwrap_or(0)));
        }
        let resposta = match feito {
            Some(d) => ipc::monta(&mut s.buffer, d.rotulo, &saida[..d.corpo]).ok()?,
            None => Message::new(osvc::REPLY_BAD_MESSAGE, &[]),
        };
        let _ = ipc::send(self.reply, &resposta, 0);
        Some(mudou)
    }
}
