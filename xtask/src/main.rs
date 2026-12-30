//! `cargo xtask`: orquestrador de build, imagem, QEMU e verificações (SDD v1.0, seção 16.3).
//!
//! Sem dependências externas: só `std` e as ferramentas do host (`cargo`, QEMU, OVMF).

#![forbid(unsafe_code)]

extern crate alloc;

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{env, fs, sync::mpsc, thread};

mod ai_exec;
mod arquivos;
mod asm_policy;
mod ataque;
mod bench;
mod bench_ai;
mod bench_cockpit;
mod bench_io;
mod bench_net;
mod caos_ia;
mod conversa;
mod converter;
mod cotas;
mod fs_suite;
mod memoria;
mod metas;
mod modelos;
mod paginas_grandes;
mod perfil;
mod politica;
mod ponta;
mod qualidade;
mod senha_faixa;
mod sintetico;
mod slot;
mod telas;
mod unsafe_budget;
mod web;

/// Alvo do kernel no lugar de `x86_64-optimus-kernel`: alvos próprios em JSON
/// exigem `-Zbuild-std`, que não existe no Rust estável (ADR 0025).
const KERNEL_TARGET: &str = "x86_64-unknown-none";
/// Alvo de usuário no lugar de `x86_64-optimus` (ADR 0025).
const USER_TARGET: &str = "x86_64-unknown-none";
const UEFI_TARGET: &str = "x86_64-unknown-uefi";

/// Crates do sistema e o alvo de cada uma.
const CRATES: &[(&str, &str, &str)] = &[
    ("optboot", "boot/optboot/src/main.rs", UEFI_TARGET),
    ("kabi", "kernel/kabi/src/lib.rs", KERNEL_TARGET),
    ("okernel", "kernel/okernel/src/main.rs", KERNEL_TARGET),
    ("oelf", "lib/oelf/src/lib.rs", KERNEL_TARGET),
    ("omdl", "lib/omdl/src/lib.rs", KERNEL_TARGET),
    ("optcrypt", "lib/optcrypt/src/lib.rs", KERNEL_TARGET),
    ("oie", "ai/oie/src/lib.rs", USER_TARGET),
    ("obfs", "lib/obfs/src/lib.rs", KERNEL_TARGET),
    ("optfs-format", "lib/optfs-format/src/lib.rs", KERNEL_TARGET),
    ("ogpt", "lib/ogpt/src/lib.rs", KERNEL_TARGET),
    ("ox509", "lib/ox509/src/lib.rs", KERNEL_TARGET),
    ("otls", "lib/otls/src/lib.rs", KERNEL_TARGET),
    ("optfs", "lib/optfs/src/lib.rs", KERNEL_TARGET),
    ("oalloc", "lib/oalloc/src/lib.rs", KERNEL_TARGET),
    ("ocoll", "lib/ocoll/src/lib.rs", KERNEL_TARGET),
    ("olz4", "lib/olz4/src/lib.rs", KERNEL_TARGET),
    ("oidl-rt", "lib/oidl-rt/src/lib.rs", KERNEL_TARGET),
    ("catalogo", "ai/catalogo/src/lib.rs", KERNEL_TARGET),
    ("osvc", "lib/osvc/src/lib.rs", KERNEL_TARGET),
    ("odev", "lib/odev/src/lib.rs", KERNEL_TARGET),
    ("olegacy", "lib/olegacy/src/lib.rs", KERNEL_TARGET),
    ("oinput", "lib/oinput/src/lib.rs", KERNEL_TARGET),
    ("opci", "lib/opci/src/lib.rs", KERNEL_TARGET),
    ("virtio-core", "lib/virtio-core/src/lib.rs", KERNEL_TARGET),
    ("vdrv", "lib/vdrv/src/lib.rs", USER_TARGET),
    ("ostd", "lib/ostd/src/lib.rs", USER_TARGET),
    ("root", "services/root/src/main.rs", USER_TARGET),
    ("hello", "services/hello/src/main.rs", USER_TARGET),
    ("svcmgr", "services/svcmgr/src/main.rs", USER_TARGET),
    ("memd", "services/memd/src/main.rs", USER_TARGET),
    ("timed", "services/timed/src/main.rs", USER_TARGET),
    ("statd", "services/statd/src/main.rs", USER_TARGET),
    ("logd", "services/logd/src/main.rs", USER_TARGET),
    ("pcid", "services/pcid/src/main.rs", USER_TARGET),
    ("acpid", "services/acpid/src/main.rs", USER_TARGET),
    ("devmgr", "services/devmgr/src/main.rs", USER_TARGET),
    ("drvteste", "services/drvteste/src/main.rs", USER_TARGET),
    ("virtio-blk", "services/virtio-blk/src/main.rs", USER_TARGET),
    ("virtio-rng", "services/virtio-rng/src/main.rs", USER_TARGET),
    (
        "virtio-console",
        "services/virtio-console/src/main.rs",
        USER_TARGET,
    ),
    (
        "virtio-input",
        "services/virtio-input/src/main.rs",
        USER_TARGET,
    ),
    ("virtio-net", "services/virtio-net/src/main.rs", USER_TARGET),
    ("virtio-gpu", "services/virtio-gpu/src/main.rs", USER_TARGET),
    ("rtcd", "services/rtcd/src/main.rs", USER_TARGET),
    ("inputd", "services/inputd/src/main.rs", USER_TARGET),
    ("i8042d", "services/i8042d/src/main.rs", USER_TARGET),
    ("ps2mouse", "services/ps2mouse/src/main.rs", USER_TARGET),
    ("drvcli", "services/drvcli/src/main.rs", USER_TARGET),
    ("gpu-hal", "lib/gpu-hal/src/lib.rs", KERNEL_TARGET),
    ("displayd", "services/displayd/src/main.rs", USER_TARGET),
    ("surfcli", "services/surfcli/src/app.rs", USER_TARGET),
    ("cockpit", "services/cockpit/src/main.rs", USER_TARGET),
    ("hudcli", "services/hudcli/src/main.rs", USER_TARGET),
    ("memcli", "services/memcli/src/main.rs", USER_TARGET),
    ("polcli", "services/polcli/src/main.rs", USER_TARGET),
    ("storaged", "services/storaged/src/main.rs", USER_TARGET),
    ("keyd", "services/keyd/src/main.rs", USER_TARGET),
    ("optfsd", "services/optfsd/src/main.rs", USER_TARGET),
    ("modeld", "services/modeld/src/main.rs", USER_TARGET),
    ("oied", "ai/oied/src/main.rs", USER_TARGET),
    ("fscli", "services/fscli/src/main.rs", USER_TARGET),
    ("onet", "lib/onet/src/lib.rs", KERNEL_TARGET),
    ("odot", "lib/odot/src/lib.rs", KERNEL_TARGET),
    ("ojson", "lib/ojson/src/lib.rs", KERNEL_TARGET),
    ("ohud", "lib/ohud/src/lib.rs", KERNEL_TARGET),
    ("ohttp", "lib/ohttp/src/lib.rs", KERNEL_TARGET),
    ("ops", "ai/ops/src/lib.rs", KERNEL_TARGET),
    ("ai-exec", "ai/exec/src/lib.rs", KERNEL_TARGET),
    ("ofont", "lib/ofont/src/lib.rs", KERNEL_TARGET),
    ("otoken", "lib/otoken/src/lib.rs", KERNEL_TARGET),
    ("forge", "lib/forge/src/lib.rs", KERNEL_TARGET),
    ("holo", "lib/holo/src/lib.rs", KERNEL_TARGET),
    ("ogguf", "lib/ogguf/src/lib.rs", KERNEL_TARGET),
    ("opl", "ai/opl/src/lib.rs", KERNEL_TARGET),
    ("ai-memory", "ai/memory/src/lib.rs", KERNEL_TARGET),
    ("ogbnf", "lib/ogbnf/src/lib.rs", KERNEL_TARGET),
    ("policyd", "services/policyd/src/main.rs", USER_TARGET),
    ("auditd", "services/auditd/src/main.rs", USER_TARGET),
    ("netd", "services/netd/src/main.rs", USER_TARGET),
    ("netcli", "services/netcli/src/main.rs", USER_TARGET),
    ("tlsd", "services/tlsd/src/main.rs", USER_TARGET),
    ("utest", "services/utest/src/main.rs", USER_TARGET),
    ("oai", "lib/oai/src/lib.rs", KERNEL_TARGET),
    ("oie-roteiro", "ai/oie-roteiro/src/main.rs", USER_TARGET),
    ("oie-teste", "ai/oie-teste/src/main.rs", USER_TARGET),
    ("ai-planner", "ai/planner/src/main.rs", USER_TARGET),
    ("planner-teste", "ai/planner-teste/src/main.rs", USER_TARGET),
    ("ai-router", "ai/router/src/main.rs", USER_TARGET),
    ("router-teste", "ai/router-teste/src/chat.rs", USER_TARGET),
    ("ai-reader", "ai/reader/src/main.rs", USER_TARGET),
    ("reader-teste", "ai/reader-teste/src/main.rs", USER_TARGET),
    ("ai-exec", "ai/exec/src/main.rs", USER_TARGET),
    ("fetchd", "ai/fetchd/src/main.rs", USER_TARGET),
    ("fetch-teste", "ai/fetch-teste/src/main.rs", USER_TARGET),
    ("ai-memory", "ai/memory/src/main.rs", USER_TARGET),
    ("memoria-teste", "ai/memoria-teste/src/main.rs", USER_TARGET),
    ("exec-cli", "ai/exec-cli/src/cockpit.rs", USER_TARGET),
    ("vigia", "ai/vigia/src/main.rs", USER_TARGET),
    ("okfuzz", "fuzz/okfuzz/src/main.rs", USER_TARGET),
];

/// Bibliotecas portáveis cujos testes rodam no host.
const HOST_TESTED: &[&str] = &[
    "oalloc",
    "obfs",
    "optfs-format",
    "ogpt",
    "ox509",
    "otls",
    "optfs",
    "ocoll",
    "olz4",
    "oelf",
    "omdl",
    "optcrypt",
    "oie",
    "modeld",
    "oied",
    "oidl-rt",
    "catalogo",
    "osvc",
    "odev",
    "opci",
    "svcmgr",
    "timed",
    "statd",
    "virtio-core",
    "acpid",
    "mktz",
    "olegacy",
    "oinput",
    "onet",
    "odot",
    "ojson",
    "ohud",
    "ohttp",
    "ops",
    "ofont",
    "otoken",
    "forge",
    "holo",
    "ogguf",
    "opl",
    "ogbnf",
    "policyd",
    "auditd",
    "gpu-hal",
    "displayd",
    "cockpit",
    "hudcli",
    "memcli",
    "oai",
    "oie-roteiro",
    "ai-exec",
    "ai-memory",
    "ai-planner",
    "ai-router",
    "router-treino",
    "bancada-ia",
    "qualidade-ia",
    "ataques-ia",
    "ai-reader",
    "fetchd",
];

const PROFILES: &[&str] = &["lite", "medio", "basic", "default", "premium", "server"];

/// O `virtio-gpu` dos cenários: uma tela de 640x480, o tamanho que as capturas
/// conferem. Os maiores ficam em [`telas`].
const VGPU: &str = "virtio-gpu-pci,id=vgpu,disable-legacy=on,xres=640,yres=480";

/// Textos que o smoke test exige na serial.
const BOOT_MARKERS: &[&str] = &[
    "optboot",
    "optboot: kernel carregado",
    "optboot: mapa de memória",
    "optboot: KASLR",
    "entradas verificadas (BLAKE3)",
    "saindo dos serviços de boot",
    "okernel: hello",
    "okernel: GDT, TSS e IDT carregadas",
    "okernel: kaslr_slide",
    DIRECT_MAP_LINE,
    "okernel: mapa de memória",
    "okernel: identidade removida",
    "okernel: heap: slab   16 B",
    "okernel: cota raiz de ",
    "okernel: relógio: TSC de",
    "okernel: root carregado do bootfs",
    "root: iniciado",
    "root: IPC sem par: TimedOut e WouldBlock",
    "hello: iniciado pelo root",
    "root: o hello disse:",
    "olá, root! aqui é o hello, pelo buffer de IPC",
    " ns por ida e volta com o hello",
    "svcmgr: timed em Running",
    "svcmgr: logd em Running",
    "svcmgr: memd em Running",
    "svcmgr: devmgr em Running",
    "svcmgr: pcid em Running",
    "svcmgr: acpid em Running",
    "svcmgr: displayd em Running",
    "svcmgr: policyd em Running",
    "svcmgr: auditd em Running",
    "svcmgr: cockpit em Running",
    "svcmgr: optfs em Running",
    "svcmgr: modeld em Running",
    "svcmgr: oie em Running",
    "svcmgr: statd em Running",
    "svcmgr: ai-router em Running",
    "svcmgr: ai-exec em Running",
    "svcmgr: ai-planner em Running",
    "svcmgr: ai-reader em Running",
    "svcmgr: ai-memory em Running",
    "svcmgr: fetchd em Running",
    "svcmgr: 23 serviços em Running",
    // T-819: o `statd` leu as fontes e publicou o primeiro retrato.
    "statd: cpu=",
    "svcmgr: serviços encerrados",
    "root: o svcmgr terminou",
    "okernel: root terminou",
];
/// Linha em que o kernel diz onde ficou o mapa direto (ADR 0026).
const DIRECT_MAP_LINE: &str = "okernel: mapa direto em ";
/// Status do QEMU quando o kernel escreve 0x10 no `isa-debug-exit`: `(0x10 << 1) | 1`.
const KERNEL_EXIT_OK: i32 = 33;
/// Status do QEMU quando o kernel sai com falha (0x11), como no pânico em teste.
const KERNEL_EXIT_FAILURE: i32 = 35;
/// Linha em que o pânico de `test=panic` espera o xtask capturar a tela.
const PANIC_WAIT: &str = "okernel: pânico registrado; aguardando confirmação na serial";
/// Textos que o cenário `test=panic` exige na serial (T-110).
const PANIC_MARKERS: &[&str] = &[
    "okernel: hello",
    "okernel: PÂNICO em kernel/okernel/src/main.rs:",
    ": pânico de teste proposital (test=panic)",
    "okernel: tela de pânico desenhada",
    PANIC_WAIT,
    "okernel: confirmação recebida",
];
/// Cor de fundo da tela de pânico (`okernel::console::PANIC_BACKGROUND`).
const PANIC_RGB: [u8; 3] = [0x80, 0x00, 0x00];
/// Textos que o cenário `test=fault` exige: o dump legível do #UD.
const FAULT_MARKERS: &[&str] = &[
    "okernel: hello",
    "okernel: GDT, TSS e IDT carregadas",
    "okernel: FALTA #UD (opcode inválido), vetor 6",
    "  rip 0x",
    "  rax 0x",
    "  cr3 0x",
    "okernel: CPU congelada",
];
/// Prefixo das linhas em que o `optboot` descreve cada segmento carregado.
const SEGMENT_PREFIX: &str = "optboot: seg ";
const SMOKE_TIMEOUT: Duration = Duration::from_mins(1);
/// Limite dos testes de kernel: o ping-pong de IPC (10⁴ idas e voltas) leva
/// dezenas de segundos no build de depuração sob TCG.
const KTEST_TIMEOUT: Duration = Duration::from_mins(5);
/// Limite do `test hello`: 10⁶ idas e voltas levam por volta de um minuto
/// no build de release sob TCG.
const HELLO_TIMEOUT: Duration = Duration::from_mins(20);
/// Idas e voltas entre o `hello` e o `root` no boot normal do `test all`
/// (build de depuração) e no `test hello` (aceite do T-212, em release).
const BOOT_ROUNDS: u64 = 10_000;
const HELLO_ROUNDS: u64 = 1_000_000;
/// Idas e voltas no boot dos testes de kernel (o teste do `root` as faz).
const KTEST_ROUNDS: u64 = 100;

type Result<T = ()> = std::result::Result<T, String>;

/// Que serviços vão no bootfs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bootfs {
    /// Os de todo boot, com o `cockpit` (T-740).
    Default,
    /// Os cenários de drivers com `virtio-gpu`: o `drvcli` pinta o quadro
    /// (T-416, T-710) e o `cockpit` fica de fora, para não disputar a tela.
    Drivers,
    /// Composição do `displayd` (T-713): entram os clientes de teste, a
    /// captura confere o quadro e o `drvcli` fica de fora.
    Display,
    /// Faixa de Confiança (T-714): entram o pedinte e o app que tenta cobrir
    /// a faixa, também sem o `drvcli`.
    Trusted,
    /// Caos do `displayd` (T-741): como o `Display`, com os clientes que
    /// refazem a superfície depois da queda.
    DisplayCaos,
    /// A imagem de sempre com `virtio-gpu`: a captura confere o Repouso
    /// (T-718, T-740).
    Cockpit,
    /// Como `Cockpit`, com o planejador sobre o dublê do `oie` (T-846).
    Conversa,
    /// Despejo sob pressão de memória (T-749): só `timed`, `logd`, `memd` e
    /// o `memcli`, numa máquina com pouca memória.
    Pressure,
    /// Arquivos (T-814): o `fscli` no lugar do `drvcli`, que usa a `data`
    /// como disco cru.
    Files,
    /// O dublê do `oie` e o cliente dele (T-829): só `timed`, `logd`, `memd`
    /// e os dois.
    Ai,
    /// O `oie` de verdade (T-827): o disco, o `modeld`, o `oie` e o cliente.
    Oie,
    /// O `cargo xtask bench-ai` (T-866): o mesmo que o `Oie`, com o
    /// `oie-bench`.
    BenchAi,
    /// O `ai-exec` com o roteador, o planejador e o `policyd` de verdade
    /// (T-841); o `oie`, o `cockpit` e os arquivos são de teste.
    AiExec,
    /// Cota de páginas de 2 MiB (T-812): os mesmos serviços, com o `memcli` a
    /// pedir `mem:pages:`.
    Pages,
    /// Como `Files`, só com o que a leitura precisa, para sobrar memória ao
    /// lastro do `fscli`.
    FilesPressure,
    /// Como `Files`, com o `fscli` gravando durante a queda do `storaged`
    /// (T-879).
    FilesChaos,
    /// Senha do volume pela Faixa (T-818): o `keyd` e o `surfcli-s`.
    Password,
    /// Autorizações do `policyd` (T-835): o pedinte hostil, a ferramenta e o
    /// vizinho.
    Policy,
    /// Como o `Policy`, sem o `policyd`.
    NoPolicy,
    /// As ferramentas de arquivos da IA (T-845): como `Files`, com o
    /// `arquivista` no lugar do `fscli`.
    Arquivos,
    /// O `auditd` sobre o `optfs` e o `keyd` de verdade (T-836), com o
    /// `audcli` a gravar.
    Audit,
    /// Busca na internet (T-852): o `fetchd`, o cliente dele e o que eles
    /// usam, com rede, disco e a Faixa.
    Web,
    /// O `ai-memory` sobre o `optfs`, com o cliente de teste (T-848).
    Memory,
    /// Os cinco casos do M8 (T-861): a imagem de sempre com o dublê do `oie`,
    /// o volume, a rede e o `vigia`.
    Ponta,
    /// Caos do AI Core (T-862): como `Ponta`, com o `vigia-caos`.
    CaosIa,
    /// Os ataques contra a IA (T-863): como `Ponta`, com outro roteiro e o
    /// `invasor`.
    Ataque,
}

impl Bootfs {
    /// A imagem de sempre, inteira ou com um serviço trocado por um de teste.
    const fn de_sempre(self) -> bool {
        matches!(
            self,
            Self::Default | Self::Cockpit | Self::Ponta | Self::CaosIa | Self::Ataque
        )
    }

    /// Os clientes do `displayd` neste bootfs: os binários e os manifestos
    /// de teste, em `services/`.
    #[allow(clippy::too_many_lines, reason = "uma tabela: um braço por cenário")]
    const fn clients(self) -> (&'static [&'static str], &'static [&'static str]) {
        match self {
            Self::Default => (
                &[
                    "cockpit",
                    "ai-router",
                    "ai-exec",
                    "ai-planner",
                    "ai-reader",
                    "ai-memory",
                    "fetchd",
                ],
                &[],
            ),
            // O `hudcli` entra por `manifests`: a imagem é a de sempre.
            Self::Cockpit => (
                &[
                    "cockpit",
                    "ai-router",
                    "ai-exec",
                    "ai-planner",
                    "ai-reader",
                    "ai-memory",
                    "fetchd",
                    "hudcli",
                ],
                &[],
            ),
            Self::Conversa => (
                &[
                    "cockpit",
                    "ai-router",
                    "ai-exec",
                    "ai-planner",
                    "oie-roteiro-exec",
                ],
                &[],
            ),
            // Os manifestos entram por `manifests`.
            Self::Pressure | Self::Pages => (&["memcli"], &[]),
            Self::Files | Self::FilesPressure | Self::FilesChaos => (&["fscli"], &[]),
            // Os manifestos entram por `manifests`.
            Self::Memory => (&["ai-memory", "memoria-teste", "embed-teste"], &[]),
            Self::Ai => (
                &[
                    "oie-roteiro",
                    "oie-teste",
                    "ai-planner",
                    "planner-teste",
                    "ai-router",
                    "chat-teste",
                    "exec-teste",
                    "ai-reader",
                    "reader-teste",
                ],
                &[],
            ),
            Self::Oie => (&["oie-cliente"], &[]),
            Self::BenchAi => (&["oie-bench"], &[]),
            Self::AiExec => (
                &[
                    "oie-roteiro-exec",
                    "ai-reader",
                    "ai-planner",
                    "ai-router",
                    "ai-exec",
                    "exec-cockpit",
                    "exec-arquivos",
                ],
                &[],
            ),
            Self::Drivers => (&[], &[]),
            Self::Audit => (&["audcli"], &["auditd/teste.toml"]),
            Self::Display => (
                &["surfcli-a", "surfcli-b"],
                &[
                    "surfcli/app.toml",
                    "surfcli/shell.toml",
                    "surfcli/negado.toml",
                ],
            ),
            Self::DisplayCaos => (
                &["surfcli-c"],
                &["surfcli/caos-app.toml", "surfcli/caos-shell.toml"],
            ),
            Self::Trusted => (
                &["surfcli-p", "surfcli-t"],
                &["surfcli/cobre.toml", "surfcli/pedinte.toml"],
            ),
            Self::Password => (&["surfcli-s"], &["surfcli/senha.toml"]),
            // O manifesto entra por `manifests`.
            Self::Arquivos => (&["polcli"], &[]),
            // Os manifestos entram por `manifests`.
            Self::Web => (&["fetchd", "fetch-teste"], &[]),
            Self::CaosIa => (
                &[
                    "cockpit",
                    "ai-router",
                    "ai-exec",
                    "ai-planner",
                    "ai-reader",
                    "ai-memory",
                    "fetchd",
                    "oie-roteiro-ponta",
                    "vigia-caos",
                ],
                &[],
            ),
            Self::Ponta => (
                &[
                    "cockpit",
                    "ai-router",
                    "ai-exec",
                    "ai-planner",
                    "ai-reader",
                    "ai-memory",
                    "fetchd",
                    "oie-roteiro-ponta",
                    "vigia",
                ],
                &[],
            ),
            Self::Ataque => (
                &[
                    "cockpit",
                    "ai-router",
                    "ai-exec",
                    "ai-planner",
                    "ai-reader",
                    "ai-memory",
                    "fetchd",
                    "oie-roteiro-ataque",
                    "vigia",
                    "polcli",
                ],
                &[],
            ),
            Self::Policy | Self::NoPolicy => (
                &["polcli"],
                &[
                    "polcli/hostil.toml",
                    "polcli/ferramenta.toml",
                    "polcli/vizinho.toml",
                ],
            ),
        }
    }
}

/// Opções de linha de comando comuns aos subcomandos.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Options {
    arch: String,
    profile: String,
    release: bool,
    gdb: bool,
    smp: u32,
    mem: String,
    suite: String,
    /// Linha de comando do kernel, gravada em `\EFI\optimus\cmdline.txt`.
    cmdline: String,
    /// Idas e voltas do `hello` com o `root` (entrada `hello.rounds` do
    /// bootfs); `None` deixa o padrão do `root`.
    rounds: Option<u64>,
    /// Duração da rodada de `fuzz`, em segundos.
    seconds: u64,
    /// Semente de `fuzz` (`None`: sorteada do relógio).
    seed: Option<u64>,
    /// Duração do `stress`, em minutos.
    minutes: u64,
    /// `test user --falha-proposital`: compila o `utest` com o teste que
    /// falha de propósito (T-332).
    fail_on_purpose: bool,
    /// Rodadas do teste de caos do `svcmgr` (entrada `svcmgr.caos` do
    /// bootfs, T-366); `None` não liga o caos.
    chaos: Option<u64>,
    /// Entrada `svcmgr.mata` do bootfs (T-541): `<serviço> <atraso em ms>`
    /// e, opcional, `escrita` (o atraso conta do primeiro commit).
    kill: Option<String>,
    /// Entrada `svcmgr.janela` do bootfs: ms a mais de supervisão.
    window: Option<u64>,
    /// Entrada `svcmgr.boot` do bootfs (T-555): quando o `svcmgr` confirma o
    /// boot por slot e quando ele termina.
    slot_script: Option<&'static str>,
    /// Que serviços vão no bootfs.
    bootfs: Bootfs,
    /// O modo de vídeo que o convidado deve escolher (T-872): as capturas do
    /// Cockpit conferem o quadro desse tamanho.
    tela: (u16, u16),
    /// A hora em que o RTC do QEMU começa (`-rtc base=`); `None`: a do host.
    rtc: Option<&'static str>,
    /// Entrada `netd.dns` do bootfs (T-730; ADR 0076): o servidor `DoT` e a
    /// política de queda. `None` não grava a entrada: o `netd` fica sem
    /// servidor e sem consulta em claro.
    dns: Option<String>,
    /// Dispositivos extras do QEMU, antes dos de sempre (a `intel-iommu`
    /// precisa vir antes dos dispositivos PCI).
    devices: Vec<&'static str>,
    /// Objetos do QEMU (`-object`), como o `rng-random` do virtio-rng.
    objects: Vec<String>,
    /// Redirecionamentos da rede de usuário (`hostfwd`) do host para o
    /// convidado: o `HostScan` varre portas por eles.
    hostfwd: Vec<String>,
    /// `modelos --modelo <nome>`: quais empacotar; vazio: todos.
    modelos: Vec<String>,
    /// O `.omdl` que a partição `models` leva no lugar do sintético, com o
    /// disco do tamanho dele (`bench-ai`, T-866).
    pacote: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            arch: "x86_64".into(),
            profile: "lite".into(),
            release: false,
            gdb: false,
            smp: 1,
            mem: "512M".into(),
            suite: "all".into(),
            cmdline: String::new(),
            rounds: None,
            seconds: 60,
            seed: None,
            minutes: STRESS_MINUTES,
            fail_on_purpose: false,
            chaos: None,
            kill: None,
            window: None,
            slot_script: None,
            bootfs: Bootfs::Default,
            tela: (640, 480),
            rtc: None,
            dns: None,
            devices: Vec::new(),
            objects: Vec::new(),
            hostfwd: Vec::new(),
            modelos: Vec::new(),
            pacote: None,
        }
    }
}

fn parse(args: &[String]) -> Result<Options> {
    let mut opts = Options::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .cloned()
                .ok_or(format!("{name} precisa de um valor"))
        };
        match arg.as_str() {
            "--arch" => opts.arch = value("--arch")?,
            "--profile" => opts.profile = value("--profile")?,
            "--release" => opts.release = true,
            "--gdb" => opts.gdb = true,
            "--modelo" => opts.modelos.push(value("--modelo")?),
            "--smp" => {
                opts.smp = value("--smp")?
                    .parse()
                    .map_err(|_| "--smp espera um número")?;
            }
            "--mem" => opts.mem = value("--mem")?,
            "--cmdline" => opts.cmdline = value("--cmdline")?,
            "--seconds" => {
                opts.seconds = value("--seconds")?
                    .parse()
                    .map_err(|_| "--seconds espera um número")?;
            }
            "--minutes" => {
                opts.minutes = value("--minutes")?
                    .parse()
                    .map_err(|_| "--minutes espera um número")?;
            }
            "--seed" => {
                let v = value("--seed")?;
                let seed = v
                    .strip_prefix("0x")
                    .map_or_else(|| v.parse(), |hex| u64::from_str_radix(hex, 16))
                    .map_err(|_| "--seed espera um número (decimal ou 0x…)")?;
                opts.seed = Some(seed);
            }
            "--falha-proposital" => opts.fail_on_purpose = true,
            "--rounds" => {
                opts.rounds = Some(
                    value("--rounds")?
                        .parse()
                        .map_err(|_| "--rounds espera um número")?,
                );
            }
            "unit" | "boot" | "kernel" | "smp" | "stress" | "hello" | "user" | "fuzz" | "oidlc"
            | "integration" | "chaos" | "iommu" | "virtio" | "keyd" | "storage" | "crash"
            | "persist" | "caos-storaged" | "caos-driver" | "caos-cliente" | "net"
            | "net-isolamento" | "virtio-iommu" | "caos-net" | "caos-tlsd" | "display"
            | "caos-display" | "pressure" | "policyd" | "web" | "fs" | "memoria" | "audit"
            | "ai" | "ponta" | "caos-ia" | "ataque" | "slot" | "slot-longo" | "all"
            | "ci-nucleo" | "ci-virtio" | "ci-ia" | "ci-disco" => {
                opts.suite.clone_from(arg);
            }
            other => return Err(format!("opção desconhecida: {other}")),
        }
    }
    if opts.arch != "x86_64" {
        return Err(format!(
            "arquitetura ainda não suportada: {} (só x86_64 no M0)",
            opts.arch
        ));
    }
    if !PROFILES.contains(&opts.profile.as_str()) {
        return Err(format!(
            "perfil inválido: {} (use {})",
            opts.profile,
            PROFILES.join("|")
        ));
    }
    Ok(opts)
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some((cmd, rest)) = args.split_first() else {
        eprintln!(
            "uso: cargo xtask <build|image|run|test|fuzz|check|kani|bench|bench-ai|bench-cockpit|bench-metas|perfil|modelos> [opções]"
        );
        return ExitCode::FAILURE;
    };
    let result = parse(rest).and_then(|opts| match cmd.as_str() {
        "build" => build(&opts),
        "image" => build(&opts).and_then(|()| image(&opts, &opts.cmdline, opts.rounds).map(drop)),
        "run" => run(&opts),
        "test" => test(&opts),
        "fuzz" => fuzz(&opts),
        "check" => check(),
        "kani" => kani(),
        "bench" => bench::bench(&opts),
        "bench-ai" => bench_ai::bench_ai(&opts),
        "bench-cockpit" => bench_cockpit::bench_cockpit(&opts),
        "bench-io" => bench_io::bench_io(),
        "bench-net" => bench_net::bench_net(),
        "bench-metas" => metas::bench_metas(&opts),
        "modelos" => modelos::modelos(&opts.modelos),
        "qualidade" => qualidade::qualidade(&opts.modelos),
        "perfil" => perfil::perfil(&opts),
        other => Err(format!("subcomando desconhecido: {other}")),
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: {e}");
            ExitCode::FAILURE
        }
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn cargo() -> Command {
    let mut cmd = Command::new(env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    cmd.current_dir(root());
    cmd
}

fn status(cmd: &mut Command) -> Result {
    let st = cmd
        .status()
        .map_err(|e| format!("falha ao executar {cmd:?}: {e}"))?;
    if st.success() {
        Ok(())
    } else {
        Err(format!("{cmd:?} terminou com {st}"))
    }
}

fn mode(opts: &Options) -> &'static str {
    if opts.release { "release" } else { "debug" }
}

fn build(opts: &Options) -> Result {
    build_with(opts, &[])
}

/// O kernel de release é otimizado inteiro, com as bibliotecas dele (T-904):
/// o caminho do IPC passa pela lib, pelo bin e pela `kabi`, e sem isto as
/// funções pequenas de uma não entram na outra. Só o perfil `release` lê
/// estas variáveis, e o Cargo não aceita `lto` por pacote no `Cargo.toml`.
const KERNEL_RELEASE: &[(&str, &str)] = &[
    ("CARGO_PROFILE_RELEASE_LTO", "fat"),
    ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1"),
];

/// Imagem de teste e de fuzzing: liga `DEBUG_PRINT` (ADR 0036, item 5), que
/// os programas de usuário de teste usam.
fn build_test(opts: &Options) -> Result {
    build_with(opts, &[("OPTIMUS_KTEST_DEBUG", "1")])
}

/// [`build`] com variáveis de ambiente a mais para o `cargo`.
fn build_with(opts: &Options, env: &[(&str, &str)]) -> Result {
    println!(
        "xtask: build {} perfil {} ({})",
        opts.arch,
        opts.profile,
        mode(opts)
    );
    let image = image_unix()?;
    for (package, _, target) in CRATES {
        let mut cmd = cargo();
        cmd.args(["build", "--package", package, "--target", target]);
        cmd.envs(env.iter().copied());
        if *package == "timed" {
            cmd.env("OPTIMUS_IMAGE_UNIX", &image);
        }
        if opts.release {
            cmd.arg("--release");
        }
        if *package == "okernel" {
            cmd.envs(KERNEL_RELEASE.iter().copied());
        }
        // Vale para a crate e suas dependências (lib e bin do kernel, `kabi`), e cada
        // pacote é compilado numa invocação própria, então não vaza para o `ostd`.
        let flags = rustc_flags(package);
        if !flags.is_empty() {
            cmd.env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"));
        }
        status(&mut cmd)?;
    }
    Ok(())
}

/// A data da imagem, em s Unix, para o piso do `timed` (ADR 0095, item 1): a
/// do commit, ou a de `SOURCE_DATE_EPOCH`, para o build ser reproduzível.
fn image_unix() -> Result<String> {
    let text = if let Ok(v) = env::var("SOURCE_DATE_EPOCH") {
        v
    } else {
        let out = Command::new("git")
            .args(["log", "-1", "--format=%ct"])
            .current_dir(root())
            .output()
            .map_err(|e| format!("git: {e}"))?;
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    text.trim()
        .parse::<u64>()
        .map(|s| s.to_string())
        .map_err(|_| "sem a data da imagem (git log ou SOURCE_DATE_EPOCH)".to_string())
}

/// Flags de `rustc` só para a crate final, no lugar do que o alvo próprio
/// definiria (ADR 0025): o kernel vive nos 2 GiB do topo e é PIE, para o
/// `optboot` aplicar o deslocamento de KASLR pelas relocações relativas.
fn rustc_flags(package: &str) -> &'static [&'static str] {
    match package {
        "okernel" => &["-C", "code-model=kernel", "-C", "relocation-model=pie"],
        // Binários de usuário: ET_EXEC no endereço de `lib/ostd/user.ld`
        // (o kernel ainda não reloca processos; ASLR de usuário depois).
        "root" | "hello" | "svcmgr" | "timed" | "statd" | "logd" | "memd" | "pcid" | "acpid"
        | "devmgr" | "drvteste" | "virtio-blk" | "virtio-rng" | "virtio-console"
        | "virtio-input" | "virtio-net" | "virtio-gpu" | "rtcd" | "inputd" | "i8042d"
        | "ps2mouse" | "drvcli" | "keyd" | "storaged" | "netd" | "netcli" | "tlsd" | "utest"
        | "okfuzz" | "displayd" | "surfcli" | "cockpit" | "hudcli" | "memcli" | "optfsd"
        | "fscli" | "oie-roteiro" | "oie-teste" | "policyd" | "auditd" | "polcli" | "modeld"
        | "oied" | "ai-planner" | "planner-teste" | "ai-router" | "router-teste" | "ai-reader"
        | "reader-teste" | "ai-exec" | "exec-cli" | "fetchd" | "fetch-teste" | "ai-memory"
        | "memoria-teste" | "vigia" => &["-C", "relocation-model=static"],
        _ => &[],
    }
}

/// Monta a ESP em `target/esp`, que o QEMU expõe como disco FAT virtual, com
/// `cmdline` como linha de comando do kernel (vazia: sem arquivo) e
/// `rounds` idas e voltas do `hello`.
fn image(opts: &Options, cmdline: &str, rounds: Option<u64>) -> Result<PathBuf> {
    let esp = root().join("target/esp");
    let boot = esp.join("EFI/BOOT");
    fs::create_dir_all(&boot).map_err(|e| format!("criando {}: {e}", boot.display()))?;
    let efi = root().join(format!("target/{UEFI_TARGET}/{}/optboot.efi", mode(opts)));
    fs::copy(&efi, boot.join("BOOTX64.EFI"))
        .map_err(|e| format!("copiando {}: {e}", efi.display()))?;
    // TODO(boot A/B): slots em \EFI\optimus\slot-{a,b}\ e assinaturas híbridas
    // do kernel (SDD 5.1, passos 2 e 3), em tarefa posterior ao backlog M0-M2.
    let optimus = esp.join("EFI/optimus");
    fs::create_dir_all(&optimus).map_err(|e| format!("criando {}: {e}", optimus.display()))?;
    let kernel = root().join(format!("target/{KERNEL_TARGET}/{}/okernel", mode(opts)));
    copy_loadable(&kernel, &optimus.join("okernel.elf"))?;
    bootfs(opts, &optimus.join("bootfs.obfs"), rounds)?;
    let file = optimus.join("bootfs.obfs");
    let meta = fs::metadata(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    fits_bootfs(meta.len())?;
    let cmdline_file = optimus.join("cmdline.txt");
    if cmdline.is_empty() {
        let _ = fs::remove_file(&cmdline_file);
    } else {
        fs::write(&cmdline_file, cmdline)
            .map_err(|e| format!("gravando {}: {e}", cmdline_file.display()))?;
    }
    println!("xtask: ESP pronta em {}", esp.display());
    Ok(esp)
}

/// Copia um binário da imagem sem a informação de depuração (T-859): quem o
/// carrega só usa os cabeçalhos de programa, mas o arquivo inteiro ocupa
/// memória. Os símbolos seguem em `target/`.
fn copy_loadable(from: &Path, to: &Path) -> Result {
    let elf = fs::read(from).map_err(|e| format!("lendo {}: {e}", from.display()))?;
    let loadable =
        loadable_elf(elf).ok_or_else(|| format!("{}: não é um ELF64 válido", from.display()))?;
    fs::write(to, loadable).map_err(|e| format!("gravando {}: {e}", to.display()))
}

/// Corta um ELF64 little-endian no fim do último segmento e tira a tabela de
/// seções do cabeçalho. `None` se os cabeçalhos não cabem no arquivo.
fn loadable_elf(mut elf: Vec<u8>) -> Option<Vec<u8>> {
    let int = |at: usize, len: usize| -> Option<usize> {
        let mut b = [0u8; 8];
        b[..len].copy_from_slice(elf.get(at..at.checked_add(len)?)?);
        usize::try_from(u64::from_le_bytes(b)).ok()
    };
    if !elf.starts_with(b"\x7fELF\x02\x01") {
        return None;
    }
    let (phoff, size, count) = (int(0x20, 8)?, int(0x36, 2)?, int(0x38, 2)?);
    let mut end = phoff.checked_add(size.checked_mul(count)?)?;
    for i in 0..count {
        let ph = phoff.checked_add(i.checked_mul(size)?)?;
        end = end.max(int(ph.checked_add(8)?, 8)?.checked_add(int(ph.checked_add(32)?, 8)?)?);
    }
    if end > elf.len() {
        return None;
    }
    elf.truncate(end);
    // `e_shoff`, depois `e_shentsize`, `e_shnum` e `e_shstrndx`.
    elf.get_mut(0x28..0x30)?.fill(0);
    elf.get_mut(0x3a..0x40)?.fill(0);
    Some(elf)
}

/// Teto do bootfs (T-859). A cota raiz não paga mais por ele (ADR 0096); quem
/// limita é a máquina de 80 MiB do cenário de pressão, onde o optboot tem de
/// achar páginas seguidas para ele (perto de 18 MiB já não achou).
const BOOTFS_MAX: u64 = 16 << 20;

/// Falha antes do boot, com o motivo, em vez do `QuotaExceeded` do `svcmgr`.
fn fits_bootfs(len: u64) -> Result {
    if len <= BOOTFS_MAX {
        return Ok(());
    }
    Err(format!(
        "o bootfs tem {} KiB e o teto é {} KiB: veja o que cresceu antes de mexer no teto \
         (a máquina de 80 MiB tem de carregá-lo)",
        len >> 10,
        BOOTFS_MAX >> 10
    ))
}

/// Serviços do bootfs: (nome na imagem, binário de usuário).
const BOOTFS: &[(&str, &str)] = &[
    ("root", "root"),
    ("hello", "hello"),
    ("svcmgr", "svcmgr"),
    ("timed", "timed"),
    ("statd", "statd"),
    ("logd", "logd"),
    ("memd", "memd"),
    ("pcid", "pcid"),
    ("acpid", "acpid"),
    ("devmgr", "devmgr"),
    ("drvteste", "drvteste"),
    ("virtio-blk", "virtio-blk"),
    ("virtio-rng", "virtio-rng"),
    ("virtio-console", "virtio-console"),
    ("virtio-input", "virtio-input"),
    ("virtio-net", "virtio-net"),
    ("virtio-gpu", "virtio-gpu"),
    ("rtcd", "rtcd"),
    ("inputd", "inputd"),
    ("i8042d", "i8042d"),
    ("ps2mouse", "ps2mouse"),
    ("drvcli", "drvcli"),
    ("displayd", "displayd"),
    ("policyd", "policyd"),
    ("auditd", "auditd"),
    ("storaged", "storaged"),
    ("netd", "netd"),
    ("netcli", "netcli"),
    ("tlsd", "tlsd"),
    ("keyd", "keyd"),
    ("optfsd", "optfsd"),
    ("modeld", "modeld"),
    ("oied", "oied"),
    ("utest", "utest"),
    ("okfuzz", "okfuzz"),
];

/// Os serviços do cenário do `oie` (T-827): o disco até o modelo, e nada da
/// tela nem da rede.
const SERVICOS_OIE: &[&str] = &[
    "memd",
    "logd",
    "timed",
    "devmgr",
    "pcid",
    "acpid",
    "virtio-blk",
    "storaged",
    "modeld",
    "oied",
];

/// Os do cenário dos arquivos sob pressão.
const SERVICOS_ARQUIVOS: &[&str] = &[
    "memd",
    "logd",
    "timed",
    "devmgr",
    "pcid",
    "acpid",
    "virtio-blk",
    "virtio-rng",
    "virtio-console",
    "storaged",
    "optfsd",
];

/// Deixa só os manifestos dos diretórios `nomes`.
fn so_os_servicos(inputs: &mut Vec<PathBuf>, nomes: &[&str]) {
    inputs.retain(|p| {
        nomes
            .iter()
            .any(|s| p.ends_with(format!("{s}/manifest.toml")))
    });
}

/// Os manifestos do cenário de IA, em `ai/`.
const MANIFESTOS_DE_IA: [&str; 10] = [
    "oie-roteiro/teste.toml",
    "oie-teste/teste.toml",
    "planner/manifest.toml",
    "planner-teste/teste.toml",
    "router/manifest.toml",
    "router-teste/cockpit.toml",
    "router-teste/intruso.toml",
    "router-teste/exec.toml",
    "reader/manifest.toml",
    "reader-teste/teste.toml",
];

/// Os serviços da IA que só a imagem de sempre leva inteiros, em `ai/` (T-888).
const OUTROS_DE_IA: [&str; 4] = [
    "planner/manifest.toml",
    "reader/manifest.toml",
    "memory/manifest.toml",
    "fetchd/manifest.toml",
];

/// Os cenários de memória e de IA levam só o essencial: a cota do `memcli` não
/// cabe junto com os outros serviços, e a IA não precisa deles.
fn so_o_essencial(inputs: &mut Vec<PathBuf>, bootfs: Bootfs) {
    let ai = |m| root().join("ai").join(m);
    let memcli = |m| root().join("services/memcli").join(m);
    let teste: Vec<PathBuf> = match bootfs {
        Bootfs::Pressure => vec![memcli("teste.toml")],
        Bootfs::Pages => paginas_grandes::MANIFESTS.map(memcli).into(),
        Bootfs::Ai => MANIFESTOS_DE_IA.map(ai).into(),
        Bootfs::AiExec => ai_exec::MANIFESTS.map(ai).into(),
        _ => return,
    };
    inputs.retain(|p| {
        let fica = |s: &&str| p.ends_with(format!("{s}/manifest.toml"));
        ["memd", "logd", "timed"].iter().any(fica) || (bootfs == Bootfs::AiExec && fica(&"policyd"))
    });
    inputs.extend(teste);
}

/// Nos cenários com o volume, a senha é digitada no console, e o `drvcli`,
/// que usaria a `data` crua, sai.
fn com_volume(inputs: &mut Vec<PathBuf>, bootfs: Bootfs) {
    inputs.retain(|p| !p.ends_with("keyd/manifest.toml"));
    inputs.push(root().join("services/keyd/console.toml"));
    inputs.retain(|p| !p.ends_with("drvcli/manifest.toml"));
    let client = match bootfs {
        Bootfs::FilesChaos => Some("services/fscli/caos.toml"),
        Bootfs::Arquivos => Some("services/polcli/arquivista.toml"),
        Bootfs::Memory => None,
        _ => Some("services/fscli/teste.toml"),
    };
    inputs.extend(client.map(|f| root().join(f)));
    if bootfs == Bootfs::Memory {
        // Quem serve o `Embed@1` é o de mentira (T-849).
        inputs.retain(|p| {
            !["oied", "modeld"]
                .iter()
                .any(|s| p.ends_with(format!("{s}/manifest.toml")))
        });
        inputs.extend(memoria::MANIFESTS.map(|m| root().join("ai").join(m)));
    }
}

/// O que os cenários com módulo próprio trocam nos manifestos.
fn manifests_dos_cenarios(inputs: &mut Vec<PathBuf>, bootfs: Bootfs) {
    if bootfs == Bootfs::Cockpit {
        inputs.push(root().join("services/hudcli/teste.toml"));
    }
    web::manifests(inputs, bootfs);
    ponta::manifests(inputs, bootfs);
    caos_ia::manifests(inputs, bootfs);
}

/// Sem `optfs` (drivers, o `ai-exec` de teste) ou sem volume (o pedinte), o
/// `policyd` parte sem a pasta das regras do usuário (ADR 0099).
fn policyd_sem_pasta(inputs: &mut [PathBuf], bootfs: Bootfs) {
    if !matches!(bootfs, Bootfs::Drivers | Bootfs::Policy | Bootfs::AiExec) {
        return;
    }
    for p in inputs {
        if p.ends_with("policyd/manifest.toml") {
            p.set_file_name("sem-volume.toml");
        }
    }
}

/// Compila os `services/*/manifest.toml` com `tools/mkmanifest` (ADR 0034) e
/// devolve os pares `manifest/<nome>.oman=<arquivo>` para o bootfs. Um grafo
/// com ciclo ou dependência sem provedor faz o build falhar aqui.
fn manifests(bin: &Path, bootfs: Bootfs) -> Result<Vec<(String, PathBuf)>> {
    let out = root().join("target/manifests");
    let mut inputs: Vec<PathBuf> = fs::read_dir(root().join("services"))
        .map_err(|e| format!("lendo services/: {e}"))?
        .filter_map(|e| e.ok().map(|e| e.path().join("manifest.toml")))
        .filter(|p| p.is_file())
        .collect();
    // O `oie` mora em `ai/`, com os outros processos de IA (ADR 0081).
    inputs.push(root().join("ai/oied/manifest.toml"));
    let (_, clients) = bootfs.clients();
    // Só a imagem de sempre leva o `cockpit`; nos cenários do `displayd`,
    // um cliente de teste usa o nome dele.
    // Com ele vão o roteador e o executor (T-846).
    if bootfs.de_sempre() || bootfs == Bootfs::Conversa {
        let ai = |m| root().join("ai").join(m);
        inputs.extend(["router/manifest.toml", "exec/manifest.toml"].map(ai));
    } else {
        inputs.retain(|p| !p.ends_with("cockpit/manifest.toml"));
    }
    if bootfs.de_sempre() {
        inputs.extend(OUTROS_DE_IA.map(|m| root().join("ai").join(m)));
    }
    if bootfs == Bootfs::Conversa {
        // Sem rede, que a conversa não usa. Sem o
        // `drvcli`, que sonda o vídeo sem parar e deixaria a IA sem CPU.
        // O `oie` e o `modeld` saem: quem serve o `Infer@1` é o dublê.
        inputs.retain(|p| {
            !["netd", "netcli", "tlsd", "drvcli", "oied", "modeld"]
                .iter()
                .any(|s| p.ends_with(format!("{s}/manifest.toml")))
        });
        inputs.extend(conversa::MANIFESTS.map(|m| root().join("ai").join(m)));
    }
    // Só nos cenários de drivers o `drvcli` pede o vídeo; na imagem de
    // sempre a tela é do `displayd`.
    if bootfs == Bootfs::Drivers {
        // O `drvcli` usa a `data` como disco cru: o `optfs`, que criaria um
        // volume nela em branco (T-815), fica de fora.
        inputs.retain(|p| !p.ends_with("optfsd/manifest.toml"));
        inputs.retain(|p| !p.ends_with("drvcli/manifest.toml"));
        inputs.push(root().join("services/drvcli/video.toml"));
        // Nestes cenários a senha é digitada no console (T-818).
        inputs.retain(|p| !p.ends_with("keyd/manifest.toml"));
        inputs.push(root().join("services/keyd/console.toml"));
    }
    if matches!(
        bootfs,
        Bootfs::Files | Bootfs::FilesChaos | Bootfs::Arquivos | Bootfs::Memory
    ) {
        com_volume(&mut inputs, bootfs);
    } else if !clients.is_empty() {
        // O `drvcli` também pinta o quadro do `virtio-gpu` (T-710): fica de
        // fora, para só o `displayd` escrever nele.
        inputs.retain(|p| !p.ends_with("drvcli/manifest.toml"));
        let dir = root().join("services");
        inputs.extend(clients.iter().map(|m| dir.join(m)));
    }
    if bootfs == Bootfs::NoPolicy {
        inputs.retain(|p| !p.ends_with("policyd/manifest.toml"));
    }
    // Sem `optfs` (drivers) ou sem volume (o pedinte do `policyd`, que usa a
    // serial no lugar dele) o `auditd` não tem onde gravar (T-836).
    if matches!(bootfs, Bootfs::Drivers | Bootfs::Policy | Bootfs::NoPolicy) {
        inputs.retain(|p| !p.ends_with("auditd/manifest.toml"));
    }
    bench_ai::manifestos(&mut inputs, bootfs);
    so_o_essencial(&mut inputs, bootfs);
    manifests_dos_cenarios(&mut inputs, bootfs);
    if bootfs == Bootfs::FilesPressure {
        so_os_servicos(&mut inputs, SERVICOS_ARQUIVOS);
        inputs.push(root().join("services/keyd/console.toml"));
        inputs.push(root().join("services/fscli/pressao.toml"));
    }
    if bootfs == Bootfs::Audit {
        // Só o volume, o `auditd` e o cliente dele (T-836).
        so_os_servicos(&mut inputs, &[SERVICOS_ARQUIVOS, &["auditd"]].concat());
        inputs.push(root().join("services/keyd/console.toml"));
        inputs.push(root().join("services/auditd/teste.toml"));
    }
    policyd_sem_pasta(&mut inputs, bootfs);
    inputs.sort();
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    cotas::confere(&inputs)?;
    // Manifestos de um bootfs anterior não entram neste.
    let _ = fs::remove_dir_all(out.join("manifest"));
    status(
        cargo()
            .args(["run", "--quiet", "--package", "mkmanifest", "--", "--elf"])
            .arg(bin)
            .arg("--out")
            .arg(&out)
            .args(&inputs),
    )?;
    let mut files: Vec<(String, PathBuf)> = fs::read_dir(out.join("manifest"))
        .map_err(|e| format!("lendo manifest/: {e}"))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "oman"))
        .map(|p| {
            let name = format!(
                "manifest/{}",
                p.file_name().unwrap_or_default().to_string_lossy()
            );
            (name, p)
        })
        .collect();
    files.sort();
    Ok(files)
}

/// Monta o bootfs com `tools/mkobfs` a partir dos binários de usuário e,
/// com `rounds`, a entrada `hello.rounds` que o `root` lê.
fn bootfs(opts: &Options, output: &Path, rounds: Option<u64>) -> Result {
    let bin = root().join(format!("target/{USER_TARGET}/{}", mode(opts)));
    let stripped = root().join(format!("target/bootfs-bin/{}", mode(opts)));
    fs::create_dir_all(&stripped).map_err(|e| format!("criando {}: {e}", stripped.display()))?;
    let mut cmd = cargo();
    cmd.args(["run", "--quiet", "--package", "mkobfs", "--", "-o"])
        .arg(output);
    let (clients, _) = opts.bootfs.clients();
    let clients = clients.iter().map(|name| (name, name));
    for (name, file) in BOOTFS
        .iter()
        .map(|(name, file)| (name, file))
        .chain(clients)
    {
        let packed = stripped.join(file);
        copy_loadable(&bin.join(file), &packed)?;
        cmd.arg(format!("{name}={}", packed.display()));
    }
    for (name, file) in manifests(&bin, opts.bootfs)? {
        cmd.arg(format!("{name}={}", file.display()));
    }
    if let Some(n) = opts.chaos {
        let file = root().join("target/svcmgr.caos");
        fs::write(&file, format!("{n}\n"))
            .map_err(|e| format!("gravando {}: {e}", file.display()))?;
        cmd.arg(format!("svcmgr.caos={}", file.display()));
    }
    if let Some(ms) = opts.window {
        let file = root().join("target/svcmgr.janela");
        fs::write(&file, format!("{ms}\n"))
            .map_err(|e| format!("gravando {}: {e}", file.display()))?;
        cmd.arg(format!("svcmgr.janela={}", file.display()));
    }
    if let Some(text) = opts.slot_script {
        let file = root().join("target/svcmgr.boot");
        fs::write(&file, format!("{text}\n"))
            .map_err(|e| format!("gravando {}: {e}", file.display()))?;
        cmd.arg(format!("svcmgr.boot={}", file.display()));
    }
    if let Some(k) = &opts.kill {
        let file = root().join("target/svcmgr.mata");
        fs::write(&file, format!("{k}\n"))
            .map_err(|e| format!("gravando {}: {e}", file.display()))?;
        cmd.arg(format!("svcmgr.mata={}", file.display()));
    }
    if let Some(text) = &opts.dns {
        let file = root().join("target/netd.dns");
        fs::write(&file, format!("{text}\n"))
            .map_err(|e| format!("gravando {}: {e}", file.display()))?;
        cmd.arg(format!("netd.dns={}", file.display()));
    }
    if let Some(n) = rounds {
        let file = root().join("target/hello.rounds");
        fs::write(&file, format!("{n}\n"))
            .map_err(|e| format!("gravando {}: {e}", file.display()))?;
        cmd.arg(format!("hello.rounds={}", file.display()));
    }
    status(&mut cmd)
}

/// Procura o firmware OVMF: variáveis `OVMF_CODE`/`OVMF_VARS` ou caminhos comuns.
fn ovmf() -> Result<(PathBuf, PathBuf)> {
    if let (Ok(code), Ok(vars)) = (env::var("OVMF_CODE"), env::var("OVMF_VARS")) {
        return Ok((code.into(), vars.into()));
    }
    let candidates = [
        (
            "/usr/share/OVMF/OVMF_CODE_4M.fd",
            "/usr/share/OVMF/OVMF_VARS_4M.fd",
        ),
        (
            "/usr/share/OVMF/OVMF_CODE.fd",
            "/usr/share/OVMF/OVMF_VARS.fd",
        ),
        (
            "/usr/share/edk2/x64/OVMF_CODE.4m.fd",
            "/usr/share/edk2/x64/OVMF_VARS.4m.fd",
        ),
        (
            "/usr/share/edk2/ovmf/OVMF_CODE.fd",
            "/usr/share/edk2/ovmf/OVMF_VARS.fd",
        ),
    ];
    candidates
        .iter()
        .find(|(code, vars)| Path::new(code).exists() && Path::new(vars).exists())
        .map(|(code, vars)| (code.into(), vars.into()))
        .ok_or_else(|| {
            "OVMF não encontrado; instale o pacote ovmf ou defina OVMF_CODE e OVMF_VARS".into()
        })
}

/// Variável com o QEMU dos boots com `amd-iommu`.
const QEMU_AMD_VAR: &str = "OPTIMUS_QEMU_AMD";
/// Versão mínima do QEMU com `amd-iommu` (ADR 0055; T-510): até o 10.0 ele
/// nunca atualiza a cauda do log de eventos, e o kernel não lê falta nenhuma.
const QEMU_AMD_MIN: (u32, u32) = (10, 1);

/// O QEMU do boot: com `amd-iommu`, o de `OPTIMUS_QEMU_AMD` (ou o do
/// `PATH`), conferida a versão mínima.
fn qemu_bin(opts: &Options) -> Result<String> {
    let path = String::from("qemu-system-x86_64");
    if !opts.devices.contains(&"amd-iommu") {
        return Ok(path);
    }
    let bin = env::var(QEMU_AMD_VAR).unwrap_or(path);
    let out = Command::new(&bin)
        .arg("--version")
        .output()
        .map_err(|e| format!("rodando {bin} --version: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let version = text
        .split_whitespace()
        .skip_while(|w| *w != "version")
        .nth(1)
        .unwrap_or("?");
    let mut parts = version.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    let found = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    if found < QEMU_AMD_MIN {
        return Err(format!(
            "o amd-iommu precisa do QEMU {}.{} ou mais novo, e {bin} é o {version}: \
             aponte {QEMU_AMD_VAR} para um (README, \"QEMU para o AMD-Vi\")",
            QEMU_AMD_MIN.0, QEMU_AMD_MIN.1
        ));
    }
    Ok(bin)
}

/// Setores do disco de teste (25 MiB de setores de 512 bytes).
const DISK_SECTORS: u64 = 51200;
/// Partições do disco de teste (SDD 9.1): nome, primeiro e último setor.
/// Alinhadas a 1 MiB, como a GPT padrão. A `models` (8 MiB; ADR 0083, item
/// 8) leva o volume com o modelo sintético.
const DISK_PARTS: &[(&str, u64, u64)] = &[
    ("sys-a", 2048, 10239),
    ("sys-b", 10240, 18431),
    ("data", 18432, 32734),
    ("models", 32768, 49151),
];

/// CRC32 (IEEE) da GPT.
/// Como `qemu` prepara o disco de teste: zerado (padrão), zerado com a
/// partição `crash` (T-533), o da rodada anterior ou um dos abaixo.
static DISK_MODE: AtomicU8 = AtomicU8::new(0);
const DISK_CRASH: u8 = 1;
const DISK_KEEP: u8 = 2;
/// Disco com a `data` ocupada por algo que não é um volume (T-815).
const DISK_JUNK: u8 = 3;
/// Disco zerado com a partição `caos` (T-541).
const DISK_CAOS: u8 = 4;
/// Disco com um volume cifrado gravado na `data` (T-814).
const DISK_FS: u8 = 5;

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for b in data {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

/// Imagem do disco de teste do `storaged` (T-520): GPT com as cópias
/// primária e de reserva e as partições de [`DISK_PARTS`], o resto zerado.
/// Os setores entre a tabela e a primeira partição ficam livres para os
/// autotestes dos drivers.
#[allow(clippy::cast_possible_truncation)]
fn gpt_disk(renamed: Option<&str>, pacote: Option<&Path>) -> Result<Vec<u8>> {
    const SS: usize = 512;
    // Os modelos do disco: os sintéticos ou o do `bench-ai`, numa partição do
    // tamanho dele.
    let arquivos: Vec<(String, Vec<u8>)> = match pacote {
        Some(p) => vec![(
            p.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .into(),
            fs::read(p).map_err(|e| format!("lendo {}: {e}", p.display()))?,
        )],
        None => vec![
            ("sintetico.omdl".into(), modelos::pacote_sintetico()?),
            (
                "sintetico-embed.omdl".into(),
                modelos::pacote_sintetico_embed()?,
            ),
        ],
    };
    let mut parts = DISK_PARTS.to_vec();
    let mut total = DISK_SECTORS;
    if pacote.is_some() {
        // Folga para a árvore do volume, em MiB inteiros.
        let len = arquivos.iter().map(|a| a.1.len() as u64).sum::<u64>();
        let mib = (len + len / 4 + (8 << 20)).div_ceil(1 << 20);
        parts[3].2 = parts[3].1 + mib * 2048 - 1;
        total = parts[3].2 + 1 + 2048;
    }
    let mut d = vec![0u8; total as usize * SS];
    let mut ents = vec![0u8; 128 * 128];
    for (i, (name, first, last)) in parts.iter().enumerate() {
        // No teste de queda (T-533) a `data` vira `crash` (ver `crash_step`).
        let name = match renamed {
            Some(r) if *name == "data" => r,
            _ => name,
        };
        let e = &mut ents[i * 128..(i + 1) * 128];
        // GUID de tipo de dados básicos do Linux e um GUID único qualquer.
        e[..16].copy_from_slice(&[
            0xAF, 0x3D, 0xC6, 0x0F, 0x83, 0x84, 0x72, 0x47, 0x8E, 0x79, 0x3D, 0x69, 0xD8, 0x47,
            0x7D, 0xE4,
        ]);
        e[16] = u8::try_from(i + 1).unwrap_or(0);
        e[32..40].copy_from_slice(&first.to_le_bytes());
        e[40..48].copy_from_slice(&last.to_le_bytes());
        for (j, c) in name.encode_utf16().enumerate() {
            e[56 + 2 * j..58 + 2 * j].copy_from_slice(&c.to_le_bytes());
        }
    }
    let ent_sectors = (ents.len() / SS) as u64;
    let first_usable = 2 + ent_sectors;
    let last_usable = total - 2 - ent_sectors;
    for (hdr, table, other) in [(1, 2, total - 1), (total - 1, total - 1 - ent_sectors, 1)] {
        let mut h = [0u8; 92];
        h[..8].copy_from_slice(b"EFI PART");
        h[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        h[12..16].copy_from_slice(&92u32.to_le_bytes());
        h[24..32].copy_from_slice(&hdr.to_le_bytes());
        h[32..40].copy_from_slice(&other.to_le_bytes());
        h[40..48].copy_from_slice(&first_usable.to_le_bytes());
        h[48..56].copy_from_slice(&last_usable.to_le_bytes());
        h[56..72].fill(0x5A);
        h[72..80].copy_from_slice(&table.to_le_bytes());
        h[80..84].copy_from_slice(&128u32.to_le_bytes());
        h[84..88].copy_from_slice(&128u32.to_le_bytes());
        h[88..92].copy_from_slice(&crc32(&ents).to_le_bytes());
        let crc = crc32(&h);
        h[16..20].copy_from_slice(&crc.to_le_bytes());
        let at = hdr as usize * SS;
        d[at..at + 92].copy_from_slice(&h);
        let at = table as usize * SS;
        d[at..at + ents.len()].copy_from_slice(&ents);
    }
    let (_, first, last) = parts[3];
    let arquivos: Vec<(&str, &[u8])> = arquivos
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    let volume = modelos::volume((last + 1 - first) * SS as u64 / 4096, &arquivos)?;
    let at = first as usize * SS;
    d[at..at + volume.len()].copy_from_slice(&volume);
    Ok(d)
}

fn qemu(opts: &Options, esp: &Path) -> Result<Command> {
    let (code, vars) = ovmf()?;
    let vars_copy = root().join("target/OVMF_VARS.fd");
    fs::copy(&vars, &vars_copy).map_err(|e| format!("copiando {}: {e}", vars.display()))?;
    let mut cmd = Command::new(qemu_bin(opts)?);
    cmd.args([
        "-machine",
        "q35",
        "-m",
        &opts.mem,
        "-smp",
        &opts.smp.to_string(),
    ])
    .args(["-display", "none", "-serial", "stdio", "-no-reboot"]);
    // Disco de teste (zerado a cada rodada) para os `virtio-blk-pci`.
    if opts.devices.iter().any(|d| d.starts_with("virtio-blk-pci")) {
        let disk = root().join("target/disk.img");
        // O teste de queda reaproveita o disco da rodada anterior.
        if DISK_MODE.load(Ordering::SeqCst) != DISK_KEEP {
            let renamed = match DISK_MODE.load(Ordering::SeqCst) {
                DISK_CRASH => Some("crash"),
                DISK_CAOS => Some("caos"),
                _ => None,
            };
            let mut image = gpt_disk(renamed, opts.pacote.as_deref())?;
            match DISK_MODE.load(Ordering::SeqCst) {
                DISK_FS => fs_suite::seed_disk(&mut image)?,
                DISK_JUNK => fs_suite::junk_disk(&mut image),
                _ => {}
            }
            fs::write(&disk, image).map_err(|e| format!("gravando {}: {e}", disk.display()))?;
        }
        cmd.args([
            "-drive",
            &format!("if=none,id=vd0,format=raw,file={}", disk.display()),
        ]);
    }
    // Destino da `virtconsole`: um arquivo que o aceite da T-415 lê depois.
    if opts.devices.iter().any(|d| d.starts_with("virtconsole")) {
        let out = root().join("target/vcon.txt");
        let _ = fs::remove_file(&out);
        // Socket com `logfile`: o texto que o guest escreve vai para o arquivo
        // e o xtask digita a entrada (T-527) pelo socket.
        let _ = fs::remove_file(root().join("target/vcon.sock"));
        cmd.args([
            "-chardev",
            &format!(
                "socket,id=vcon,path={},server=on,wait=off,logfile={}",
                root().join("target/vcon.sock").display(),
                out.display()
            ),
        ]);
    }
    // Rede de usuário (slirp) para o `virtio-net-pci`: responde ao ARP.
    if opts.devices.iter().any(|d| d.starts_with("virtio-net-pci")) {
        let mut netdev = String::from("user,id=vn0");
        for f in &opts.hostfwd {
            netdev.push_str(",hostfwd=");
            netdev.push_str(f);
        }
        cmd.args(["-netdev", &netdev]);
    }
    if let Some(base) = opts.rtc {
        cmd.args(["-rtc", &format!("base={base}")]);
    }
    for object in &opts.objects {
        cmd.args(["-object", object]);
    }
    for device in &opts.devices {
        cmd.args(["-device", device]);
    }
    cmd // Fonte do EFI_RNG_PROTOCOL do OVMF; a semente do optboot vem dele.
        .args(["-device", "virtio-rng-pci"])
        // Porta 0xf4: o kernel desliga o QEMU com um código de saída.
        .args(["-device", "isa-debug-exit,iobase=0xf4,iosize=0x04"])
        .arg("-drive")
        .arg(format!(
            "if=pflash,format=raw,readonly=on,file={}",
            code.display()
        ))
        .arg("-drive")
        .arg(format!("if=pflash,format=raw,file={}", vars_copy.display()))
        .arg("-drive")
        .arg(format!("format=raw,file=fat:rw:{}", esp.display()));
    if kvm_usable() {
        cmd.args(["-enable-kvm", "-cpu", "host"]);
    } else {
        // Sem KVM, o TCG emula tudo o que sabe (SMEP, SMAP, UMIP; x2APIC só
        // a partir do QEMU 9.0), para os testes de kernel exercitarem esses
        // caminhos.
        cmd.args(["-cpu", "max"]);
    }
    if opts.gdb {
        cmd.args(["-s", "-S"]);
    }
    // Opções a mais para depurar (`-s`, `-d cpu_reset`...), separadas por
    // espaço.
    if let Ok(extra) = env::var("OPTIMUS_QEMU_ARGS") {
        cmd.args(extra.split_whitespace());
    }
    Ok(cmd)
}

/// KVM só acelera se `/dev/kvm` existir e o usuário puder abri-lo (nos runners
/// do GitHub ele existe, mas sem permissão).
fn kvm_usable() -> bool {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/kvm")
        .is_ok()
}

fn run(opts: &Options) -> Result {
    build(opts)?;
    let esp = image(opts, &opts.cmdline, opts.rounds)?;
    let mut cmd = qemu(opts, &esp)?;
    let st = cmd
        .status()
        .map_err(|e| format!("falha ao executar o QEMU: {e}"))?;
    match st.code() {
        Some(0 | KERNEL_EXIT_OK) => Ok(()),
        _ => Err(format!("QEMU terminou com {st}")),
    }
}

/// Harness de testes que escreve um relatório na serial.
#[derive(Clone, Copy)]
enum Harness {
    /// `ktest`, dentro do kernel.
    Kernel,
    /// `utest`, serviço de usuário.
    User,
}

/// Um boot de teste: linha de comando, o que a serial precisa (e não pode)
/// mostrar e como o QEMU deve terminar.
struct Scenario {
    name: &'static str,
    cmdline: &'static str,
    markers: &'static [&'static str],
    forbidden: &'static [&'static str],
    /// `Some(código)`: o kernel desliga o QEMU com esse código. `None`: a CPU
    /// congela, e o xtask encerra o QEMU assim que todos os marcadores saem.
    exit: Option<i32>,
    /// Harness cujo relatório se confere e se mostra: `ktest` (kernel,
    /// T-111) ou `utest` (usuário, T-332).
    harness: Option<Harness>,
    /// Captura a tela pelo monitor do QEMU quando o pânico pedir e confere
    /// a tela de pânico (T-110).
    screen: bool,
    /// Idas e voltas do `hello` (entrada `hello.rounds` do bootfs).
    rounds: Option<u64>,
    /// Exige na serial que o `root` confirme as idas e voltas sem erro.
    hello: bool,
    /// Quanto esperar o QEMU.
    timeout: Duration,
    /// Tecla que o xtask injeta pelo monitor do QEMU (`sendkey`) quando o
    /// `i8042d` avisa que está pronto (T-406).
    key: Option<&'static str>,
}

/// O que o xtask digita no console virtio (`drvcli::CONSOLE_INPUT`).
/// A primeira linha é do `drvcli` (leitura do contrato); o resto é a senha de
/// teste que o `keyd` pede (T-527): criar com `SENHA` duas vezes, desbloquear
/// errando uma vez e, depois, errar três vezes para o volume ficar trancado.
/// As três últimas linhas são do `unlock` que o `drvcli` abandona antes da
/// resposta (T-870).
const CONSOLE_INPUT: &str = "optimus-entrada\nsenha-de-teste\nsenha-de-teste\nerrada\nsenha-de-teste\nx1\nx2\nx3\ny1\ny2\ny3\n";
/// Entrada do console no cenário de arquivos (T-814): só o `keyd` lê.
const FS_INPUT: &str = "senha-de-teste\n";
/// Ao criar o volume (T-815): a senha nova duas vezes e uma para abrir.
const FS_CREATE_INPUT: &str = "senha-de-teste\nsenha-de-teste\nsenha-de-teste\n";
/// Qual entrada o [`ConsoleFeed`] digita: 0 = [`CONSOLE_INPUT`], 3 a 6 = as
/// dos cenários de arquivos.
static CONSOLE_MODE: AtomicU8 = AtomicU8::new(0);
/// Como o modo 3, mas só depois de o `arquivista` falar com o volume trancado
/// (T-845).
const CONSOLE_GATED: u8 = 6;
/// Pede ao [`ConsoleFeed`] que digite a senha outra vez: um `optfs` que
/// reiniciou a pede de novo (T-862).
static CONSOLE_AGAIN: AtomicBool = AtomicBool::new(false);
/// Na queda do `optfs` (T-894), a senha outra vez, uma só, quando o novo a pede.
fn redigita(raw: &[u8], feito: &mut bool) {
    let pedidos = String::from_utf8_lossy(raw)
        .matches("optfs: esperando a senha")
        .count();
    if !*feito && pedidos > 1 {
        thread::sleep(Duration::from_secs(3));
        CONSOLE_AGAIN.store(true, Ordering::SeqCst);
        *feito = true;
    }
}

/// Senha de teste: não pode aparecer na serial nem ser repetida no console.
const TEST_PASSWORD: &str = "senha-de-teste";

/// Digita [`CONSOLE_INPUT`] no console virtio pelo socket do `chardev`.
struct ConsoleFeed {
    enabled: bool,
    sent: bool,
    conn: Option<std::os::unix::net::UnixStream>,
}

impl ConsoleFeed {
    fn new(opts: &Options) -> Self {
        Self {
            enabled: opts.devices.iter().any(|d| d.starts_with("virtconsole")),
            sent: false,
            conn: None,
        }
    }

    /// Conecta e digita quando o driver já pôs buffers na fila de recepção
    /// (a linha do driver). O cliente fica conectado até o QEMU sair, de
    /// propósito (T-750): com ele o QEMU consulta a fila de recepção sem
    /// parar, e no cenário com VT-d qualquer dispositivo que o desligamento
    /// largue ligado sem domínio vira falta de DMA.
    fn step(&mut self, serial: &str) {
        let mode = CONSOLE_MODE.load(Ordering::SeqCst);
        if let Some(c) = self.conn.as_mut()
            && CONSOLE_AGAIN.swap(false, Ordering::SeqCst)
            && c.write_all(FS_INPUT.as_bytes()).is_err()
        {
            println!("xtask: não consegui digitar a senha outra vez");
        }
        if self.enabled
            && !self.sent
            && (mode != CONSOLE_GATED || serial.contains("arq: "))
            && serial.contains("virtio-console: texto enviado")
            && let Ok(mut c) =
                std::os::unix::net::UnixStream::connect(root().join("target/vcon.sock"))
            && c.write_all(
                match mode {
                    3 | CONSOLE_GATED => FS_INPUT,
                    // Ninguém digita a senha (T-814).
                    4 => "",
                    5 => FS_CREATE_INPUT,
                    _ => CONSOLE_INPUT,
                }
                .as_bytes(),
            )
            .is_ok()
        {
            self.sent = true;
            self.conn = Some(c);
        }
    }
}

/// Linha do `i8042d` que libera a tecla injetada.
const KEY_READY: &str = "i8042d: teclado pronto";
/// Linha do `inputd` que encerra a injeção.
const KEY_SEEN: &str = "inputd: tecla ";
/// Linha do `ps2mouse` que libera o movimento injetado (T-516).
const MOUSE_READY: &str = "ps2mouse: mouse pronto";
/// Linha do `inputd` que encerra a injeção do movimento.
const MOUSE_SEEN: &str = "inputd: ponteiro ";
/// Intervalo entre injeções enquanto o `inputd` não mostra a tecla.
const KEY_RETRY: Duration = Duration::from_millis(300);

const SCENARIOS: &[Scenario] = &[
    Scenario {
        name: "boot normal",
        cmdline: "",
        markers: BOOT_MARKERS,
        forbidden: &["okernel: FALTA", "PÂNICO"],
        exit: Some(KERNEL_EXIT_OK),
        harness: None,
        screen: false,
        rounds: Some(BOOT_ROUNDS),
        hello: true,
        timeout: SMOKE_TIMEOUT,
        key: None,
    },
    Scenario {
        name: "falta proposital",
        cmdline: "test=fault",
        markers: FAULT_MARKERS,
        forbidden: &["okernel: desligando"],
        exit: None,
        harness: None,
        screen: false,
        rounds: None,
        hello: false,
        timeout: SMOKE_TIMEOUT,
        key: None,
    },
    PANIC_SCENARIO,
];

/// Pânico proposital (T-110); com `smp.panic_cpu`, vindo de um AP (T-322).
const PANIC_SCENARIO: Scenario = Scenario {
    name: "pânico proposital",
    cmdline: "test=panic",
    markers: PANIC_MARKERS,
    forbidden: &["okernel: desligando", "okernel: FALTA"],
    exit: Some(KERNEL_EXIT_FAILURE),
    harness: None,
    screen: true,
    rounds: None,
    hello: false,
    timeout: SMOKE_TIMEOUT,
    key: None,
};

/// Testes de kernel (T-111): o kernel roda os testes registrados e sai com 33
/// se todos passarem.
const KERNEL_SCENARIO: Scenario = Scenario {
    name: "testes de kernel",
    cmdline: "test=kernel",
    markers: &[KTEST_START, KTEST_END],
    forbidden: &["ktest: FALHOU", "okernel: FALTA", "PÂNICO"],
    exit: Some(KERNEL_EXIT_OK),
    harness: Some(Harness::Kernel),
    screen: false,
    rounds: Some(KTEST_ROUNDS),
    hello: false,
    timeout: KTEST_TIMEOUT,
    key: None,
};

/// Aceites do T-403 e do T-404 (`cargo xtask test iommu`, também no
/// `all`): com `-device intel-iommu` e `-device edu`, o DMA do `edu` só
/// passa ligado ao domínio (desligado, vira falta registrada), e a MSI dele
/// acorda a notificação ligada ao `Interrupt`, pela entrada de remapeamento
/// presa ao BDF dele (o QEMU com TCG liga `intremap` por padrão).
const IOMMU_SCENARIO: Scenario = Scenario {
    name: "VT-d isola o DMA do edu e a MSI dele acorda a notificação",
    cmdline: "test=kernel ktest=dev.",
    markers: &[
        KTEST_START,
        "okernel: VT-d ligado: 1 unidade(s)",
        "okernel: remapeamento de interrupções ligado",
        "okernel: falta de DMA: dev=00:",
        KTEST_END,
    ],
    forbidden: &[
        "ktest: FALHOU",
        "okernel: FALTA",
        "PÂNICO",
        "sem edu ou sem IOMMU",
        "sem edu;",
        "ktest: sem remapeamento",
    ],
    ..KERNEL_SCENARIO
};

/// O `edu` dos cenários de IOMMU, em posição fixa. Sem ela a posição depende da
/// IOMMU: o `amd-iommu` ocupa uma função PCI, e o `edu` caía em 00:04.0, onde
/// fica o virtio-rng do OVMF no boot com VT-d (T-754).
const EDU: &str = "edu,addr=0x10";
/// Onde o [`EDU`] fica: o único dispositivo que pode causar falta de DMA.
const EDU_BDF: &str = "00:10.0";
/// Começo da linha do kernel para cada falta de DMA.
const DMA_FAULT: &str = "okernel: falta de DMA: dev=";

/// Aceite de ponta a ponta do M4 (T-401, T-403 e T-404): boot normal com
/// `intel-iommu` e `edu`. O `pcid` publica o `edu`, o `devmgr` casa com o
/// `drvteste`, cria `bar0`, `irq0` e `dma`, liga bus master e o parte; o
/// driver faz DMA de ida e volta com MSI (remapeada) e um DMA fora do
/// domínio, que a IOMMU barra.
const DRIVER_SCENARIO: Scenario = Scenario {
    name: "devmgr parte o drvteste, que faz DMA isolado e recebe a MSI do edu",
    markers: &[
        "okernel: remapeamento de interrupções ligado",
        "devmgr: 14 drivers no conjunto",
        "1234:11e8 1 BARs: drvteste",
        "devmgr: driver partiu com",
        "svcmgr: drvteste em Running",
        "drvteste: DMA e MSI pelo edu ok",
        "drvteste: DMA fora do domínio pedido",
        "iova=0x200000",
        // T-422 (ADR 0051): o `devmgr` contém o driver que faltou, o
        // `svcmgr` o para e ele parte de novo, agora sem o DMA ruim.
        "devmgr: falta de DMA do driver drvteste: contido",
        CONTAINED,
        "svcmgr: drvteste parado pelo devmgr",
        "devmgr: driver drvteste reiniciado",
        "drvteste: reiniciado pelo devmgr, DMA válido ok",
        "okernel: desligando",
    ],
    forbidden: &[
        "okernel: FALTA",
        "PÂNICO",
        "drvteste: falhou",
        "driver não partiu",
        "isolado após",
    ],
    ..SCENARIOS[0]
};

/// T-856: o `drvteste` termina (`restart = "never"`) com o `edu` em bus
/// master; depois o `svcmgr` mata o `devmgr` à força. O `devmgr` que volta
/// desliga o `edu`, que ficou sem driver, e poupa quem tem driver vivo.
const DEVMGR_KILLED_SCENARIO: Scenario = Scenario {
    name: "devmgr morto à força: o seguinte desliga o bus master sem driver vivo",
    markers: &[
        "drvteste: reiniciado pelo devmgr, DMA válido ok",
        "svcmgr: drvteste terminou",
        // Só o `edu` ficou sem driver; os quatro drivers de teste do chipset
        // seguem vivos e não são tocados.
        "devmgr: bus master: 1 desligados, 4 com dono",
        "svcmgr: mata: devmgr voltou",
        "okernel: desligando",
    ],
    forbidden: &[
        "okernel: FALTA",
        "PÂNICO",
        "drvteste: falhou",
        "DMA não parou",
        "svcmgr: mata: devmgr não",
    ],
    ..SCENARIOS[0]
};

/// Quando o `svcmgr` mata o `devmgr` no [`DEVMGR_KILLED_SCENARIO`]: depois
/// de o `drvteste` terminar.
const DEVMGR_KILL: &str = "devmgr 4000";

/// Linha do `devmgr` com o tempo da falta à contenção (T-511).
const CONTAINED: &str = "µs depois da falta";

/// Aceite da T-511 (ADR 0055): o mesmo roteiro da T-422 com `amd-iommu`.
/// A falta do `drvteste` chega ao `devmgr` pela MSI do log de eventos, e
/// ele contém e reinicia o driver como no VT-d.
const AMD_DRIVER_SCENARIO: Scenario = Scenario {
    name: "devmgr contém e reinicia o drvteste com AMD-Vi",
    markers: &[
        "okernel: AMD-Vi ligado: 1 unidade(s)",
        "okernel: remapeamento de interrupções ligado",
        "1234:11e8 1 BARs: drvteste",
        "svcmgr: drvteste em Running",
        "drvteste: DMA e MSI pelo edu ok",
        "drvteste: DMA fora do domínio pedido",
        "okernel: falta de DMA: dev=00:",
        "devmgr: falta de DMA do driver drvteste: contido",
        CONTAINED,
        "svcmgr: drvteste parado pelo devmgr",
        "devmgr: driver drvteste reiniciado",
        "drvteste: reiniciado pelo devmgr, DMA válido ok",
        "okernel: desligando",
    ],
    forbidden: &[
        "okernel: FALTA",
        "PÂNICO",
        "drvteste: falhou",
        "driver não partiu",
        "isolado após",
        "AMD-Vi sem interrupção de falta",
    ],
    ..SCENARIOS[0]
};

/// Marcadores do bloco de drivers do M4 (T-420): os legados (`acpid`,
/// `rtcd`, `i8042d` e `inputd`) e os seis virtio (T-411 a T-416), todos no
/// mesmo boot. `$extra` junta o que só vale com IOMMU.
macro_rules! m4_markers {
    ($($extra:expr),* $(,)?) => {
        &[
            // Legados: o `acpid` publica o teclado PS/2 e o RTC, o `devmgr`
            // os casa e a tecla injetada chega ao `inputd` (T-405, T-406).
            "acpid: PNP0303: 2 portas, 1 IRQs",
            "acpid: PNP0B00: 1 portas, 1 IRQs",
            "[\"PNP0B00\"]: rtcd",
            "rtcd: RTC em ",
            "[\"PNP0303\"]: i8042d",
            "i8042d: teclado pronto",
            "inputd: tecla 0x1e apertada",
            // T-516: o mouse PS/2 parte pelo nó `PNP0F13`. O movimento só é
            // exigido na integração: com IOMMU o boot é mais lento e o
            // `ps2mouse` fica pronto no fim da janela de supervisão.
            "acpid: PNP0F13: 2 portas, 1 IRQs",
            "[\"PNP0F13\"]: ps2mouse",
            "ps2mouse: mouse pronto",
            // virtio: o `devmgr` casa cada função com o driver, que
            // negocia o transporte moderno e faz a operação do seu aceite.
            "1af4:1042 ",
            "1af4:1044 ",
            "1af4:1043 ",
            "svcmgr: virtio-blk em Running",
            "virtio-blk: 51200 setores",
            "virtio-blk: setor escrito e lido com BLAKE3 igual",
            // T-520: o `storaged` lê a GPT pelo `BlockDevice` e serve as
            // partições; o `drvcli` escreve e lê blocos pelo contrato.
            "storaged: 4 partições: sys-a sys-b data models",
            "storaged: contrato BlockStore pronto",
            "virtio-rng: bytes do dispositivo variam",
            "virtio-console: texto enviado",
            // T-514: o cliente conversa com o driver pelo contrato gerado.
            "drvcli: console ok",
            "drvcli: console: entrada ok",
            // T-527: o `keyd` cria e desbloqueia um volume pedindo a senha no
            // console; o cliente (no papel do `optfs`) nunca a vê.
            "drvcli: keyd: volume criado",
            "drvcli: keyd: volume desbloqueado",
            "drvcli: keyd: volume trancado sem a senha",
            "drvcli: keyd: vivo depois do pedido abandonado",
            "drvcli: display ok",
            // T-710: o quadro do driver, pintado pela fila do `gpu-hal`.
            "drvcli: gpu-hal: quadro de cor sólida ok",
            "drvcli: optfs ok",
            "drvcli: storage ok",
            // T-633: o `netd` obtém 10.0.2.15, o roteador e o DNS do servidor
            // DHCP do QEMU (a concessão de 86400 s é a do slirp).
            "netd: dhcp: 10.0.2.15 via 10.0.2.2 dns 10.0.2.3 por 86400 s",
            // T-630 e T-631: o `netd` liga ao `NetDevice` e resolve o MAC do
            // roteador do QEMU por ARP.
            "netd: arp: roteador 10.0.2.2 resolvido",
            // T-632: o eco ICMP ao roteador do QEMU volta.
            "netd: icmp: roteador 10.0.2.2 respondeu ao eco",
            // T-634: o datagrama UDP ao servidor de eco do host volta.
            "netd: udp: eco do host",
            // T-635: a conexão TCP ao eco do host leva 4000 bytes e eles
            // voltam iguais.
            "netd: tcp: eco do host",
            // T-637: o `netd` nega o socket a quem não tem `net:access:` (o
            // `drvcli`) e deixa o `netcli`, com política, falar só com o
            // eco do host: o destino fora da lista é negado.
            "drvcli: net: sem NetAccess, socket negado",
            "netcli: política: destino fora da lista negado",
            "netcli: tcp: eco do host",
            "netcli: udp: eco do host",
            // T-638: a entrada é bloqueada; só a porta da política escuta, e o
            // processo que passa do limite de sockets é contido.
            // T-639: nome fora da política negado sem consulta; o que a política
            // lista é resolvido (ou, sem DNS no ambiente, desiste sem travar).
            "netcli: dns: nome fora da política negado",
            "netcli: dns: consulta concluída",
            "netcli: firewall: listen fora da política negado",
            "netcli: firewall: escutando",
            "netcli: firewall: entrada aprovada atendida",
            "netcli: firewall: limite de sockets contido",
            "netcli: fim com um socket aberto",
            "morto: 1 socket(s) fechado(s)",
            // T-654: o `tlsd` faz o handshake TLS 1.3 híbrido com o `tlshost`
            // (modo `pin`) e entrega a resposta HTTP pelos anéis; recusa o
            // servidor só TLS 1.2 e o sem o grupo híbrido; aplica o
            // `NetAccess` do cliente (destino fora da lista negado). Sem `pin`
            // a cadeia vale pela hora do RTC (ADR 0095) e a CA de teste é
            // recusada.
            "tlsd: pronto",
            "netcli: tls: GET ao servidor do host",
            "netcli: tls: servidor só TLS 1.2 recusado",
            "netcli: tls: servidor sem grupo híbrido recusado",
            "netcli: tls: destino fora da lista negado",
            "netcli: tls: cadeia conferida, certificado recusado",
    "netcli: dot: nome resolvido pelo servidor DoT do host",
    "netcli: dot: nome inexistente deu NXDOMAIN",
    "netcli: dot: resposta com ID errado recusada",
            // T-730 (ADR 0076): o `netd` lê o `netd.dns`, o `tlsd` abre a
            // sessão com o servidor DoT e oferece o enlace, e `connect_name`
            // resolve por ele: o nome do eco conecta, e uma resposta com o ID
            // trocado vira "DNS seguro indisponível", sem cair para o claro.
            "tlsd: dns: enlace seguro oferecido ao netd",
            "netd: dns: enlace seguro 1 no ar",
            "netcli: dns: nome resolvido pelo DNS seguro e conectado",
            "netcli: dns: resposta falsa recusada, DNS seguro indisponível",
            // T-854 (ADR 0090, item 8): o `netd` confere a cadeia DNSSEC da
            // zona de teste até a âncora do `netd.dns`.
            "netd: dns: DNSSEC com a âncora do netd.dns",
            "netd: dns: DNSSEC ok: eco.optimus.test",
            "netd: dns: assinatura inválida: adulterada.optimus.test",
            "netcli: dns: assinatura DNSSEC inválida recusada",
            // T-640: o SLAAC forma o endereço do prefixo anunciado pelo
            // roteador do QEMU (slirp IPv6) e o eco ICMPv6 ao roteador volta.
            "netd: ipv6: roteador respondeu ao eco pelo endereco SLAAC",
            "drvcli: input ok",
            "drvcli: input evento 0x1e",
            "drvcli: entropy ok",
            // T-518: o `keyd` soma a contribuição do virtio-rng à semente.
            "keyd: contribuição virtio=",
            "keyd: semente=",
            "keyd: gerador semeado",
            "1af4:1052 ",
            "virtio-input: fila de eventos pronta",
            "virtio-input: tecla 0x1e encaminhada",
            "1af4:1041 ",
            "virtio-net: ARP enviado e resposta recebida",
            "1af4:1050 ",
            "virtio-gpu: quadro de cor sólida enviado",
            "okernel: desligando",
            $($extra),*
        ]
    };
}

/// Aceite da T-420 sem IOMMU: todos os drivers do M4 sobem no q35 e fazem
/// o que o aceite de cada um pede.
const VIRTIO_SCENARIO: Scenario = Scenario {
    name: "drivers do M4: legados e virtio, sem IOMMU",
    // Sem VT-d o enlace é `DoT`; com VT-d, `DoH` (T-853).
    markers: m4_markers!("netd: dns: servidor DoT 10.0.2.2:47112, consulta em claro negada"),
    forbidden: M4_FORBIDDEN,
    key: Some("a"),
    // O `tlsd` faz handshakes de verdade sob TCG (T-657).
    timeout: Duration::from_mins(8),
    ..SCENARIOS[0]
};

/// Aceite da T-420 com IOMMU: o mesmo bloco com `intel-iommu` e
/// `iommu_platform=on`; nenhum driver pode causar falta de DMA.
const VIRTIO_IOMMU_SCENARIO: Scenario = Scenario {
    name: "drivers do M4: legados e virtio, com VT-d",
    markers: m4_markers!(
        "okernel: VT-d ligado: 1 unidade(s)",
        "okernel: remapeamento de interrupções ligado",
        // T-750: os dispositivos param antes de o domínio deles morrer.
        "devmgr: DMA desligado em ",
        // T-853 (ADR 0090, item 7): neste boot o `netd.dns` manda usar DoH,
        // e o `connect_name` resolve pelo servidor do host por HTTPS.
        "netd: dns: servidor DoH 10.0.2.2:47115, consulta em claro negada",
    ),
    forbidden: M4_IOMMU_FORBIDDEN,
    ..VIRTIO_SCENARIO
};

/// O que nenhum boot do bloco de drivers pode mostrar.
const M4_FORBIDDEN: &[&str] = &[
    "okernel: FALTA",
    "PÂNICO",
    "virtio-blk: falhou",
    "virtio-rng: falhou",
    "virtio-console: falhou",
    "drvcli: console: falhou",
    "drvcli: console: entrada falhou",
    "drvcli: keyd: sem serviço",
    "drvcli: keyd: criar falhou",
    "drvcli: keyd: desbloqueio falhou",
    "drvcli: keyd: trancado falhou",
    "drvcli: keyd: abandono falhou",
    TEST_PASSWORD,
    "drvcli: console: sem driver",
    "drvcli: display: falhou",
    "drvcli: display: sem driver",
    "drvcli: gpu-hal: falhou",
    "drvcli: storage: falhou",
    "drvcli: storage: sem serviço",
    "storaged: falhou",
    "storaged: GPT inválida",
    "netd: falhou",
    "drvcli: net: falhou",
    "drvcli: net: sem serviço",
    "netcli: tcp: falhou",
    "netcli: udp: falhou",
    "netcli: firewall: falhou",
    "netcli: dns: falhou",
    "netcli: tls: falhou",
    "netcli: tls: sem serviço",
    "tlsd: falhou",
    "netcli: sem serviço",
    "drvcli: input: falhou",
    "drvcli: input: sem driver",
    "drvcli: entropy: falhou",
    "drvcli: entropy: sem driver",
    "virtio-input: falhou",
    "virtio-net: falhou",
    "virtio-gpu: falhou",
    "driver não partiu",
];

/// Com IOMMU, além disso, nenhuma falta de DMA: os drivers só tocam o que o
/// domínio deles mapeia.
const M4_IOMMU_FORBIDDEN: &[&str] = &[
    "okernel: FALTA",
    "PÂNICO",
    "virtio-blk: falhou",
    "virtio-rng: falhou",
    "virtio-console: falhou",
    "drvcli: console: falhou",
    "drvcli: console: entrada falhou",
    "drvcli: keyd: sem serviço",
    "drvcli: keyd: criar falhou",
    "drvcli: keyd: desbloqueio falhou",
    "drvcli: keyd: trancado falhou",
    "drvcli: keyd: abandono falhou",
    TEST_PASSWORD,
    "drvcli: console: sem driver",
    "drvcli: display: falhou",
    "drvcli: display: sem driver",
    "drvcli: gpu-hal: falhou",
    "drvcli: storage: falhou",
    "drvcli: storage: sem serviço",
    "storaged: falhou",
    "storaged: GPT inválida",
    "netd: falhou",
    "drvcli: net: falhou",
    "drvcli: net: sem serviço",
    "netcli: tcp: falhou",
    "netcli: udp: falhou",
    "netcli: firewall: falhou",
    "netcli: dns: falhou",
    "netcli: tls: falhou",
    "netcli: tls: sem serviço",
    "tlsd: falhou",
    "netcli: sem serviço",
    "drvcli: input: falhou",
    "drvcli: input: sem driver",
    "drvcli: entropy: falhou",
    "drvcli: entropy: sem driver",
    "virtio-input: falhou",
    "virtio-net: falhou",
    "virtio-gpu: falhou",
    "driver não partiu",
    "okernel: falta de DMA",
];

/// Aceite da T-415: o texto que o `virtio-console` escreveu chegou ao
/// `chardev` do QEMU (`target/vcon.txt`).
fn virtio_console_out() -> Result<()> {
    let out = root().join("target/vcon.txt");
    let text = fs::read_to_string(&out).map_err(|e| format!("lendo {}: {e}", out.display()))?;
    if text.contains("ola do processo de usuario") {
        println!("xtask: virtio-console: o texto chegou ao chardev do QEMU");
        // T-527: o `keyd` pediu as senhas, mostrou a chave de recuperação
        // só no console e não repetiu a senha de teste.
        for want in [
            "keyd: senha nova: ",
            "keyd: senha: ",
            "keyd: chave de recuperação",
        ] {
            if !text.contains(want) {
                return Err(format!("virtio-console: o chardev não tem {want:?}"));
            }
        }
        if text.contains(TEST_PASSWORD) {
            return Err("virtio-console: a senha de teste apareceu no console".into());
        }
        Ok(())
    } else {
        Err(format!(
            "virtio-console: o chardev não recebeu o texto (veio {text:?})"
        ))
    }
}

/// Linhas do `keyd` na imagem de teste (ADR 0054, item 6).
const KEYD_VIRTIO: &str = "keyd: contribuição virtio=";
const KEYD_SEED: &str = "keyd: semente=";
/// O `keyd` sem o dispositivo, ou com ele em `Failed` (ADR 0054, item 5).
const KEYD_SEM_VIRTIO: &str = "keyd: sem virtio-rng; semente só do kernel";

/// Boot só com o que o `keyd` precisa, para os cenários de entropia.
const KEYD_SCENARIO: Scenario = Scenario {
    name: "keyd: semente do sistema",
    markers: &["keyd: gerador semeado", "okernel: desligando"],
    forbidden: &[
        "okernel: FALTA",
        "PÂNICO",
        "keyd: falha",
        "keyd: sem entropia",
    ],
    ..SCENARIOS[0]
};

/// Aceite da T-754: o `virtio-rng` entrega bytes ao `keyd` por trás do
/// AMD-Vi. Sem o [`EDU`] no boot, qualquer falta de DMA reprova
/// ([`check_dma_faults`]).
const AMD_RNG_SCENARIO: Scenario = Scenario {
    name: "virtio-rng com AMD-Vi, sem falta de DMA",
    markers: &[
        "okernel: AMD-Vi ligado: 1 unidade(s)",
        "okernel: remapeamento de interrupções ligado",
        "virtio-rng: bytes do dispositivo variam",
        KEYD_VIRTIO,
        "keyd: gerador semeado",
        "okernel: desligando",
    ],
    ..KEYD_SCENARIO
};

/// Valor de `prefixo` na serial (até o fim da linha).
fn keyd_field(serial: &str, prefix: &str) -> Result<String> {
    serial
        .lines()
        .find_map(|l| l.split_once(prefix))
        .map(|(_, v)| v.trim().to_string())
        .ok_or_else(|| format!("a serial não tem {prefix:?}"))
}

/// Arquivo de bytes sem blocos repetidos para o `rng-random`; com `constante`,
/// tudo a partir do byte 160 é igual: o OVMF gasta uns 80 bytes do arquivo no
/// `EFI_RNG` e o autoteste do driver lê dois blocos, então a leitura do `keyd`
/// cai nessa parte e derruba o teste de saúde.
fn rng_file(name: &str, constante: bool) -> Result<PathBuf> {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut bytes = Vec::with_capacity(1 << 14);
    for _ in 0..1 << 14 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        bytes.push(u8::try_from((state >> 33) & 0xff).unwrap_or(0));
    }
    if constante {
        bytes[160..].fill(0xaa);
    }
    let path = root().join("target").join(name);
    fs::write(&path, bytes).map_err(|e| format!("gravando {}: {e}", path.display()))?;
    Ok(path)
}

/// Aceite da T-518 (ADR 0054, item 7): com o `rng-random` de arquivo fixo, dois
/// boots mostram a mesma contribuição virtio e sementes diferentes (o
/// dispositivo soma e não substitui); sem o dispositivo o `keyd` parte só com
/// o kernel; com bytes repetidos o driver marca `Failed` e o `keyd` segue
/// só com o kernel.
fn keyd_entropy(opts: &Options) -> Result {
    build_test(opts)?;
    let with_file = |file: &Path| Options {
        devices: vec!["virtio-rng-pci,disable-legacy=on,rng=rngfix"],
        objects: vec![format!("rng-random,id=rngfix,filename={}", file.display())],
        ..opts.clone()
    };
    let fixed = rng_file("rng-fixo.bin", false)?;
    let first = boot_scenario(&with_file(&fixed), &KEYD_SCENARIO)?;
    let second = boot_scenario(&with_file(&fixed), &KEYD_SCENARIO)?;
    let (v1, v2) = (
        keyd_field(&first, KEYD_VIRTIO)?,
        keyd_field(&second, KEYD_VIRTIO)?,
    );
    let (s1, s2) = (
        keyd_field(&first, KEYD_SEED)?,
        keyd_field(&second, KEYD_SEED)?,
    );
    if v1 != v2 {
        return Err(format!(
            "keyd: a contribuição virtio mudou entre boots ({v1} e {v2})"
        ));
    }
    if s1 == s2 {
        return Err(format!(
            "keyd: a semente repetiu entre boots ({s1}): o virtio substituiu o kernel"
        ));
    }
    println!("xtask: keyd: contribuição virtio {v1} igual e sementes {s1} e {s2} diferentes");
    let sem = Scenario {
        name: "keyd: sem virtio-rng",
        markers: &[
            KEYD_SEM_VIRTIO,
            "keyd: gerador semeado",
            "okernel: desligando",
        ],
        ..KEYD_SCENARIO
    };
    boot_scenario(opts, &sem)?;
    let ruim = rng_file("rng-repetido.bin", true)?;
    let falha = Scenario {
        name: "keyd: virtio-rng com bytes repetidos",
        markers: &[
            "virtio-rng: teste de saúde falhou",
            KEYD_SEM_VIRTIO,
            "keyd: gerador semeado",
            "okernel: desligando",
        ],
        ..KEYD_SCENARIO
    };
    boot_scenario(&with_file(&ruim), &falha)?;
    Ok(())
}

/// O mesmo aceite com `-device amd-iommu` (T-403). A falta chega pela MSI
/// do log de eventos em até 1 ms do DMA (ADR 0055; T-510), mas o
/// `amd-iommu` do QEMU grava o endereço e o sentido fora do formato da AMD:
/// só o dispositivo se confere.
const AMD_IOMMU_SCENARIO: Scenario = Scenario {
    name: "AMD-Vi isola o DMA do edu e a falta chega pela interrupção",
    cmdline: "test=kernel ktest=dev.",
    markers: &[
        KTEST_START,
        "okernel: AMD-Vi ligado: 1 unidade(s)",
        "okernel: remapeamento de interrupções ligado",
        "okernel: falta de DMA: dev=00:",
        "ktest: AMD-Vi: ",
        KTEST_END,
    ],
    forbidden: &[
        "ktest: FALHOU",
        "okernel: FALTA",
        "PÂNICO",
        "sem edu ou sem IOMMU",
        "sem edu;",
        "ktest: sem remapeamento",
        "AMD-Vi sem interrupção de falta",
    ],
    ..KERNEL_SCENARIO
};

/// Aceite do T-324 (`cargo xtask test smp`): dois processos alternam 10⁶
/// vezes cada, em CPUs distintas, só com despertares de uma CPU para a
/// outra. Em release: cerca de um minuto sob TCG com 4 e 8 CPUs; com 2, o
/// QEMU demora mais a tirar uma vCPU do `hlt` e leva uns cinco.
const ALTERNATE_SCENARIO: Scenario = Scenario {
    name: "dois processos alternando 10⁶ vezes em CPUs distintas",
    cmdline: "test=kernel ktest=smp.dois_processos smp.alternate=1000000",
    timeout: Duration::from_mins(15),
    key: None,
    ..KERNEL_SCENARIO
};

/// Aceite do T-327 (em `cargo xtask test smp`, release): 10⁶ idas e voltas
/// de IPC com o servidor começando noutra CPU; ele segue quem chama e o
/// resto é troca direta na CPU do cliente.
const IPC_SCENARIO: Scenario = Scenario {
    name: "10⁶ idas e voltas de IPC com o servidor seguindo quem chama",
    cmdline: "test=kernel ktest=smp.ipc_servidor smp.ipc=1000000",
    timeout: Duration::from_mins(15),
    key: None,
    ..KERNEL_SCENARIO
};

/// Aceite do T-326 (em `cargo xtask test smp`, release): 10⁵ trocas de
/// mapeamento lidas por outra CPU sem nenhuma leitura pela tradução velha.
/// Sob TCG, cerca de meio minuto com 4 e 8 CPUs; com 2, uns três.
const SHOOTDOWN_SCENARIO: Scenario = Scenario {
    name: "10⁵ shootdowns sem tradução velha",
    cmdline: "test=kernel ktest=smp.shootdown_sem smp.shootdown=100000",
    timeout: Duration::from_mins(15),
    key: None,
    ..KERNEL_SCENARIO
};

/// Minutos do `cargo xtask test stress` sem `--minutes` (aceite do T-329).
const STRESS_MINUTES: u64 = 30;

/// CPUs do `cargo xtask test stress` sem `--smp`.
const STRESS_CPUS: u32 = 4;

/// Aceite do T-212 (`cargo xtask test hello`): o boot normal com 10⁶ idas
/// e voltas entre o `hello` e o `root`. Fica fora do `test all` pelo tempo.
const HELLO_SCENARIO: Scenario = Scenario {
    name: "hello com 10⁶ idas e voltas",
    cmdline: "",
    markers: BOOT_MARKERS,
    forbidden: &["okernel: FALTA", "PÂNICO"],
    exit: Some(KERNEL_EXIT_OK),
    harness: None,
    screen: false,
    rounds: Some(HELLO_ROUNDS),
    hello: true,
    timeout: HELLO_TIMEOUT,
    key: None,
};
/// Limite dos testes de usuário: o anel SPSC passa 10⁷ itens entre dois
/// processos (T-339), 3,5 min em TCG com 2 CPUs.
const USER_TIMEOUT: Duration = Duration::from_mins(15);

/// Testes de usuário (T-332, `cargo xtask test user`): o kernel inicia o
/// serviço `utest` do bootfs no lugar do `root`, e ele escreve o relatório
/// na serial. O kernel sai com 33 quando o `utest` termina; quem diz se os
/// testes passaram é o relatório (`utest: fim: N ok, 0 falharam`).
///
/// `kheap=64` dá ao `utest` uma cota raiz de 56 MiB. Com os 32 MiB padrão a
/// cota era de 28 MiB, e a cópia do bootfs levava uns 6 MiB até a ADR 0096:
/// `thread.alocacao_repetida` (4 threads, pico de 10 segmentos de 2 MiB)
/// rodava com ~230 KiB de folga, e qualquer crescimento do bootfs ou das
/// tabelas de página (que o `vm_unmap` não devolve) virava pânico de memória.
const USER_SCENARIO: Scenario = Scenario {
    name: "testes de usuário",
    cmdline: "test=user kheap=64",
    markers: &[UTEST_START, UTEST_END],
    forbidden: &["utest: FALHOU", "ostd: pânico", "okernel: FALTA", "PÂNICO"],
    exit: Some(KERNEL_EXIT_OK),
    harness: Some(Harness::User),
    screen: false,
    rounds: None,
    hello: false,
    timeout: USER_TIMEOUT,
    key: None,
};

/// Primeira linha do harness: `ktest: início, N testes`.
const KTEST_START: &str = "ktest: início, ";
/// Última linha do harness: `ktest: fim: N ok, M falharam`.
const KTEST_END: &str = "ktest: fim: ";
/// Mesmo relatório do `utest`.
const UTEST_START: &str = "utest: início, ";
const UTEST_END: &str = "utest: fim: ";

/// Dá boot em cada cenário e confere a serial com [`check_serial`]; com
/// mais de um boot, confere também que o mapa direto mudou de lugar.
fn smoke(opts: &Options, scenarios: &[Scenario]) -> Result {
    build_test(opts)?;
    let mut bases = Vec::new();
    for scenario in scenarios {
        let serial = boot_scenario(opts, scenario)?;
        bases.extend(direct_map_base(&serial));
        // T-511 (ADR 0055, item 7): da falta à contenção, pelo `devmgr`.
        if let Some(line) = serial.lines().find(|l| l.contains(CONTAINED)) {
            let text = line.split_once("devmgr: ").map_or(line, |(_, t)| t);
            println!("xtask: {}: {}", scenario.name, text.trim());
        }
    }
    check_direct_map_bases(&bases)
}

/// Base do mapa direto anunciada pelo kernel na serial.
fn direct_map_base(serial: &str) -> Option<u64> {
    let line = serial
        .lines()
        .find_map(|l| l.split_once(DIRECT_MAP_LINE))?
        .1;
    let hex = line.trim().strip_prefix("0x")?;
    u64::from_str_radix(hex, 16).ok()
}

/// Com dois ou mais boots, a base do mapa direto não pode ter sido a mesma
/// em todos (ADR 0026; a chance de coincidir por acaso é de 1 em 2^16 por
/// par de boots).
fn check_direct_map_bases(bases: &[u64]) -> Result {
    if bases.len() >= 2 && bases.iter().all(|b| *b == bases[0]) {
        return Err(format!(
            "o mapa direto ficou em {:#x} em {} boots",
            bases[0],
            bases.len()
        ));
    }
    if bases.len() >= 2 {
        let list: Vec<String> = bases.iter().map(|b| format!("{b:#x}")).collect();
        println!("xtask: mapa direto mudou entre boots: {}", list.join(", "));
    }
    Ok(())
}

/// Linha do `optboot` com a hora do RTC (T-358).
const WALL_LINE: &str = "optboot: hora do RTC ";
/// Erro aceito da hora de parede do boot contra o RTC do QEMU, em segundos
/// (aceite da T-358). O `optboot` amostra o TSC na virada do segundo do
/// RTC, então a resolução de 1 s do `GetTime` não entra no erro.
const WALL_TOLERANCE_S: i64 = 1;

/// Aceite da T-358: a hora que o `optboot` leu tem de ser a do RTC que o
/// QEMU emula, lido pelo monitor quando a linha chega. Sem a linha (cenários
/// que não passam pelo `optboot`) não há o que conferir.
///
/// A referência não é o relógio do host (T-752): o RTC emulado se afasta
/// dele em até 1,5 s, conforme o instante em que o QEMU o cria e em que o
/// firmware o reinicia, e o guest não tem como ver essa diferença.
fn check_wall_time(serial: &str, rtc: Option<std::result::Result<i64, String>>) -> Result {
    let Some((_, rest)) = serial.lines().find_map(|l| l.split_once(WALL_LINE)) else {
        return Ok(());
    };
    let secs: i64 = rest
        .split(' ')
        .next()
        .and_then(|w| w.parse().ok())
        .ok_or_else(|| format!("linha da hora do RTC ilegível: {rest}"))?;
    let rtc = rtc.ok_or("a linha da hora do RTC não foi vista ao chegar")??;
    // O RTC é lido depois da linha, então anda para a frente, nunca para trás.
    let err = secs - rtc;
    println!("xtask: hora do RTC difere {err} s da do RTC do QEMU");
    if err.abs() > WALL_TOLERANCE_S {
        return Err(format!(
            "hora do RTC errada em {err} s (limite {WALL_TOLERANCE_S} s)"
        ));
    }
    Ok(())
}

/// Segundos Unix da resposta do monitor a `qom-get /machine rtc-time`, um
/// JSON com os campos de `struct tm`.
fn parse_rtc_time(reply: &str) -> Option<i64> {
    let body = reply.split_once('{')?.1.split_once('}')?.0;
    let field = |name: &str| -> Option<i64> {
        let (_, v) = body.split_once(&format!("\"{name}\":"))?;
        v.split([',', '\n', '\r']).next()?.trim().parse().ok()
    };
    // Dias desde 1970-01-01, com o ano começando em março.
    let month = field("tm_mon")? + 1;
    let year = field("tm_year")? + 1900 - i64::from(month <= 2);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + field("tm_mday")? - 1;
    let days = year * 365 + year / 4 - year / 100 + year / 400 + day_of_year - 719_468;
    Some(days * 86_400 + field("tm_hour")? * 3600 + field("tm_min")? * 60 + field("tm_sec")?)
}

/// A hora do RTC emulado agora, pelo monitor do QEMU.
fn qemu_rtc_time(monitor: &Path) -> std::result::Result<i64, String> {
    let run = || -> std::io::Result<String> {
        let mut sock = UnixStream::connect(monitor)?;
        sock.set_read_timeout(Some(Duration::from_millis(100)))?;
        writeln!(sock, "qom-get /machine rtc-time")?;
        let (mut out, mut chunk) = (Vec::new(), [0u8; 4096]);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) && !out.contains(&b'}') {
            match sock.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&chunk[..n]),
                Err(_) => {}
            }
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    };
    let reply = run().map_err(|e| format!("monitor do QEMU: {e}"))?;
    parse_rtc_time(&reply).ok_or_else(|| format!("RTC do QEMU ilegível: {reply:?}"))
}

/// Lê a serial do QEMU numa thread e, quando chega a linha da hora do RTC,
/// lê o RTC emulado pelo monitor.
#[allow(clippy::type_complexity, reason = "par devolvido a um só chamador")]
fn spawn_reader(
    mut stdout: std::process::ChildStdout,
    tx: mpsc::Sender<Vec<u8>>,
    monitor: PathBuf,
) -> (
    Arc<std::sync::Mutex<Option<std::result::Result<i64, String>>>>,
    thread::JoinHandle<()>,
) {
    let wall_rtc = Arc::new(std::sync::Mutex::new(None));
    let rtc = wall_rtc.clone();
    let reader = thread::spawn(move || {
        let mut chunk = [0u8; 4096];
        let mut tail = Vec::new();
        while let Ok(n @ 1..) = stdout.read(&mut chunk) {
            if let Ok(mut s) = rtc.lock()
                && s.is_none()
            {
                tail.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&tail);
                if text
                    .split_once(WALL_LINE)
                    .is_some_and(|(_, r)| r.contains('\n'))
                {
                    *s = Some(qemu_rtc_time(&monitor));
                }
                if tail.len() > 1 << 16 {
                    tail.drain(..tail.len() - 4096);
                }
            }
            if tx.send(chunk[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    (wall_rtc, reader)
}

/// A serial do cenário; com `OPTIMUS_SERIAL_DIR`, gravada também em
/// `<dir>/<nome>.log`, para ler os carimbos do log depois.
fn serial_of(sc: &Scenario, raw: &[u8]) -> String {
    let serial = String::from_utf8_lossy(raw).into_owned();
    if let Ok(dir) = env::var("OPTIMUS_SERIAL_DIR") {
        let slug: String = sc
            .name
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '-' })
            .collect();
        let _ = fs::write(Path::new(&dir).join(format!("{slug}.log")), &serial);
    }
    serial
}

/// Dá boot num cenário e devolve a serial, se ela conferir.
#[allow(
    clippy::too_many_lines,
    reason = "laço único do QEMU: injeções, captura e conferências"
)]
fn boot_scenario(opts: &Options, sc: &Scenario) -> Result<String> {
    let esp = image(opts, sc.cmdline, sc.rounds)?;
    let monitor = root().join("target/qemu-monitor.sock");
    let mut cmd = qemu(opts, &esp)?;
    // O monitor também serve para ver onde as CPUs pararam se o boot
    // travar.
    let _ = fs::remove_file(&monitor);
    cmd.arg("-monitor")
        .arg(format!("unix:{},server=on,wait=off", monitor.display()));
    let stdin = if sc.screen {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    let mut child = cmd
        .stdin(stdin)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("falha ao iniciar o QEMU: {e}"))?;
    let mut screen: Option<Result> = None;
    let mut gpu_shot: Option<Result> = None;
    // O cursor do mouse sobre os dois clientes (T-745).
    let mut cursor_shot: Option<Result> = None;
    // O passo da troca de modos do Cockpit (T-719).
    let mut cockpit_walk = CockpitWalk::new(opts.tela, opts.smp);
    // A conversa com o assistente (T-846).
    let mut conversa_walk = conversa::Walk::default();
    // Os pedidos de senha na Faixa (T-818).
    let mut password_walk = senha_faixa::Walk::default();
    // As confirmações do `policyd` (T-835) e as das ferramentas de arquivos.
    let mut policy_walk = politica::Walk::default();
    let mut memory_walk = memoria::Walk::default();
    let mut files_walk = arquivos::Walk::default();
    // As confirmações das buscas (T-852).
    let mut web_walk = web::Walk::default();
    let mut redigitou = false;
    // Os cinco casos do M8 (T-861) ou os ataques (T-863).
    let mut ponta_walk = ponta::Walk::novo(match opts.bootfs {
        Bootfs::Ataque => &ataque::PASSOS,
        _ => &ponta::PASSOS,
    });
    let mut caos_ia_walk = caos_ia::Walk::default();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let (wall_rtc, reader) = spawn_reader(stdout, tx, monitor.clone());
    let mut raw = Vec::new();
    let start = Instant::now();
    // Última injeção da tecla e do mouse.
    let mut last_key: (Option<Instant>, Option<Instant>) = (None, None);
    let mut console = ConsoleFeed::new(opts);
    let seen_all = |raw: &[u8]| {
        let text = String::from_utf8_lossy(raw);
        sc.markers.iter().all(|m| text.contains(m))
    };
    // `Ok(código)`: o QEMU terminou sozinho; `Err(congelou)`: o xtask o matou,
    // depois de ver todos os marcadores (`true`) ou por tempo (`false`).
    let end: std::result::Result<Option<i32>, bool> = loop {
        raw.extend(rx.try_iter().flatten());
        if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
            break Ok(st.code());
        }
        if sc.screen && screen.is_none() && String::from_utf8_lossy(&raw).contains(PANIC_WAIT) {
            let shot = check_panic_screen(&monitor);
            // Qualquer byte na serial libera o kernel para sair.
            if let Some(stdin) = child.stdin.as_mut() {
                let _ = stdin.write_all(b"\n").and_then(|()| stdin.flush());
            }
            screen = Some(shot);
        }
        console.step(&String::from_utf8_lossy(&raw));
        if let Some(key) = sc.key {
            inject_key(&monitor, key, &raw, &mut last_key);
        }
        match opts.bootfs {
            Bootfs::Default | Bootfs::Drivers => shoot_gpu(&monitor, &raw, &mut gpu_shot),
            Bootfs::Pressure
            | Bootfs::Pages
            | Bootfs::NoPolicy
            | Bootfs::Files
            | Bootfs::FilesPressure
            | Bootfs::FilesChaos
            | Bootfs::Ai
            | Bootfs::Oie
            | Bootfs::BenchAi
            | Bootfs::AiExec
            | Bootfs::Audit => {}
            Bootfs::Display => {
                shoot_display(&monitor, &raw, &DISPLAY_FRAME, &mut gpu_shot);
                type_display(&monitor, &raw, &mut last_key.0);
                shoot_cursor(&monitor, &raw, &mut cursor_shot);
            }
            Bootfs::DisplayCaos => shoot_display(&monitor, &raw, &CAOS_FRAME, &mut gpu_shot),
            Bootfs::Cockpit => cockpit_walk.step(&monitor, &raw, &mut gpu_shot),
            Bootfs::Conversa => conversa_walk.step(&monitor, &raw, &mut gpu_shot),
            Bootfs::Password => password_walk.step(&monitor, &raw, &mut gpu_shot),
            Bootfs::Policy => policy_walk.step(&monitor, &raw, &mut gpu_shot),
            Bootfs::Arquivos => files_walk.step(&monitor, &raw, &mut gpu_shot),
            Bootfs::Web => {
                if opts.kill.is_some() {
                    redigita(&raw, &mut redigitou);
                }
                web_walk.step(&monitor, &raw, &mut gpu_shot);
            }
            Bootfs::Memory => {
                if opts.kill.is_some() {
                    redigita(&raw, &mut redigitou);
                }
                memory_walk.step(&monitor, &raw, &mut gpu_shot);
            }
            Bootfs::Ponta | Bootfs::Ataque => ponta_walk.step(&monitor, &raw, &mut gpu_shot),
            Bootfs::CaosIa => caos_ia_walk.step(&monitor, &raw, &mut gpu_shot),
            Bootfs::Trusted => {
                shoot_trusted(&monitor, &raw, &mut gpu_shot);
                if gpu_shot.is_some() {
                    confirm_trusted(&monitor, &raw, &mut last_key.0);
                }
            }
        }
        // O cockpit redesenha quando o estado muda: só termina depois de uma
        // captura conferida.
        let waits_shot = matches!(
            opts.bootfs,
            Bootfs::Cockpit
                | Bootfs::Conversa
                | Bootfs::Password
                | Bootfs::Arquivos
                | Bootfs::Web
                | Bootfs::Ponta
                | Bootfs::CaosIa
                | Bootfs::Ataque
        );
        let shot_missing = (waits_shot && gpu_shot.is_none())
            || (opts.bootfs == Bootfs::Policy && !opts.devices.is_empty() && gpu_shot.is_none())
            || (opts.bootfs == Bootfs::Display && cursor_shot.is_none());
        let frozen = sc.exit.is_none() && seen_all(&raw) && !shot_missing;
        if frozen || start.elapsed() > sc.timeout {
            if !frozen {
                println!("xtask: tempo esgotado em {}; estado das CPUs:", sc.name);
                println!("{}", monitor_dump(&monitor));
            }
            let _ = child.kill();
            let _ = child.wait();
            break Err(frozen);
        }
        thread::sleep(Duration::from_millis(100));
    };
    let _ = reader.join();
    raw.extend(rx.try_iter().flatten());
    let serial = serial_of(sc, &raw);
    // A falta primeiro: ela costuma ser a causa do marcador que não veio.
    let result = check_dma_faults(&serial)
        .and_then(|()| check_serial(&serial, sc.markers, sc.forbidden))
        .and_then(|()| check_hello(&serial, sc))
        .and_then(|()| {
            let rtc = wall_rtc.lock().ok().and_then(|s| s.clone());
            check_wall_time(&serial, rtc)
        })
        .and_then(|()| match sc.harness {
            Some(Harness::Kernel) => check_ktest(&serial),
            Some(Harness::User) => check_utest(&serial),
            None => Ok(()),
        })
        .and_then(|()| match (sc.screen, screen) {
            (false, _) => Ok(()),
            (true, Some(shot)) => shot,
            (true, None) => Err("a tela de pânico não foi capturada".into()),
        })
        .and_then(|()| gpu_shot.unwrap_or(Ok(())))
        .and_then(|()| cursor_shot.unwrap_or(Ok(())))
        .and_then(|()| match end {
            Ok(code) if code.is_some() && code == sc.exit => Ok(()),
            Ok(code) => Err(format!(
                "QEMU terminou com {code:?}, esperado {:?}",
                sc.exit
            )),
            Err(true) => Ok(()),
            Err(false) => Err("tempo esgotado".into()),
        });
    match result {
        Ok(()) => {
            show_report(&serial, sc.harness);
            println!("xtask: smoke test de boot ok ({})", sc.name);
            Ok(serial)
        }
        Err(e) => Err(format!(
            "smoke test de boot falhou ({}): {e}; serial:\n{serial}",
            sc.name
        )),
    }
}

/// Com `sc.hello`, exige a confirmação do `root` das idas e voltas pedidas
/// e mostra o tempo de cada uma.
fn check_hello(serial: &str, sc: &Scenario) -> Result {
    let Some(rounds) = sc.rounds.filter(|_| sc.hello) else {
        return Ok(());
    };
    let ok = format!("root: hello: {rounds} idas e voltas sem erro");
    if !serial.contains(&ok) {
        return Err(format!("faltou \"{ok}\""));
    }
    if let Some(line) = serial.lines().find(|l| l.contains("ns por ida e volta")) {
        println!("xtask: {}", line.trim().trim_start_matches("info  "));
    }
    Ok(())
}

/// Linha do `virtio-gpu` depois do `RESOURCE_FLUSH` do quadro de cor sólida.
const GPU_DONE: &str = "virtio-gpu: quadro de cor sólida enviado";
/// A cor (R, G, B) que o `virtio-gpu` pinta.
const GPU_RGB: [u8; 3] = [0x20, 0x80, 0xe0];

/// Tira a captura do `virtio-gpu` (uma vez) quando o driver avisa que mandou
/// o quadro.
fn shoot_gpu(monitor: &Path, raw: &[u8], shot: &mut Option<Result>) {
    if shot.is_none() && String::from_utf8_lossy(raw).contains(GPU_DONE) {
        *shot = Some(check_gpu_frame(monitor));
    }
}

/// Captura o scanout do `virtio-gpu-pci` (`id=vgpu`) pelo monitor e confere
/// que o quadro é da cor sólida que o driver mandou (T-416).
fn check_gpu_frame(monitor: &Path) -> Result {
    let shot = root().join("target/vgpu.ppm");
    let mut last = String::from("sem captura");
    for _ in 0..10 {
        let _ = fs::remove_file(&shot);
        monitor_command(monitor, &format!("screendump {} vgpu", shot.display()));
        thread::sleep(Duration::from_millis(300));
        if let Ok(bytes) = fs::read(&shot)
            && let Some((width, height, pixels)) = parse_ppm(&bytes)
        {
            let solid = pixels.chunks(3).filter(|p| **p == GPU_RGB).count();
            last = format!("{width}x{height}: {solid} pixels da cor");
            if solid * 10 >= width * height * 9 {
                println!("xtask: virtio-gpu: quadro {last}");
                return Ok(());
            }
        }
    }
    Err(format!(
        "o quadro do virtio-gpu não é de cor sólida ({last})"
    ))
}

/// Linhas dos dois clientes do `displayd` depois de o quadro deles sair.
const APP_DONE: &str = "surfcli: app composto";
const SHELL_DONE: &str = "surfcli: cockpit composto";

/// As teclas do cenário (T-715): injeta `a` quando os dois clientes ouvem,
/// `b` depois de o foco passar ao app e Super+Esc depois de o app receber;
/// cada uma é reenviada até a linha que a confirma.
fn type_display(monitor: &Path, raw: &[u8], last: &mut Option<Instant>) {
    let text = String::from_utf8_lossy(raw);
    let has = |m: &str| text.contains(m);
    let key = if has("surfcli: app recebeu b") {
        (!has("displayd: sequência de atenção")).then_some("meta_l-esc")
    } else if has("surfcli: foco no app") {
        Some("b")
    } else {
        (has(KEY_READY)
            && has("surfcli: app ouvindo")
            && has("surfcli: cockpit ouvindo")
            && !has("surfcli: cockpit recebeu a"))
        .then_some("a")
    };
    if let Some(key) = key
        && last.is_none_or(|t| t.elapsed() > 4 * KEY_RETRY)
    {
        monitor_command(monitor, &format!("sendkey {key}"));
        *last = Some(Instant::now());
    }
}

/// O quadro esperado dos dois clientes: as linhas que dizem que os quadros
/// saíram e as cores do app, do `shell` e da `overlay`.
struct DisplayFrame {
    done: [&'static str; 2],
    app: [u8; 3],
    shell: [u8; 3],
    overlay: [u8; 3],
}

const DISPLAY_FRAME: DisplayFrame = DisplayFrame {
    done: [APP_DONE, SHELL_DONE],
    app: [0xff, 0, 0],
    shell: [0, 0, 0xff],
    overlay: [0, 0xff, 0],
};

/// Depois da queda os clientes trocam de cor (`surfcli-c`): o último quadro
/// do `displayd` morto, que fica na tela, não passa por este.
const CAOS_FRAME: DisplayFrame = DisplayFrame {
    done: [
        "surfcli: caos: app refeito",
        "surfcli: caos: cockpit refeito",
    ],
    app: [0xff, 0xff, 0],
    shell: [0, 0xff, 0xff],
    overlay: [0xff, 0, 0xff],
};

/// Captura o quadro (uma vez) quando os dois clientes viram os seus quadros.
fn shoot_display(monitor: &Path, raw: &[u8], frame: &DisplayFrame, shot: &mut Option<Result>) {
    let text = String::from_utf8_lossy(raw);
    if shot.is_none() && frame.done.iter().all(|m| text.contains(m)) {
        *shot = Some(check_display_frame(monitor, frame));
    }
}

/// A cor que os dois clientes pintam em `(x, y)`, abaixo da faixa.
fn client_color(frame: &DisplayFrame, x: usize, y: usize) -> [u8; 3] {
    match (x, y) {
        (0..32, 28..44) => frame.app,
        (624.., 472..) => frame.overlay,
        _ => frame.shell,
    }
}

/// Depois da última tecla do cenário, mexe o mouse e confere que só a seta do
/// cursor mudou na tela, inteira (T-745).
fn shoot_cursor(monitor: &Path, raw: &[u8], shot: &mut Option<Result>) {
    if shot.is_none() && String::from_utf8_lossy(raw).contains("displayd: sequência de atenção")
    {
        *shot = Some(check_cursor(monitor));
    }
}

fn check_cursor(monitor: &Path) -> Result {
    use displayd::cursor::{HEIGHT, PIXELS, WIDTH};
    const SCREEN: usize = 640;
    let shot = root().join("target/cursor.ppm");
    let mut last = String::from("sem captura");
    for _ in 0..20 {
        monitor_command(monitor, "mouse_move 10 -5");
        thread::sleep(Duration::from_millis(500));
        let _ = fs::remove_file(&shot);
        monitor_command(monitor, &format!("screendump {} vgpu", shot.display()));
        thread::sleep(Duration::from_millis(300));
        let Ok(bytes) = fs::read(&shot) else { continue };
        let Some((SCREEN, _, pixels)) = parse_ppm(&bytes) else {
            continue;
        };
        let changed: Vec<(usize, usize)> = pixels
            .chunks(3)
            .enumerate()
            .skip(SCREEN * 28)
            .map(|(i, p)| (i % SCREEN, i / SCREEN, p))
            .filter(|&(x, y, p)| *p != client_color(&DISPLAY_FRAME, x, y))
            .map(|(x, y, _)| (x, y))
            .collect();
        // A coluna e a linha da ponta são as menores da seta.
        let (Some(left), Some(top)) = (
            changed.iter().map(|c| c.0).min(),
            changed.iter().map(|c| c.1).min(),
        ) else {
            last = "nenhum pixel mudou".into();
            continue;
        };
        let wrong = (0..HEIGHT as usize)
            .flat_map(|dy| (0..WIDTH as usize).map(move |dx| (dx, dy)))
            .filter(|&(dx, dy)| {
                let [blue, green, red, alpha] = PIXELS[dy * WIDTH as usize + dx];
                let (x, y) = (left + dx, top + dy);
                let under = client_color(&DISPLAY_FRAME, x, y);
                let want = if alpha == 0 {
                    under
                } else {
                    [red, green, blue]
                };
                pixels.chunks(3).nth(y * SCREEN + x) != Some(&want[..])
            })
            .count();
        let outside = changed
            .iter()
            .filter(|&&(x, y)| x >= left + WIDTH as usize || y >= top + HEIGHT as usize)
            .count();
        if wrong + outside == 0 {
            println!("xtask: displayd: cursor do mouse em ({left}, {top})");
            return Ok(());
        }
        last = format!("{wrong} pixels errados na seta e {outside} fora dela");
    }
    Err(format!("o cursor do displayd não confere ({last})"))
}

/// Confere a composição dos dois clientes (T-713): a faixa de 28 linhas sem
/// pixel de cliente, o app sobre o `shell` e a `overlay` no canto inferior
/// direito.
fn check_display_frame(monitor: &Path, frame: &DisplayFrame) -> Result {
    // O modo do `virtio-gpu`.
    const WIDTH: usize = 640;
    const HEIGHT: usize = 480;
    let shot = root().join("target/displayd.ppm");
    let mut last = String::from("sem captura");
    for _ in 0..10 {
        let _ = fs::remove_file(&shot);
        monitor_command(monitor, &format!("screendump {} vgpu", shot.display()));
        thread::sleep(Duration::from_millis(300));
        let Ok(bytes) = fs::read(&shot) else { continue };
        let Some((WIDTH, HEIGHT, pixels)) = parse_ppm(&bytes) else {
            last = "captura que não é de 640x480".into();
            continue;
        };
        let clients = pixels.chunks(3).enumerate().skip(WIDTH * 28);
        let wrong = clients
            .filter(|(i, p)| **p != client_color(frame, i % WIDTH, i / WIDTH))
            .count()
            + wrong_in_strip(pixels, WIDTH, HEIGHT, None)?;
        if wrong == 0 {
            println!("xtask: displayd: dois clientes compostos abaixo da faixa");
            return Ok(());
        }
        last = format!("{wrong} pixels fora do esperado");
    }
    Err(format!("o quadro do displayd não confere ({last})"))
}

/// T-713 e T-715: o `displayd` compõe dois clientes de teste no `virtio-gpu`,
/// entrega a tecla só ao que tem o foco, e um
/// terceiro, sem a capability, nem o endpoint recebe.
fn displayd_composition(opts: &Options) -> Result {
    let plain = Options {
        devices: vec![VGPU],
        bootfs: Bootfs::Display,
        // O `virtio-gpu` e os clientes sobem depois da partida: sem o
        // `drvcli`, nada mais segura o `svcmgr` até o quadro sair.
        window: Some(40_000),
        ..opts.clone()
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "displayd: composição de dois clientes",
        markers: &[
            "surfcli: sem capability: Surface negada",
            "surfcli: recusas do displayd ok",
            APP_DONE,
            SHELL_DONE,
            "surfcli: app só com a tecla dele",
            "surfcli: cockpit sem a tecla do app",
            "displayd: sequência de atenção",
        ],
        forbidden: &[
            "okernel: FALTA",
            "PÂNICO",
            "surfcli: falhou",
            "displayd: falhou",
            "virtio-gpu: falhou",
        ],
        key: None,
        ..VIRTIO_SCENARIO
    };
    boot_scenario(&plain, &sc).map(drop)
}

/// T-886 (ADR 0095): com o RTC no ano 2000, abaixo do piso da imagem, o
/// `timed` não dá a hora e a cadeia sem `pin` falha fechada. O modo `pin`,
/// que não usa o relógio, segue.
fn old_rtc(net: &Options) -> Result {
    let plain = Options {
        rtc: Some("2000-01-01T00:00:00"),
        ..net.clone()
    };
    let sc = Scenario {
        name: "tls: RTC no ano 2000",
        markers: &[
            "timed: RTC antes da imagem: ",
            "netcli: tls: GET ao servidor do host",
            "netcli: tls: sem hora confiável, ClockUnsynced",
        ],
        forbidden: &[
            "okernel: FALTA",
            "PÂNICO",
            "timed: hora do RTC em ",
            "netcli: tls: falhou",
            "netcli: tls: sem serviço",
            "tlsd: falhou",
        ],
        key: None,
        ..VIRTIO_SCENARIO
    };
    boot_scenario(&plain, &sc).map(drop)
}

/// Linhas do pedinte com o pedido aberto e do app que tentou cobrir a faixa.
const ASKED: &str = "pedinte: pedido aberto";
const COVERED: &str = "cobre: tela coberta";
/// O Enter chegou à faixa e a resposta, ao pedinte.
const CONFIRMED: &str = "pedinte: confirmado";
/// O texto do pedido do pedinte de teste.
const ASKED_SUMMARY: &str = include_str!("../../services/surfcli/pedido.txt");

/// Captura o quadro (uma vez) com o pedido aberto e a tela coberta.
fn shoot_trusted(monitor: &Path, raw: &[u8], shot: &mut Option<Result>) {
    let text = String::from_utf8_lossy(raw);
    if shot.is_none() && text.contains(ASKED) && text.contains(COVERED) {
        *shot = Some(check_trusted_frame(monitor));
    }
}

/// Aperta Enter, depois da captura, até o pedinte ler a resposta.
fn confirm_trusted(monitor: &Path, raw: &[u8], last: &mut Option<Instant>) {
    let text = String::from_utf8_lossy(raw);
    if text.contains(KEY_READY)
        && !text.contains(CONFIRMED)
        && last.is_none_or(|t| t.elapsed() > 4 * KEY_RETRY)
    {
        monitor_command(monitor, "sendkey ret");
        *last = Some(Instant::now());
    }
}

/// Confere a Faixa de Confiança pixel a pixel (T-714): a parte dela na captura
/// é a que a própria `displayd::faixa` desenha no host para o mesmo pedido, e
/// o resto é só o vermelho do app, escurecido.
fn check_trusted_frame(monitor: &Path) -> Result {
    const DIMMED: [u8; 3] = [0x5f, 0, 0];
    let shot = root().join("target/faixa.ppm");
    let mut last = String::from("sem captura");
    for _ in 0..10 {
        let _ = fs::remove_file(&shot);
        monitor_command(monitor, &format!("screendump {} vgpu", shot.display()));
        thread::sleep(Duration::from_millis(300));
        let Ok(bytes) = fs::read(&shot) else { continue };
        let Some((width, height, pixels)) = parse_ppm(&bytes) else {
            continue;
        };
        let request = Some(("pedinte", displayd::faixa::Kind::Confirm, ASKED_SUMMARY));
        let strip = expected_strip(width, height, 0, request)?;
        let rest = pixels[strip.len()..].chunks(3);
        let wrong = rest.filter(|p| **p != DIMMED).count()
            + wrong_in_strip(pixels, width, height, request)?;
        if wrong == 0 {
            println!("xtask: displayd: Faixa de Confiança intacta sobre o app em tela cheia");
            return Ok(());
        }
        last = format!("{width}x{height}: {wrong} pixels fora do esperado");
    }
    Err(format!("a Faixa de Confiança não confere ({last})"))
}

/// Quantos pixels da faixa na captura diferem do que o `displayd` desenha, em
/// repouso ou com o pedido `request` (serviço, tipo e resumo). A hora pode ter virado entre o quadro e
/// a conferência.
fn wrong_in_strip(
    pixels: &[u8],
    width: usize,
    height: usize,
    request: Option<(&str, displayd::faixa::Kind, &str)>,
) -> Result<usize> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 60);
    let mut wrong = usize::MAX;
    for minute in [now, now.saturating_sub(1)] {
        let strip = expected_strip(width, height, minute, request)?;
        let pairs = pixels.chunks(3).zip(strip.chunks(3));
        wrong = wrong.min(pairs.filter(|(a, b)| a != b).count());
    }
    Ok(wrong)
}

/// A faixa em RGB, desenhada no host pela mesma `displayd::faixa`.
fn expected_strip(
    width: usize,
    height: usize,
    minute: u64,
    request: Option<(&str, displayd::faixa::Kind, &str)>,
) -> Result<Vec<u8>> {
    use displayd::faixa::Strip;
    let side = |v: usize| u32::try_from(v).map_err(|e| e.to_string());
    let mut strip = Strip::new(side(width)?, side(height)?);
    strip.set_minute(u16::try_from(minute % (24 * 60)).ok());
    if let Some((name, kind, summary)) = request {
        strip
            .request(1, name, kind, summary)
            .map_err(|e| format!("o pedido não cabe em {width}x{height}: {e:?}"))?;
    }
    let mut rgb = Vec::new();
    for y in 0..strip.height() {
        for p in strip.band(y, 1).chunks(4) {
            rgb.extend([p[2], p[1], p[0]]);
        }
    }
    Ok(rgb)
}

/// Os cenários do `displayd` no QEMU.
fn displayd_scenarios(opts: &Options) -> Result {
    displayd_composition(opts)?;
    trusted_strip(opts, VGPU, &TRUSTED_MARKERS)?;
    senha_faixa::scenario(opts)?;
    politica::scenarios(opts)?;
    cockpit_rest(opts).map(drop)?;
    conversa::scenario(opts)?;
    telas::scenarios(opts)
}

/// Linhas da Faixa de Confiança em repouso.
#[allow(clippy::cast_possible_truncation, reason = "a faixa tem poucas linhas")]
const STRIP_ROWS: u16 = displayd::compositor::STRIP_HEIGHT as u16;

/// Começo da linha que o `cockpit` registra depois do primeiro Repouso.
const REST: &str = "cockpit: repouso ";

/// O modo e o retrato do último quadro que o `cockpit` disse ter entregue (só
/// linhas completas).
fn last_frame(raw: &[u8]) -> Option<(&'static str, cockpit::estado::Estado)> {
    use cockpit::modo::Modo;
    let text = String::from_utf8_lossy(raw);
    let (whole, _) = text.rsplit_once('\n')?;
    whole.lines().rev().find_map(|l| {
        let (nome, linha) = l.split_once("cockpit: ")?.1.split_once(' ')?;
        let nome = [
            Modo::Repouso,
            Modo::Conversa,
            Modo::Tarefa,
            Modo::Foco,
            Modo::Alerta,
            Modo::Resgate,
        ]
        .into_iter()
        .map(Modo::nome)
        .find(|&n| n == nome)?;
        Some((nome, cockpit::estado::Estado::ler(linha.trim_end())?))
    })
}

/// A spec que o `hudcli` manda na partida.
const HUD_SPEC: &[u8] = include_bytes!("../../services/hudcli/spec.json");

/// Os dados dos tokens da spec do `hudcli` (T-746).
#[path = "../../services/hudcli/src/dados.rs"]
mod hud_dados;

/// Os tokens que o `cockpit` tem depois de o `hudcli` entregar a spec, com a
/// memória em uso que o `fluxo` disse.
fn hud_fontes(uso: u8) -> Vec<cockpit::fontes::Fonte> {
    let mut buf = vec![0u8; hud_dados::MAX];
    let nomes = hud_dados::INSTANTANEOS.into_iter().chain(["mem"]);
    nomes
        .map(|nome| cockpit::fontes::Fonte {
            spec: "teste".into(),
            nome: nome.into(),
            fluxo: nome == "mem",
            dados: hud_dados::bloco(nome, uso, &mut buf)
                .and_then(|n| ohud::token::decode(&buf[..n]).ok()),
        })
        .collect()
}

/// O que o `statd` disse por último sobre a saúde, que a Cabine mostra nos
/// avisos (T-876).
fn last_health(raw: &[u8]) -> cockpit::fabrica::Saude {
    let text = String::from_utf8_lossy(raw);
    let campo = |l: &str, nome: &str| -> Option<u32> {
        l.split_whitespace()
            .find_map(|c| c.strip_prefix(nome)?.parse().ok())
    };
    text.lines()
        .rev()
        .find_map(|l| {
            let l = l.split_once("statd: cpu=")?.1;
            Some(cockpit::fabrica::Saude {
                faltas_dma: campo(l, "f=")?,
                reiniciados: campo(l, "re=")?,
            })
        })
        .unwrap_or_default()
}

/// A memória em uso na última resposta do `fluxo` do `hudcli`.
fn last_feed(raw: &[u8]) -> Option<u8> {
    String::from_utf8_lossy(raw)
        .lines()
        .rev()
        .find_map(|l| l.split_once("hudcli: fluxo mem=")?.1.trim().parse().ok())
}

/// Os passos da troca de modos (T-719): as teclas do `sendkey` e os códigos
/// que o `cockpit` recebe por elas. O primeiro é a Tarefa que a spec do
/// `hudcli` abre. `("clique", n)` leva o mouse à linha do item `n` do
/// formulário e clica.
const COCKPIT_STEPS: &[&[(&str, u16)]] = &[
    &[],
    &[("esc", 0x01)],
    &[("o", 0x18), ("i", 0x17), ("ret", 0x1c)],
    &[("f3", 0x3d)],
    // O formulário da spec (T-748): digita no primeiro campo, marca o
    // segundo e envia.
    &[
        ("o", 0x18),
        ("i", 0x17),
        ("tab", 0x0f),
        ("spc", 0x39),
        ("ret", 0x1c),
    ],
    // A spec passa da tela (T-847): volta ao começo, vai ao fim e clica no
    // primeiro campo.
    &[("pgup", 0x149), ("pgup", 0x149)],
    &[("pgdn", 0x151), ("pgdn", 0x151)],
    &[("clique", 0)],
    &[("f4", 0x3e)],
    &[("f4", 0x3e)],
    &[("f5", 0x3f)],
    &[("f6", 0x40)],
    &[("esc", 0x01)],
];

/// Nas telas maiores, a Cabine (T-877): volta ao Repouso, clica na sugestão
/// da IA (só o campo muda, nada é enviado), volta, abre a spec, fixa-a com F8
/// e a vê no Repouso.
const CABINE_STEPS: &[&[(&str, u16)]] = &[
    &[],
    &[("esc", 0x01)],
    &[("sugestao", 0)],
    &[("esc", 0x01)],
    &[("f3", 0x3d)],
    &[("f8", 0x42)],
    &[("esc", 0x01)],
];

/// Onde a troca de modos está; `model` é o mesmo `Cockpit` do convidado,
/// alimentado com as mesmas teclas, e diz o quadro esperado.
struct CockpitWalk {
    /// O tamanho da tela: em 640x480 os passos são [`COCKPIT_STEPS`]; nas
    /// outras, [`CABINE_STEPS`].
    screen: (u16, u16),
    /// Máquina de um núcleo só: nada se mexe no Repouso.
    lite: bool,
    step: usize,
    model: cockpit::modo::Cockpit,
    /// Onde o mouse está, na tela, depois do primeiro clique.
    pointer: Option<(i32, i32)>,
}

impl CockpitWalk {
    fn new(screen: (u16, u16), smp: u32) -> Self {
        Self {
            screen,
            lite: smp <= 1,
            step: 0,
            model: cockpit::modo::Cockpit::default(),
            pointer: None,
        }
    }

    /// Captura o quadro do passo até conferir (o estado pode mudar entre a
    /// linha do registro e a captura, e aí a volta seguinte usa a linha
    /// nova) e digita as teclas do passo seguinte.
    fn step(&mut self, monitor: &Path, raw: &[u8], shot: &mut Option<Result>) {
        if shot.is_some() {
            return;
        }
        let Some((nome, state)) = last_frame(raw) else {
            return;
        };
        if self.step == 0 && self.model.specs.is_empty() {
            match ohud::validate(HUD_SPEC) {
                Ok(spec) => self.model.mostrar(spec),
                Err(e) => *shot = Some(Err(format!("spec de teste inválida: {e:?}"))),
            }
            self.model.sugerir(hud_dados::SUGESTAO);
        }
        if nome != self.model.modo.nome() {
            return;
        }
        let Some(uso) = last_feed(raw) else {
            return;
        };
        self.model.fontes = hud_fontes(uso);
        self.model.saude = last_health(raw);
        if let Err(e) = check_cockpit_frame(monitor, self.screen, &self.model, &state, self.pointer)
        {
            println!("xtask: cockpit: {e}");
            return;
        }
        if let Err(e) = self.settle(&state) {
            *shot = Some(Err(e));
            return;
        }
        println!("xtask: cockpit: {nome} conferido ({})", state.linha());
        self.step += 1;
        let steps = if self.screen == (640, 480) {
            COCKPIT_STEPS
        } else {
            CABINE_STEPS
        };
        let Some(keys) = steps.get(self.step) else {
            *shot = Some(self.check_motion(monitor, &state));
            return;
        };
        for &(key, code) in *keys {
            if key == "clique" || key == "sugestao" {
                let item = (key == "clique").then_some(usize::from(code));
                if let Err(e) = self.click(monitor, item, &state) {
                    *shot = Some(Err(e));
                    return;
                }
            } else {
                monitor_command(monitor, &format!("sendkey {key}"));
                self.model.tecla(code, true);
                self.model.tecla(code, false);
                // O disco do cenário não tem modelo, e o `ai-exec` diz isso
                // (T-846).
                if self.model.conversa.tirar_envio().is_some() {
                    conversa::responde(
                        &mut self.model,
                        conversa::SEM_MODELO,
                        oai::anel::Motivo::Falha,
                        oai::anel::Forma::Texto,
                    );
                }
            }
            // O convidado desenha entre uma entrada e outra; o modelo também.
            if let Err(e) = self.settle(&state) {
                *shot = Some(Err(e));
                return;
            }
            thread::sleep(Duration::from_millis(200));
        }
    }

    /// T-878 (ADR 0091, item 3): no Repouso a esfera gira fora do Lite e fica
    /// parada nele. Compara só o disco dentro da área que se mexe, onde não há
    /// anel de estado nem texto.
    fn check_motion(&mut self, monitor: &Path, state: &cockpit::estado::Estado) -> Result {
        let map = self.settle(state)?;
        let area = map.movel.ok_or("cockpit: o Repouso não tem o que mexer")?;
        let (cx, cy) = (
            i32::midpoint(area.x0, area.x1),
            i32::midpoint(area.y0, area.y1) + i32::from(STRIP_ROWS),
        );
        let raio = (area.x1 - area.x0) / 2 - 2;
        let disco = |nome: &str| -> Result<Vec<u8>> {
            let shot = root().join(format!("target/{nome}.ppm"));
            let _ = fs::remove_file(&shot);
            monitor_command(monitor, &format!("screendump {} vgpu", shot.display()));
            thread::sleep(Duration::from_millis(500));
            let bytes = fs::read(&shot).map_err(|e| format!("cockpit: sem captura: {e}"))?;
            let (w, _, pixels) = parse_ppm(&bytes).ok_or("cockpit: captura inválida")?;
            let dentro = |(i, _): &(usize, &[u8])| {
                let x = i32::try_from(i % w).unwrap_or(0) - cx;
                let y = i32::try_from(i / w).unwrap_or(0) - cy;
                x * x + y * y <= raio * raio
            };
            let pixels = pixels.chunks(3).enumerate().filter(dentro);
            Ok(pixels.flat_map(|(_, p)| p.to_vec()).collect())
        };
        let antes = disco("cockpit-antes")?;
        thread::sleep(Duration::from_millis(1_500));
        let mexeu = antes != disco("cockpit-depois")?;
        match (mexeu, self.lite) {
            (true, false) => println!("xtask: cockpit: a esfera gira"),
            (false, true) => println!("xtask: cockpit: Lite com a esfera parada"),
            (true, true) => return Err("cockpit: a esfera se mexeu no Lite".into()),
            (false, false) => return Err("cockpit: a esfera não girou".into()),
        }
        Ok(())
    }

    /// Desenha o modelo e guarda a rolagem, como o `cockpit` a cada quadro.
    fn settle(&mut self, state: &cockpit::estado::Estado) -> Result<cockpit::rolagem::Mapa> {
        let (width, height) = self.screen;
        let mut screen = host_screen(width, height - STRIP_ROWS)?;
        screen
            .desenhar_modo(&self.model, state)
            .ok_or("cockpit: não desenhou no host")?;
        self.model.assentar(&screen.mapa);
        Ok(screen.mapa)
    }

    /// Leva o mouse ao meio da linha do item `item` (ou, sem ele, do botão da
    /// sugestão da IA) e clica.
    fn click(
        &mut self,
        monitor: &Path,
        item: Option<usize>,
        state: &cockpit::estado::Estado,
    ) -> Result {
        use cockpit::atalhos::Acao;
        let map = self.settle(state)?;
        let linha = |i: usize| map.alvos.iter().find(|a| a.1 == i).map(|a| a.0);
        let sugestao = |b: &&(_, Acao)| matches!(b.1, Acao::Preencher(_));
        let r = match item {
            Some(i) => linha(i),
            None => map.botoes.iter().find(sugestao).map(|b| b.0),
        }
        .ok_or("cockpit: falta na tela onde clicar")?;
        let (x, y) = (i32::midpoint(r.x0, r.x1), i32::midpoint(r.y0, r.y1));
        // O `displayd` parte o ponteiro do meio da tela.
        let middle = (i32::from(self.screen.0 / 2), i32::from(self.screen.1 / 2));
        let (mut px, mut py) = self.pointer.unwrap_or(middle);
        let top = i32::from(STRIP_ROWS);
        while (px, py) != (x, y + top) {
            let (dx, dy) = ((x - px).clamp(-100, 100), (y + top - py).clamp(-100, 100));
            monitor_command(monitor, &format!("mouse_move {dx} {dy}"));
            (px, py) = (px + dx, py + dy);
            thread::sleep(Duration::from_millis(200));
        }
        self.pointer = Some((px, py));
        let (x, y) = (
            u16::try_from(x).map_err(|e| e.to_string())?,
            u16::try_from(y).map_err(|e| e.to_string())?,
        );
        for buttons in [1, 0] {
            monitor_command(monitor, &format!("mouse_button {buttons}"));
            self.model.ponteiro(x, y, buttons, &map);
            thread::sleep(Duration::from_millis(200));
        }
        Ok(())
    }
}

fn host_screen(w: u16, h: u16) -> Result<cockpit::repouso::Tela> {
    cockpit::repouso::Tela::new(w, h, holo::Scale::default())
        .ok_or_else(|| "cockpit: sem tela no host".into())
}

/// Confere o quadro pixel a pixel (T-718, T-719): abaixo da faixa, o que o
/// `cockpit` desenha no host para o mesmo modo e retrato.
fn check_cockpit_frame(
    monitor: &Path,
    size: (u16, u16),
    model: &cockpit::modo::Cockpit,
    state: &cockpit::estado::Estado,
    pointer: Option<(i32, i32)>,
) -> Result {
    // Com a IA ativa a área que se mexe é maior (T-878).
    let mut model = model.clone();
    model.atualizar_atividade();
    let model = &model;
    let strip = usize::from(STRIP_ROWS);
    let (width, height) = (usize::from(size.0), usize::from(size.1));
    let rows = height - strip;
    let mut screen = host_screen(size.0, size.1 - STRIP_ROWS)?;
    let mut frame = screen
        .desenhar_modo(model, state)
        .ok_or("cockpit: não desenhou no host")?
        .to_vec();
    let grafico = screen.mapa.grafico;
    // O que se mexe depende do instante da captura: quem o confere é o
    // [`check_motion`] (T-878).
    let animada = screen.mapa.movel;
    if model.modo == cockpit::modo::Modo::Foco {
        let (long, h, short) = cockpit::modos::MINI;
        let w = if model.recolhido { short } else { long };
        let mut screen = host_screen(w, h)?;
        let mini = screen
            .mini(state, model.recolhido)
            .ok_or("cockpit: não desenhou o mini-HUD no host")?;
        let (w, h) = (usize::from(w), usize::from(h));
        for (y, line) in mini.chunks(w).enumerate() {
            let at = (rows - h + y) * width + width - w;
            frame[at..at + w].copy_from_slice(line);
        }
    }
    // O cursor do `displayd` fica por cima de tudo (T-745).
    if let Some((px, py)) = pointer {
        use displayd::cursor::{PIXELS, WIDTH};
        for (i, p) in PIXELS.iter().enumerate() {
            let i = i32::try_from(i).map_err(|e| e.to_string())?;
            let arrow = i32::try_from(WIDTH).map_err(|e| e.to_string())?;
            let top = i32::from(STRIP_ROWS);
            let (x, y) = (px + i % arrow, py + i / arrow - top);
            if p[3] != 0
                && let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y))
                && x < width
                && y < rows
            {
                frame[y * width + x] = u32::from_le_bytes(*p);
            }
        }
    }
    let expected: Vec<u8> = frame
        .iter()
        .flat_map(|p| {
            let [b, g, r, _] = p.to_le_bytes();
            [r, g, b]
        })
        .collect();
    // O gráfico de fábrica depende de quando cada leitura chegou: fica fora
    // da comparação (T-876).
    let ignorado = |i: usize| {
        let (Ok(x), Ok(y)) = (i32::try_from(i % width), i32::try_from(i / width)) else {
            return false;
        };
        [grafico, animada]
            .into_iter()
            .flatten()
            .any(|r| (r.x0..r.x1).contains(&x) && (r.y0..r.y1).contains(&y))
    };
    let shot = root().join("target/cockpit.ppm");
    let mut last = String::from("sem captura");
    for _ in 0..2 {
        let _ = fs::remove_file(&shot);
        monitor_command(monitor, &format!("screendump {} vgpu", shot.display()));
        thread::sleep(Duration::from_millis(300));
        let Ok(bytes) = fs::read(&shot) else { continue };
        let Some((w, h, pixels)) = parse_ppm(&bytes).filter(|&(w, h, _)| (w, h) == (width, height))
        else {
            last = format!("captura que não é de {width}x{height}");
            continue;
        };
        let pairs = pixels[w * strip * 3..].chunks(3).zip(expected.chunks(3));
        let wrong = pairs
            .enumerate()
            .filter(|&(i, (a, b))| a != b && !ignorado(i))
            .count()
            + wrong_in_strip(pixels, w, h, None)?;
        if wrong == 0 {
            return Ok(());
        }
        last = format!("{wrong} pixels fora do esperado em {}", model.modo.nome());
    }
    Err(format!("o quadro do cockpit não confere ({last})"))
}

/// T-718 e T-719: o `cockpit` mostra o Repouso no `virtio-gpu` e troca de
/// modo pelo teclado, sem rede.
fn cockpit_rest(opts: &Options) -> Result<String> {
    let plain = Options {
        devices: vec![VGPU],
        bootfs: Bootfs::Cockpit,
        window: Some(90_000),
        ..opts.clone()
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "cockpit: modos",
        markers: &[
            "cockpit: boot",
            // T-819: o retrato veio do `statd`, não da reserva local.
            "cockpit: estado do statd",
            "cockpit: spec recusada",
            "hudcli: spec entregue",
            REST,
            "cockpit: resgate ",
        ],
        forbidden: &[
            "okernel: FALTA",
            "PÂNICO",
            "cockpit: falhou",
            "hudcli: falhou",
            "displayd: falhou",
            "virtio-gpu: falhou",
        ],
        key: None,
        ..VIRTIO_SCENARIO
    };
    boot_scenario(&plain, &sc)
}

const TRUSTED_MARKERS: [&str; 4] = [
    "cobre: sem capability: Trusted negada",
    COVERED,
    ASKED,
    CONFIRMED,
];

/// T-714: um pedinte abre uma confirmação enquanto um app cobre a tela toda; o
/// app não recebe o contrato da faixa nem chega aos pixels dela, e o Enter
/// dado depois da captura confirma o pedido.
fn trusted_strip(opts: &Options, device: &'static str, markers: &'static [&'static str]) -> Result {
    let plain = Options {
        devices: vec![device],
        bootfs: Bootfs::Trusted,
        window: Some(40_000),
        ..opts.clone()
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "displayd: Faixa de Confiança",
        markers,
        forbidden: &[
            "okernel: FALTA",
            "PÂNICO",
            "cobre: falhou",
            "pedinte: falhou",
            "displayd: falhou",
            "virtio-gpu: falhou",
        ],
        key: None,
        ..VIRTIO_SCENARIO
    };
    boot_scenario(&plain, &sc).map(drop)
}

/// T-749: o `memd` solta o cache de um cliente quando o kernel avisa que a
/// memória está acabando. A máquina leva pouca memória para o lastro do
/// `memcli` (até 52 MiB) bastar. No fim o `memcli` sai com uma região
/// registrada, que o `memd` solta em até 1 s (T-855).
fn memory_pressure(opts: &Options) -> Result {
    let plain = Options {
        bootfs: Bootfs::Pressure,
        mem: "80M".into(),
        window: Some(30_000),
        ..opts.clone()
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "memd: despejo sob pressão",
        markers: &[
            "memd: pressão Low: soltando páginas de cache",
            // T-813: `kernel:stats` chega pelo manifesto.
            "memcli: contadores ok",
            "memcli: despejo sob pressão ok",
            // T-921: o supervisor registra a falta que o `memd` negou.
            "svcmgr: memd negou uma falta de memcli",
            "1 região(ões) solta(s)",
            "memd: encerrado",
            "okernel: root terminou",
        ],
        forbidden: &["okernel: FALTA", "PÂNICO", "memcli: falhou"],
        rounds: None,
        hello: false,
        key: None,
        ..SCENARIOS[0]
    };
    check_orphan_release(&boot_scenario(&plain, &sc)?)
}

/// Prazo para o `memd` soltar as regiões de um cliente morto (T-855).
const ORPHAN_DEADLINE_NS: u64 = 1_000_000_000;

/// Do `t=` que o `memcli` imprime antes de sair ao `t=` da soltura no
/// `memd`, os dois no relógio do sistema.
fn check_orphan_release(serial: &str) -> Result {
    let stamp = |mark: &str| {
        serial
            .lines()
            .find(|l| l.contains(mark))
            .and_then(|l| l.split_once("(t="))
            .and_then(|(_, t)| t.split_once(')'))
            .and_then(|(t, _)| t.parse::<u64>().ok())
            .ok_or_else(|| format!("sem o t= de \"{mark}\""))
    };
    let exit = stamp("memcli: saindo com uma região registrada")?;
    let released = stamp("região(ões) solta(s)")?;
    let took = released.saturating_sub(exit);
    if took > ORPHAN_DEADLINE_NS {
        return Err(format!("o memd levou {took} ns para soltar a região"));
    }
    println!(
        "xtask: região de cliente morto solta em {} ms",
        took / 1_000_000
    );
    Ok(())
}

/// Teto da pior volta de `Chat@1.perguntar` em KVM (T-842; ADR 0081, item 4).
const ROUTER_LIMIT_US: u64 = 20_000;

/// T-829 e T-843: os clientes de teste usam `Infer@1` e `Planner@1` contra o
/// dublê do `oie`. T-842: o `ai-router` entrega os pedidos do `cockpit` ao
/// dublê do `ai-exec`, nega outro nome e responde dentro do prazo. T-844: um
/// cliente usa `Leitor@1` do `ai-reader`, que lê com o mesmo dublê.
fn ai(opts: &Options) -> Result {
    let plain = Options {
        bootfs: Bootfs::Ai,
        window: Some(30_000),
        ..opts.clone()
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "IA: Infer@1 no dublê e Chat@1 no ai-router",
        markers: &[
            "oie-teste: Infer@1 ok",
            "planner-teste: Planner@1 ok",
            "chat-teste: Chat@1 ok",
            "chat-teste: negado",
            "ai-reader: capabilities: cota, log e Infer@1",
            "reader-teste: Leitor@1 ok",
            "memd: encerrado",
            "okernel: root terminou",
        ],
        forbidden: &[
            "okernel: FALTA",
            "PÂNICO",
            "oie-teste: falhou",
            "planner-teste: falhou",
            "chat-teste: falhou",
            "reader-teste: falhou",
            "ai-reader: capability a mais",
        ],
        rounds: None,
        hello: false,
        key: None,
        ..SCENARIOS[0]
    };
    check_router_time(&boot_scenario(&plain, &sc)?)
}

fn check_router_time(serial: &str) -> Result {
    let us: u64 = serial
        .lines()
        .find_map(|l| l.split_once("chat-teste: pior volta "))
        .and_then(|(_, r)| r.split_whitespace().next()?.parse().ok())
        .ok_or("faltou o tempo do chat-teste na serial")?;
    // Sob TCG o tempo não diz nada sobre a máquina: só se mostra.
    let kvm = kvm_usable();
    println!(
        "xtask: ai-router, pior volta {us} us ({})",
        if kvm { "KVM" } else { "TCG" }
    );
    if kvm && us >= ROUTER_LIMIT_US {
        return Err(format!(
            "o ai-router levou {us} us (teto {ROUTER_LIMIT_US})"
        ));
    }
    Ok(())
}

/// T-827: o cliente usa o `oie` de verdade com o modelo sintético do disco, o
/// `svcmgr` mata o `oie` e o cliente refaz tudo, sem o `modeld` recarregar.
fn oie_real(opts: &Options) -> Result {
    let plain = Options {
        bootfs: Bootfs::Oie,
        devices: vec!["virtio-blk-pci,drive=vd0,disable-legacy=on"],
        window: Some(60_000),
        kill: Some("oie 30000".into()),
        ..opts.clone()
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "IA: Infer@1 no oie",
        markers: &[
            "oie-cliente: volta 1 ok",
            "oie-cliente: Embed@1 ok",
            "svcmgr: mata: oie voltou",
            "oie-cliente: volta 2 ok",
        ],
        forbidden: &[
            "okernel: FALTA",
            "PÂNICO",
            "oie-cliente: falhou",
            "svcmgr: mata: oie não voltou",
        ],
        rounds: None,
        hello: false,
        key: None,
        exit: None,
        timeout: Duration::from_secs(90),
        ..SCENARIOS[0]
    };
    let serial = boot_scenario(&plain, &sc)?;
    for modelo in ["sintetico", "sintetico-embed"] {
        let cargas = serial
            .matches(&format!("modeld: {modelo} carregado"))
            .count();
        if cargas != 1 {
            return Err(format!("o modeld carregou {modelo} {cargas} vezes"));
        }
    }
    println!("xtask: o oie voltou sem o modeld recarregar os pesos");
    Ok(())
}

/// T-741: o `svcmgr` mata o `displayd` com os dois clientes compostos; os
/// dois veem `PeerClosed`, voltam ao `displayd` novo, refazem as superfícies
/// e o quadro novo confere. `OPTIMUS_CAOS_DISPLAY_MS` fixa o instante da
/// queda.
fn caos_display(opts: &Options) -> Result {
    let delay: u64 = env::var("OPTIMUS_CAOS_DISPLAY_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10_000);
    let plain = Options {
        devices: vec![VGPU],
        bootfs: Bootfs::DisplayCaos,
        window: Some(20_000),
        kill: Some(format!("displayd {delay}")),
        ..opts.clone()
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "queda do displayd com dois clientes",
        markers: &[
            "surfcli: caos: app no ar",
            "surfcli: caos: cockpit no ar",
            "svcmgr: mata: displayd voltou",
            "surfcli: caos: queda vista",
            "surfcli: caos: app refeito",
            "surfcli: caos: cockpit refeito",
        ],
        forbidden: &[
            "okernel: FALTA",
            "PÂNICO",
            "surfcli: falhou",
            "displayd: falhou",
            "virtio-gpu: falhou",
            "svcmgr: mata: displayd não voltou",
            "svcmgr: mata: displayd não está vivo",
        ],
        key: None,
        ..VIRTIO_SCENARIO
    };
    boot_scenario(&plain, &sc).map(drop)
}

/// Pede ao monitor do QEMU uma captura da tela e confere a tela de pânico:
/// a maior parte no vermelho do fundo e algum texto branco.
fn check_panic_screen(monitor: &Path) -> Result {
    let shot = root().join("target/panic-screen.ppm");
    let _ = fs::remove_file(&shot);
    let mut sock = UnixStream::connect(monitor).map_err(|e| format!("monitor do QEMU: {e}"))?;
    writeln!(sock, "screendump {}", shot.display()).map_err(|e| e.to_string())?;
    let start = Instant::now();
    loop {
        if let Ok(bytes) = fs::read(&shot)
            && let Some((width, height, pixels)) = parse_ppm(&bytes)
        {
            let count = |rgb: [u8; 3]| pixels.chunks(3).filter(|p| *p == rgb).count();
            let (red, white) = (count(PANIC_RGB), count([0xff; 3]));
            println!(
                "xtask: tela de pânico {width}x{height}: {red} pixels de fundo, {white} de texto"
            );
            return if red * 2 > width * height && white > 500 {
                Ok(())
            } else {
                Err("a captura não mostra a tela de pânico".into())
            };
        }
        if start.elapsed() > Duration::from_secs(5) {
            return Err("o QEMU não gravou a captura da tela".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Registradores de todas as CPUs e o APIC local da primeira, pelo monitor
/// do QEMU: onde um boot travado parou.
/// Injeta `key` pelo monitor quando o `i8042d` está pronto, e de novo a
/// cada [`KEY_RETRY`] enquanto o `inputd` não mostrar a tecla (ela pode
/// chegar antes de o driver ligar a IRQ).
fn inject_key(
    monitor: &Path,
    key: &str,
    raw: &[u8],
    (last, last_mouse): &mut (Option<Instant>, Option<Instant>),
) {
    let text = String::from_utf8_lossy(raw);
    // Com um `virtio-keyboard-pci` (1af4:1052) o QEMU entrega a tecla a ele
    // e não ao PS/2: espera a fila de eventos do driver e a tecla dele.
    let (ready, seen) = if text.contains("1af4:1052 ") {
        (
            "virtio-input: fila de eventos pronta",
            "virtio-input: tecla ",
        )
    } else {
        (KEY_READY, KEY_SEEN)
    };
    if text.contains(ready) && !text.contains(seen) && last.is_none_or(|t| t.elapsed() > KEY_RETRY)
    {
        monitor_command(monitor, &format!("sendkey {key}"));
        *last = Some(Instant::now());
    }
    // Movimento do mouse PS/2 (T-516), com o mesmo reenvio, depois da tecla
    // para não atrasá-la.
    if text.contains(MOUSE_READY)
        && !text.contains(MOUSE_SEEN)
        && last_mouse.is_none_or(|t| t.elapsed() > KEY_RETRY)
    {
        monitor_command(monitor, "mouse_move 10 -5");
        *last_mouse = Some(Instant::now());
    }
}

/// Manda um comando ao monitor do QEMU, sem esperar resposta.
fn monitor_command(monitor: &Path, command: &str) {
    if let Ok(mut sock) = UnixStream::connect(monitor) {
        let _ = writeln!(sock, "{command}");
        let _ = sock.flush();
        // O QEMU executa o comando depois do banner e ecoa a linha; fechar
        // antes disso perde o comando.
        let _ = sock.set_read_timeout(Some(Duration::from_millis(100)));
        let (mut seen, mut chunk) = (Vec::new(), [0u8; 4096]);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(1) {
            if let Ok(n @ 1..) = sock.read(&mut chunk) {
                seen.extend_from_slice(&chunk[..n]);
            } else if seen.windows(command.len()).any(|w| w == command.as_bytes()) {
                break;
            }
        }
    }
}

fn monitor_dump(monitor: &Path) -> String {
    let run = || -> std::io::Result<String> {
        let mut sock = UnixStream::connect(monitor)?;
        sock.set_read_timeout(Some(Duration::from_millis(500)))?;
        writeln!(sock, "info registers -a")?;
        writeln!(sock, "info lapic")?;
        let (mut out, mut chunk) = (Vec::new(), [0u8; 4096]);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            match sock.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&chunk[..n]),
                Err(_) if !out.is_empty() => break,
                Err(_) => {}
            }
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    };
    run().unwrap_or_else(|e| format!("monitor do QEMU: {e}"))
}

/// Imagem PPM binária (P6, 8 bits) completa: largura, altura e pixels RGB.
fn parse_ppm(bytes: &[u8]) -> Option<(usize, usize, &[u8])> {
    let mut fields = Vec::new();
    let mut at = 0;
    while fields.len() < 4 {
        while bytes.get(at)?.is_ascii_whitespace() {
            at += 1;
        }
        let start = at;
        while !bytes.get(at)?.is_ascii_whitespace() {
            at += 1;
        }
        fields.push(std::str::from_utf8(&bytes[start..at]).ok()?);
    }
    let [magic, width, height, max] = fields[..] else {
        return None;
    };
    let (width, height): (usize, usize) = (width.parse().ok()?, height.parse().ok()?);
    let pixels = bytes.get(at + 1..)?;
    (magic == "P6" && max == "255" && pixels.len() == width * height * 3)
        .then_some((width, height, pixels))
}

/// Mostra as linhas do relatório do harness.
fn show_report(serial: &str, harness: Option<Harness>) {
    let prefix = match harness {
        Some(Harness::Kernel) => "ktest: ",
        Some(Harness::User) => "utest: ",
        None => return,
    };
    for line in serial.lines().filter_map(|l| l.split_once(prefix)) {
        println!("  {}", line.1.trim_end());
    }
}

/// Confere o relatório do harness de kernel (`ktest`).
fn check_ktest(serial: &str) -> Result {
    check_report(serial, "ktest", (KTEST_START, KTEST_END))
}

/// Confere o relatório do harness de usuário (`utest`, T-332).
fn check_utest(serial: &str) -> Result {
    check_report(serial, "utest", (UTEST_START, UTEST_END))
}

/// Confere o relatório de um harness (`ktest` ou `utest`): ao menos um
/// teste, todos anunciados rodaram e passaram.
fn check_report(serial: &str, harness: &str, (start, end): (&str, &str)) -> Result {
    let after = |prefix: &str| {
        serial
            .lines()
            .find_map(|l| l.split_once(prefix).map(|(_, rest)| rest.trim_end()))
    };
    let number =
        |text: Option<&str>| -> Option<usize> { text?.split_whitespace().next()?.parse().ok() };
    let announced = number(after(start)).ok_or(format!("sem a linha de início do {harness}"))?;
    let end = after(end).ok_or(format!("sem a linha de fim do {harness}"))?;
    let passed = number(Some(end)).ok_or(format!("linha de fim do {harness} ilegível"))?;
    let ok_prefix = format!("{harness}: ok ");
    let ok_lines = serial.lines().filter(|l| l.contains(&ok_prefix)).count();
    if announced == 0 {
        return Err(format!("nenhum teste do {harness} registrado"));
    }
    if !end.ends_with(", 0 falharam") {
        return Err(format!("testes do {harness} falharam: {end}"));
    }
    if passed != announced || ok_lines != announced {
        return Err(format!(
            "{announced} testes anunciados, {passed} contados e {ok_lines} linhas ok"
        ));
    }
    Ok(())
}

/// Exige `markers`, recusa `forbidden` e exige ao menos um segmento do
/// kernel e nenhum segmento W+X.
fn check_serial(serial: &str, markers: &[&str], forbidden: &[&str]) -> Result {
    if let Some(missing) = markers.iter().find(|m| !serial.contains(*m)) {
        return Err(format!("faltou \"{missing}\""));
    }
    if let Some(bad) = forbidden.iter().find(|m| serial.contains(*m)) {
        return Err(format!("não devia aparecer \"{bad}\""));
    }
    let mut segments = 0;
    for line in serial.lines().filter(|l| l.contains(SEGMENT_PREFIX)) {
        let perms = line.split_whitespace().last().unwrap_or_default();
        if perms.contains('W') && perms.contains('X') {
            return Err(format!("segmento W+X: {}", line.trim()));
        }
        segments += 1;
    }
    if segments == 0 {
        return Err("nenhum segmento do kernel carregado".into());
    }
    Ok(())
}

/// Só o [`EDU`] pode causar falta de DMA: os testes a provocam nele de
/// propósito. De qualquer outro dispositivo é defeito (T-754).
fn check_dma_faults(serial: &str) -> Result {
    let stray = serial
        .lines()
        .filter_map(|l| l.split_once(DMA_FAULT))
        .find(|(_, dev)| dev.split_whitespace().next() != Some(EDU_BDF));
    match stray {
        Some((_, dev)) => Err(format!("falta de DMA fora do edu: dev={}", dev.trim())),
        None => Ok(()),
    }
}

/// `cargo xtask test iommu`: os aceites do kernel e do `devmgr` com VT-d e
/// com AMD-Vi (T-403, T-404, T-422, T-510, T-511), o `devmgr` morto à
/// força (T-856) e o `virtio-rng` com AMD-Vi (T-754).
fn iommu(opts: &Options) -> Result {
    let vtd = Options {
        devices: vec!["intel-iommu", EDU],
        ..opts.clone()
    };
    smoke(&vtd, &[IOMMU_SCENARIO, DRIVER_SCENARIO])?;
    let killed = Options {
        kill: Some(DEVMGR_KILL.into()),
        ..vtd.clone()
    };
    smoke(&killed, &[DEVMGR_KILLED_SCENARIO])?;
    let amd = Options {
        devices: vec!["amd-iommu", EDU],
        ..opts.clone()
    };
    smoke(&amd, &[AMD_IOMMU_SCENARIO, AMD_DRIVER_SCENARIO])?;
    let amd_rng = Options {
        devices: vec![
            "amd-iommu",
            "virtio-rng-pci,disable-legacy=on,iommu_platform=on",
        ],
        ..opts.clone()
    };
    smoke(&amd_rng, &[AMD_RNG_SCENARIO])
}

/// Conjunto do armazenamento (T-531): formato, GPT e `OptFS` (commit, árvore,
/// arquivos, snapshots, 200 quedas de energia). Os cenários em QEMU do
/// `storaged` entram aqui quando ele existir. O `unit`/`all` já roda os
/// mesmos testes; este atalho é para o ciclo de desenvolvimento e o CI.
fn storage() -> Result {
    status(cargo().args([
        "test",
        "--package",
        "optfs-format",
        "--package",
        "ogpt",
        "--package",
        "optfs",
        "--package",
        "obcache",
    ]))
}

/// `Sha256` do `optfs` no host.
struct HostSha;

impl optfs_format::Sha256 for HostSha {
    fn sha256(&self, data: &[u8]) -> [u8; 32] {
        optcrypt::sha256::hash(data)
    }
}

/// A partição `crash` do disco de teste na memória, como `BlockIo`.
struct DiskImage {
    bytes: Vec<u8>,
}

impl optfs::BlockIo for DiskImage {
    fn blocks(&self) -> u64 {
        (self.bytes.len() / 4096) as u64
    }

    fn read(
        &mut self,
        block: u64,
        buf: &mut [u8; 4096],
    ) -> std::result::Result<(), optfs::IoError> {
        let at = usize::try_from(block).map_err(|_| optfs::IoError::Io)? * 4096;
        buf.copy_from_slice(self.bytes.get(at..at + 4096).ok_or(optfs::IoError::Io)?);
        Ok(())
    }

    fn write(&mut self, _: u64, _: &[u8; 4096]) -> std::result::Result<(), optfs::IoError> {
        Err(optfs::IoError::Io)
    }

    fn flush(&mut self) -> std::result::Result<(), optfs::IoError> {
        Ok(())
    }
}

/// Conteúdo do arquivo `f` no txg `txg` (o mesmo do `crash_step`).
#[allow(clippy::cast_possible_truncation)]
fn crash_pattern(txg: u64) -> Vec<u8> {
    let seed = txg.to_le_bytes()[0];
    (0..6000usize)
        .map(|i| (i as u8).wrapping_mul(7).wrapping_add(seed))
        .collect()
}

/// Confere o disco depois da queda: o volume monta, o txg montado não
/// perde nenhum commit confirmado (`confirmed`), toda a árvore passa na
/// conferência e o arquivo tem o conteúdo do txg montado. Devolve o txg.
#[allow(clippy::cast_possible_truncation)]
fn crash_verify(confirmed: u64) -> Result<u64> {
    let disk = root().join("target/disk.img");
    let img = fs::read(&disk).map_err(|e| format!("lendo {}: {e}", disk.display()))?;
    let (_, first, last) = DISK_PARTS[2];
    let (from, to) = (first as usize * 512, (last + 1) as usize * 512);
    let blocks = ((to - from) / 4096) as u64;
    let mut io = DiskImage {
        bytes: img[from..from + blocks as usize * 4096].to_vec(),
    };
    let sha = HostSha;
    let m = optfs::mount(&mut io, &sha).map_err(|e| format!("o volume não monta: {e:?}"))?;
    if m.sb.txg < confirmed {
        return Err(format!(
            "commit confirmado perdido: txg {confirmed} na serial, {} no disco",
            m.sb.txg
        ));
    }
    let mut al = optfs::Allocator::new(blocks);
    let mut tx = optfs::Tx::new(&mut io, &sha, &mut al, m.sb.txg + 1, 1);
    tx.mark_reachable(&[m.sb.root])
        .map_err(|e| format!("árvore do txg {} corrompida: {e:?}", m.sb.txg))?;
    let fs = optfs::Fs::from_root(m.sb.root, [7; 32]);
    let (f, _) = fs
        .lookup(&mut tx, 1, "f")
        .map_err(|e| format!("lookup: {e:?}"))?
        .ok_or("arquivo f sumiu")?;
    let got = fs
        .read(&mut tx, f, 0, 6000)
        .map_err(|e| format!("lendo f: {e:?}"))?;
    if got != crash_pattern(m.sb.txg) {
        return Err(format!("conteúdo de f não é o do txg {}", m.sb.txg));
    }
    Ok(m.sb.txg)
}

/// Aceite da T-533: derruba o QEMU em pontos aleatórios enquanto o
/// `drvcli` grava commits (`OPTIMUS_CRASH_ROUNDS`, 5 por padrão; 200 na
/// campanha noturna) e confere o disco depois de cada queda. O disco passa
/// de uma rodada à seguinte, então o volume remonta várias vezes.
fn crash(opts: &Options) -> Result {
    let rounds: u64 = env::var("OPTIMUS_CRASH_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let mut seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |d| d.as_secs() ^ u64::from(d.subsec_nanos()))
        | 1;
    println!("xtask: queda de energia: {rounds} rodadas, semente {seed}");
    let plain = Options {
        devices: vec![
            "virtio-blk-pci,drive=vd0,disable-legacy=on",
            "virtio-rng-pci,disable-legacy=on",
            "virtio-serial-pci,disable-legacy=on",
            "virtconsole,chardev=vcon",
            "virtio-keyboard-pci,disable-legacy=on",
            "virtio-net-pci,netdev=vn0,disable-legacy=on",
            VGPU,
        ],
        bootfs: Bootfs::Drivers,
        ..opts.clone()
    };
    build_test(&plain)?;
    DISK_MODE.store(DISK_CRASH, Ordering::SeqCst);
    for round in 1..=rounds {
        // xorshift64: derruba depois de 1 a 3 commits desta rodada (a janela de
        // supervisão do `svcmgr` dá tempo para uns 4).
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let n = 1 + seed % 3;
        let marker: &'static str = Box::leak(format!("fsstress: commit {n} txg ").into_boxed_str());
        let markers: &'static [&'static str] = Box::leak(vec![marker].into_boxed_slice());
        let sc = Scenario {
            name: "queda de energia",
            markers,
            forbidden: &["fsstress: erro", "okernel: FALTA"],
            key: None,
            ..VIRTIO_SCENARIO
        };
        let serial = boot_scenario(&plain, &sc)?;
        DISK_MODE.store(DISK_KEEP, Ordering::SeqCst);
        let confirmed = serial
            .lines()
            .filter_map(|l| {
                l.split_once("fsstress: commit ")?
                    .1
                    .split_once(" txg ")?
                    .1
                    .trim()
                    .parse::<u64>()
                    .ok()
            })
            .max()
            .unwrap_or(0);
        let mounted = crash_verify(confirmed)?;
        println!(
            "xtask: queda {round}/{rounds}: confirmado txg {confirmed}, montado txg {mounted}"
        );
    }
    DISK_MODE.store(0, Ordering::SeqCst);
    Ok(())
}

/// O que o `svcmgr` mata no teste de caos do armazenamento e o que o
/// cenário tem de mostrar na serial.
struct Caos {
    /// Serviço morto (`svcmgr.mata`).
    alvo: &'static str,
    /// Nome para as mensagens.
    nome: &'static str,
    markers: &'static [&'static str],
    forbidden: &'static [&'static str],
    /// O cliente tem de ver `Reset` em alguma rodada (com o driver morto, só
    /// vê quem tem pedido em voo; ver [`CAOS_RESET_EXTRAS`]).
    reset: bool,
}

/// Rodadas a mais que `caos_storaged` aceita até ver o `Reset` (T-611): o
/// `svcmgr` mata o driver num instante sorteado e, se o cliente estava
/// calculando sem pedido em voo, a rodada recupera sem nenhum `Reset`.
const CAOS_RESET_EXTRAS: u64 = 3;

/// Queda do `storaged` (T-541, ADR 0067).
const CAOS_STORAGED: Caos = Caos {
    alvo: "storaged",
    nome: "queda do storaged",
    markers: &[
        "svcmgr: mata: storaged voltou",
        "fsstress: queda vista (Some(",
        "fsstress: recuperado: montou txg",
        "fsstress: caos do storaged ok",
    ],
    forbidden: &[
        "fsstress: erro",
        "fsstress: perdeu commit",
        "svcmgr: mata: storaged não voltou",
        "svcmgr: mata: storaged não está vivo",
        "svcmgr: mata: sem aviso de escrita",
        "okernel: FALTA",
        "PÂNICO",
    ],
    reset: false,
};

/// Queda do driver de bloco: o `storaged` conclui com `Reset`, reconecta ao
/// driver novo e o cliente remonta sem perder commit (T-611, ADR 0072).
const CAOS_DRIVER: Caos = Caos {
    alvo: "virtio-blk",
    nome: "queda do driver de bloco",
    markers: &[
        "svcmgr: mata: virtio-blk voltou",
        "storaged: driver de bloco morreu",
        "storaged: driver de bloco de volta",
        "fsstress: caos do storaged ok",
    ],
    forbidden: &[
        "fsstress: erro",
        "fsstress: perdeu commit",
        "svcmgr: mata: virtio-blk não voltou",
        "svcmgr: mata: virtio-blk não está vivo",
        "svcmgr: mata: sem aviso de escrita",
        "okernel: FALTA",
        "PÂNICO",
    ],
    reset: true,
};

/// Queda do cliente: o `storaged` solta a sessão e as filas do `drvcli`
/// morto quando o novo abre a dele (T-611, ADR 0072).
const CAOS_CLIENTE: Caos = Caos {
    alvo: "drvcli",
    nome: "queda do cliente",
    markers: &[
        "svcmgr: mata: drvcli voltou",
        "storaged: cliente ",
        "fsstress: cliente morto: 8 filas abertas",
        "fsstress: caos do storaged ok",
    ],
    forbidden: &[
        "fsstress: erro",
        "fsstress: perdeu commit",
        "svcmgr: mata: drvcli não voltou",
        "svcmgr: mata: drvcli não está vivo",
        "svcmgr: mata: sem aviso de escrita",
        "okernel: FALTA",
        "PÂNICO",
    ],
    reset: false,
};

/// Aceite da T-541 e da T-611: o `svcmgr` mata o serviço de `caos` (o
/// `storaged`, o driver de bloco ou o próprio `drvcli`) no meio da escrita do
/// `drvcli` (`OPTIMUS_CAOS_ROUNDS` rodadas, 3 por padrão, cada uma com um
/// atraso diferente). O cliente tem de se recuperar e remontar sem perder
/// commit confirmado; no fim o xtask confere o disco como no teste de queda
/// de energia.
fn caos_storaged(opts: &Options, caos: &Caos) -> Result {
    let rounds: u64 = env::var("OPTIMUS_CAOS_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    let mut seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |d| d.as_secs() ^ u64::from(d.subsec_nanos()))
        | 1;
    println!("xtask: {}: {rounds} rodadas, semente {seed}", caos.nome);
    let mut last = 0;
    let mut resets = 0u64;
    let mut round = 0;
    while round < rounds || (caos.reset && resets == 0 && round < rounds + CAOS_RESET_EXTRAS) {
        round += 1;
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        // 0,5 a 3 s depois do primeiro commit do `drvcli`. O tempo de boot
        // não entra: sob carga ele passava do atraso e o alvo morria antes
        // de o cliente começar.
        let delay = 500 + seed % 2500;
        let plain = Options {
            devices: vec![
                "virtio-blk-pci,drive=vd0,disable-legacy=on",
                "virtio-rng-pci,disable-legacy=on",
                "virtio-serial-pci,disable-legacy=on",
                "virtconsole,chardev=vcon",
                "virtio-keyboard-pci,disable-legacy=on",
                "virtio-net-pci,netdev=vn0,disable-legacy=on",
                VGPU,
            ],
            bootfs: Bootfs::Drivers,
            kill: Some(format!("{} {delay} escrita", caos.alvo)),
            // O `svcmgr` só pode desligar depois de o cliente encerrar (até
            // 16 s depois do primeiro commit, ou a detecção da queda mais a
            // recuperação). Sobrar não custa: o cenário acaba nos marcadores.
            window: Some(30_000),
            ..opts.clone()
        };
        build_test(&plain)?;
        DISK_MODE.store(
            if round == 1 { DISK_CAOS } else { DISK_KEEP },
            Ordering::SeqCst,
        );
        let sc = Scenario {
            name: caos.nome,
            markers: caos.markers,
            forbidden: caos.forbidden,
            key: None,
            ..VIRTIO_SCENARIO
        };
        let serial = boot_scenario(&plain, &sc);
        DISK_MODE.store(DISK_KEEP, Ordering::SeqCst);
        let serial = serial?;
        let confirmed = serial
            .lines()
            .filter_map(|l| {
                l.split_once("fsstress: commit ")?
                    .1
                    .split_once(" txg ")?
                    .1
                    .trim()
                    .parse::<u64>()
                    .ok()
            })
            .max()
            .unwrap_or(0);
        let mounted = crash_verify(confirmed)?;
        let reset = serial.contains("fsstress: Reset visto");
        if reset && !serial.contains("fsstress: recuperado: montou txg") {
            return Err(format!(
                "{}: Reset visto e o volume não foi conferido",
                caos.nome
            ));
        }
        resets += u64::from(reset);
        println!(
            "xtask: {} {round}/{rounds} (atraso {delay} ms{}): confirmado txg {confirmed}, montado txg {mounted}",
            caos.nome,
            if reset { ", Reset visto" } else { "" }
        );
        last = confirmed;
    }
    if caos.reset && resets == 0 {
        return Err(format!(
            "{}: nenhum cliente viu `Reset` em {round} rodadas",
            caos.nome
        ));
    }
    DISK_MODE.store(0, Ordering::SeqCst);
    println!("xtask: {}: último commit confirmado txg {last}", caos.nome);
    Ok(())
}

/// T-671: o `svcmgr` mata o `netd` com uma conexão TCP em curso do `netcli`
/// (eco de caos do host); o cliente vê a queda, o `svcmgr` reinicia o `netd`
/// (`restart = "always"`), o `netd` novo religa o `virtio-net` e uma conexão
/// nova ecoa. `OPTIMUS_CAOS_NET_ALVO=virtio-net` mata o driver no lugar do
/// `netd` (T-731): o `netd` segue vivo e tem de religar ao driver que o
/// `svcmgr` reinicia. `OPTIMUS_CAOS_NET_MS` fixa o instante da queda.
fn caos_net(opts: &Options) -> Result {
    let alvo = env::var("OPTIMUS_CAOS_NET_ALVO").unwrap_or_else(|_| "netd".into());
    let delay: u64 = env::var("OPTIMUS_CAOS_NET_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30_000);
    // Com o driver morto no lugar do `netd`, a conexão em curso pode
    // sobreviver (o TCP retransmite): o eco do host a encerra bem depois da
    // queda, e o `netcli` segue para a conexão nova (T-731).
    let fecha = (alvo == "virtio-net").then(|| Duration::from_millis(delay + 25_000));
    let _echo = HostEcho::with_caos(true, fecha)?;
    let _tls = HostTls::start()?;
    let plain = Options {
        kill: Some(format!("{alvo} {delay}")),
        ..net_options(opts)
    };
    build_test(&plain)?;
    let txt = |t: String| -> &'static str { Box::leak(t.into_boxed_str()) };
    let mut marcas = vec![
        "netcli: caos: ligado",
        txt(format!("svcmgr: mata: {alvo} voltou")),
        "netcli: caos: queda vista",
        "netcli: caos: netd de volta, eco ok",
    ];
    if alvo == "virtio-net" {
        // T-731: o `netd` vive, nota a queda do driver e religa ao novo.
        marcas.extend([
            "netd: driver de rede caiu",
            "netd: religou ao driver de rede",
        ]);
    }
    let markers: &'static [&'static str] = Box::leak(marcas.into_boxed_slice());
    let forbidden: &'static [&'static str] = Box::leak(
        vec![
            "netcli: caos: netd não caiu",
            "netcli: caos: falhou",
            txt(format!("svcmgr: mata: {alvo} não voltou")),
            txt(format!("svcmgr: mata: {alvo} não está vivo")),
            "okernel: FALTA",
            "PÂNICO",
        ]
        .into_boxed_slice(),
    );
    let sc = Scenario {
        name: "queda do netd com TCP em curso",
        markers,
        forbidden,
        key: None,
        ..VIRTIO_SCENARIO
    };
    boot_scenario(&plain, &sc).map(drop)
}

/// T-732: o `svcmgr` mata o `tlsd` com um handshake do `netcli` em curso (o
/// servidor de caos lê o `ClientHello` e não responde). O `netcli` recebe
/// `PeerClosed`, o `svcmgr` reinicia o `tlsd` (`restart = "on-failure"`), um
/// handshake completo passa no `tlsd` novo e o enlace do DNS seguro volta. O
/// `netd` solta sozinho o socket TCP do handshake perdido (ADR 0080). As chaves do morto ficam na
/// memória dele, que o kernel só reusa zerada. `OPTIMUS_CAOS_TLS_MS` fixa o
/// instante da queda.
fn caos_tlsd(opts: &Options) -> Result {
    let delay: u64 = env::var("OPTIMUS_CAOS_TLS_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(40_000);
    let _echo = HostEcho::start()?;
    let _tls = HostTls::start()?;
    let mudo = HostMudo::start()?;
    let plain = Options {
        kill: Some(format!("tlsd {delay}")),
        ..net_options(opts)
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "queda do tlsd no meio do handshake",
        markers: &[
            "netcli: caos-tls: handshake em curso",
            "svcmgr: mata: tlsd voltou",
            "netcli: caos-tls: queda vista",
            "netcli: caos-tls: tlsd de volta, GET ok",
            "netd: intermediario ",
            "netcli: caos-tls: 0 orfao(s) fechado(s)",
            "netcli: dns: nome resolvido pelo DNS seguro e conectado",
            "netcli: firewall: limite de sockets contido",
        ],
        forbidden: &[
            "netcli: firewall: falhou",
            "netcli: caos-tls: falhou",
            "netcli: tls: falhou",
            "netcli: dns: falhou",
            "svcmgr: mata: tlsd não voltou",
            "svcmgr: mata: tlsd não está vivo",
            "okernel: FALTA",
            "PÂNICO",
        ],
        key: None,
        ..VIRTIO_SCENARIO
    };
    let scan = HostScan::start();
    boot_scenario(&plain, &sc)?;
    scan.finish()?;
    if mudo.hellos.load(Ordering::SeqCst) == 0 {
        return Err("caos-tlsd: nenhum ClientHello chegou ao servidor de caos".into());
    }
    Ok(())
}

/// Porta do servidor de caos do `tlsd` (`services/netcli`, `CAOS_TLS_PORT`).
const HOST_MUDO_PORT: u16 = 47114;

/// Servidor TCP que lê e nunca responde: deixa o handshake TLS em curso.
struct HostMudo {
    stop: Arc<AtomicBool>,
    /// Conexões que mandaram o começo de um registro de handshake TLS.
    hellos: Arc<std::sync::atomic::AtomicUsize>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl HostMudo {
    fn start() -> Result<Self> {
        let tcp = std::net::TcpListener::bind(("127.0.0.1", HOST_MUDO_PORT))
            .map_err(|e| format!("servidor mudo na porta {HOST_MUDO_PORT}: {e}"))?;
        tcp.set_nonblocking(true)
            .map_err(|e| format!("servidor mudo: {e}"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let hellos = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (flag, count) = (Arc::clone(&stop), Arc::clone(&hellos));
        let thread = std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                let Ok((mut conn, _)) = tcp.accept() else {
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                };
                let (flag, count) = (Arc::clone(&flag), Arc::clone(&count));
                std::thread::spawn(move || {
                    let _ = conn.set_nonblocking(false);
                    let _ = conn.set_read_timeout(Some(Duration::from_millis(200)));
                    let mut buf = [0u8; 2048];
                    let mut primeiro = true;
                    while !flag.load(Ordering::Relaxed) {
                        match std::io::Read::read(&mut conn, &mut buf) {
                            Ok(0) => break,
                            // 22 = registro de handshake do TLS.
                            Ok(_) if primeiro => {
                                primeiro = false;
                                if buf[0] == 22 {
                                    count.fetch_add(1, Ordering::SeqCst);
                                }
                            }
                            Ok(_) => {}
                            Err(e)
                                if matches!(
                                    e.kind(),
                                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                                ) => {}
                            Err(_) => break,
                        }
                    }
                });
            }
        });
        Ok(Self {
            stop,
            hellos,
            thread: Some(thread),
        })
    }
}

impl Drop for HostMudo {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Opções do cenário de drivers com `virtio-net` sem IOMMU (rede do QEMU).
fn net_options(opts: &Options) -> Options {
    Options {
        devices: vec![
            "virtio-blk-pci,drive=vd0,disable-legacy=on",
            "virtio-rng-pci,disable-legacy=on",
            "virtio-serial-pci,disable-legacy=on",
            "virtconsole,chardev=vcon",
            "virtio-keyboard-pci,disable-legacy=on",
            "virtio-net-pci,netdev=vn0,disable-legacy=on",
            VGPU,
        ],
        // O `netcli` e as provas do `netd` com o eco do host levam alguns
        // segundos a mais sob TCG.
        window: Some(300_000),
        hostfwd: HostScan::forwards(),
        bootfs: Bootfs::Drivers,
        dns: Some(TEST_NETD_DNS.into()),
        ..opts.clone()
    }
}

/// O `netd.dns` da imagem de teste (T-730; ADR 0076, item 9): o servidor `DoT`
/// do `tlshost` (porta base + 3), autenticado pelo `pin` do SPKI dele, e
/// `claro=nega`, o padrão: nada do que o `netd` resolve sai em claro. O
/// `pin` é o de `tlshost::P256_PIN_HEX`. A `ancora` é a raiz das zonas
/// assinadas que o `tlshost` serve (`lib/onet/testdata/dnssec/gerar.py`).
const TEST_NETD_DNS: &str = "dot=10.0.2.2:47112 nome=tls.optimus.test \
    pin=d950f1cd6bdafb1e3d60db6bb49087c1d72b03471132221a57a0d9ce8eb72029 claro=nega \
    ancora=49957:13:ef2e3d9f101b5ed39145102b8f8f7028054d71556aadc7df09bb0c1557f9670d";

/// O mesmo `netd.dns` com o `DoH` do `tlshost` (porta base + 6) no lugar do
/// `DoT` (T-853), usado no boot com VT-d: as duas formas do enlace rodam no
/// `test virtio`.
fn test_netd_doh() -> String {
    TEST_NETD_DNS.replace("dot=10.0.2.2:47112", "doh=10.0.2.2:47115")
}

/// Pacotes de rede e TLS testados no host.
const NET_PACKAGES: &[&str] = &["onet", "odot", "otls", "ox509", "ohttp"];

/// T-673: a suíte de rede (`cargo xtask test net`) e, com `net-isolamento`,
/// o aceite de segurança da T-672. Roda os testes do host da pilha e o boot
/// com `virtio-net`, que prova (marcadores do cenário) o que segue: sem
/// `NetAccess` o socket é negado; destino e nome fora da lista são negados;
/// a entrada não pedida é descartada (varredura de portas do host); e o TLS
/// recusa o servidor fraco e o destino fora da lista.
fn net(opts: &Options) -> Result {
    for package in NET_PACKAGES {
        status(cargo().args(["test", "--package", package]))?;
    }
    if opts.suite == "net-isolamento" {
        net_isolamento_manifestos()?;
    }
    let _echo = HostEcho::start()?;
    let _tls = HostTls::start()?;
    let plain = net_options(opts);
    let scan = HostScan::start();
    smoke(&plain, &[VIRTIO_SCENARIO])?;
    scan.finish()
}

/// T-672: `NetAccess` (`net:access:`) só existe nos manifestos da lista
/// abaixo; nenhum processo de IA (`ai-*`) pode pedi-lo, nunca (ADR 0068).
fn net_isolamento_manifestos() -> Result {
    // O `tlsd` só tem a regra do enlace do DNS seguro (T-730; ADR 0076).
    const COM_NET_ACCESS: &[&str] = &["netcli", "tlsd"];
    let mut vistos = Vec::new();
    let dirs = std::fs::read_dir("services").map_err(|e| format!("services: {e}"))?;
    for dir in dirs.flatten() {
        let name = dir.file_name().to_string_lossy().into_owned();
        let Ok(text) = std::fs::read_to_string(dir.path().join("manifest.toml")) else {
            continue;
        };
        let pede = text
            .lines()
            .any(|l| !l.trim_start().starts_with('#') && l.contains("net:access"));
        if pede {
            if name.starts_with("ai-") {
                return Err(format!("{name}: processo de IA nunca recebe NetAccess"));
            }
            if !COM_NET_ACCESS.contains(&name.as_str()) {
                return Err(format!("{name}: NetAccess fora da lista aprovada"));
            }
            // O `tlsd` só pode ter o enlace do DNS seguro, nunca um destino.
            let so_enlace = text
                .lines()
                .filter(|l| !l.trim_start().starts_with('#') && l.contains("net:access"))
                .all(|l| l.trim().trim_end_matches(',') == "\"net:access:dns=upstream\"");
            if name == "tlsd" && !so_enlace {
                return Err("tlsd: o NetAccess só pode ser dns=upstream".into());
            }
            vistos.push(name);
        }
    }
    for esperado in COM_NET_ACCESS {
        if !vistos.iter().any(|v| v == esperado) {
            return Err(format!("{esperado}: deveria ter NetAccess"));
        }
    }
    println!("net-isolamento: NetAccess só em {vistos:?}");
    Ok(())
}

/// O mesmo cenário de drivers com `intel-iommu` e `iommu_platform=on`.
fn virtio_iommu(opts: &Options) -> Result {
    let iommu = Options {
        devices: vec![
            "intel-iommu",
            "virtio-blk-pci,drive=vd0,disable-legacy=on,iommu_platform=on",
            "virtio-rng-pci,disable-legacy=on,iommu_platform=on",
            "virtio-serial-pci,disable-legacy=on,iommu_platform=on",
            "virtconsole,chardev=vcon",
            "virtio-keyboard-pci,disable-legacy=on,iommu_platform=on",
            "virtio-net-pci,netdev=vn0,disable-legacy=on,iommu_platform=on",
            "virtio-gpu-pci,id=vgpu,disable-legacy=on,xres=640,yres=480,iommu_platform=on",
        ],
        bootfs: Bootfs::Drivers,
        // O `netcli` e as provas do `netd` com o eco do host levam alguns
        // segundos a mais sob TCG.
        window: Some(300_000),
        hostfwd: HostScan::forwards(),
        dns: Some(test_netd_doh()),
        ..opts.clone()
    };
    let scan = HostScan::start();
    smoke(&iommu, &[VIRTIO_IOMMU_SCENARIO])?;
    scan.finish()?;
    virtio_console_out()?;
    Ok(())
}

/// Os grupos do `test all`, um por job da CI (T-901). O `test all` roda os
/// quatro em sequência: suíte que entra num grupo entra nos dois.
const GROUPS: &[(&str, &[&str])] = &[
    (
        "ci-nucleo",
        &["unit", "boot", "slot", "kernel", "iommu", "user", "fuzz"],
    ),
    ("ci-virtio", &["virtio", "caos-display"]),
    // `ai` já roda `caos-ia` e `memoria`.
    ("ci-ia", &["ai"]),
    (
        "ci-disco",
        &[
            "pressure",
            "fs",
            "web",
            "persist",
            "audit",
            "caos-storaged",
            "caos-driver",
            "caos-cliente",
        ],
    ),
];

/// As suítes de `all` ou de um grupo `ci-*`.
fn suites_of(name: &str) -> Result<Vec<&'static str>> {
    let suites: Vec<_> = GROUPS
        .iter()
        .filter(|(group, _)| name == "all" || name == *group)
        .flat_map(|(_, suites)| suites.iter().copied())
        .collect();
    if suites.is_empty() {
        return Err(format!("grupo de suítes desconhecido: {name}"));
    }
    Ok(suites)
}

#[allow(clippy::too_many_lines, reason = "uma entrada por suíte")]
fn test(opts: &Options) -> Result {
    if opts.suite == "all" || opts.suite.starts_with("ci-") {
        for suite in suites_of(&opts.suite)? {
            test(&Options {
                suite: suite.into(),
                ..opts.clone()
            })?;
        }
        return Ok(());
    }
    if matches!(opts.suite.as_str(), "unit") {
        status(cargo().args([
            "test",
            "--workspace",
            "--exclude",
            "okernel",
            "--exclude",
            "optboot",
            "--exclude",
            "ostd",
            "--exclude",
            "root",
            "--exclude",
            "okfuzz",
        ]))?;
        // A lógica portável do kernel (biblioteca `okernel`) roda no host.
        status(cargo().args(["test", "--package", "okernel", "--lib"]))?;
        // O cliente TLS do `tlsd` contra o `rustls` do host por soquete (T-657):
        // crate própria, fora do workspace (`rustls` nunca entra na imagem).
        status(cargo().args(["test", "--manifest-path", "tools/tlshost/Cargo.toml"]))?;
    }
    if matches!(opts.suite.as_str(), "boot") {
        smoke(opts, SCENARIOS)?;
    }
    if opts.suite == "slot" {
        slot::run(opts)?;
    }
    if opts.suite == "slot-longo" {
        slot::long(opts)?;
    }
    if matches!(opts.suite.as_str(), "kernel") {
        smoke(opts, &[KERNEL_SCENARIO])?;
    }
    if matches!(opts.suite.as_str(), "iommu") {
        iommu(opts)?;
    }
    if opts.suite == "caos-net" {
        caos_net(opts)?;
    }
    if opts.suite == "caos-tlsd" {
        caos_tlsd(opts)?;
    }
    if matches!(opts.suite.as_str(), "net" | "net-isolamento") {
        net(opts)?;
    }
    if matches!(opts.suite.as_str(), "virtio") {
        // Os cenários de drivers têm o `virtio-net`: o `netd` prova UDP e TCP
        // contra os servidores de eco do host.
        let _echo = HostEcho::start()?;
        // O `tlsd` prova o handshake TLS 1.3 contra o `tlshost` (T-654).
        let _tls = HostTls::start()?;
        let plain = net_options(opts);
        let scan = HostScan::start();
        smoke(&plain, &[VIRTIO_SCENARIO])?;
        scan.finish()?;
        virtio_console_out()?;
        old_rtc(&plain)?;
        keyd_entropy(opts)?;
        virtio_iommu(opts)?;
        displayd_scenarios(opts)?;
    }
    if opts.suite == "virtio-iommu" {
        let _echo = HostEcho::start()?;
        let _tls = HostTls::start()?;
        virtio_iommu(opts)?;
    }
    if opts.suite == "display" {
        cockpit_rest(opts).map(drop)?;
        conversa::scenario(opts)?;
        telas::scenarios(opts)?;
    }
    if matches!(opts.suite.as_str(), "pressure") {
        memory_pressure(opts)?;
        paginas_grandes::run(opts)?;
    }
    if matches!(opts.suite.as_str(), "fs") {
        fs_suite::run(opts)?;
        arquivos::scenario(opts)?;
    }
    if matches!(opts.suite.as_str(), "web") {
        web::scenarios(opts)?;
    }
    if matches!(opts.suite.as_str(), "ai") {
        ai(opts)?;
        oie_real(opts)?;
        ai_exec::run(opts)?;
        ponta::scenario(opts)?;
        ataque::scenario(opts)?;
    }
    if opts.suite == "ponta" {
        ponta::scenario(opts)?;
    }
    if matches!(opts.suite.as_str(), "caos-ia" | "ai") {
        caos_ia::scenario(opts)?;
    }
    if opts.suite == "ataque" {
        ataque::scenario(opts)?;
    }
    if matches!(opts.suite.as_str(), "memoria" | "ai") {
        memoria::run(opts)?;
    }
    if matches!(opts.suite.as_str(), "caos-display") {
        caos_display(opts)?;
    }
    if opts.suite == "keyd" {
        keyd_entropy(opts)?;
    }
    if opts.suite == "policyd" {
        politica::scenarios(opts)?;
    }
    if opts.suite == "storage" {
        storage()?;
    }
    if opts.suite == "crash" {
        crash(opts)?;
    }
    if matches!(opts.suite.as_str(), "persist") {
        fs_suite::persist(opts)?;
    }
    if matches!(opts.suite.as_str(), "audit") {
        fs_suite::audit(opts)?;
    }
    if matches!(opts.suite.as_str(), "caos-storaged") {
        caos_storaged(opts, &CAOS_STORAGED)?;
    }
    if matches!(opts.suite.as_str(), "caos-driver") {
        caos_storaged(opts, &CAOS_DRIVER)?;
    }
    if matches!(opts.suite.as_str(), "caos-cliente") {
        caos_storaged(opts, &CAOS_CLIENTE)?;
    }
    if opts.suite == "smp" {
        smp(opts)?;
    }
    if opts.suite == "stress" {
        stress(opts)?;
    }
    if opts.suite == "integration" {
        integration(opts)?;
    }
    if opts.suite == "chaos" {
        chaos(opts)?;
    }
    if opts.suite == "hello" {
        // 10⁶ idas e voltas no build de depuração levariam horas sob TCG.
        let release = Options {
            release: true,
            ..opts.clone()
        };
        smoke(&release, &[HELLO_SCENARIO])?;
    }
    if matches!(opts.suite.as_str(), "user") && !opts.fail_on_purpose {
        smoke(opts, &[USER_SCENARIO])?;
    }
    if opts.suite == "user" && opts.fail_on_purpose {
        // Compila o `utest` com o teste que falha de propósito: o comando
        // tem de terminar com erro (o CI confere que o código é ≠ 0).
        build_with(opts, &[("UTEST_FALHA", "1"), ("OPTIMUS_KTEST_DEBUG", "1")])?;
        boot_scenario(opts, &USER_SCENARIO)?;
        return Err("o teste que falha de propósito não derrubou o comando".into());
    }
    if matches!(opts.suite.as_str(), "fuzz") {
        // Rodada curta com semente fixa: breve o bastante para o CI, mas
        // já exercita todas as syscalls (`cargo xtask fuzz` roda o longo).
        run_fuzz(opts, FUZZ_SHORT_SECONDS, FUZZ_SHORT_SEED)?;
    }
    Ok(())
}

/// O que o cenário de integração (T-365) exige além do boot normal: cada
/// serviço do plano sai pelo desligamento ordenado do `svcmgr`.
const INTEGRATION_MARKERS: &[&str] = &[
    "logd: encerrado",
    "memd: encerrado",
    // Aceite da T-402: a varredura do `pcid` bate com a lista que o QEMU
    // monta para o q35 com os dispositivos de [`qemu`] (a mesma do
    // `lspci -n` num convidado Linux).
    "pcid: 00:00.0 0600: 8086:29c0",
    "pcid: 00:01.0 0300: 1234:1111 (rev 02)",
    "pcid: 00:02.0 0200: 8086:10d3",
    "pcid: 00:03.0 00ff: 1af4:1005",
    "pcid: 00:1f.0 0601: 8086:2918 (rev 02)",
    "pcid: 00:1f.2 0106: 8086:2922 (rev 02)",
    "pcid: 00:1f.3 0c05: 8086:2930 (rev 02)",
    "pcid: 7 funções",
    // T-401: cada função vira nó no `devmgr`.
    "devmgr: 14 drivers no conjunto",
    "devmgr: nó 00:00.0 8086:29c0 0 BARs: drvcli",
    "devmgr: nó 00:1f.0 8086:2918 0 BARs: storaged",
    "devmgr: nó 00:1f.3 8086:2930 1 BARs: netd",
    "pcid: 7 nós publicados ao devmgr",
    // Aceite da T-405: a DSDT do QEMU é percorrida inteira e os legados
    // (teclado PS/2 e RTC) viram nós com portas e IRQ.
    "acpid: PNP0303: 2 portas, 1 IRQs",
    "acpid: PNP0B00: 1 portas, 1 IRQs",
    "acpid: 9 nós publicados ao devmgr",
    // T-405: o `_PRT` do q35 (32 dispositivos, 4 pinos) sai no modo APIC e
    // toda rota resolve num GSI pelo `_CRS` da ligação.
    "acpid: _PRT: 128 rotas INTx, 128 com GSI",
    // Aceite da T-513: as rotas chegam ao `devmgr`, que resolve a IRQ legada
    // de cada função PCI pelo pino do registrador `0x3D` (q35: a placa de rede,
    // no 00:02.0, usa INTA e cai no GSI 22).
    "acpid: 128 rotas _PRT publicadas",
    "devmgr: 128 rotas _PRT",
    "devmgr: 00:02.0 INTA -> GSI 22",
    // Aceite da T-406 (RTC): o `devmgr` casa o nó `PNP0B00` com o `rtcd`,
    // que lê a hora pelas portas do CMOS ([`check_rtcd`] confere o valor).
    "[\"PNP0B00\"]: rtcd",
    "rtcd: RTC em ",
    // Aceite da T-515: o `timed` acerta o relógio pelo RTC do boot
    // ([`check_timed`] confere o valor).
    "timed: hora do RTC em ",
    // Aceite da T-406 (PS/2): o `i8042d` parte pelo nó `PNP0303` e a tecla
    // "a" (código 0x1e) que o xtask injeta pelo monitor chega ao `inputd`.
    "[\"PNP0303\"]: i8042d",
    "i8042d: teclado pronto",
    "inputd: tecla 0x1e apertada",
    "inputd: tecla 0x1e solta",
    // Aceite da T-516: o `ps2mouse` parte pelo nó `PNP0F13` (portas do 8042
    // herdadas pelo `acpid`) e o movimento injetado chega ao `inputd`.
    "acpid: PNP0F13: 2 portas, 1 IRQs",
    "[\"PNP0F13\"]: ps2mouse",
    "ps2mouse: mouse pronto",
    "inputd: ponteiro dx=",
    "inputd: encerrado",
];

/// CPUs do cenário de integração sem `--smp`.
const INTEGRATION_COUNTS: &[u32] = &[1, 4];

/// Servidores de eco do host que a imagem de teste do `netd` procura em
/// 10.0.2.2 (o roteador do QEMU leva o convidado ao `127.0.0.1` do host).
/// Para ao sair de escopo.
struct HostEcho {
    stop: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

/// Porta UDP do eco (`services/netd/src/probe.rs`).
const HOST_UDP_ECHO_PORT: u16 = 47107;
/// Porta TCP do eco (`services/netd/src/probe.rs`).
const HOST_TCP_ECHO_PORT: u16 = 47108;
/// Eco TCP só do teste de caos da rede (`services/netcli`, `CAOS_PORT`).
const HOST_CAOS_ECHO_PORT: u16 = 47113;

/// Eco TCP do host em `port` (uma thread por conexão), até `stop`. Com
/// `fecha`, encerra cada conexão passado esse tempo da abertura.
fn spawn_tcp_echo(
    port: u16,
    stop: &Arc<AtomicBool>,
    fecha: Option<Duration>,
) -> Result<std::thread::JoinHandle<()>> {
    let tcp = std::net::TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("eco TCP do host na porta {port}: {e}"))?;
    tcp.set_nonblocking(true)
        .map_err(|e| format!("eco TCP do host: {e}"))?;
    let flag = Arc::clone(stop);
    let t2 = std::thread::spawn(move || {
        while !flag.load(Ordering::Relaxed) {
            match tcp.accept() {
                Ok((mut conn, _)) => {
                    let flag = Arc::clone(&flag);
                    std::thread::spawn(move || {
                        let _ = conn.set_nonblocking(false);
                        let _ = conn.set_read_timeout(Some(Duration::from_millis(200)));
                        let mut buf = [0u8; 2048];
                        let aberta = std::time::Instant::now();
                        while !flag.load(Ordering::Relaxed)
                            && fecha.is_none_or(|t| aberta.elapsed() < t)
                        {
                            match std::io::Read::read(&mut conn, &mut buf) {
                                Ok(0) => break,
                                Ok(n) => {
                                    if std::io::Write::write_all(&mut conn, &buf[..n]).is_err() {
                                        break;
                                    }
                                }
                                Err(e)
                                    if matches!(
                                        e.kind(),
                                        std::io::ErrorKind::WouldBlock
                                            | std::io::ErrorKind::TimedOut
                                    ) => {}
                                Err(_) => break,
                            }
                        }
                    });
                }
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    });
    Ok(t2)
}

impl HostEcho {
    fn start() -> Result<Self> {
        Self::with_caos(false, None)
    }

    /// Com `caos`, sobe também o eco da fase de caos do `netcli` (T-671);
    /// `fecha` é o tempo, desde a abertura da conexão, em que esse eco a
    /// encerra (T-731).
    fn with_caos(caos: bool, fecha: Option<Duration>) -> Result<Self> {
        let udp = std::net::UdpSocket::bind(("127.0.0.1", HOST_UDP_ECHO_PORT))
            .map_err(|e| format!("eco UDP do host na porta {HOST_UDP_ECHO_PORT}: {e}"))?;
        udp.set_read_timeout(Some(Duration::from_millis(100)))
            .map_err(|e| format!("eco UDP do host: {e}"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let t = std::thread::spawn(move || {
            let mut buf = [0u8; 2048];
            while !flag.load(Ordering::Relaxed) {
                if let Ok((n, from)) = udp.recv_from(&mut buf) {
                    let _ = udp.send_to(&buf[..n], from);
                }
            }
        });
        let mut threads = vec![t, spawn_tcp_echo(HOST_TCP_ECHO_PORT, &stop, None)?];
        if caos {
            threads.push(spawn_tcp_echo(HOST_CAOS_ECHO_PORT, &stop, fecha)?);
        }
        Ok(Self { stop, threads })
    }
}

impl Drop for HostEcho {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

/// Porta que o `netcli` escuta com aprovação da política (`netcli`).
const GUEST_LISTEN_PORT: u16 = 47302;
/// Primeira porta do host dos redirecionamentos do `HostScan`.
const SCAN_BASE: u16 = 47310;
/// Portas do convidado que a varredura confere: serviços comuns que nada
/// escuta (T-638: entrada bloqueada por padrão). A última, `GUEST_LISTEN_PORT`,
/// é a única aprovada.
const SCAN_PORTS: &[u16] = &[22, 23, 80, 443, 445, 3389, 8080, GUEST_LISTEN_PORT];

/// Varredura de portas do host contra o convidado (T-638), pelo `hostfwd` da
/// rede de usuário do QEMU: a porta aprovada atende (eco), as demais não
/// podem ficar abertas. Uma conexão que o convidado reinicia aparece no host
/// como fim de arquivo ou reinício; uma que fica de pé sem responder é porta
/// aberta.
struct HostScan {
    thread: std::thread::JoinHandle<std::result::Result<(), String>>,
}

impl HostScan {
    fn forwards() -> Vec<String> {
        (SCAN_BASE..)
            .zip(SCAN_PORTS)
            .map(|(h, g)| format!("tcp:127.0.0.1:{h}-:{g}"))
            .collect()
    }

    fn start() -> Self {
        Self {
            thread: std::thread::spawn(Self::run),
        }
    }

    fn run() -> std::result::Result<(), String> {
        use std::io::{Read, Write};
        use std::net::{SocketAddr, TcpStream};
        let host = |i: usize| -> SocketAddr {
            SocketAddr::from(([127, 0, 0, 1], SCAN_BASE + u16::try_from(i).unwrap_or(0)))
        };
        let last = SCAN_PORTS.len() - 1;
        // 1. A porta aprovada atende: tenta até o QEMU e o `netcli` subirem.
        let deadline = std::time::Instant::now() + Duration::from_secs(280);
        let mut served = false;
        while std::time::Instant::now() < deadline && !served {
            if let Ok(mut c) = TcpStream::connect_timeout(&host(last), Duration::from_secs(1)) {
                // A escuta do convidado atende uma conexão só: se esta passar
                // do prazo (TCG lento na CI), a seguinte não seria atendida.
                let _ = c.set_read_timeout(Some(Duration::from_secs(30)));
                if c.write_all(b"firewall").is_ok() {
                    let mut b = [0u8; 8];
                    served = c.read_exact(&mut b).is_ok() && &b == b"firewall";
                }
            }
            if !served {
                std::thread::sleep(Duration::from_millis(300));
            }
        }
        if !served {
            return Err("a porta aprovada do convidado não atendeu".into());
        }
        // 2. As demais estão fechadas: o convidado reinicia a conexão.
        for (i, port) in SCAN_PORTS.iter().enumerate().take(last) {
            let mut c = TcpStream::connect_timeout(&host(i), Duration::from_secs(3))
                .map_err(|e| format!("redirecionamento da porta {port}: {e}"))?;
            // O `netd` manda no máximo um RST a cada 5 ms. Quando ele cala um,
            // o QEMU só repete o SYN perto de 6 s depois: com um prazo menor, a
            // porta fechada pareceria aberta.
            c.set_read_timeout(Some(Duration::from_secs(15)))
                .map_err(|e| e.to_string())?;
            let mut b = [0u8; 16];
            match c.read(&mut b) {
                Ok(0) => {}
                Ok(_) => return Err(format!("porta {port} do convidado respondeu dado")),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return Err(format!("porta {port} do convidado está aberta"));
                }
                // Reinício da conexão: fechada.
                Err(_) => {}
            }
        }
        Ok(())
    }

    fn finish(self) -> Result {
        let r = self
            .thread
            .join()
            .map_err(|_| "a varredura do host entrou em pânico".to_string())?;
        r?;
        println!(
            "xtask: varredura de {} portas do host: só a aprovada ({GUEST_LISTEN_PORT}) responde",
            SCAN_PORTS.len()
        );
        Ok(())
    }
}

/// Porta base do `tlshost` (`tools/tlshost`): a porta é do servidor bom, e as
/// duas seguintes, dos que o `tlsd` tem de recusar (`services/netcli`).
const HOST_TLS_PORT: u16 = 47109;

/// O servidor TLS de host (`tools/tlshost`, `rustls`), que o `tlsd` da imagem
/// de teste procura em 10.0.2.2. Crate própria fora do workspace: compila à
/// parte e nunca entra na imagem (ADR 0003). Para ao sair de escopo.
struct HostTls {
    child: std::process::Child,
}

impl HostTls {
    fn start() -> Result<Self> {
        let manifest = root().join("tools/tlshost/Cargo.toml");
        status(
            cargo()
                .args(["build", "--quiet", "--manifest-path"])
                .arg(&manifest),
        )?;
        let bin = root().join("tools/tlshost/target/debug/tlshost");
        let child = Command::new(&bin)
            .args(["--ip", "127.0.0.1", "--base", &HOST_TLS_PORT.to_string()])
            .stdout(Stdio::null())
            .stderr(
                std::fs::File::create(root().join("target/tlshost.log"))
                    .map_err(|e| e.to_string())?,
            )
            .spawn()
            .map_err(|e| format!("subindo {}: {e}", bin.display()))?;
        let me = Self { child };
        // Espera as cinco portas atenderem.
        for n in [0, 1, 2, 3, 6] {
            let addr = std::net::SocketAddr::from(([127, 0, 0, 1], HOST_TLS_PORT + n));
            let up = (0..100).any(|_| {
                std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_ok() || {
                    std::thread::sleep(Duration::from_millis(100));
                    false
                }
            });
            if !up {
                return Err(format!("tlshost não atendeu em {addr}"));
            }
        }
        Ok(me)
    }
}

impl Drop for HostTls {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `cargo xtask test integration [--smp N]` (T-365): boot → `root` →
/// `svcmgr` → `timed`, `logd` e `memd`, com o `hello` do `root`, em
/// `-smp 1` e `-smp 4` (só N com `--smp`). Exige os marcadores do boot
/// normal e o desligamento ordenado de cada serviço.
fn integration(opts: &Options) -> Result {
    build_test(opts)?;
    let markers: &'static [&'static str] = Box::leak(
        BOOT_MARKERS
            .iter()
            .chain(INTEGRATION_MARKERS)
            .copied()
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    );
    let counts = if opts.smp > 1 {
        vec![opts.smp]
    } else {
        INTEGRATION_COUNTS.to_vec()
    };
    for n in counts {
        let serial = boot_scenario(
            &Options {
                smp: n,
                ..opts.clone()
            },
            &Scenario {
                name: "integração",
                markers,
                key: Some("a"),
                ..SCENARIOS[0]
            },
        )?;
        check_rtcd(&serial)?;
        check_timed(&serial)?;
        if n > 1 {
            check_cpus_online(&serial, n)?;
        }
        println!("xtask: integração em -smp {n}: serviços em Running e encerrados em ordem");
    }
    Ok(())
}

/// Maior diferença aceita entre a hora que o `rtcd` leu e a do host, em
/// segundos (o RTC do QEMU segue o relógio do host, em UTC).
const RTCD_TOLERANCE_S: i64 = 120;

/// Lê o inteiro depois de `marker` na serial e confere com a hora do host.
fn check_wall(serial: &str, marker: &str, who: &str) -> Result {
    let read = serial
        .split(marker)
        .nth(1)
        .and_then(|rest| rest.split(' ').next())
        .and_then(|n| n.parse::<i64>().ok())
        .ok_or(format!("o {who} não informou a hora"))?;
    let host = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| format!("relógio do host: {e}"))?
        .as_secs();
    let diff = read - i64::try_from(host).map_err(|e| format!("relógio do host: {e}"))?;
    if diff.abs() > RTCD_TOLERANCE_S {
        return Err(format!(
            "o {who} leu {read}, {diff} s longe da hora do host"
        ));
    }
    println!("xtask: hora do {who} difere {diff} s da do host");
    Ok(())
}

/// Aceite da T-406: a hora que o `rtcd` leu do CMOS é a do QEMU.
fn check_rtcd(serial: &str) -> Result {
    check_wall(serial, "rtcd: RTC em ", "rtcd")
}

/// Aceite da T-515: a hora do RTC que o `timed` adotou é a do QEMU.
fn check_timed(serial: &str) -> Result {
    check_wall(serial, "timed: hora do RTC em ", "timed")
}

/// Rodadas do teste de caos (aceite do T-366).
const CHAOS_ROUNDS: u64 = 100;
/// CPUs do teste de caos sem `--smp`.
const CHAOS_CPUS: u32 = 4;
/// Pior volta aceita no caos sob TCG, em ms. O §18 pede ≤ 1 s em KVM; sob
/// emulação o limite é ampliado e declarado aqui.
const CHAOS_TCG_LIMIT_MS: u64 = 3_000;

/// `cargo xtask test chaos [--smp N]` (T-366): o `svcmgr` mata um serviço
/// ao acaso [`CHAOS_ROUNDS`] vezes em `-smp 4` e espera cada um voltar a
/// `Running`. Exige todas as voltas e a pior abaixo de
/// [`CHAOS_TCG_LIMIT_MS`]; as linhas de reinício passam pelo anel do log
/// do kernel até o `logd`.
fn chaos(opts: &Options) -> Result {
    let opts = Options {
        chaos: Some(CHAOS_ROUNDS),
        smp: if opts.smp > 1 { opts.smp } else { CHAOS_CPUS },
        ..opts.clone()
    };
    build_test(&opts)?;
    let done: &'static str =
        Box::leak(format!("svcmgr: caos: {CHAOS_ROUNDS} rodadas, 0 sem volta").into_boxed_str());
    let markers: &'static [&'static str] = Box::leak(
        BOOT_MARKERS
            .iter()
            .chain(&[done, "logd: encerrado"])
            .copied()
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    );
    let serial = boot_scenario(
        &opts,
        &Scenario {
            name: "caos",
            markers,
            timeout: Duration::from_mins(20),
            key: None,
            ..SCENARIOS[0]
        },
    )?;
    let worst = serial
        .lines()
        .find_map(|l| {
            l.split_once("pior volta ")
                .map(|(_, r)| r.trim_end_matches(" ms").trim())
        })
        .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
        .ok_or("caos: sem a pior volta na serial")?;
    if worst > CHAOS_TCG_LIMIT_MS {
        return Err(format!(
            "caos: pior volta de {worst} ms, acima de {CHAOS_TCG_LIMIT_MS} ms"
        ));
    }
    println!(
        "xtask: caos em -smp {}: {CHAOS_ROUNDS} rodadas, pior volta {worst} ms",
        opts.smp
    );
    Ok(())
}

/// CPUs de `cargo xtask test smp` sem `--smp` (T-320); o CI roda 2 e 4,
/// um por job.
const SMP_COUNTS: &[u32] = &[2, 4, 8];

/// `cargo xtask test smp [--smp N]`: a suíte de kernel inteira com N CPUs
/// (só N com `--smp` maior que 1; senão 2, 4 e 8), exigindo que todas
/// tenham ligado, o pânico numa CPU secundária e, em release, a alternância
/// de 10⁶ vezes entre duas CPUs, os 10⁵ shootdowns e as 10⁶ idas e voltas
/// de IPC com o servidor seguindo quem chama, e uma rodada curta de
/// `okfuzz` com um processo por CPU.
fn smp(opts: &Options) -> Result {
    build_test(opts)?;
    let release = Options {
        release: true,
        ..opts.clone()
    };
    build(&release)?;
    let counts = if opts.smp > 1 {
        vec![opts.smp]
    } else {
        SMP_COUNTS.to_vec()
    };
    let mut bases = Vec::new();
    for n in counts {
        println!("xtask: suíte de kernel com -smp {n}");
        let serial = boot_scenario(
            &Options {
                smp: n,
                ..opts.clone()
            },
            &KERNEL_SCENARIO,
        )?;
        check_cpus_online(&serial, n)?;
        println!("xtask: -smp {n}: {n} CPUs ligadas, suíte de kernel ok");
        bases.extend(direct_map_base(&serial));
        // Pânico na última CPU: as outras congelam e o dump sai legível.
        let cpu = n - 1;
        let cmdline: &'static str =
            Box::leak(format!("test=panic smp.panic_cpu={cpu}").into_boxed_str());
        let serial = boot_scenario(
            &Options {
                smp: n,
                ..opts.clone()
            },
            &Scenario {
                name: "pânico numa CPU secundária",
                cmdline,
                ..PANIC_SCENARIO
            },
        )?;
        check_smp_panic(&serial, n, cpu)?;
        println!("xtask: -smp {n}: pânico na cpu{cpu} congelou as outras {cpu} CPUs");
        bases.extend(direct_map_base(&serial));
        let serial = boot_scenario(
            &Options {
                smp: n,
                ..release.clone()
            },
            &ALTERNATE_SCENARIO,
        )?;
        println!("xtask: -smp {n}: dois processos alternaram 10⁶ vezes em CPUs distintas");
        bases.extend(direct_map_base(&serial));
        let serial = boot_scenario(
            &Options {
                smp: n,
                ..release.clone()
            },
            &SHOOTDOWN_SCENARIO,
        )?;
        println!("xtask: -smp {n}: 10⁵ shootdowns sem leitura pela tradução velha");
        bases.extend(direct_map_base(&serial));
        let serial = boot_scenario(
            &Options {
                smp: n,
                ..release.clone()
            },
            &IPC_SCENARIO,
        )?;
        println!("xtask: -smp {n}: 10⁶ idas e voltas de IPC, servidor seguindo quem chama");
        bases.extend(direct_map_base(&serial));
        // Um okfuzz por CPU no build de depuração (T-330): pegou o kernel
        // calculando por mais de 1 s com IF=0 enquanto outra CPU esperava
        // o shootdown dele.
        run_fuzz(
            &Options {
                smp: n,
                ..opts.clone()
            },
            FUZZ_SMP_SECONDS,
            FUZZ_SHORT_SEED,
        )?;
        println!("xtask: -smp {n}: okfuzz em todas as CPUs sem pânico");
    }
    check_direct_map_bases(&bases)
}

/// `cargo xtask test stress [--smp N] [--minutes M]` (aceite do T-329):
/// o estresse SMP (IPC cruzado, mutex de futex, revogação concorrente no
/// CDT, criação e destruição de processos, shootdown e destruição de longe)
/// por `M` minutos (30) em `N` CPUs (4), no build de depuração, que liga a
/// verificação de ordem de travas. Não roda no CI: a suíte de kernel de
/// `test smp` já traz uma rodada curta dele.
fn stress(opts: &Options) -> Result {
    let smp = if opts.smp > 1 { opts.smp } else { STRESS_CPUS };
    let seconds = opts.minutes * 60;
    let cmdline: &'static str = Box::leak(
        format!("test=kernel ktest=smp.estresse smp.estresse_s={seconds}").into_boxed_str(),
    );
    println!("xtask: estresse SMP: {} min em -smp {smp}", opts.minutes);
    build_test(opts)?;
    let serial = boot_scenario(
        &Options {
            smp,
            ..opts.clone()
        },
        &Scenario {
            name: "estresse SMP",
            cmdline,
            // Poucas épocas por minuto na depuração, com folga de um quarto.
            timeout: Duration::from_secs(seconds + seconds / 4 + 600),
            key: None,
            ..KERNEL_SCENARIO
        },
    )?;
    check_cpus_online(&serial, smp)?;
    if !serial.contains("ktest: · ") || !serial.lines().any(|l| l.contains("épocas em")) {
        return Err("o estresse não imprimiu o resumo das épocas".into());
    }
    println!(
        "xtask: estresse SMP: {} min em -smp {smp} sem pânico nem trava",
        opts.minutes
    );
    Ok(())
}

/// Pânico SMP (ADR 0031, item 8): a dona é `cpu` e cada uma das outras
/// `n - 1` CPUs deixou o quadro na serial.
fn check_smp_panic(serial: &str, n: u32, cpu: u32) -> Result {
    if n < 2 {
        return Ok(());
    }
    let owner = format!("(cpu{cpu}): pânico de teste proposital");
    if !serial
        .lines()
        .any(|l| l.contains("okernel: PÂNICO em") && l.contains(&owner))
    {
        return Err(format!("o pânico não veio da cpu{cpu}"));
    }
    let others = n - 1;
    let summary = format!("okernel: {others} de {others} outras CPUs congeladas");
    if !serial.contains(&summary) {
        return Err(format!("faltou \"{summary}\""));
    }
    for other in (0..n).filter(|&c| c != cpu) {
        let line = format!("okernel: cpu{other} congelada: rip 0x");
        if !serial.contains(&line) {
            return Err(format!("faltou o quadro da cpu{other}"));
        }
    }
    Ok(())
}

/// Exige que o kernel tenha ligado todas as `n` CPUs da máquina.
fn check_cpus_online(serial: &str, n: u32) -> Result {
    if n < 2 {
        return Ok(());
    }
    let want = format!("okernel: {n} de {n} CPU(s) ligadas");
    if serial.contains(&want) {
        Ok(())
    } else {
        let got = serial
            .lines()
            .find(|l| l.contains("CPU(s) ligadas"))
            .map_or("nenhuma linha de CPUs ligadas", str::trim);
        Err(format!("faltou \"{want}\" ({got})"))
    }
}

/// Marcador de sucesso do `okfuzz`: a cota raiz voltou ao fim da rodada.
const FUZZ_OK: &str = "okernel: okfuzz terminou; cota raiz devolvida";
/// Texto que denuncia um kernel quebrado numa rodada de fuzz.
const FUZZ_BAD: &[&str] = &[
    "PÂNICO",
    "okernel: FALTA",
    "okernel: okfuzz não terminou no prazo",
    "não voltou",
];
/// Duração da rodada curta de fuzz dentro do `test all` (segundos).
const FUZZ_SHORT_SECONDS: u64 = 60;
/// Duração do fuzz de cada `-smp N` dentro de `test smp` (segundos).
const FUZZ_SMP_SECONDS: u64 = 20;
/// Semente fixa da rodada curta, para o `test all` ser reprodutível.
const FUZZ_SHORT_SEED: u64 = 0x0c_f022;

/// `cargo xtask fuzz [--seconds N] [--seed S]`: sobe o QEMU com
/// `test=fuzz`, roda o `okfuzz` por `N` segundos e falha se o kernel entrar
/// em pânico, tomar uma falta ou travar. A semente é impressa para
/// reproduzir com `--seed`.
fn fuzz(opts: &Options) -> Result {
    if opts.suite == "oidlc" {
        // Fuzzer host do oidlc (T-347): sem QEMU, roda direto na ferramenta.
        let seed = opts.seed.unwrap_or_else(seed_from_clock) & ((1 << 48) - 1);
        let secs = if opts.minutes > 0 {
            opts.minutes * 60
        } else {
            opts.seconds
        };
        println!("xtask: fuzz oidlc, {secs} s, semente 0x{seed:x}");
        return status(cargo().args([
            "run",
            "-q",
            "-p",
            "oidlc",
            "--",
            "fuzz",
            &secs.to_string(),
            &format!("{seed:x}"),
        ]));
    }
    build_test(opts)?;
    let seed = opts.seed.unwrap_or_else(seed_from_clock) & ((1 << 48) - 1);
    run_fuzz(opts, opts.seconds, seed)
}

/// Semente dos 48 bits baixos do relógio do host.
fn seed_from_clock() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| {
            u64::try_from(d.as_nanos() & u128::from(u64::MAX)).unwrap_or(1)
        })
}

/// Sobe o QEMU com `test=fuzz`, semente `seed` e duração `seconds`, e
/// confere a serial.
fn run_fuzz(opts: &Options, seconds: u64, seed: u64) -> Result {
    let cmdline = format!("test=fuzz fuzz.seed=0x{seed:x} fuzz.secs={seconds}");
    println!("xtask: fuzz semente 0x{seed:x}, {seconds} s (repita com --seed 0x{seed:x})");
    let esp = image(opts, &cmdline, None)?;
    let mut child = qemu(opts, &esp)?
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("falha ao iniciar o QEMU: {e}"))?;
    let mut stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = thread::spawn(move || {
        let mut chunk = [0u8; 4096];
        while let Ok(n @ 1..) = stdout.read(&mut chunk) {
            if tx.send(chunk[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    // Folga sobre a duração pedida: o kernel se dá `seconds + 600 s` antes
    // de desistir, e o host precisa viver mais para capturar a mensagem.
    let limit = Duration::from_secs(seconds + 800);
    let mut raw = Vec::new();
    let start = Instant::now();
    // `Ok(código)`: o QEMU saiu sozinho; `Err(())`: o host o matou por
    // tempo esgotado (travou).
    let end: std::result::Result<Option<i32>, ()> = loop {
        raw.extend(rx.try_iter().flatten());
        if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
            break Ok(st.code());
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            break Err(());
        }
        thread::sleep(Duration::from_millis(200));
    };
    let _ = reader.join();
    raw.extend(rx.try_iter().flatten());
    let serial = String::from_utf8_lossy(&raw);
    check_fuzz(&serial, end, seed)
}

/// Decide a rodada de fuzz: nenhum texto de kernel quebrado, o marcador de
/// sucesso e saída do QEMU com o código de sucesso.
fn check_fuzz(serial: &str, exit: std::result::Result<Option<i32>, ()>, seed: u64) -> Result {
    let fail = |why: String| {
        Err(format!(
            "fuzz falhou (semente 0x{seed:x}): {why};\n{serial}"
        ))
    };
    if let Some(bad) = FUZZ_BAD.iter().find(|m| serial.contains(*m)) {
        return fail(format!("a serial mostrou \"{bad}\""));
    }
    match exit {
        Err(()) => return fail("o QEMU travou (tempo esgotado sem o kernel sair)".into()),
        Ok(Some(KERNEL_EXIT_OK)) => {}
        Ok(code) => return fail(format!("o QEMU terminou com {code:?}")),
    }
    if !serial.contains(FUZZ_OK) {
        return fail("sem o marcador de sucesso do okfuzz".into());
    }
    for line in serial.lines().filter(|l| l.contains("okfuzz:")) {
        if let Some((_, rest)) = line.split_once("okfuzz:") {
            println!("  okfuzz:{}", rest.trim_end());
        }
    }
    println!("xtask: fuzz ok (semente 0x{seed:x})");
    Ok(())
}

/// Formatação, clippy em cada alvo e a regra de `unsafe` da seção 17.1.
fn check() -> Result {
    status(cargo().args(["fmt", "--all", "--check"]))?;
    for tool in [
        "xtask",
        "mkobfs",
        "oidlc",
        "mkmanifest",
        "mkroots",
        "mkunicode",
    ] {
        status(cargo().args([
            "clippy",
            "--package",
            tool,
            "--tests",
            "--",
            "-D",
            "warnings",
        ]))?;
    }
    // Bibliotecas testadas no host também passam pelo clippy com os testes.
    for package in HOST_TESTED {
        status(cargo().args([
            "clippy",
            "--package",
            package,
            "--tests",
            "--",
            "-D",
            "warnings",
        ]))?;
    }
    status(cargo().args([
        "clippy",
        "--package",
        "okernel",
        "--lib",
        "--tests",
        "--",
        "-D",
        "warnings",
    ]))?;
    for (package, _, target) in CRATES {
        status(cargo().args([
            "clippy",
            "--package",
            package,
            "--target",
            target,
            "--",
            "-D",
            "warnings",
        ]))?;
    }
    check_trust()?;
    check_fonts()?;
    check_unsafe()?;
    asm_policy::check()
}

/// Âncoras do `tlsd` (ADR 0071, item 5): `data/trust/roots.der` tem de bater
/// com o SHA-256 de `data/trust/roots.der.sha256` e ser lido inteiro pelo
/// `ox509`. Trocar as raízes é uma mudança visível dos dois arquivos
/// (`tools/mkroots`, nota em `data/trust/ORIGEM.md`).
fn check_trust() -> Result {
    let dir = root().join("data/trust");
    let der = fs::read(dir.join("roots.der")).map_err(|e| format!("data/trust/roots.der: {e}"))?;
    let want = fs::read_to_string(dir.join("roots.der.sha256"))
        .map_err(|e| format!("data/trust/roots.der.sha256: {e}"))?;
    let got = optcrypt::sha256::hash(&der)
        .iter()
        .fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        });
    if want.split_whitespace().next() != Some(got.as_str()) {
        return Err(format!(
            "data/trust/roots.der: SHA-256 {got} difere de data/trust/roots.der.sha256"
        ));
    }
    let anchors = ox509::verify::Anchors::parse(&der)
        .map_err(|e| format!("data/trust/roots.der recusado pelo ox509: {e:?}"))?;
    println!(
        "xtask: âncoras ok: {} raízes, SHA-256 {got}",
        anchors.iter().count()
    );
    Ok(())
}

/// Descarta os contornos: a conferência só quer saber se todo glifo se lê.
struct NoOutline;

impl ofont::Sink for NoOutline {
    fn move_to(&mut self, _: i32, _: i32) {}
    fn line_to(&mut self, _: i32, _: i32) {}
    fn quad_to(&mut self, _: i32, _: i32, _: i32, _: i32) {}
    fn close(&mut self) {}
}

/// Fontes da interface (ADR 0075, item 8): cada `.ttf` de `data/fonts` tem de
/// estar em `data/fonts/fontes.sha256` com o SHA-256 certo, a lista não pode
/// ter arquivo ausente, e o `ofont` tem de ler a fonte inteira (todo glifo).
/// Trocar uma fonte é uma mudança visível dos dois arquivos e pede ADR.
fn check_fonts() -> Result {
    let dir = root().join("data/fonts");
    let list = fs::read_to_string(dir.join("fontes.sha256"))
        .map_err(|e| format!("data/fonts/fontes.sha256: {e}"))?;
    let mut listed = Vec::new();
    for line in list.lines().filter(|l| !l.trim().is_empty()) {
        let (want, name) = line
            .split_once(char::is_whitespace)
            .ok_or_else(|| format!("data/fonts/fontes.sha256: linha inválida `{line}`"))?;
        let name = name.trim().trim_start_matches('*');
        let data = fs::read(dir.join(name)).map_err(|e| format!("data/fonts/{name}: {e}"))?;
        let got = optcrypt::sha256::hash(&data)
            .iter()
            .fold(String::new(), |mut s, b| {
                let _ = write!(s, "{b:02x}");
                s
            });
        if want != got {
            return Err(format!(
                "data/fonts/{name}: SHA-256 {got} difere de data/fonts/fontes.sha256"
            ));
        }
        let font = ofont::Font::parse(&data)
            .map_err(|e| format!("data/fonts/{name} recusada pelo ofont: {e:?}"))?;
        for gid in 0..font.num_glyphs() {
            font.outline(gid, &mut NoOutline)
                .map_err(|e| format!("data/fonts/{name}: glifo {gid}: {e:?}"))?;
        }
        println!(
            "xtask: fonte ok: {name}, {} glifos, SHA-256 {got}",
            font.num_glyphs()
        );
        listed.push(name.to_string());
    }
    for entry in fs::read_dir(&dir).map_err(|e| format!("data/fonts: {e}"))? {
        let path = entry.map_err(|e| format!("data/fonts: {e}"))?.path();
        if path.extension().is_some_and(|e| e == "ttf" || e == "otf") {
            let name = path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            if !listed.contains(&name) {
                return Err(format!(
                    "data/fonts/{name}: fora de data/fonts/fontes.sha256"
                ));
            }
        }
    }
    if listed.is_empty() {
        return Err("data/fonts/fontes.sha256 sem nenhuma fonte".into());
    }
    Ok(())
}

/// Provas Kani da lógica portável do kernel (T-204); `KANI_ALL=1` roda
/// todas. O Kani é ferramenta de host, fora do toolchain fixado: `cargo
/// install --locked kani-verifier && cargo kani setup`.
fn kani() -> Result {
    let installed = Command::new("cargo-kani")
        .arg("--version")
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|st| st.success());
    if !installed {
        return Err(
            "Kani não instalado; rode `cargo install --locked kani-verifier && cargo kani setup`"
                .into(),
        );
    }
    let mut cmd = cargo();
    cmd.args(["kani", "--package", "okernel", "--lib"]);
    // As demais provas esgotam a memória do CBMC (ver `cap/space/proofs.rs`).
    if env::var_os("KANI_ALL").is_none() {
        for harness in KANI_HARNESSES {
            cmd.args(["--harness", harness]);
        }
    }
    status(&mut cmd)
}

/// Provas Kani que cabem na memória de uma máquina comum.
const KANI_HARNESSES: &[&str] = &[
    "cap::space::proofs::derive_nunca_aumenta",
    "cap::space::proofs::mint_nunca_aumenta",
];

/// Regra de `unsafe` da seção 17.1 e da ADR 0039: `forbid(unsafe_code)` fora
/// da allowlist e orçamento de `unsafe` por caminho (ver `unsafe_budget`).
fn check_unsafe() -> Result {
    let roots: Vec<&str> = CRATES
        .iter()
        .map(|(_, file, _)| *file)
        .chain([
            "xtask/src/main.rs",
            "tools/mkobfs/src/main.rs",
            "tools/oidlc/src/main.rs",
            "tools/mkroots/src/main.rs",
            // As decisões do `policyd` (TCB) ficam na biblioteca dele.
            "services/policyd/src/lib.rs",
            "services/auditd/src/lib.rs",
        ])
        .collect();
    unsafe_budget::check(&roots)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn hora_do_rtc_contra_o_qemu() {
        let reply = "(qemu) qom-get /machine rtc-time\r\n{\r\n    \"tm_year\": 126,\r\n    \
                     \"tm_sec\": 54,\r\n    \"tm_hour\": 17,\r\n    \"tm_min\": 34,\r\n    \
                     \"tm_mon\": 11,\r\n    \"tm_mday\": 23\r\n}\r\n";
        // 2026-12-23T17:34:54Z.
        let rtc = 1_798_047_294;
        assert_eq!(super::parse_rtc_time(reply), Some(rtc));
        assert_eq!(super::parse_rtc_time("Error: nada"), None);
        let check = |secs: i64| {
            let serial = format!("{}{secs} s Unix, 4000 ms após o reset\n", super::WALL_LINE);
            super::check_wall_time(&serial, Some(Ok(rtc)))
        };
        assert!(check(rtc).is_ok() && check(rtc - 1).is_ok());
        // Atraso de 2 s ou hora local no lugar de UTC são defeitos.
        assert!(check(rtc - 2).is_err() && check(rtc - 3 * 3600).is_err());
    }

    #[test]
    fn padrao_e_lite_x86_64() {
        assert_eq!(parse(&[]), Ok(Options::default()));
    }

    #[test]
    fn le_opcoes_do_run() {
        let opts = parse(&args(&[
            "--smp",
            "4",
            "--mem",
            "1G",
            "--gdb",
            "--profile",
            "default",
            "--cmdline",
            "log=debug",
        ]))
        .unwrap();
        assert_eq!(
            (opts.smp, opts.mem.as_str(), opts.gdb, opts.profile.as_str()),
            (4, "1G", true, "default")
        );
        assert_eq!(opts.cmdline, "log=debug");
        let opts = parse(&args(&["hello", "--rounds", "7"])).unwrap();
        assert_eq!((opts.suite.as_str(), opts.rounds), ("hello", Some(7)));
        assert!(parse(&args(&["--rounds", "x"])).is_err());
    }

    #[test]
    fn utest_confere_o_relatorio() {
        let ok = "info  utest: início, 2 testes\r\n\
                  info  utest: ok a\r\n\
                  info  utest: ok b\r\n\
                  info  utest: fim: 2 ok, 0 falharam\r\n";
        assert_eq!(check_utest(ok), Ok(()));
        // Teste que falha: o relatório diz, e o `xtask` recusa.
        let bad = "info  utest: início, 2 testes\r\n\
                   info  utest: ok a\r\n\
                   info  utest: FALHOU b: motivo\r\n\
                   info  utest: fim: 1 ok, 1 falharam\r\n";
        assert!(check_utest(bad).unwrap_err().contains("falharam"));
        // Sem relatório (o `utest` morreu no meio): também recusa.
        assert!(check_utest("info  utest: início, 1 testes\r\n").is_err());
        assert!(check_utest("").is_err());
        // Linha ok a menos do que o anunciado.
        let short = "utest: início, 2 testes\nutest: ok a\nutest: fim: 2 ok, 0 falharam\n";
        assert!(check_utest(short).is_err());
        // O cenário também recusa a linha de falha, mesmo com o resto ok.
        assert!(check_serial(bad, &[UTEST_START], USER_SCENARIO.forbidden).is_err());
    }

    #[test]
    fn falta_de_dma_so_do_edu() {
        let edu = format!("warn  {DMA_FAULT}{EDU_BDF} iova=0x0 motivo=0x2 leitura\r\n");
        assert_eq!(check_dma_faults(&edu), Ok(()));
        assert_eq!(check_dma_faults("info  okernel: desligando\r\n"), Ok(()));
        // Uma falta de outro dispositivo reprova, mesmo no meio das do `edu`.
        let rng = format!("{edu}warn  {DMA_FAULT}00:04.0 iova=0x101000 motivo=0x2 escrita\r\n");
        let err = check_dma_faults(&rng).unwrap_err();
        assert!(err.contains("dev=00:04.0"), "{err}");
    }

    #[test]
    fn le_a_suite_user_com_falha_proposital() {
        let opts = parse(&args(&["user", "--falha-proposital"])).unwrap();
        assert_eq!((opts.suite.as_str(), opts.fail_on_purpose), ("user", true));
        assert!(!parse(&args(&["user"])).unwrap().fail_on_purpose);
    }

    #[test]
    fn rejeita_perfil_e_arquitetura_invalidos() {
        assert!(parse(&args(&["--profile", "turbo"])).is_err());
        assert!(parse(&args(&["--arch", "aarch64"])).is_err());
        assert!(parse(&args(&["--smp"])).is_err());
    }

    #[test]
    fn serial_exige_kernel_carregado_e_w_xor_x() {
        let ok = "Optimus OS \u{2014} optboot\r\n\
                  optboot: seg 0xffffffff80000000 -> 0x1000 0xcc R-X\r\n\
                  optboot: seg 0xffffffff80002000 -> 0x2000 0x8 RW-\r\n\
                  optboot: kernel carregado, entrada 0xffffffff80000000\r\n\
                  optboot: mapa de memória: 24 regiões, 517896 KiB usáveis\r\n\
                  optboot: KASLR: deslocamento 0x200000\r\n\
                  optboot: bootfs com 1 entradas verificadas (BLAKE3) em 0x1000\r\n\
                  optboot: tabelas de página prontas; saindo dos serviços de boot\r\n\
                  info  okernel: hello\r\n\
                  info  okernel: GDT, TSS e IDT carregadas\r\n\
                  info  okernel: kaslr_slide 0x200000\r\n\
                  info  okernel: mapa direto em 0xffff823c00000000\r\n\
                  info  okernel: mapa de memória com 24 faixas\r\n\
                  info  okernel: identidade removida; 40 páginas\r\n\
                  info  okernel: heap: slab   16 B: 0 slabs\r\n\
                  info  okernel: cota raiz de 28000 KiB\r\n\
                  info  okernel: relógio: TSC de 2100000 kHz\r\n\
                  info  okernel: root carregado do bootfs (856 KiB), iniciando no anel 3\r\n\
                  info  root: iniciado\r\n\
                  info  root: IPC sem par: TimedOut e WouldBlock\r\n\
                  info  hello: iniciado pelo root\r\n\
                  info  root: o hello disse:\r\n\
                  info  olá, root! aqui é o hello, pelo buffer de IPC\r\n\
                  info  root: 812 ns por ida e volta com o hello\r\n\
                  info  root: hello: 10000 idas e voltas sem erro\r\n\
                  info  [7376636d] svcmgr: timed em Running\r\n\
                  info  [7376636d] svcmgr: logd em Running\r\n\
                  info  [7376636d] svcmgr: memd em Running\r\n\
                  info  [7376636d] svcmgr: devmgr em Running\r\n\
                  info  [7376636d] svcmgr: pcid em Running\r\n\
                  info  [7376636d] svcmgr: acpid em Running\r\n\
                  info  [7376636d] svcmgr: displayd em Running\r\n\
                  info  [7376636d] svcmgr: policyd em Running\r\n\
                  info  [7376636d] svcmgr: auditd em Running\r\n\
                  info  [7376636d] svcmgr: cockpit em Running\r\n\
                  info  [7376636d] svcmgr: optfs em Running\r\n\
                  info  [7376636d] svcmgr: modeld em Running\r\n\
                  info  [7376636d] svcmgr: oie em Running\r\n\
                  info  [7376636d] svcmgr: statd em Running\r\n\
                  info  [7376636d] svcmgr: ai-router em Running\r\n\
                  info  [7376636d] svcmgr: ai-exec em Running\r\n\
                  info  [7376636d] svcmgr: ai-planner em Running\r\n\
                  info  [7376636d] svcmgr: ai-reader em Running\r\n\
                  info  [7376636d] svcmgr: ai-memory em Running\r\n\
                  info  [7376636d] svcmgr: fetchd em Running\r\n\
                  info  [7376636d] svcmgr: 23 serviços em Running\r\n\
                  info  [7376636d] statd: cpu=1 mem=2 n=0 d=0 f=0 re=0\r\n\
                  info  [7376636d] svcmgr: serviços encerrados\r\n\
                  info  [0] root: o svcmgr terminou\r\n\
                  info  okernel: root terminou\r\n";
        let check = |serial: &str| check_serial(serial, BOOT_MARKERS, SCENARIOS[0].forbidden);
        assert_eq!(check(ok), Ok(()));
        assert!(check("Optimus OS \u{2014} optboot\r\n").is_err());
        assert!(check(&ok.replace("okernel: hello", "okernel")).is_err());
        assert!(check(&ok.replace("R-X", "RWX")).is_err());
        assert!(check(&ok.replace("optboot: seg", "x")).is_err());
        assert!(check(&format!("{ok}okernel: FALTA #GP\r\n")).is_err());
        assert_eq!(check_hello(ok, &SCENARIOS[0]), Ok(()));
        assert!(check_hello(ok, &HELLO_SCENARIO).is_err());
        assert_eq!(check_hello("", &KERNEL_SCENARIO), Ok(()));
    }

    #[test]
    fn mapa_direto_precisa_mudar_entre_boots() {
        let serial = "info  okernel: mapa direto em 0xffff823c00000000\r\n";
        assert_eq!(direct_map_base(serial), Some(0xffff_823c_0000_0000));
        assert_eq!(direct_map_base("okernel: hello"), None);
        assert!(check_direct_map_bases(&[1, 1, 1]).is_err());
        assert!(check_direct_map_bases(&[1, 2, 1]).is_ok());
        assert!(check_direct_map_bases(&[1]).is_ok());
    }

    #[test]
    fn le_ppm_completo() {
        let mut ppm = b"P6\n2 1\n255\n".to_vec();
        ppm.extend_from_slice(&[0x80, 0, 0, 0xff, 0xff, 0xff]);
        let (w, h, px) = parse_ppm(&ppm).unwrap();
        assert_eq!((w, h, px.len()), (2, 1, 6));
        assert!(parse_ppm(&ppm[..ppm.len() - 1]).is_none());
        assert!(parse_ppm(b"P3\n1 1\n255\nabc").is_none());
    }

    #[test]
    fn relatorio_do_ktest() {
        let ok = "info  ktest: início, 2 testes\r\n\
                  info  ktest: ok a.b\r\n\
                  info  ktest: ok a.c\r\n\
                  info  ktest: fim: 2 ok, 0 falharam\r\n";
        assert_eq!(check_ktest(ok), Ok(()));
        assert!(check_ktest(&ok.replace("2 testes", "3 testes")).is_err());
        assert!(check_ktest(&ok.replace("0 falharam", "1 falharam")).is_err());
        assert!(check_ktest(&ok.replace("ktest: fim", "x")).is_err());
        assert!(
            check_ktest("info  ktest: início, 0 testes\r\nktest: fim: 0 ok, 0 falharam").is_err()
        );
        assert_eq!(parse(&args(&["kernel"])).unwrap().suite, "kernel");
    }

    #[test]
    fn os_grupos_da_ci_formam_o_test_all() {
        let all = suites_of("all").unwrap();
        // As 17 suítes que o `test all` rodava antes da divisão, a do boot por
        // slot (T-555), e `ai` continua trazendo `caos-ia` e `memoria`.
        let mut sorted = all.clone();
        sorted.sort_unstable();
        assert_eq!(
            sorted,
            [
                "ai",
                "audit",
                "boot",
                "caos-cliente",
                "caos-display",
                "caos-driver",
                "caos-storaged",
                "fs",
                "fuzz",
                "iommu",
                "kernel",
                "persist",
                "pressure",
                "slot",
                "unit",
                "user",
                "virtio",
                "web",
            ]
        );
        // A CI roda exatamente os grupos: nenhum fica fora da matriz.
        let groups: Vec<_> = GROUPS
            .iter()
            .map(|(name, _)| name.strip_prefix("ci-").unwrap())
            .collect();
        let matrix = format!("grupo: [{}]", groups.join(", "));
        assert!(include_str!("../../.github/workflows/ci.yml").contains(&matrix));
        for (name, _) in GROUPS {
            assert_eq!(parse(&args(&[name])).unwrap().suite, *name);
        }
        assert!(suites_of("ci-outro").is_err());
    }

    #[test]
    fn suite_smp_exige_todas_as_cpus() {
        let opts = parse(&args(&["stress", "--smp", "4", "--minutes", "2"])).unwrap();
        assert_eq!(
            (opts.suite.as_str(), opts.smp, opts.minutes),
            ("stress", 4, 2)
        );
        assert_eq!(parse(&args(&["stress"])).unwrap().minutes, STRESS_MINUTES);
        assert!(parse(&args(&["--minutes", "x"])).is_err());
        let opts = parse(&args(&["smp", "--smp", "4"])).unwrap();
        assert_eq!((opts.suite.as_str(), opts.smp), ("smp", 4));
        let serial = "info  okernel: cpu3 online (APIC 3)\r\n\
                      info  okernel: 4 de 4 CPU(s) ligadas\r\n";
        assert_eq!(check_cpus_online(serial, 4), Ok(()));
        assert!(check_cpus_online(serial, 8).is_err());
        assert!(check_cpus_online(&serial.replace("4 de 4", "3 de 4"), 4).is_err());
        assert_eq!(check_cpus_online("", 1), Ok(()));
    }

    #[test]
    fn panico_smp_exige_dona_e_quadros() {
        let serial = "okernel: PÂNICO em kernel/okernel/src/main.rs:1:2 (cpu1): pânico de teste proposital (test=panic)\n\
                      okernel: 1 de 1 outras CPUs congeladas\n\
                      okernel: cpu0 congelada: rip 0xffff rsp 0x1\n";
        assert_eq!(check_smp_panic(serial, 2, 1), Ok(()));
        assert!(check_smp_panic(serial, 2, 0).is_err());
        assert!(
            check_smp_panic(
                &serial.replace("cpu0 congelada", "cpu0 não respondeu"),
                2,
                1
            )
            .is_err()
        );
        assert!(check_smp_panic(&serial.replace("1 de 1", "0 de 1"), 2, 1).is_err());
        assert_eq!(check_smp_panic("", 1, 0), Ok(()));
    }

    #[test]
    fn crates_do_sistema_respeitam_a_regra_de_unsafe() {
        check_unsafe().unwrap();
    }

    #[test]
    fn binario_da_imagem_perde_so_o_que_nao_carrega() {
        // Cabeçalho ELF64 com um `PT_LOAD` de 16 bytes, seguido de "seções".
        let mut elf = vec![0u8; 64 + 56 + 16];
        elf[..6].copy_from_slice(b"\x7fELF\x02\x01");
        elf[0x20] = 64; // e_phoff
        elf[0x28] = 200; // e_shoff
        elf[0x36] = 56; // e_phentsize
        elf[0x38] = 1; // e_phnum
        elf[0x3c] = 3; // e_shnum
        elf[64] = 1; // p_type
        elf[64 + 8] = 120; // p_offset
        elf[64 + 32] = 16; // p_filesz
        let mut com_depuracao = elf.clone();
        com_depuracao.extend_from_slice(&[0xAA; 500]);
        let cortado = super::loadable_elf(com_depuracao).expect("ELF válido");
        assert_eq!(cortado.len(), elf.len());
        assert_eq!(cortado[0x28..0x30], [0; 8]);
        assert_eq!(cortado[0x3a..0x40], [0; 6]);
        assert!(super::loadable_elf(elf[..100].to_vec()).is_none());
        assert!(super::fits_bootfs(super::BOOTFS_MAX).is_ok());
        assert!(super::fits_bootfs(super::BOOTFS_MAX + 1).is_err());
    }
}
