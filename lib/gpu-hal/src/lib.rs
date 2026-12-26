//! `gpu-hal` (T-710; ADR 0075, itens 1 a 3): a forma "estilo Vulkan" do SDD
//! reduzida ao que o M7 usa. Só o `displayd` a liga ao `DisplayDevice`.
//!
//! - [`Device`]: o que o dispositivo de vídeo oferece (modos, `present`,
//!   eventos). No `displayd` é o cliente do contrato `DisplayDevice`; nos
//!   testes, um dispositivo falso.
//! - [`Buffer`]: pixels `XRGB8888` (quadro) ou `ARGB8888` pré-multiplicado
//!   (superfície, ADR 0075 item 3), com `stride` declarado.
//! - [`Queue::submit`]: executa [`Command`]s (`Fill`, `Copy`, `Blend`,
//!   `Present`) na CPU, em ordem, e devolve uma [`Fence`]. Na v1 a execução é
//!   síncrona, então a fence já nasce sinalizada, salvo perda do dispositivo.
//!
//! Cores são `u32` `0xAARRGGBB`; na memória, little-endian (B, G, R, A).
//! A biblioteca não tem `unsafe` e não aloca.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

/// Retângulo em pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    /// Coluna do canto superior esquerdo.
    pub x: u32,
    /// Linha do canto superior esquerdo.
    pub y: u32,
    /// Largura.
    pub w: u32,
    /// Altura.
    pub h: u32,
}

impl Rect {
    /// Retângulo `x, y, w, h`.
    #[must_use]
    pub const fn new(x: u32, y: u32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }
}

/// Os tamanhos de tela do vídeo 2D, do maior ao menor (ADR 0091, T-872).
pub const SIZES: [(u16, u16); 3] = [(1920, 1080), (1280, 720), (640, 480)];

/// Os tamanhos de [`SIZES`] que cabem numa tela de `width` x `height`, do
/// maior ao menor. O de 640x480 sempre entra: é o mínimo em que o texto da
/// Faixa de Confiança cabe (ADR 0074).
#[must_use]
pub fn fitting_sizes(width: u32, height: u32) -> &'static [(u16, u16)] {
    let first = SIZES
        .iter()
        .position(|&(w, h)| u32::from(w) <= width && u32::from(h) <= height)
        .unwrap_or(SIZES.len() - 1);
    &SIZES[first..]
}

/// Modo de vídeo (`XRGB8888`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    /// Identificador para [`Device::set_mode`].
    pub id: u16,
    /// Largura em pixels.
    pub width: u16,
    /// Altura em pixels.
    pub height: u16,
}

/// Evento do dispositivo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// O modo mudou (ou foi trocado por fora).
    ModeChanged(Mode),
    /// O dispositivo foi perdido (driver reiniciado ou removido).
    Lost,
}

/// Erros do HAL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Retângulo vazio, fora do buffer ou com conta que estoura.
    BadRect,
    /// Modo inexistente.
    BadMode,
    /// Buffer pequeno demais para as dimensões e o `stride`.
    BadBuffer,
    /// Erro de E/S do dispositivo.
    Io,
    /// Dispositivo perdido: a fila só volta com [`Queue::recover`].
    DeviceLost,
}

/// O dispositivo de vídeo visto pelo HAL. Todo método devolve `Error::Io`
/// (ou `BadMode`/`BadRect`) quando o dispositivo recusa.
#[allow(clippy::missing_errors_doc, reason = "erros descritos no tipo")]
pub trait Device {
    /// Quantos modos existem.
    fn mode_count(&mut self) -> Result<u16, Error>;
    /// O modo de `index`.
    fn mode(&mut self, index: u16) -> Result<Mode, Error>;
    /// Troca o modo.
    fn set_mode(&mut self, id: u16) -> Result<(), Error>;
    /// Mostra o retângulo do quadro.
    fn present(&mut self, rect: Rect) -> Result<(), Error>;
    /// Próximo evento pendente, se houver.
    fn poll_event(&mut self) -> Option<Event>;
}

/// Pixels com dimensões e `stride` (bytes por linha).
#[derive(Debug)]
pub struct Buffer<'a> {
    pixels: &'a mut [u8],
    width: u32,
    height: u32,
    stride: u32,
}

impl<'a> Buffer<'a> {
    /// Confere que `pixels` comporta `height` linhas de `stride` bytes e que
    /// `stride` cobre `width` pixels.
    ///
    /// # Errors
    /// [`Error::BadBuffer`] se não couber.
    pub fn new(pixels: &'a mut [u8], width: u32, height: u32, stride: u32) -> Result<Self, Error> {
        check_dims(pixels.len(), width, height, stride)?;
        Ok(Self {
            pixels,
            width,
            height,
            stride,
        })
    }

    /// Largura em pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Altura em pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// O pixel `(x, y)` como `0xAARRGGBB`, ou `None` fora do buffer.
    #[must_use]
    pub fn pixel(&self, x: u32, y: u32) -> Option<u32> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let at = (y * self.stride + x * 4) as usize;
        Some(u32::from_le_bytes(self.pixels[at..at + 4].try_into().ok()?))
    }
}

/// Origem de leitura de `Copy` e `Blend`.
#[derive(Clone, Copy, Debug)]
pub struct Source<'a> {
    /// Pixels.
    pub pixels: &'a [u8],
    /// Largura em pixels.
    pub width: u32,
    /// Altura em pixels.
    pub height: u32,
    /// Bytes por linha.
    pub stride: u32,
}

fn check_dims(len: usize, width: u32, height: u32, stride: u32) -> Result<(), Error> {
    let row = width.checked_mul(4).ok_or(Error::BadBuffer)?;
    if width == 0 || height == 0 || stride < row {
        return Err(Error::BadBuffer);
    }
    let need = u64::from(stride) * u64::from(height - 1) + u64::from(row);
    if need > len as u64 {
        return Err(Error::BadBuffer);
    }
    Ok(())
}

/// Comando da fila.
#[derive(Clone, Copy, Debug)]
pub enum Command<'a> {
    /// Preenche `rect` do quadro com `color` (o alfa é ignorado: o quadro é
    /// `XRGB8888` e fica opaco).
    Fill {
        /// Destino.
        rect: Rect,
        /// `0xAARRGGBB`.
        color: u32,
    },
    /// Copia `src_rect` de `src` para `(dx, dy)` do quadro, sem mistura.
    Copy {
        /// Origem.
        src: Source<'a>,
        /// Parte da origem.
        src_rect: Rect,
        /// Coluna de destino.
        dx: u32,
        /// Linha de destino.
        dy: u32,
    },
    /// Como `Copy`, mas mistura "source over" com a origem `ARGB8888`
    /// pré-multiplicada (ADR 0075, item 3), em sRGB.
    Blend {
        /// Origem.
        src: Source<'a>,
        /// Parte da origem.
        src_rect: Rect,
        /// Coluna de destino.
        dx: u32,
        /// Linha de destino.
        dy: u32,
    },
    /// Mostra `rect` do quadro pelo dispositivo.
    Present(Rect),
}

/// Marca de conclusão de um `submit`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fence(u64);

/// Fila de comandos sobre um quadro e um dispositivo.
#[derive(Debug)]
pub struct Queue<'a, D: Device> {
    device: D,
    frame: Buffer<'a>,
    lost: bool,
    submitted: u64,
    signaled: u64,
}

impl<'a, D: Device> Queue<'a, D> {
    /// Cria a fila; `frame` é o quadro `XRGB8888` do modo atual.
    pub const fn new(device: D, frame: Buffer<'a>) -> Self {
        Self {
            device,
            frame,
            lost: false,
            submitted: 0,
            signaled: 0,
        }
    }

    /// O quadro, para conferência.
    #[must_use]
    pub const fn frame(&self) -> &Buffer<'a> {
        &self.frame
    }

    /// O dispositivo.
    pub const fn device(&mut self) -> &mut D {
        &mut self.device
    }

    /// Executa `commands` em ordem. Para no primeiro erro (os anteriores já
    /// valeram); a fence só é devolvida se tudo deu certo.
    ///
    /// # Errors
    /// [`Error::DeviceLost`] se o dispositivo foi perdido (antes ou durante);
    /// os demais vêm do comando que falhou.
    pub fn submit(&mut self, commands: &[Command<'_>]) -> Result<Fence, Error> {
        self.drain_events();
        if self.lost {
            return Err(Error::DeviceLost);
        }
        for c in commands {
            let r = match *c {
                Command::Fill { rect, color } => self.fill(rect, color),
                Command::Copy {
                    src,
                    src_rect,
                    dx,
                    dy,
                } => self.blit(src, src_rect, dx, dy, false),
                Command::Blend {
                    src,
                    src_rect,
                    dx,
                    dy,
                } => self.blit(src, src_rect, dx, dy, true),
                Command::Present(rect) => {
                    self.clip(rect)?;
                    self.device.present(rect)
                }
            };
            if let Err(e) = r {
                if e == Error::Io {
                    // Falha de E/S do driver: tratada como perda até recover.
                    self.lost = true;
                    return Err(Error::DeviceLost);
                }
                return Err(e);
            }
        }
        self.submitted += 1;
        self.signaled = self.submitted;
        Ok(Fence(self.submitted))
    }

    /// A fence já foi sinalizada? (Síncrona: sim, desde que devolvida.)
    #[must_use]
    pub const fn is_signaled(&self, fence: Fence) -> bool {
        fence.0 <= self.signaled
    }

    /// Há perda de dispositivo registrada?
    #[must_use]
    pub const fn is_lost(&self) -> bool {
        self.lost
    }

    /// Depois de a perda ser resolvida (driver de volta), troca o quadro e
    /// reabre a fila.
    pub fn recover(&mut self, frame: Buffer<'a>) {
        self.frame = frame;
        self.lost = false;
    }

    /// Lê os eventos pendentes do dispositivo; devolve o último modo novo.
    pub fn drain_events(&mut self) -> Option<Mode> {
        let mut mode = None;
        while let Some(e) = self.device.poll_event() {
            match e {
                Event::Lost => self.lost = true,
                Event::ModeChanged(m) => mode = Some(m),
            }
        }
        mode
    }

    fn clip(&self, r: Rect) -> Result<(), Error> {
        let ok = r.w > 0
            && r.h > 0
            && u64::from(r.x) + u64::from(r.w) <= u64::from(self.frame.width)
            && u64::from(r.y) + u64::from(r.h) <= u64::from(self.frame.height);
        if ok { Ok(()) } else { Err(Error::BadRect) }
    }

    fn fill(&mut self, r: Rect, color: u32) -> Result<(), Error> {
        self.clip(r)?;
        let px = (color | 0xff00_0000).to_le_bytes();
        for y in r.y..r.y + r.h {
            let at = (y * self.frame.stride + r.x * 4) as usize;
            for p in self.frame.pixels[at..at + (r.w * 4) as usize].chunks_exact_mut(4) {
                p.copy_from_slice(&px);
            }
        }
        Ok(())
    }

    fn blit(
        &mut self,
        src: Source<'_>,
        sr: Rect,
        dx: u32,
        dy: u32,
        blend: bool,
    ) -> Result<(), Error> {
        check_dims(src.pixels.len(), src.width, src.height, src.stride)?;
        let in_src = sr.w > 0
            && sr.h > 0
            && u64::from(sr.x) + u64::from(sr.w) <= u64::from(src.width)
            && u64::from(sr.y) + u64::from(sr.h) <= u64::from(src.height);
        if !in_src {
            return Err(Error::BadRect);
        }
        self.clip(Rect::new(dx, dy, sr.w, sr.h))?;
        for row in 0..sr.h {
            let s = ((sr.y + row) * src.stride + sr.x * 4) as usize;
            let d = ((dy + row) * self.frame.stride + dx * 4) as usize;
            let n = (sr.w * 4) as usize;
            let (srow, drow) = (&src.pixels[s..s + n], &mut self.frame.pixels[d..d + n]);
            for (sp, dp) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(4)) {
                if blend {
                    over(sp, dp);
                } else {
                    dp.copy_from_slice(sp);
                    dp[3] = 0xff;
                }
            }
        }
        Ok(())
    }
}

/// `x / 255` arredondado.
const fn div255(x: u32) -> u32 {
    let t = x + 128;
    (t + (t >> 8)) >> 8
}

/// Source over com origem pré-multiplicada: `d = s + d * (255 - a) / 255`.
fn over(s: &[u8], d: &mut [u8]) {
    let inv = 255 - u32::from(s[3]);
    for i in 0..3 {
        let v = u32::from(s[i]) + div255(u32::from(d[i]) * inv);
        d[i] = v.min(255) as u8;
    }
    d[3] = 0xff;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        presented: Vec<Rect>,
        events: Vec<Event>,
        fail_io: bool,
    }

    impl Device for Fake {
        fn mode_count(&mut self) -> Result<u16, Error> {
            Ok(1)
        }
        fn mode(&mut self, i: u16) -> Result<Mode, Error> {
            if i == 0 {
                Ok(Mode {
                    id: 0,
                    width: 4,
                    height: 4,
                })
            } else {
                Err(Error::BadMode)
            }
        }
        fn set_mode(&mut self, id: u16) -> Result<(), Error> {
            if id == 0 { Ok(()) } else { Err(Error::BadMode) }
        }
        fn present(&mut self, r: Rect) -> Result<(), Error> {
            if self.fail_io {
                return Err(Error::Io);
            }
            self.presented.push(r);
            Ok(())
        }
        fn poll_event(&mut self) -> Option<Event> {
            if self.events.is_empty() {
                None
            } else {
                Some(self.events.remove(0))
            }
        }
    }

    fn frame(buf: &mut [u8]) -> Buffer<'_> {
        Buffer::new(buf, 4, 4, 16).unwrap()
    }

    #[test]
    fn os_tamanhos_que_cabem_na_tela() {
        assert_eq!(fitting_sizes(1920, 1080), SIZES);
        assert_eq!(fitting_sizes(2560, 1440), SIZES);
        // O padrão do QEMU, 1280x800.
        assert_eq!(fitting_sizes(1280, 800), &SIZES[1..]);
        assert_eq!(fitting_sizes(1280, 720), &SIZES[1..]);
        assert_eq!(fitting_sizes(1920, 1000), &SIZES[1..]);
        assert_eq!(fitting_sizes(1024, 768), &SIZES[2..]);
        // Tela menor que o mínimo, em pé ou sem informação: 640x480.
        assert_eq!(fitting_sizes(320, 200), &SIZES[2..]);
        assert_eq!(fitting_sizes(800, 1280), &SIZES[2..]);
        assert_eq!(fitting_sizes(0, 0), &SIZES[2..]);
    }

    #[test]
    fn cor_solida_e_present() {
        let mut mem = [0u8; 64];
        let mut q = Queue::new(Fake::default(), frame(&mut mem));
        let all = Rect::new(0, 0, 4, 4);
        let f = q
            .submit(&[
                Command::Fill {
                    rect: all,
                    color: 0x0020_80e0,
                },
                Command::Present(all),
            ])
            .unwrap();
        assert!(q.is_signaled(f));
        assert_eq!(q.device().presented, [all]);
        for y in 0..4 {
            for x in 0..4 {
                assert_eq!(q.frame().pixel(x, y), Some(0xff20_80e0));
            }
        }
    }

    #[test]
    fn retangulo_fora_e_recusado() {
        let mut mem = [0u8; 64];
        let mut q = Queue::new(Fake::default(), frame(&mut mem));
        for r in [
            Rect::new(0, 0, 0, 1),
            Rect::new(3, 0, 2, 1),
            Rect::new(u32::MAX, 0, 2, 1),
        ] {
            assert_eq!(
                q.submit(&[Command::Fill { rect: r, color: 0 }])
                    .unwrap_err(),
                Error::BadRect
            );
            assert_eq!(
                q.submit(&[Command::Present(r)]).unwrap_err(),
                Error::BadRect
            );
        }
    }

    #[test]
    fn copy_e_blend() {
        let mut mem = [0u8; 64];
        let mut q = Queue::new(Fake::default(), frame(&mut mem));
        let all = Rect::new(0, 0, 4, 4);
        // Fundo branco; origem 1x1 vermelha com alfa 50 % pré-multiplicada.
        let red_half = [0x00, 0x00, 0x80, 0x80];
        let src = Source {
            pixels: &red_half,
            width: 1,
            height: 1,
            stride: 4,
        };
        q.submit(&[
            Command::Fill {
                rect: all,
                color: 0x00ff_ffff,
            },
            Command::Blend {
                src,
                src_rect: Rect::new(0, 0, 1, 1),
                dx: 1,
                dy: 1,
            },
            Command::Copy {
                src,
                src_rect: Rect::new(0, 0, 1, 1),
                dx: 2,
                dy: 2,
            },
        ])
        .unwrap();
        // 0xff * (255 - 128) / 255 = 127 (+ canais da origem).
        assert_eq!(q.frame().pixel(1, 1), Some(0xffff_7f7f));
        assert_eq!(q.frame().pixel(2, 2), Some(0xff80_0000));
        assert_eq!(q.frame().pixel(0, 0), Some(0xffff_ffff));
    }

    #[test]
    fn blend_opaco_e_transparente() {
        let mut mem = [0u8; 64];
        let mut q = Queue::new(Fake::default(), frame(&mut mem));
        let px = [0x10, 0x20, 0x30, 0xff, 0, 0, 0, 0];
        let src = Source {
            pixels: &px,
            width: 2,
            height: 1,
            stride: 8,
        };
        q.submit(&[
            Command::Fill {
                rect: Rect::new(0, 0, 4, 4),
                color: 0x0001_0203,
            },
            Command::Blend {
                src,
                src_rect: Rect::new(0, 0, 2, 1),
                dx: 0,
                dy: 0,
            },
        ])
        .unwrap();
        assert_eq!(q.frame().pixel(0, 0), Some(0xff30_2010));
        assert_eq!(q.frame().pixel(1, 0), Some(0xff01_0203));
    }

    #[test]
    fn origem_invalida() {
        let mut mem = [0u8; 64];
        let mut q = Queue::new(Fake::default(), frame(&mut mem));
        let px = [0u8; 4];
        let src = Source {
            pixels: &px,
            width: 2,
            height: 1,
            stride: 8,
        };
        let c = Command::Copy {
            src,
            src_rect: Rect::new(0, 0, 1, 1),
            dx: 0,
            dy: 0,
        };
        assert_eq!(q.submit(&[c]).unwrap_err(), Error::BadBuffer);
    }

    #[test]
    fn perda_de_dispositivo_e_recuperacao() {
        let mut mem = [0u8; 64];
        let mut q = Queue::new(Fake::default(), frame(&mut mem));
        q.device().events.push(Event::Lost);
        let c = Command::Present(Rect::new(0, 0, 1, 1));
        assert_eq!(q.submit(&[c]).unwrap_err(), Error::DeviceLost);
        assert!(q.is_lost());
        let mut mem2 = [0u8; 64];
        q.recover(frame(&mut mem2));
        assert!(q.submit(&[c]).is_ok());
    }

    #[test]
    fn io_vira_perda() {
        let mut mem = [0u8; 64];
        let mut q = Queue::new(Fake::default(), frame(&mut mem));
        q.device().fail_io = true;
        let c = Command::Present(Rect::new(0, 0, 1, 1));
        assert_eq!(q.submit(&[c]).unwrap_err(), Error::DeviceLost);
        assert!(q.is_lost());
    }

    #[test]
    fn troca_de_modo_aparece_nos_eventos() {
        let mut mem = [0u8; 64];
        let mut q = Queue::new(Fake::default(), frame(&mut mem));
        let m = Mode {
            id: 0,
            width: 4,
            height: 4,
        };
        q.device().events.push(Event::ModeChanged(m));
        assert_eq!(q.drain_events(), Some(m));
        assert_eq!(q.drain_events(), None);
    }

    #[test]
    fn buffer_invalido() {
        let mut mem = [0u8; 63];
        assert_eq!(
            Buffer::new(&mut mem, 4, 4, 16).unwrap_err(),
            Error::BadBuffer
        );
        let mut mem = [0u8; 64];
        assert_eq!(
            Buffer::new(&mut mem, 4, 4, 12).unwrap_err(),
            Error::BadBuffer
        );
        assert_eq!(
            Buffer::new(&mut mem, 0, 4, 16).unwrap_err(),
            Error::BadBuffer
        );
    }
}
