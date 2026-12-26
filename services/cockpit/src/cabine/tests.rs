use super::*;
use crate::estado::Rede;
use crate::fabrica::Saude;
use holo::Scale;

/// Superfícies das telas de 1280x720 e 1920x1080, sem a Faixa.
const TELAS: [(u16, u16); 2] = [(1280, 692), (1920, 1052)];

const E: Estado = Estado {
    cpus: 2,
    cpu: 41,
    ram: 62,
    rede: Rede::EmClaro,
    dma_isolado: false,
    minuto: Some(14 * 60 + 32),
};

fn ligado() -> Cockpit {
    let mut c = Cockpit::default();
    c.estado(&E);
    c.saude = Saude {
        faltas_dma: 1,
        reiniciados: 1,
    };
    c.modo = Modo::Repouso;
    c
}

fn spec() -> Spec {
    let linhas = alloc::vec![r#"["um nome de arquivo bem comprido",1]"#; 30].join(",");
    let json = format!(
        r#"{{"hud":1,"id":"a","titulo":"Plano","layout":"coluna","paineis":[
        {{"tipo":"table","colunas":["a","b"],"linhas":[{linhas}]}},
        {{"tipo":"table","colunas":["a","b"],"linhas":[{linhas}]}},
        {{"tipo":"table","colunas":["a","b"],"linhas":[{linhas}]}},
        {{"tipo":"form","id":"f","enviar":"Enviar","campos":[
        {{"nome":"n","rotulo":"N","tipo":"texto","max":9}}]}}]}}"#
    );
    ohud::validate(json.as_bytes()).unwrap()
}

#[test]
fn compacto_nao_tem_lugares() {
    for (w, h) in [(640, 452), (1279, 1052), (1920, 691), (640, 346)] {
        assert!(lugares(w, h).is_empty(), "{w}x{h}");
    }
    assert_eq!(lugares(1280, 692).len(), 4);
    assert_eq!(lugares(1920, 1052).len(), 5);
    // A escala de acessibilidade conta: 1920x1080 a 200% é Compacto.
    let c = ligado();
    let t = Tela::new(1920, 1052, Scale::new(200)).unwrap();
    assert!(!t.e_cabine(&c));
    let t = Tela::new(1920, 1052, Scale::new(150)).unwrap();
    assert!(t.e_cabine(&c));
}

#[test]
fn nenhum_lugar_chega_a_faixa_nem_cobre_a_esfera_ou_outro() {
    for (w, h) in TELAS {
        let (w, h) = (i32::from(w), i32::from(h));
        let raio = (h - ACIMA - ABAIXO) / 2;
        // A esfera tem 178 dos 400 do raio do núcleo.
        let r = raio * 178 / 400 + 1;
        let (x, y) = (w / 2, ACIMA + raio);
        let esfera = Rect::new(x - r, y - r, x + r, y + r);
        let legenda = Rect::new(0, h - ABAIXO + 28, w, h - ABAIXO + 46);
        let todos = lugares(w, h);
        let tarefa = lugar_da_tarefa(w, h);
        for (i, (p, a)) in todos.iter().enumerate() {
            assert!(a.y0 >= 16 && a.x0 >= 0 && a.x1 <= w && a.y1 <= h, "{p:?}");
            assert!(a.intersect(esfera).is_empty(), "{p:?}");
            assert!(
                *p == Painel::Rede || a.intersect(legenda).is_empty(),
                "{p:?}"
            );
            for (q, b) in &todos[i + 1..] {
                assert!(a.intersect(*b).is_empty(), "{p:?} {q:?}");
            }
            if *p != cedido(w, h) {
                assert!(a.intersect(tarefa).is_empty(), "{p:?} e a tarefa");
            }
        }
        assert!(tarefa.intersect(esfera).is_empty() && tarefa.y0 >= 16);
    }
}

#[test]
fn cada_painel_de_fabrica_cabe_no_lugar() {
    let c = ligado();
    for (w, h) in TELAS {
        let mut t = Tela::new(w, h, Scale::default()).unwrap();
        for (painel, lugar) in lugares(i32::from(w), i32::from(h)) {
            let spec = painel.spec(&E, c.saude, &c.historico).unwrap();
            let raiz = Style {
                direction: Direction::Column,
                align: Align::Stretch,
                width: Dim::Px(lugar.x1 - lugar.x0),
                ..Style::default()
            };
            let mut a = Tree::new(raiz);
            let no = a.root();
            let m = paineis::montar(&mut a, no, &t.tema, &spec, &c, lugar.x1 - lugar.x0).unwrap();
            holo::layout(&mut a, &t.face, i32::from(w), MAX_DIM);
            let alto = a.rect(m.corpo).unwrap().y1;
            assert!(alto <= lugar.y1 - lugar.y0, "{painel:?}: {alto}");
        }
        t.desenhar_modo(&c, &E).unwrap();
    }
}

#[test]
fn a_faixa_fica_livre_nos_tres_modos() {
    for (w, h) in TELAS {
        let mut t = Tela::new(w, h, Scale::default()).unwrap();
        let mut c = ligado();
        c.mostrar(spec());
        for modo in [Modo::Repouso, Modo::Conversa, Modo::Tarefa] {
            c.modo = modo;
            let q = t.desenhar_modo(&c, &E).unwrap().to_vec();
            assert!(q.iter().all(|p| p >> 24 == 0xff), "{modo:?}");
            // Nos 16 px de cima só há o fundo e o núcleo: o mesmo de um
            // quadro sem painel nenhum.
            let mut sem = Tela::new(w, h, Scale::default()).unwrap();
            sem.fundo_e_nucleo(
                sem.nucleo_da_cabine(),
                &E,
                crate::movimento::Movimento::default(),
            );
            let n = usize::from(w) * 16;
            assert!(q[..n] == sem.pixels[..n], "{w}x{h} {modo:?}");
        }
    }
}

#[test]
fn a_spec_da_tarefa_rola_e_aceita_clique_no_lugar_dela() {
    for (w, h) in TELAS {
        let mut t = Tela::new(w, h, Scale::default()).unwrap();
        let mut c = ligado();
        c.mostrar(spec());
        let lugar = lugar_da_tarefa(i32::from(w), i32::from(h));
        t.desenhar_modo(&c, &E).unwrap();
        c.assentar(&t.mapa);
        let cartao = t.mapa.cartao.unwrap();
        assert_eq!((cartao.x0, cartao.y0), (lugar.x0, lugar.y0));
        assert_eq!(cartao.x1, lugar.x1, "o cartão fica no lugar dele");
        for _ in 0..10 {
            c.tecla(0x151, true);
            t.desenhar_modo(&c, &E).unwrap();
            c.assentar(&t.mapa);
        }
        assert_eq!(c.rolagem, t.mapa.maximo);
        assert!(!t.mapa.alvos.is_empty());
        for (r, _) in &t.mapa.alvos {
            assert!(r.x0 >= lugar.x0 - 4 && r.x1 <= lugar.x1, "{r:?}");
            assert!(r.y0 >= lugar.y0 && r.y1 <= lugar.y1, "{r:?}");
        }
    }
}
