//! SHA-1 (FIPS 180-4), **só para o nome embaralhado do NSEC3** (RFC 5155,
//! que não define outro). Não serve para assinatura nem para integridade e
//! fica privado neste módulo por isso.

pub(super) fn hash(parts: [&[u8]; 2]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let len: usize = parts.iter().map(|p| p.len()).sum();
    // Dados, 0x80, zeros e o tamanho em bits no fim do último bloco.
    let total = (len + 9).div_ceil(64) * 64;
    let bits = (len as u64 * 8).to_be_bytes();
    let mut bytes = parts
        .iter()
        .flat_map(|p| p.iter().copied())
        .chain(core::iter::once(0x80))
        .chain(core::iter::repeat_n(0, total - 9 - len))
        .chain(bits);
    for _ in 0..total / 64 {
        let mut w = [0u32; 80];
        for word in w.iter_mut().take(16) {
            for _ in 0..4 {
                *word = (*word << 8) | u32::from(bytes.next().unwrap_or(0));
            }
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..20 => ((b & c) | (!b & d), 0x5A82_7999),
                20..40 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..60 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (o, x) in out.chunks_exact_mut(4).zip(h) {
        o.copy_from_slice(&x.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use core::fmt::Write as _;

    #[test]
    fn vetores_da_fips() {
        let hex = |d: [u8; 20]| {
            d.iter().fold(alloc::string::String::new(), |mut s, b| {
                let _ = write!(s, "{b:02x}");
                s
            })
        };
        assert_eq!(
            hex(super::hash([b"a", b"bc"])),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex(super::hash([b"", b""])),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            hex(super::hash([
                b"abcdbcdecdefdefgefghfghighijhi",
                b"jkijkljklmklmnlmnomnopnopq"
            ])),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
    }
}
