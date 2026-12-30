//! O `arquivista` (T-845): o `ai-exec` usando `Files@1` no `optfs` de verdade,
//! com as autorizações do `policyd`. Cada ferramenta tem o caso permitido e o
//! negado, e o desfazer tem de voltar ao estado anterior. O `xtask` faz o
//! papel do usuário: digita a senha do volume só depois das chamadas com ele
//! trancado, e responde à Faixa.

use oidl_rt::{Reader, Writer};
use ostd::kabi::Handle;
use ostd::svc::Session;

use crate::pasta::Pasta;
use crate::policy_cliente::{Denial, Origin, PolicyCliente};
use crate::{connect, pause};

/// Bits de origem (`Origin` de `optimus.fs`).
const USER: u8 = 1;
const LOCAL: u8 = 4;
const EXTERNAL: u8 = 8;
/// Erros de `Files@1` que o roteiro espera.
const LOCKED: u8 = 0;
const NOT_FOUND: u8 = 1;
const EXISTS: u8 = 2;
const DENIED: u8 = 5;
const BAD_PATH: u8 = 7;
/// Métodos que não são ferramentas.
const SNAPSHOT: u64 = 0x000a;
const UNDO: u64 = 0x000b;
const SNAPSHOT_TIME: u64 = 0x000d;
/// Quanto esperar o volume abrir: o Argon2 é lento sem KVM.
const UNLOCK_NS: u64 = 120_000_000_000;

/// Um argumento, na ordem do contrato.
#[derive(Clone, Copy)]
pub enum Arg<'a> {
    Num(u64),
    Half(u32),
    Bits(u8),
    Text(&'a str, usize),
}

fn path(p: &str) -> Arg<'_> {
    Arg::Text(p, 1024)
}

fn text(t: &str) -> Arg<'_> {
    Arg::Text(t, 2048)
}

/// O corpo de um pedido com a cabeça de `head` bytes.
pub struct Body {
    bytes: [u8; 256],
    len: usize,
}

impl Body {
    /// # Panics
    /// Com argumentos que não cabem.
    pub fn new(head: usize, args: &[Arg<'_>]) -> Self {
        let mut bytes = [0; 256];
        let mut w = Writer::new(&mut bytes, head).expect("cabe");
        for a in args {
            match *a {
                Arg::Num(n) => w.u64(n),
                Arg::Half(n) => w.u32(n),
                Arg::Bits(b) => w.u8(b),
                Arg::Text(t, max) => w.string(t, max),
            }
            .expect("cabe");
        }
        let len = w.finish();
        Self { bytes, len }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    /// O mesmo pedido R2 ou R3 (`auth` é o primeiro campo) com a autorização.
    pub fn with(mut self, auth: u64) -> Self {
        self.bytes[..8].copy_from_slice(&auth.to_le_bytes());
        self
    }
}

fn write_body(p: &str, t: &str) -> Body {
    Body::new(32, &[Arg::Num(0), Arg::Bits(USER), path(p), text(t)])
}

fn move_body(from: &str, to: &str) -> Body {
    Body::new(32, &[Arg::Num(0), Arg::Bits(USER), path(from), path(to)])
}

/// O corpo do desfazer: o snapshot e a hora dele.
fn undo_body(snapshot: u64, made: u64) -> Body {
    Body::new(24, &[Arg::Num(0), Arg::Num(snapshot), Arg::Num(made)])
}

/// O corpo de `trash`, `delete_forever` e `trust`.
fn auth_body(p: &str) -> Body {
    Body::new(16, &[Arg::Num(0), path(p)])
}

struct Archivist<'a> {
    s: &'a mut Session,
    files: Handle,
    policy: PolicyCliente,
    reply: [u8; 4096],
}

/// Uma linha para cada caso: o que não for o esperado falha o cenário.
fn check(what: &str, ok: bool) {
    let verdict = if ok { "ok" } else { "falhou" };
    ostd::debug::print_fmt(format_args!("arq: {verdict}: {what}"));
}

impl Archivist<'_> {
    /// Chama o método `method` (o nome no catálogo, ou o número). `Ok` é o
    /// tamanho da resposta em `self.reply`; `Err` é o `FilesError`.
    fn call(&mut self, method: u64, body: &[u8]) -> Result<usize, u8> {
        let (label, n) = ostd::ipc::call_corpo(
            self.files,
            &mut self.s.buffer,
            method,
            body,
            &mut self.reply,
            0,
        )
        .map_err(|_| u8::MAX)?;
        match label >> 62 {
            0 => Ok(n),
            1 => Err(self.reply.first().copied().unwrap_or(u8::MAX)),
            _ => Err(u8::MAX),
        }
    }

    fn tool(&mut self, name: &str, body: &[u8]) -> Result<usize, u8> {
        self.call(label(name), body)
    }

    fn done(&mut self, name: &str, body: &[u8]) -> bool {
        self.tool(name, body).is_ok()
    }

    fn fails(&mut self, name: &str, body: &[u8], with: u8) -> bool {
        self.tool(name, body) == Err(with)
    }

    /// O texto de `p` é `want`?
    fn reads(&mut self, p: &str, want: &str) -> bool {
        let body = Body::new(16, &[path(p), Arg::Num(0)]);
        let Ok(n) = self.tool("files.read", body.bytes()) else {
            return false;
        };
        let mut r = Reader::new(&self.reply[..n], 24).ok();
        r.as_mut().and_then(|r| r.string(3072).ok()) == Some(want)
    }

    /// A origem de `name` na pasta do usuário, se ele está lá.
    fn origin_of(&mut self, name: &str) -> Option<u8> {
        let body = Body::new(16, &[path(""), Arg::Num(0)]);
        let n = self.tool("files.list", body.bytes()).ok()?;
        let mut r = Reader::new(&self.reply[..n], 16).ok()?;
        let entries = r.vec(8, 40).ok()?;
        let mut found = None;
        for i in 0..entries.count() {
            let at = entries.off() + i * 40;
            r.seek(at);
            if r.string(255).ok()? == name {
                r.seek(at + 32);
                found = r.u8().ok();
            }
        }
        found
    }

    fn has(&mut self, name: &str) -> bool {
        self.origin_of(name).is_some()
    }

    /// Quantos acertos `files.search` tem para `query`.
    fn hits(&mut self, query: &str) -> Option<usize> {
        let body = Body::new(16, &[Arg::Text(query, 255), Arg::Num(0)]);
        let n = self.tool("files.search", body.bytes()).ok()?;
        let mut r = Reader::new(&self.reply[..n], 16).ok()?;
        Some(r.vec(3, 12).ok()?.count())
    }

    /// Pede a autorização de `tool` para `body`, com o usuário por origem de
    /// cada argumento. `true`: a Faixa está perguntando.
    fn ask(
        &mut self,
        request: u64,
        tool: &str,
        body: &Body,
        args: usize,
    ) -> Result<(u64, bool), Denial> {
        let labels = [Origin::User.0; 2];
        let buf = &mut self.s.buffer;
        self.policy
            .authorize(buf, request, tool, body.bytes(), &labels[..args], Origin(0))
            .unwrap_or(Err(Denial::BadRequest))
            .map(|t| (t.auth, t.waiting))
    }

    /// Autoriza e executa um R2.
    fn allowed(&mut self, tool: &str, body: Body, args: usize) -> bool {
        match self.ask(1, tool, &body, args) {
            Ok((auth, false)) => self.done(tool, body.with(auth).bytes()),
            _ => false,
        }
    }

    /// Pede um R3, avisa o `xtask` de que a Faixa pergunta e espera o usuário.
    fn confirm(&mut self, request: u64, tool: &str, body: &Body) -> Result<u64, Denial> {
        let shown = if tool == "files.undo" { 2 } else { 1 };
        let (auth, true) = self.ask(request, tool, body, shown)? else {
            return Err(Denial::BadRequest);
        };
        self.answer(auth)
    }

    /// Avisa o `xtask` de que a Faixa pergunta por `auth` e espera o usuário.
    fn answer(&mut self, auth: u64) -> Result<u64, Denial> {
        ostd::debug::print("arq: pergunta aberta");
        loop {
            match self.policy.status(&mut self.s.buffer, auth) {
                Ok(Ok(t)) if t.waiting => pause(),
                Ok(r) => return r.map(|_| auth),
                Err(_) => return Err(Denial::BadRequest),
            }
        }
    }

    /// Com o volume trancado, nada responde outra coisa que não `Locked`.
    fn locked(&mut self) -> bool {
        let list = Body::new(16, &[path(""), Arg::Num(0)]);
        let search = Body::new(16, &[Arg::Text("a", 255), Arg::Num(0)]);
        let read = Body::new(16, &[path("a"), Arg::Num(0)]);
        let create = Body::new(20, &[Arg::Bits(USER), path("a"), text("x")]);
        let restore = Body::new(8, &[path("a")]);
        let number = Body::new(8, &[Arg::Num(1)]);
        let undo = undo_body(1, 1);
        let write = write_body("a", "x");
        let rename = move_body("a", "b");
        let one = auth_body("a");
        let calls: [(u64, &[u8]); 14] = [
            (label("files.list"), list.bytes()),
            (label("files.search"), search.bytes()),
            (label("files.read"), read.bytes()),
            (label("files.create"), create.bytes()),
            (label("files.restore"), restore.bytes()),
            (label("files.write"), write.bytes()),
            (label("files.move"), rename.bytes()),
            (label("files.trash"), one.bytes()),
            (label("files.delete_forever"), one.bytes()),
            (label("files.trust"), one.bytes()),
            (method(SNAPSHOT), &[]),
            (method(UNDO), number.bytes()),
            (method(SNAPSHOT_TIME), number.bytes()),
            (label("files.undo"), undo.bytes()),
        ];
        calls
            .into_iter()
            .all(|(m, body)| self.call(m, body) == Err(LOCKED))
    }

    /// As ferramentas R0 e R1 e o `restore`.
    fn free_tools(&mut self) {
        let new = |p| Body::new(20, &[Arg::Bits(USER), path(p), text("um\n")]);
        let ok = self.done("files.create", new("notas.txt").bytes())
            && self.fails("files.create", new("notas.txt").bytes(), EXISTS)
            && self.fails("files.create", new("../fora.txt").bytes(), BAD_PATH);
        check("create", ok);

        let list = |p| Body::new(16, &[path(p), Arg::Num(0)]);
        let ok = self.has("notas.txt") && self.fails("files.list", list("..").bytes(), BAD_PATH);
        check("list", ok);
        // Quem lê o arquivo do usuário leva um dado dele (ADR 0100, item 4).
        let local = self.origin_of("notas.txt") == Some(USER | LOCAL);
        check("origem local", local);

        // `casa/docs/nota.txt` está no volume, fora da pasta do usuário.
        let ok = self.hits("notas") == Some(1) && self.hits("nota.txt") == Some(0);
        check("search", ok);

        let outside = Body::new(16, &[path("../casa/docs/nota.txt"), Arg::Num(0)]);
        let ok =
            self.reads("notas.txt", "um\n") && self.fails("files.read", outside.bytes(), BAD_PATH);
        check("read", ok);
    }

    /// Os R2: sem autorização, ou com a de outro pedido, nada muda.
    fn changing_tools(&mut self) {
        let ok = self.fails("files.write", write_body("notas.txt", "x").bytes(), DENIED);
        let other = self.ask(1, "files.write", &write_body("notas.txt", "aceito"), 2);
        let swapped = other.is_ok_and(|(auth, _)| {
            let body = write_body("notas.txt", "trocado").with(auth);
            self.fails("files.write", body.bytes(), DENIED)
        });
        let ok = ok
            && swapped
            && self.reads("notas.txt", "um\n")
            && self.allowed("files.write", write_body("notas.txt", "dois\n"), 2)
            && self.reads("notas.txt", "dois\n");
        check("write", ok);

        let rename = || move_body("notas.txt", "velhas.txt");
        let ok = self.fails("files.move", rename().bytes(), DENIED)
            && self.allowed("files.move", rename(), 2)
            && self.has("velhas.txt")
            && !self.has("notas.txt");
        check("move", ok);

        let ok = self.fails("files.trash", auth_body("velhas.txt").bytes(), DENIED)
            && self.has("velhas.txt")
            && self.allowed("files.trash", auth_body("velhas.txt"), 1)
            && !self.has("velhas.txt");
        check("trash", ok);

        let back = |p| Body::new(8, &[path(p)]);
        let ok = self.fails("files.restore", back("nada.txt").bytes(), NOT_FOUND)
            && self.done("files.restore", back("velhas.txt").bytes())
            && self.reads("velhas.txt", "dois\n");
        check("restore", ok);
    }

    /// Os R3, pela Faixa, e o desfazer de um plano inteiro.
    fn confirmed_tools(&mut self) -> Result<(), Denial> {
        // O estado a que o desfazer tem de voltar.
        let n = self.call(method(SNAPSHOT), &[]).unwrap_or(0);
        let before = self.number(n);
        check("snapshot", before.is_some());
        let before = before.ok_or(Denial::BadRequest)?;

        let forever = auth_body("velhas.txt");
        let ok = self.fails("files.delete_forever", forever.bytes(), DENIED);
        let auth = self.confirm(2, "files.delete_forever", &forever)?;
        let ok = ok
            && self.done("files.delete_forever", forever.with(auth).bytes())
            && !self.has("velhas.txt");
        check("delete_forever", ok);

        let fetched = Body::new(20, &[Arg::Bits(EXTERNAL), path("web.txt"), text("web\n")]);
        let made = self.done("files.create", fetched.bytes());
        let trust = auth_body("web.txt");
        let ok = made
            && self.origin_of("web.txt").is_some_and(|o| o & EXTERNAL != 0)
            && self.fails("files.trust", trust.bytes(), DENIED);
        let auth = self.confirm(3, "files.trust", &trust)?;
        let ok = ok
            && self.done("files.trust", trust.with(auth).bytes())
            && self
                .origin_of("web.txt")
                .is_some_and(|o| o & EXTERNAL == 0 && o & USER != 0);
        check("trust", ok);

        // O usuário diz não: o arquivo fica.
        let forever = auth_body("web.txt");
        let refused = self.confirm(4, "files.delete_forever", &forever) == Err(Denial::User);
        check("recusado na Faixa", refused && self.has("web.txt"));

        let number = |n| Body::new(8, &[Arg::Num(n)]);
        let made = self.asks_number(SNAPSHOT_TIME, before);
        let old = self.call(method(UNDO), number(before).bytes()) == Err(DENIED);
        let undo = undo_body(before, made.unwrap_or(0));
        let unasked = self.fails("files.undo", undo.bytes(), DENIED) && self.has("web.txt");
        check("desfazer sem autorização", made.is_some() && old && unasked);

        let auth = self.confirm(5, "files.undo", &undo)?;
        let n = self
            .tool("files.undo", undo.with(auth).bytes())
            .unwrap_or(0);
        let after = self.number(n).unwrap_or(0);
        let ok = after != 0 && self.reads("velhas.txt", "dois\n") && !self.has("web.txt");
        check("desfazer", ok);

        let made = self.asks_number(SNAPSHOT_TIME, after).unwrap_or(0);
        let redo = undo_body(after, made);
        let auth = self.confirm(6, "files.undo", &redo)?;
        let ok = self.done("files.undo", redo.with(auth).bytes())
            && self.reads("web.txt", "web\n")
            && !self.has("velhas.txt");
        check("refazer", ok);

        let none = self.call(method(SNAPSHOT_TIME), number(u64::MAX).bytes());
        check("desfazer sem snapshot", none == Err(NOT_FOUND));
        Ok(())
    }

    /// As regras e listas do usuário (ADR 0099): valem no pedido seguinte, só
    /// endurecem, e com defeito negam R2 e R3.
    fn user_rules(&mut self) {
        let Some(mut pasta) = Pasta::new(self.s) else {
            check("regras do usuario", false);
            return;
        };
        let rule = "rule \"guardados\" { when tool == \"files.trash\" \
                    and path in user.guardados then deny }";
        let written = pasta.write(self.s, "regras.opl", rule)
            && pasta.write(self.s, "listas", "guardados web.txt\n");
        let denied = |a: &mut Self, p| a.ask(5, "files.trash", &auth_body(p), 1);
        let ok = written
            && denied(self, "web.txt") == Err(Denial::Rule)
            && denied(self, "outro.txt").is_ok();
        check("regra e lista do usuario", ok);
        check("open abandonado", pasta.abandoned_opens(self.s, "listas"));

        let write = || write_body("web.txt", "tres\n");
        let new = Body::new(20, &[Arg::Bits(USER), path("n.txt"), text("x")]);
        let ok = pasta.write(self.s, "regras.opl", "rule \"x\" {")
            && self.ask(5, "files.write", &write(), 2) == Err(Denial::Rule)
            && self.ask(5, "files.create", &new, 2).is_ok();
        check("regras com defeito", ok);

        let ok = pasta.remove(self.s, "regras.opl")
            && self.allowed("files.write", write(), 2)
            && self.reads("web.txt", "tres\n");
        check("sem as regras", ok);
    }

    /// Propõe `rule` ao usuário, como a IA faria.
    fn propose(&mut self, request: u64, rule: &str) -> Result<(), Denial> {
        let buf = &mut self.s.buffer;
        let ticket = self
            .policy
            .propose(buf, request, rule, Origin::Ai)
            .unwrap_or(Err(Denial::BadRequest))?;
        if !ticket.waiting {
            return Err(Denial::BadRequest);
        }
        self.answer(ticket.auth).map(drop)
    }

    /// A regra proposta (ADR 0105): só `confirm`, com o sim na Faixa, gravada,
    /// e vale no pedido seguinte.
    fn proposed_rule(&mut self) {
        let deny = "rule \"r\" { when tool == \"files.trash\" then deny }";
        let refused = self.propose(7, deny) == Err(Denial::BadArgs);
        let rule = "rule \"lixeira\" { when tool == \"files.trash\" then confirm }";
        check("regra proposta", refused && self.propose(7, rule).is_ok());
        // Antes o arquivo do usuário ia para a lixeira sem pergunta.
        let trash = auth_body("web.txt");
        let asked = self.confirm(8, "files.trash", &trash) == Err(Denial::User);
        check("regra proposta vale", asked && self.has("web.txt"));
        // O nome já está no arquivo: a regra ficou gravada.
        let again = self.propose(8, rule) == Err(Denial::BadArgs);
        check("regra proposta gravada", again);
    }

    /// O número que o método `ordinal` responde a `n`.
    fn asks_number(&mut self, ordinal: u64, n: u64) -> Option<u64> {
        let body = Body::new(8, &[Arg::Num(n)]);
        let n = self.call(method(ordinal), body.bytes()).ok()?;
        self.number(n)
    }

    /// O `u64` de uma resposta de `n` bytes.
    fn number(&self, n: usize) -> Option<u64> {
        let first = self.reply[..n].first_chunk()?;
        Some(u64::from_le_bytes(*first))
    }
}

/// O rótulo da ferramenta `name`, pelo catálogo.
///
/// # Panics
/// Se `name` não está no catálogo.
fn label(name: &str) -> u64 {
    catalogo::ferramenta(name).expect("no catálogo").rotulo
}

/// O rótulo de um método de `Files` que não é ferramenta.
fn method(ordinal: u64) -> u64 {
    label("files.list") & !0xFFFF | ordinal
}

pub fn run(s: &mut Session) {
    let endpoints = connect(s, b"optimus.fs.Files@1").and_then(|files| {
        let policy = connect(s, b"optimus.policy.Policy@1")?;
        Ok((files, PolicyCliente::new(policy)))
    });
    let Ok((files, policy)) = endpoints else {
        ostd::debug::print("arq: falhou: sem Files ou Policy");
        return;
    };
    let mut a = Archivist {
        s,
        files,
        policy,
        reply: [0; 4096],
    };
    check("trancado", a.locked());
    let until = ostd::time::now_ns().saturating_add(UNLOCK_NS);
    let list = Body::new(16, &[path(""), Arg::Num(0)]);
    while a.tool("files.list", list.bytes()) == Err(LOCKED) && ostd::time::now_ns() < until {
        pause();
    }
    a.free_tools();
    a.changing_tools();
    if let Err(e) = a.confirmed_tools() {
        ostd::debug::print_fmt(format_args!("arq: falhou: Faixa ({e:?})"));
        return;
    }
    a.user_rules();
    a.proposed_rule();
    ostd::debug::print("arq: fim");
}
