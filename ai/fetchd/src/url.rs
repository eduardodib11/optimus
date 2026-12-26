//! As URLs do `web.fetch`: só `https`, por nome. O que o usuário confirmou na
//! Faixa é o domínio que a `opl` lê da URL; aqui só passa o que não pode ser
//! lido de outro jeito (sem `@`, `%` no nome, `\`, IP nem não ASCII).

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::{MAX_HOST, MAX_URL};

const HTTPS: &str = "https://";

/// Uma URL `https` conferida.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    /// Nome do servidor, em minúsculas.
    pub host: String,
    /// Porta (443 se a URL não diz).
    pub port: u16,
    /// Caminho e consulta, começando por `/`; sem o fragmento.
    pub target: String,
}

/// Só ASCII visível e sem `\`, que navegadores leem como `/`.
fn clean(s: &str) -> bool {
    s.len() <= MAX_URL && s.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
}

/// Nome de servidor: rótulos de letras, dígitos e `-`, pelo menos dois, e o
/// último com letra (o que recusa IPv4 em qualquer grafia).
fn name(host: &str) -> bool {
    let label = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    let last = host.rsplit('.').next().unwrap_or("");
    host.len() <= MAX_HOST
        && host.contains('.')
        && host.split('.').all(label)
        && last.bytes().any(|b| b.is_ascii_alphabetic())
        && !last.to_ascii_lowercase().starts_with("0x")
}

fn port(s: &str) -> Option<u16> {
    let digits = !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| s.parse().ok()).flatten().filter(|p| *p != 0)
}

impl Url {
    /// Lê uma URL absoluta.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        if !clean(s) || !s.get(..HTTPS.len())?.eq_ignore_ascii_case(HTTPS) {
            return None;
        }
        let rest = &s[HTTPS.len()..];
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, p)) => (host, port(p)?),
            None => (authority, 443),
        };
        if !name(host) {
            return None;
        }
        let tail = tail.split('#').next().unwrap_or("");
        let target = if tail.starts_with('/') {
            tail.to_string()
        } else {
            format!("/{tail}")
        };
        Some(Self {
            host: host.to_ascii_lowercase(),
            port,
            target,
        })
    }

    /// O valor de `Host`.
    #[must_use]
    pub fn authority(&self) -> String {
        match self.port {
            443 => self.host.clone(),
            p => format!("{}:{p}", self.host),
        }
    }

    /// O mesmo servidor e porta.
    #[must_use]
    pub fn same_site(&self, other: &Self) -> bool {
        self.host == other.host && self.port == other.port
    }

    /// O `Location` de um redirecionamento, a partir desta URL. `None` para o
    /// que não é `https` por nome.
    #[must_use]
    pub fn resolve(&self, location: &[u8]) -> Option<Self> {
        let loc = core::str::from_utf8(location).ok()?;
        if loc.is_empty() || !clean(loc) {
            return None;
        }
        if loc.starts_with("//") {
            return Self::parse(&format!("https:{loc}"));
        }
        // `esquema:` antes da primeira `/`, `?` ou `#` é uma URL absoluta.
        let head = loc.split(['/', '?', '#']).next().unwrap_or("");
        if head.contains(':') {
            return Self::parse(loc);
        }
        let loc = loc.split('#').next().unwrap_or("");
        let path = self.target.split('?').next().unwrap_or("/");
        let target = if loc.is_empty() {
            self.target.clone()
        } else if loc.starts_with('?') {
            format!("{path}{loc}")
        } else if loc.starts_with('/') {
            without_dots(loc)
        } else {
            let dir = &path[..=path.rfind('/').unwrap_or(0)];
            without_dots(&format!("{dir}{loc}"))
        };
        (target.len() <= MAX_URL).then(|| Self {
            host: self.host.clone(),
            port: self.port,
            target,
        })
    }
}

impl core::fmt::Display for Url {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{HTTPS}{}{}", self.authority(), self.target)
    }
}

/// Tira `.` e `..` do caminho (RFC 3986, 5.2.4), sem tocar na consulta.
fn without_dots(target: &str) -> String {
    let (path, query) = match target.find('?') {
        Some(at) => target.split_at(at),
        None => (target, ""),
    };
    let mut out: Vec<&str> = Vec::new();
    let mut parts = path.split('/').skip(1).peekable();
    while let Some(part) = parts.next() {
        let last = parts.peek().is_none();
        match part {
            "." | ".." => {
                if part == ".." {
                    out.pop();
                }
                if last {
                    out.push("");
                }
            }
            p => out.push(p),
        }
    }
    format!("/{}{query}", out.join("/"))
}
