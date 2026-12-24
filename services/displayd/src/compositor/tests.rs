use super::*;
use crate::faixa::{ARM_NS, Kind};
use gpu_hal::{Buffer, Device, Error as HalError, Event, Mode, Queue, Rect};

/// Dispositivo falso: só registra o que foi mostrado.
#[derive(Default)]
struct Fake {
    presented: Vec<Rect>,
}

impl Device for Fake {
    fn mode_count(&mut self) -> Result<u16, HalError> {
        Ok(1)
    }
    fn mode(&mut self, _: u16) -> Result<Mode, HalError> {
        Ok(Mode {
            id: 0,
            width: 64,
            height: 64,
        })
    }
    fn set_mode(&mut self, _: u16) -> Result<(), HalError> {
        Ok(())
    }
    fn present(&mut self, r: Rect) -> Result<(), HalError> {
        self.presented.push(r);
        Ok(())
    }
    fn poll_event(&mut self) -> Option<Event> {
        None
    }
}

const CURSOR_TIP: u32 = 0xff00_0000;

#[test]
fn cursor_aparece_anda_e_some() {
    let mut c = Compositor::new(64, 64);
    let mut frame = vec![0; 256 * 64];
    add(&mut c, A, Role::App, 64, 36, RED);
    compose(&mut c, &mut frame);
    c.set_cursor(Some((10, 40)));
    let (signals, shown) = compose(&mut c, &mut frame);
    assert!(signals.owners().is_empty() && !shown.is_empty());
    assert_eq!(px(&frame, 10, 40), CURSOR_TIP);
    // Transparente à direita da ponta.
    assert_eq!(px(&frame, 14, 40), RED);
    c.set_cursor(Some((30, 40)));
    compose(&mut c, &mut frame);
    assert_eq!(px(&frame, 10, 40), RED);
    assert_eq!(px(&frame, 30, 40), CURSOR_TIP);
    // Parado não há o que compor.
    c.set_cursor(Some((30, 40)));
    assert!(!c.pending());
    c.set_cursor(None);
    compose(&mut c, &mut frame);
    assert_eq!(px(&frame, 30, 40), RED);
}

#[test]
fn cursor_nunca_cobre_a_faixa() {
    let mut c: Compositor<Vec<u8>> = Compositor::new(64, 64);
    let mut frame = vec![0; 256 * 64];
    compose(&mut c, &mut frame);
    let clean = frame.clone();
    c.set_cursor(Some((10, STRIP_HEIGHT - 5)));
    compose(&mut c, &mut frame);
    let strip = STRIP_HEIGHT as usize * 256;
    assert!(frame[..strip] == clean[..strip]);
    // A parte que passa da faixa aparece.
    assert!(frame[strip..] != clean[strip..]);
}

#[test]
fn cursor_fica_por_baixo_do_pedido_aberto() {
    let mut c: Compositor<Vec<u8>> = Compositor::new(640, 480);
    let mut strip = Strip::new(640, 480);
    strip
        .request(A, "pedinte", Kind::Confirm, "apagar")
        .unwrap();
    let mut frame = vec![0; 640 * 4 * 480];
    let mut compose = |c: &mut Compositor<Vec<u8>>, frame: &mut [u8]| {
        let fb = Buffer::new(frame, 640, 480, 640 * 4).unwrap();
        let mut q = Queue::new(Fake::default(), fb);
        c.compose(&mut q, &mut strip).unwrap();
        strip.height() as usize * 640 * 4
    };
    let end = compose(&mut c, &mut frame);
    let clean = frame.clone();
    c.set_cursor(Some((320, 100)));
    compose(&mut c, &mut frame);
    assert!(frame[..end] == clean[..end]);
}

const RED: u32 = 0xffff_0000;
const GREEN: u32 = 0xff00_ff00;
const BLUE: u32 = 0xff00_00ff;
const A: u64 = (1 << 32) | 7;
const B: u64 = (1 << 32) | 8;

fn solid(w: u32, h: u32, argb: u32) -> Vec<u8> {
    argb.to_le_bytes().repeat((w * h) as usize)
}

fn spec(role: Role, w: u32, h: u32) -> Spec {
    Spec {
        role,
        width: w,
        height: h,
        stride: (w * 4).next_multiple_of(16),
    }
}

fn add(c: &mut Compositor<Vec<u8>>, owner: u64, role: Role, w: u32, h: u32, argb: u32) -> u32 {
    let s = spec(role, w, h);
    let slot = c.reserve(owner, &s).unwrap();
    let id = c.insert(slot, owner, s, solid(w, h, argb));
    c.present(owner, id, &[]).unwrap();
    id
}

/// Compõe num quadro 64x64 e devolve o quadro e os retângulos mostrados.
fn compose(c: &mut Compositor<Vec<u8>>, frame: &mut [u8]) -> (Signals, Vec<Rect>) {
    compose_with(c, &mut Strip::new(64, 64), frame)
}

fn compose_with(
    c: &mut Compositor<Vec<u8>>,
    strip: &mut Strip,
    frame: &mut [u8],
) -> (Signals, Vec<Rect>) {
    let fb = Buffer::new(frame, 64, 64, 256).unwrap();
    let mut q = Queue::new(Fake::default(), fb);
    let s = c.compose(&mut q, strip).unwrap();
    let shown = core::mem::take(&mut q.device().presented);
    (s, shown)
}

fn px(frame: &[u8], x: usize, y: usize) -> u32 {
    let at = y * 256 + x * 4;
    u32::from_le_bytes(frame[at..at + 4].try_into().unwrap())
}

#[test]
fn dois_clientes_compostos_abaixo_da_faixa() {
    let mut c = Compositor::new(64, 64);
    let mut f = vec![0; 64 * 256];
    // O app é criado antes do shell: a camada, não a ordem, decide.
    add(&mut c, A, Role::App, 32, 16, RED);
    add(&mut c, B, Role::Shell, 64, 36, BLUE);
    add(&mut c, B, Role::Overlay, 16, 8, GREEN);
    let (signals, _) = compose(&mut c, &mut f);
    assert_eq!(px(&f, 0, 0), STRIP_COLOR);
    assert_eq!(px(&f, 63, 27), STRIP_COLOR);
    assert_eq!(px(&f, 0, 28), RED);
    assert_eq!(px(&f, 31, 43), RED);
    assert_eq!(px(&f, 32, 28), BLUE);
    assert_eq!(px(&f, 0, 44), BLUE);
    assert_eq!(px(&f, 48, 56), GREEN);
    assert_eq!(px(&f, 63, 63), GREEN);
    assert_eq!(px(&f, 47, 63), BLUE);
    assert_eq!(signals.owners(), &[A, B]);
}

#[test]
fn nenhum_pixel_de_cliente_chega_a_faixa() {
    let mut c = Compositor::new(64, 64);
    let mut f = vec![0; 64 * 256];
    // Maiores que a tela, nas três camadas.
    for role in [Role::Shell, Role::App, Role::Overlay] {
        add(&mut c, A, role, 100, 100, RED);
    }
    compose(&mut c, &mut f);
    let end = STRIP_HEIGHT as usize * 256;
    assert!(f[..end] == *Strip::new(64, 64).band(0, STRIP_HEIGHT));
    assert_eq!(px(&f, 0, 28), RED);
}

#[test]
fn so_compoe_o_dano() {
    let mut c = Compositor::new(64, 64);
    let mut f = vec![0; 64 * 256];
    let id = add(&mut c, A, Role::App, 32, 16, RED);
    compose(&mut c, &mut f);
    // Sem dano: nada é composto nem mostrado.
    let (signals, shown) = compose(&mut c, &mut f);
    assert!(shown.is_empty() && signals.owners().is_empty());
    // Dano em coordenadas da superfície, recortado nela.
    c.present(A, id, &[Rect::new(2, 3, 100, 4)]).unwrap();
    assert!(c.pending());
    let (signals, shown) = compose(&mut c, &mut f);
    assert_eq!(shown, vec![Rect::new(2, 31, 30, 4)]);
    assert_eq!(signals.owners(), &[A]);
    assert!(!c.pending());
}

#[test]
fn invalidar_redesenha_a_tela_toda() {
    let mut c = Compositor::<Vec<u8>>::new(64, 64);
    let mut f = vec![0; 64 * 256];
    c.invalidate();
    let (_, shown) = compose(&mut c, &mut f);
    assert_eq!(shown, vec![Rect::new(0, 0, 64, 64)]);
    assert_eq!(px(&f, 5, 0), STRIP_COLOR);
    assert_eq!(px(&f, 5, 40), BACKGROUND);
}

#[test]
fn destruir_apaga_a_area() {
    let mut c = Compositor::new(64, 64);
    let mut f = vec![0; 64 * 256];
    let id = add(&mut c, A, Role::App, 32, 16, RED);
    compose(&mut c, &mut f);
    assert_eq!(c.destroy(B, id), Err(Error::BadSurface));
    c.destroy(A, id).unwrap();
    compose(&mut c, &mut f);
    assert_eq!(px(&f, 0, 28), BACKGROUND);
}

#[test]
fn superficie_de_outro_cliente_e_recusada() {
    let mut c = Compositor::new(64, 64);
    let id = add(&mut c, A, Role::App, 8, 8, RED);
    assert_eq!(c.present(B, id, &[]), Err(Error::BadSurface));
    assert_eq!(c.present(A, id + 1, &[]), Err(Error::BadSurface));
    let many = [Rect::new(0, 0, 1, 1); MAX_DAMAGE + 1];
    assert_eq!(c.present(A, id, &many), Err(Error::Limit));
}

#[test]
fn geometria_invalida_e_recusada() {
    let c = Compositor::<Vec<u8>>::new(64, 64);
    let bad = |width, height, stride| {
        c.reserve(
            A,
            &Spec {
                role: Role::App,
                width,
                height,
                stride,
            },
        )
    };
    assert_eq!(bad(0, 8, 32), Err(Error::BadBuffer));
    assert_eq!(bad(8, 0, 32), Err(Error::BadBuffer));
    assert_eq!(bad(8, 8, 16), Err(Error::BadBuffer));
    assert_eq!(bad(8, 8, 36), Err(Error::BadBuffer));
    assert_eq!(bad(4097, 8, 4097 * 4 + 12), Err(Error::BadBuffer));
    assert_eq!(bad(8, 4097, 32), Err(Error::BadBuffer));
    assert_eq!(bad(8, 8, MAX_SIDE * 4 + 16), Err(Error::BadBuffer));
    assert!(bad(MAX_SIDE, MAX_SIDE, MAX_SIDE * 4).is_ok());
}

#[test]
fn limites_de_clientes_e_superficies() {
    let mut c = Compositor::new(64, 64);
    for _ in 0..MAX_PER_CLIENT {
        add(&mut c, A, Role::App, 4, 4, RED);
    }
    assert_eq!(c.reserve(A, &spec(Role::App, 4, 4)), Err(Error::Limit));
    for i in 1..MAX_CLIENTS as u64 {
        add(&mut c, A + i, Role::App, 4, 4, RED);
    }
    let ninth = A + MAX_CLIENTS as u64;
    assert_eq!(c.reserve(ninth, &spec(Role::App, 4, 4)), Err(Error::Limit));
}

#[test]
fn nova_geracao_solta_as_superficies_do_cliente_morto() {
    let mut c = Compositor::new(64, 64);
    let mut f = vec![0; 64 * 256];
    add(&mut c, A, Role::App, 32, 16, RED);
    add(&mut c, B, Role::App, 8, 8, GREEN);
    compose(&mut c, &mut f);
    let reborn = (2 << 32) | (A & 0xffff_ffff);
    assert_eq!(c.reap(A), 0);
    assert_eq!(c.reap(reborn), 1);
    compose(&mut c, &mut f);
    assert_eq!(px(&f, 20, 28), BACKGROUND);
    assert_eq!(px(&f, 0, 28), GREEN);
}

#[test]
fn alfa_pre_multiplicado_mistura_com_o_fundo() {
    let mut c = Compositor::new(64, 64);
    let mut f = vec![0; 64 * 256];
    add(&mut c, A, Role::App, 8, 8, 0x0000_0000);
    compose(&mut c, &mut f);
    assert_eq!(px(&f, 0, 28), BACKGROUND);
}

#[test]
fn present_sem_area_visivel_tambem_libera_o_buffer() {
    let mut c = Compositor::new(64, 64);
    let mut f = vec![0; 64 * 256];
    let id = add(&mut c, A, Role::App, 32, 16, RED);
    compose(&mut c, &mut f);
    // Dano fora da superfície: nada a desenhar, mas o cliente espera o sinal.
    c.present(A, id, &[Rect::new(40, 40, 4, 4)]).unwrap();
    assert!(c.pending());
    let (signals, shown) = compose(&mut c, &mut f);
    assert!(shown.is_empty());
    assert_eq!(signals.owners(), &[A]);
    assert!(!c.pending());
}

/// Uma tela de 640x480 em que um cliente cobre tudo de vermelho, com um
/// pedido aberto na faixa; devolve o quadro.
fn asked(strip: &mut Strip) -> Vec<u8> {
    let mut c = Compositor::new(640, 480);
    for role in [Role::Shell, Role::App, Role::Overlay] {
        add(&mut c, A, role, 640, 480, RED);
    }
    strip
        .request(B, "ai-exec", Kind::Confirm, "Apagar 3 arquivos")
        .unwrap();
    let mut frame = vec![0; 640 * 480 * 4];
    let fb = Buffer::new(&mut frame, 640, 480, 640 * 4).unwrap();
    c.compose(&mut Queue::new(Fake::default(), fb), strip)
        .unwrap();
    frame
}

#[test]
fn pedido_aberto_cobre_e_escurece_os_clientes() {
    let mut strip = Strip::new(640, 480);
    let frame = asked(&mut strip);
    let (row, height) = (640 * 4, strip.height());
    assert!(height > STRIP_HEIGHT);
    for y in 0..height {
        let at = y as usize * row;
        assert!(frame[at..at + row] == *strip.band(y, 1), "linha {y}");
    }
    // Todo o resto é o vermelho do cliente escurecido por igual.
    let rest: Vec<u32> = frame[height as usize * row..]
        .chunks(4)
        .map(|p| u32::from_le_bytes(p.try_into().unwrap()))
        .collect();
    assert_eq!(rest[0], 0xff5f_0000);
    assert!(rest.iter().all(|&p| p == rest[0]));
}

#[test]
fn respondido_o_pedido_a_tela_volta() {
    let mut c = Compositor::new(640, 480);
    let mut strip = Strip::new(640, 480);
    let mut frame = vec![0; 640 * 480 * 4];
    let mut draw = |c: &mut Compositor<Vec<u8>>, strip: &mut Strip| {
        let fb = Buffer::new(&mut frame, 640, 480, 640 * 4).unwrap();
        c.compose(&mut Queue::new(Fake::default(), fb), strip)
            .unwrap();
        frame.clone()
    };
    add(&mut c, A, Role::App, 640, 452, RED);
    let before = draw(&mut c, &mut strip);
    strip.request(B, "x", Kind::Alert, "y").unwrap();
    assert!(draw(&mut c, &mut strip) != before);
    strip.shown(0);
    assert_eq!(strip.key(0x1c, true, ARM_NS), Some(B));
    assert!(draw(&mut c, &mut strip) == before);
}

#[test]
fn a_hora_redesenha_so_a_faixa() {
    let mut c = Compositor::new(64, 64);
    let mut strip = Strip::new(64, 64);
    let mut f = vec![0; 64 * 256];
    compose_with(&mut c, &mut strip, &mut f);
    strip.set_minute(Some(1));
    let (_, shown) = compose_with(&mut c, &mut strip, &mut f);
    assert_eq!(shown, vec![Rect::new(0, 0, 64, STRIP_HEIGHT)]);
}
