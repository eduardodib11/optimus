//! O [`Mundo`] de verdade: os serviços do sistema por IPC. Tudo tem prazo, para
//! um serviço parado não prender o `ai-exec`.

use alloc::sync::Arc;
use alloc::vec::Vec;

use ai_exec::mundo::{
    Bilhete, Evento, MAX_EPISODIO, Modelo, Mundo, Negativa, Passo, Queda, Trabalho,
};
use ai_memory::fio::{ID_MEMORY, MemorySettings};
use ai_memory::servico::{RECORD, SETTINGS};
use auditd::acoes::{Acao, Fila, Fim};
use catalogo::Ferramenta;
use oai::anel;
use oai::cliente::{self, Esquema, LeitorCliente, PlannerCliente};
use oai::servidor::AiError;
use oidl_rt::{Reader, Writer};
use ops::Labels;
use ostd::ipc;
use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::ring::{Consumer, object_bytes};
use ostd::svc::Session;
use ostd::sync::Mutex;
use ostd::vm::{Mapping, SELF};

use crate::envio::envia;
use crate::frente::Caixa;
use crate::policy_cliente::{Denial, Origin, PolicyCliente, Ticket};
use crate::{PAGINA, apaga, hash};

const MS: u64 = 1_000_000;
/// Quanto esperar o `svcmgr` dar um endpoint.
const LIGA: u64 = 1_000 * MS;
/// Com o `displayd` parado, o `policyd` leva uns 8 s num pedido.
const POLITICA: u64 = 10_000 * MS;
/// Uma ferramenta espera o `policyd` antes de agir.
const FERRAMENTA: u64 = 20_000 * MS;
/// O `web.fetch` espera o `policyd` e até 30 s pela página (ADR 0090).
const BUSCA: u64 = 45_000 * MS;
/// O planejador pode esperar o `oie` subir e só volta com o contexto entregue.
const TRABALHO: u64 = 30_000 * MS;
/// A sonda de um modelo.
const SONDA_PRAZO: u64 = 200 * MS;
/// `cancelar`: o modelo só atende depois do passo em que está, e abrir a
/// geração passa de 200 ms na emulação; um `cancelar` perdido deixa o modelo
/// ocupado até acabar sozinho.
const CANCELA: u64 = 2_000 * MS;
const TELA: u64 = 2_000 * MS;
/// Quanto esperar um modelo largar o pedido anterior.
const OCUPADO: u64 = 2_000 * MS;
/// Sem registro por este tempo, confere se o modelo ainda vive.
const SONDA: u64 = 1_000 * MS;
/// Quanto esperar o `cockpit` abrir espaço no anel.
const ANEL_CHEIO: u64 = 2_000 * MS;

/// Bit do `Timer` das esperas.
const TEMPO: u64 = 1 << 2;
const PLANEJADOR_VA: u64 = 0x31_0000_0000;
const LEITOR_VA: u64 = 0x32_0000_0000;
const ENVIO_VA: u64 = 0x33_0000_0000;

/// `Files.snapshot` (`fs.oidl`, ordinal 10). A versão vem do catálogo.
const RETRATO: u64 = 10;
/// `Files.snapshot_time`, ordinal 13.
const QUANDO: u64 = 13;
/// `FilesError.NotFound`, o segundo da lista.
const SUMIU: u8 = 1;
/// `Hud.mostrar` e `Hud.fechar` (`hud.oidl`).
const HUD_MOSTRAR: u64 = 0x6AFB_3683_0000_0002;
const HUD_FECHAR: u64 = 0x6AFB_3683_0000_0003;

/// A ligação com um modelo: o endpoint e o anel em que ele responde.
struct Linha {
    ep: Handle,
    anel: Consumer,
    objeto: Handle,
    /// Quando conferir se ele vive.
    sonda: u64,
}

impl Drop for Linha {
    fn drop(&mut self) {
        apaga(&[self.ep, self.objeto]);
    }
}

/// O resto do sistema, visto da thread que conduz.
pub struct Servicos {
    s: Session,
    quota: Handle,
    caixa: Arc<Mutex<Caixa>>,
    ntfy: Handle,
    timer: Handle,
    planejador: Option<Linha>,
    leitor: Option<Linha>,
    /// De que modelo se espera um registro.
    ouvindo: Option<Modelo>,
    /// Conta os pedidos para o `policyd`: o número do roteador recomeça quando
    /// ele reinicia, e as confirmações de um pedido novo não são as do velho.
    pedidos: u64,
    /// O `cockpit` não lê o anel.
    entupido: bool,
    /// O que o `auditd` ainda não confirmou.
    registros: Fila,
}

fn ate(ns: u64) -> u64 {
    ostd::time::now_ns().saturating_add(ns)
}

/// O erro de um serviço de IA; o do kernel é o serviço fora do ar.
fn erro(e: cliente::AiError) -> AiError {
    AiError::from_raw(e.0).unwrap_or(AiError::Unavailable)
}

fn bilhete(r: Result<Result<Ticket, Denial>, Error>) -> Result<Bilhete, Negativa> {
    match r {
        Ok(Ok(t)) => Ok(Bilhete {
            auth: t.auth,
            esperando: t.waiting,
        }),
        Ok(Err(d)) => Err(Negativa::Negado(d.0)),
        Err(_) => Err(Negativa::ForaDoAr),
    }
}

impl Servicos {
    /// Junta o que a partida deu.
    pub const fn novo(
        s: Session,
        quota: Handle,
        caixa: Arc<Mutex<Caixa>>,
        ntfy: Handle,
        timer: Handle,
    ) -> Self {
        Self {
            s,
            quota,
            caixa,
            ntfy,
            timer,
            planejador: None,
            leitor: None,
            ouvindo: None,
            pedidos: 0,
            entupido: false,
            registros: Fila::new(),
        }
    }

    /// Há registro esperando o `auditd`?
    pub const fn deve_registro(&self) -> bool {
        self.registros.pendente()
    }

    /// Tenta gravar o que está na fila.
    pub fn descarrega(&mut self) {
        let s = &mut self.s;
        self.registros
            .descarrega(ostd::time::now_ns(), |a| envia(s, a));
    }

    /// Começa um pedido.
    pub const fn comeca(&mut self) {
        self.pedidos += 1;
        self.entupido = false;
    }

    /// Dorme até a outra thread avisar. Falso se a espera não é mais possível.
    pub fn espera(&self) -> bool {
        ostd::cap::ntfy_wait(self.ntfy).is_ok()
    }

    /// `Files.snapshot` e `Files.snapshot_time`, que não são ferramentas: o rótulo do
    /// contrato (0 é sucesso; 1, um `FilesError`) e o corpo da resposta.
    fn arquivos(&mut self, ordinal: u64, corpo: &[u8]) -> Result<(u64, Option<[u8; 8]>), Queda> {
        let f = catalogo::ferramenta("files.list").ok_or(Queda::Ausente)?;
        let ep = self.liga(f.interface.as_bytes()).ok_or(Queda::Ausente)?;
        let mut resposta = [0u8; 8];
        let buf = &mut self.s.buffer;
        let rotulo = f.rotulo & !0xFFFF | ordinal;
        let r = ipc::call_corpo(ep, buf, rotulo, corpo, &mut resposta, ate(FERRAMENTA));
        apaga(&[ep]);
        let (rotulo, n) = r.map_err(|_| Queda::SemResposta)?;
        Ok((rotulo >> 62, (n > 0).then_some(resposta)))
    }

    /// O endpoint de `interface`, se o provedor está no ar. Pedido a cada uso:
    /// assim, um erro de IPC depois dele nunca é de um provedor que reiniciou
    /// antes da chamada.
    fn liga(&mut self, interface: &[u8]) -> Option<Handle> {
        let r = self.s.connect_svc_until(hash(interface), 0, ate(LIGA));
        r.ok()?.ok()
    }

    /// Um objeto só de leitura com `dados`, para mandar numa chamada.
    fn envelope(&self, dados: &[u8]) -> Option<Handle> {
        let len = (dados.len().max(1) as u64).next_multiple_of(PAGINA);
        let obj = ostd::cap::create(self.quota, ObjectType::MemoryObject, len).ok()?;
        let copiou = Mapping::new(SELF, obj, ENVIO_VA, len, ostd::kabi::vm::WRITE)
            .ok()
            .and_then(|mut m| {
                let destino = m.bytes_mut()?.get_mut(..dados.len())?;
                destino.copy_from_slice(dados);
                Some(())
            });
        let envio =
            copiou.and_then(|()| ostd::cap::mint(obj, Rights::MAP | Rights::READ, 0, None).ok());
        apaga(&[obj]);
        envio
    }

    const fn linha(&mut self, de: Modelo) -> &mut Option<Linha> {
        match de {
            Modelo::Planejador => &mut self.planejador,
            Modelo::Leitor => &mut self.leitor,
        }
    }

    /// Liga ao modelo `de` e lhe entrega um anel novo, se ainda não há um.
    fn disca(&mut self, de: Modelo) -> Result<Handle, AiError> {
        if let Some(l) = self.linha(de) {
            return Ok(l.ep);
        }
        let (interface, va): (&[u8], _) = match de {
            Modelo::Planejador => (b"optimus.ai.Planner@1", PLANEJADOR_VA),
            Modelo::Leitor => (b"optimus.ai.Leitor@1", LEITOR_VA),
        };
        let ep = self.liga(interface).ok_or(AiError::Unavailable)?;
        let objeto = ostd::cap::create(
            self.quota,
            ObjectType::MemoryObject,
            object_bytes(anel::BYTES),
        );
        let Ok(objeto) = objeto else {
            apaga(&[ep]);
            return Err(AiError::Limit);
        };
        let Ok(anel) = Consumer::create(objeto, va, anel::BYTES, anel::KIND, self.ntfy) else {
            apaga(&[ep, objeto]);
            return Err(AiError::Limit);
        };
        let linha = Linha {
            ep,
            anel,
            objeto,
            sonda: 0,
        };
        self.anexa(de, &linha)?;
        *self.linha(de) = Some(linha);
        Ok(ep)
    }

    fn anexa(&mut self, de: Modelo, linha: &Linha) -> Result<(), AiError> {
        let rw = Rights::MAP | Rights::READ | Rights::WRITE;
        let limite = ate(OCUPADO);
        loop {
            // Um modelo que ainda gera o que um pedido largou responde `Busy`.
            let caps = (
                ostd::cap::mint(linha.objeto, rw, 0, None),
                ostd::cap::mint(self.ntfy, Rights::SIGNAL, 0, None),
            );
            let (Ok(obj), Ok(sinal)) = caps else {
                return Err(AiError::Limit);
            };
            let (ep, prazo) = (linha.ep, ate(TRABALHO));
            let buf = &mut self.s.buffer;
            let r = match de {
                Modelo::Planejador => PlannerCliente { ep, prazo }.anexar(buf, obj, sinal),
                Modelo::Leitor => LeitorCliente { ep, prazo }.anexar(buf, obj, sinal),
            };
            apaga(&[obj, sinal]);
            match r {
                Ok(Ok(())) => return Ok(()),
                Ok(Err(cliente::AiError::Busy)) if ostd::time::now_ns() < limite => {
                    ostd::time::sleep(ostd::time::Duration::from_millis(50));
                }
                Ok(Err(e)) => return Err(erro(e)),
                Err(_) => return Err(AiError::Unavailable),
            }
        }
    }

    /// `cancelar`; o pedido zero não existe e só mostra que o modelo vive.
    fn recado(&mut self, de: Modelo, numero: u32, espera: u64) -> Result<(), Error> {
        let Some(ep) = self.linha(de).as_ref().map(|l| l.ep) else {
            return Ok(());
        };
        let prazo = ate(espera);
        let buf = &mut self.s.buffer;
        match de {
            Modelo::Planejador => PlannerCliente { ep, prazo }.cancelar(buf, numero),
            Modelo::Leitor => LeitorCliente { ep, prazo }.cancelar(buf, numero),
        }
        .map(drop)
    }

    fn registro(&mut self, de: Modelo) -> Evento {
        let Some(l) = self.linha(de) else {
            return Evento::Caiu;
        };
        let mut reg = [0u8; 4096];
        match l.anel.pop(&mut reg) {
            Ok(Some((kind, len))) => {
                l.sonda = ate(SONDA);
                if kind == anel::FIM {
                    self.ouvindo = None;
                }
                Evento::Registro(kind, Vec::from(&reg[..len]))
            }
            Ok(None) => Evento::Nada,
            Err(_) => Evento::Caiu,
        }
    }

    /// Uma chamada ao `Hud@1`; sem `cockpit`, nada acontece.
    fn hud(&mut self, rotulo: u64, corpo: &[u8], caps: &[Handle]) {
        if let Some(ep) = self.liga(b"optimus.hud.Hud@1") {
            let mut saida = [0u8; 8];
            let buf = &mut self.s.buffer;
            let _ = ipc::call_corpo_caps(ep, buf, rotulo, corpo, caps, &mut saida, ate(TELA));
            apaga(&[ep]);
        }
    }
}

impl Mundo for Servicos {
    fn agora(&mut self) -> u64 {
        ostd::time::now_ns()
    }

    /// Do `time.now`, sem passar por um plano. A hora do RTC basta para um dia.
    fn hoje(&mut self) -> Option<i32> {
        const DIA: u64 = 86_400 * 1_000 * MS;
        let f = catalogo::ferramenta("time.now")?;
        let mut resposta = Vec::new();
        let rotulo = self.chama(f, &[], &mut resposta).ok()?;
        let utc = u64::from_le_bytes(*resposta.first_chunk()?);
        (rotulo >> 62 == 0)
            .then(|| i32::try_from(utc / DIA).ok())
            .flatten()
    }

    fn dorme(&mut self, ns: u64) {
        let armou = ostd::cap::arm_timer(self.timer, self.ntfy, TEMPO, ate(ns), 0, 0);
        if armou.is_err() {
            return ostd::time::sleep(ostd::time::Duration::from_nanos(ns));
        }
        // O produtor só sinaliza quem espera pelo anel dele.
        let ouvindo = self.ouvindo;
        let ntfy = self.ntfy;
        let _ = match ouvindo.and_then(|de| self.linha(de).as_mut()) {
            Some(l) => l.anel.wait(),
            None => ostd::cap::ntfy_wait(ntfy),
        };
    }

    fn cancelado(&mut self) -> bool {
        self.caixa.lock().cancelado()
    }

    fn autoriza(&mut self, passo: &Passo<'_>) -> Result<Bilhete, Negativa> {
        let ep = self
            .liga(b"optimus.policy.Policy@1")
            .ok_or(Negativa::ForaDoAr)?;
        let prazo = ate(POLITICA);
        let r = PolicyCliente { ep, prazo }.authorize(
            &mut self.s.buffer,
            self.pedidos,
            passo.ferramenta,
            passo.corpo,
            passo.etiquetas,
            Origin(passo.contexto),
        );
        apaga(&[ep]);
        bilhete(r)
    }

    fn situacao(&mut self, auth: u64) -> Result<Bilhete, Negativa> {
        let ep = self
            .liga(b"optimus.policy.Policy@1")
            .ok_or(Negativa::ForaDoAr)?;
        let prazo = ate(POLITICA);
        let r = PolicyCliente { ep, prazo }.status(&mut self.s.buffer, auth);
        apaga(&[ep]);
        bilhete(r)
    }

    fn retrato(&mut self) -> Result<u64, Queda> {
        match self.arquivos(RETRATO, &[])? {
            (0, Some(corpo)) => Ok(u64::from_le_bytes(corpo)),
            _ => Err(Queda::SemResposta),
        }
    }

    fn quando(&mut self, id: u64) -> Result<Option<i64>, Queda> {
        match self.arquivos(QUANDO, &id.to_le_bytes())? {
            (0, Some(corpo)) => Ok(Some(i64::from_le_bytes(corpo))),
            (1, Some(corpo)) if corpo[0] == SUMIU => Ok(None),
            _ => Err(Queda::SemResposta),
        }
    }

    fn chama(
        &mut self,
        f: &'static Ferramenta,
        corpo: &[u8],
        saida: &mut Vec<u8>,
    ) -> Result<u64, Queda> {
        let ep = self.liga(f.interface.as_bytes()).ok_or(Queda::Ausente)?;
        let mut resposta = [0u8; 4096];
        let buf = &mut self.s.buffer;
        let prazo = if f.nome == "web.fetch" {
            BUSCA
        } else {
            FERRAMENTA
        };
        let r = ipc::call_corpo(ep, buf, f.rotulo, corpo, &mut resposta, ate(prazo));
        apaga(&[ep]);
        let (rotulo, n) = r.map_err(|_| Queda::SemResposta)?;
        saida.clear();
        saida.extend_from_slice(&resposta[..n]);
        Ok(rotulo)
    }

    fn anota(&mut self, ferramenta: &'static str, etiquetas: u8, hash: [u8; 32], fim: Fim) {
        let acao = Acao {
            at: ostd::time::now_ns(),
            caller: self.s.badge().unwrap_or(0),
            request: self.pedidos,
            tool: ferramenta,
            fim,
            labels: etiquetas,
            hash,
            perdidos: 0,
        };
        let s = &mut self.s;
        self.registros.grava(acao, |a| envia(s, a));
    }

    fn ajustes(&mut self, dias: u32) -> Result<MemorySettings, Queda> {
        let mut corpo = [0; 8];
        let mut w = Writer::new(&mut corpo, 4).map_err(|_| Queda::Ausente)?;
        w.u32(dias).map_err(|_| Queda::Ausente)?;
        let n = w.finish();
        let ep = self
            .liga(b"optimus.memory.Memory@1")
            .ok_or(Queda::Ausente)?;
        // O método nasceu na versão 1.1 do contrato.
        let rotulo = (u64::from(ID_MEMORY) << 32) | (1 << 16) | SETTINGS;
        let mut resposta = [0u8; 16];
        let buf = &mut self.s.buffer;
        let r = ipc::call_corpo(ep, buf, rotulo, &corpo[..n], &mut resposta, ate(TELA));
        apaga(&[ep]);
        let (rotulo, n) = r.map_err(|_| Queda::SemResposta)?;
        let mut r = Reader::new(&resposta[..n], 12).map_err(|_| Queda::SemResposta)?;
        match (rotulo >> 62, r.bool(), r.u32(), r.u32()) {
            (0, Ok(recording), Ok(days), Ok(erases)) => Ok(MemorySettings {
                recording,
                days,
                erases,
            }),
            _ => Err(Queda::SemResposta),
        }
    }

    fn registra(&mut self, episodio: &str, origem: Labels) {
        let mut corpo = [0; 4096];
        let Ok(mut w) = Writer::new(&mut corpo, 12) else {
            return;
        };
        if w.u8(origem.bits()).is_err() || w.string(episodio, MAX_EPISODIO).is_err() {
            return;
        }
        let n = w.finish();
        let Some(ep) = self.liga(b"optimus.memory.Memory@1") else {
            return;
        };
        let rotulo = (u64::from(ID_MEMORY) << 32) | RECORD;
        let mut resposta = [0u8; 16];
        let buf = &mut self.s.buffer;
        let _ = ipc::call_corpo(ep, buf, rotulo, &corpo[..n], &mut resposta, ate(TELA));
        apaga(&[ep]);
    }

    fn inicia(&mut self, numero: u32, trabalho: Trabalho<'_>) -> Result<(), AiError> {
        let (de, dados) = match trabalho {
            Trabalho::Planejar(c) => (Modelo::Planejador, c),
            Trabalho::Extrair { fonte, .. } => (Modelo::Leitor, fonte.as_bytes()),
        };
        let len = u32::try_from(dados.len()).map_err(|_| AiError::Limit)?;
        // A segunda volta é para um modelo que reiniciou: ele não tem efeito, e
        // o pedido pode sair de novo.
        for _ in 0..2 {
            let ep = self.disca(de)?;
            let envio = self.envelope(dados).ok_or(AiError::Limit)?;
            let prazo = ate(TRABALHO);
            let buf = &mut self.s.buffer;
            let r = match trabalho {
                Trabalho::Planejar(_) => {
                    PlannerCliente { ep, prazo }.planejar(buf, numero, envio, len)
                }
                Trabalho::Extrair {
                    esquema, pergunta, ..
                } => {
                    let esquema = Esquema(u8::try_from(esquema).unwrap_or(u8::MAX));
                    let leitor = LeitorCliente { ep, prazo };
                    leitor.extrair(buf, numero, esquema, envio, len, pergunta)
                }
            };
            apaga(&[envio]);
            match r {
                Ok(Ok(())) => {
                    self.ouvindo = Some(de);
                    if let Some(l) = self.linha(de) {
                        l.sonda = ate(SONDA);
                    }
                    return Ok(());
                }
                Ok(Err(e)) => return Err(erro(e)),
                Err(Error::TimedOut) => {
                    self.larga(de);
                    return Err(AiError::Busy);
                }
                Err(_) => self.larga(de),
            }
        }
        Err(AiError::Unavailable)
    }

    fn evento(&mut self, de: Modelo) -> Evento {
        let e = self.registro(de);
        let sonda = self.linha(de).as_ref().map_or(0, |l| l.sonda);
        if e != Evento::Nada || ostd::time::now_ns() < sonda {
            return e;
        }
        if let Some(l) = self.linha(de) {
            l.sonda = ate(SONDA);
        }
        // Só um modelo ocupado não responde no prazo.
        match self.recado(de, 0, SONDA_PRAZO) {
            Ok(()) | Err(Error::TimedOut) => Evento::Nada,
            Err(_) => match self.registro(de) {
                Evento::Nada => Evento::Caiu,
                ultimo => ultimo,
            },
        }
    }

    fn interrompe(&mut self, de: Modelo, numero: u32) {
        let _ = self.recado(de, numero, CANCELA);
    }

    fn larga(&mut self, de: Modelo) {
        *self.linha(de) = None;
        self.ouvindo = None;
    }

    fn mostra(&mut self, spec: &str) {
        let Ok(len) = u32::try_from(spec.len()) else {
            return;
        };
        if let Some(envio) = self.envelope(spec.as_bytes()) {
            self.hud(HUD_MOSTRAR, &u64::from(len).to_le_bytes(), &[envio]);
            apaga(&[envio]);
        }
    }

    fn fecha(&mut self, id: &str) {
        let mut corpo = [0u8; 272];
        let escrito = Writer::new(&mut corpo, 8).and_then(|mut w| {
            w.string(id, 256)?;
            Ok(w.finish())
        });
        if let Ok(n) = escrito {
            self.hud(HUD_FECHAR, &corpo[..n], &[]);
        }
    }

    fn pergunta(&mut self, id: &str) {
        self.caixa.lock().pergunta(Some(id));
    }

    fn resposta(&mut self) -> Option<Vec<u8>> {
        self.caixa.lock().resposta()
    }

    fn escreve(&mut self, kind: u16, carga: &[u8]) {
        let limite = ate(ANEL_CHEIO);
        while !self.caixa.lock().escreve(kind, carga) {
            // Um `cockpit` que não lê perde registros, mas só atrasa uma vez.
            if self.entupido || ostd::time::now_ns() >= limite {
                self.entupido = true;
                return;
            }
            ostd::time::sleep(ostd::time::Duration::from_millis(5));
        }
        self.entupido = false;
    }
}
