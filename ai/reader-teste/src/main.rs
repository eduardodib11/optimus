//! `reader-teste` (T-844): pede extrações ao `ai-reader`, que lê com o dublê
//! do `oie`. As falas esperadas são as do roteiro do dublê.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

// A partida dos clientes de teste do `displayd` serve aqui também.
#[path = "../../../services/surfcli/src/sessao.rs"]
mod sessao;

use oai::anel::{self, Fim, Motivo};
use oai::cliente::{AiError, Esquema, LeitorCliente};
use ostd::kabi::{Handle, ObjectType, Rights, vm};
use ostd::ring::{Consumer, object_bytes};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

ostd::entry!(main);

const ANEL_VA: u64 = 0x30_0000_0000;
const FONTE_VA: u64 = 0x31_0000_0000;
const FONTE_BYTES: u64 = 3 * 4096;

/// Cria o anel e devolve o consumidor com as capabilities do produtor.
fn anel(quota: Handle) -> Option<(Consumer, Handle, Handle)> {
    let bytes = object_bytes(anel::BYTES);
    let obj = ostd::cap::create(quota, ObjectType::MemoryObject, bytes).ok()?;
    let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0).ok()?;
    let consumer = Consumer::create(obj, ANEL_VA, anel::BYTES, anel::KIND, ntfy).ok()?;
    let rights = Rights::MAP | Rights::READ | Rights::WRITE;
    let envio = ostd::cap::mint(obj, rights, 0, None).ok()?;
    let sinal = ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).ok()?;
    Some((consumer, envio, sinal))
}

/// Lê o anel, esperando o leitor, até o `FIM`.
fn tira(c: &mut Consumer, texto: &mut [u8]) -> Option<(usize, Fim)> {
    let mut reg = [0u8; 4096];
    let mut n = 0;
    loop {
        while let Some((kind, len)) = c.pop(&mut reg).ok()? {
            match kind {
                anel::TEXTO => {
                    texto.get_mut(n..n + len)?.copy_from_slice(&reg[..len]);
                    n += len;
                }
                anel::FIM => return Some((n, Fim::decodifica(&reg[..len])?)),
                _ => return None,
            }
        }
        c.wait().ok()?;
    }
}

struct Cliente<'a> {
    leitor: LeitorCliente,
    s: &'a mut Session,
    ring: Consumer,
    fonte: Handle,
    map: Mapping,
    numero: u32,
}

impl Cliente<'_> {
    /// Pede a extração da origem feita de `partes`, cada uma repetida.
    fn pede(
        &mut self,
        esquema: Esquema,
        partes: &[(&str, usize)],
        pergunta: &str,
    ) -> Result<Result<(), AiError>, &'static str> {
        let dado = self.map.bytes_mut().ok_or("sem escrita")?;
        let mut len = 0;
        for &(parte, vezes) in partes {
            for _ in 0..vezes {
                let destino = dado.get_mut(len..len + parte.len());
                destino
                    .ok_or("origem longa")?
                    .copy_from_slice(parte.as_bytes());
                len += parte.len();
            }
        }
        let envio = ostd::cap::mint(self.fonte, Rights::MAP | Rights::READ, 0, None);
        let envio = envio.map_err(|_| "mint")?;
        self.numero += 1;
        #[allow(clippy::cast_possible_truncation, reason = "no máximo 12 KiB")]
        let len = len as u32;
        let buf = &mut self.s.buffer;
        let r = self
            .leitor
            .extrair(buf, self.numero, esquema, envio, len, pergunta);
        let _ = ostd::cap::delete(envio);
        r.map_err(|_| "extrair")
    }

    /// Pede e confere o motivo do `FIM` e o JSON.
    fn confere(
        &mut self,
        esquema: Esquema,
        partes: &[(&str, usize)],
        pergunta: &str,
        motivo: Motivo,
        json: &str,
    ) -> Result<(), &'static str> {
        self.pede(esquema, partes, pergunta)?
            .map_err(|_| "extrair recusado")?;
        let mut texto = [0u8; 1024];
        let (n, fim) = tira(&mut self.ring, &mut texto).ok_or("anel inválido")?;
        if fim.motivo != motivo {
            return Err("motivo errado");
        }
        if texto.get(..n) != Some(json.as_bytes()) {
            return Err("registro errado");
        }
        Ok(())
    }
}

fn run(s: &mut Session) -> Result<(), &'static str> {
    let quota = Handle::from_raw(s.boot.quota().ok_or("sem cota")?);
    let ep = sessao::connect(s, b"optimus.ai.Leitor@1").map_err(|_| "sem o Leitor")?;
    let (ring, envio, sinal) = anel(quota).ok_or("anel")?;
    let fonte = ostd::cap::create(quota, ObjectType::MemoryObject, FONTE_BYTES);
    let fonte = fonte.map_err(|_| "origem")?;
    let map = Mapping::new(SELF, fonte, FONTE_VA, FONTE_BYTES, vm::WRITE);
    let mut c = Cliente {
        leitor: LeitorCliente::new(ep),
        s,
        ring,
        fonte,
        map: map.map_err(|_| "origem")?,
        numero: 0,
    };

    let a = [("DOC-LEITOR-A", 1)];
    if c.pede(Esquema::Resumo, &a, "")? != Err(AiError::NoSession) {
        return Err("extraiu sem anel");
    }
    c.leitor
        .anexar(&mut c.s.buffer, envio, sinal)
        .map_err(|_| "anexar")?
        .map_err(|_| "anexar recusado")?;
    if c.pede(Esquema::Resumo, &a, "quando?")? != Err(AiError::BadRequest) {
        return Err("pergunta fora de Resposta aceita");
    }

    let um =
        r#"{"texto":"Fatura de dezembro.","pontos":["total de R$ 90"],"urgentes":["vence hoje"]}"#;
    c.confere(Esquema::Resumo, &a, "", Motivo::Fim, um)?;

    // Dois blocos: cada um casa com uma regra, e os registros se juntam.
    let longo = [
        ("conta ", 800),
        ("DOC-LEITOR-A\n\n", 1),
        ("banco ", 600),
        ("DOC-LEITOR-B", 1),
    ];
    let dois = r#"{"texto":"Fatura de dezembro. Segue o boleto.","pontos":["total de R$ 90","pagar no banco"],"urgentes":["vence hoje"]}"#;
    c.confere(Esquema::Resumo, &longo, "", Motivo::Fim, dois)?;

    // O modelo que não escreve o JSON não deixa nada no anel.
    let ruim = [("DOC-LEITOR-RUIM", 1)];
    c.confere(Esquema::Fatos, &ruim, "", Motivo::Falha, "")?;

    let espera = [("DOC-LEITOR-ESPERA", 1)];
    c.pede(Esquema::Fatos, &espera, "")?
        .map_err(|_| "extrair recusado")?;
    if c.pede(Esquema::Fatos, &espera, "")? != Err(AiError::Busy) {
        return Err("aceitou dois pedidos juntos");
    }
    // O pedido recusado gastou um número: o em curso é o anterior.
    c.leitor
        .cancelar(&mut c.s.buffer, c.numero - 1)
        .map_err(|_| "cancelar")?
        .map_err(|_| "cancelar recusado")?;
    let (n, fim) = tira(&mut c.ring, &mut [0u8; 64]).ok_or("anel inválido")?;
    if n != 0 || fim.motivo != Motivo::Cancelado {
        return Err("faltou o fim por cancelamento");
    }
    c.confere(Esquema::Resumo, &a, "", Motivo::Fim, um)
}

fn main(start: Start) -> ! {
    let Some(mut s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    match run(&mut s) {
        Ok(()) => ostd::debug::print("reader-teste: Leitor@1 ok"),
        Err(e) => ostd::debug::print_fmt(format_args!("reader-teste: falhou: {e}")),
    }
    ostd::thread::exit()
}
