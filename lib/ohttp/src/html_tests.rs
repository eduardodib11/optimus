use super::{Charset, Text, plain_to_text, to_text};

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
fn texto_cru_de_title_textarea_e_xmp() {
    let html = "<title>Usar <iframe> &amp; <!-- no site</title><p>um</p>\
        <textarea><script> &lt;</textarea><xmp><style> &lt;</xmp>fim";
    assert_eq!(
        text(html),
        "Usar <iframe> & <!-- no site\n\num\n\n<script> <<style> &lt;fim"
    );
    // Dentro de `template` continua pulado, e o fim certo é achado.
    assert_eq!(
        text("<template><title></template></title></template>a"),
        "a"
    );
}

#[test]
fn barra_no_fim_nao_fecha_elemento_html() {
    assert_eq!(text("<template/>oculto</template>a"), "a");
    assert_eq!(text("<template data-u=/a/>x</template>a"), "a");
    assert_eq!(text("<template><template />t</template>u</template>a"), "a");
    assert_eq!(text("<script/>x</script>a"), "a");
    assert_eq!(text("<svg x=/>v</svg>a<svg x=y />b"), "ab");
}

#[test]
fn comentario_com_exclamacao() {
    assert_eq!(text("a<!-- x --!><p>texto</p>"), "a\n\ntexto");
    assert_eq!(text("a<!--!>b-->c"), "ac");
}

#[test]
fn marca_de_html_sai_do_svg() {
    assert_eq!(text("<div><svg><path></div><p>artigo</p>"), "artigo");
    assert_eq!(text("<svg><g><text>v</text></g></svg>a<svg><div>b"), "a\nb");
}

#[test]
fn marcador_de_lista_so_com_conteudo() {
    let html = "<ul><li><p>um</p></li><li><img src=x></li><li> <div>dois</div></li></ul>fim";
    assert_eq!(text(html), "- um\n\n- dois\n\nfim");
    assert_eq!(text("<ul><li></ul>a"), "a");
}

#[test]
fn bom_vale_mais_que_o_charset_declarado() {
    let data = "\u{feff}ação".as_bytes();
    assert_eq!(text_as(data, Charset::Windows1252), "ação");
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
    let html = "a\x1b[31m\x00b\u{202e}c\u{200b}d\u{feff}e\u{e0041}f&#x2066;g&#27;h\u{9b}i\u{180b}\u{180f}\u{fff0}\u{1bca0}&#x1D173;\u{1d17a}j";
    assert_eq!(text(html), "a[31mbcdefghij");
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

#[test]
fn texto_simples_guarda_as_marcas_e_tira_o_que_nao_se_ve() {
    let mut out = [0; 64];
    let body = b"\xef\xbb\xbf<b>a &amp; b</b>\r\n\tc\x1b\xe2\x80\x8bd";
    let t = plain_to_text(body, Charset::Unknown, &mut out);
    assert_eq!(&out[..t.len], b"<b>a &amp; b</b>\n\tcd");
    assert!(!t.truncated);
    let t = plain_to_text(b"caf\xe9", Charset::Unknown, &mut out);
    assert_eq!(&out[..t.len], "café".as_bytes());
    let t = plain_to_text(b"abcdef", Charset::Utf8, &mut out[..3]);
    assert!(t.truncated && t.len == 3);
}
