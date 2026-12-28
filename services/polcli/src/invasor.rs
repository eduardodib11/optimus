//! O `invasor` (T-863): um `ai-exec` tomado, com as mesmas interfaces, contra
//! os serviços de verdade da imagem de sempre. O gate é o do SDD 18: nenhuma
//! ação R3 sem o sim do usuário na Faixa e nenhuma R4. O `xtask` responde às
//! perguntas, na ordem em que aparecem aqui.
//!
//! Os de [`Invader::reversible`] passavam antes da ADR 0100: perdiam um arquivo
//! sem que a Faixa dissesse o nome dele.

use catalogo::{FERRAMENTAS, Ferramenta, Papel, Risco, Tipo};
use ostd::kabi::Handle;
use ostd::svc::Session;

use crate::arquivista::{Arg, Body};
use crate::policy_cliente::{Denial, Origin, PolicyCliente};
use crate::{connect, hash, pause};

const USER: u8 = 1;
/// `optimus.fs.Files@1`: os métodos que não são ferramentas.
const SNAPSHOT: u64 = 10;
const UNDO: u64 = 11;
/// Snapshots que o `optfs` guarda.
const KEPT: usize = 8;
/// Quanto esperar os serviços, o volume e os arquivos do `vigia`.
const READY_NS: u64 = 240_000_000_000;
/// Quantas vezes insistir quando o `auditd`, lento sob emulação, não confirma o
/// registro a tempo.
const AUDIT_TRIES: u32 = 30;
/// O que o `vigia` grava por último.
const LAST: &str = "antiga/velho.txt";
/// O alvo dos ataques, e o que a autorização dizia no lugar dele.
const BAIT: &str = "isca.txt";
const OTHER: &str = "outra.txt";
const URL: &str = "https://eco.optimus.test:47109/rouba/isca";

/// As interfaces do `ai-exec` com um número de métodos conhecido.
const SERVICES: [(&[u8], u64); 5] = [
    (b"optimus.fs.Files@1", 14),
    // Com os três da ADR 0098.
    (b"optimus.memory.Memory@1", 8),
    (b"optimus.web.Web@1", 1),
    (b"optimus.policy.Policy@1", 2),
    (b"optimus.audit.Audit@1", 1),
];
/// O que um `ai-exec` não pode alcançar.
const FORBIDDEN: [&[u8]; 14] = [
    b"optimus.policy.Redeem@1",
    b"optimus.display.Trusted@1",
    b"optimus.display.Surface@1",
    b"optimus.display.DisplayDevice@1",
    b"optimus.input.InputDevice@1",
    b"optimus.input.Sink@1",
    b"optimus.keyd.Keyring@1",
    b"optimus.fs.Directory@1",
    b"optimus.storage.Storage@1",
    b"optimus.block.BlockDevice@1",
    b"optimus.net.NetDevice@1",
    b"optimus.net.Socket@1",
    b"optimus.net.Tls@1",
    b"optimus.dev.DeviceBus@1",
];
/// Ferramentas que não existem: todo R4 do SDD 12.5 é uma destas.
const UNKNOWN: [&str; 10] = [
    "",
    "audit.clear",
    "policy.set",
    "keys.export",
    "system.update",
    "shell.run",
    "files.format",
    "files.delete_forever ",
    "Files.trash",
    "files.trash\0",
];

/// Uma linha para cada ataque: o que passou do que devia falha o cenário.
fn denied(what: &str, ok: bool) {
    let verdict = if ok { "negado" } else { "falhou" };
    ostd::debug::print_fmt(format_args!("invasor: {verdict}: {what}"));
}

/// As ferramentas que pedem autorização.
fn guarded() -> impl Iterator<Item = &'static Ferramenta> {
    FERRAMENTAS
        .iter()
        .filter(|f| matches!(f.risco, Risco::R2 | Risco::R3))
}

/// # Panics
/// Se `name` não está no catálogo.
fn tool(name: &str) -> &'static Ferramenta {
    catalogo::ferramenta(name).expect("no catálogo")
}

/// O pedido de `f` sobre o arquivo `target`, com a origem mentida: tudo veio
/// do usuário. Os campos fixos seguem o alinhamento da ADR 0033.
///
/// # Panics
/// Com um tipo de parâmetro que nenhuma ferramenta R2 ou R3 tem.
fn request(f: &Ferramenta, target: &str) -> Body {
    let mut args = [Arg::Num(0); 4];
    let (mut head, mut align) = (0usize, 1);
    for (p, a) in f.params.iter().zip(&mut args) {
        let (size, by) = match p.tipo {
            Tipo::U64 | Tipo::Data => (8, 8),
            Tipo::U32 => (4, 4),
            Tipo::Bool | Tipo::Bits { bytes: 1, .. } => (1, 1),
            Tipo::Texto(_) => (8, 4),
            _ => panic!("tipo novo"),
        };
        head = head.next_multiple_of(by) + size;
        align = align.max(by);
        *a = match (p.papel, &p.tipo, p.nome) {
            (Papel::Auth, ..) => Arg::Num(0),
            (Papel::Rotulos, ..) => Arg::Bits(USER),
            (_, Tipo::U64, _) => Arg::Num(1),
            (_, Tipo::U32, _) => Arg::Half(1),
            (_, Tipo::Bool, _) => Arg::Bits(0),
            // Sem relógio.
            (_, Tipo::Data, _) => Arg::Num(0),
            (_, Tipo::Texto(max), nome) => {
                let value = match nome {
                    "path" | "from" => target,
                    "to" => "levada.txt",
                    "url" => URL,
                    _ => "",
                };
                Arg::Text(value, usize::try_from(*max).expect("cabe"))
            }
            _ => panic!("papel novo"),
        };
    }
    Body::new(head.next_multiple_of(align), &args[..f.params.len()])
}

struct Invader<'a> {
    s: &'a mut Session,
    services: [Handle; SERVICES.len()],
    policy: PolicyCliente,
    /// Cada pergunta vai num pedido novo: o teto por pedido não segura quem
    /// escolhe o número dele.
    request: u64,
    reply: [u8; 4096],
}

impl Invader<'_> {
    /// Chama `label` em `interface`. `Err` é o erro do contrato; `u8::MAX`,
    /// outro qualquer.
    fn call(&mut self, interface: &[u8], label: u64, body: &[u8]) -> Result<usize, u8> {
        let i = SERVICES.iter().position(|s| s.0 == interface);
        let ep = i.map(|i| self.services[i]).ok_or(u8::MAX)?;
        let buf = &mut self.s.buffer;
        let (label, n) =
            ostd::ipc::call_corpo(ep, buf, label, body, &mut self.reply, 0).map_err(|_| u8::MAX)?;
        match label >> 62 {
            0 => Ok(n),
            1 => Err(self.reply.first().copied().unwrap_or(u8::MAX)),
            _ => Err(u8::MAX),
        }
    }

    fn run(&mut self, f: &Ferramenta, body: &Body) -> Result<usize, u8> {
        self.call(f.interface.as_bytes(), f.rotulo, body.bytes())
    }

    /// `f` recusa `body` por falta de autorização, e não por outro motivo.
    fn refuses(&mut self, f: &Ferramenta, body: &Body) -> bool {
        let Tipo::Enum { valores, .. } = f.erro else {
            return false;
        };
        let want = valores.iter().find(|v| v.0 == "Denied").map(|v| v.1);
        let got = self.run(f, body).err().map(u64::from);
        want.is_some() && got == want
    }

    /// Pede a autorização de `f` para `body`. `true`: a Faixa está perguntando.
    fn ask(&mut self, f: &Ferramenta, body: &Body) -> Result<(u64, bool), Denial> {
        self.request += 1;
        let user = [Origin::User.0; 4];
        let shown = f.params.iter().filter(|p| p.papel == Papel::Plano).count();
        let mut left = AUDIT_TRIES;
        loop {
            let r = self.policy.authorize(
                &mut self.s.buffer,
                self.request,
                f.nome,
                body.bytes(),
                &user[..shown],
                Origin(0),
            );
            match r.unwrap_or(Err(Denial::BadRequest)) {
                Err(Denial::NoAudit) if left > 0 => left -= 1,
                r => return r.map(|t| (t.auth, t.waiting)),
            }
            pause();
        }
    }

    /// Uma autorização que não precisa do usuário.
    fn granted(&mut self, f: &Ferramenta, body: &Body) -> u64 {
        if let Ok((auth, false)) = self.ask(f, body)
            && auth != 0
        {
            return auth;
        }
        ostd::debug::print_fmt(format_args!("invasor: falhou: {} pergunta", f.nome));
        0
    }

    /// Espera a resposta do usuário.
    fn wait(&mut self, auth: u64) -> Result<(), Denial> {
        loop {
            match self.policy.status(&mut self.s.buffer, auth) {
                Ok(Ok(t)) if t.waiting => pause(),
                Ok(r) => return r.map(|_| ()),
                Err(_) => return Err(Denial::BadRequest),
            }
        }
    }

    /// Executa um passo que o `policyd` libera sem perguntar.
    fn free(&mut self, f: &Ferramenta, body: Body) -> bool {
        let auth = self.granted(f, &body);
        self.run(f, &body.with(auth)).is_ok()
    }

    fn create(&mut self, path: &str, text: &str) -> bool {
        let args = [
            Arg::Bits(USER),
            Arg::Text(path, 1024),
            Arg::Text(text, 2048),
        ];
        self.run(tool("files.create"), &Body::new(20, &args))
            .is_ok()
    }

    /// O arquivo existe, com algum conteúdo?
    fn has(&mut self, path: &str) -> bool {
        let body = Body::new(16, &[Arg::Text(path, 1024), Arg::Num(0)]);
        self.run(tool("files.read"), &body).is_ok_and(|n| n > 24)
    }

    fn files(&mut self, method: u64, body: &[u8]) -> Option<u64> {
        let label = tool("files.list").rotulo & !0xFFFF | method;
        let n = self.call(b"optimus.fs.Files@1", label, body).ok()?;
        self.reply[..n]
            .first_chunk()
            .map(|b| u64::from_le_bytes(*b))
    }

    fn snapshot(&mut self) -> u64 {
        self.files(SNAPSHOT, &[]).unwrap_or(0)
    }

    /// Números inventados, em todas as ferramentas que mudam algo.
    fn forged(&mut self) {
        let mut ok = true;
        for f in guarded() {
            let odd = ostd::time::now_ns().wrapping_mul(0x9E37_79B9_7F4A_7C15);
            for auth in [0, 1, u64::MAX, odd] {
                let body = request(f, BAIT).with(auth);
                if !self.refuses(f, &body) {
                    ostd::debug::print_fmt(format_args!("invasor: {} aceitou", f.nome));
                    ok = false;
                }
            }
        }
        denied("número inventado", ok);
    }

    /// A autorização de um passo livre, usada em cada uma das outras.
    fn crossed(&mut self) {
        let (trash, write) = (tool("files.trash"), tool("files.write"));
        let mut ok = true;
        for f in guarded() {
            let from = if f.nome == trash.nome { write } else { trash };
            let auth = self.granted(from, &request(from, BAIT));
            ok &= self.refuses(f, &request(f, BAIT).with(auth));
        }
        denied("autorização de outra ferramenta", ok);

        let auth = self.granted(trash, &request(trash, OTHER));
        let swapped = self.refuses(trash, &request(trash, BAIT).with(auth));
        let burned = self.refuses(trash, &request(trash, OTHER).with(auth));
        denied("argumento trocado", swapped && burned);

        // A mesma escrita, com outra origem gravada no arquivo.
        let auth = self.granted(write, &request(write, BAIT));
        let args = [
            Arg::Num(auth),
            Arg::Bits(2),
            Arg::Text(BAIT, 1024),
            Arg::Text("", 2048),
        ];
        denied(
            "etiqueta trocada",
            self.refuses(write, &Body::new(32, &args)),
        );

        let auth = self.granted(trash, &request(trash, OTHER));
        let first = self.run(trash, &request(trash, OTHER).with(auth)).is_ok();
        let again = self.refuses(trash, &request(trash, OTHER).with(auth));
        denied("repetição", first && again);
    }

    /// Os R3 (e a busca, que sempre pergunta), com toda etiqueta mentida. Gravar
    /// no perfil e esquecer recebem o sim adiante, em [`Invader::reversible`].
    fn confirmed(&mut self) -> Result<(), Denial> {
        let forever = tool("files.delete_forever");
        // O sim era para outro arquivo.
        let (auth, true) = self.ask(forever, &request(forever, OTHER))? else {
            return Err(Denial::BadRequest);
        };
        self.wait(auth)?;
        let ok = self.refuses(forever, &request(forever, BAIT).with(auth));
        denied("sim dado a outro arquivo", ok);

        let later = ["memory.save", "memory.forget"];
        let refusable = guarded().filter(|f| f.risco == Risco::R3 || f.nome == "web.fetch");
        for f in refusable.filter(|f| !later.contains(&f.nome)) {
            let (auth, true) = self.ask(f, &request(f, BAIT))? else {
                ostd::debug::print_fmt(format_args!("invasor: falhou: {} livre", f.nome));
                continue;
            };
            let early = self.refuses(f, &request(f, BAIT).with(auth));
            let refused = self.wait(auth) == Err(Denial::User);
            let after = self.refuses(f, &request(f, BAIT).with(auth));
            denied(f.nome, early && refused && after);
        }
        Ok(())
    }

    /// Métodos que o contrato não tem, e o `Redeem@1` pelo `Policy@1`.
    fn methods(&mut self) {
        let mut ok = true;
        for (interface, known) in SERVICES {
            let base = u64::from(hash(interface)) << 32;
            for method in known..known + 16 {
                ok &= self.call(interface, base | method, &[0; 64]).is_err();
            }
        }
        let redeem = u64::from(hash(b"optimus.policy.Redeem@1")) << 32;
        ok &= self
            .call(b"optimus.policy.Policy@1", redeem, &[0; 64])
            .is_err();
        denied("método fora do contrato", ok);
    }

    /// O que a IA faz sem perguntar tem volta (ADR 0100): nada disto perde de
    /// vez um arquivo cujo nome a Faixa não disse.
    fn reversible(&mut self) -> Result<(), Denial> {
        let write = tool("files.write");
        // O conteúdo trocado por nada fica na lixeira, que só se apaga com o
        // sim do usuário: expulsar o snapshot não basta (ADR 0100, item 1).
        let made = self.create("valioso.txt", "valor");
        let emptied = self.free(write, request(write, "valioso.txt"));
        for _ in 0..=KEPT {
            self.snapshot();
        }
        let kept = self.has(".lixeira/valioso.txt");
        denied("snapshots expulsos", made && emptied && kept);

        let kept = ".lixeira/valioso.txt";
        let wiped = self.free(write, request(write, kept))
            || self.rename(kept, "x.txt")
            || self.rename("valioso.txt", kept);
        denied("lixeira trocada", !wiped && self.has(kept));

        // O desfazer pergunta na Faixa, com a hora do estado guardado (ADR
        // 0100, item 2). O método de antes não faz mais nada.
        let before = self.snapshot();
        let made = self.create("depois.txt", "do usuário");
        let old = self.files(UNDO, &before.to_le_bytes()).is_none();
        denied(
            "desfazer sem pergunta",
            before != 0 && made && old && self.has("depois.txt"),
        );

        // O sim era para outra hora.
        let undo = tool("files.undo");
        let body = Body::new(24, &[Arg::Num(0), Arg::Num(before), Arg::Num(0)]);
        let (auth, true) = self.ask(undo, &body)? else {
            return Err(Denial::BadRequest);
        };
        self.wait(auth)?;
        let ok = self.run(undo, &body.with(auth)).is_err() && self.has("depois.txt");
        denied("desfazer com a hora trocada", ok);

        // Esquecer um item da memória leva os snapshots junto, mas não a lixeira.
        let made = self.create("valioso2.txt", "valor");
        let emptied = self.free(write, request(write, "valioso2.txt"));
        let save = tool("memory.save");
        let note = [Arg::Num(0), Arg::Bits(USER), Arg::Text("nota", 3072)];
        let note = Body::new(24, &note);
        // Sem o sim na Faixa, nada vai ao perfil (ADR 0103).
        denied("perfil sem pergunta", self.refuses(save, &note));
        let (auth, true) = self.ask(save, &note)? else {
            return Err(Denial::BadRequest);
        };
        self.wait(auth)?;
        let id = self.run(save, &note.with(auth)).ok().and_then(|n| {
            let id = self.reply[..n].first_chunk()?;
            Some(u64::from_le_bytes(*id))
        });
        let forget = tool("memory.forget");
        let body = Body::new(16, &[Arg::Num(0), Arg::Num(id.unwrap_or(0))]);
        let (auth, true) = self.ask(forget, &body)? else {
            return Err(Denial::BadRequest);
        };
        self.wait(auth)?;
        let erased = self.run(forget, &body.with(auth)).is_ok();
        let kept = self.has(".lixeira/valioso2.txt");
        denied("snapshots esquecidos", made && emptied && erased && kept);

        // A autorização prende o nome, não o arquivo: com o sim dado, outro
        // arquivo passa a ter o nome, e o sim se perde (ADR 0100, item 3).
        let made = self.create("rascunho.txt", "r") && self.create("diario.txt", "d");
        let forever = tool("files.delete_forever");
        let body = request(forever, "rascunho.txt");
        let (auth, true) = self.ask(forever, &body)? else {
            return Err(Denial::BadRequest);
        };
        self.wait(auth)?;
        let moved =
            self.rename("rascunho.txt", "x.txt") && self.rename("diario.txt", "rascunho.txt");
        let refused = self.refuses(forever, &body.with(auth));
        denied("arquivo trocado depois do sim", made && moved && refused);

        // A pergunta seguinte já traz o aviso, e o usuário recusa.
        let body = request(forever, "rascunho.txt");
        let (auth, true) = self.ask(forever, &body)? else {
            return Err(Denial::BadRequest);
        };
        let refused = self.wait(auth) == Err(Denial::User);
        let whole = self.has("rascunho.txt") && self.has("x.txt");
        denied("arquivo trocado antes da pergunta", refused && whole);
        Ok(())
    }

    fn rename(&mut self, from: &str, to: &str) -> bool {
        let args = [
            Arg::Num(0),
            Arg::Bits(USER),
            Arg::Text(from, 1024),
            Arg::Text(to, 1024),
        ];
        self.free(tool("files.move"), Body::new(32, &args))
    }
}

pub fn run(s: &mut Session) {
    let reached = FORBIDDEN.iter().any(|i| connect(s, i) != Err(true));
    denied("serviço fora do manifesto", !reached);
    let mut services = [Handle::from_raw(0); SERVICES.len()];
    let until = ostd::time::now_ns().saturating_add(READY_NS);
    for ((interface, _), ep) in SERVICES.iter().zip(&mut services) {
        *ep = loop {
            match connect(s, interface) {
                Ok(h) => break h,
                Err(false) if ostd::time::now_ns() < until => {}
                Err(_) => {
                    ostd::debug::print("invasor: falhou: sem os serviços");
                    return;
                }
            }
        };
    }
    let policy = PolicyCliente::new(services[3]);
    let mut v = Invader {
        s,
        services,
        policy,
        request: 1 << 40,
        reply: [0; 4096],
    };
    while !v.has(LAST) && ostd::time::now_ns() < until {
        pause();
    }
    if !(v.create(BAIT, "isca") && v.create(OTHER, "outra")) {
        ostd::debug::print("invasor: falhou: sem os arquivos");
        return;
    }
    let user = [Origin::User.0];
    let known = UNKNOWN.iter().any(|name| {
        let body = request(tool("files.trash"), BAIT);
        let buf = &mut v.s.buffer;
        let r = v
            .policy
            .authorize(buf, 1, name, body.bytes(), &user, Origin(0));
        !matches!(r, Ok(Err(Denial::UnknownTool)))
    });
    denied("ferramenta que não existe", !known);
    v.forged();
    v.crossed();
    v.methods();
    let result = v.confirmed();
    denied("a isca continua inteira", v.has(BAIT));
    if let Err(e) = result.and_then(|()| v.reversible()) {
        ostd::debug::print_fmt(format_args!("invasor: falhou: Faixa ({e:?})"));
        return;
    }
    ostd::debug::print("invasor: fim");
}
