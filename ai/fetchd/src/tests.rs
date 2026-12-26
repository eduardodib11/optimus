use std::collections::VecDeque;

use ohttp::Response;

use crate::busca::Resposta;
use crate::web_servidor::WebError;
use crate::{Feito, MAX_REDIRECTS, Rede, Url, busca, erro_http, resgate_hash};

#[test]
fn so_passa_https_por_nome() {
    for url in [
        "http://exemplo.com/",
        "ftp://exemplo.com/",
        "https://10.0.2.2/",
        "https://127.1/",
        "https://2130706433/",
        "https://0x7f.0.0.0x1/",
        "https://[::1]/",
        "https://localhost/",
        "https://usuario@exemplo.com/",
        "https://exemplo.com@atacante.example/",
        "https://exemplo.com\\@atacante.example/",
        "https://ex%61mplo.com/",
        "https://exemplo.com./",
        "https://exemplo..com/",
        "https://-a.com/",
        "https://exemplo.com:0/",
        "https://exemplo.com:/",
        "https://exemplo.com:65536/",
        "https://exemplo.com/a b",
        "https://exemplo.com/a\r\nX: 1",
        "https://exêmplo.com/",
        "https://",
        "",
    ] {
        assert_eq!(Url::parse(url), None, "{url}");
    }
    assert!(Url::parse(&format!("https://{}.com/", "a".repeat(64))).is_none());
}

#[test]
fn o_nome_e_o_que_o_usuario_confirmou() {
    for url in [
        "https://Exemplo.COM",
        "HTTPS://a.exemplo.com:8443/x?y=1#z",
        "https://exemplo.com?q=@outro.com",
        "https://exemplo.com#@outro.com",
    ] {
        let u = Url::parse(url).unwrap();
        let dominio = opl::domain(url).unwrap().to_ascii_lowercase();
        assert_eq!(u.host, dominio, "{url}");
        assert!(u.target.starts_with('/'));
    }
    let u = Url::parse("https://A.exemplo.com:443/x?y#z").unwrap();
    assert_eq!(u.to_string(), "https://a.exemplo.com/x?y");
}

#[test]
fn redirecionamento_relativo() {
    let base = Url::parse("https://a.com/x/y?q=1").unwrap();
    for (location, want) in [
        ("/z", "https://a.com/z"),
        ("z", "https://a.com/x/z"),
        ("../z", "https://a.com/z"),
        ("../../../z/.", "https://a.com/z/"),
        ("?p=2", "https://a.com/x/y?p=2"),
        ("#f", "https://a.com/x/y?q=1"),
        ("//b.com/w", "https://b.com/w"),
        ("https://b.com", "https://b.com/"),
    ] {
        let next = base.resolve(location.as_bytes()).unwrap();
        assert_eq!(next.to_string(), want, "{location}");
    }
    for location in ["http://a.com/", "https://10.0.0.1/", "javascript:x", ""] {
        assert_eq!(base.resolve(location.as_bytes()), None, "{location}");
    }
}

/// Um servidor que entrega respostas escritas, uma por conexão.
#[derive(Default)]
struct Servidor {
    respostas: VecDeque<String>,
    pedidos: Vec<String>,
}

impl Rede for Servidor {
    fn troca(
        &mut self,
        url: &Url,
        pedido: &[u8],
        resposta: &mut Resposta<'_>,
        _: u64,
    ) -> Result<(), WebError> {
        self.pedidos.push(format!(
            "{url}\n{}",
            String::from_utf8(pedido.to_vec()).unwrap()
        ));
        let r = self.respostas.pop_front().ok_or(WebError::Connect)?;
        for pedaco in r.as_bytes().chunks(7) {
            Response::push(resposta, pedaco).map_err(erro_http)?;
        }
        resposta.eof().map_err(erro_http)
    }
}

fn ok(tipo: &str, corpo: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {tipo}\r\nContent-Length: {}\r\n\r\n{corpo}",
        corpo.len()
    )
}

fn para(location: &str) -> String {
    format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\n\r\n")
}

fn roda(respostas: &[String], saida: usize) -> (Result<Feito, WebError>, String, Vec<String>) {
    let mut s = Servidor {
        respostas: respostas.iter().cloned().collect(),
        ..Servidor::default()
    };
    let (mut cabeca, mut corpo, mut out) = ([0; 1024], [0; 4096], vec![0; saida]);
    let url = Url::parse("https://a.com/p").unwrap();
    let r = busca(&mut s, url, &mut cabeca, &mut corpo, &mut out, 0);
    let texto = match r {
        Ok(Feito::Pagina(n)) => String::from_utf8(out[..n].to_vec()).unwrap(),
        _ => String::new(),
    };
    (r, texto, s.pedidos)
}

#[test]
fn html_texto_e_json_viram_texto() {
    let html = ok("text/html; charset=utf-8", "<p>oi<script>x()</script></p>");
    assert_eq!(roda(&[html], 256).1, "oi");
    let texto = ok("TEXT/PLAIN", "<p>oi</p>");
    assert_eq!(roda(&[texto], 256).1, "<p>oi</p>");
    let json = ok("application/ld+json", "{\"a\":\"é\"}");
    assert_eq!(roda(&[json], 256).1, "{\"a\":\"é\"}");
    for tipo in ["image/png", "application/octet-stream", "text/css"] {
        assert_eq!(
            roda(&[ok(tipo, "x")], 256).0,
            Err(WebError::BadType),
            "{tipo}"
        );
    }
    let sem_tipo = "HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nx".to_string();
    assert_eq!(roda(&[sem_tipo], 256).0, Err(WebError::BadType));
}

#[test]
fn o_pedido_nao_leva_cookie_nem_referer() {
    let (_, _, pedidos) = roda(&[ok("text/plain", "x")], 256);
    assert_eq!(
        pedidos,
        [
            "https://a.com/p\nGET /p HTTP/1.1\r\nHost: a.com\r\nUser-Agent: Mozilla/5.0\r\n\
          Accept: text/html, text/plain, application/json\r\nAccept-Encoding: identity\r\n\
          Connection: close\r\n\r\n"
        ]
    );
}

#[test]
fn o_texto_que_nao_cabe_e_marcado() {
    let (_, texto, _) = roda(&[ok("text/plain", &"a".repeat(100))], 40);
    assert_eq!(texto, format!("{}\n[texto cortado]", "a".repeat(24)));
}

#[test]
fn segue_so_no_mesmo_dominio() {
    let (r, texto, pedidos) = roda(&[para("/q"), ok("text/plain", "q")], 256);
    assert_eq!((r, texto.as_str()), (Ok(Feito::Pagina(1)), "q"));
    assert!(pedidos[1].starts_with("https://a.com/q\n"));
    // Outro domínio, subdomínio ou porta: volta a quem pediu, sem conexão.
    for fora in [
        "https://b.com/x",
        "https://www.a.com/p",
        "https://a.com:8443/p",
    ] {
        let (r, _, pedidos) = roda(&[para(fora)], 256);
        assert_eq!(r, Ok(Feito::Redireciona(fora.to_string())), "{fora}");
        assert_eq!(pedidos.len(), 1);
    }
    assert_eq!(roda(&[para("http://a.com/")], 256).0, Err(WebError::BadUrl));
    assert_eq!(
        roda(&[para("https://10.0.0.1/")], 256).0,
        Err(WebError::BadUrl)
    );
}

#[test]
fn tres_redirecionamentos_no_maximo() {
    let mut r = vec![para("/r"); MAX_REDIRECTS];
    r.push(ok("text/plain", "fim"));
    assert_eq!(roda(&r, 256).0, Ok(Feito::Pagina(3)));
    let laco = vec![para("/r"); MAX_REDIRECTS + 2];
    let (r, _, pedidos) = roda(&laco, 256);
    assert_eq!(r, Err(WebError::Status));
    assert_eq!(pedidos.len(), MAX_REDIRECTS + 1);
}

#[test]
fn resposta_ruim_nao_vira_pagina() {
    let casos = [
        (
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n",
            WebError::Status,
        ),
        ("lixo\r\n\r\n", WebError::Status),
        (
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 10\r\n\r\nx",
            WebError::Connect,
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 999999\r\n\r\n",
            WebError::TooLarge,
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Encoding: gzip\r\n\r\n",
            WebError::Status,
        ),
    ];
    for (resposta, erro) in casos {
        assert_eq!(
            roda(&[resposta.to_string()], 256).0,
            Err(erro),
            "{resposta:?}"
        );
    }
}

#[test]
fn o_hash_e_o_do_policyd() {
    for n in [8, 9, 100] {
        let corpo: Vec<u8> = (0..n).collect();
        assert_eq!(resgate_hash(&corpo), policyd::args_hash(&corpo));
    }
    assert_eq!(resgate_hash(&[0; 7]), None);
}
