use gpu_hal::Rect;
use oinput::client::Input;
use oinput::{Event, Polled};

use super::{Routed, Router};
use crate::compositor::{Compositor, Role, Spec};

const COCKPIT: u64 = 1;
const APP: u64 = 2;

fn surface(c: &mut Compositor<Vec<u8>>, owner: u64, role: Role, width: u32, height: u32) -> u32 {
    let spec = Spec {
        role,
        width,
        height,
        stride: width * 4,
    };
    let slot = c.reserve(owner, &spec).unwrap();
    let id = c.insert(slot, owner, spec, vec![0; (width * height * 4) as usize]);
    c.present(owner, id, &[Rect::new(0, 0, width, height)])
        .unwrap();
    id
}

/// Tela 64x64: `shell` na área toda, um app de 32x16 no canto de cima e um
/// `overlay` do cockpit de 16x8 no de baixo.
fn screen() -> (Compositor<Vec<u8>>, Router) {
    let mut c = Compositor::new(64, 64);
    surface(&mut c, COCKPIT, Role::Shell, 64, 36);
    surface(&mut c, APP, Role::App, 32, 16);
    surface(&mut c, COCKPIT, Role::Overlay, 16, 8);
    (c, Router::new(64, 64))
}

fn key(code: u16) -> Polled {
    Polled::Event(Event::Key {
        code,
        pressed: true,
    })
}

fn mouse(dx: i16, dy: i16, buttons: u8) -> Polled {
    Polled::Event(Event::Pointer { dx, dy, buttons })
}

fn to(owner: u64, code: u16) -> Routed {
    Routed::Client {
        owner,
        input: Input::Key {
            code,
            pressed: true,
        },
    }
}

#[test]
fn tecla_vai_so_ao_foco() {
    let (c, mut r) = screen();
    // Sem escolha, é da `shell`: um app novo não rouba o foco.
    assert_eq!(r.route(&c, key(30)), to(COCKPIT, 30));
    assert!(r.focus_role(&c, Role::App));
    assert_eq!(r.route(&c, key(48)), to(APP, 48));
}

#[test]
fn clique_muda_o_foco_e_da_posicao_local() {
    let (c, mut r) = screen();
    // Do centro (32, 32) para (5, 30): dentro do app (28..44).
    let moved = r.route(&c, mouse(-27, 2, 0));
    assert_eq!(
        moved,
        Routed::Client {
            owner: COCKPIT,
            input: Input::Pointer {
                x: 5,
                y: 2,
                buttons: 0
            }
        }
    );
    let click = r.route(&c, mouse(0, 0, 1));
    assert_eq!(
        click,
        Routed::Client {
            owner: APP,
            input: Input::Pointer {
                x: 5,
                y: 2,
                buttons: 1
            }
        }
    );
    assert_eq!(r.route(&c, key(30)), to(APP, 30));
    // Arrasto para fora: o app continua recebendo até soltar.
    assert_eq!(
        r.route(&c, mouse(0, -30, 1)),
        Routed::Client {
            owner: APP,
            input: Input::Pointer {
                x: 5,
                y: 15,
                buttons: 1
            }
        }
    );
    assert!(matches!(
        r.route(&c, mouse(0, 0, 0)),
        Routed::Client { owner: APP, .. }
    ));
    // Solto e fora dele: nada.
    assert_eq!(r.route(&c, mouse(0, 0, 0)), Routed::Nothing);
}

#[test]
fn clique_na_faixa_nao_muda_o_foco() {
    let (c, mut r) = screen();
    assert!(r.focus_role(&c, Role::App));
    assert_eq!(r.route(&c, mouse(0, 100, 1)), Routed::Nothing);
    assert_eq!(r.route(&c, key(30)), to(APP, 30));
}

#[test]
fn captura_atencao_e_super_nao_chegam_a_cliente() {
    let (c, mut r) = screen();
    assert_eq!(r.route(&c, Polled::Attention), Routed::Attention);
    assert_eq!(r.route(&c, key(0x15b)), Routed::Nothing);
    r.set_capture(true);
    assert_eq!(
        r.route(&c, key(30)),
        Routed::Strip(Input::Key {
            code: 30,
            pressed: true
        })
    );
    assert_eq!(
        r.route(&c, mouse(1, 0, 1)),
        Routed::Strip(Input::Pointer {
            x: 33,
            y: 32,
            buttons: 1
        })
    );
    r.set_capture(false);
    assert_eq!(r.route(&c, key(30)), to(COCKPIT, 30));
}

/// O serviço repete o estado da captura a cada evento: só a mudança solta o
/// arrasto em curso.
#[test]
fn repetir_a_captura_nao_solta_o_arrasto() {
    let (c, mut r) = screen();
    assert!(matches!(r.route(&c, mouse(0, 0, 1)), Routed::Client { .. }));
    r.set_capture(false);
    assert!(matches!(
        r.route(&c, mouse(0, 100, 1)),
        Routed::Client { .. }
    ));
    r.set_capture(true);
    r.set_capture(false);
    assert_eq!(r.route(&c, mouse(0, 0, 1)), Routed::Nothing);
}

#[test]
fn foco_destruido_volta_para_a_shell() {
    let (mut c, mut r) = screen();
    let id = surface(&mut c, APP, Role::App, 8, 8);
    assert!(r.focus_role(&c, Role::App));
    c.destroy(APP, id).unwrap();
    assert_eq!(r.route(&c, key(30)), to(COCKPIT, 30));
    assert!(!Router::new(64, 64).focus_role(&Compositor::<Vec<u8>>::new(64, 64), Role::App));
}

#[test]
fn cursor_so_depois_do_primeiro_movimento() {
    let (c, mut r) = screen();
    r.route(&c, key(30));
    assert_eq!(r.cursor(), None);
    r.route(&c, mouse(10, 5, 0));
    assert_eq!(r.cursor(), Some((42, 27)));
}
