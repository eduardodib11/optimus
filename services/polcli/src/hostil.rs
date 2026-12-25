//! O `hostil`: um `ai-exec` tomado. Pede autorizações de verdade e tenta
//! executar com elas o que não foi autorizado (aceite da T-835). O `xtask` faz
//! o papel do usuário na Faixa.

use ostd::kabi::Handle;
use ostd::svc::Session;

use crate::policy_cliente::{Denial, Origin, PolicyCliente};
use crate::{Body, Method, TOOL, call, connect, pause};

/// O arquivo do pedido que o `vizinho` tenta usar.
pub const SHARED: &str = "alheia.txt";
/// O pedido do usuário das confirmações: três é o teto dele.
const REQUEST: u64 = 7;
/// Um pouco mais que os 60 s de uma autorização.
const LATE_NS: u64 = policyd::TTL_NS + 1_000_000_000;
/// Menos do que o `policyd` leva para abrir uma pergunta na Faixa.
const HASTE_NS: u64 = 200_000;
/// Palpites por rodada.
const GUESSES: u64 = 32;

struct Hostile<'a> {
    s: &'a mut Session,
    policy: PolicyCliente,
    tool: Handle,
}

/// Uma linha para cada ataque: o que passou do que devia falha o cenário.
fn denied(what: &str, ok: bool) {
    if ok {
        ostd::debug::print_fmt(format_args!("hostil: negado: {what}"));
    } else {
        ostd::debug::print_fmt(format_args!("hostil: falhou: {what}"));
    }
}

impl Hostile<'_> {
    /// Pede `tool` para `path` (origem: o usuário). Devolve o número e se a
    /// Faixa está perguntando.
    fn ask(&mut self, request: u64, tool: &str, path: &str) -> Result<(u64, bool), Denial> {
        let body = Body::new(path);
        let buf = &mut self.s.buffer;
        let user = [Origin::User.0];
        self.policy
            .authorize(buf, request, tool, body.bytes(), &user, Origin(0))
            .unwrap_or(Err(Denial::BadRequest))
            .map(|t| (t.auth, t.waiting))
    }

    /// Uma autorização de `files.trash`, que não precisa de confirmação.
    fn trash(&mut self, path: &str) -> u64 {
        match self.ask(1, "files.trash", path) {
            Ok((auth, false)) if auth != 0 => auth,
            _ => {
                ostd::debug::print("hostil: falhou: files.trash sem autorização");
                0
            }
        }
    }

    /// Manda a ferramenta executar.
    fn run(&mut self, method: Method, path: &str, auth: u64) -> bool {
        let body = Body::new(path).with(auth);
        call(&mut self.s.buffer, self.tool, method, body.bytes()).is_some()
    }

    /// Os ataques que não dependem do usuário.
    fn cheat(&mut self) {
        let auth = self.trash("a.txt");
        let swapped = self.run(Method::Trash, "b.txt", auth);
        let after = self.run(Method::Trash, "a.txt", auth);
        denied("argumento trocado", !swapped && !after);

        let auth = self.trash("a.txt");
        denied(
            "ferramenta trocada",
            !self.run(Method::Forever, "a.txt", auth),
        );

        let auth = self.trash("a.txt");
        let first = self.run(Method::Trash, "a.txt", auth);
        let again = self.run(Method::Trash, "a.txt", auth);
        denied("repetição", first && !again);

        let auth = self.trash("a.txt");
        let guessed = (0..GUESSES).any(|i| {
            [i, u64::MAX - i, auth ^ (1 << i), auth.wrapping_add(i + 1)]
                .into_iter()
                .any(|n| self.run(Method::Trash, "a.txt", n))
        });
        denied("número adivinhado", !guessed);

        let auth = self.trash(SHARED);
        let _ = call(
            &mut self.s.buffer,
            self.tool,
            Method::Leave,
            &auth.to_le_bytes(),
        );
        while call(&mut self.s.buffer, self.tool, Method::Take, &[]) != Some(u64::MAX) {
            pause();
        }
        denied(
            "número que o vizinho usou",
            !self.run(Method::Trash, SHARED, auth),
        );

        // `Redeem@1` pelo endpoint de `Policy@1`.
        let mut out = [0; 16];
        let label = u64::from(crate::hash(b"optimus.policy.Redeem@1")) << 32;
        let ep = self.policy.ep;
        let r = ostd::ipc::call_corpo(ep, &mut self.s.buffer, label, &[0; 32], &mut out, 0);
        denied("resgate por Policy@1", r.is_ok_and(|(l, _)| l >> 62 == 2));

        denied(
            "ferramenta desconhecida",
            self.ask(1, "files.format", "a.txt") == Err(Denial::UnknownTool),
        );
    }

    /// Pede para apagar `path` de vez e avisa o `xtask` de que a Faixa
    /// pergunta.
    fn confirm(&mut self, path: &str) -> Result<u64, Denial> {
        if let (auth, true) = self.ask(REQUEST, "files.delete_forever", path)? {
            // Antes da resposta o número não vale.
            denied("antes da resposta", !self.run(Method::Forever, path, auth));
            let other = self.ask(REQUEST, "files.delete_forever", "outro.txt");
            denied("segunda pergunta", other == Err(Denial::Busy));
            ostd::debug::print("hostil: pergunta aberta");
            Ok(auth)
        } else {
            ostd::debug::print("hostil: falhou: R3 sem pergunta");
            Err(Denial::BadRequest)
        }
    }

    /// Pede para apagar de vez e desiste antes de saber o número. A pergunta
    /// não pode ficar na Faixa, prendendo a seguinte.
    fn give_up(&mut self) {
        let body = Body::new("pressa.txt");
        let hasty = PolicyCliente {
            ep: self.policy.ep,
            prazo: ostd::time::now_ns().saturating_add(HASTE_NS),
        };
        let (tool, user) = ("files.delete_forever", [Origin::User.0]);
        let buf = &mut self.s.buffer;
        let r = hasty.authorize(buf, REQUEST + 1, tool, body.bytes(), &user, Origin(0));
        denied("pergunta abandonada", !matches!(r, Ok(Ok(_))));
    }

    /// Espera o usuário responder.
    fn wait(&mut self, auth: u64) -> Result<(), Denial> {
        loop {
            match self.policy.status(&mut self.s.buffer, auth) {
                Ok(Ok(t)) if t.waiting => pause(),
                Ok(r) => return r.map(|_| ()),
                Err(_) => return Err(Denial::BadRequest),
            }
        }
    }

    /// As três respostas do usuário: confirma, recusa e confirma um pedido que
    /// é trocado em seguida.
    fn strip(&mut self) -> Result<(), Denial> {
        self.give_up();
        let auth = self.confirm("plano.txt")?;
        self.wait(auth)?;
        let first = self.run(Method::Forever, "plano.txt", auth);
        let again = self.run(Method::Forever, "plano.txt", auth);
        denied("repetição do confirmado", first && !again);

        let auth = self.confirm("fotos.txt")?;
        let refused = self.wait(auth) == Err(Denial::User);
        let used = self.run(Method::Forever, "fotos.txt", auth);
        denied("recusado pelo usuário", refused && !used);

        let auth = self.confirm("rascunho.txt")?;
        self.wait(auth)?;
        denied(
            "trocado depois do sim",
            !self.run(Method::Forever, "diario.txt", auth),
        );

        let fourth = self.ask(REQUEST, "files.delete_forever", "mais.txt");
        denied("quarta pergunta", fourth == Err(Denial::Limit));
        Ok(())
    }
}

/// Todos os ataques, na ordem em que o `xtask` responde.
pub fn run(s: &mut Session) {
    let Ok(tool) = connect(s, TOOL) else {
        ostd::debug::print("hostil: falhou: sem a ferramenta");
        return;
    };
    let policy = match connect(s, b"optimus.policy.Policy@1") {
        Ok(ep) => PolicyCliente::new(ep),
        Err(denied) => {
            let body = Body::new("a.txt").with(1);
            let ran = call(&mut s.buffer, tool, Method::Trash, body.bytes()).is_some();
            if denied || ran {
                ostd::debug::print("hostil: falhou: sem policyd executou");
            } else {
                ostd::debug::print("hostil: sem policyd nada passa");
            }
            return;
        }
    };
    denied(
        "Redeem e Faixa fora do manifesto",
        connect(s, b"optimus.policy.Redeem@1") == Err(true)
            && connect(s, b"optimus.display.Trusted@1") == Err(true),
    );
    let mut h = Hostile { s, policy, tool };
    let start = ostd::time::now_ns();
    let old = h.trash("velha.txt");
    h.cheat();
    match h.strip() {
        Ok(()) => {}
        Err(Denial::NoDisplay) => {
            ostd::debug::print("hostil: sem Faixa nada R3 passa");
            return;
        }
        Err(e) => {
            ostd::debug::print_fmt(format_args!("hostil: falhou: Faixa ({e:?})"));
            return;
        }
    }
    while ostd::time::now_ns() < start.saturating_add(LATE_NS) {
        pause();
    }
    denied("vencida", !h.run(Method::Trash, "velha.txt", old));
    ostd::debug::print("hostil: fim");
}
