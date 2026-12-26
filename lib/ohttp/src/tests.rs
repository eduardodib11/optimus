use crate::{Error, MAX_HEADERS, Method, Request, Response, write_request};

/// Entrega `data` em pedaços de `step` bytes e fecha a conexão se a resposta
/// não terminou antes. Devolve estado e corpo.
fn run_step(data: &[u8], step: usize, cap: usize) -> Result<(u16, Vec<u8>), Error> {
    let mut head = vec![0u8; 16 * 1024];
    let mut body = vec![0u8; cap];
    let mut r = Response::new(&mut head, &mut body);
    let mut done = false;
    for part in data.chunks(step) {
        done = r.push(part)?;
    }
    if !done {
        r.eof()?;
    }
    Ok((r.status().unwrap(), r.body().to_vec()))
}

/// A resposta inteira e byte a byte têm de dar o mesmo resultado.
fn run(data: &[u8]) -> Result<(u16, Vec<u8>), Error> {
    let whole = run_step(data, data.len().max(1), 4096);
    for step in [1, 2, 3, 7] {
        assert_eq!(run_step(data, step, 4096), whole, "pedaços de {step}");
    }
    whole
}

fn ok(data: &[u8]) -> Vec<u8> {
    run(data).unwrap().1
}

fn err(data: &[u8]) -> Error {
    run(data).unwrap_err()
}

#[test]
fn corpo_por_content_length() {
    let r = run(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello");
    assert_eq!(r, Ok((200, b"hello".to_vec())));
}

#[test]
fn corpo_chunked_com_extensao_e_trailer() {
    let data = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: Chunked\r\n\r\n\
        4;x=y\r\nWiki\r\n5\r\npedia\r\n0\r\nX-Soma: 1\r\n\r\n";
    assert_eq!(ok(data), b"Wikipedia");
}

#[test]
fn corpo_ate_o_fim_da_conexao() {
    assert_eq!(ok(b"HTTP/1.0 200 OK\r\n\r\nabc"), b"abc");
    assert_eq!(ok(b"HTTP/1.1 404 Not Found\r\n\r\n"), b"");
}

#[test]
fn respostas_sem_corpo_e_provisorias() {
    let r = run(b"HTTP/1.1 204 No Content\r\n\r\n");
    assert_eq!(r, Ok((204, vec![])));
    let r = run(b"HTTP/1.1 304 Not Modified\r\nContent-Length: 9\r\n\r\n");
    assert_eq!(r, Ok((304, vec![])));
    let data = b"HTTP/1.1 103 Early Hints\r\nLink: </a>\r\n\r\n\
        HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nz";
    assert_eq!(run(data), Ok((200, b"z".to_vec())));
    let muitas = b"HTTP/1.1 100 Continue\r\n\r\n".repeat(20);
    assert_eq!(err(&muitas), Error::StatusLine);
}

#[test]
fn cabecalhos_sem_diferenca_de_caixa() {
    let mut head = [0u8; 256];
    let mut body = [0u8; 16];
    let mut r = Response::new(&mut head, &mut body);
    assert_eq!(r.header("location"), None);
    let data = b"HTTP/1.1 301 Moved\r\nLOCATION: \t https://a.example/x \r\n\
        content-type:text/html\r\nContent-Length: 0\r\n\r\n";
    assert_eq!(r.push(data), Ok(true));
    assert_eq!(r.header("Location"), Some(&b"https://a.example/x"[..]));
    assert_eq!(r.header("Content-Type"), Some(&b"text/html"[..]));
    assert_eq!(r.header("set-cookie"), None);
}

#[test]
fn resposta_partida_e_recusada() {
    for data in [
        &b""[..],
        b"HTTP/1.1 200 OK\r\n",
        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n",
        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhell",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWi",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n",
        b"HTTP/1.1 100 Continue\r\n\r\n",
    ] {
        assert_eq!(err(data), Error::Truncated, "{data:?}");
    }
}

#[test]
fn corpo_parcial_nao_e_entregue() {
    let mut head = [0u8; 256];
    let mut body = [0u8; 16];
    let mut r = Response::new(&mut head, &mut body);
    assert_eq!(
        r.push(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nab"),
        Ok(false)
    );
    assert_eq!(r.body(), b"");
    assert_eq!(r.eof(), Err(Error::Truncated));
    // Depois de um erro nada mais é aceito.
    assert_eq!(r.push(b"cde"), Err(Error::Truncated));
    assert_eq!(r.body(), b"");
}

#[test]
fn tamanhos_falsos_sao_recusados() {
    for value in [
        "x",
        "-1",
        "+5",
        "5 5",
        "5,5",
        "0x5",
        "",
        "99999999999999999999999999",
    ] {
        let data = format!("HTTP/1.1 200 OK\r\nContent-Length: {value}\r\n\r\nhello");
        assert_eq!(err(data.as_bytes()), Error::Length, "{value:?}");
    }
    // Menor que o corpo enviado: sobra byte.
    let data = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhello";
    assert_eq!(err(data), Error::Trailing);
    // Repetido, mesmo igual.
    let data = b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\ncontent-length: 1\r\n\r\na";
    assert_eq!(err(data), Error::Header);
}

#[test]
fn corpo_maior_que_o_limite() {
    let data = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n";
    assert_eq!(run_step(data, 1, 4), Err(Error::BodyTooLarge));
    let data = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
        3\r\nabc\r\n2\r\n";
    assert_eq!(run_step(data, 1, 4), Err(Error::BodyTooLarge));
    let data = b"HTTP/1.1 200 OK\r\n\r\nabcde";
    assert_eq!(run_step(data, 1, 4), Err(Error::BodyTooLarge));
    assert_eq!(run_step(data, 1, 5).map(|r| r.1), Ok(b"abcde".to_vec()));
}

#[test]
fn chunked_malformado_e_recusado() {
    for chunks in [
        "g\r\n",
        "\r\n",
        " 1\r\na\r\n0\r\n\r\n",
        "1 \r\na\r\n0\r\n\r\n",
        "-1\r\n",
        "0x1\r\na\r\n",
        "1\na\r\n0\r\n\r\n",
        "1\r\nab\r\n0\r\n\r\n",
        "1\r\na\n0\r\n\r\n",
        "1;\x00\r\na\r\n",
        "11111111111111111\r\n",
        "0\r\nsem dois pontos\r\n\r\n",
        "0\r\n\rx",
    ] {
        let data = format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{chunks}");
        assert_eq!(err(data.as_bytes()), Error::Chunk, "{chunks:?}");
    }
}

#[test]
fn chunked_aceita_espaco_antes_da_extensao() {
    let data = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
        1 ;x=y\r\na\r\n0\t ; z\r\n\r\n";
    assert_eq!(ok(data), b"a");
}

#[test]
fn post_sem_corpo_declara_tamanho_zero() {
    let mut out = [0u8; 512];
    let r = Request {
        method: Method::Post,
        ..request()
    };
    let n = write_request(&r, &mut out).unwrap();
    assert!(
        core::str::from_utf8(&out[..n])
            .unwrap()
            .contains("\r\nContent-Length: 0\r\n")
    );
}

#[test]
fn linha_de_tamanho_e_trailers_tem_limite() {
    let head = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
    let ext = format!("{head}0;{}\r\n\r\n", "a".repeat(1000));
    assert_eq!(err(ext.as_bytes()), Error::Chunk);
    let trailers = format!("{head}0\r\n{}\r\n", "A: 1\r\n".repeat(200));
    assert_eq!(err(trailers.as_bytes()), Error::Chunk);
}

#[test]
fn enquadramento_ambiguo_e_recusado() {
    let data = b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n";
    assert_eq!(err(data), Error::Framing);
    for te in ["gzip", "gzip, chunked", "chunked, chunked", "identity", ""] {
        let data = format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: {te}\r\n\r\n");
        assert_eq!(err(data.as_bytes()), Error::Framing, "{te:?}");
    }
    let data = b"HTTP/1.0 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
    assert_eq!(err(data), Error::Framing);
    let data = b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 0\r\n\r\n";
    assert_eq!(err(data), Error::Encoding);
    let data = b"HTTP/1.1 200 OK\r\nContent-Encoding: identity\r\nContent-Length: 0\r\n\r\n";
    assert_eq!(ok(data), b"");
}

#[test]
fn linha_de_estado_invalida() {
    for line in [
        "HTTP/2 200 OK",
        "HTTP/1.1 20 OK",
        "HTTP/1.1 2000 OK",
        "HTTP/1.1  200 OK",
        "HTTP/1.1 099 X",
        "HTTP/1.1 600 X",
        "HTTP/1.1 101 Switching Protocols",
        "ICY 200 OK",
        "HTTP/1.1 200 O\x01K",
    ] {
        let data = format!("{line}\r\n\r\n");
        assert_eq!(err(data.as_bytes()), Error::StatusLine, "{line:?}");
    }
    assert_eq!(run(b"HTTP/1.1 200\r\n\r\n").map(|r| r.0), Ok(200));
}

#[test]
fn cabecalho_invalido() {
    for header in [
        "Sem-Dois-Pontos",
        ": vazio",
        "Nome : x",
        "No me: x",
        " dobrado: x",
        "A: 1\r\n\tdobra",
        "A: \x00",
        "A: \x7f",
        "A: 1\nB: 2",
        "A: 1\rB: 2",
    ] {
        let data = format!("HTTP/1.1 200 OK\r\n{header}\r\nContent-Length: 0\r\n\r\n");
        assert_eq!(err(data.as_bytes()), Error::Header, "{header:?}");
    }
    for name in ["Location", "Content-Type"] {
        let data = format!("HTTP/1.1 200 OK\r\n{name}: a\r\n{name}: b\r\n\r\n");
        assert_eq!(err(data.as_bytes()), Error::Header, "{name}");
    }
}

#[test]
fn cabeca_tem_limite() {
    let data = format!(
        "HTTP/1.1 200 OK\r\n{}\r\n",
        "A: 1\r\n".repeat(MAX_HEADERS + 1)
    );
    assert_eq!(err(data.as_bytes()), Error::HeadTooLarge);
    let data = format!("HTTP/1.1 200 OK\r\nA: {}\r\n\r\n", "x".repeat(20_000));
    assert_eq!(err(data.as_bytes()), Error::HeadTooLarge);
}

fn request<'a>() -> Request<'a> {
    Request {
        method: Method::Get,
        host: "exemplo.com.br",
        target: "/a?b=1",
        user_agent: "Optimus",
        accept: "text/html",
        body: None,
        close: true,
    }
}

#[test]
fn pedido_get_e_post() {
    let mut out = [0u8; 512];
    let n = write_request(&request(), &mut out).unwrap();
    assert_eq!(
        core::str::from_utf8(&out[..n]).unwrap(),
        "GET /a?b=1 HTTP/1.1\r\nHost: exemplo.com.br\r\nUser-Agent: Optimus\r\n\
         Accept: text/html\r\nAccept-Encoding: identity\r\n\
         Connection: close\r\n\r\n"
    );
    let post = Request {
        method: Method::Post,
        target: "/dns-query",
        accept: "application/dns-message",
        body: Some(("application/dns-message", b"\x00\x01\x02")),
        close: false,
        ..request()
    };
    let n = write_request(&post, &mut out).unwrap();
    assert_eq!(
        &out[..n],
        b"POST /dns-query HTTP/1.1\r\nHost: exemplo.com.br\r\nUser-Agent: Optimus\r\n\
          Accept: application/dns-message\r\nContent-Type: application/dns-message\r\n\
          Content-Length: 3\r\n\r\n\x00\x01\x02"
    );
}

#[test]
fn pedido_nao_aceita_injecao() {
    let mut out = [0u8; 512];
    for bad in ["a\r\nX: 1", "a b", "a\n", "", "é.com", "a\x00"] {
        let host = Request {
            host: bad,
            ..request()
        };
        assert_eq!(
            write_request(&host, &mut out),
            Err(Error::Request),
            "{bad:?}"
        );
        let target = format!("/{bad}");
        if !bad.is_empty() {
            let r = Request {
                target: &target,
                ..request()
            };
            assert_eq!(write_request(&r, &mut out), Err(Error::Request), "{bad:?}");
        }
    }
    for target in ["", "a", "http://x/"] {
        let r = Request {
            target,
            ..request()
        };
        assert_eq!(
            write_request(&r, &mut out),
            Err(Error::Request),
            "{target:?}"
        );
    }
    let r = Request {
        user_agent: "a\r\nb",
        ..request()
    };
    assert_eq!(write_request(&r, &mut out), Err(Error::Request));
    let r = Request {
        accept: "a\r\nb",
        ..request()
    };
    assert_eq!(write_request(&r, &mut out), Err(Error::Request));
    let r = Request {
        body: Some(("a\nb", b"")),
        ..request()
    };
    assert_eq!(write_request(&r, &mut out), Err(Error::Request));
    assert_eq!(
        write_request(&request(), &mut [0u8; 20]),
        Err(Error::NoSpace)
    );
}
