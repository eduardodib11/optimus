//! `root`: o primeiro processo de usuário (SDD v1.0, seção 7.2).
//!
//! O kernel o carrega do bootfs (T-211) e lhe entrega as capabilities
//! iniciais: a cota raiz em `rdi`, o próprio espaço em `rsi` e, em `rdx`,
//! a própria thread e o bootfs, só de leitura (ADRs 0029 e 0096). Nesta
//! versão ele se anuncia, confere o IPC sem par do outro lado, carrega o
//! `hello` do bootfs e conversa com ele (T-212): a saudação pelo buffer de
//! IPC e as idas e voltas que a entrada `hello.rounds` do bootfs pedir
//! (padrão [`DEFAULT_ROUNDS`]). Dividir a memória em cotas e iniciar o
//! `svcmgr` vêm nas próximas tarefas.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use ostd::cap::create;
use ostd::ipc::{self, Buffer, Message};
use ostd::kabi::ipc::FLAG_NONBLOCK;
use ostd::kabi::vm::PAGE_SIZE;
use ostd::kabi::{Error, Handle, ObjectType, Rights, handle_pair, split_handle_pair};
use ostd::process::{self, Spec};
use ostd::rt::Start;
use ostd::vm::Mapping;

#[path = "../../hello/src/proto.rs"]
mod proto;

#[path = "hello_servidor.rs"]
mod hello_servidor;

ostd::entry!(main);

/// Idas e voltas com o `hello` quando o bootfs não diz quantas.
const DEFAULT_ROUNDS: u64 = 1000;
/// Onde o `root` mapeia o bootfs.
const BOOTFS_VA: u64 = 0x4000_0000;
/// Onde o `root` mapeia a tabela de handles de partida (ADR 0036, item 5).
const TABLE_VA: u64 = 0x5000_0000;
/// Faixa dos mapeamentos temporários do carregador.
const SCRATCH_VA: u64 = 0x8000_0000;
/// Cota do `hello`, presa enquanto o `root` vive: ele chega a 457 KiB (T-888).
const HELLO_QUOTA: u64 = 768 << 10;
/// Badge da `DebugLog` que o `root` dá ao `hello`: "hell" em ASCII.
const HELLO_LOG_BADGE: u64 = 0x6865_6c6c;
/// Prioridade do `hello`: a mesma do `root`, para a troca direta do
/// caminho rápido valer nos dois sentidos.
const HELLO_PRIORITY: u8 = 150;
/// Badge da `DebugLog` do `svcmgr`: "svcm" em ASCII.
const SVCMGR_LOG_BADGE: u64 = 0x7376_636d;
/// Cota de partida do `svcmgr` (ADR 0034, item 2): fixa, 8 MiB no M3, 10
/// MiB com o `pcid` (T-402), 13 MiB com o `devmgr` (T-401), cujo heap
/// pede um segmento de 2 MiB, e 14 MiB com o `acpid` (T-405), que não usa
/// heap, 17 MiB com os drivers virtio (T-410 a T-415) e 18 MiB com o
/// `ps2mouse` (T-516) com o `drvcli` (T-514; a cota dele é de 576 KiB para caber) e
/// 19 MiB com o `keyd` (T-518, 512 KiB, com o heap do kernel em 48 MiB) e
/// 21 MiB com o `storaged` (T-520, 768 KiB) e a cota do `drvcli` em 832 KiB,
/// 23 MiB com o `OptFS` no `drvcli` (T-522), que passa a 3 MiB (o heap) e
/// 24 MiB com o `netd` (T-630, 768 KiB; o heap do kernel passa a 52 MiB, que
/// dá ao `root` 45,5 MiB de cota para o bootfs maior e o `svcmgr`) e
/// 28 MiB com o `netd` em 4 MiB (T-635: o TCP aloca buffers, e o heap do
/// `ostd` toma segmentos de 2 MiB; o heap do kernel passa a 60 MiB, porque o
/// `root` já gasta uns 21 MiB da cota com o bootfs de 13,5 MiB e os dele) e
/// 30 MiB com o `netd` em 6 MiB (T-636: os buffers crescem até 256 KiB, dentro
/// de um orçamento de 2,5 MiB; o heap passa a 64 MiB) e
/// 35 MiB com o `tlsd` (T-654, 5 MiB) e
/// 36 MiB com o `displayd` (T-713, 1 MiB; o heap do kernel passa a 68 MiB) e
/// 38 MiB com o quadro de 640x480 do `virtio-gpu` e o `cockpit` de teste
/// (o heap passa a 70 MiB) e
/// 43 MiB com a Faixa de Confiança no `displayd` (T-714, 6 MiB: a fonte e o
/// heap; o heap do kernel passa a 78 MiB) e
/// 55 MiB com o `memd` em 3 MiB (T-749: os registros de páginas ficam no
/// heap) junto da imagem do cockpit com os tokens (T-746); o heap do kernel
/// passa a 92 MiB,
/// 56 MiB com o `optfs` (T-814, 512 KiB; o heap do kernel passa a 94 MiB),
/// 57 MiB com o `policyd` (T-835, 768 KiB; o heap do kernel fica em 94 MiB,
/// porque a imagem sem depuração, da T-859, deixou folga na cota raiz) e
/// 60 MiB com o `optfs` montando o volume (T-814: 4 MiB com o heap, o cache e
/// a thread da senha; os manifestos somam 59,4 MiB na imagem do Cockpit, e o
/// heap do kernel passa a 98 MiB para a cota raiz manter a folga) e
/// 61 MiB com o `statd` (T-819, 512 KiB; o heap do kernel passa a 99 MiB) e
/// 99 MiB com as telas até 1920x1080 (T-872: o `cockpit` em 40 MiB, o
/// `displayd` em 8 MiB e o `virtio-gpu` em 10 MiB); o heap do kernel passa a
/// 143 MiB e
/// 103 MiB com o `modeld` (T-827, 4 MiB; o heap do kernel passa a 148 MiB) e
/// 127 MiB com o `oie` (T-827, 24 MiB; o heap do kernel passa a 176 MiB) e
/// 152 MiB com lugar para os outros serviços do M8 (T-888): o heap fica em
/// 176 MiB, e a folga do kernel nele (`kcap`), que crescia com o limite, para
/// em 6 MiB;
/// 154 MiB com o `Embed@1` (T-828: o `oie` vai a 22 MiB pelos buffers do
/// codificador); e
/// 164 MiB sem a cópia do bootfs na cota raiz (ADR 0096). Ela tem 170 MiB e
/// paga isto e o próprio `root`, que gasta uns 2 MiB. O `xtask` confere a soma
/// dos manifestos ao montar a imagem.
const SVCMGR_QUOTA: u64 = 164 << 20;
/// Prioridade do `svcmgr`: 200, faixa de drivers, por exceção (ADR 0034).
const SVCMGR_PRIORITY: u8 = 200;
/// Badge com que o `root` identifica o `svcmgr` no próprio endpoint.
const ROOT_BADGE: u64 = 1;
/// Rótulo do "olá" do `svcmgr` ao `root`.
const LABEL_OLA: u64 = 1;
/// Respostas do `root` ao `svcmgr`.
const LABEL_OK: u64 = 0;
const LABEL_ACCESS_DENIED: u64 = 1;
/// Quanto o `root` espera o `svcmgr` terminar, no máximo, em ns (as janelas
/// do `xtask` com TLS sob TCG passam de 30 s, e o `bench-ai` do Básico, com a
/// carga do 3B, passa de 10 min). O boot por slot não tem prazo de vida (ADR
/// 0057, item 12).
const SVCMGR_LIFE_NS: u64 = 1_150_000_000_000;
/// De quanto em quanto o `root` olha a morte do `svcmgr`, em ns.
const SVCMGR_TICK_NS: u64 = 20_000_000;
/// Quanto o `root` espera o primeiro contato do `svcmgr`, em ns.
const SVCMGR_WAIT_NS: u64 = 2_000_000_000;

/// Capabilities iniciais.
#[derive(Clone, Copy)]
struct Boot {
    quota: Handle,
    aspace: Handle,
    thread: Handle,
    bootfs: Handle,
    /// `DebugLog` da tabela de partida, 0 se a tabela não a trouxer.
    log: Handle,
    /// Anel do log do kernel (ADR 0036, item 6), 0 se não houver.
    klog: Handle,
    /// Cota de dispositivo e janela ECAM da tabela de partida (T-402); 0
    /// se ausentes.
    device: Handle,
    ecam: Handle,
    /// Cópia da DSDT (`kernel:acpi`; T-405); 0 se não houver.
    dsdt: Handle,
    /// Linhas de pressão de memória, baixa e crítica (ADR 0038, item 5); 0
    /// se ausentes.
    pressure: [Handle; 2],
    /// Cota de páginas grandes (ADR 0082, item 6); 0 se não houver reserva.
    pages: Handle,
    /// Página de contadores do kernel (`kernel:stats`; ADR 0089, item 2); 0
    /// se ausente.
    stats: Handle,
    /// `kernel:boot` (ADR 0057, item 10); 0 fora do boot por slot.
    kernel_ntfy: Handle,
}

/// Sem ninguém no endpoint, receber com prazo vencido dá `TimedOut` e
/// enviar sem bloquear dá `WouldBlock` (T-208).
fn ipc_alone(quota: Handle) -> Result<(), Error> {
    let ep = create(quota, ObjectType::Endpoint, 0)?;
    let reply = create(quota, ObjectType::Reply, 0)?;
    if ipc::recv(ep, reply, 1) != Err(Error::TimedOut) {
        return Err(Error::InvalidArgument);
    }
    let mut msg = Message::new(1, &[2, 3]);
    msg.info.flags = FLAG_NONBLOCK;
    if ipc::send(ep, &msg, 0) != Err(Error::WouldBlock) {
        return Err(Error::InvalidArgument);
    }
    let _ = (ostd::cap::delete(ep), ostd::cap::delete(reply));
    Ok(())
}

/// Número decimal em ASCII, com espaços em volta.
fn decimal(bytes: &[u8]) -> Option<u64> {
    core::str::from_utf8(bytes).ok()?.trim().parse().ok()
}

/// Mapeia o bootfs inteiro (o tamanho vem do cabeçalho OBFS).
fn map_bootfs(b: Boot) -> Result<Mapping, Error> {
    let len = {
        let head = Mapping::new(b.aspace, b.bootfs, BOOTFS_VA, PAGE_SIZE, 0)?;
        let field = head.bytes().get(32..40).ok_or(Error::InvalidArgument)?;
        u64::from_le_bytes(field.try_into().map_err(|_| Error::InvalidArgument)?)
    };
    Mapping::new(b.aspace, b.bootfs, BOOTFS_VA, len, 0)
}

/// Carrega o `hello`, dá a ele o endpoint e o inicia; devolve o endpoint
/// (para receber) e as voltas pedidas.
fn spawn_hello(b: Boot) -> Result<(Handle, u64), Error> {
    let fs_map = map_bootfs(b)?;
    let fs = obfs::Image::parse(fs_map.bytes()).map_err(|_| Error::InvalidArgument)?;
    let elf = fs.find("hello").ok_or(Error::InvalidArgument)?;
    let rounds = fs
        .find("hello.rounds")
        .and_then(|e| decimal(e.data))
        .unwrap_or(DEFAULT_ROUNDS);
    let child = process::load(&Spec {
        elf: elf.data,
        quota: b.quota,
        quota_bytes: HELLO_QUOTA,
        own_aspace: b.aspace,
        scratch_va: SCRATCH_VA,
        priority: HELLO_PRIORITY,
    })?;
    let ep = create(b.quota, ObjectType::Endpoint, 0)?;
    let ep_child = child.give(ep, Rights::SEND, proto::BADGE)?;
    let exception = child.give(ep, Rights::SEND, proto::EXCEPTION_BADGE)?;
    let thread = child.give(child.thread, Rights::WRITE_STATE, 0)?;
    let aspace = child.give(child.aspace, Rights::MAP | Rights::UNMAP, 0)?;
    let quota = child.give(child.quota, Rights::CREATE, 0)?;
    // A `DebugLog` vai com `WRITE` e um badge próprio do `hello`. Em
    // `args[2]`, a parte alta leva o handle dela e a baixa, as voltas.
    let small = u32::try_from(rounds).map_err(|_| Error::InvalidArgument)?;
    let log = if b.log.raw() == 0 {
        0
    } else {
        child.give(b.log, Rights::WRITE, HELLO_LOG_BADGE)?.raw()
    };
    ostd::thread::set_exception_handler(child.thread, Some(exception))?;
    child.start([
        handle_pair(ep_child, thread),
        handle_pair(aspace, quota),
        (u64::from(log) << 32) | u64::from(small),
    ])?;
    Ok((ep, rounds))
}

/// Estado do atendimento ao `hello`: a implementação do protocolo OIDL
/// (`idl/optimus/hello.oidl`) e as contagens que o `root` confere no fim.
struct Atende {
    next: u64,
    bad: u64,
    t0: u64,
    feitas: u64,
    erros: u64,
    encerrou: bool,
}

#[allow(clippy::many_single_char_names, reason = "nomes do IDL: a..f")]
impl hello_servidor::Hello for Atende {
    fn saudacao(&mut self, _ctx: &hello_servidor::Contexto, texto: &str) -> Result<u64, u8> {
        ostd::debug::print("root: o hello disse:");
        ostd::debug::print(texto);
        Ok(texto.len() as u64)
    }

    fn ping(
        &mut self,
        _ctx: &hello_servidor::Contexto,
        a: u64,
        b: u64,
        c: u64,
        d: u64,
        e: u64,
        f: u64,
    ) -> Result<hello_servidor::Seis, u8> {
        if self.next == 0 {
            self.t0 = ostd::time::now_ns();
        }
        let ok = [a, b, c, d, e, f]
            .iter()
            .enumerate()
            .all(|(k, &w)| w == proto::word(self.next, k as u64));
        self.bad += u64::from(!ok);
        self.next += 1;
        Ok(hello_servidor::Seis {
            w0: a.wrapping_add(1),
            w1: b.wrapping_add(1),
            w2: c.wrapping_add(1),
            w3: d.wrapping_add(1),
            w4: e.wrapping_add(1),
            w5: f.wrapping_add(1),
        })
    }

    fn bye(&mut self, _ctx: &hello_servidor::Contexto, voltas: u64, erros: u64) -> Result<(), u8> {
        self.feitas = voltas;
        self.erros = erros;
        self.encerrou = true;
        Ok(())
    }
}

/// Atende o `hello` até a despedida; `Ok` se as voltas conferiram.
fn serve(b: Boot, ep: Handle, rounds: u64, buffer: &mut Buffer) -> Result<(), Error> {
    let reply = create(b.quota, ObjectType::Reply, 0)?;
    let mut st = Atende {
        next: 0,
        bad: 0,
        t0: 0,
        feitas: 0,
        erros: 0,
        encerrou: false,
    };
    let mut corpo = [0u8; 256];
    let mut saida = [0u8; 64];
    let mut rec = ipc::recv(ep, reply, 0)?;
    loop {
        if rec.badge == proto::EXCEPTION_BADGE {
            ostd::debug::print_fmt(format_args!(
                "root: exceção no hello: rótulo {:#x}",
                rec.msg.label
            ));
            return Err(Error::Cancelled);
        }
        let ctx = hello_servidor::Contexto { badge: rec.badge };
        let resp = if let Some((rotulo, w)) =
            hello_servidor::despacha_hello_palavras(&mut st, rec.msg.label, &rec.msg.words, &ctx)
        {
            Message::new(rotulo, &w)
        } else {
            let n = ipc::copia(buffer, &rec.msg, &mut corpo)?;
            let entrada = hello_servidor::Entrada {
                rotulo: rec.msg.label,
                badge: rec.badge,
                corpo: &corpo[..n],
                caps: &[],
            };
            let Some(d) = hello_servidor::despacha_hello(&mut st, 0, &entrada, &mut saida, &mut [])
            else {
                return Err(Error::InvalidArgument);
            };
            ipc::monta(buffer, d.rotulo, &saida[..d.corpo])?
        };
        if st.encerrou {
            ipc::send(reply, &resp, 0)?;
            break;
        }
        rec = ipc::reply_recv(ep, reply, &resp, 0)?;
    }
    let ns = ostd::time::now_ns() - st.t0;
    ostd::debug::print_fmt(format_args!(
        "root: {} ns por ida e volta com o hello",
        ns / rounds.max(1)
    ));
    if st.feitas == rounds && st.next == rounds && st.bad == 0 && st.erros == 0 {
        ostd::debug::print_fmt(format_args!("root: hello: {rounds} idas e voltas sem erro"));
        Ok(())
    } else {
        ostd::debug::print_fmt(format_args!(
            "root: hello: {}/{rounds} voltas, {}+{} erros",
            st.next, st.bad, st.erros
        ));
        Err(Error::InvalidArgument)
    }
}

fn hello(b: Boot) -> Result<(), Error> {
    let mut buffer = Buffer::new(b.quota, b.aspace, b.thread, ipc::DEFAULT_BUFFER_VA)?;
    let (ep, rounds) = spawn_hello(b)?;
    serve(b, ep, rounds, &mut buffer)
}

/// Acha o bootfs na tabela de handles de partida, lendo-a só por leitura.
fn bootfs_from_table(aspace: Handle, table: Handle) -> Result<Handle, Error> {
    table_entry(aspace, table, ostd::kabi::startup::KIND_BOOTFS)
}

/// Handle da primeira entrada do tipo `kind` na tabela de partida.
fn table_entry(aspace: Handle, table: Handle, kind: u32) -> Result<Handle, Error> {
    table_entry_nth(aspace, table, kind, 0)
}

/// Handle da entrada de índice `nth` entre as do tipo `kind`.
fn table_entry_nth(aspace: Handle, table: Handle, kind: u32, nth: usize) -> Result<Handle, Error> {
    use ostd::kabi::startup::{ENTRY_BYTES, HEADER_BYTES, MAGIC, MAX_ENTRIES};
    let map = Mapping::new(aspace, table, TABLE_VA, PAGE_SIZE, 0)?;
    let bytes = map.bytes();
    let word = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
    };
    if word(0) != Some(MAGIC) {
        return Err(Error::InvalidArgument);
    }
    let count = word(4).ok_or(Error::InvalidArgument)? as usize;
    if count > MAX_ENTRIES {
        return Err(Error::InvalidArgument);
    }
    let mut seen = 0;
    for i in 0..count {
        let at = HEADER_BYTES + i * ENTRY_BYTES;
        if word(at) == Some(kind) {
            if seen != nth {
                seen += 1;
                continue;
            }
            let raw = word(at + 4).ok_or(Error::InvalidArgument)?;
            return Ok(Handle::from_raw(raw));
        }
    }
    Err(Error::InvalidArgument)
}

/// Carrega o `svcmgr` do bootfs com a própria cota de partida, dá a ele o
/// endpoint do `root` (badge [`ROOT_BADGE`]), o bootfs só de leitura e a
/// cota, e o inicia. Devolve o endpoint para atender o primeiro contato, o
/// `CapSpace` dele e as palavras da resposta: os handles, já na tabela dele,
/// das duas linhas de pressão, da cota de páginas grandes, da página de
/// contadores e da `kernel:boot` (0 se ausentes).
///
/// A capability da thread do `svcmgr` não vai para o `CapSpace` dele (ADR
/// 0034, item 2): a thread já guarda a tabela, e a tabela guardar a thread
/// fecharia o ciclo da ADR 0029, que deixaria o processo inteiro preso na
/// cota depois da saída. Para mexer em si mesmo, o `svcmgr` usa
/// `thread = 0` (ADR 0039, item 3).
fn spawn_svcmgr(b: Boot) -> Result<(Handle, Handle, [u64; 5]), Error> {
    let fs_map = map_bootfs(b)?;
    let fs = obfs::Image::parse(fs_map.bytes()).map_err(|_| Error::InvalidArgument)?;
    let elf = fs.find("svcmgr").ok_or(Error::InvalidArgument)?;
    let child = process::load(&Spec {
        elf: elf.data,
        quota: b.quota,
        quota_bytes: SVCMGR_QUOTA,
        own_aspace: b.aspace,
        scratch_va: SCRATCH_VA,
        priority: SVCMGR_PRIORITY,
    })?;
    let ep = create(b.quota, ObjectType::Endpoint, 0)?;
    let ep_child = child.give(ep, Rights::SEND, ROOT_BADGE)?;
    let bootfs = child.give(b.bootfs, Rights::READ | Rights::MAP, 0)?;
    // `SPLIT`: o `svcmgr` tira dela as cotas dos serviços (ADR 0034, item 5).
    let quota = child.give(child.quota, Rights::CREATE | Rights::SPLIT, 0)?;
    // `kernel:debug` do pool (ADR 0036, item 5): o `svcmgr` escreve com ela
    // e a repassa a quem o manifesto pedir.
    let log = if b.log.raw() == 0 {
        Handle::from_raw(0)
    } else {
        child.give(b.log, Rights::WRITE, SVCMGR_LOG_BADGE)?
    };
    // `kernel:log` do pool: o anel do log do kernel, só leitura, para o
    // `logd` (ADR 0036, item 6).
    let klog = if b.klog.raw() == 0 {
        Handle::from_raw(0)
    } else {
        child.give(b.klog, Rights::READ | Rights::MAP, 0)?
    };
    // `kernel:mem-pressure` do pool: as duas linhas (ADR 0038, item 5),
    // cujos handles no `svcmgr` vão nas palavras da resposta ao anúncio. O
    // `root` apaga as dele: a linha vive só enquanto o `svcmgr` e o `memd`
    // a seguram, e a `Notification` que o `memd` liga a ela não fica presa
    // na cota depois que os dois saem.
    let mut words = [0u64; 5];
    for (slot, line) in words.iter_mut().zip(b.pressure) {
        if line.raw() != 0 {
            *slot = u64::from(child.give(line, Rights::BIND | Rights::ACK, 0)?.raw());
            let _ = ostd::cap::delete(line);
        }
    }
    // A cota de páginas grandes vai junto: o `svcmgr` a reparte entre os
    // serviços com `mem:pages:` (ADR 0082, item 6).
    if b.pages.raw() != 0 {
        let pages = child.give(b.pages, Rights::CREATE | Rights::SPLIT, 0)?;
        words[2] = u64::from(pages.raw());
    }
    // `kernel:stats` do pool: a página de contadores, só leitura (ADR 0089).
    if b.stats.raw() != 0 {
        words[3] = u64::from(child.give(b.stats, Rights::READ | Rights::MAP, 0)?.raw());
    }
    // A `kernel:boot` fica só com o `svcmgr`: o `root` apaga a dele.
    if b.kernel_ntfy.raw() != 0 {
        words[4] = u64::from(child.give(b.kernel_ntfy, Rights::SIGNAL, 0)?.raw());
        let _ = ostd::cap::delete(b.kernel_ntfy);
    }
    child.start([
        u64::from(ep_child.raw()),
        handle_pair(bootfs, quota),
        handle_pair(log, klog),
    ])?;
    Ok((ep, child.cspace, words))
}

/// Atende o primeiro contato do `svcmgr` no endpoint do `root`. Só o badge
/// [`ROOT_BADGE`] é aceito; qualquer outro recebe `AccessDenied` e o
/// atendimento termina com erro.
fn atende_svcmgr(b: Boot, ep: Handle, reply: Handle, words: [u64; 5]) -> Result<(), Error> {
    let deadline = ostd::time::now_ns() + SVCMGR_WAIT_NS;
    let rec = ipc::recv(ep, reply, deadline)?;
    if rec.badge != ROOT_BADGE || rec.msg.label != LABEL_OLA {
        ipc::send(reply, &Message::new(LABEL_ACCESS_DENIED, &[]), 0)?;
        ostd::debug::print("root: chamada recusada no endpoint do svcmgr");
        return Err(Error::AccessDenied);
    }
    // A resposta leva a janela ECAM e a cota de dispositivo (T-402), que o
    // `svcmgr` põe no pool como `kernel:ecam` e `kernel:device`.
    let mut ok = Message::new(LABEL_OK, &words);
    let mut buffer = None;
    if b.ecam.raw() != 0 && b.device.raw() != 0 {
        let mut buf = Buffer::new(b.quota, b.aspace, b.thread, ipc::DEFAULT_BUFFER_VA)?;
        buf.get().caps[..3].copy_from_slice(&[b.ecam.raw(), b.device.raw(), b.dsdt.raw()]);
        ok.info.caps = if b.dsdt.raw() == 0 { 2 } else { 3 };
        buffer = Some(buf);
    }
    ipc::send(reply, &ok, 0)?;
    drop(buffer);
    ostd::debug::print("root: o svcmgr se anunciou e foi aceito");
    Ok(())
}

/// Depois do anúncio, o `root` fica em `ipc_recv` no seu endpoint (ADR
/// 0034, item 2) até o `svcmgr` morrer. `optimus.root.Root@1` ainda não tem
/// métodos atendidos: toda chamada recebe `AccessDenied`. Desiste depois de
/// [`SVCMGR_LIFE_NS`], salvo no boot por slot, que não tem prazo.
fn espera_svcmgr(b: Boot, ep: Handle, reply: Handle, cspace: Handle) -> Result<(), Error> {
    let ntfy = create(b.quota, ObjectType::Notification, 0)?;
    ostd::cap::bind_notify(cspace, ntfy, 1)?;
    let give_up = if ostd::boot::by_slot() {
        u64::MAX
    } else {
        ostd::time::now_ns().saturating_add(SVCMGR_LIFE_NS)
    };
    let mut dead = false;
    while !dead && ostd::time::now_ns() < give_up {
        let tick = ostd::time::now_ns().saturating_add(SVCMGR_TICK_NS);
        if ipc::recv(ep, reply, tick.min(give_up)).is_ok() {
            let _ = ipc::send(reply, &Message::new(LABEL_ACCESS_DENIED, &[]), 0);
        }
        dead = ostd::cap::ntfy_poll(ntfy).unwrap_or(0) != 0;
    }
    let _ = ostd::cap::bind_notify(cspace, ntfy, 0);
    let _ = ostd::cap::delete(ntfy);
    if dead {
        ostd::debug::print("root: o svcmgr terminou");
        Ok(())
    } else {
        Err(Error::TimedOut)
    }
}

/// Cria o `svcmgr`, atende o contato dele e espera ele terminar.
fn svcmgr(b: Boot) -> Result<(), Error> {
    let (ep, cspace, words) = spawn_svcmgr(b)?;
    let reply = create(b.quota, ObjectType::Reply, 0)?;
    atende_svcmgr(b, ep, reply, words)?;
    espera_svcmgr(b, ep, reply, cspace)
}

fn main(start: Start) -> ! {
    let [quota, aspace, rdx] = start.args;
    let (thread, table) = split_handle_pair(rdx);
    let handle = |raw: u64| Handle::from_raw(u32::try_from(raw).unwrap_or(0));
    if let Ok(log) = table_entry(handle(aspace), table, ostd::kabi::startup::KIND_DEBUG_LOG) {
        ostd::debug::set_log(log);
    }
    let bootfs = match bootfs_from_table(handle(aspace), table) {
        Ok(h) => h,
        Err(e) => {
            ostd::debug::print_fmt(format_args!("root: tabela de partida inválida: {e:?}"));
            ostd::thread::exit()
        }
    };
    let boot = Boot {
        quota: handle(quota),
        aspace: handle(aspace),
        thread,
        bootfs,
        log: table_entry(handle(aspace), table, ostd::kabi::startup::KIND_DEBUG_LOG)
            .unwrap_or(Handle::from_raw(0)),
        klog: table_entry(handle(aspace), table, ostd::kabi::startup::KIND_KERNEL_LOG)
            .unwrap_or(Handle::from_raw(0)),
        device: table_entry(
            handle(aspace),
            table,
            ostd::kabi::startup::KIND_DEVICE_QUOTA,
        )
        .unwrap_or(Handle::from_raw(0)),
        ecam: table_entry(handle(aspace), table, ostd::kabi::startup::KIND_ECAM)
            .unwrap_or(Handle::from_raw(0)),
        dsdt: table_entry(handle(aspace), table, ostd::kabi::startup::KIND_ACPI_DSDT)
            .unwrap_or(Handle::from_raw(0)),
        pages: table_entry(handle(aspace), table, ostd::kabi::startup::KIND_PAGES_QUOTA)
            .unwrap_or(Handle::from_raw(0)),
        pressure: [0, 1].map(|nth| {
            table_entry_nth(
                handle(aspace),
                table,
                ostd::kabi::startup::KIND_PRESSURE,
                nth,
            )
            .unwrap_or(Handle::from_raw(0))
        }),
        stats: table_entry(handle(aspace), table, ostd::kabi::startup::KIND_STATS)
            .unwrap_or(Handle::from_raw(0)),
        kernel_ntfy: table_entry(handle(aspace), table, ostd::kabi::startup::KIND_BOOT)
            .unwrap_or(Handle::from_raw(0)),
    };
    ostd::rt::init(ostd::rt::Env { quota: boot.quota });
    ostd::debug::print("root: iniciado");
    match ipc_alone(boot.quota) {
        Ok(()) => ostd::debug::print("root: IPC sem par: TimedOut e WouldBlock"),
        Err(_) => ostd::debug::print("root: IPC sem par falhou"),
    }
    if let Err(e) = hello(boot) {
        ostd::debug::print_fmt(format_args!("root: conversa com o hello falhou: {e:?}"));
    }
    if let Err(e) = svcmgr(boot) {
        ostd::debug::print_fmt(format_args!("root: svcmgr: {e:?}"));
    }
    ostd::thread::exit()
}
