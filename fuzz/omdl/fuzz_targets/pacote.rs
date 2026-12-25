//! Cabeçalho, manifesto e assinaturas de um `.omdl` hostil (T-820).

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|dados: &[u8]| {
    // O tamanho do arquivo vem da entrada: um pacote válido passa de 2 MiB.
    if let Some((tamanho, resto)) = dados.split_first_chunk::<8>()
        && let Some(cab) = resto.first_chunk::<{ omdl::HEADER_LEN }>()
    {
        let _ = omdl::Header::parse(cab, u64::from_le_bytes(*tamanho));
    }
    let _ = omdl::Manifest::parse(dados);
    // Os primeiros dois bytes dividem o resto em manifesto e assinaturas.
    if let Some((n, resto)) = dados.split_first_chunk::<2>() {
        let n = usize::from(u16::from_le_bytes(*n)).min(resto.len());
        let (manifesto, assinaturas) = resto.split_at(n);
        let _ = omdl::verify(
            manifesto,
            assinaturas,
            &[omdl::TEST_PUBLIC_KEY],
            omdl::Policy::Development,
        );
    }
});
