//! `BootInfo` v2: o que o `optboot` entrega ao kernel (SDD v1.0, seção 5.2).
//!
//! O `optboot` não é trocado junto com o sistema, então a estrutura é um
//! contrato entre versões diferentes (ADR 0057, item 9): só cresce pelo fim,
//! nenhum campo muda de lugar ou de sentido, e o kernel aceita um `optboot`
//! mais novo que ele.
//!
//! Tudo é `#[repr(C)]` e só usa inteiros e ponteiros crus, porque a estrutura
//! atravessa a fronteira entre dois binários (`x86_64-unknown-uefi` e
//! `x86_64-unknown-none`). Campos opcionais usam zero como "ausente", e os
//! métodos devolvem `Option`.
//!
//! Os ponteiros (`memory_map`) e o endereço da própria `BootInfo` são endereços
//! virtuais no mapa direto da memória física, que começa em
//! [`BootInfo::direct_map_base`] (ADR 0026), válidos depois que o kernel
//! desfizer o mapa de identidade temporário.

use crate::UnknownValue;

/// `"OPTIMUS!"` em ASCII, lido como `u64` big-endian.
pub const BOOT_MAGIC: u64 = 0x4F50_5449_4D55_5321;
/// Versão desta estrutura.
pub const BOOT_VERSION: u32 = 2;
/// [`BootInfo::slot`]: a partição `sys-a`.
pub const SLOT_A: u32 = 1;
/// [`BootInfo::slot`]: a partição `sys-b`.
pub const SLOT_B: u32 = 2;
/// Bit de [`BootInfo::boot_flags`]: boot de prova, de um slot ainda não
/// confirmado.
pub const BOOT_TRIAL: u32 = 1;
/// Bit da `kernel:boot` (ADR 0057, item 10): o boot deu certo, e o prazo do
/// boot de prova deixa de valer.
pub const BOOT_CONFIRMED: u64 = 1;
/// Bit da `kernel:boot`: reiniciar a máquina já.
pub const BOOT_REBOOT: u64 = 2;
/// Tamanho máximo da linha de comando do kernel, em bytes.
pub const CMDLINE_MAX: usize = 1024;
/// Bytes da semente inicial do CSPRNG.
pub const RNG_SEED_LEN: usize = 64;
/// Início da faixa onde o mapa direto da memória física pode ficar (seção
/// 6.4; ADR 0026).
pub const DIRECT_MAP_START: u64 = 0xffff_8000_0000_0000;
/// Fim (exclusivo) da faixa do mapa direto: começam aí os objetos do kernel.
pub const DIRECT_MAP_END: u64 = 0xffff_c000_0000_0000;
/// Passo do deslocamento aleatório do mapa direto: 1 GiB (ADR 0026).
pub const DIRECT_MAP_ALIGN: u64 = 1 << 30;

/// Posições possíveis do mapa direto para `limit` bytes de memória física:
/// toda base alinhada a [`DIRECT_MAP_ALIGN`] com `[base, base + limit)` dentro
/// da faixa. `limit` é arredondado para 1 GiB; zero se não couber.
#[must_use]
pub const fn direct_map_slots(limit: u64) -> u64 {
    let span = DIRECT_MAP_END - DIRECT_MAP_START;
    let Some(limit) = limit.checked_next_multiple_of(DIRECT_MAP_ALIGN) else {
        return 0;
    };
    if limit > span {
        0
    } else {
        (span - limit) / DIRECT_MAP_ALIGN + 1
    }
}

/// Base do mapa direto sorteada com `random` para `limit` bytes de memória
/// física (ADR 0026); `None` se a memória não couber na faixa.
#[must_use]
pub const fn choose_direct_map_base(random: u64, limit: u64) -> Option<u64> {
    let slots = direct_map_slots(limit);
    if slots == 0 {
        return None;
    }
    Some(DIRECT_MAP_START + (random % slots) * DIRECT_MAP_ALIGN)
}

/// `base` é uma base válida de mapa direto para `limit` bytes: alinhada a
/// 1 GiB e com o mapa inteiro dentro da faixa.
#[must_use]
pub const fn direct_map_base_valid(base: u64, limit: u64) -> bool {
    base >= DIRECT_MAP_START
        && base.is_multiple_of(DIRECT_MAP_ALIGN)
        && (base - DIRECT_MAP_START) / DIRECT_MAP_ALIGN < direct_map_slots(limit)
}
/// Endereço de ligação da imagem do kernel, antes do deslocamento de KASLR.
pub const KERNEL_LINK_BASE: u64 = 0xffff_ffff_8000_0000;

abi_enum! {
/// Tipo normalizado de uma faixa de memória física.
pub enum MemKind: u32, raw(n) => u64::from(n);
    Usable = 0 => "RAM livre para o alocador de frames.",
    Reserved = 1 => "Não usar: firmware, runtime services, memória com defeito.",
    Acpi = 2 => "Tabelas ACPI e memória NVS do firmware.",
    Mmio = 3 => "E/S mapeada em memória.",
    Bootfs = 4 => "Imagem do bootfs (seção 5.3).",
    Kernel = 5 => "Imagem, pilha, tabelas de página e `BootInfo` do kernel.",
}

/// Faixa de memória física `[base, base + len)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MemRegion {
    /// Primeiro endereço físico.
    pub base: u64,
    /// Tamanho em bytes.
    pub len: u64,
    /// Valor de [`MemKind`]; use [`MemRegion::kind`].
    pub kind: u32,
    /// Sempre zero.
    pub reserved: u32,
}

impl MemRegion {
    /// Faixa nova do tipo `kind`.
    #[must_use]
    pub const fn new(base: u64, len: u64, kind: MemKind) -> Self {
        Self {
            base,
            len,
            kind: kind.number(),
            reserved: 0,
        }
    }

    /// Tipo da faixa; valores desconhecidos contam como reservados.
    #[must_use]
    pub fn kind(&self) -> MemKind {
        MemKind::try_from(u64::from(self.kind)).unwrap_or(MemKind::Reserved)
    }

    /// Fim exclusivo da faixa (satura em `u64::MAX`).
    #[must_use]
    pub const fn end(&self) -> u64 {
        self.base.saturating_add(self.len)
    }
}

/// Ordena por base e funde faixas vizinhas do mesmo tipo; devolve quantas sobram.
///
/// Faixas vazias são descartadas. Faixas sobrepostas não são corrigidas: o
/// firmware não as produz, e o kernel recusa o mapa se encontrar alguma.
pub fn normalize(regions: &mut [MemRegion]) -> usize {
    // Ordenação por inserção: sem alocação e com poucas centenas de faixas.
    for i in 1..regions.len() {
        let mut j = i;
        while j > 0 && regions[j - 1].base > regions[j].base {
            regions.swap(j - 1, j);
            j -= 1;
        }
    }
    let mut out = 0;
    for i in 0..regions.len() {
        let r = regions[i];
        if r.len == 0 {
            continue;
        }
        if out > 0 && regions[out - 1].kind == r.kind && regions[out - 1].end() == r.base {
            regions[out - 1].len += r.len;
        } else {
            regions[out] = r;
            out += 1;
        }
    }
    out
}

/// Formato dos pixels do framebuffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum PixelFormat {
    /// Byte 0 vermelho, 1 verde, 2 azul, 3 reservado.
    Rgb = 0,
    /// Byte 0 azul, 1 verde, 2 vermelho, 3 reservado.
    Bgr = 1,
}

/// Framebuffer linear deixado pelo GOP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Framebuffer {
    /// Endereço físico; zero significa "sem framebuffer".
    pub base: u64,
    /// Tamanho em bytes.
    pub size: u64,
    /// Largura visível, em pixels.
    pub width: u32,
    /// Altura visível, em pixels.
    pub height: u32,
    /// Pixels por linha (≥ `width`).
    pub stride: u32,
    /// Valor de [`PixelFormat`].
    pub format: u32,
}

/// Região física opcional; `len == 0` significa ausente.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct PhysRange {
    /// Endereço físico inicial.
    pub base: u64,
    /// Tamanho em bytes.
    pub len: u64,
}

/// De onde o sistema partiu (ADR 0057, item 9): o que os serviços leem por
/// `sys_info` com [`SYS_INFO_BOOT`](crate::sched::SYS_INFO_BOOT).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BootOrigin {
    /// [`SLOT_A`], [`SLOT_B`] ou zero na imagem de desenvolvimento, que não
    /// vem de um slot.
    pub slot: u32,
    /// O slot ainda não foi confirmado.
    pub trial: bool,
    /// Número do boot; zero sem slot.
    pub number: u64,
    /// Versão do `optboot`.
    pub optboot: u32,
}

impl BootOrigin {
    /// O sistema partiu de um slot, e não da imagem de desenvolvimento.
    #[must_use]
    pub const fn by_slot(&self) -> bool {
        self.slot != 0
    }

    /// As três palavras de `sys_info`: slot e, no bit 32, a prova; número do
    /// boot; versão do `optboot`.
    #[must_use]
    pub const fn to_words(&self) -> [u64; 3] {
        [
            self.slot as u64 | (self.trial as u64) << 32,
            self.number,
            self.optboot as u64,
        ]
    }

    /// O inverso de [`Self::to_words`].
    #[must_use]
    #[allow(clippy::cast_possible_truncation, reason = "metades de 32 bits")]
    pub const fn from_words(w: [u64; 3]) -> Self {
        Self {
            slot: w[0] as u32,
            trial: w[0] & 1 << 32 != 0,
            number: w[1],
            optboot: w[2] as u32,
        }
    }
}

/// `BootInfo` v2 (tabela 5.2 e ADR 0057, item 9).
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct BootInfo {
    /// Sempre [`BOOT_MAGIC`].
    pub magic: u64,
    /// [`BOOT_VERSION`] de quem a preencheu.
    pub version: u32,
    /// Sempre zero.
    pub reserved: u32,
    /// Endereço virtual (mapa direto) do vetor de [`MemRegion`], já normalizado.
    pub memory_map: *const MemRegion,
    /// Quantidade de faixas em `memory_map`.
    pub memory_map_len: u64,
    /// Framebuffer do GOP; `base == 0` se não houver.
    pub framebuffer: Framebuffer,
    /// Endereço físico do RSDP da ACPI 2.0; zero se não houver.
    pub acpi_rsdp: u64,
    /// Imagem do bootfs; vazia até T-211.
    pub bootfs: PhysRange,
    /// Bytes da linha de comando (UTF-8, sem terminador).
    pub cmdline: [u8; CMDLINE_MAX],
    /// Quantos bytes de `cmdline` valem.
    pub cmdline_len: u64,
    /// Semente inicial do CSPRNG.
    pub rng_seed: [u8; RNG_SEED_LEN],
    /// Deslocamento de KASLR somado ao endereço de ligação do kernel.
    pub kaslr_slide: u64,
    /// Endereço virtual onde o optboot mapeou o endereço físico 0 (ADR 0026).
    pub direct_map_base: u64,
    /// Log de medições do TPM; vazio enquanto não houver medição (seção 5.1).
    pub tpm_event_log: PhysRange,
    /// Instante da entrega ao kernel, em ns desde o reset da CPU.
    pub boot_time_ns: u64,
    /// Hora de parede do RTC (UEFI `GetTime`) em ns Unix UTC; 0 se a
    /// leitura falhou (ADR 0037, item 1).
    pub wall_unix_ns: i64,
    /// Instante da leitura de [`Self::wall_unix_ns`], em ns desde o reset
    /// da CPU (a mesma base de [`Self::boot_time_ns`]).
    pub wall_tsc_ns: u64,
    /// Slot de onde o sistema partiu: [`SLOT_A`], [`SLOT_B`] ou zero (v2).
    pub slot: u32,
    /// [`BOOT_TRIAL`]; os outros bits são zero (v2).
    pub boot_flags: u32,
    /// Número deste boot, contado pelo `optboot`; zero sem slot (v2).
    pub boot_number: u64,
    /// Versão do `optboot` (v2).
    pub optboot_version: u32,
    /// Sempre zero (v2).
    pub reserved2: u32,
}

impl BootInfo {
    /// `BootInfo` vazia, com magic e versão corretos.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            magic: BOOT_MAGIC,
            version: BOOT_VERSION,
            reserved: 0,
            memory_map: core::ptr::null(),
            memory_map_len: 0,
            framebuffer: Framebuffer {
                base: 0,
                size: 0,
                width: 0,
                height: 0,
                stride: 0,
                format: 0,
            },
            acpi_rsdp: 0,
            bootfs: PhysRange { base: 0, len: 0 },
            cmdline: [0; CMDLINE_MAX],
            cmdline_len: 0,
            rng_seed: [0; RNG_SEED_LEN],
            kaslr_slide: 0,
            direct_map_base: DIRECT_MAP_START,
            tpm_event_log: PhysRange { base: 0, len: 0 },
            boot_time_ns: 0,
            wall_unix_ns: 0,
            wall_tsc_ns: 0,
            slot: 0,
            boot_flags: 0,
            boot_number: 0,
            optboot_version: 0,
            reserved2: 0,
        }
    }

    /// O magic confere e quem a preencheu conhece ao menos os campos desta
    /// versão.
    #[must_use]
    pub const fn is_valid(&self) -> bool {
        self.magic == BOOT_MAGIC && self.version >= BOOT_VERSION
    }

    /// De onde o sistema partiu.
    #[must_use]
    pub const fn origin(&self) -> BootOrigin {
        BootOrigin {
            slot: self.slot,
            trial: self.boot_flags & BOOT_TRIAL != 0,
            number: self.boot_number,
            optboot: self.optboot_version,
        }
    }

    /// Framebuffer, se o GOP existir.
    #[must_use]
    pub const fn framebuffer(&self) -> Option<&Framebuffer> {
        if self.framebuffer.base == 0 {
            None
        } else {
            Some(&self.framebuffer)
        }
    }

    /// RSDP da ACPI, se houver.
    #[must_use]
    pub const fn acpi_rsdp(&self) -> Option<u64> {
        if self.acpi_rsdp == 0 {
            None
        } else {
            Some(self.acpi_rsdp)
        }
    }

    /// Linha de comando; `None` se não for UTF-8 ou se o tamanho for inválido.
    #[must_use]
    pub fn cmdline(&self) -> Option<&str> {
        let len = usize::try_from(self.cmdline_len).ok()?;
        core::str::from_utf8(self.cmdline.get(..len)?).ok()
    }

    /// Copia `text` para `cmdline`, truncando em [`CMDLINE_MAX`] bytes sem
    /// cortar um caractere ao meio.
    pub fn set_cmdline(&mut self, text: &str) {
        let mut len = text.len().min(CMDLINE_MAX);
        while !text.is_char_boundary(len) {
            len -= 1;
        }
        self.cmdline[..len].copy_from_slice(&text.as_bytes()[..len]);
        self.cmdline_len = len as u64;
    }
}

/// `EFI_TIME.TimeZone` sem fuso: o RTC guarda UTC (ADR 0037, item 1).
pub const EFI_UNSPECIFIED_TIMEZONE: i16 = 0x07FF;
/// `EFI_TIME.Daylight`: a hora já está no horário de verão.
pub const EFI_TIME_IN_DAYLIGHT: u8 = 0x02;

/// Campos de `EFI_TIME` usados na conversão.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EfiTime {
    /// 1900 a 9999.
    pub year: u16,
    /// 1 a 12.
    pub month: u8,
    /// 1 a 31.
    pub day: u8,
    /// 0 a 23.
    pub hour: u8,
    /// 0 a 59.
    pub minute: u8,
    /// 0 a 59.
    pub second: u8,
    /// 0 a 999 999 999.
    pub nanosecond: u32,
    /// Minutos de -1440 a 1440, ou [`EFI_UNSPECIFIED_TIMEZONE`].
    pub time_zone: i16,
    /// Bits de horário de verão.
    pub daylight: u8,
}

/// Dias desde 1970-01-01 da data civil (algoritmo de Howard Hinnant).
const fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

impl EfiTime {
    /// Hora em ns Unix UTC; `None` para campo fora do domínio ou antes de
    /// 1970.
    ///
    /// Sinal do fuso, conferido na T-358: a especificação UEFI define
    /// `hora local = UTC - TimeZone` (o EDK2 grava `TimeZone = 300` para
    /// UTC-5), então `UTC = local + TimeZone`. Com `EFI_TIME_IN_DAYLIGHT`
    /// a hora local está uma hora à frente e a hora é descontada. Sem fuso
    /// ([`EFI_UNSPECIFIED_TIMEZONE`]) o RTC guarda UTC.
    #[must_use]
    pub const fn to_unix_ns(&self) -> Option<i64> {
        let ok = self.year >= 1970
            && self.month >= 1
            && self.month <= 12
            && self.day >= 1
            && self.day <= 31
            && self.hour < 24
            && self.minute < 60
            && self.second < 60
            && self.nanosecond < 1_000_000_000
            && (self.time_zone == EFI_UNSPECIFIED_TIMEZONE
                || (self.time_zone >= -1440 && self.time_zone <= 1440));
        if !ok {
            return None;
        }
        let days = days_from_civil(self.year as i64, self.month as i64, self.day as i64);
        let mut secs =
            days * 86_400 + self.hour as i64 * 3600 + self.minute as i64 * 60 + self.second as i64;
        if self.time_zone != EFI_UNSPECIFIED_TIMEZONE {
            secs += self.time_zone as i64 * 60;
            if self.daylight & EFI_TIME_IN_DAYLIGHT != 0 {
                secs -= 3600;
            }
        }
        if secs < 0 {
            return None;
        }
        Some(secs * 1_000_000_000 + self.nanosecond as i64)
    }
}

#[cfg(test)]
mod tests;
