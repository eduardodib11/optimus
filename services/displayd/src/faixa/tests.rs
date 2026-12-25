use super::*;

const A: u64 = (1 << 32) | 7;
const B: u64 = (1 << 32) | 8;
/// Um instante depois da espera de [`ARM_NS`], com o quadro mostrado em 0.
const T: u64 = ARM_NS;
const ENTER: u16 = 0x1c;
const ESC: u16 = 0x01;

fn strip() -> Strip {
    Strip::new(1024, 768)
}

/// Um pedido de confirmação de `A`, já mostrado no instante 0.
fn asked(kind: Kind) -> (Strip, u32) {
    let mut s = strip();
    let id = s.request(A, "ai-exec", kind, "Apagar 3 arquivos").unwrap();
    s.shown(0);
    (s, id)
}

/// Aperta e solta.
fn tap(s: &mut Strip, code: u16, now: u64) -> Option<u64> {
    let r = s.key(code, true, now);
    s.key(code, false, now);
    r
}

fn pixels(s: &mut Strip) -> Vec<u8> {
    let h = s.height();
    (0..h).flat_map(|y| s.band(y, 1).to_vec()).collect()
}

#[test]
fn enter_confirma_e_avisa_o_dono() {
    let (mut s, id) = asked(Kind::Confirm);
    assert!(s.capturing());
    assert_eq!(s.answer(A, id), Ok(Answer::Pending));
    assert_eq!(tap(&mut s, ENTER, T), Some(A));
    assert!(!s.capturing());
    assert_eq!(s.answer(A, id), Ok(Answer::Accepted));
    // Lida uma vez, a resposta acaba.
    assert_eq!(s.answer(A, id), Err(Error::BadRequest));
}

#[test]
fn esc_recusa() {
    let (mut s, id) = asked(Kind::Confirm);
    assert_eq!(tap(&mut s, ESC, T), Some(A));
    assert_eq!(s.answer(A, id), Ok(Answer::Refused));
}

#[test]
fn outra_tecla_nao_responde() {
    let (mut s, id) = asked(Kind::Confirm);
    assert_eq!(tap(&mut s, 0x1e, T), None);
    assert_eq!(s.answer(A, id), Ok(Answer::Pending));
}

#[test]
fn tecla_antes_de_o_usuario_ver_o_pedido_nao_vale() {
    let mut s = strip();
    let id = s.request(A, "ai-exec", Kind::Confirm, "x").unwrap();
    // O quadro com o pedido ainda não saiu.
    assert_eq!(tap(&mut s, ENTER, 10 * T), None);
    s.shown(10 * T);
    // Saiu agora: quem estava digitando não confirma sem querer.
    assert_eq!(tap(&mut s, ENTER, 11 * T - 1), None);
    assert_eq!(tap(&mut s, ESC, 11 * T - 1), None);
    assert_eq!(s.answer(A, id), Ok(Answer::Pending));
    assert_eq!(tap(&mut s, ENTER, 11 * T), Some(A));
}

#[test]
fn tecla_presa_desde_antes_nao_vale_pela_repeticao() {
    let (mut s, id) = asked(Kind::Confirm);
    assert_eq!(s.key(ENTER, true, T - 1), None);
    assert_eq!(s.key(ENTER, true, T + 1), None);
    assert_eq!(s.answer(A, id), Ok(Answer::Pending));
    s.key(ENTER, false, T + 2);
    assert_eq!(s.key(ENTER, true, T + 3), Some(A));
}

#[test]
fn clique_so_vale_dentro_dos_botoes() {
    let (mut s, id) = asked(Kind::Confirm);
    let (accept, refuse) = s.buttons().unwrap();
    let refuse = refuse.unwrap();
    // Aperta e solta no ponto.
    let mut click = |x: u32, y: u32| {
        s.pointer(x, y, false, T);
        s.pointer(x, y, true, T)
    };
    assert_eq!(click(accept.x - 1, accept.y), None);
    assert_eq!(click(accept.x, accept.y + accept.h), None);
    assert_eq!(click(refuse.x, refuse.y), Some(A));
    assert_eq!(s.answer(A, id), Ok(Answer::Refused));
    let (mut s, id) = asked(Kind::Confirm);
    s.pointer(accept.x, accept.y, false, T);
    assert_eq!(s.pointer(accept.x, accept.y, true, T), Some(A));
    assert_eq!(s.answer(A, id), Ok(Answer::Accepted));
}

#[test]
fn botao_do_mouse_preso_nao_responde() {
    let (mut s, _) = asked(Kind::Confirm);
    let (accept, _) = s.buttons().unwrap();
    // Arrastando desde antes do pedido, o ponteiro entra no botão.
    assert_eq!(s.pointer(accept.x, accept.y, true, T), None);
    s.pointer(accept.x, accept.y, false, T);
    assert_eq!(s.pointer(accept.x, accept.y, true, T - 1), None);
    assert_eq!(s.pointer(accept.x, accept.y, true, T), None);
}

#[test]
fn senha_vai_so_ao_pedinte_e_uma_vez() {
    let (mut s, id) = asked(Kind::Password);
    // Vazia não vale.
    assert_eq!(tap(&mut s, ENTER, T), None);
    // "Ab1" com a maiúscula pelo Shift, e um "x" apagado.
    s.key(0x2a, true, T);
    tap(&mut s, 0x1e, T);
    s.key(0x2a, false, T);
    for code in [0x30, 0x2d, 0x0e, 0x02] {
        tap(&mut s, code, T);
    }
    assert_eq!(s.password(A, id).err(), Some(Error::BadRequest));
    assert_eq!(tap(&mut s, ENTER, T), Some(A));
    // `answer` não gasta a senha.
    assert_eq!(s.answer(A, id), Ok(Answer::Accepted));
    assert_eq!(s.password(B, id).err(), Some(Error::BadRequest));
    assert_eq!(s.password(A, id).unwrap().bytes(), b"Ab1");
    assert_eq!(s.password(A, id).err(), Some(Error::BadRequest));
    assert_eq!(s.answer(A, id), Err(Error::BadRequest));
}

#[test]
fn senha_recusada_nao_entrega_o_que_foi_digitado() {
    let (mut s, id) = asked(Kind::Password);
    tap(&mut s, 0x1e, T);
    assert_eq!(tap(&mut s, ESC, T), Some(A));
    assert_eq!(s.password(A, id).err(), Some(Error::BadRequest));
    assert_eq!(s.answer(A, id), Ok(Answer::Refused));
}

#[test]
fn senha_tem_teto_e_a_tela_mostra_so_a_contagem() {
    let (mut s, id) = asked(Kind::Password);
    tap(&mut s, 0x1e, T);
    let a = pixels(&mut s);
    tap(&mut s, 0x0e, T);
    tap(&mut s, 0x30, T);
    assert!(a == pixels(&mut s), "o quadro depende da letra digitada");
    for _ in 0..MAX_PASSWORD + 5 {
        tap(&mut s, 0x30, T);
    }
    tap(&mut s, ENTER, T);
    assert_eq!(s.password(A, id).unwrap().bytes().len(), MAX_PASSWORD);
}

#[test]
fn alerta_so_se_reconhece() {
    let (mut s, id) = asked(Kind::Alert);
    assert!(s.buttons().unwrap().1.is_none());
    assert_eq!(tap(&mut s, ESC, T), Some(A));
    assert_eq!(s.answer(A, id), Ok(Answer::Accepted));
}

#[test]
fn pedido_de_outro_servico_nao_se_le() {
    let (mut s, id) = asked(Kind::Confirm);
    assert_eq!(s.answer(B, id), Err(Error::BadRequest));
    assert_eq!(s.answer(A, id + 1), Err(Error::BadRequest));
}

#[test]
fn um_pedido_por_vez_na_ordem_de_chegada() {
    let (mut s, first) = asked(Kind::Confirm);
    let second = s.request(B, "authd", Kind::Confirm, "y").unwrap();
    s.shown(T);
    assert_eq!(tap(&mut s, ENTER, T), Some(A));
    // O segundo só vale depois de mostrado e da espera dele.
    assert!(s.capturing());
    assert_eq!(tap(&mut s, ENTER, T), None);
    s.shown(2 * T);
    assert_eq!(tap(&mut s, ENTER, 2 * T), None);
    assert_eq!(tap(&mut s, ESC, 3 * T), Some(B));
    assert_eq!(s.answer(A, first), Ok(Answer::Accepted));
    assert_eq!(s.answer(B, second), Ok(Answer::Refused));
}

#[test]
fn limites_e_resumos_recusados() {
    let mut s = strip();
    let long = "é".repeat(MAX_SUMMARY + 1);
    let mut ask = |owner, text: &str| s.request(owner, "x", Kind::Confirm, text);
    assert_eq!(ask(A, &long), Err(Error::Limit));
    assert_eq!(ask(A, " \n\t"), Err(Error::BadRequest));
    for _ in 0..MAX_PER_OWNER {
        ask(A, &long[2..]).unwrap();
    }
    assert_eq!(ask(A, "x"), Err(Error::Limit));
    for i in 1..(MAX_REQUESTS / MAX_PER_OWNER) as u64 {
        for _ in 0..MAX_PER_OWNER {
            ask(A + i, "x").unwrap();
        }
    }
    assert_eq!(ask(A + 100, "x"), Err(Error::Limit));
}

#[test]
fn resumo_que_nao_cabe_inteiro_e_recusado() {
    let worst = "W".repeat(MAX_SUMMARY);
    let mut tiny = Strip::new(64, 64);
    assert_eq!(
        tiny.request(A, "x", Kind::Alert, "x"),
        Err(Error::NoDisplay)
    );
    assert_eq!(
        Strip::new(0, 0).request(A, "x", Kind::Alert, "x"),
        Err(Error::NoDisplay)
    );
    assert_eq!(
        Strip::new(640, 200).request(A, "x", Kind::Password, &worst),
        Err(Error::NoDisplay)
    );
    let mut s = Strip::new(640, 480);
    s.request(A, "x", Kind::Password, &worst).unwrap();
    assert!(s.height() <= 480);
}

#[test]
fn geracao_nova_do_pedinte_derruba_os_pedidos_da_antiga() {
    let (mut s, id) = asked(Kind::Confirm);
    s.request(B, "authd", Kind::Alert, "y").unwrap();
    s.reap(A);
    assert_eq!(s.answer(A, id), Ok(Answer::Pending));
    s.take_change();
    s.reap((2 << 32) | 7);
    assert_eq!(s.answer(A, id), Err(Error::BadRequest));
    assert_eq!(s.take_change(), Change::Screen);
    // O de `B` passa a ser o mostrado, com a espera dele.
    assert_eq!(tap(&mut s, ENTER, T), None);
    s.shown(T);
    assert_eq!(tap(&mut s, ENTER, 2 * T), Some(B));
}

#[test]
fn o_pedinte_retira_os_proprios_pedidos_e_so_eles() {
    let (mut s, id) = asked(Kind::Confirm);
    let alert = s.request(A, "keyd", Kind::Alert, "x").unwrap();
    let other = s.request(B, "authd", Kind::Confirm, "y").unwrap();
    s.take_change();
    s.withdraw(A, Kind::Confirm);
    assert_eq!(s.answer(A, id), Err(Error::BadRequest));
    assert_eq!(s.answer(B, other), Ok(Answer::Pending));
    assert_eq!(s.take_change(), Change::Screen);
    // O aviso dele fica, e só vale depois de aparecer.
    assert_eq!(tap(&mut s, ENTER, 9 * T), None);
    assert_eq!(s.answer(A, alert), Ok(Answer::Pending));
    // A vaga volta. Retirar o que não é o mostrado não mexe na tela.
    s.request(A, "keyd", Kind::Confirm, "x").unwrap();
    s.take_change();
    s.withdraw(A, Kind::Confirm);
    assert_eq!(s.take_change(), Change::None);
    s.withdraw(A, Kind::Alert);
    assert_eq!(s.answer(A, alert), Err(Error::BadRequest));
}

#[test]
fn o_que_muda_na_tela() {
    let mut s = strip();
    assert_eq!(s.take_change(), Change::None);
    s.set_minute(Some(872));
    assert_eq!(s.take_change(), Change::Strip);
    s.set_minute(Some(872));
    assert!(!s.changed());
    s.request(A, "x", Kind::Password, "y").unwrap();
    assert_eq!(s.take_change(), Change::Screen);
    // Um pedido na fila não muda o que se vê.
    s.request(B, "x", Kind::Confirm, "y").unwrap();
    assert!(!s.changed());
    s.shown(0);
    tap(&mut s, 0x1e, T);
    assert_eq!(s.take_change(), Change::Strip);
    tap(&mut s, ENTER, T);
    assert_eq!(s.take_change(), Change::Screen);
}

#[test]
fn a_faixa_cresce_com_o_pedido_e_mostra_quem_pede() {
    let mut s = strip();
    assert_eq!(s.height(), STRIP_HEIGHT);
    let of = |name: &str, text: &str| {
        let mut s = strip();
        s.request(A, name, Kind::Confirm, text).unwrap();
        pixels(&mut s)
    };
    s.request(A, "ai-exec", Kind::Confirm, "x").unwrap();
    assert!(s.height() > STRIP_HEIGHT);
    assert!(of("ai-exec", "x") != of("authd", "x"));
    assert!(of("ai-exec", "x") != of("ai-exec", "y"));
}

#[test]
fn a_barra_nao_diz_sem_alertas_com_um_alerta_aberto() {
    let side = |kind| asked(kind).0.band(0, STRIP_HEIGHT)[..].to_vec();
    assert!(side(Kind::Alert) != side(Kind::Confirm));
    assert!(side(Kind::Password) == side(Kind::Confirm));
}

#[test]
fn as_faixas_de_pixels_nao_dependem_do_corte() {
    let (mut s, _) = asked(Kind::Confirm);
    let rows = pixels(&mut s);
    let mut bands = Vec::new();
    let mut y = 0;
    while y < s.height() {
        let n = BAND.min(s.height() - y);
        bands.extend_from_slice(s.band(y, n));
        y += n;
    }
    assert!(rows == bands);
    assert!(rows.chunks(4).all(|p| p[3] == 0xff), "faixa transparente");
}

#[test]
fn caracteres_invisiveis_do_pedinte_aparecem() {
    assert_eq!(clean("a\nb\t\u{2003} c "), "a b c");
    assert_eq!(clean("pdf\u{202e}exe"), "pdf\u{fffd}exe");
    assert_eq!(
        clean("a\u{200b}\u{7}\u{feff}b"),
        "a\u{fffd}\u{fffd}\u{fffd}b"
    );
    assert_eq!(clean("ação"), "ação");
}

#[test]
fn ponteiro_sobre_um_botao_o_destaca() {
    let (mut s, _) = asked(Kind::Confirm);
    let (accept, refuse) = s.buttons().unwrap();
    let plain = pixels(&mut s);
    s.take_change();
    s.pointer(accept.x + 1, accept.y + 1, false, 0);
    assert_eq!(s.take_change(), Change::Strip);
    let over_accept = pixels(&mut s);
    assert!(over_accept != plain);
    s.pointer(accept.x + 2, accept.y + 1, false, 0);
    assert_eq!(s.take_change(), Change::None);
    let r = refuse.unwrap();
    s.pointer(r.x + 1, r.y + 1, false, 0);
    assert!(pixels(&mut s) != over_accept);
    s.pointer(0, 0, false, 0);
    assert!(pixels(&mut s) == plain);
}

#[test]
fn a_faixa_sai_inteira_em_todos_os_tamanhos_de_tela() {
    let worst = "W".repeat(MAX_SUMMARY);
    for (w, h) in gpu_hal::SIZES {
        let (w, h) = (u32::from(w), u32::from(h));
        let mut s = Strip::new(w, h);
        s.request(A, "keyd", Kind::Password, &worst).unwrap();
        assert!(s.height() <= h, "{w}x{h}");
        assert_eq!(s.band(0, BAND).len(), (w * BAND * 4) as usize);
        let (accept, refuse) = s.buttons().unwrap();
        for r in [accept, refuse.unwrap()] {
            assert!(r.x + r.w <= w && r.y + r.h <= s.height(), "{w}x{h}: {r:?}");
        }
        // Os dois botões ficam na coluna do meio.
        assert_eq!(refuse.unwrap().x, w - (accept.x + accept.w), "{w}x{h}");
    }
}
