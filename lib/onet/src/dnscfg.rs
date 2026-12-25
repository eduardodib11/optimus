//! Configuração do DNS do sistema (`netd.dns`, T-730; ADR 0076, item 7).
//!
//! O arquivo `netd.dns` do bootfs diz qual servidor DoT o `netd` usa e o que
//! fazer quando não há enlace seguro. Texto simples, itens separados por
//! espaço, `;` ou quebra de linha; `#` começa um comentário até o fim da
//! linha:
//!
//! - `dot=<ip>:<porta>`: o servidor DNS sobre TLS (RFC 7858). O DNS que o
//!   DHCP entrega nunca vira servidor DoT sozinho: não há como autenticá-lo.
//! - `doh=<ip>:<porta>`: no lugar de `dot`, o servidor DNS sobre HTTPS
//!   (RFC 8484; ADR 0090, item 7), para redes que bloqueiam a porta 853. Vale
//!   um dos dois, e o padrão é o DoT;
//! - `caminho=/...`: o caminho do `doh` (padrão `/dns-query`);
//! - `nome=<nome>`: o nome do servidor para o SNI e para a cadeia X.509;
//! - `pin=<64 hex>`: SHA-256 do SPKI do servidor (dispensa cadeia e relógio).
//!   O servidor precisa de `nome` ou de `pin`, senão não há como autenticá-lo;
//! - `claro=nega` (padrão) ou `claro=permite`: o que o resolvedor faz sem
//!   enlace seguro. Com `nega`, nada sai em claro e `connect_name` falha;
//!   com `permite`, o resolvedor volta ao UDP e TCP do DNS do DHCP;
//! - `ancora=<etiqueta>:<algoritmo>:<64 hex>`: o `DS` SHA-256 em que o
//!   DNSSEC confia no lugar das âncoras da raiz da IANA (T-854; só a imagem
//!   de teste, que tem a própria raiz assinada).
//!
//! O parser trata o texto como entrada não confiável: nunca entra em pânico.

use core::fmt::Write;

use crate::arp::Ip4;
use crate::dns::Name;
use crate::dnssec::RootKey;

/// Por que o texto não vale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// Item, endereço, porta, nome ou `pin` fora do formato.
    Syntax,
    /// O servidor `dot` não tem `nome` nem `pin`: não dá para autenticá-lo.
    Unauthenticated,
}

/// O caminho usado sem `caminho=` (RFC 8484, seção 4.1.1).
const DOH_PATH: &str = "/dns-query";
/// Maior `caminho=`.
const MAX_PATH: usize = 64;

/// O caminho do servidor DoH: ASCII visível começando por `/`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DohPath {
    bytes: [u8; MAX_PATH],
    len: u8,
}

impl DohPath {
    fn new(s: &str) -> Option<Self> {
        let ok = s.starts_with('/') && s.bytes().all(|b| b.is_ascii_graphic());
        let mut bytes = [0; MAX_PATH];
        bytes.get_mut(..s.len())?.copy_from_slice(s.as_bytes());
        ok.then_some(Self {
            bytes,
            len: u8::try_from(s.len()).ok()?,
        })
    }

    /// O caminho como texto.
    #[must_use]
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or(DOH_PATH)
    }
}

/// O servidor DNS seguro configurado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Upstream {
    /// Endereço.
    pub ip: Ip4,
    /// Porta (853 no servidor DoT de verdade, 443 no DoH).
    pub port: u16,
    /// Servidor DoH, com o caminho; `None` é DoT.
    pub doh: Option<DohPath>,
    /// Nome do servidor, se houver.
    pub name: Option<Name>,
    /// SHA-256 do SPKI, se houver.
    pub pin: Option<[u8; 32]>,
}

/// O que o `netd.dns` diz.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DnsConfig {
    /// O servidor DoT ou DoH; `None` não tem enlace seguro possível.
    pub upstream: Option<Upstream>,
    /// `claro=permite`: sem enlace, o resolvedor usa o DNS do DHCP.
    pub plain: bool,
    /// Âncora do DNSSEC no lugar da raiz da IANA.
    pub anchor: Option<RootKey>,
}

impl DnsConfig {
    /// Sem arquivo: sem servidor DoT e sem consulta em claro.
    pub const DEFAULT: Self = Self {
        upstream: None,
        plain: false,
        anchor: None,
    };

    /// Lê o texto de `netd.dns`.
    ///
    /// # Errors
    ///
    /// [`ParseError`].
    pub fn parse(text: &str) -> Result<Self, ParseError> {
        let mut cfg = Self::DEFAULT;
        let (mut dot, mut doh, mut path, mut name, mut pin) = (None, None, None, None, None);
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("");
            let items = line
                .split(|c: char| c.is_whitespace() || c == ';')
                .filter(|i| !i.is_empty());
            for item in items {
                let (key, value) = item.split_once('=').ok_or(ParseError::Syntax)?;
                match key {
                    "dot" => dot = Some(socket_addr(value)?),
                    "doh" => doh = Some(socket_addr(value)?),
                    "caminho" => path = Some(DohPath::new(value).ok_or(ParseError::Syntax)?),
                    "nome" => {
                        name = Some(Name::new(value.as_bytes()).ok_or(ParseError::Syntax)?);
                    }
                    "pin" => pin = Some(hex32(value)?),
                    "ancora" => cfg.anchor = Some(root_key(value)?),
                    "claro" => {
                        cfg.plain = match value {
                            "nega" => false,
                            "permite" => true,
                            _ => return Err(ParseError::Syntax),
                        };
                    }
                    _ => return Err(ParseError::Syntax),
                }
            }
        }
        // Um transporte só, e `caminho` é do DoH.
        if (dot.is_some() && doh.is_some()) || (path.is_some() && doh.is_none()) {
            return Err(ParseError::Syntax);
        }
        let doh_path = match doh {
            Some(_) => path.or_else(|| DohPath::new(DOH_PATH)),
            None => None,
        };
        if let Some((ip, port)) = dot.or(doh) {
            if name.is_none() && pin.is_none() {
                return Err(ParseError::Unauthenticated);
            }
            cfg.upstream = Some(Upstream {
                ip,
                port,
                doh: doh_path,
                name,
                pin,
            });
        }
        Ok(cfg)
    }
}

impl Upstream {
    /// O `Host` dos pedidos DoH: o nome do servidor, ou o IP sem nome, com a
    /// porta quando não é a 443. `None` se não couber em `out`.
    #[must_use]
    pub fn authority<'a>(&self, out: &'a mut [u8]) -> Option<&'a str> {
        let mut o = Text { buf: out, len: 0 };
        if let Some(n) = &self.name {
            o.write_str(core::str::from_utf8(n.as_bytes()).ok()?).ok()?;
        } else {
            let [a, b, c, d] = self.ip;
            write!(o, "{a}.{b}.{c}.{d}").ok()?;
        }
        if self.port != 443 {
            write!(o, ":{}", self.port).ok()?;
        }
        let len = o.len;
        core::str::from_utf8(&o.buf[..len]).ok()
    }
}

struct Text<'a> {
    buf: &'a mut [u8],
    len: usize,
}

impl Write for Text<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let end = self.len + s.len();
        let dst = self.buf.get_mut(self.len..end).ok_or(core::fmt::Error)?;
        dst.copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

fn root_key(s: &str) -> Result<RootKey, ParseError> {
    let mut it = s.split(':');
    let mut next = || it.next().ok_or(ParseError::Syntax);
    let key_tag = next()?.parse().map_err(|_| ParseError::Syntax)?;
    let alg = next()?.parse().map_err(|_| ParseError::Syntax)?;
    let digest = hex32(next()?)?;
    if it.next().is_some() {
        return Err(ParseError::Syntax);
    }
    Ok(RootKey {
        key_tag,
        alg,
        digest,
    })
}

fn socket_addr(s: &str) -> Result<(Ip4, u16), ParseError> {
    let (ip, port) = s.rsplit_once(':').ok_or(ParseError::Syntax)?;
    let mut out = [0u8; 4];
    let mut it = ip.split('.');
    for o in &mut out {
        *o = it
            .next()
            .and_then(|p| p.parse().ok())
            .ok_or(ParseError::Syntax)?;
    }
    if it.next().is_some() || out == [0; 4] {
        return Err(ParseError::Syntax);
    }
    match port.parse::<u16>() {
        Ok(p) if p != 0 => Ok((out, p)),
        _ => Err(ParseError::Syntax),
    }
}

fn hex32(s: &str) -> Result<[u8; 32], ParseError> {
    let b = s.as_bytes();
    if b.len() != 64 {
        return Err(ParseError::Syntax);
    }
    let nibble = |c: u8| match c {
        b'0'..=b'9' => Ok(c - b'0'),
        b'a'..=b'f' => Ok(c - b'a' + 10),
        b'A'..=b'F' => Ok(c - b'A' + 10),
        _ => Err(ParseError::Syntax),
    };
    let mut out = [0u8; 32];
    for (o, pair) in out.iter_mut().zip(b.chunks_exact(2)) {
        *o = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIN: &str = "d950f1cd6bdafb1e3d60db6bb49087c1d72b03471132221a57a0d9ce8eb72029";

    #[test]
    fn sem_texto_nega_o_claro_e_nao_tem_servidor() {
        let c = DnsConfig::parse("").unwrap();
        assert_eq!(c, DnsConfig::DEFAULT);
        assert!(!c.plain && c.upstream.is_none());
    }

    #[test]
    fn le_servidor_pin_e_queda() {
        let t =
            format!("# teste\ndot=10.0.2.2:47112 nome=tls.optimus.test\npin={PIN};claro=permite");
        let c = DnsConfig::parse(&t).unwrap();
        assert!(c.plain);
        let d = c.upstream.unwrap();
        assert!(d.doh.is_none());
        assert_eq!((d.ip, d.port), ([10, 0, 2, 2], 47112));
        assert_eq!(d.name.unwrap().as_bytes(), b"tls.optimus.test");
        assert_eq!(d.pin.unwrap()[..2], [0xd9, 0x50]);
        assert_eq!(d.pin.unwrap()[31], 0x29);
    }

    #[test]
    fn servidor_sem_nome_nem_pin_nao_vale() {
        assert_eq!(
            DnsConfig::parse("dot=1.1.1.1:853"),
            Err(ParseError::Unauthenticated)
        );
        assert!(DnsConfig::parse("dot=1.1.1.1:853 nome=one.one.one.one").is_ok());
    }

    #[test]
    fn le_o_doh_com_caminho_padrao_ou_proprio() {
        let c = DnsConfig::parse("doh=1.1.1.1:443 nome=cloudflare-dns.com").unwrap();
        let d = c.upstream.unwrap();
        assert_eq!(d.doh.unwrap().as_str(), "/dns-query");
        let mut b = [0u8; 80];
        assert_eq!(d.authority(&mut b), Some("cloudflare-dns.com"));
        let t = format!("doh=10.0.2.2:47115 pin={PIN} caminho=/q");
        let d = DnsConfig::parse(&t).unwrap().upstream.unwrap();
        assert_eq!(d.doh.unwrap().as_str(), "/q");
        assert_eq!(d.authority(&mut b), Some("10.0.2.2:47115"));
        assert_eq!(d.authority(&mut [0u8; 4]), None);
    }

    #[test]
    fn so_um_transporte_e_caminho_bem_formado() {
        let longo = format!("doh=1.1.1.1:443 nome=a caminho=/{}", "x".repeat(64));
        for t in [
            "dot=1.1.1.1:853 doh=1.1.1.1:443 nome=a",
            "dot=1.1.1.1:853 nome=a caminho=/dns-query",
            "caminho=/dns-query",
            "doh=1.1.1.1:443 nome=a caminho=dns-query",
            "doh=1.1.1.1:443 nome=a caminho=",
            longo.as_str(),
        ] {
            assert_eq!(DnsConfig::parse(t), Err(ParseError::Syntax), "{t}");
        }
        assert_eq!(
            DnsConfig::parse("doh=1.1.1.1:443"),
            Err(ParseError::Unauthenticated)
        );
    }

    #[test]
    fn le_a_ancora_de_teste() {
        let c = DnsConfig::parse(&format!("ancora=49957:13:{PIN}")).unwrap();
        let a = c.anchor.unwrap();
        assert_eq!((a.key_tag, a.alg, a.digest[0]), (49957, 13, 0xd9));
        for t in ["ancora=1:13", "ancora=1:13:00", "ancora=x:13:00:1"] {
            assert!(DnsConfig::parse(t).is_err(), "{t}");
        }
    }

    #[test]
    fn texto_hostil_so_da_erro() {
        for t in [
            "dot=1.1.1.1",
            "dot=1.1.1.1:0 pin=00",
            "dot=1.1.1.256:853 nome=a",
            "dot=0.0.0.0:853 nome=a",
            "claro=talvez",
            "pin=zz",
            "nome=",
            "xyz",
            "desconhecido=1",
            "doh=1.1.1.1",
        ] {
            assert!(DnsConfig::parse(t).is_err(), "{t}");
        }
    }
}
