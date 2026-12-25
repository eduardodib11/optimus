//! Configuração do DNS do sistema (`netd.dns`, T-730; ADR 0076, item 7).
//!
//! O arquivo `netd.dns` do bootfs diz qual servidor DoT o `netd` usa e o que
//! fazer quando não há enlace seguro. Texto simples, itens separados por
//! espaço, `;` ou quebra de linha; `#` começa um comentário até o fim da
//! linha:
//!
//! - `dot=<ip>:<porta>`: o servidor DNS sobre TLS (RFC 7858). O DNS que o
//!   DHCP entrega nunca vira servidor DoT sozinho: não há como autenticá-lo.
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

/// O servidor DoT configurado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Upstream {
    /// Endereço.
    pub ip: Ip4,
    /// Porta (853 no servidor de verdade).
    pub port: u16,
    /// Nome do servidor, se houver.
    pub name: Option<Name>,
    /// SHA-256 do SPKI, se houver.
    pub pin: Option<[u8; 32]>,
}

/// O que o `netd.dns` diz.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DnsConfig {
    /// O servidor DoT; `None` não tem enlace seguro possível.
    pub dot: Option<Upstream>,
    /// `claro=permite`: sem enlace, o resolvedor usa o DNS do DHCP.
    pub plain: bool,
    /// Âncora do DNSSEC no lugar da raiz da IANA.
    pub anchor: Option<RootKey>,
}

impl DnsConfig {
    /// Sem arquivo: sem servidor DoT e sem consulta em claro.
    pub const DEFAULT: Self = Self {
        dot: None,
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
        let (mut at, mut name, mut pin) = (None, None, None);
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("");
            let items = line
                .split(|c: char| c.is_whitespace() || c == ';')
                .filter(|i| !i.is_empty());
            for item in items {
                let (key, value) = item.split_once('=').ok_or(ParseError::Syntax)?;
                match key {
                    "dot" => at = Some(socket_addr(value)?),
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
        if let Some((ip, port)) = at {
            if name.is_none() && pin.is_none() {
                return Err(ParseError::Unauthenticated);
            }
            cfg.dot = Some(Upstream {
                ip,
                port,
                name,
                pin,
            });
        }
        Ok(cfg)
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
        assert!(!c.plain && c.dot.is_none());
    }

    #[test]
    fn le_servidor_pin_e_queda() {
        let t =
            format!("# teste\ndot=10.0.2.2:47112 nome=tls.optimus.test\npin={PIN};claro=permite");
        let c = DnsConfig::parse(&t).unwrap();
        assert!(c.plain);
        let d = c.dot.unwrap();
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
        ] {
            assert!(DnsConfig::parse(t).is_err(), "{t}");
        }
    }
}
