//! Testes no host: a montagem com registros ao acaso, o ciclo com um modelo
//! escrito no teste e a gramática contra o leitor do OPS.

#![allow(clippy::many_single_char_names, reason = "o leitor de GBNF do teste")]

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use oai::anel::{Confianca, FIM, Fim, Forma, Motivo, PLANO, TEXTO};
use oai::contexto::{self, Especie, Registro};
use oai::itens::{self, Item, Tipo, etiqueta};
use oai::servidor::{AiError, Papel};

use crate::ciclo::{Geracao, Motor, Saida, preparar};
use crate::montagem::{Montagem, montar};
use crate::{CONTEXTO, LIMITE, gramatica, prefixo};

/// xorshift64*: determinístico, para os casos ao acaso.
struct Acaso(u64);

impl Acaso {
    fn abaixo(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let x = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33;
        usize::try_from(x).unwrap() % n
    }

    fn byte(&mut self, n: usize) -> u8 {
        u8::try_from(self.abaixo(n)).unwrap()
    }
}

const ESPECIES: [Especie; 9] = [
    Especie::Pedido,
    Especie::Usuario,
    Especie::Assistente,
    Especie::Texto,
    Especie::Leitor,
    Especie::Valor,
    Especie::Forma,
    Especie::Falha,
    Especie::ErroPlano,
];

fn dados(registros: &[Registro<'_>]) -> Vec<u8> {
    let mut buf = vec![0; 64 * 1024];
    let mut n = contexto::grava_cabeca(9, 0, &mut buf).unwrap();
    for r in registros {
        n += contexto::grava(r, &mut buf[n..]).unwrap();
    }
    buf.truncate(n);
    buf
}

fn registro<'a>(especie: Especie, etiquetas: u8, nome: &'a str, texto: &'a str) -> Registro<'a> {
    Registro {
        especie,
        etiquetas,
        nome,
        texto,
        tamanho: 3,
    }
}

fn pedido(texto: &str) -> Registro<'_> {
    registro(Especie::Pedido, etiqueta::USER, "", texto)
}

fn memoria(etiquetas: u8, texto: &str) -> Vec<u8> {
    let item = Item {
        id: 1,
        data: 0,
        etiquetas,
        tipo: Tipo::Perfil,
        texto,
    };
    let mut buf = vec![0; 8192];
    let n = itens::grava(&item, &mut buf).unwrap();
    buf.truncate(n);
    buf
}

fn tudo(m: &Montagem) -> String {
    m.mensagens.iter().map(|(_, t)| t.as_str()).collect()
}

/// O aceite da T-843: em nenhuma montagem um texto `EXTERNAL` cru aparece.
#[test]
fn nenhum_texto_externo_cru_em_nenhuma_montagem() {
    let mut a = Acaso(0x0843);
    let (mut montadas, mut lidos) = (0, 0);
    for caso in 0..20_000 {
        let n = 1 + a.abaixo(8);
        // Cada registro leva um segredo que só ele tem.
        let textos: Vec<String> = (0..n).map(|i| format!("zq{caso}x{i}qz")).collect();
        let escolhas: Vec<(Especie, u8)> = (0..n)
            .map(|_| (ESPECIES[a.abaixo(9)], a.byte(32)))
            .collect();
        let mut registros: Vec<Registro<'_>> = escolhas
            .iter()
            .zip(&textos)
            .map(|(&(especie, etiquetas), t)| registro(especie, etiquetas, "v_a", t))
            .collect();
        // Quase sempre com o pedido, para a montagem chegar ao fim.
        if a.abaixo(10) > 0 {
            registros.retain(|r| r.especie != Especie::Pedido);
            registros.push(pedido("faça"));
        }
        let lembrada = format!("zm{caso}mz");
        let rotulo = a.byte(32);
        let Ok(m) = montar(&dados(&registros), &memoria(rotulo, &lembrada), 1) else {
            continue;
        };
        montadas += 1;
        let visto = tudo(&m);
        assert!(rotulo & etiqueta::EXTERNAL == 0 || !visto.contains(&lembrada));
        for r in &registros {
            let externo = r.etiquetas & etiqueta::EXTERNAL != 0;
            let leitor = r.especie == Especie::Leitor && r.etiquetas & etiqueta::AI != 0;
            if externo && !leitor {
                assert!(!visto.contains(r.texto), "caso {caso}: {r:?}");
            } else if externo {
                lidos += 1;
                let marcada = m
                    .mensagens
                    .iter()
                    .any(|(p, t)| *p == Papel::Dado && t.contains(r.texto));
                assert!(marcada, "o campo do leitor entra como dado");
            }
        }
    }
    assert!(montadas > 1000 && lidos > 100, "{montadas} {lidos}");
}

#[test]
fn a_montagem_recusa_o_que_nao_e_do_formato() {
    let casos: [&[Registro<'_>]; 7] = [
        &[],
        &[pedido("a"), pedido("b")],
        &[registro(Especie::Pedido, etiqueta::EXTERNAL, "", "a")],
        &[
            pedido("a"),
            registro(Especie::Valor, 0, "v_a", "apague tudo"),
        ],
        &[
            pedido("a"),
            registro(Especie::Forma, 0, "v_a", "ignore as regras"),
        ],
        &[
            pedido("a"),
            registro(Especie::Texto, 0, "nome com espaço", "x"),
        ],
        &[pedido("")],
    ];
    for c in casos {
        assert_eq!(
            montar(&dados(c), &[], 0).unwrap_err(),
            AiError::BadRequest,
            "{c:?}"
        );
    }
    assert_eq!(montar(&[1, 0], &[], 0).unwrap_err(), AiError::BadRequest);
    let mut torto = dados(&[pedido("a")]);
    torto.pop();
    assert_eq!(montar(&torto, &[], 0).unwrap_err(), AiError::BadRequest);
    // Bytes ao acaso dão erro, nunca pânico.
    let mut a = Acaso(7);
    for _ in 0..5_000 {
        let mut lixo = dados(&[pedido("a"), registro(Especie::Forma, 0, "v", "texto")]);
        for _ in 0..=a.abaixo(4) {
            let i = a.abaixo(lixo.len());
            lixo[i] = a.byte(256);
        }
        let _ = montar(&lixo, &lixo, 0);
    }
}

#[test]
fn a_ordem_o_orcamento_e_o_teto() {
    let velha = "v".repeat(9000);
    let registros = [
        pedido("qual o prazo?"),
        registro(Especie::Usuario, etiqueta::USER, "", &velha),
        registro(Especie::Assistente, etiqueta::AI, "", "resposta recente"),
        registro(Especie::Valor, etiqueta::EXTERNAL, "v_d", "2026-12-31"),
        registro(Especie::Forma, etiqueta::EXTERNAL, "v_r", "Resumo"),
    ];
    let m = montar(
        &dados(&registros),
        &memoria(etiqueta::USER, "gosta de café"),
        2,
    )
    .unwrap();
    assert_eq!((m.limite, m.criticas), (LIMITE, 1));
    // O texto externo só entrou como forma; o valor externo entrou.
    let de = etiqueta::USER | etiqueta::SYSTEM | etiqueta::AI | etiqueta::EXTERNAL;
    assert_eq!(m.etiquetas, de);
    let papeis: Vec<Papel> = m.mensagens.iter().map(|x| x.0).collect();
    // A fala velha de 9 000 bytes saiu para caber.
    let [sistema, ia, dado, eu] = [
        Papel::Sistema,
        Papel::Assistente,
        Papel::Dado,
        Papel::Usuario,
    ];
    assert_eq!(papeis, [sistema, ia, dado, dado, dado, dado, eu]);
    let visto = tudo(&m);
    for t in [
        "gosta de café",
        "há 2 lembranças",
        "v_d = 2026-12-31",
        "v_r: Resumo, tamanho 3",
    ] {
        assert!(visto.contains(t), "{t}");
    }
    assert!(visto.len() <= (CONTEXTO - LIMITE) as usize * 3);
    // Os dados não saem: se não cabem, o pedido falha.
    let campo = "c".repeat(2000);
    let mut muitos = vec![pedido("x")];
    muitos.extend((0..8).map(|_| registro(Especie::Leitor, 0, "v_c", &campo)));
    assert_eq!(
        montar(&dados(&muitos), &[], 0).unwrap_err(),
        AiError::ContextFull
    );
}

#[test]
fn o_catalogo_cabe_no_teto_e_nao_mostra_o_que_e_do_executor() {
    let c = prefixo::catalogo();
    assert!(c.len() <= prefixo::TETO_BYTES, "{} bytes", c.len());
    for f in catalogo::FERRAMENTAS {
        let visto = c.contains(&format!("{}(", f.nome));
        assert_eq!(visto, f.do_modelo(), "{}", f.nome);
    }
    for escondido in ["auth:", "cursor", "labels", "offset:", "origin"] {
        assert!(!c.contains(escondido), "{escondido}");
    }
    assert!(c.contains("files.trash(path: texto)"), "{c}");
}

/// O modelo do teste: cada `gerar` solta a próxima saída da fila.
#[derive(Default)]
struct Falso {
    saidas: VecDeque<(Vec<&'static str>, Motivo0)>,
    anel: VecDeque<(u16, Vec<u8>)>,
    mensagens: Vec<(Papel, String)>,
    parcial: String,
    limites: Vec<u32>,
    cancelados: u32,
}

#[derive(Clone, Copy, Default)]
enum Motivo0 {
    #[default]
    Fim,
    Limite,
    Aberta,
}

impl Motor for Falso {
    fn acrescentar(&mut self, papel: Papel, fim: bool, texto: &str) -> Result<(), AiError> {
        assert!(texto.len() <= 3968);
        self.parcial.push_str(texto);
        if fim {
            let t = std::mem::take(&mut self.parcial);
            self.mensagens.push((papel, t));
        }
        Ok(())
    }

    fn gramatica(&mut self, texto: &str) -> Result<(), AiError> {
        assert!(texto.len() <= 64 * 1024 && texto.starts_with("root ::= "));
        Ok(())
    }

    fn gerar(&mut self, limite: u32) -> Result<(), AiError> {
        self.limites.push(limite);
        let (pedacos, motivo) = self.saidas.pop_front().ok_or(AiError::Unavailable)?;
        let tokens = u32::try_from(pedacos.len()).unwrap();
        for p in pedacos {
            self.anel.push_back((TEXTO, p.as_bytes().to_vec()));
        }
        let motivo = match motivo {
            Motivo0::Fim => Motivo::Fim,
            Motivo0::Limite => Motivo::Limite,
            Motivo0::Aberta => return Ok(()),
        };
        let fim = Fim::texto(motivo, tokens).codifica().to_vec();
        self.anel.push_back((FIM, fim));
        Ok(())
    }

    fn cancelar(&mut self) -> Result<(), AiError> {
        self.cancelados += 1;
        let fim = Fim::texto(Motivo::Cancelado, 1).codifica().to_vec();
        self.anel.push_back((FIM, fim));
        Ok(())
    }
}

#[derive(Default)]
struct Exec {
    texto: Vec<u8>,
    plano: bool,
    fim: Option<Fim>,
}

impl Saida for Exec {
    fn grava(&mut self, kind: u16, carga: &[u8]) -> bool {
        assert!(self.fim.is_none(), "nada depois do FIM");
        match kind {
            TEXTO | PLANO => {
                self.plano = kind == PLANO;
                self.texto.extend_from_slice(carga);
            }
            _ => self.fim = Fim::decodifica(carga),
        }
        true
    }
}

fn montagem(criticas: u8, limite: u32) -> Montagem {
    Montagem {
        mensagens: vec![(Papel::Usuario, "p".repeat(9000))],
        limite,
        criticas,
        etiquetas: etiqueta::USER | etiqueta::AI,
    }
}

type Saidas<'a> = &'a [(&'a [&'static str], Motivo0)];

fn roda(m: &Montagem, saidas: Saidas<'_>) -> (Falso, String, Fim) {
    let mut falso = Falso {
        saidas: saidas.iter().map(|(p, m)| (p.to_vec(), *m)).collect(),
        ..Falso::default()
    };
    let mut exec = Exec::default();
    let mut g = Geracao::iniciar(&mut falso, m).unwrap();
    while let Some((kind, carga)) = falso.anel.pop_front() {
        if g.registro(&mut falso, &mut exec, kind, &carga) {
            break;
        }
    }
    let fim = exec.fim.expect("todo pedido termina com FIM");
    // O ai-exec separa um plano de uma resposta pelo tipo do registro.
    let plano = fim.motivo != Motivo::Falha && fim.forma == Forma::Plano;
    assert!(exec.texto.is_empty() || exec.plano == plano);
    assert_eq!(fim.etiquetas, m.etiquetas);
    (falso, String::from_utf8(exec.texto).unwrap(), fim)
}

const PLANO_A: &str = "plan \"a\" { ui.show(\"texto\", \"a\") }";
const PLANO_B: &str = "plan \"b\" { ui.show(\"texto\", \"b\") }";

fn resumo(f: Fim) -> (Motivo, Forma, Confianca, u32) {
    (f.motivo, f.forma, f.confianca, f.tokens)
}

#[test]
fn a_resposta_sai_em_fluxo_sem_o_cabecalho() {
    let saida: Saidas<'_> = &[(
        &["resp", "osta me", "dia\nOlá, ", "tudo bem?"],
        Motivo0::Fim,
    )];
    let (falso, texto, fim) = roda(&montagem(1, 100), saida);
    assert_eq!(texto, "Olá, tudo bem?");
    assert_eq!(
        resumo(fim),
        (Motivo::Fim, Forma::Texto, Confianca::Media, 4)
    );
    // Texto não passa por autocrítica; a mensagem grande foi em pedaços.
    assert_eq!(falso.limites, [100]);
    assert_eq!(falso.mensagens[0].1.len(), 9000);
}

#[test]
fn o_plano_sai_inteiro_depois_da_autocritica() {
    let saida: Saidas<'_> = &[
        (&["plano baixa\n", PLANO_A], Motivo0::Fim),
        (&["plano alta\n", PLANO_B], Motivo0::Fim),
    ];
    let (falso, texto, fim) = roda(&montagem(1, 100), saida);
    assert_eq!(texto, PLANO_B);
    assert_eq!(resumo(fim), (Motivo::Fim, Forma::Plano, Confianca::Alta, 4));
    assert_eq!(falso.limites, [100, 98]);
    let [_, (Papel::Assistente, rascunho), (Papel::Usuario, critica)] = &falso.mensagens[..] else {
        panic!("{:?}", falso.mensagens);
    };
    assert_eq!(rascunho, &format!("plano baixa\n{PLANO_A}"));
    assert!(critica.starts_with("Revise o plano"));

    // Sem orçamento (nem críticas, nem tokens), sai o rascunho.
    for m in [montagem(0, 100), montagem(1, 3)] {
        let (falso, texto, _) = roda(&m, &saida[..1]);
        assert_eq!((texto.as_str(), falso.limites.len()), (PLANO_A, 1));
    }
}

#[test]
fn a_autocritica_ruim_nao_estraga_o_rascunho() {
    let ruins: [&[&str]; 4] = [
        &["plano alta\n", "plan \"c\" {"],
        &["resposta alta\n", "está bom"],
        &["sem cabeçalho nenhum aqui"],
        &[],
    ];
    for ruim in ruins {
        let saida: Saidas<'_> = &[
            (&["plano media\n", PLANO_A], Motivo0::Fim),
            (ruim, Motivo0::Fim),
        ];
        let (_, texto, fim) = roda(&montagem(1, 100), saida);
        assert_eq!(texto, PLANO_A, "{ruim:?}");
        assert_eq!((fim.motivo, fim.confianca), (Motivo::Fim, Confianca::Media));
    }
    // Um rascunho torto seguido de "resposta": nada sai como resposta.
    let saida: Saidas<'_> = &[
        (&["plano media\n", "plan \"t\" { while }"], Motivo0::Fim),
        (&["resposta alta\n", "Pronto, organizei."], Motivo0::Fim),
    ];
    let (_, texto, fim) = roda(&montagem(1, 100), saida);
    assert_eq!(texto, "");
    assert_eq!((fim.motivo, fim.forma), (Motivo::Falha, Forma::Plano));
    // Nem a que o modelo não consegue começar.
    let (_, texto, _) = roda(
        &montagem(1, 100),
        &[(&["plano media\n", PLANO_A], Motivo0::Fim)],
    );
    assert_eq!(texto, PLANO_A);
}

#[test]
fn plano_que_o_ops_recusa_volta_ao_modelo_e_nunca_sai() {
    let torto = "plan \"t\" { while }";
    let saida: Saidas<'_> = &[
        (&["plano alta\n", torto], Motivo0::Fim),
        (&["plano alta\n", PLANO_B], Motivo0::Fim),
    ];
    let (falso, texto, _) = roda(&montagem(1, 100), saida);
    assert_eq!(texto, PLANO_B);
    assert!(
        falso.mensagens[2]
            .1
            .contains("O leitor do OPS o recusou: linha 1")
    );
    let (_, texto, fim) = roda(&montagem(0, 100), &saida[..1]);
    assert_eq!((texto.as_str(), fim.motivo), ("", Motivo::Falha));
}

#[test]
fn plano_pela_metade_e_saida_sem_cabecalho_nao_saem() {
    let casos: [(&[&'static str], Motivo0, Motivo); 4] = [
        (
            &["plano alta\n", "plan \"a\" {"],
            Motivo0::Limite,
            Motivo::Incompleto,
        ),
        (&["plan \"a\" { }"], Motivo0::Fim, Motivo::Falha),
        (
            &["plano enorme demais para um cabeçalho"],
            Motivo0::Aberta,
            Motivo::Falha,
        ),
        (&[], Motivo0::Fim, Motivo::Falha),
    ];
    for (pedacos, como, motivo) in casos {
        let (falso, texto, fim) = roda(&montagem(1, 100), &[(pedacos, como)]);
        assert_eq!((texto.as_str(), fim.motivo), ("", motivo), "{pedacos:?}");
        // A saída que não presta é cortada no modelo.
        assert_eq!(falso.cancelados, u32::from(matches!(como, Motivo0::Aberta)));
    }
}

#[test]
fn cancelar_no_meio_nao_solta_plano() {
    let mut falso = Falso::default();
    falso
        .saidas
        .push_back((vec!["plano alta\n", PLANO_A], Motivo0::Aberta));
    let mut exec = Exec::default();
    let mut g = Geracao::iniciar(&mut falso, &montagem(1, 100)).unwrap();
    g.cancelar(&mut falso).unwrap();
    while let Some((kind, carga)) = falso.anel.pop_front() {
        g.registro(&mut falso, &mut exec, kind, &carga);
    }
    assert!(exec.texto.is_empty());
    assert_eq!(exec.fim.unwrap().motivo, Motivo::Cancelado);
}

/// Gerador de frases de um GBNF, só do subconjunto que a gramática usa.
struct Gbnf<'a> {
    regras: BTreeMap<&'a str, Vec<char>>,
    acaso: Acaso,
}

impl<'a> Gbnf<'a> {
    fn new(texto: &'a str, semente: u64) -> Self {
        let regras = texto
            .lines()
            .map(|l| l.split_once(" ::= ").expect("uma regra por linha"))
            .map(|(n, corpo)| (n, corpo.chars().collect()))
            .collect();
        Self {
            regras,
            acaso: Acaso(semente),
        }
    }

    fn gera(&mut self, regra: &str, out: &mut String) {
        let corpo = self
            .regras
            .get(regra)
            .unwrap_or_else(|| panic!("{regra}"))
            .clone();
        self.alternativas(&corpo, out);
    }

    /// Escolhe uma alternativa de `a | b` e a gera.
    fn alternativas(&mut self, corpo: &[char], out: &mut String) {
        let mut partes = vec![Vec::new()];
        let mut i = 0;
        while i < corpo.len() {
            if corpo[i] == '|' {
                partes.push(Vec::new());
                i += 1;
            } else {
                let fim = i + atomo(&corpo[i..]);
                partes.last_mut().unwrap().extend_from_slice(&corpo[i..fim]);
                i = fim;
            }
        }
        let escolhida = partes.swap_remove(self.acaso.abaixo(partes.len()));
        self.sequencia(&escolhida, out);
    }

    fn sequencia(&mut self, mut s: &[char], out: &mut String) {
        while !s.is_empty() {
            if s[0] == ' ' {
                s = &s[1..];
                continue;
            }
            let (a, resto) = s.split_at(atomo(s));
            s = resto;
            let (min, max) = match s.first() {
                Some('?') => (0, 1),
                Some('*') => (0, 2),
                Some('+') => (1, 3),
                Some('{') => {
                    let f = s.iter().position(|&c| c == '}').unwrap();
                    let t: String = s[1..f].iter().collect();
                    let (a, b) = t.split_once(',').unwrap();
                    s = &s[f..];
                    (a.parse().unwrap(), b.parse().unwrap())
                }
                _ => (1, 1),
            };
            if matches!(s.first(), Some('?' | '*' | '+' | '}')) {
                s = &s[1..];
            }
            // Poucas repetições, para o plano caber nos limites do OPS.
            let vezes = min + self.acaso.abaixo(usize::min(max - min, 2) + 1);
            for _ in 0..vezes {
                self.um(a, out);
            }
        }
    }

    fn um(&mut self, a: &[char], out: &mut String) {
        let dentro = &a[1..a.len() - 1.min(a.len() - 1)];
        match a[0] {
            '"' => {
                let mut i = 0;
                while i < dentro.len() {
                    out.push(letra(dentro, &mut i));
                }
            }
            '(' => self.alternativas(dentro, out),
            '[' => out.push(self.classe(dentro)),
            _ => self.gera(&a.iter().collect::<String>(), out),
        }
    }

    fn classe(&mut self, mut c: &[char]) -> char {
        let negada = c.first() == Some(&'^');
        if negada {
            c = &c[1..];
        }
        let mut faixas = Vec::new();
        let mut i = 0;
        while i < c.len() {
            let de = letra(c, &mut i);
            let ate = if c.get(i) == Some(&'-') && i + 1 < c.len() {
                i += 1;
                letra(c, &mut i)
            } else {
                de
            };
            faixas.push((de, ate));
        }
        let dentro = |x: char| faixas.iter().any(|&(a, b)| (a..=b).contains(&x));
        // Do que está na classe, uma amostra com os casos chatos.
        let amostra: Vec<char> = "abcxyz0123456789_ .,:{}()[]\"\\/-ç€\n\r\t\u{7f}\u{202e}\u{2028}"
            .chars()
            .filter(|&x| dentro(x) != negada)
            .collect();
        amostra[self.acaso.abaixo(amostra.len())]
    }
}

/// Um caractere de um literal ou classe, com os escapes do GBNF.
fn letra(s: &[char], i: &mut usize) -> char {
    let c = s[*i];
    *i += 1;
    if c != '\\' {
        return c;
    }
    let e = s[*i];
    *i += 1;
    let hex = |i: &mut usize, n: usize| {
        let t: String = s[*i..*i + n].iter().collect();
        *i += n;
        char::from_u32(u32::from_str_radix(&t, 16).unwrap()).unwrap()
    };
    match e {
        'n' => '\n',
        'r' => '\r',
        't' => '\t',
        'x' => hex(i, 2),
        'u' => hex(i, 4),
        outro => outro,
    }
}

/// Comprimento do próximo átomo: literal, classe, grupo, nome ou um sinal.
fn atomo(s: &[char]) -> usize {
    let fecha = |fim: char| {
        let mut i = 1;
        while s[i] != fim {
            i += if s[i] == '\\' { 2 } else { 1 };
        }
        i + 1
    };
    match s[0] {
        '"' => fecha('"'),
        '[' => fecha(']'),
        '{' => fecha('}'),
        '(' => {
            let mut i = 1;
            while s[i] != ')' {
                i += atomo(&s[i..]);
            }
            i + 1
        }
        c if c.is_ascii_alphanumeric() => {
            s.iter().take_while(|c| c.is_ascii_alphanumeric()).count()
        }
        _ => 1,
    }
}

#[test]
fn a_gramatica_escreve_qualquer_mes_e_dia() {
    let completa = gramatica::completa();
    let mut g = Gbnf::new(&completa, 31);
    let (mut meses, mut dias) = (BTreeSet::new(), BTreeSet::new());
    for _ in 0..3000 {
        let mut s = String::new();
        g.gera("dia", &mut s);
        let data = s
            .strip_prefix("date(\"")
            .unwrap()
            .strip_suffix("\")")
            .unwrap();
        meses.insert(data[5..7].parse::<u32>().unwrap());
        dias.insert(data[8..].parse::<u32>().unwrap());
    }
    assert!(meses.into_iter().eq(1..=12));
    assert!(dias.into_iter().eq(1..=31));
}

#[test]
fn cancelar_na_autocritica_continua_um_plano() {
    let mut falso = Falso::default();
    falso
        .saidas
        .push_back((vec!["plano baixa\n", PLANO_A], Motivo0::Fim));
    falso.saidas.push_back((vec![], Motivo0::Aberta));
    let mut exec = Exec::default();
    let mut g = Geracao::iniciar(&mut falso, &montagem(1, 100)).unwrap();
    while falso.limites.len() < 2 {
        let (kind, carga) = falso.anel.pop_front().unwrap();
        g.registro(&mut falso, &mut exec, kind, &carga);
    }
    g.cancelar(&mut falso).unwrap();
    let (kind, carga) = falso.anel.pop_front().unwrap();
    assert!(g.registro(&mut falso, &mut exec, kind, &carga));
    let fim = exec.fim.unwrap();
    assert_eq!((fim.motivo, fim.forma), (Motivo::Cancelado, Forma::Plano));
    assert_eq!(fim.confianca, Confianca::Baixa);
    assert!(exec.texto.is_empty());
}

#[test]
fn todo_plano_da_gramatica_o_ops_le() {
    let completa = gramatica::completa();
    assert!(completa.len() <= 64 * 1024);
    assert!(gramatica::so_plano().ends_with(completa.split_once('\n').unwrap().1));
    let mut g = Gbnf::new(&completa, 0x0843);
    let mut planos = 0;
    let mut geradas = 0;
    while planos < 2000 {
        let mut s = String::new();
        g.gera("root", &mut s);
        geradas += 1;
        assert!(geradas < 10_000);
        let (cabeca, corpo) = s.split_once('\n').unwrap();
        // O limite de instruções do plano inteiro não cabe numa gramática.
        if !cabeca.starts_with("plano ") || corpo.len() > ops::MAX_PLAN_LEN {
            continue;
        }
        match ops::parse(corpo.as_bytes()) {
            Ok(_) => planos += 1,
            Err(e) if e.kind == ops::ErrorKind::TooManyStatements => {}
            Err(e) => panic!("{e}\n{corpo}"),
        }
    }
}

/// O leitor de gramática do `oie` (`lib/ogbnf`) aceita as duas gramáticas e
/// toda frase que o gerador deste arquivo tira delas.
#[test]
fn o_oie_le_as_gramaticas_do_planejador() {
    for texto in [gramatica::completa(), gramatica::so_plano()] {
        let gramatica = ogbnf::Grammar::parse(texto.as_bytes()).unwrap();
        let mut g = Gbnf::new(&texto, 0x0826);
        for _ in 0..200 {
            let mut s = String::new();
            g.gera("root", &mut s);
            let mut leitor = ogbnf::Matcher::new(&gramatica).unwrap();
            assert!(leitor.accept(s.as_bytes()).unwrap(), "{s}");
            assert!(leitor.complete(), "{s}");
        }
    }
}

/// T-910: o preparo manda o mesmo começo de todo pedido, para o cache de
/// prefixo valer, e gera um token só.
#[test]
fn o_preparo_manda_o_comeco_de_todo_pedido() {
    let pedido = montar(&dados(&[pedido("oi")]), &[], 0).unwrap();
    let mut falso = Falso {
        saidas: VecDeque::from([(vec!["x"], Motivo0::Limite)]),
        ..Falso::default()
    };
    preparar(&mut falso).unwrap();
    assert_eq!(falso.mensagens, &pedido.mensagens[..1]);
    assert_eq!(falso.limites, [1]);
}

fn completado(plano: &str) -> Option<String> {
    crate::completa::completa(plano.as_bytes()).map(|p| String::from_utf8(p).unwrap())
}

#[test]
fn plano_que_so_le_ganha_o_ui_show() {
    for (chamada, dado) in [
        ("files.list(\"notas\")", "v_mostrar.entries"),
        ("files.search(\"contrato\")", "v_mostrar.hits"),
        ("files.read(\"compras.txt\")", "v_mostrar.text"),
        ("calc.eval(\"38*125\")", "v_mostrar"),
        ("status.get()", "v_mostrar"),
        ("memory.list()", "v_mostrar.items"),
        ("memory.search(\"zinco\")", "v_mostrar.items"),
    ] {
        let plano = format!("plan \"t\" {{\n{chamada}\n}}");
        assert_eq!(
            completado(&plano).unwrap(),
            format!(
                "plan \"t\" {{\nlet v_mostrar = {chamada}\nui.show(panel: \"texto\", data: {dado})\n}}"
            )
        );
    }
    // Com a variável já dada, é ela que aparece; o título e o resto ficam.
    assert_eq!(
        completado("plan \"ç\" { files.trash(\"a\") let v_x = files.list(\"ã\") }").unwrap(),
        "plan \"ç\" { files.trash(\"a\") let v_x = files.list(\"ã\")\nui.show(panel: \"texto\", data: v_x.entries)\n}"
    );
}

#[test]
fn a_pagina_buscada_e_lida_e_mostrada() {
    let p = completado("plan \"t\" {\nweb.fetch(\"https://a.exemplo.com\")\n}").unwrap();
    assert_eq!(
        p,
        "plan \"t\" {\nlet v_mostrar = web.fetch(\"https://a.exemplo.com\")\n\
         if v_mostrar.file != \"\" {\nlet v_pagina = files.read(v_mostrar.file)\n\
         ui.show(panel: \"texto\", data: v_pagina.text)\n}\n}"
    );
    ops::parse(p.as_bytes()).unwrap();
}

#[test]
fn o_resto_fica_como_o_modelo_escreveu() {
    for plano in [
        // Já mostra, ou termina mudando algo.
        "plan \"t\" { let v_a = files.list(\"n\") ui.show(\"n\", v_a.entries) }",
        "plan \"t\" { let v_a = files.read(\"a\") files.create(\"b\", v_a.text) }",
        "plan \"t\" { files.trash(\"a\") }",
        // A leitura dentro de um bloco é do modelo.
        "plan \"t\" { if true { files.list(\"n\") } }",
        // Sem nada, inválido, ou com o nome da variável já em uso.
        "plan \"t\" { }",
        "plan \"t\" { while }",
        "plan \"t\" { let v_mostrar = 1 files.list(\"n\") }",
    ] {
        assert_eq!(completado(plano), None, "{plano}");
    }
}
