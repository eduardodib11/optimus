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

use crate::atalhos::{Acao, MAX_FIXADOS};
use crate::modo::MAX_SPECS;

const F8: u16 = 0x42;
const TAB: u16 = 0x0f;
const ENTER: u16 = 0x1c;

fn painel(id: &str) -> Spec {
    let json = format!(
        r#"{{"hud":1,"id":"{id}","titulo":"Painel {id}","layout":"coluna",
        "paineis":[{{"tipo":"list","itens":["a","b"]}}]}}"#
    );
    ohud::validate(json.as_bytes()).unwrap()
}

/// Desenha e assenta, como o serviço faz.
fn quadro(t: &mut Tela, c: &mut Cockpit) -> Vec<u32> {
    let p = t.desenhar_modo(c, &E).unwrap().to_vec();
    c.assentar(&t.mapa);
    p
}

/// Onde está o botão que faz `quer`.
fn botao(t: &Tela, quer: &Acao) -> Option<Rect> {
    t.mapa.botoes.iter().find(|b| b.1 == *quer).map(|b| b.0)
}

fn clicar(t: &Tela, c: &mut Cockpit, quer: &Acao) {
    let r = botao(t, quer).unwrap_or_else(|| panic!("sem {quer:?}: {:?}", t.mapa.botoes));
    let x = u16::try_from(i32::midpoint(r.x0, r.x1)).unwrap();
    let y = u16::try_from(i32::midpoint(r.y0, r.y1)).unwrap();
    c.ponteiro(x, y, 1, &t.mapa);
    c.ponteiro(x, y, 0, &t.mapa);
}

/// Aperta e solta a tecla.
fn tecla(c: &mut Cockpit, codigo: u16) {
    c.tecla(codigo, true);
    c.tecla(codigo, false);
}

#[test]
fn a_sugestao_da_ia_so_preenche_o_campo() {
    let texto = "apague o arquivo notas.txt";
    for (w, h) in TELAS {
        let mut t = Tela::new(w, h, Scale::default()).unwrap();
        let mut c = ligado();
        assert!(c.sugerir(texto));
        quadro(&mut t, &mut c);
        let sugerido = Acao::Preencher(String::from(texto));
        // Nenhum botão a envia.
        let envia = Acao::Enviar(String::from(texto));
        assert!(botao(&t, &envia).is_none());
        clicar(&t, &mut c, &sugerido);
        assert_eq!((c.modo, c.digitado.as_str()), (Modo::Conversa, texto));
        assert_eq!(c.conversa.tirar_envio(), None, "o clique não envia");
        assert!(c.conversa.falas.is_empty());
        assert!(c.dica().starts_with("Sugestão da IA"));
        // O clique de novo só preenche de novo.
        quadro(&mut t, &mut c);
        clicar(&t, &mut c, &sugerido);
        assert_eq!(c.conversa.tirar_envio(), None);
        // Quem envia é o usuário.
        tecla(&mut c, ENTER);
        assert_eq!(c.conversa.tirar_envio().as_deref(), Some(texto));
        assert!(c.sugestoes.is_empty() && c.sugerido.is_none());
    }
}

#[test]
fn o_enter_que_aciona_a_sugestao_nao_a_envia() {
    let mut t = Tela::new(1280, 692, Scale::default()).unwrap();
    let mut c = ligado();
    assert!(c.sugerir("que horas são"));
    quadro(&mut t, &mut c);
    let quer = Acao::Preencher(String::from("que horas são"));
    for _ in 0..t.mapa.botoes.len() {
        tecla(&mut c, TAB);
        if c.foco.as_ref() == Some(&quer) {
            break;
        }
    }
    assert_eq!(c.foco, Some(quer));
    let com_foco = quadro(&mut t, &mut c);
    // A repetição de um teclado real, sem soltar, não envia.
    c.tecla(ENTER, true);
    quadro(&mut t, &mut c);
    c.tecla(ENTER, true);
    c.tecla(ENTER, true);
    assert_eq!(c.conversa.tirar_envio(), None);
    assert_eq!(c.digitado, "que horas são");
    assert_ne!(quadro(&mut t, &mut c), com_foco);
    c.tecla(ENTER, false);
    tecla(&mut c, ENTER);
    assert_eq!(c.conversa.tirar_envio().as_deref(), Some("que horas são"));
}

#[test]
fn o_atalho_de_fabrica_envia_e_o_fixado_tambem() {
    let mut t = Tela::new(1280, 692, Scale::default()).unwrap();
    let mut c = ligado();
    quadro(&mut t, &mut c);
    let fabrica = Acao::Enviar(String::from("status do sistema"));
    clicar(&t, &mut c, &fabrica);
    assert_eq!(
        c.conversa.tirar_envio().as_deref(),
        Some("status do sistema")
    );
    // Com um pedido em curso, outro clique não faz nada.
    quadro(&mut t, &mut c);
    clicar(&t, &mut c, &fabrica);
    assert_eq!(c.conversa.tirar_envio(), None);
    c.conversa.falhou("caiu");
    // F8 fixa o último pedido; a barra o mostra e ele envia.
    quadro(&mut t, &mut c);
    tecla(&mut c, F8);
    assert_eq!(c.atalhos, ["status do sistema"]);
    tecla(&mut c, F8);
    assert_eq!(c.atalhos.len(), 1, "sem repetir");
    // O campo tem prioridade sobre o último pedido.
    for k in [0x18, 0x17] {
        tecla(&mut c, k);
    }
    tecla(&mut c, F8);
    assert_eq!(c.atalhos, ["status do sistema", "oi"]);
    quadro(&mut t, &mut c);
    clicar(&t, &mut c, &Acao::Enviar(String::from("oi")));
    assert_eq!(c.conversa.tirar_envio().as_deref(), Some("oi"));
    assert_eq!(c.digitado, "oi", "o campo fica");
    // O "×" larga só o do usuário.
    quadro(&mut t, &mut c);
    clicar(&t, &mut c, &Acao::SoltarAtalho(String::from("oi")));
    assert_eq!(c.atalhos, ["status do sistema"]);
}

#[test]
fn uma_sugestao_nao_enviada_nao_vira_atalho() {
    let mut t = Tela::new(1280, 692, Scale::default()).unwrap();
    let mut c = ligado();
    c.sugerir("liste meus arquivos");
    quadro(&mut t, &mut c);
    clicar(
        &t,
        &mut c,
        &Acao::Preencher(String::from("liste meus arquivos")),
    );
    quadro(&mut t, &mut c);
    tecla(&mut c, F8);
    assert!(c.atalhos.is_empty());
}

#[test]
fn no_maximo_seis_fixados_e_so_o_usuario_os_tira() {
    let mut c = ligado();
    for i in 0..MAX_FIXADOS {
        let id = format!("f{i}");
        c.mostrar(painel(&id));
        c.modo = Modo::Tarefa;
        tecla(&mut c, F8);
        assert!(c.fixado(&id));
    }
    c.mostrar(painel("setimo"));
    c.modo = Modo::Tarefa;
    tecla(&mut c, F8);
    assert!(!c.fixado("setimo"));
    assert!(!c.acionar(Acao::Fixar(String::from("setimo"))));
    assert_eq!(c.fixados.len(), MAX_FIXADOS);
    // Sobram 2 lugares para a IA, e nada dela tira um fixado.
    for i in 0..20 {
        c.mostrar(painel(&format!("ia{i}")));
    }
    assert_eq!(c.specs.len(), MAX_SPECS);
    assert!(c.fechar("f0"), "aceito, sem tirar");
    assert!((0..MAX_FIXADOS).all(|i| c.specs.iter().any(|s| s.id == format!("f{i}"))));
    // Com o mesmo id a IA atualiza o conteúdo, sem puxar a tela.
    c.modo = Modo::Repouso;
    c.mostrar(painel("f3"));
    assert_eq!(c.modo, Modo::Repouso);
    assert!(c.fixado("f3"));
    // Perguntas e o aviso de queda não se fixam.
    c.acionar(Acao::Soltar(String::from("f0")));
    // Solta, volta a ser uma spec como as outras.
    assert!(c.fechar("f0"));
    assert!(!c.specs.iter().any(|s| s.id == "f0"));
    for id in ["pergunta-1-1", "ai-exec"] {
        c.mostrar(painel(id));
        assert!(!c.acionar(Acao::Fixar(String::from(id))), "{id}");
    }
}

#[test]
fn fechar_a_ultima_que_nao_e_fixada_volta_ao_repouso() {
    let mut c = ligado();
    c.mostrar(painel("meu"));
    c.acionar(Acao::Fixar(String::from("meu")));
    c.mostrar(painel("outro"));
    assert_eq!(c.modo, Modo::Tarefa);
    assert!(c.fechar("outro"));
    assert_eq!(c.modo, Modo::Repouso);
}

#[test]
fn os_fixados_ocupam_os_lugares_e_se_soltam_na_tela() {
    for (w, h) in TELAS {
        let (lw, lh) = (i32::from(w), i32::from(h));
        let maximo = vagas(lw, lh).len();
        assert_eq!(maximo, if lw >= 1920 { MAX_FIXADOS } else { 4 });
        let mut t = Tela::new(w, h, Scale::default()).unwrap();
        let mut c = ligado();
        for i in 0..MAX_FIXADOS {
            c.mostrar(painel(&format!("f{i}")));
            c.acionar(Acao::Fixar(format!("f{i}")));
        }
        for modo in [Modo::Repouso, Modo::Conversa, Modo::Tarefa] {
            c.modo = modo;
            quadro(&mut t, &mut c);
            let soltar: Vec<_> = t
                .mapa
                .botoes
                .iter()
                .filter(|b| matches!(b.1, Acao::Soltar(_)))
                .collect();
            // Na Tarefa a mais nova está no lugar dela, com o seu botão, e
            // um lugar fica coberto por ela.
            let esperados = if modo == Modo::Tarefa {
                1 + (maximo - 1).min(MAX_FIXADOS - 1)
            } else {
                maximo
            };
            assert_eq!(soltar.len(), esperados, "{w} {modo:?}");
            for (i, (a, _)) in t.mapa.botoes.iter().enumerate() {
                assert!(a.y0 >= 16 && a.x0 >= 0 && a.x1 <= lw && a.y1 <= lh, "{a:?}");
                for (b, _) in &t.mapa.botoes[i + 1..] {
                    assert!(a.intersect(*b).is_empty(), "{a:?} {b:?}");
                }
            }
        }
        c.modo = Modo::Repouso;
        quadro(&mut t, &mut c);
        clicar(&t, &mut c, &Acao::Soltar(String::from("f5")));
        assert!(!c.fixado("f5"));
        assert_eq!(c.conversa.tirar_envio(), None);
    }
}

#[test]
fn os_atalhos_nao_cobrem_paineis_nem_o_texto() {
    for (w, h) in TELAS {
        let (lw, lh) = (i32::from(w), i32::from(h));
        let atalhos = lugares_dos_atalhos(lw, lh);
        assert_eq!(atalhos.len(), if lw >= 1920 { 6 } else { 4 });
        let topo = atalhos[0].y0;
        let tarefa = lugar_da_tarefa(lw, lh);
        for a in &atalhos {
            assert!(a.x0 >= 0 && a.x1 <= lw && a.y1 <= lh);
            assert!(vagas(lw, lh).iter().all(|v| v.1.intersect(*a).is_empty()));
            assert!(tarefa.intersect(*a).is_empty());
        }
        // Com a conversa cheia e a atividade em texto, a faixa logo acima dos
        // atalhos é só fundo no meio da tela.
        let mut t = Tela::new(w, h, Scale::default()).unwrap();
        let mut c = ligado();
        c.modo = Modo::Conversa;
        c.movimento.reduzido = true;
        c.movimento.atividade = crate::movimento::Atividade::Pensando;
        for _ in 0..6 {
            c.conversa.local(String::from("pergunta"), "resposta");
        }
        let q = quadro(&mut t, &mut c);
        // O fundo é um gradiente: compara com o quadro só com ele e o núcleo.
        let mut vazio = Tela::new(w, h, Scale::default()).unwrap();
        vazio.fundo_e_nucleo(vazio.nucleo_da_cabine(), &E, c.movimento);
        let largura = usize::from(w);
        let ultima = (0..topo).rev().find(|&y| {
            let y = usize::try_from(y).unwrap() * largura;
            let meio = y + largura / 2 - 140..y + largura / 2 + 140;
            q[meio.clone()] != vazio.pixels[meio]
        });
        assert!(
            ultima.is_some_and(|y| y < topo - 4),
            "{w}: {ultima:?} {topo}"
        );
    }
}

#[test]
fn o_compacto_nao_tem_atalhos_mas_fixa_na_tarefa() {
    let mut t = Tela::new(640, 452, Scale::default()).unwrap();
    let mut c = ligado();
    c.sugerir("que horas são");
    quadro(&mut t, &mut c);
    assert!(t.mapa.botoes.is_empty());
    tecla(&mut c, F8);
    assert!(c.atalhos.is_empty());
    c.mostrar(painel("meu"));
    quadro(&mut t, &mut c);
    clicar(&t, &mut c, &Acao::Fixar(String::from("meu")));
    assert!(c.fixado("meu"));
    quadro(&mut t, &mut c);
    clicar(&t, &mut c, &Acao::Soltar(String::from("meu")));
    assert!(!c.fixado("meu"));
}
