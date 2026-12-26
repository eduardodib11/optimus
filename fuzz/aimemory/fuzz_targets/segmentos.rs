#![no_main]

//! Segmentos arbitrários no disco: abrir, buscar, gravar e esquecer não podem
//! entrar em pânico, e o que o planejador lembra nunca é externo.

use std::collections::BTreeMap;

use ai_memory::{Disco, Falha, Memoria};
use libfuzzer_sys::fuzz_target;

struct Arquivos(BTreeMap<u32, Vec<u8>>);

impl Disco for Arquivos {
    fn segmentos(&mut self) -> Result<Vec<u32>, Falha> {
        Ok(self.0.keys().copied().collect())
    }
    fn le(&mut self, n: u32) -> Result<Vec<u8>, Falha> {
        self.0.get(&n).cloned().ok_or(Falha::Io)
    }
    fn cria(&mut self, n: u32, dados: &[u8]) -> Result<(), Falha> {
        self.0.insert(n, dados.to_vec());
        Ok(())
    }
    fn acrescenta(&mut self, n: u32, em: usize, dados: &[u8]) -> Result<(), Falha> {
        let a = self.0.get_mut(&n).ok_or(Falha::Io)?;
        a.resize(em, 0);
        a.extend_from_slice(dados);
        Ok(())
    }
    fn apaga(&mut self, n: u32) -> Result<(), Falha> {
        self.0.remove(&n).map(drop).ok_or(Falha::Io)
    }
    fn le_config(&mut self) -> Result<Vec<u8>, Falha> {
        Ok(Vec::new())
    }
    fn grava_config(&mut self, _: &[u8]) -> Result<(), Falha> {
        Ok(())
    }
    fn descarta_snapshots(&mut self) -> Result<(), Falha> {
        Ok(())
    }
}

fuzz_target!(|dados: &[u8]| {
    // Um byte `0xFE` separa um arquivo do outro.
    let arquivos = dados.split(|b| *b == 0xFE).take(4);
    let disco = Arquivos((1..).zip(arquivos.map(<[u8]>::to_vec)).collect());
    let Ok(mut m) = Memoria::abre(disco, 1 << 60) else {
        return;
    };
    let _ = m.registra(1, "galpao", 1 << 60);
    let (itens, _) = m.lembra("galpao telha", 8);
    assert!(itens.iter().all(|i| i.etiquetas & 8 == 0));
    if let Some(id) = m.lista().first().map(|i| i.id) {
        m.esquece(id).expect("o item listado existe");
        assert!(m.lista().iter().all(|i| i.id != id));
    }
});
