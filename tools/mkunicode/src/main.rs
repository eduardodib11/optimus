//! `mkunicode`: gera `lib/otoken/src/tables.rs` (T-822).
//!
//! `cargo run -p mkunicode -- UnicodeData.txt > lib/otoken/src/tables.rs`,
//! com o arquivo do Unicode **15.1.0**, a versão do `llama.cpp` que gerou os
//! números de referência.

#![forbid(unsafe_code)]

use std::process::ExitCode;

/// Junta os pontos de código cujas categorias gerais começam por um dos
/// `classes` (`L`, `Ll`...) em faixas fechadas.
fn ranges(data: &str, classes: &[&str]) -> Option<Vec<(u32, u32)>> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    let mut first = None;
    for line in data.lines() {
        let mut fields = line.split(';');
        let cp = u32::from_str_radix(fields.next()?, 16).ok()?;
        let name = fields.next()?;
        let category = fields.next()?;
        if name.ends_with(", First>") {
            first = Some(cp);
            continue;
        }
        // Uma linha `Last>` fecha a faixa aberta pela `First>`.
        let start = first.take().unwrap_or(cp);
        if !classes.iter().any(|c| category.starts_with(c)) {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.1 + 1 == start => last.1 = cp,
            _ => out.push((start, cp)),
        }
    }
    Some(out)
}

fn print_table(name: &str, doc: &str, ranges: &[(u32, u32)]) {
    println!("\n/// {doc}\n#[rustfmt::skip]\npub(crate) const {name}: &[(u32, u32)] = &[");
    for row in ranges.chunks(4) {
        let row: Vec<String> = row
            .iter()
            .map(|(a, b)| format!("(0x{a:05X}, 0x{b:05X})"))
            .collect();
        println!("    {},", row.join(", "));
    }
    println!("];");
}

fn main() -> ExitCode {
    let data = std::env::args()
        .nth(1)
        .and_then(|p| std::fs::read_to_string(p).ok());
    let tables = data.as_deref().and_then(|d| {
        Some((
            ranges(d, &["L"])?,
            ranges(d, &["N"])?,
            ranges(d, &["Ll"])?,
            ranges(d, &["Lu", "Lt"])?,
            ranges(d, &["M"])?,
        ))
    });
    let Some((letters, numbers, lower, upper, marks)) = tables else {
        eprintln!("uso: mkunicode <UnicodeData.txt>");
        return ExitCode::FAILURE;
    };
    println!("//! Gerado por `tools/mkunicode` do `UnicodeData.txt` 15.1.0; não editar.");
    println!("//! Dados do Unicode sob a Unicode License V3 (unicode.org/license.txt).");
    print_table("LETTERS", r"Categoria geral L (`\p{L}`).", &letters);
    print_table("NUMBERS", r"Categoria geral N (`\p{N}`).", &numbers);
    print_table("LOWER", r"Categoria geral Ll (`\p{Ll}`).", &lower);
    print_table("UPPER", r"Categorias Lu e Lt (`\p{Lu}\p{Lt}`).", &upper);
    print_table("MARKS", r"Categoria geral M (`\p{M}`).", &marks);
    ExitCode::SUCCESS
}
