//! A ligação com o `ai-router` (`optimus.ai.Chat@1`, T-846): o anel em que a
//! resposta chega e as chamadas de pedir, cancelar e responder formulário. Sem
//! o roteador (imagem sem IA ou reiniciando), a Conversa diz isso e segue.

use cockpit::conversa::Conversa;
use cockpit::formulario::{Pedido, pergunta_do_assistente};
use cockpit::modo::Cockpit;
use oai::anel::{self, Fim};
use oai::cliente::{AiError, ChatCliente};
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::ring::{Consumer, object_bytes};
use ostd::svc::Session;
use ostd::time::now_ns;
use ostd::vm::{Mapping, SELF};

/// Onde o anel da resposta e o formulário ficam mapeados.
const ANEL_VA: u64 = 0x34_0000_0000;
const ENVIO_VA: u64 = 0x35_0000_0000;
const PAGINA: u64 = 4096;
/// Quanto esperar o roteador subir e responder: não pode parar a tela.
const LIGA_NS: u64 = 200_000_000;
const CHAMADA_NS: u64 = 2_000_000_000;

const FORA: &str = "O assistente não está disponível.";

/// O endpoint e o anel de uma ligação.
struct Linha {
    ep: Handle,
    anel: Consumer,
    objeto: Handle,
    sinal: Handle,
}

impl Drop for Linha {
    fn drop(&mut self) {
        for c in [self.ep, self.objeto, self.sinal] {
            let _ = ostd::cap::delete(c);
        }
    }
}

/// O lado do `cockpit` no `Chat@1`.
pub struct Assistente {
    quota: Handle,
    linha: Option<Linha>,
}

fn motivo(e: AiError) -> &'static str {
    match e {
        AiError::Busy => "O assistente está ocupado.",
        AiError::Limit | AiError::ContextFull => "O pedido é longo demais.",
        _ => FORA,
    }
}

impl Assistente {
    pub const fn novo(quota: Handle) -> Self {
        Self { quota, linha: None }
    }

    /// Liga ao roteador e lhe entrega um anel novo, se ainda não há um.
    fn liga(&mut self, s: &mut Session) -> Option<(Handle, u64)> {
        let prazo = now_ns().saturating_add(CHAMADA_NS);
        if let Some(l) = &self.linha {
            return Some((l.ep, prazo));
        }
        let ate = now_ns().saturating_add(LIGA_NS);
        let ep = s
            .connect_svc_until(super::hash(b"optimus.ai.Chat@1"), 0, ate)
            .ok()?
            .ok()?;
        let criado = (|| {
            let bytes = object_bytes(anel::BYTES);
            let objeto = ostd::cap::create(self.quota, ObjectType::MemoryObject, bytes).ok()?;
            let sinal = ostd::cap::create(self.quota, ObjectType::Notification, 0).ok()?;
            let anel = Consumer::create(objeto, ANEL_VA, anel::BYTES, anel::KIND, sinal).ok()?;
            Some(Linha {
                ep,
                anel,
                objeto,
                sinal,
            })
        })();
        let Some(linha) = criado else {
            let _ = ostd::cap::delete(ep);
            return None;
        };
        let rw = Rights::MAP | Rights::READ | Rights::WRITE;
        let obj = ostd::cap::mint(linha.objeto, rw, 0, None).ok()?;
        let signal = ostd::cap::mint(linha.sinal, Rights::SIGNAL, 0, None).ok()?;
        let cliente = ChatCliente { ep, prazo };
        let r = cliente.anexar(&mut s.buffer, obj, signal);
        let _ = ostd::cap::delete(obj);
        let _ = ostd::cap::delete(signal);
        matches!(r, Ok(Ok(()))).then(|| {
            self.linha = Some(linha);
            (ep, prazo)
        })
    }

    /// O que o `cockpit` tem a mandar: o formulário enviado, o pedido e o
    /// cancelamento. `true` se a tela mudou.
    pub fn atender(&mut self, s: &mut Session, cockpit: &mut Cockpit) -> bool {
        let mut mudou = false;
        // Os valores não vão para o registro.
        if let Some(p) = cockpit.pedido.take() {
            ostd::debug::print_fmt(format_args!(
                "cockpit: formulario {} {} pronto ({} valores)",
                p.spec,
                p.formulario,
                p.valores.len()
            ));
            self.formulario(s, &p, &mut cockpit.conversa);
            mudou = true;
        }
        mudou | self.enviar(s, &mut cockpit.conversa)
    }

    /// Manda o que a conversa tem a mandar: um pedido ou um cancelamento.
    /// `true` se a tela mudou.
    fn enviar(&mut self, s: &mut Session, conversa: &mut Conversa) -> bool {
        let mut mudou = false;
        if let Some(texto) = conversa.tirar_envio() {
            mudou = true;
            self.pergunta(s, conversa, &texto);
        }
        if let Some(numero) = conversa.tirar_cancelamento() {
            let r = self
                .liga(s)
                .map(|(ep, prazo)| ChatCliente { ep, prazo }.cancelar(&mut s.buffer, numero));
            if !matches!(r, Some(Ok(Ok(())))) {
                mudou = true;
                conversa.falhou(FORA);
                self.linha = None;
            }
        }
        // Um pedido largado sem `FIM`: o anel velho sai, para o resto dele não
        // aparecer no seguinte.
        if conversa.tirar_largado() {
            self.linha = None;
        }
        mudou
    }

    fn pergunta(&mut self, s: &mut Session, conversa: &mut Conversa, texto: &str) {
        // Um roteador que reiniciou não tem o anel: a segunda volta o refaz.
        for tentativa in 0..2 {
            let Some((ep, prazo)) = self.liga(s) else {
                break;
            };
            match (ChatCliente { ep, prazo }).perguntar(&mut s.buffer, texto) {
                Ok(Ok(n)) => {
                    conversa.enviado(n);
                    ostd::debug::print_fmt(format_args!("cockpit: pedido {n} enviado"));
                    return;
                }
                Ok(Err(e)) if e != AiError::NoSession => return conversa.falhou(motivo(e)),
                Err(ostd::kabi::Error::TimedOut) => break,
                _ if tentativa == 0 => self.linha = None,
                _ => break,
            }
        }
        conversa.falhou(FORA);
        ostd::debug::print("cockpit: assistente fora");
    }

    /// Manda a resposta de uma pergunta do assistente. Os valores não vão para
    /// o registro.
    fn formulario(&mut self, s: &mut Session, p: &Pedido, conversa: &mut Conversa) {
        if !pergunta_do_assistente(&p.spec) {
            return;
        }
        let id = alloc::format!("{}/{}", p.spec, p.formulario);
        let entregue = self.entrega(s, &id, p.valores_json().as_bytes());
        if entregue.is_none() {
            conversa.falhou(FORA);
        }
        ostd::debug::print_fmt(format_args!(
            "cockpit: resposta {}",
            if entregue.is_some() {
                "entregue"
            } else {
                "recusada"
            }
        ));
    }

    fn entrega(&mut self, s: &mut Session, id: &str, valores: &[u8]) -> Option<()> {
        let (ep, prazo) = self.liga(s)?;
        let len = (valores.len() as u64).next_multiple_of(PAGINA);
        let obj = ostd::cap::create(self.quota, ObjectType::MemoryObject, len).ok()?;
        let copiado = Mapping::new(SELF, obj, ENVIO_VA, len, ostd::kabi::vm::WRITE)
            .ok()
            .and_then(|mut m| {
                m.bytes_mut()?
                    .get_mut(..valores.len())?
                    .copy_from_slice(valores);
                Some(())
            });
        let envio = ostd::cap::mint(obj, Rights::MAP | Rights::READ, 0, None).ok();
        let _ = ostd::cap::delete(obj);
        let envio = envio?;
        let r = copiado.and_then(|()| {
            let n = u32::try_from(valores.len()).ok()?;
            ChatCliente { ep, prazo }
                .formulario(&mut s.buffer, id, envio, n)
                .ok()?
                .ok()
        });
        let _ = ostd::cap::delete(envio);
        r.map(drop)
    }

    /// Lê o anel. `true` se a conversa mudou.
    pub fn ler(&mut self, conversa: &mut Conversa) -> bool {
        let Some(l) = &mut self.linha else {
            return false;
        };
        let mut reg = [0u8; 4096];
        let mut mudou = false;
        // Um quadro por volta não pode esperar o modelo parar de falar.
        for _ in 0..64 {
            match l.anel.pop(&mut reg) {
                Ok(Some((anel::TEXTO, n))) => conversa.texto(&reg[..n]),
                Ok(Some((anel::FIM, n))) => {
                    if let Some(fim) = Fim::decodifica(&reg[..n]) {
                        conversa.fim(fim);
                        ostd::debug::print_fmt(format_args!(
                            "cockpit: fim {:?} {:?}",
                            fim.motivo, fim.forma
                        ));
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => {
                    conversa.falhou(FORA);
                    self.linha = None;
                    return true;
                }
            }
            mudou = true;
        }
        mudou
    }
}
