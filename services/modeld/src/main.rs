//! `modeld` (T-827; ADR 0084, item 7): serve `optimus.ai.Model@1`. No
//! primeiro pedido lê a partição `models` pelo `storaged`, confere o pacote e
//! copia o GGUF para páginas grandes; depois disso entrega o mesmo objeto, só
//! com `MAP|READ`. Assim o `oie` que cai volta sem ler o disco de novo. O
//! codificador de embeddings (T-828) vai do mesmo jeito, num objeto à parte.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

mod disk;
#[path = "../../drvcli/src/storage_cliente.rs"]
mod storage_cliente;

use core::time::Duration;

use modeld::{Pacote, Recusa, Volume, com_volume};
use oai::servidor::{AiError, Contexto, Entrada, Model, ModelInfo, despacha_model};
use optfs::CachedIo;
use optfs_format::Sha256;
use ostd::ipc::{self, Message};
use ostd::kabi::vm::WRITE;
use ostd::kabi::{Error, Handle, MSG_MAX_CAPS, ObjectType, Rights};
use ostd::rt::Start;
use ostd::string::String;
use ostd::svc::{Session, SvcError};
use ostd::vm::{Mapping, SELF};

use disk::Disk;
use storage_cliente::StorageCliente;

ostd::entry!(main);

/// Partição dos modelos (ADR 0083, item 8).
const PARTICAO: &str = "models";
/// Onde o objeto é mapeado enquanto é preenchido (alinhado a 2 MiB).
const PESOS_VA: u64 = 0x40_0000_0000;
/// Cache de blocos do volume, para a árvore não voltar ao disco.
const CACHE: usize = 256 << 10;
/// Quanto esperar o `storaged` subir. Menos que os 30 s que o `ai-exec` dá ao
/// planejador: sem disco, o usuário lê que não há modelo, e não que ele está
/// ocupado.
const ESPERA_NS: u64 = 20_000_000_000;
const CHAMADA_NS: u64 = 200_000_000;
/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;

struct Sha;

impl Sha256 for Sha {
    fn sha256(&self, data: &[u8]) -> [u8; 32] {
        optcrypt::sha256::hash(data)
    }
}

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// O modelo já conferido.
struct Carregado {
    /// Só `MAP|READ`: o único handle que sobra.
    ro: Handle,
    info: ModelInfo,
    nome: String,
}

struct Servico {
    s: Session,
    quota: Handle,
    modelo: Option<Carregado>,
    codificador: Option<Carregado>,
}

impl Servico {
    /// O endpoint do `storaged`, esperando ele partir.
    fn storaged(&mut self) -> Option<Handle> {
        let iid = hash(b"optimus.storage.Storage@1");
        let ate = ostd::time::now_ns().saturating_add(ESPERA_NS);
        while ostd::time::now_ns() < ate {
            let prazo = ostd::time::now_ns().saturating_add(CHAMADA_NS);
            match self.s.connect_svc_until(iid, 0, prazo) {
                Ok(Ok(h)) => return Some(h),
                Ok(Err(SvcError::NotInManifest)) => return None,
                Err(Error::TimedOut) | Ok(Err(_)) => {}
                Err(_) => return None,
            }
            ostd::time::sleep(Duration::from_millis(10));
        }
        None
    }

    fn disco(&mut self) -> Option<Disk> {
        let storaged = self.storaged()?;
        let aberto = StorageCliente::new(storaged).open(&mut self.s.buffer, PARTICAO);
        let _ = ostd::cap::delete(storaged);
        let ep = aberto.ok()?.ok()?;
        let disco = Disk::open(&mut self.s.buffer, self.quota, ep);
        if disco.is_none() {
            let _ = ostd::cap::delete(ep);
        }
        disco
    }

    /// Carrega o maior modelo do tipo pedido que cabe na cota de páginas
    /// grandes.
    fn ler(&mut self, codificador: bool) -> Option<Carregado> {
        let Some(paginas) = self.s.boot.pages().map(Handle::from_raw) else {
            ostd::debug::print("modeld: sem páginas grandes");
            return None;
        };
        let Some(disco) = self.disco() else {
            ostd::debug::print("modeld: sem a partição models");
            return None;
        };
        let mut io = CachedIo::new(disco, CACHE);
        let lido = com_volume(&mut io, &Sha, |v| {
            let lista = v.listar(&[omdl::TEST_PUBLIC_KEY])?;
            for (nome, motivo) in &lista.recusados {
                ostd::debug::print_fmt(format_args!("modeld: {nome}: {motivo}"));
            }
            let mut pacotes = lista.pacotes.iter();
            Ok(pacotes
                .by_ref()
                .filter(|p| p.codificador() == codificador)
                .find_map(|p| copiar(v, p, paginas)))
        });
        io.into_inner().release(&mut self.s.buffer);
        match lido {
            Ok(c) => c,
            Err(e) => {
                ostd::debug::print_fmt(format_args!("modeld: {e}"));
                None
            }
        }
    }

    fn modelo(&mut self) -> Result<&Carregado, AiError> {
        if self.modelo.is_none() {
            self.modelo = self.ler(false);
        }
        self.modelo.as_ref().ok_or(AiError::Unavailable)
    }

    fn codificador(&mut self) -> Result<&Carregado, AiError> {
        if self.codificador.is_none() {
            // O decodificador tem a vez nas páginas grandes: sem ele não há
            // assistente, e sem o codificador ainda há a busca por palavra.
            let _ = self.modelo();
            self.codificador = self.ler(true);
        }
        self.codificador.as_ref().ok_or(AiError::Unavailable)
    }
}

/// Copia o GGUF de `p` para um objeto de páginas grandes e devolve a
/// capability só de leitura; a de escrita é apagada. `None`: não cabe ou o
/// conteúdo não é o assinado.
fn copiar(
    v: &mut Volume<'_, CachedIo<Disk>, Sha>,
    p: &Pacote,
    paginas: Handle,
) -> Option<Carregado> {
    let bytes = p.objeto();
    let Ok(obj) = ostd::cap::create(paginas, ObjectType::MemoryObject, bytes) else {
        ostd::debug::print_fmt(format_args!("modeld: {} não cabe na cota", p.nome));
        return None;
    };
    let ro = copiar_para(v, p, obj, bytes);
    let _ = ostd::cap::delete(obj);
    let ro = match ro {
        Ok(ro) => ro,
        Err(e) => {
            ostd::debug::print_fmt(format_args!("modeld: {}: {e}", p.nome));
            return None;
        }
    };
    let kib = p.gguf >> 10;
    ostd::debug::print_fmt(format_args!("modeld: {} carregado ({kib} KiB)", p.nome));
    Some(Carregado {
        ro,
        info: ModelInfo {
            gguf: p.gguf,
            objeto: bytes,
        },
        nome: p.nome.clone(),
    })
}

fn copiar_para(
    v: &mut Volume<'_, CachedIo<Disk>, Sha>,
    p: &Pacote,
    obj: Handle,
    bytes: u64,
) -> Result<Handle, Recusa> {
    let mut mapa = Mapping::new(SELF, obj, PESOS_VA, bytes, WRITE).map_err(|_| Recusa::Volume)?;
    let destino = mapa.bytes_mut().ok_or(Recusa::Volume)?;
    v.carregar(p, destino)?;
    // Daqui em diante ninguém escreve: o mapeamento sai e o objeto só é
    // alcançado pela cópia sem `WRITE`.
    drop(mapa);
    ostd::cap::mint(obj, Rights::MAP | Rights::READ, 0, None).map_err(|_| Recusa::Volume)
}

impl Model for Servico {
    fn info(&mut self, _: &Contexto) -> Result<ModelInfo, AiError> {
        self.modelo().map(|m| m.info)
    }

    fn nome(&mut self, _: &Contexto) -> Result<&[u8], AiError> {
        self.modelo().map(|m| m.nome.as_bytes())
    }

    fn obter(&mut self, _: &Contexto) -> Result<u64, AiError> {
        self.modelo().map(|m| u64::from(m.ro.raw()))
    }

    fn info_embed(&mut self, _: &Contexto) -> Result<ModelInfo, AiError> {
        self.codificador().map(|m| m.info)
    }

    fn obter_embed(&mut self, _: &Contexto) -> Result<u64, AiError> {
        self.codificador().map(|m| u64::from(m.ro.raw()))
    }
}

/// Atende `Model` em `ep` até o endpoint ser revogado.
fn servir(ep: Handle, reply: Handle, servico: &mut Servico) -> Error {
    let mut corpo = [0u8; 64];
    let mut got = ipc::recv(ep, reply, 0);
    loop {
        let rec = match got {
            Ok(rec) => rec,
            Err(e) => return e,
        };
        // Nenhum método recebe capabilities: as que vierem são apagadas.
        let n_caps = usize::from(rec.msg.info.caps).min(MSG_MAX_CAPS);
        for c in servico.s.buffer.get().caps.into_iter().take(n_caps) {
            let _ = ostd::cap::delete(Handle::from_raw(c));
        }
        let mut saida = [0u8; 80];
        let mut caps_out = [0u64; 1];
        let feito = ipc::copia(&mut servico.s.buffer, &rec.msg, &mut corpo)
            .ok()
            .and_then(|n| {
                let entrada = Entrada {
                    rotulo: rec.msg.label,
                    badge: rec.badge,
                    corpo: &corpo[..n],
                    caps: &[],
                };
                despacha_model(servico, 1, &entrada, &mut saida, &mut caps_out)
            });
        let resposta = match feito {
            Some(d) => {
                ipc::monta(&mut servico.s.buffer, d.rotulo, &saida[..d.corpo]).map(|mut m| {
                    if let (1, Ok(h)) = (d.caps, u32::try_from(caps_out[0])) {
                        servico.s.buffer.get().caps[0] = h;
                        m.info.caps = 1;
                    }
                    m
                })
            }
            None => Ok(Message::new(osvc::REPLY_BAD_MESSAGE, &[])),
        };
        let resposta = match resposta {
            Ok(m) => m,
            Err(e) => return e,
        };
        got = match ipc::reply_recv(ep, reply, &resposta, 0) {
            // O chamador sumiu enquanto a resposta ia: o serviço segue.
            Err(Error::PeerClosed) => ipc::recv(ep, reply, 0),
            outro => outro,
        };
    }
}

fn main(start: Start) -> ! {
    let Ok(mut s) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    if let Some(c) = s
        .boot
        .caps()
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(b"debug"))
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    let ep = s.boot.provided(hash(b"optimus.ai.Model@1"));
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0);
    let (Some(ep), Ok(reply), Ok(())) = (ep.map(Handle::from_raw), reply, s.ready()) else {
        ostd::debug::print("modeld: sem endpoint");
        ostd::thread::exit()
    };
    let mut servico = Servico {
        s,
        quota,
        modelo: None,
        codificador: None,
    };
    let e = servir(ep, reply, &mut servico);
    ostd::debug::print_fmt(format_args!("modeld: fim {e:?}"));
    ostd::thread::exit()
}
