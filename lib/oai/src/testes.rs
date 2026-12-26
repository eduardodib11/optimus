//! Ida e volta dos registros que o IDL não descreve.

use crate::anel::{Confianca, Fim, Forma, Motivo};
use crate::contexto::{self, Especie, Registro};
use crate::itens::{Item, Tipo, etiqueta, grava, le};

#[test]
fn fim_vai_e_volta() {
    let fim = Fim {
        motivo: Motivo::Incompleto,
        forma: Forma::Plano,
        confianca: Confianca::Media,
        etiquetas: etiqueta::USER | etiqueta::AI,
        tokens: 70_000,
    };
    assert_eq!(Fim::decodifica(&fim.codifica()), Some(fim));
    assert_eq!(Fim::decodifica(&[9, 0, 0, 0, 0, 0, 0, 0]), None);
    assert_eq!(Fim::decodifica(&[0, 0, 0, 32, 0, 0, 0, 0]), None);
    assert_eq!(Fim::decodifica(&fim.codifica()[..7]), None);
}

#[test]
fn item_vai_e_volta() {
    let item = Item {
        id: 7,
        data: -1,
        etiquetas: etiqueta::USER | etiqueta::LOCAL,
        tipo: Tipo::Perfil,
        texto: "prefere café",
    };
    let mut buf = [0xAA; 64];
    let n = grava(&item, &mut buf).unwrap();
    assert_eq!(n % 8, 0);
    assert_eq!(le(&buf), Some((item, n)));
    assert_eq!(le(&buf[..n - 1]), None);
    assert_eq!(grava(&item, &mut buf[..n - 1]), None);
    buf[17] = 3;
    assert_eq!(le(&buf), None);
}

#[test]
fn contexto_vai_e_volta() {
    let mut buf = [0xAA; 64];
    assert_eq!(contexto::grava_cabeca(1, 512, &mut buf), Some(8));
    assert_eq!(contexto::le_cabeca(&buf), Some((1, 512)));
    let r = Registro {
        especie: Especie::Forma,
        etiquetas: etiqueta::EXTERNAL,
        nome: "v_3",
        texto: "Resumo",
        tamanho: 2,
    };
    let n = contexto::grava(&r, &mut buf).unwrap();
    assert_eq!(n % 8, 0);
    assert_eq!(contexto::le(&buf), Some((r, n)));
    assert_eq!(contexto::le(&buf[..n - 1]), None);
    assert_eq!(contexto::grava(&r, &mut buf[..n - 1]), None);
    buf[0] = 10;
    assert_eq!(contexto::le(&buf), None);
}
