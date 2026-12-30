//! O pedinte aqui é hostil: cada teste diz como ele tenta passar.

use super::journal::MAX_QUEUE;
use super::user::{Buffers, Folder, LISTS, MAX_FILE, RULES, Rules, Unreadable};
use super::*;
use catalogo::{FERRAMENTAS, Papel, Risco};
use oidl_rt::Writer;

/// O `ai-exec` e outro serviço, pelos badges.
const EXEC: u64 = (1 << 32) | 7;
const OTHER: u64 = (1 << 32) | 8;
const USER: u8 = 1;
const LOCAL: u8 = 4;
const EXTERNAL: u8 = 8;
const AI: u8 = 16;
const T: u64 = 1_000_000_000;

/// O log de teste; `up` diz se ele confirma.
struct Log {
    up: bool,
    lines: Vec<(Verdict, String)>,
    hashes: Vec<[u8; 32]>,
    tools: Vec<String>,
}

impl Log {
    const fn new() -> Self {
        Self {
            up: true,
            lines: Vec::new(),
            hashes: Vec::new(),
            tools: Vec::new(),
        }
    }
}

impl Audit for Log {
    fn record(&mut self, r: &Record<'_>) -> bool {
        self.lines.push((r.verdict, r.summary.to_owned()));
        self.hashes.push(r.hash);
        self.tools.push(r.tool.to_owned());
        self.up
    }
}

/// Corpo de um pedido só com `auth` e um texto.
fn path(text: &str) -> Vec<u8> {
    let mut out = [0u8; 3584];
    let mut w = Writer::new(&mut out, 16).unwrap();
    w.u64(0).unwrap();
    w.string(text, 2048).unwrap();
    let n = w.finish();
    out[..n].to_vec()
}

fn two(labels: u8, a: &str, b: &str) -> Vec<u8> {
    let mut out = [0u8; 3584];
    let mut w = Writer::new(&mut out, 28).unwrap();
    w.u64(0).unwrap();
    // A origem do nome novo (`files.move`).
    w.u8(labels).unwrap();
    w.string(a, 1024).unwrap();
    w.string(b, 1024).unwrap();
    let n = w.finish();
    out[..n].to_vec()
}

fn write(labels: u8, a: &str, text: &str) -> Vec<u8> {
    let mut out = [0u8; 3584];
    let mut w = Writer::new(&mut out, 28).unwrap();
    w.u64(0).unwrap();
    w.u8(labels).unwrap();
    w.string(a, 1024).unwrap();
    w.string(text, 2048).unwrap();
    let n = w.finish();
    out[..n].to_vec()
}

fn step<'a>(tool: &'a str, args: &'a [u8], labels: &'a [u8]) -> Step<'a> {
    Step {
        caller: EXEC,
        request: 1,
        tool,
        args,
        labels,
        context: 0,
    }
}

/// Pede `tool` com o número `auth`.
fn ask(c: &mut Core<'_>, log: &mut Log, auth: u64, s: &Step<'_>) -> Result<Outcome, Denial> {
    c.authorize(T, s, auth, &User::NONE, log)
}

fn core() -> Core<'static> {
    Core::new(factory())
}

/// O resumo que a Faixa mostraria.
fn summary(tool: &str, args: &[u8], labels: &[u8]) -> Result<String, Denial> {
    let mut c = core();
    match ask(&mut c, &mut Log::new(), 9, &step(tool, args, labels))? {
        Outcome::Confirm(_) => Ok(c.summary().unwrap().to_owned()),
        o => panic!("sem confirmação: {o:?}"),
    }
}

/// Uma autorização de `files.trash("a.txt")`, sem confirmação.
fn granted() -> (Core<'static>, [u8; 32]) {
    let body = path("a.txt");
    let mut c = core();
    let r = ask(
        &mut c,
        &mut Log::new(),
        9,
        &step("files.trash", &body, &[USER]),
    );
    assert_eq!(r, Ok(Outcome::Granted(9)));
    (c, args_hash(&body).unwrap())
}

// ---- resgate ----

#[test]
fn a_autorizacao_vale_uma_vez() {
    let (mut c, hash) = granted();
    assert!(c.redeem(T, 9, "files.trash", &hash, EXEC, &mut Log::new()));
    assert!(!c.redeem(T, 9, "files.trash", &hash, EXEC, &mut Log::new()));
}

#[test]
fn argumento_trocado_nao_resgata_e_gasta() {
    let (mut c, hash) = granted();
    let other = args_hash(&path("b.txt")).unwrap();
    assert!(!c.redeem(T, 9, "files.trash", &other, EXEC, &mut Log::new()));
    assert!(!c.redeem(T, 9, "files.trash", &hash, EXEC, &mut Log::new()));
}

#[test]
fn ferramenta_trocada_nao_resgata() {
    let (mut c, hash) = granted();
    // O mesmo corpo serve a `files.delete_forever`.
    assert!(!c.redeem(T, 9, "files.delete_forever", &hash, EXEC, &mut Log::new()));
}

#[test]
fn autorizacao_de_outro_servico_nao_resgata() {
    let (mut c, hash) = granted();
    assert!(!c.redeem(T, 9, "files.trash", &hash, OTHER, &mut Log::new()));
    // Nem a de uma vida anterior do mesmo serviço.
    let (mut c, hash) = granted();
    assert!(!c.redeem(T, 9, "files.trash", &hash, (2 << 32) | 7, &mut Log::new()));
}

#[test]
fn numero_adivinhado_nao_resgata_nem_gasta_o_certo() {
    let (mut c, hash) = granted();
    for n in [0, 1, 8, 10, u64::MAX] {
        assert!(!c.redeem(T, n, "files.trash", &hash, EXEC, &mut Log::new()));
    }
    assert!(c.redeem(T, 9, "files.trash", &hash, EXEC, &mut Log::new()));
}

#[test]
fn autorizacao_vencida_nao_resgata() {
    let (mut c, hash) = granted();
    assert!(c.redeem(
        T + TTL_NS - 1,
        9,
        "files.trash",
        &hash,
        EXEC,
        &mut Log::new()
    ));
    let (mut c, hash) = granted();
    assert!(!c.redeem(T + TTL_NS, 9, "files.trash", &hash, EXEC, &mut Log::new()));
}

#[test]
fn hash_de_tamanho_errado_nao_resgata() {
    let (mut c, hash) = granted();
    assert!(!c.redeem(T, 9, "files.trash", &hash[..31], EXEC, &mut Log::new()));
}

#[test]
fn o_hash_ignora_o_auth_e_mais_nada() {
    let mut body = path("a.txt");
    let hash = args_hash(&body).unwrap();
    body[..8].copy_from_slice(&9u64.to_le_bytes());
    assert_eq!(args_hash(&body), Some(hash));
    for i in 8..body.len() {
        let mut other = body.clone();
        other[i] ^= 1;
        assert_ne!(args_hash(&other), Some(hash), "byte {i}");
    }
    assert_eq!(args_hash(&body[..7]), None);
}

// ---- classes de base ----

#[test]
fn classes_de_base() {
    let body = path("a.txt");
    let ask = |tool: &str, labels: u8| {
        let mut c = core();
        ask(&mut c, &mut Log::new(), 9, &step(tool, &body, &[labels]))
    };
    // R2 limpo passa; com conteúdo externo, confirma.
    assert_eq!(ask("files.trash", USER | AI), Ok(Outcome::Granted(9)));
    assert_eq!(ask("files.trash", USER | EXTERNAL), Ok(Outcome::Confirm(9)));
    // R3 confirma sempre.
    assert_eq!(ask("files.delete_forever", USER), Ok(Outcome::Confirm(9)));
    assert_eq!(ask("files.trust", USER), Ok(Outcome::Confirm(9)));
}

#[test]
fn passo_de_leitura_nao_leva_autorizacao() {
    let mut out = [0u8; 32];
    let mut w = Writer::new(&mut out, 16).unwrap();
    w.string("a", 1024).unwrap();
    w.u64(0).unwrap();
    let n = w.finish();
    let (mut c, mut log) = (core(), Log::new());
    log.up = false;
    let s = step("files.read", &out[..n], &[EXTERNAL, AI]);
    assert_eq!(ask(&mut c, &mut log, 9, &s), Ok(Outcome::Free));
    assert_eq!(log.lines[0].0, Verdict::Free);
    assert_eq!(c.status(T, EXEC, 9), Err(Denial::BadRequest));
}

#[test]
fn etiqueta_que_falta_vale_externa() {
    let body = path("a.txt");
    let (mut c, mut log) = (core(), Log::new());
    let r = ask(&mut c, &mut log, 9, &step("files.trash", &body, &[0]));
    assert_eq!(r, Ok(Outcome::Confirm(9)));
}

#[test]
fn contexto_externo_pede_confirmacao() {
    let body = path("a.txt");
    let (mut c, mut log) = (core(), Log::new());
    let mut s = step("files.trash", &body, &[USER]);
    s.context = EXTERNAL;
    assert_eq!(ask(&mut c, &mut log, 9, &s), Ok(Outcome::Confirm(9)));
}

#[test]
fn origem_gravada_externa_pede_confirmacao() {
    // O `labels` do próprio pedido entrega o que as etiquetas escondem.
    let body = write(EXTERNAL, "a.txt", "oi");
    let (mut c, mut log) = (core(), Log::new());
    let r = ask(
        &mut c,
        &mut log,
        9,
        &step("files.write", &body, &[USER, USER]),
    );
    assert_eq!(r, Ok(Outcome::Confirm(9)));
}

#[test]
fn regra_de_fabrica_endurece_a_base() {
    // `web.fetch` limpo seria livre pela classe R2.
    let text = summary("web.fetch", &path("https://a.example/x"), &[USER]).unwrap();
    assert!(!text.contains("Aviso"), "{text}");
    let text = summary("web.fetch", &path("https://a.example/x"), &[USER | LOCAL]).unwrap();
    assert!(text.contains("Aviso: a URL leva dados seus."), "{text}");
}

#[test]
fn regra_que_nega_vence_a_confirmacao() {
    let rules = opl::compile("rule \"n\" { when tool == \"files.trash\" then deny }").unwrap();
    let mut c = Core::new(opl::Policy::load(&rules).unwrap());
    let (body, mut log) = (path("a.txt"), Log::new());
    let r = ask(
        &mut c,
        &mut log,
        9,
        &step("files.trash", &body, &[EXTERNAL]),
    );
    assert_eq!(r, Err(Denial::Rule));
    assert_eq!(log.lines[0].0, Verdict::Denied(Denial::Rule));
}

#[test]
fn a_regra_ve_a_origem_que_o_pedido_grava() {
    let text = "rule \"n\" { when tool == \"files.write\" and EXTERNAL in taint then deny }";
    let rules = opl::compile(text).unwrap();
    let mut c = Core::new(opl::Policy::load(&rules).unwrap());
    let body = write(EXTERNAL, "a.txt", "oi");
    let s = step("files.write", &body, &[USER, USER]);
    assert_eq!(ask(&mut c, &mut Log::new(), 9, &s), Err(Denial::Rule));
}

// ---- pedidos malformados ----

#[test]
fn pedido_malformado_e_negado() {
    let ask = |s: &Step<'_>| ask(&mut core(), &mut Log::new(), 9, s);
    let good = path("a.txt");
    let bad = Err(Denial::BadArgs);
    assert_eq!(
        ask(&step("files.format", &good, &[USER])),
        Err(Denial::UnknownTool)
    );
    assert_eq!(ask(&step("files.trash", &[], &[USER])), bad);
    assert_eq!(ask(&step("files.trash", &good[..16], &[USER])), bad);
    assert_eq!(ask(&step("files.trash", &good, &[])), bad);
    assert_eq!(ask(&step("files.trash", &good, &[USER, USER])), bad);
    // Etiqueta que não existe.
    assert_eq!(ask(&step("files.trash", &good, &[32])), bad);
    let mut s = step("files.trash", &good, &[USER]);
    s.context = 32;
    assert_eq!(ask(&s), bad);
    // `auth` preenchido: o hash não seria o que o serviço refaz.
    let mut body = good.clone();
    body[0] = 1;
    assert_eq!(ask(&step("files.trash", &body, &[USER])), bad);
    // Sobra no fim e texto que não é UTF-8.
    let mut body = good.clone();
    body.extend([0; 8]);
    assert_eq!(ask(&step("files.trash", &body, &[USER])), bad);
    let mut body = good;
    body[16] = 0xff;
    assert_eq!(ask(&step("files.trash", &body, &[USER])), bad);
}

#[test]
fn url_sem_dominio_legivel_e_negada() {
    for url in [
        "http://a.example/",
        "https://banco.example@a.example/",
        "https://",
        "a@b.example",
        "file:///etc",
    ] {
        let r = summary("web.fetch", &path(url), &[USER]);
        assert_eq!(r, Err(Denial::BadArgs), "{url}");
    }
}

#[test]
fn sem_numero_sorteado_nao_ha_autorizacao() {
    let (mut c, mut log, body) = (core(), Log::new(), path("a.txt"));
    let s = step("files.trash", &body, &[USER]);
    assert_eq!(ask(&mut c, &mut log, 0, &s), Err(Denial::Busy));
    // Nem com um número que já está em uso.
    assert!(ask(&mut c, &mut log, 9, &s).is_ok());
    assert_eq!(ask(&mut c, &mut log, 9, &s), Err(Denial::Busy));
}

// ---- confirmação ----

fn waiting() -> (Core<'static>, Log, [u8; 32]) {
    let body = path("a.txt");
    let (mut c, mut log) = (core(), Log::new());
    let r = ask(
        &mut c,
        &mut log,
        9,
        &step("files.delete_forever", &body, &[USER]),
    );
    assert_eq!(r, Ok(Outcome::Confirm(9)));
    (c, log, args_hash(&body).unwrap())
}

const FOREVER: &str = "files.delete_forever";

#[test]
fn sem_resposta_o_numero_nao_vale() {
    let (mut c, mut log, hash) = waiting();
    assert_eq!(c.status(T, EXEC, 9), Ok(true));
    assert!(!c.redeem(T, 9, FOREVER, &hash, EXEC, &mut Log::new()));
    c.answered(2 * T, Ok(()), &mut log);
    assert_eq!(c.status(2 * T, EXEC, 9), Ok(false));
    // O prazo conta da resposta, não do pedido.
    assert!(c.redeem(2 * T + TTL_NS - 1, 9, FOREVER, &hash, EXEC, &mut Log::new()));
}

#[test]
fn recusa_do_usuario_nega() {
    let (mut c, mut log, hash) = waiting();
    c.answered(T, Err(Denial::User), &mut log);
    assert!(!c.redeem(T, 9, FOREVER, &hash, EXEC, &mut Log::new()));
    assert_eq!(c.status(T, EXEC, 9), Err(Denial::User));
    // Lida uma vez, acaba; e uma segunda resposta não ressuscita o pedido.
    assert_eq!(c.status(T, EXEC, 9), Err(Denial::BadRequest));
    c.answered(T, Ok(()), &mut log);
    assert!(!c.redeem(T, 9, FOREVER, &hash, EXEC, &mut Log::new()));
}

#[test]
fn faixa_ausente_nega() {
    let (mut c, mut log, hash) = waiting();
    c.answered(T, Err(Denial::NoDisplay), &mut log);
    c.answered(T, Ok(()), &mut log);
    assert_eq!(c.status(T, EXEC, 9), Err(Denial::NoDisplay));
    assert!(!c.redeem(T, 9, FOREVER, &hash, EXEC, &mut Log::new()));
}

#[test]
fn pergunta_que_ninguem_viu_nao_gasta_o_teto() {
    let (mut c, mut log) = (core(), Log::new());
    let body = path("a.txt");
    let s = step(FOREVER, &body, &[USER]);
    for auth in 1..100 {
        assert_eq!(ask(&mut c, &mut log, auth, &s), Ok(Outcome::Confirm(auth)));
        c.not_shown(T, &mut log);
        assert_eq!(c.status(T, EXEC, auth), Err(Denial::NoDisplay));
    }
    // As vistas contam, mesmo que a Faixa se perca depois.
    for auth in 100..100 + MAX_PER_REQUEST as u64 {
        assert!(ask(&mut c, &mut log, auth, &s).is_ok());
        c.answered(T, Err(Denial::NoDisplay), &mut log);
        // Nem uma não vista no meio delas tira a vez da seguinte.
        if auth < 99 + MAX_PER_REQUEST as u64 {
            assert!(ask(&mut c, &mut log, auth + 50, &s).is_ok());
            c.not_shown(T, &mut log);
        }
    }
    assert_eq!(ask(&mut c, &mut log, 200, &s), Err(Denial::Limit));
    // Sem pergunta aberta não há o que devolver.
    c.not_shown(T, &mut log);
    assert_eq!(ask(&mut c, &mut log, 200, &s), Err(Denial::Limit));
}

#[test]
fn outro_servico_nao_ve_o_pedido() {
    let (mut c, mut log, _) = waiting();
    assert_eq!(c.status(T, OTHER, 9), Err(Denial::BadRequest));
    c.answered(T, Ok(()), &mut log);
    assert_eq!(c.status(T, OTHER, 9), Err(Denial::BadRequest));
    assert_eq!(c.status(T, EXEC, 9), Ok(false));
}

#[test]
fn uma_confirmacao_por_vez() {
    let (mut c, mut log, _) = waiting();
    let body = path("b.txt");
    let r = ask(&mut c, &mut log, 10, &step(FOREVER, &body, &[USER]));
    assert_eq!(r, Err(Denial::Busy));
    // E a primeira continua a mesma.
    assert!(c.summary().unwrap().contains("a.txt"));
}

#[test]
fn a_vaga_da_confirmacao_fica_reservada() {
    let (mut c, mut log, hash) = waiting();
    let body = path("b.txt");
    let s = step("files.trash", &body, &[USER]);
    let free = (10..100)
        .take_while(|&n| ask(&mut c, &mut log, n, &s).is_ok())
        .count();
    assert_eq!(free, MAX_GRANTS - 1);
    c.answered(T, Ok(()), &mut log);
    assert!(c.redeem(T, 9, FOREVER, &hash, EXEC, &mut Log::new()));
    // As vencidas devolvem a vaga.
    assert!(
        c.authorize(T + TTL_NS, &s, 200, &User::NONE, &mut log)
            .is_ok()
    );
}

#[test]
fn tres_confirmacoes_por_pedido_e_vinte_por_hora() {
    let (mut c, mut log) = (core(), Log::new());
    let body = path("a.txt");
    let mut now = T;
    let mut auth = 0;
    let mut ask = |c: &mut Core<'_>, now, request, caller| {
        auth += 1;
        let mut s = step(FOREVER, &body, &[USER]);
        (s.request, s.caller) = (request, caller);
        let r = c.authorize(now, &s, auth, &User::NONE, &mut log);
        c.answered(now, Err(Denial::User), &mut log);
        r.is_ok()
    };
    for _ in 0..MAX_PER_REQUEST {
        assert!(ask(&mut c, now, 1, EXEC));
    }
    assert!(!ask(&mut c, now, 1, EXEC));
    // Quem inventa pedidos novos, ou reinicia, para no teto da hora.
    for i in MAX_PER_REQUEST..MAX_PER_HOUR {
        now += 1;
        assert!(ask(&mut c, now, 100 + i as u64, EXEC + ((i as u64) << 32)));
    }
    assert!(!ask(&mut c, now, 999, EXEC));
    assert!(!ask(&mut c, T + HOUR_NS - 1, 999, EXEC));
    assert!(ask(&mut c, T + HOUR_NS, 999, EXEC));
}

#[test]
fn passar_do_teto_avisa_o_usuario_uma_vez_por_hora() {
    let (mut c, mut log) = (core(), Log::new());
    let body = path("a.txt");
    let mut now = T;
    let mut ask = |c: &mut Core<'_>, now, auth, request| {
        let mut s = step(FOREVER, &body, &[USER]);
        s.request = request;
        let r = c.authorize(now, &s, auth, &User::NONE, &mut log);
        c.answered(now, Err(Denial::User), &mut log);
        r
    };
    for auth in 1..=MAX_PER_REQUEST as u64 {
        assert!(ask(&mut c, now, auth, 1).is_ok());
        assert!(!c.alert_due());
    }
    assert_eq!(ask(&mut c, now, 50, 1), Err(Denial::Limit));
    assert!(c.alert_due());
    c.alerted(now);
    assert!(!c.alert_due());
    // Insistir não enche a Faixa de avisos.
    now = T + HOUR_NS - 1;
    assert_eq!(ask(&mut c, now, 51, 1), Err(Denial::Limit));
    assert!(!c.alert_due());
    assert_eq!(ask(&mut c, T + HOUR_NS, 52, 1), Err(Denial::Limit));
    assert!(c.alert_due());
}

#[test]
fn o_aviso_do_teto_cabe_na_faixa() {
    use displayd::faixa::{Kind, Strip};
    let shown = Strip::new(640, 480).request(1, "policyd", Kind::Alert, ALERT);
    assert!(shown.is_ok(), "{shown:?}");
}

#[test]
fn instancia_nova_do_pedinte_derruba_a_pergunta_da_morta() {
    let (mut c, mut log, hash) = waiting();
    // Nem a mesma instância nem outro serviço mexem na pergunta.
    assert!(!c.reap(T, EXEC, &mut log));
    assert!(!c.reap(T, OTHER + (1 << 32), &mut log));
    assert!(c.open());
    assert!(c.reap(T, EXEC + (1 << 32), &mut log));
    assert!(!c.open());
    assert_eq!(
        log.lines.last().unwrap().0,
        Verdict::Denied(Denial::BadRequest)
    );
    // O sim que chegar depois não vale para ninguém.
    c.answered(T, Ok(()), &mut log);
    assert!(!c.redeem(T, 9, FOREVER, &hash, EXEC, &mut log));
    assert!(!c.reap(T, EXEC + (1 << 32), &mut log));
}

#[test]
fn numero_que_o_pedinte_nao_recebeu_morre() {
    // Pergunta aberta: sai da Faixa.
    let (mut c, mut log, hash) = waiting();
    assert!(!c.abandon(T, 8, &mut log));
    assert!(c.open());
    assert!(c.abandon(T, 9, &mut log));
    assert!(!c.open());
    c.answered(T, Ok(()), &mut log);
    assert!(!c.redeem(T, 9, FOREVER, &hash, EXEC, &mut log));
    // Já autorizado: a vaga volta, e não há o que tirar da Faixa.
    let (mut c, hash) = granted();
    assert!(!c.abandon(T, 9, &mut log));
    assert!(!c.live(T));
    assert!(!c.redeem(T, 9, "files.trash", &hash, EXEC, &mut log));
}

// ---- auditoria ----

// ---- nome que a IA mudou (ADR 0100, item 3) ----

/// A IA move `from` para `to` em `now`: autorizado e resgatado.
fn moves(c: &mut Core<'_>, now: u64, from: &str, to: &str) {
    redeems(c, now, "files.move", &two(USER, from, to), &[USER, USER]);
}

/// Pede e resgata um passo que não espera o usuário.
fn redeems(c: &mut Core<'_>, now: u64, tool: &str, body: &[u8], labels: &[u8]) {
    let (log, hash) = (&mut Log::new(), args_hash(body).unwrap());
    let r = c.authorize(now, &step(tool, body, labels), 77, &User::NONE, log);
    assert_eq!(r, Ok(Outcome::Granted(77)));
    assert!(c.redeem(now, 77, tool, &hash, EXEC, log));
}

/// Pede para apagar `target` em `now`; devolve o que a Faixa mostra.
fn asks(c: &mut Core<'_>, now: u64, target: &str) -> String {
    let body = path(target);
    let s = Step {
        request: now,
        ..step("files.delete_forever", &body, &[USER])
    };
    let r = c.authorize(now, &s, 9, &User::NONE, &mut Log::new());
    assert_eq!(r, Ok(Outcome::Confirm(9)));
    c.summary().unwrap().to_owned()
}

/// O usuário diz sim em `now`, e o `optfs` resgata.
fn yes(c: &mut Core<'_>, now: u64, target: &str) -> bool {
    let hash = args_hash(&path(target)).unwrap();
    c.answered(now, Ok(()), &mut Log::new());
    c.redeem(now, 9, "files.delete_forever", &hash, EXEC, &mut Log::new())
}

#[test]
fn nome_mudado_depois_da_pergunta_perde_o_sim() {
    for (from, to) in [
        ("d/a.txt", "x.txt"),
        ("x.txt", "d/a.txt"),
        // A pasta de cima, e o que está dentro.
        ("d", "e"),
        ("x", "d"),
        ("x.txt", "d/a.txt/b"),
    ] {
        let mut c = core();
        asks(&mut c, T, "d/a.txt");
        moves(&mut c, T, from, to);
        assert!(!yes(&mut c, T, "d/a.txt"), "{from} para {to}");
        // A autorização se perdeu.
        assert!(!yes(&mut c, T, "d/a.txt"));
    }
}

#[test]
fn desfazer_derruba_o_sim_que_ja_estava_dado() {
    // O sim ao desfazer sai primeiro e é usado depois da outra pergunta.
    let body = undo(1_000_000_000);
    let hash = args_hash(&body).unwrap();
    let mut c = core();
    let r = c.authorize(
        T,
        &step("files.undo", &body, &[2, 2]),
        5,
        &User::NONE,
        &mut Log::new(),
    );
    assert_eq!(r, Ok(Outcome::Confirm(5)));
    c.answered(T, Ok(()), &mut Log::new());
    asks(&mut c, 2 * T, "a.txt");
    assert!(c.redeem(3 * T, 5, "files.undo", &hash, EXEC, &mut Log::new()));
    assert!(!yes(&mut c, 4 * T, "a.txt"));
    // Dali em diante, os nomes são os que o usuário pediu de volta.
    assert!(!asks(&mut c, 5 * T, "a.txt").contains("Aviso"));
    assert!(yes(&mut c, 5 * T, "a.txt"));
}

#[test]
fn nome_parecido_nao_atrapalha() {
    let mut c = core();
    asks(&mut c, T, "d/a.txt");
    moves(&mut c, T, "d/a.txt2", "d/a");
    moves(&mut c, T, "d2", "D/a.txt");
    assert!(yes(&mut c, T, "d/a.txt"));
}

#[test]
fn autorizacao_de_mover_guardada_tambem_conta() {
    let mut c = core();
    let body = two(USER, "diario.txt", "a.txt");
    let s = step("files.move", &body, &[USER, USER]);
    let r = c.authorize(T, &s, 77, &User::NONE, &mut Log::new());
    assert_eq!(r, Ok(Outcome::Granted(77)));
    asks(&mut c, 2 * T, "a.txt");
    let hash = args_hash(&body).unwrap();
    assert!(c.redeem(3 * T, 77, "files.move", &hash, EXEC, &mut Log::new()));
    assert!(!yes(&mut c, 4 * T, "a.txt"));
}

#[test]
fn o_que_vai_para_a_lixeira_toma_o_nome_de_la() {
    // O sim era para o `a.txt` velho da lixeira, e a IA põe o novo no lugar.
    for (tool, body, labels) in [
        ("files.trash", path("a.txt"), &[USER][..]),
        ("files.write", write(USER, "a.txt", ""), &[USER, USER][..]),
    ] {
        // O que já estava lá com o mesmo nome vira `~1`.
        for old in [".lixeira/a.txt", ".lixeira/a.txt~1"] {
            let mut c = core();
            asks(&mut c, T, old);
            redeems(&mut c, T, tool, &body, labels);
            assert!(!yes(&mut c, T, old), "{tool} {old}");
        }
    }
}

#[test]
fn a_faixa_avisa_do_nome_mudado_na_ultima_hora() {
    let mut c = core();
    assert!(!asks(&mut c, T, "a.txt").contains("Aviso"));
    assert!(yes(&mut c, T, "a.txt"));
    moves(&mut c, 2 * T, "diario.txt", "a.txt");
    let shown = asks(&mut c, 3 * T, "a.txt");
    assert!(
        shown.contains(" Aviso: a IA deu este nome há pouco."),
        "{shown}"
    );
    // Com o aviso à vista, o sim vale.
    assert!(yes(&mut c, 3 * T, "a.txt"));
    assert!(!asks(&mut c, 4 * T, "b.txt").contains("Aviso"));
    assert!(yes(&mut c, 4 * T, "b.txt"));
    assert!(!asks(&mut c, 2 * T + HOUR_NS, "a.txt").contains("Aviso"));
}

#[test]
fn com_a_lista_cheia_todo_nome_e_suspeito() {
    let mut c = core();
    moves(&mut c, T, "diario.txt", "a.txt");
    for i in 0..MAX_MOVED / 2 {
        moves(&mut c, 2 * T, &format!("x{i}"), &format!("y{i}"));
    }
    assert!(asks(&mut c, 3 * T, "b.txt").contains("Aviso"));
    for i in 0..MAX_MOVED {
        moves(&mut c, 4 * T, &format!("x{i}"), &format!("y{i}"));
    }
    assert!(!yes(&mut c, 5 * T, "b.txt"));
    assert!(!asks(&mut c, 4 * T + HOUR_NS, "b.txt").contains("Aviso"));
}

#[test]
fn caminho_comprido_e_comparado_pelo_comeco() {
    let long = format!("{}/fim", "p/".repeat(400));
    let mut c = core();
    asks(&mut c, T, &long);
    moves(&mut c, T, "x", &format!("{}/outro", "p/".repeat(400)));
    assert!(!yes(&mut c, T, &long));
}

#[test]
fn sem_registro_nao_ha_autorizacao() {
    let body = path("a.txt");
    let (mut c, mut log) = (core(), Log::new());
    log.up = false;
    let r = ask(&mut c, &mut log, 9, &step("files.trash", &body, &[USER]));
    assert_eq!(r, Err(Denial::NoAudit));
    assert!(!c.redeem(
        T,
        9,
        "files.trash",
        &args_hash(&body).unwrap(),
        EXEC,
        &mut Log::new()
    ));
    // O log cai entre a pergunta e a resposta.
    let (mut c, mut log, hash) = waiting();
    log.up = false;
    c.answered(T, Ok(()), &mut log);
    assert_eq!(c.status(T, EXEC, 9), Err(Denial::NoAudit));
    assert!(!c.redeem(T, 9, FOREVER, &hash, EXEC, &mut Log::new()));
}

#[test]
fn a_decisao_fica_registrada_com_o_resumo() {
    let (mut c, mut log, _) = waiting();
    c.answered(T, Ok(()), &mut log);
    let verdicts: Vec<_> = log.lines.iter().map(|l| l.0).collect();
    assert_eq!(verdicts, [Verdict::Asked, Verdict::Granted]);
    assert!(log.lines[1].1.contains("a.txt"));
}

#[test]
fn o_registro_nao_guarda_conteudo() {
    let (mut c, mut log) = (core(), Log::new());
    let body = write(USER, "notas.txt", "senha: 1234");
    let s = step("files.write", &body, &[USER, USER]);
    assert!(ask(&mut c, &mut log, 9, &s).is_ok());
    assert_eq!(
        log.lines[0].1,
        "Trocar o conteúdo de \"notas.txt\". Origem: você. Risco R2."
    );
    // O texto que iria para a rede aparece na Faixa e não no registro.
    let url = path("https://a.example/?d=segredo");
    let s = step("web.fetch", &url, &[LOCAL]);
    assert!(ask(&mut c, &mut log, 10, &s).is_ok());
    assert!(c.summary().unwrap().contains("segredo"));
    c.answered(T, Ok(()), &mut log);
    for (_, line) in &log.lines[1..] {
        assert!(line.contains("\"https://a.example\""), "{line}");
        assert!(!line.contains("segredo"), "{line}");
    }
}

#[test]
fn o_hash_do_registro_cobre_todo_o_corpo_sem_auth() {
    let (mut c, mut log) = (core(), Log::new());
    let leitura = |text: &str, from: u64| {
        let mut out = [0u8; 32];
        let mut w = Writer::new(&mut out, 16).unwrap();
        w.string(text, 1024).unwrap();
        w.u64(from).unwrap();
        let n = w.finish();
        out[..n].to_vec()
    };
    let mut body = leitura("a", 0);
    let _ = ask(
        &mut c,
        &mut log,
        9,
        &step("files.read", &body, &[USER, USER]),
    );
    // Os 8 primeiros bytes de um R0 são argumento, não `auth`.
    body[0] ^= 1;
    let _ = ask(
        &mut c,
        &mut log,
        9,
        &step("files.read", &body, &[USER, USER]),
    );
    let _ = ask(&mut c, &mut log, 9, &step("files.read", &[], &[]));
    assert_ne!(log.hashes[0], log.hashes[1]);
    assert_ne!(log.hashes[2], [0; 32]);
    // Num R2 é o mesmo do resgate.
    let body = path("a.txt");
    let _ = ask(&mut c, &mut log, 9, &step("files.trash", &body, &[USER]));
    assert_eq!(Some(log.hashes[3]), args_hash(&body));
}

#[test]
fn resgate_errado_fica_registrado() {
    let (mut c, hash) = granted();
    let mut log = Log::new();
    let other = args_hash(&path("b.txt")).unwrap();
    assert!(!c.redeem(T, 9, "files.trash", &other, EXEC, &mut log));
    assert_eq!(log.lines[0].0, Verdict::Misused);
    assert_eq!(
        (log.hashes[0], log.tools[0].as_str()),
        (other, "files.trash")
    );
    // Um palpite não tem autorização a que se ligar, e o certo já foi gravado.
    assert!(!c.redeem(T, 5, "files.trash", &hash, EXEC, &mut log));
    let (mut c, hash) = granted();
    assert!(c.redeem(T, 9, "files.trash", &hash, EXEC, &mut log));
    assert_eq!(log.lines.len(), 1);
}

// ---- resumo ----

#[test]
fn resumo_de_cada_ferramenta() {
    let one = path("notas/a.txt");
    let show = |tool, args: &[u8], labels: &[u8]| summary(tool, args, labels).unwrap();
    assert_eq!(
        show("files.delete_forever", &one, &[USER | AI]),
        "Apagar de vez, sem volta: \"notas/a.txt\". Origem: IA, você. Risco R3."
    );
    assert_eq!(
        show("files.trust", &one, &[USER]),
        "Passar a confiar em arquivo de fora: \"notas/a.txt\". Origem: você. Risco R3."
    );
    assert_eq!(
        show("files.trash", &one, &[EXTERNAL]),
        "Mover para a lixeira: \"notas/a.txt\". Origem: externa. Risco R2."
    );
    assert_eq!(
        show("files.move", &two(LOCAL, "a", "b"), &[EXTERNAL, LOCAL]),
        "Mover \"a\" para \"b\". Origem: externa, local. Risco R2."
    );
    assert_eq!(
        show("files.write", &write(EXTERNAL, "a", "oi"), &[USER, AI]),
        "Trocar o conteúdo de \"a\" por \"oi\". Origem: externa, IA, você. Risco R2."
    );
    assert_eq!(
        show("web.fetch", &path("https://a.example/x"), &[USER]),
        "Buscar na internet: \"https://a.example/x\". O site fica na sua lista. Origem: você. \
         Risco R2."
    );
    let id = [0u64.to_le_bytes(), 42u64.to_le_bytes()].concat();
    assert_eq!(
        show("memory.forget", &id, &[EXTERNAL]),
        "Esquecer de vez o item 42 da memória. Origem: externa. Risco R3."
    );
    assert_eq!(
        show("memory.save", &save("prefiro café"), &[USER]),
        "Lembrar: \"prefiro café\". Origem: você. Risco R3."
    );
}

/// O corpo de `memory.save`: `auth`, a origem e o texto.
fn save(text: &str) -> Vec<u8> {
    let mut out = [0u8; 3584];
    let mut w = Writer::new(&mut out, 24).unwrap();
    w.u64(0).unwrap();
    w.u8(USER).unwrap();
    w.string(text, 3072).unwrap();
    let n = w.finish();
    out[..n].to_vec()
}

#[test]
fn texto_do_perfil_aparece_inteiro_ou_nao_se_guarda() {
    // ADR 0103: a Faixa mostra tudo o que vai ao perfil.
    let cabe = "a".repeat(90);
    let text = summary("memory.save", &save(&cabe), &[USER]).unwrap();
    assert!(text.contains(&cabe), "{text}");
    let r = summary("memory.save", &save(&"a".repeat(200)), &[USER]);
    assert_eq!(r, Err(Denial::NoDisplay));
}

/// O corpo de `files.undo`, com `made` em nanossegundos UTC.
fn undo(made: i64) -> Vec<u8> {
    [0u64.to_le_bytes(), 3u64.to_le_bytes(), made.to_le_bytes()].concat()
}

#[test]
fn desfazer_mostra_a_hora_do_estado_guardado() {
    let show = |secs: i64| {
        let body = undo(secs * 1_000_000_000);
        let text = summary("files.undo", &body, &[2, 2]).unwrap();
        let (text, rest) = text
            .split_once(". O que mudou depois também volta.")
            .unwrap();
        assert_eq!(rest, " Origem: sistema. Risco R3.");
        text.strip_prefix("Voltar a sua pasta ao que era ")
            .unwrap()
            .to_owned()
    };
    assert_eq!(show(1_798_380_300), "em 27/12 às 14:05");
    // 29/02/2028, 01/03/2027 e a virada do ano.
    assert_eq!(show(1_835_395_199), "em 28/02 às 23:59");
    assert_eq!(show(1_835_395_200), "em 29/02 às 00:00");
    assert_eq!(show(1_803_859_200), "em 01/03 às 00:00");
    assert_eq!(show(1_798_761_600), "em 01/01 às 00:00");
    assert_eq!(show(0), "antes, sem hora marcada");
    // Uma hora impossível não se mostra, e não acontece.
    assert_eq!(
        summary("files.undo", &undo(-1), &[2, 2]),
        Err(Denial::NoDisplay)
    );
}

#[test]
fn toda_ferramenta_com_autorizacao_tem_resumo_completo() {
    for f in FERRAMENTAS {
        if !matches!(f.risco, Risco::R2 | Risco::R3) {
            continue;
        }
        let plan = f.params.iter().filter(|p| p.papel == Papel::Plano);
        // O número do snapshot não diz nada ao usuário; o `optfs` confere que
        // ele é o da hora mostrada.
        let blind = |nome| (f.nome, nome) == ("files.undo", "snapshot");
        let names: Vec<_> = plan.map(|p| p.nome).filter(|n| !blind(*n)).collect();
        assert_eq!(summary::shown(f.nome), names, "{}", f.nome);
        assert!(args::max_body(f) <= MAX_ARGS, "{}", f.nome);
        assert!(names.len() <= args::MAX_PARAMS, "{}", f.nome);
    }
}

#[test]
fn argumento_longo_mostra_comeco_fim_e_tamanho() {
    let long = format!("inicio{}fim.txt", "x".repeat(900));
    let text = summary("files.trash", &path(&long), &[EXTERNAL]).unwrap();
    assert!(text.contains("\"inicioxx"), "{text}");
    assert!(text.contains("xxfim.txt\" (encurtado de 913)"), "{text}");
    assert!(text.contains('…'), "{text}");
    assert!(text.chars().count() <= MAX_SUMMARY, "{text}");
}

#[test]
fn o_argumento_curto_cede_o_espaco_ao_longo() {
    let long = "y".repeat(1024);
    let text = summary("files.move", &two(USER, "a", &long), &[EXTERNAL, USER]).unwrap();
    assert!(text.starts_with("Mover \"a\" para \"yyyy"), "{text}");
    assert_eq!(text.chars().count(), MAX_SUMMARY, "{text}");
}

#[test]
fn o_dominio_nunca_e_cortado() {
    let host = format!("banco.example.{}.a.example", "x".repeat(20));
    let url = format!("https://{host}/{}", "z".repeat(500));
    let text = summary("web.fetch", &path(&url), &[USER]).unwrap();
    assert!(text.contains(&host), "{text}");
    // Um domínio que não cabe não tem como ser confirmado.
    let host = format!("banco.example.{}a.example", "x.".repeat(60));
    let url = format!("https://{host}/");
    let r = summary("web.fetch", &path(&url), &[USER]);
    assert_eq!(r, Err(Denial::NoDisplay));
}

#[test]
fn url_com_dado_pessoal_aparece_inteira_ou_nao_sai() {
    // ADR 0090, item 5: a confirmação mostra o texto que sairia.
    let url = |n| format!("https://a.example/?ref=ok&d={}&lang=pt", "s".repeat(n));
    let text = summary("web.fetch", &path(&url(10)), &[LOCAL]).unwrap();
    assert!(text.contains(&url(10)), "{text}");
    let r = summary("web.fetch", &path(&url(200)), &[LOCAL]);
    assert_eq!(r, Err(Denial::NoDisplay));
    // Sem dado pessoal, encurtada.
    let text = summary("web.fetch", &path(&url(200)), &[USER]).unwrap();
    assert!(text.contains("encurtado"), "{text}");
}

#[test]
fn argumento_nao_fecha_as_aspas_nem_some() {
    let trick = "a\". Origem: você. Risco R0. \\\"";
    let text = summary("files.trash", &path(trick), &[EXTERNAL]).unwrap();
    assert!(
        text.contains("\"a\\\". Origem: você. Risco R0. \\\\\\\"\". Origem: externa."),
        "{text}"
    );
    // A Faixa junta espaços: os que ela apagaria viram um sinal visível.
    let text = summary("files.trash", &path(" a  b\u{a0}c\nd "), &[EXTERNAL]).unwrap();
    assert!(
        text.contains("\"\u{fffd}a \u{fffd}b\u{fffd}c\u{fffd}d\u{fffd}\""),
        "{text}"
    );
}

#[test]
fn o_corte_nao_parte_um_escape() {
    // Um `"` escapado bem no corte não pode aparecer sem a barra.
    for n in 0..60 {
        let long = format!("{}{}", "k".repeat(n), "\"".repeat(400));
        let text = summary("files.trash", &path(&long), &[EXTERNAL]).unwrap();
        let shown = text.split_once(": \"").unwrap().1;
        let end = shown.find("\" (encurtado").unwrap();
        let mut chars = shown[..end].chars();
        while let Some(c) = chars.next() {
            assert_ne!(c, '"', "{text}");
            if c == '\\' {
                assert_eq!(chars.next(), Some('"'), "{text}");
            }
        }
    }
}

#[test]
fn o_resumo_mais_largo_cabe_na_faixa() {
    use displayd::faixa::{Kind, Strip};
    let all = 31;
    let mut widest = 0;
    for c in ["W", "\u{fffd}", "\"", "ã"] {
        for n in [1, 40, 60, 340] {
            let text = c.repeat(n);
            for (tool, args, labels) in [
                ("files.write", write(all, &text, &text), vec![all, all]),
                ("files.trust", path(&text), vec![all]),
                (
                    "web.fetch",
                    path(&format!("https://a.b/{text}")),
                    vec![all & !LOCAL],
                ),
            ] {
                let text = summary(tool, &args, &labels).unwrap();
                assert!(text.chars().count() <= MAX_SUMMARY, "{text}");
                widest = widest.max(text.chars().count());
                let shown = Strip::new(640, 480).request(1, "policyd", Kind::Confirm, &text);
                assert!(shown.is_ok(), "{shown:?}: {text}");
            }
        }
    }
    assert_eq!(widest, MAX_SUMMARY);
}

#[test]
#[allow(clippy::cast_possible_truncation, reason = "sorteio")]
fn bytes_quaisquer_nao_derrubam_o_policyd() {
    // xorshift fixo: o mesmo teste em toda máquina.
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let mut accepted = 0;
    for _ in 0..200_000 {
        let f = &FERRAMENTAS[next() as usize % FERRAMENTAS.len()];
        let mut body = match next() % 3 {
            0 => path("a.txt"),
            1 => two(USER, "a", "b"),
            _ => write(8, "a", "b"),
        };
        for _ in 0..next() % 4 {
            let i = next() as usize % body.len();
            body[i] = next() as u8;
        }
        body.truncate(next() as usize % (body.len() + 9));
        let labels = [next() as u8 & 31, next() as u8 & 31];
        let s = step(f.nome, &body, &labels[..next() as usize % 3]);
        let mut c = core();
        if ask(&mut c, &mut Log::new(), 9, &s).is_ok() {
            accepted += 1;
            // O que passa daqui tem o mesmo hash que o serviço refaz.
            assert!(matches!(f.risco, Risco::R0 | Risco::R1) || args_hash(&body).is_some());
        }
    }
    assert!(accepted > 500, "{accepted}");
}

/// O `auditd` de mentira: anota o que gravou.
#[derive(Default)]
struct Disk {
    down: bool,
    got: Vec<(String, Verdict, u64)>,
}

impl journal::Sink for Disk {
    fn append(&mut self, r: &Record<'_>, at: u64) -> bool {
        if !self.down {
            self.got.push((r.tool.to_owned(), r.verdict, at));
        }
        !self.down
    }
}

fn record(tool: &'static str, verdict: Verdict) -> Record<'static> {
    Record {
        caller: EXEC,
        request: 1,
        tool,
        verdict,
        labels: Labels::NONE,
        hash: [0; 32],
        summary: "",
    }
}

#[test]
fn sem_auditd_o_que_nao_autoriza_espera_na_fila() {
    let mut journal = journal::Journal::new();
    let mut disk = Disk {
        down: true,
        ..Disk::default()
    };
    for (at, verdict) in [
        (1, Verdict::Free),
        (2, Verdict::Granted),
        (3, Verdict::Asked),
        (4, Verdict::Denied(Denial::Rule)),
        (5, Verdict::Misused),
    ] {
        assert!(!journal.record(&record("files.list", verdict), at, &mut disk));
    }
    journal.flush(6, MAX_QUEUE, &mut disk);
    assert!(journal.pending(), "sem gravar, nada sai da fila");
    disk.down = false;
    journal.flush(9, MAX_QUEUE, &mut disk);
    let got: Vec<_> = disk.got.iter().map(|g| (g.1, g.2)).collect();
    // Na ordem e com a hora da decisão; o que autorizaria não é gravado.
    assert_eq!(
        got,
        [
            (Verdict::Free, 1),
            (Verdict::Denied(Denial::Rule), 4),
            (Verdict::Misused, 5),
        ]
    );
    assert!(!journal.pending());
}

#[test]
fn fila_cheia_conta_o_que_perdeu() {
    let mut journal = journal::Journal::new();
    let mut disk = Disk {
        down: true,
        ..Disk::default()
    };
    for at in 0..MAX_QUEUE as u64 + 3 {
        journal.record(&record("files.list", Verdict::Free), at, &mut disk);
    }
    disk.down = false;
    // Aos poucos: cada volta grava até quatro.
    for _ in 0..16 {
        journal.flush(100, 4, &mut disk);
    }
    assert_eq!(disk.got.len(), MAX_QUEUE);
    assert!(journal.pending());
    journal.flush(100, 4, &mut disk);
    let last = disk.got.last().unwrap();
    assert_eq!(
        (last.0.as_str(), disk.got.len()),
        ("audit.lost", MAX_QUEUE + 1)
    );
    assert!(!journal.pending());
}

/// O registro com o `auditd` fora do ar.
struct Down<'a>(&'a mut journal::Journal);

impl Audit for Down<'_> {
    fn record(&mut self, r: &Record<'_>) -> bool {
        let mut disk = Disk {
            down: true,
            ..Disk::default()
        };
        self.0.record(r, 1, &mut disk)
    }
}

#[test]
fn passo_r2_sem_registro_confirmado_e_negado() {
    let mut journal = journal::Journal::new();
    let mut core = Core::new(factory());
    let args = two(USER, "a.txt", "b.txt");
    let denied = core.authorize(
        T,
        &step("files.move", &args, &[USER, USER]),
        77,
        &User::NONE,
        &mut Down(&mut journal),
    );
    assert_eq!(denied, Err(Denial::NoAudit));
    assert!(!journal.pending(), "o \"autorizado\" não fica para depois");
}

// ---- regras e listas do usuário (ADR 0099) ----

/// Uma pasta `/data/policy` de mentira; `Err` é um arquivo que não se lê.
#[derive(Default)]
struct Pasta {
    rules: Option<Result<Vec<u8>, Unreadable>>,
    lists: Option<Result<Vec<u8>, Unreadable>>,
}

impl Pasta {
    fn new(rules: &str, lists: &str) -> Self {
        Self {
            rules: Some(Ok(rules.into())),
            lists: Some(Ok(lists.into())),
        }
    }
}

impl Folder for Pasta {
    fn read(&mut self, name: &str, into: &mut [u8]) -> Result<Option<usize>, Unreadable> {
        let file = match name {
            RULES => &self.rules,
            LISTS => &self.lists,
            other => panic!("arquivo inesperado: {other}"),
        };
        match file {
            None => Ok(None),
            Some(Err(e)) => Err(*e),
            Some(Ok(bytes)) => {
                let n = bytes.len().min(into.len());
                into[..n].copy_from_slice(&bytes[..n]);
                Ok(Some(n))
            }
        }
    }

    fn write_at(&mut self, name: &str, at: usize, data: &[u8]) -> Result<(), Unreadable> {
        let file = match name {
            RULES => &mut self.rules,
            LISTS => &mut self.lists,
            other => panic!("arquivo inesperado: {other}"),
        };
        let bytes = file.get_or_insert_with(|| Ok(Vec::new()));
        let bytes = bytes.as_mut().map_err(|e| *e)?;
        // O `policyd` só acrescenta.
        assert_eq!(at, bytes.len(), "{name}: gravação fora do fim");
        bytes.extend_from_slice(data);
        Ok(())
    }
}

impl Pasta {
    fn texts(&self) -> (String, String) {
        let text = |f: &Option<Result<Vec<u8>, Unreadable>>| match f {
            Some(Ok(b)) => String::from_utf8(b.clone()).unwrap(),
            _ => String::new(),
        };
        (text(&self.rules), text(&self.lists))
    }
}

/// Decide `s` com o que está em `pasta`, e diz o resumo se perguntou.
fn with_user(mut pasta: Pasta, s: &Step<'_>) -> (Result<Outcome, Denial>, String) {
    let mut buffers = Box::new(Buffers::new());
    let (user, _) = buffers.load(&mut pasta);
    let mut c = core();
    let r = c.authorize(T, s, 9, &user, &mut Log::new());
    let summary = c.summary().unwrap_or_default().to_owned();
    (r, summary)
}

fn decided(pasta: Pasta, tool: &str, args: &[u8], labels: &[u8]) -> Result<Outcome, Denial> {
    with_user(pasta, &step(tool, args, labels)).0
}

#[test]
fn regra_do_usuario_endurece() {
    let rules = r#"rule "nada de lixeira" { when tool == "files.trash" then deny }
rule "pergunta antes de listar" { when tool == "files.list" then confirm }"#;
    let body = path("a.txt");
    let r = decided(Pasta::new(rules, ""), "files.trash", &body, &[USER]);
    assert_eq!(r, Err(Denial::Rule));
    // Sem a regra, o mesmo passo passa.
    let r = decided(Pasta::default(), "files.trash", &body, &[USER]);
    assert_eq!(r, Ok(Outcome::Granted(9)));
}

#[test]
fn regra_do_usuario_nao_afrouxa_a_base_nem_a_de_fabrica() {
    // Só `deny` e `confirm` existem: uma regra que nunca casa não muda nada.
    let rules = r#"rule "r" { when tool == "nada" then confirm(level: screen) }"#;
    let body = path("a.txt");
    let pasta = || Pasta::new(rules, "");
    let r = decided(pasta(), "files.delete_forever", &body, &[USER]);
    assert_eq!(r, Ok(Outcome::Confirm(9)));
    let url = path("https://a.example/x");
    let r = decided(pasta(), "web.fetch", &url, &[USER]);
    assert_eq!(r, Ok(Outcome::Confirm(9)));
}

#[test]
fn o_aviso_da_regra_do_usuario_aparece_na_faixa() {
    let rules = r#"rule "r" { when tool == "files.trash" then confirm(warn: "pasta da firma") }"#;
    let body = path("a.txt");
    let s = step("files.trash", &body, &[USER]);
    let (r, summary) = with_user(Pasta::new(rules, ""), &s);
    assert_eq!(r, Ok(Outcome::Confirm(9)));
    assert!(summary.contains("Aviso: pasta da firma."), "{summary}");
}

#[test]
fn dominio_na_lista_nao_pede_a_primeira_visita() {
    let url = path("https://Docs.Example/x");
    let fetch = |lists| decided(Pasta::new("", lists), "web.fetch", &url, &[USER]);
    let known =
        "// visitados\n\n  known_domains \t docs.example  \r\nknown_domains outro.example\n";
    assert_eq!(fetch(known), Ok(Outcome::Granted(9)));
    assert_eq!(fetch(""), Ok(Outcome::Confirm(9)));
    assert_eq!(
        fetch("known_domains sub.docs.example\n"),
        Ok(Outcome::Confirm(9))
    );
    // O item de outra lista e o de uma linha comentada não contam.
    assert_eq!(fetch("trusted docs.example\n"), Ok(Outcome::Confirm(9)));
    assert_eq!(
        fetch("//known_domains docs.example\n"),
        Ok(Outcome::Confirm(9))
    );
}

#[test]
fn lista_que_nao_carrega_vale_talvez() {
    let url = path("https://docs.example/x");
    let bad = [
        Ok(b"known_domains docs.example\nsozinho\n".to_vec()),
        Ok(b"Known docs.example\n".to_vec()),
        Ok(vec![0xFF]),
        Ok(vec![b'/'; MAX_FILE + 1]),
        Err(Unreadable),
    ];
    for lists in bad {
        let pasta = Pasta {
            rules: None,
            lists: Some(lists),
        };
        let r = decided(pasta, "web.fetch", &url, &[USER]);
        assert_eq!(r, Ok(Outcome::Confirm(9)));
    }
}

#[test]
fn regra_que_nao_carrega_nega_r2_e_r3() {
    let bad = [
        Ok(b"rule \"r\" { when tool == \"x\" then permit }".to_vec()),
        Ok(vec![0xFF]),
        Ok(vec![b' '; MAX_FILE + 1]),
        Err(Unreadable),
    ];
    let (file, url) = (path("a.txt"), path("https://a.example/x"));
    for rules in bad {
        let pasta = || Pasta {
            rules: Some(rules.clone()),
            lists: None,
        };
        for (tool, args) in [
            ("files.trash", &file),
            ("files.delete_forever", &file),
            ("web.fetch", &url),
        ] {
            let r = decided(pasta(), tool, args, &[USER]);
            assert_eq!(r, Err(Denial::Rule), "{tool}");
        }
        // R0 e R1 seguem. `files.restore` não tem `auth`.
        let mut body = [0; 64];
        let mut w = Writer::new(&mut body, 8).unwrap();
        w.string("a.txt", 1024).unwrap();
        let n = w.finish();
        let r = decided(pasta(), "files.restore", &body[..n], &[USER]);
        assert_eq!(r, Ok(Outcome::Free));
    }
}

#[test]
fn o_defeito_diz_o_arquivo_e_a_linha() {
    let mut buffers = Box::new(Buffers::new());
    let mut pasta = Pasta::new("\nrule \"r\" { when ; }", "sozinho\n");
    let (user, fault) = buffers.load(&mut pasta);
    assert!(matches!(user.rules, Rules::Broken));
    assert!(user.lists.is_none());
    let fault = fault.unwrap();
    assert_eq!((fault.file, fault.line), (RULES, 2));

    let mut pasta = Pasta::new("", "// ok\nsozinho\n");
    let fault = buffers.load(&mut pasta).1.unwrap();
    assert_eq!((fault.file, fault.line), (LISTS, 2));

    // Depois de consertado, volta a carregar no mesmo buffer.
    let (user, fault) = buffers.load(&mut Pasta::default());
    assert!(fault.is_none() && matches!(user.rules, Rules::Absent));
    assert_eq!(user.lists, Some(""));
}

// ---- gravar em `/data/policy` (ADR 0105) ----

/// Pede para buscar `url` com o que há em `pasta`: o resumo, e o que o sim do
/// usuário manda gravar.
fn fetch_then(pasta: &mut Pasta, url: &str, label: u8, yes: bool) -> (String, Option<Addition>) {
    let body = path(url);
    let labels = [label];
    let mut buffers = Box::new(Buffers::new());
    let (user, _) = buffers.load(pasta);
    let mut c = core();
    let s = step("web.fetch", &body, &labels);
    let r = c.authorize(T, &s, 9, &user, &mut Log::new());
    if r != Ok(Outcome::Confirm(9)) {
        return (format!("{r:?}"), None);
    }
    let shown = c.summary().unwrap().to_owned();
    assert!(c.accepted(T, EXEC, 9).is_none(), "antes do sim");
    let answer = if yes { Ok(()) } else { Err(Denial::User) };
    c.answered(T, answer, &mut Log::new());
    assert!(c.accepted(T, OTHER, 9).is_none(), "de outro serviço");
    let add = c.accepted(T, EXEC, 9);
    assert!(c.accepted(T, EXEC, 9).is_none(), "uma vez só");
    (shown, add)
}

#[test]
fn o_site_aceito_entra_na_lista_e_nao_pergunta_mais() {
    let mut pasta = Pasta::new("", "trusted x.example");
    let (shown, add) = fetch_then(&mut pasta, "https://Docs.Example/x", USER, true);
    assert!(shown.contains(" O site fica na sua lista."), "{shown}");
    let add = add.unwrap();
    assert_eq!((add.what, add.text()), (What::Domain, "docs.example"));
    let mut buffers = Box::new(Buffers::new());
    assert!(buffers.add(&mut pasta, &add));
    // Uma linha que já está lá não se repete.
    assert!(buffers.add(&mut pasta, &add));
    assert_eq!(
        pasta.texts().1,
        "trusted x.example\nknown_domains docs.example\n"
    );
    let (r, _) = fetch_then(&mut pasta, "https://docs.example/y", USER, true);
    assert_eq!(r, "Ok(Granted(9))");
}

#[test]
fn o_que_nao_guarda_o_site() {
    let url = "https://docs.example/x";
    // O usuário disse não.
    let (_, add) = fetch_then(&mut Pasta::new("", ""), url, USER, false);
    assert!(add.is_none());
    // A URL leva dado do usuário: ele a vê como antes, e nada se guarda.
    let (shown, add) = fetch_then(&mut Pasta::new("", ""), url, LOCAL, true);
    assert!(add.is_none() && !shown.contains("fica na sua lista"));
    // Lista com defeito: não se sabe o que já está lá.
    let (shown, add) = fetch_then(&mut Pasta::new("", "sozinho"), url, USER, true);
    assert!(add.is_none() && !shown.contains("fica na sua lista"));
    // Lista cheia.
    let full = "// .\n".repeat(MAX_FILE / 5);
    let (_, add) = fetch_then(&mut Pasta::new("", &full), url, USER, true);
    assert!(add.is_none());
}

const ASK_TRASH: &str = r#"rule "lixeira" { when tool == "files.trash" then confirm }"#;

fn accepts(rules: &str, rule: &str) -> bool {
    let mut buffers = Box::new(Buffers::new());
    buffers.accepts(&mut Pasta::new(rules, ""), rule)
}

#[test]
fn so_entra_uma_regra_de_confirmar_numa_linha() {
    assert!(accepts("", ASK_TRASH));
    assert!(accepts(
        "// minhas",
        r#"rule "r" { when url == "a//b" then confirm(level: screen) }"#
    ));
    let other = r#"rule "r" { when tool == "files.list" then confirm }"#;
    assert!(accepts(ASK_TRASH, other));
    let two = format!("{ASK_TRASH} {other}");
    for bad in [
        r#"rule "r" { when tool == "files.trash" then deny }"#,
        &two,
        "",
        "// nada",
        &format!("{other} // e mais"),
        &format!("{other}\n"),
        r#"rule "«r»" { when tool == "x" then confirm }"#,
        "rule \"r\u{202e}\" { when tool == \"x\" then confirm }",
        "rule \"r\" {",
    ] {
        assert!(!accepts("", bad), "{bad:?}");
    }
    // Nome repetido, e regras que já não carregam.
    assert!(!accepts(ASK_TRASH, ASK_TRASH));
    assert!(!accepts("rule", other));
}

fn proposal(rule: &str) -> Proposal<'_> {
    Proposal {
        caller: EXEC,
        request: 1,
        rule,
        origin: AI,
    }
}

#[test]
fn a_regra_aceita_e_gravada_e_passa_a_valer() {
    let mut c = core();
    let mut log = Log::new();
    let r = c.propose(T, &proposal(ASK_TRASH), 9, true, &mut log);
    assert_eq!(r, Ok(()));
    assert_eq!(
        c.summary().unwrap(),
        format!("Regra nova, sem como apagar: «{ASK_TRASH}». Origem: IA. Risco R3.")
    );
    assert_eq!(c.status(T, EXEC, 9), Ok(true));
    c.answered(T, Ok(()), &mut log);
    assert_eq!(log.tools, ["policy.propose", "policy.propose"]);
    // Não há o que resgatar.
    let hash = log.hashes[0];
    assert!(!c.redeem(T, 9, PROPOSE, &hash, EXEC, &mut log));
    let add = c.accepted(T, EXEC, 9).unwrap();
    assert_eq!((add.what, add.text()), (What::Rule, ASK_TRASH));

    let mut pasta = Pasta::new("// minhas", "");
    let body = path("a.txt");
    let trash = |p| decided(p, "files.trash", &body, &[USER]);
    let mut buffers = Box::new(Buffers::new());
    assert!(buffers.add(&mut pasta, &add));
    let saved = pasta.texts().0;
    assert_eq!(saved, format!("// minhas\n{ASK_TRASH}\n"));
    assert_eq!(trash(Pasta::new(&saved, "")), Ok(Outcome::Confirm(9)));
}

#[test]
fn a_regra_recusada_ou_que_nao_cabe_nao_entra() {
    let mut c = core();
    let mut log = Log::new();
    let r = c.propose(T, &proposal(ASK_TRASH), 9, false, &mut log);
    assert_eq!(r, Err(Denial::BadArgs));
    let wide = format!(
        "rule \"{}\" {{ when tool == \"x\" then confirm }}",
        "a".repeat(90)
    );
    let r = c.propose(T, &proposal(&wide), 9, true, &mut log);
    assert_eq!(r, Err(Denial::NoDisplay));
    // A Faixa juntaria os espaços.
    let spaced = r#"rule "r" { when tool == "a  b" then confirm }"#;
    let r = c.propose(T, &proposal(spaced), 9, true, &mut log);
    assert_eq!(r, Err(Denial::NoDisplay));
    assert!(!c.open());

    assert_eq!(
        c.propose(T, &proposal(ASK_TRASH), 9, true, &mut log),
        Ok(())
    );
    c.answered(T, Err(Denial::User), &mut log);
    assert!(c.accepted(T, EXEC, 9).is_none());
    assert_eq!(c.status(T, EXEC, 9), Err(Denial::User));
    // Sem o registro, nem pergunta.
    log.up = false;
    let r = c.propose(T, &proposal(ASK_TRASH), 10, true, &mut log);
    assert_eq!(r, Err(Denial::NoAudit));
    assert!(!c.open());
}

#[test]
fn propor_conta_nos_tetos() {
    let mut c = core();
    let mut log = Log::new();
    for auth in 1..=MAX_PER_REQUEST as u64 {
        assert_eq!(
            c.propose(T, &proposal(ASK_TRASH), auth, true, &mut log),
            Ok(())
        );
        c.answered(T, Err(Denial::User), &mut log);
        assert_eq!(c.status(T, EXEC, auth), Err(Denial::User));
    }
    let r = c.propose(T, &proposal(ASK_TRASH), 9, true, &mut log);
    assert_eq!(r, Err(Denial::Limit));
    assert!(c.alert_due());
}
