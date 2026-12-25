use super::{Charset, Text, to_text};

fn text_as(input: &[u8], charset: Charset) -> String {
    let mut out = vec![0u8; 4096];
    let t = to_text(input, charset, &mut out);
    assert!(!t.truncated);
    String::from_utf8(out[..t.len].to_vec()).unwrap()
}

fn text(input: &str) -> String {
    text_as(input.as_bytes(), Charset::Utf8)
}

#[test]
fn tira_marcas_e_junta_espacos() {
    let html = "<!DOCTYPE html><html><head><meta charset=utf-8><title>Telhas</title></head>\
        <body>\n  <h1>Telha   de\nzinco</h1><p>Preço <b>por</b> <em>metro</em>.</p>\
        <div>Fim<br>mesmo</div></body></html>";
    assert_eq!(
        text(html),
        "Telhas\n\nTelha de zinco\n\nPreço por metro.\n\nFim\nmesmo"
    );
}

#[test]
fn listas_tabelas_e_pre() {
    let html = "<ul><li>um</li><li>dois</li></ul><table><tr><td>a</td><td>b</td></tr>\
        <tr><th>c</th><th>d</th></tr></table><pre>\nx  =  1\n  y</pre>fim";
    assert_eq!(
        text(html),
        "- um\n- dois\n\na b\nc d\n\nx  =  1\n  y\n\nfim"
    );
}

#[test]
fn nao_leva_script_estilo_nem_comentario() {
    let html = "a<script type=x>if (1 < 2) { s = '</p>' }</SCRIPT >b\
        <style>p{}</style>c<!-- <p>não</p> -->d<template><template>t</template>u</template>e\
        <svg><text>v</text></svg>f<svg/>g<iframe src=x><p>i</iframe>h<?pi x?>i<![CDATA[j]]>";
    assert_eq!(text(html), "abcdefghi");
}

#[test]
fn script_vazio_dentro_de_svg_nao_engole_o_resto() {
    assert_eq!(text("a<svg><script/><style /></svg>b"), "ab");
}

#[test]
fn atributo_com_maior_nao_fecha_a_marca() {
    let html = "<a title=\"x>y\" data-z='>' href=/x>link</a> <p hidden=a>ok</p>";
    assert_eq!(text(html), "link\n\nok");
}

#[test]
fn menor_solto_e_texto() {
    assert_eq!(text("1 < 2 e 3<4 </ x> <"), "1 < 2 e 3<4 <");
}

#[test]
fn marca_cortada_nao_vaza() {
    assert_eq!(text("a<p title=\"nunca fecha"), "a");
    assert_eq!(text("a<!-- sem fim <b>b"), "a");
    assert_eq!(text("a<script>sem fim"), "a");
    assert_eq!(text("a<div"), "a");
}

#[test]
fn entidades() {
    assert_eq!(
        text("&lt;a&gt; &amp;amp; &quot;&apos; &ccedil;&atilde;&Eacute; &mdash;&hellip;"),
        "<a> &amp; \"' çãÉ —…"
    );
    assert_eq!(text("&#65;&#x42;&#X43; &#150; x&nbsp;y"), "ABC – x y");
    assert_eq!(
        text("&nada; & &; &#; &#x; &amp"),
        "&nada; & &; &#; &#x; &amp"
    );
    assert_eq!(
        text("&#0;&#xD800;&#99999999999999999999;"),
        "\u{fffd}\u{fffd}\u{fffd}"
    );
    // Referência a marcação vira texto, não marca.
    assert_eq!(text("&lt;script&gt;x&lt;/script&gt;"), "<script>x</script>");
}

#[test]
fn controles_e_invisiveis_somem() {
    let html = "a\x1b[31m\x00b\u{202e}c\u{200b}d\u{feff}e\u{e0041}f&#x2066;g&#27;h\u{9b}i";
    assert_eq!(text(html), "a[31mbcdefghi");
}

#[test]
fn charsets() {
    let latin = b"a\xe7\xe3o \x93x\x94";
    assert_eq!(text_as(latin, Charset::Windows1252), "ação “x”");
    assert_eq!(text_as(latin, Charset::Unknown), "ação “x”");
    assert_eq!(text_as("ação".as_bytes(), Charset::Unknown), "ação");
    assert_eq!(text_as(b"a\xe7o", Charset::Utf8), "a\u{fffd}o");
    for (value, want) in [
        (&b"text/html; charset=UTF-8"[..], Charset::Utf8),
        (b"text/html;charset=\"iso-8859-1\"", Charset::Windows1252),
        (
            b"text/html; a=b; Charset=Windows-1252 ",
            Charset::Windows1252,
        ),
        (b"text/html; format=flowed; charset=utf-8", Charset::Utf8),
        (b"text/html", Charset::Unknown),
        (b"text/html; charset=koi8-r", Charset::Unknown),
    ] {
        assert_eq!(Charset::from_content_type(value), want, "{value:?}");
    }
}

#[test]
fn saida_cheia_corta_em_caractere_inteiro() {
    let mut out = [0u8; 4];
    let t = to_text("abcçd".as_bytes(), Charset::Utf8, &mut out);
    assert_eq!(
        t,
        Text {
            len: 3,
            truncated: true
        }
    );
    assert_eq!(&out[..3], b"abc");
    let t = to_text(b"<p>abcd</p>\n", Charset::Utf8, &mut out);
    assert_eq!(
        t,
        Text {
            len: 4,
            truncated: false
        }
    );
}

#[test]
fn entrada_hostil_e_linear() {
    // Cada um destes custaria tempo quadrático se houvesse volta atrás.
    for piece in [
        "<a ",
        "<!--",
        "&",
        "<script></scrip",
        "<p x='",
        "</",
        "<template>",
    ] {
        let input = piece.repeat(200_000);
        let mut out = vec![0u8; 64];
        to_text(input.as_bytes(), Charset::Unknown, &mut out);
    }
}
