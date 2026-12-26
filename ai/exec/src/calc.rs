//! `calc.eval`: a conta exata, feita aqui mesmo (ADR 0085, item 10).
//!
//! Os números são frações de inteiros de 128 bits, então `1/3*3` é 1. O
//! resultado sai em decimal; só o que não termina é arredondado, e aí começa
//! por `≈`. Um número que tanto pode ser milhar quanto decimal (`1.000`) é
//! recusado: errar a conta em silêncio é pior.

use alloc::format;
use alloc::string::String;

/// Por que não houve resultado; os valores são os de `CalcError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Erro {
    /// Não é uma conta.
    BadExpression,
    /// Divisão por zero.
    DivisionByZero,
    /// Número grande demais.
    Overflow,
}

use Erro::{BadExpression, DivisionByZero, Overflow};

/// Parênteses, sinais e potências aninhados.
const FUNDO: usize = 32;
/// Casas de um resultado arredondado.
const CASAS: u32 = 12;
/// Casas de um resultado exato.
const CASAS_EXATAS: u32 = 18;

/// Fração reduzida, com o denominador positivo.
#[derive(Clone, Copy)]
struct Fracao {
    n: i128,
    d: i128,
}

fn mdc(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

impl Fracao {
    fn nova(n: i128, d: i128) -> Result<Self, Erro> {
        if d == 0 {
            return Err(DivisionByZero);
        }
        let g = i128::try_from(mdc(n.unsigned_abs(), d.unsigned_abs())).map_err(|_| Overflow)?;
        let g = if d < 0 { -g } else { g };
        // O menor `i128` não tem oposto.
        let por_g = |v: i128| v.checked_div(g).ok_or(Overflow);
        Ok(Self {
            n: por_g(n)?,
            d: por_g(d)?,
        })
    }

    fn vezes(self, o: Self) -> Result<Self, Erro> {
        // Reduz em cruz antes, para só estourar o que não cabe mesmo.
        let (a, b) = (Self::nova(self.n, o.d)?, Self::nova(o.n, self.d)?);
        let n = a.n.checked_mul(b.n).ok_or(Overflow)?;
        Self::nova(n, a.d.checked_mul(b.d).ok_or(Overflow)?)
    }

    fn sobre(self, o: Self) -> Result<Self, Erro> {
        self.vezes(Self::nova(o.d, o.n)?)
    }

    fn mais(self, o: Self) -> Result<Self, Erro> {
        // Com `r` = `self.d/o.d` reduzida, `self.d * r.d` é o denominador comum.
        let r = Self::nova(self.d, o.d)?;
        let este = self.n.checked_mul(r.d).ok_or(Overflow)?;
        let outro = o.n.checked_mul(r.n).ok_or(Overflow)?;
        let soma = este.checked_add(outro).ok_or(Overflow)?;
        Self::nova(soma, self.d.checked_mul(r.d).ok_or(Overflow)?)
    }

    fn menos(self) -> Result<Self, Erro> {
        Self::nova(self.n.checked_neg().ok_or(Overflow)?, self.d)
    }

    fn elevado(self, e: Self) -> Result<Self, Erro> {
        if e.d != 1 {
            return Err(BadExpression);
        }
        let mut vezes = e.n.unsigned_abs();
        let mut base = if e.n < 0 {
            Self::nova(self.d, self.n)?
        } else {
            self
        };
        let mut r = Self { n: 1, d: 1 };
        while vezes > 0 {
            if vezes & 1 == 1 {
                r = r.vezes(base)?;
            }
            vezes >>= 1;
            if vezes > 0 {
                base = base.vezes(base)?;
            }
        }
        Ok(r)
    }

    fn texto(self) -> String {
        let vezes = |casas: u32| {
            let dez = 10i128.checked_pow(casas)?;
            self.n.checked_mul(dez)
        };
        for casas in 0..=CASAS_EXATAS {
            match vezes(casas) {
                Some(n) if n % self.d == 0 => return decimal(n / self.d, casas),
                Some(_) => {}
                None => break,
            }
        }
        let arredondado = (0..=CASAS).rev().find_map(|casas| {
            let n = vezes(casas)?;
            let (q, resto) = (n / self.d, (n % self.d).unsigned_abs());
            // Metade para longe do zero.
            let sobe = resto >= self.d.unsigned_abs() - resto;
            let q = q + if sobe { n.signum() } else { 0 };
            Some(decimal(q, casas))
        });
        format!("≈ {}", arredondado.unwrap_or_default())
    }
}

/// `v × 10^-casas`, com vírgula e sem zeros à direita.
fn decimal(v: i128, casas: u32) -> String {
    let sinal = if v < 0 { "-" } else { "" };
    let casas = casas as usize;
    let digitos = format!("{:0>1$}", v.unsigned_abs(), casas + 1);
    let (inteiro, fracao) = digitos.split_at(digitos.len() - casas);
    let fracao = fracao.trim_end_matches('0');
    if fracao.is_empty() {
        format!("{sinal}{inteiro}")
    } else {
        format!("{sinal}{inteiro},{fracao}")
    }
}

struct Leitor<'a> {
    resto: &'a str,
    fundo: usize,
}

impl Leitor<'_> {
    fn olha(&mut self) -> Option<char> {
        self.resto = self.resto.trim_start();
        self.resto.chars().next()
    }

    fn come(&mut self, quais: &[char]) -> Option<char> {
        let c = self.olha().filter(|c| quais.contains(c))?;
        self.resto = &self.resto[c.len_utf8()..];
        Some(c)
    }

    fn soma(&mut self) -> Result<Fracao, Erro> {
        let mut a = self.produto()?;
        while let Some(op) = self.come(&['+', '-', '−']) {
            let b = self.produto()?;
            a = a.mais(if op == '+' { b } else { b.menos()? })?;
        }
        Ok(a)
    }

    fn produto(&mut self) -> Result<Fracao, Erro> {
        let mut a = self.sinal()?;
        while let Some(op) = self.come(&['*', 'x', 'X', '×', '/', '÷']) {
            let b = self.sinal()?;
            a = if matches!(op, '/' | '÷') {
                a.sobre(b)?
            } else {
                a.vezes(b)?
            };
        }
        Ok(a)
    }

    /// O sinal vale menos que a potência: `-2^2` é -4.
    fn sinal(&mut self) -> Result<Fracao, Erro> {
        self.fundo += 1;
        if self.fundo > FUNDO {
            return Err(BadExpression);
        }
        let v = match self.come(&['+', '-', '−']) {
            Some('+') => self.sinal(),
            Some(_) => self.sinal().and_then(Fracao::menos),
            None => self.potencia(),
        };
        self.fundo -= 1;
        v
    }

    fn potencia(&mut self) -> Result<Fracao, Erro> {
        let mut base = if self.come(&['(']).is_some() {
            let v = self.soma()?;
            self.come(&[')']).ok_or(BadExpression)?;
            v
        } else {
            self.numero()?
        };
        while self.come(&['%']).is_some() {
            base = base.sobre(Fracao { n: 100, d: 1 })?;
        }
        if self.come(&['^']).is_some() {
            return base.elevado(self.sinal()?);
        }
        Ok(base)
    }

    fn numero(&mut self) -> Result<Fracao, Erro> {
        self.olha();
        let fim = self
            .resto
            .find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',')
            .unwrap_or(self.resto.len());
        let (escrito, resto) = self.resto.split_at(fim);
        self.resto = resto;
        let (inteiro, fracao) = partes(escrito).ok_or(BadExpression)?;
        let mut n = 0i128;
        for c in inteiro.bytes().chain(fracao.bytes()) {
            if c.is_ascii_digit() {
                let v = n.checked_mul(10).ok_or(Overflow)?;
                n = v.checked_add(i128::from(c - b'0')).ok_or(Overflow)?;
            }
        }
        let casas = u32::try_from(fracao.len()).map_err(|_| Overflow)?;
        Fracao::nova(n, 10i128.checked_pow(casas).ok_or(Overflow)?)
    }
}

/// A parte inteira (ainda com os pontos de milhar) e a decimal.
fn partes(escrito: &str) -> Option<(&str, &str)> {
    let digitos = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let milhares = |s: &str, sep: char| {
        let mut grupos = s.split(sep);
        let primeiro = grupos.next().unwrap_or("");
        digitos(primeiro)
            && primeiro.len() <= 3
            && !primeiro.starts_with('0')
            && grupos.all(|g| g.len() == 3 && digitos(g))
    };
    let Some(ultimo) = escrito.rfind(['.', ',']) else {
        return digitos(escrito).then_some((escrito, ""));
    };
    let (antes, depois) = (&escrito[..ultimo], &escrito[ultimo + 1..]);
    let sep = if escrito[ultimo..].starts_with('.') {
        '.'
    } else {
        ','
    };
    if antes.contains(sep) {
        // `1.234.567`: o separador se repete, só pode ser milhar.
        return milhares(escrito, sep).then_some((escrito, ""));
    }
    let outro = if sep == '.' { ',' } else { '.' };
    if antes.contains(outro) {
        return (milhares(antes, outro) && digitos(depois)).then_some((antes, depois));
    }
    let ambiguo = milhares(escrito, sep);
    (digitos(antes) && digitos(depois) && !ambiguo).then_some((antes, depois))
}

/// O resultado de `expressao`.
///
/// # Errors
///
/// [`Erro`].
pub fn calcula(expressao: &str) -> Result<String, Erro> {
    let mut l = Leitor {
        resto: expressao,
        fundo: 0,
    };
    let v = l.soma()?;
    if l.olha().is_some() {
        return Err(BadExpression);
    }
    Ok(v.texto())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn conta_exata() {
        for (conta, certo) in [
            ("1+1", "2"),
            ("0,1 + 0.2", "0,3"),
            ("2 + 3 x 4", "14"),
            ("(2+3)*4", "20"),
            ("1/3*3", "1"),
            ("10 ÷ 4", "2,5"),
            ("-2^2", "-4"),
            ("2^-2", "0,25"),
            ("2^3^2", "512"),
            ("15% * 200", "30"),
            ("1.234,56 + 0", "1234,56"),
            ("1,234.5 * 2", "2469"),
            ("1.234.567", "1234567"),
            ("0.125", "0,125"),
            ("-5/100", "-0,05"),
            ("- - 3", "3"),
            ("0^0", "1"),
        ] {
            assert_eq!(calcula(conta).as_deref(), Ok(certo), "{conta}");
        }
    }

    #[test]
    fn o_que_nao_termina_diz_que_foi_arredondado() {
        assert_eq!(calcula("2/3").as_deref(), Ok("≈ 0,666666666667"));
        assert_eq!(calcula("-1/3").as_deref(), Ok("≈ -0,333333333333"));
        // Sem lugar para 12 casas, usa as que cabem.
        let grande = calcula("10^30/3").unwrap();
        assert!(grande.starts_with("≈ 333333333333333333333333333333,33"));
        assert!(grande.len() <= 128);
    }

    #[test]
    fn recusa_o_que_nao_e_conta() {
        let aninhada = "(".repeat(1000) + "1";
        for ruim in [
            "",
            "1 +",
            "2 2",
            "abc",
            "(1",
            "1)",
            "2^0,5",
            "1.",
            ".5",
            "1..2",
            "1.23.456",
            // Mil ou um? Depende de quem escreveu.
            "1.000 + 500",
            "1,250",
            &aninhada,
        ] {
            assert_eq!(calcula(ruim), Err(BadExpression), "{ruim}");
        }
        assert_eq!(calcula("1/(2-2)"), Err(DivisionByZero));
        assert_eq!(calcula("0^-1"), Err(DivisionByZero));
        assert_eq!(calcula("10^40"), Err(Overflow));
        assert_eq!(calcula("9^9^9^9"), Err(Overflow));
        assert_eq!(calcula("1/(-2*2^126)"), Err(Overflow));
        assert_eq!(calcula(&"9".repeat(60)), Err(Overflow));
        assert_eq!(calcula("2^999999999999"), Err(Overflow));
        // Base 1 não estoura e termina logo.
        assert_eq!(calcula("1^999999999999").as_deref(), Ok("1"));
    }
}
