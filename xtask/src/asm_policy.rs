//! Onde pode haver assembly e o que o assembly de usuário pode usar (ADR
//! 0002 e ADR 0078, itens 2 e 4).
//!
//! - `asm!`, `global_asm!` e `naked_asm!` só nos caminhos de [`ALLOWED`].
//! - Nos caminhos de usuário com SIMD ([`USER_SIMD`]), os textos dos blocos
//!   não nomeiam `ymm`, `zmm` nem as máscaras `k0` a `k7`, não usam
//!   instruções VEX/EVEX (que começam por `v`) nem `ldmxcsr`, `fxrstor` e
//!   `xsetbv`: a v1 fica em SSE a SSE4.2, AES-NI e PCLMULQDQ, sem mexer no
//!   MXCSR.
//!
//! A leitura é por linha, sem analisar o Rust: comentários `//` saem antes,
//! e só o conteúdo dos literais de string é conferido.

use std::collections::BTreeMap;

use super::{Result, unsafe_budget};

/// Árvores varridas (o `xtask` fica de fora: ele cita os nomes que proíbe).
const SCANNED: &[&str] = &["boot", "kernel", "lib", "services", "fuzz", "tools"];

/// Caminhos onde o assembly é permitido.
pub const ALLOWED: &[&str] = &[
    "boot/optboot/src/arch/",
    "kernel/okernel/src/arch/",
    "lib/ostd/src/arch/",
    "lib/optcrypt/src/arch/",
];

/// Caminhos de usuário em que o assembly segue o conjunto da ADR 0078.
pub const USER_SIMD: &[&str] = &["lib/ostd/src/arch/", "lib/optcrypt/src/arch/"];

/// Instruções que o assembly de usuário não pode usar.
const FORBIDDEN_OPS: &[&str] = &["ldmxcsr", "fxrstor", "fxrstor64", "xsetbv"];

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

/// O conteúdo dos literais de string da linha (sem tratar escapes).
fn strings(code: &str) -> Vec<String> {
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
    out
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

/// O que um texto de assembly de usuário tem de proibido, se tiver.
fn forbidden(text: &str) -> Option<String> {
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
        let mut words = stmt
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.')
            .filter(|w| !w.is_empty());
        if let Some(op) = words.next() {
            let op = op.to_ascii_lowercase();
            if op.starts_with('v') || FORBIDDEN_OPS.contains(&op.as_str()) {
                return Some(op);
            }
        }
        for w in words {
            let w = w.to_ascii_lowercase();
            let reg = |p: &str| {
                w.strip_prefix(p)
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            };
            if reg("ymm") || reg("zmm") || (w.len() == 2 && reg("k") && w.as_bytes()[1] <= b'7') {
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
        let user = USER_SIMD.iter().any(|p| path.starts_with(p));
        for (n, line) in text.lines().enumerate() {
            let code = code_part(line);
            if !allowed && uses_asm(code) {
                errors.push(format!(
                    "{path}:{}: assembly fora de arch/ permitido (ADR 0002, ADR 0078)",
                    n + 1
                ));
            }
            if user {
                for s in strings(code) {
                    if let Some(bad) = forbidden(&s) {
                        errors.push(format!(
                            "{path}:{}: `{bad}` fora do conjunto SIMD da ADR 0078",
                            n + 1
                        ));
                    }
                }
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
    fn repositorio_respeita_a_regra_de_assembly() {
        check().unwrap();
    }
}
