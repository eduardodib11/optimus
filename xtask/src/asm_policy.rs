//! Onde pode haver assembly e o que o assembly de usuário pode usar (ADR
//! 0002, ADR 0078, itens 2 e 4, e ADR 0084, item 1).
//!
//! - `asm!`, `global_asm!` e `naked_asm!` só nos caminhos de [`ALLOWED`].
//! - Nos caminhos de usuário com SIMD ([`USER_SIMD`]), os textos dos blocos
//!   não nomeiam `ymm`, `zmm` nem as máscaras `k0` a `k7`, não usam
//!   instruções VEX/EVEX (que começam por `v`), aritmética de ponto
//!   flutuante nem `ldmxcsr`, `fxrstor` e `xsetbv`: a v1 fica em SSE a
//!   SSE4.2 inteiro, AES-NI e PCLMULQDQ, sem mexer no MXCSR.
//! - Nos kernels do `oie` ([`USER_FLOAT`]) valem YMM, ZMM, VEX/EVEX e ponto
//!   flutuante, mas não as instruções de [`FORBIDDEN_OPS`], e todo bloco
//!   que cita YMM ou ZMM termina em `vzeroupper`.
//!
//! A leitura é por linha, sem analisar o Rust: comentários `//` saem antes,
//! e só o conteúdo dos literais de string é conferido; por isso um literal
//! de várias linhas é recusado nos caminhos de usuário. Só a regra do
//! `vzeroupper` olha o bloco inteiro.

use std::collections::BTreeMap;

use super::{Result, unsafe_budget};

/// Árvores varridas (o `xtask` fica de fora: ele cita os nomes que proíbe).
const SCANNED: &[&str] = &["ai", "boot", "kernel", "lib", "services", "fuzz", "tools"];

/// Caminhos onde o assembly é permitido.
pub const ALLOWED: &[&str] = &[
    "boot/optboot/src/arch/",
    "kernel/okernel/src/arch/",
    "lib/ostd/src/arch/",
    "lib/optcrypt/src/arch/",
    "ai/oie/src/arch/",
];

/// Caminhos de usuário em que o assembly segue o conjunto da ADR 0078.
pub const USER_SIMD: &[&str] = &["lib/ostd/src/arch/", "lib/optcrypt/src/arch/"];

/// Caminhos de usuário com AVX e ponto flutuante (ADR 0084, item 1).
pub const USER_FLOAT: &[&str] = &["ai/oie/src/arch/"];

/// Instruções que o assembly de usuário não pode usar. O `ldtilecfg` barra o
/// AMX, cujo estado o kernel ainda não salva.
const FORBIDDEN_OPS: &[&str] = &[
    "ldmxcsr",
    "vldmxcsr",
    "fxrstor",
    "fxrstor64",
    "xsetbv",
    "ldtilecfg",
];

/// Começos das instruções SSE de ponto flutuante que fazem conta; as que só
/// movem ou combinam bits (`movaps`, `xorps`) não mudam nada na v1.
const FLOAT_OPS: &[&str] = &[
    "add", "sub", "mul", "div", "sqrt", "rsqrt", "rcp", "min", "max", "cmp", "comi", "ucomi",
    "hadd", "hsub", "dp", "round",
];

/// A instrução SSE faz conta ou conversão de ponto flutuante?
fn is_float(op: &str) -> bool {
    op.starts_with("cvt")
        || ["ps", "pd", "ss", "sd"].iter().any(|s| op.ends_with(s))
            && FLOAT_OPS.iter().any(|p| op.starts_with(p))
}

/// A linha sem o comentário `//` (ignora `//` dentro de string).
fn code_part(line: &str) -> &str {
    let mut in_str = false;
    let mut escaped = false;
    let bytes = line.as_bytes();
    for i in 0..bytes.len() {
        let c = bytes[i];
        if in_str {
            if escaped {
                escaped = false;
            } else if c == b'\\' {
                escaped = true;
            } else if c == b'"' {
                in_str = false;
            }
        } else if c == b'"' {
            in_str = true;
        } else if c == b'/' && bytes.get(i + 1) == Some(&b'/') {
            return &line[..i];
        }
    }
    line
}

/// O conteúdo dos literais de string da linha (sem tratar escapes) e se o
/// último continua na linha seguinte.
fn strings(code: &str) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let mut cur: Option<String> = None;
    let mut escaped = false;
    for c in code.chars() {
        match &mut cur {
            Some(s) if escaped => {
                s.push(c);
                escaped = false;
            }
            Some(_) if c == '\\' => escaped = true,
            Some(_) if c == '"' => out.extend(cur.take()),
            Some(s) => s.push(c),
            None if c == '"' => cur = Some(String::new()),
            None => {}
        }
    }
    (out, cur.is_some())
}

/// A linha chama uma macro de assembly?
fn uses_asm(code: &str) -> bool {
    ["asm!", "global_asm!", "naked_asm!"].iter().any(|m| {
        code.match_indices(m).any(|(i, _)| {
            i == 0
                || !code.as_bytes()[i - 1].is_ascii_alphanumeric() && code.as_bytes()[i - 1] != b'_'
        })
    })
}

/// `w` é um registrador YMM ou ZMM?
fn is_wide(w: &str) -> bool {
    ["ymm", "zmm"].iter().any(|p| {
        w.strip_prefix(p)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// Palavras de um texto de assembly, em minúsculas.
fn words(text: &str) -> impl Iterator<Item = String> {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.')
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
}

/// Um `asm!(...)`: a linha em que começa, os textos de dentro dele e se cada
/// um é uma instrução (argumento direto) ou um operando (`out("ymm0")`).
struct Block {
    line: usize,
    strings: Vec<(String, bool)>,
}

impl Block {
    /// Cita YMM ou ZMM e não termina em `vzeroupper`?
    fn leaves_wide_state(&self) -> bool {
        let wide = self
            .strings
            .iter()
            .any(|(s, _)| words(s).any(|w| is_wide(&w)));
        let last = self.strings.iter().rfind(|(_, template)| *template);
        let ends = last.is_some_and(|(s, _)| {
            s.split([';', '\n'])
                .map(str::trim)
                .rfind(|i| !i.is_empty())
                .is_some_and(|i| i == "vzeroupper")
        });
        wide && !ends
    }
}

/// Os blocos de assembly de um arquivo, já sem comentários `//`.
fn blocks(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    // Bloco aberto e a profundidade dos parênteses dentro dele.
    let mut open: Option<(Block, usize)> = None;
    for (n, line) in text.lines().enumerate() {
        let mut rest = code_part(line);
        loop {
            let Some((block, depth)) = &mut open else {
                let Some(at) = rest.find("asm!(") else { break };
                rest = &rest[at + "asm!(".len()..];
                let line = n + 1;
                let strings = Vec::new();
                open = Some((Block { line, strings }, 1));
                continue;
            };
            let Some(at) = rest.find(['(', ')', '"']) else {
                break;
            };
            let c = rest.as_bytes()[at];
            rest = &rest[at + 1..];
            match c {
                b'(' => *depth += 1,
                b')' => *depth -= 1,
                _ => {
                    // Os textos de assembly não têm aspas escapadas.
                    let Some(end) = rest.find('"') else { break };
                    block.strings.push((rest[..end].to_string(), *depth == 1));
                    rest = &rest[end + 1..];
                }
            }
            if *depth == 0 {
                out.extend(open.take().map(|(b, _)| b));
            }
        }
    }
    out
}

/// O que um texto de assembly de usuário tem de proibido, se tiver. Com
/// `float`, valem as regras dos kernels do `oie`.
fn forbidden(text: &str, float: bool) -> Option<String> {
    // Marcadores `{nome}` do `asm!` não são registradores.
    let mut clean = String::new();
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ if depth == 0 => clean.push(c),
            _ => {}
        }
    }
    for stmt in clean.split([';', '\n']) {
        let mut words = words(stmt);
        if let Some(op) = words.next()
            && (FORBIDDEN_OPS.contains(&op.as_str())
                || !float && (op.starts_with('v') || is_float(&op)))
        {
            return Some(op);
        }
        for w in words {
            let mask = matches!(w.as_bytes(), [b'k', b'0'..=b'7']);
            if !float && (is_wide(&w) || mask) {
                return Some(w);
            }
        }
    }
    None
}

/// Confere um conjunto de arquivos (`caminho relativo -> texto`).
pub fn check_sources(files: &BTreeMap<String, String>) -> Result {
    let mut errors = Vec::new();
    for (path, text) in files {
        let allowed = ALLOWED.iter().any(|p| path.starts_with(p));
        let float = USER_FLOAT.iter().any(|p| path.starts_with(p));
        let user = float || USER_SIMD.iter().any(|p| path.starts_with(p));
        for (n, line) in text.lines().enumerate() {
            let code = code_part(line);
            if !allowed && uses_asm(code) {
                errors.push(format!(
                    "{path}:{}: assembly fora de arch/ permitido (ADR 0002, ADR 0078)",
                    n + 1
                ));
            }
            if user {
                let (texts, open) = strings(code);
                if open {
                    errors.push(format!(
                        "{path}:{}: texto de várias linhas esconde o assembly da conferência",
                        n + 1
                    ));
                }
                for s in texts {
                    if let Some(bad) = forbidden(&s, float) {
                        errors.push(format!(
                            "{path}:{}: `{bad}` fora do conjunto SIMD (ADR 0078, ADR 0084)",
                            n + 1
                        ));
                    }
                }
            }
        }
        if float {
            for b in blocks(text).iter().filter(|b| b.leaves_wide_state()) {
                errors.push(format!(
                    "{path}:{}: bloco com YMM ou ZMM sem `vzeroupper` no fim (ADR 0084)",
                    b.line
                ));
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

/// A regra sobre o repositório.
pub fn check() -> Result {
    let mut files = BTreeMap::new();
    for dir in SCANNED {
        unsafe_budget::collect(dir, &mut files)?;
    }
    check_sources(&files)?;
    println!("xtask: assembly ok ({} caminhos permitidos)", ALLOWED.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(path: &str, text: &str) -> Result {
        check_sources(&BTreeMap::from([(path.to_string(), text.to_string())]))
    }

    #[test]
    fn assembly_so_nos_caminhos_permitidos() {
        let src = "fn f() { unsafe { core::arch::asm!(\"nop\") } }";
        assert!(one("lib/ostd/src/arch/x.rs", src).is_ok());
        assert!(one("lib/optcrypt/src/arch/x86_64.rs", src).is_ok());
        assert!(one("services/tlsd/src/main.rs", src).is_err());
        assert!(one("lib/forge/src/lib.rs", "global_asm!(\"nop\");").is_err());
        assert!(one("lib/x/src/lib.rs", "// asm!(\"nop\")").is_ok());
        assert!(one("lib/x/src/lib.rs", "my_asm!(x)").is_ok());
    }

    #[test]
    fn conjunto_simd_da_v1() {
        let ok = "asm!(\"movdqu xmm0, [{p}]\", \"aesenc xmm1, xmm0\", \"pclmulqdq xmm2, xmm3, 0x11\", \"xrstor64 [{area}]\")";
        assert!(one("lib/optcrypt/src/arch/x86_64.rs", ok).is_ok());
        for bad in [
            "asm!(\"vpxor xmm0, xmm0, xmm0\")",
            "asm!(\"movdqu ymm0, [{p}]\")",
            "asm!(\"kmovw k1, eax\")",
            "asm!(\"ldmxcsr [{p}]\")",
            "asm!(\"pxor zmm3, zmm3\")",
        ] {
            assert!(
                one("lib/optcrypt/src/arch/x86_64.rs", bad).is_err(),
                "{bad}"
            );
        }
        // Fora dos caminhos de usuário (o kernel liga o XCR0), vale tudo.
        assert!(one("kernel/okernel/src/arch/x86_64/fpu.rs", "asm!(\"xsetbv\")").is_ok());
        // Comentários e marcadores não contam.
        assert!(
            one(
                "lib/ostd/src/arch/simd.rs",
                "// vpxor ymm0 \n asm!(\"movdqu xmm0, [{k1}]\")"
            )
            .is_ok()
        );
    }

    #[test]
    fn ponto_flutuante_avx_e_so_no_oie() {
        let avx = "asm!(\"vfmadd231ps ymm0, ymm1, [{p}]\", \"vzeroupper\", out(\"ymm0\") _)";
        let sse = "asm!(\"mulps xmm0, xmm1\", \"cvtps2dq xmm0, xmm0\")";
        for src in [avx, sse] {
            assert!(one("ai/oie/src/arch/avx2.rs", src).is_ok(), "{src}");
            assert!(one("lib/optcrypt/src/arch/x.rs", src).is_err(), "{src}");
            assert!(one("lib/ostd/src/arch/x.rs", src).is_err(), "{src}");
            assert!(one("ai/oie/src/kernels.rs", src).is_err(), "{src}");
        }
        // Inteiras de 128 bits com nome parecido continuam na v1.
        let int = "asm!(\"pabsd xmm0, xmm1\", \"movaps xmm1, xmm0\", \"packssdw xmm0, xmm1\")";
        assert!(one("lib/optcrypt/src/arch/x.rs", int).is_ok());
        for bad in [
            "ldmxcsr [{p}]",
            "vldmxcsr [{p}]",
            "fxrstor [{p}]",
            "xsetbv",
            "ldtilecfg [{p}]",
        ] {
            let src = format!("asm!(\"{bad}\", \"vzeroupper\")");
            assert!(one("ai/oie/src/arch/avx2.rs", &src).is_err(), "{bad}");
        }
    }

    #[test]
    fn bloco_com_ymm_termina_em_vzeroupper() {
        let at = |src: &str| one("ai/oie/src/arch/avx2.rs", src);
        assert!(
            at("asm!(\n\"vpxor ymm0, ymm0, ymm0\", // (\n\"vzeroupper\",\nout(\"ymm0\") _)")
                .is_ok()
        );
        // Sem, no meio, e em outro bloco do mesmo arquivo.
        assert!(at("asm!(\"vpxor ymm0, ymm0, ymm0\", out(\"ymm0\") _)").is_err());
        assert!(at("asm!(\"vzeroupper\", \"vpaddd ymm0, ymm0, ymm0\")").is_err());
        let err = at("asm!(\"vzeroupper\");\nasm!(\"vpxor zmm0, zmm0, zmm0\")").unwrap_err();
        assert!(err.contains("avx2.rs:2:"), "{err}");
        // Denunciado só pelo registrador destruído (texto vindo de macro).
        assert!(at("asm!(corpo!(), out(\"ymm0\") _)").is_err());
        // O nome num comentário não vale.
        assert!(
            at("asm!(\"vpxor ymm0, ymm0, ymm0\", // \"vzeroupper\"\n out(\"ymm0\") _)").is_err()
        );
        // Só XMM: não precisa.
        assert!(at("asm!(\"mulps xmm0, xmm1\")").is_ok());
    }

    #[test]
    fn texto_de_varias_linhas_e_recusado() {
        // A leitura é por linha: um texto aberto esconderia as seguintes.
        let src = "asm!(\"movdqu xmm0, [{p}]\n vpxor ymm0, ymm0, ymm0\")";
        for path in ["lib/optcrypt/src/arch/x.rs", "ai/oie/src/arch/x.rs"] {
            let err = one(path, src).unwrap_err();
            assert!(err.contains("x.rs:1: texto"), "{err}");
        }
    }

    #[test]
    fn repositorio_respeita_a_regra_de_assembly() {
        check().unwrap();
    }
}
