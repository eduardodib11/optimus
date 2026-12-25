//! Cadeias reais, capturadas da internet em 2026-12-24 (`real.bin`), e zonas
//! de teste próprias (`zonas.bin`, geradas por `gerar.py`).

use alloc::vec::Vec;

use super::*;

/// Respostas com o tamanho na frente, como `real.bin` e `zonas.bin`.
fn split(mut data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    while let [a, b, rest @ ..] = data {
        let n = usize::from(u16::from_be_bytes([*a, *b]));
        out.push(&rest[..n]);
        data = &rest[n..];
    }
    out
}

/// Faz o papel do servidor: a resposta guardada para a pergunta.
fn find(set: &[&[u8]], name: &[u8], qtype: u16) -> Option<Vec<u8>> {
    set.iter()
        .find(|m| wire::answers(m, wire::be16(m, 0).unwrap(), name, qtype))
        .map(|m| m.to_vec())
}

fn run(
    set: &[&[u8]],
    anchors: &[Anchor<'_>],
    cache: &mut Cache,
    now: u32,
    name: &str,
) -> (Progress, Vec<(Wire, u16)>) {
    let mut v = Validator::new(&Name::new(name.as_bytes()).unwrap());
    let mut asked = Vec::new();
    let mut step = Progress::Query(v.pending().0.to_vec(), v.pending().1);
    while let Progress::Query(q, t) = step {
        let Some(msg) = find(set, &q, t) else {
            return (Progress::Query(q, t), asked);
        };
        if !v.accept(&msg, wire::be16(&msg, 0).unwrap()) {
            return (Progress::Query(q, t), asked);
        }
        asked.push((q, t));
        step = v.step(anchors, cache, now);
    }
    (step, asked)
}

const REAL: &[u8] = include_bytes!("../../testdata/dnssec/real.bin");
/// A hora da captura.
const REAL_NOW: u32 = 1_798_145_800;

fn real(name: &str) -> Progress {
    run(
        &split(REAL),
        ROOT_ANCHORS,
        &mut Cache::new(),
        REAL_NOW,
        name,
    )
    .0
}

fn secure_addrs(p: &Progress) -> bool {
    matches!(p, Progress::Secure(Reply::Addrs { .. }))
}

#[test]
fn cadeias_reais_validam_da_raiz() {
    for name in [
        "registro.br",
        "ietf.org",
        "www.ietf.org",
        "cloudflare.com",
        "nic.cz",
    ] {
        let p = real(name);
        assert!(secure_addrs(&p), "{name}: {p:?}");
    }
}

#[test]
fn negacoes_reais_se_provam() {
    for name in [
        "naoexiste-qqq-optimus.com",
        "naoexiste-optimus-zzz",
        "naoexiste-optimus.br",
    ] {
        let p = real(name);
        assert!(
            matches!(
                p,
                Progress::Secure(Reply::NxDomain) | Progress::Insecure(Reply::NxDomain)
            ),
            "{name}: {p:?}"
        );
    }
}

#[test]
fn zona_real_sem_ds_e_aceita_e_marcada() {
    let p = real("google.com");
    assert!(
        matches!(p, Progress::Insecure(Reply::Addrs { .. })),
        "{p:?}"
    );
}

#[test]
fn hora_fora_da_assinatura_recusa() {
    let set = split(REAL);
    for now in [REAL_NOW - 100 * 86_400, REAL_NOW + 200 * 86_400] {
        let p = run(&set, ROOT_ANCHORS, &mut Cache::new(), now, "registro.br").0;
        assert_eq!(p, Progress::Bogus(Reason::Expired));
    }
}

#[test]
fn outra_ancora_recusa_a_raiz() {
    let set = split(REAL);
    let mut wrong = ROOT_ANCHORS[1];
    let mut digest = [0u8; 32];
    digest.copy_from_slice(wrong.digest);
    digest[0] ^= 1;
    wrong.digest = &digest;
    let p = run(&set, &[wrong], &mut Cache::new(), REAL_NOW, "ietf.org").0;
    assert_eq!(p, Progress::Bogus(Reason::NoKey));
}

#[test]
fn um_byte_trocado_em_qualquer_resposta_nao_passa_por_segura() {
    let set = split(REAL);
    let good = run(
        &set,
        ROOT_ANCHORS,
        &mut Cache::new(),
        REAL_NOW,
        "registro.br",
    );
    assert!(secure_addrs(&good.0));
    let addr = find(&set, &good.1[0].0, good.1[0].1).unwrap();
    // O endereço fica no primeiro registro, depois do cabeçalho e da pergunta.
    let at = 12 + good.1[0].0.len() + 4 + 12;
    let mut forged = addr.clone();
    forged[at] ^= 1;
    let mut set2: Vec<&[u8]> = vec![&forged];
    set2.extend(set.iter().copied());
    let p = run(
        &set2,
        ROOT_ANCHORS,
        &mut Cache::new(),
        REAL_NOW,
        "registro.br",
    )
    .0;
    assert_eq!(p, Progress::Bogus(Reason::BadSignature));
}

#[test]
fn o_cache_poupa_as_consultas_da_cadeia() {
    let set = split(REAL);
    let mut cache = Cache::new();
    let first = run(&set, ROOT_ANCHORS, &mut cache, REAL_NOW, "registro.br");
    let again = run(&set, ROOT_ANCHORS, &mut cache, REAL_NOW, "registro.br");
    assert_eq!(first.0, again.0);
    assert!(first.1.len() >= 6, "{}", first.1.len());
    assert_eq!(again.1.len(), 1);
}

#[test]
fn resposta_de_outra_pergunta_nao_entra() {
    let set = split(REAL);
    let mut v = Validator::new(&Name::new(b"registro.br").unwrap());
    let other = find(&set, &[0], 48).unwrap();
    assert!(!v.accept(&other, wire::be16(&other, 0).unwrap()));
    let right = find(&set, v.pending().0, v.pending().1).unwrap();
    assert!(!v.accept(&right, wire::be16(&right, 0).unwrap() ^ 1));
    for cut in 0..right.len() {
        v.accept(&right[..cut], 0);
    }
    assert!(v.accept(&right, 0));
}

// As zonas próprias: cada caso de aceitação e de recusa.

const ZONES: &[u8] = include_bytes!("../../testdata/dnssec/zonas.bin");
const ZONES_NOW: u32 = 1_798_145_800;
/// A âncora que `gerar.py` imprime.
const TEST_ANCHOR: Anchor<'static> = Anchor {
    key_tag: 49957,
    alg: 13,
    digest_type: 2,
    digest: &[
        0xef, 0x2e, 0x3d, 0x9f, 0x10, 0x1b, 0x5e, 0xd3, 0x91, 0x45, 0x10, 0x2b, 0x8f, 0x8f, 0x70,
        0x28, 0x05, 0x4d, 0x71, 0x55, 0x6a, 0xad, 0xc7, 0xdf, 0x09, 0xbb, 0x0c, 0x15, 0x57, 0xf9,
        0x67, 0x0d,
    ],
};

fn test_zone(name: &str) -> Progress {
    run(
        &split(ZONES),
        &[TEST_ANCHOR],
        &mut Cache::new(),
        ZONES_NOW,
        name,
    )
    .0
}

fn addr(p: &Progress) -> Option<(bool, u8, usize)> {
    match *p {
        Progress::Secure(Reply::Addrs { addrs, n, .. }) => Some((true, addrs[0][3], n)),
        Progress::Insecure(Reply::Addrs { addrs, n, .. }) => Some((false, addrs[0][3], n)),
        _ => None,
    }
}

#[test]
fn cadeia_valida_e_aceita() {
    for (name, last, n) in [
        ("eco.optimus.test", 2, 1),
        ("apelido.optimus.test", 2, 1),
        ("dois.optimus.test", 2, 2),
        ("um.curinga.optimus.test", 7, 1),
        ("eco.tres.test", 2, 1),
        ("eco.aberta.test", 2, 1),
        ("eco.lenta.test", 2, 1), // a assinatura vale; as iterações são do NSEC3
        ("um.curinga.tres.test", 7, 1),
        ("eco.velho.optimus.test", 2, 1),
    ] {
        let p = test_zone(name);
        assert_eq!(addr(&p), Some((true, last, n)), "{name}: {p:?}");
    }
}

#[test]
fn negacao_verdadeira_se_prova() {
    for name in ["nada.optimus.test", "nada.tres.test", "nada"] {
        assert_eq!(test_zone(name), Progress::Secure(Reply::NxDomain), "{name}");
    }
    for name in ["texto.optimus.test", "vazio.optimus.test", "tres.test"] {
        assert_eq!(test_zone(name), Progress::Secure(Reply::NoData), "{name}");
    }
}

#[test]
fn zona_sem_assinatura_e_aceita_e_marcada() {
    for name in [
        "a.livre.test",
        "fora.optimus.test",   // CNAME assinado para fora
        "a.novo.test",         // algoritmo desconhecido
        "a.filha.aberta.test", // delegação coberta por `opt-out`
    ] {
        let p = test_zone(name);
        assert_eq!(addr(&p), Some((false, 2, 1)), "{name}: {p:?}");
    }
    // `opt-out` e NSEC3 com iterações demais não provam negação.
    for name in ["nada.aberta.test", "nada.lenta.test"] {
        assert_eq!(
            test_zone(name),
            Progress::Insecure(Reply::NxDomain),
            "{name}"
        );
    }
}

#[test]
fn assinatura_invalida_vencida_ou_ausente_e_recusada() {
    for (name, why) in [
        ("adulterada.optimus.test", Reason::BadSignature),
        ("vencida.optimus.test", Reason::Expired),
        ("semassinatura.optimus.test", Reason::Unsigned),
        ("a.trocada.test", Reason::NoKey),
    ] {
        assert_eq!(test_zone(name), Progress::Bogus(why), "{name}");
    }
}

#[test]
fn negacao_falsa_e_recusada() {
    for name in [
        "negada.optimus.test",       // NSEC que não cobre o nome
        "negada.tres.test",          // o mesmo com NSEC3
        "semdados.optimus.test",     // o NSEC diz que há endereço
        "real.curinga.optimus.test", // curinga no lugar de um nome que existe
        "semprova.curinga.optimus.test",
        "a.roubada.test", // delegação apagada com o NSEC do filho
    ] {
        assert_eq!(
            test_zone(name),
            Progress::Bogus(Reason::BadDenial),
            "{name}"
        );
    }
}

#[test]
fn servidor_com_erro_nao_e_resposta() {
    let set = split(ZONES);
    let mut v = Validator::new(&Name::new(b"eco.optimus.test").unwrap());
    let mut msg = find(&set, v.pending().0, v.pending().1).unwrap();
    msg[3] = (msg[3] & 0xF0) | 2;
    assert!(v.accept(&msg, 0x1234));
    assert_eq!(
        v.step(&[TEST_ANCHOR], &mut Cache::new(), ZONES_NOW),
        Progress::Failed(2)
    );
}

#[test]
fn entrada_hostil_nao_entra_em_panico() {
    // Cada byte de cada resposta trocado: nunca pânico, nunca outro endereço
    // dado por seguro.
    let set = split(ZONES);
    for name in ["eco.optimus.test", "nada.tres.test"] {
        let (good, asked) = run(&set, &[TEST_ANCHOR], &mut Cache::new(), ZONES_NOW, name);
        for (q, t) in &asked {
            let original = find(&set, q, *t).unwrap();
            for at in 0..original.len() {
                for flip in [0x01, 0x80] {
                    let mut forged = original.clone();
                    forged[at] ^= flip;
                    let mut other: Vec<&[u8]> = vec![&forged];
                    other.extend(set.iter().copied());
                    let p = run(&other, &[TEST_ANCHOR], &mut Cache::new(), ZONES_NOW, name).0;
                    if let Progress::Secure(Reply::Addrs { addrs, .. }) = p {
                        assert_eq!(addr(&good), Some((true, addrs[0][3], 1)), "{name} {at}");
                    }
                }
            }
        }
    }
}
