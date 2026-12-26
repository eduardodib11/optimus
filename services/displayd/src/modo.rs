//! A escolha do modo de vídeo (ADR 0091, item 12; T-872): o driver oferece os
//! tamanhos que cabem na tela, do maior ao menor, e o `displayd` corta pelo
//! perfil.

use gpu_hal::Mode;

/// Área máxima no perfil Lite: 1280x720, porque 1920x1080 não cabe no
/// orçamento de memória dele.
const LITE: u32 = 1280 * 720;

/// O primeiro modo de `modes` (do maior ao menor) que a máquina aguenta. O
/// sistema ainda não detecta perfis: um só núcleo é o Lite (SDD 3). Sem modo
/// que caiba, o menor; `None` sem modo nenhum.
#[must_use]
pub fn choose(modes: &[Mode], cpus: u64) -> Option<Mode> {
    let fits = |m: &Mode| cpus > 1 || u32::from(m.width) * u32::from(m.height) <= LITE;
    modes.iter().copied().find(fits).or(modes.last().copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modes(sizes: &[(u16, u16)]) -> alloc::vec::Vec<Mode> {
        (0..)
            .zip(sizes)
            .map(|(id, &(width, height))| Mode { id, width, height })
            .collect()
    }

    fn size(m: Option<Mode>) -> Option<(u16, u16)> {
        m.map(|m| (m.width, m.height))
    }

    #[test]
    fn varios_nucleos_usam_o_maior() {
        let m = modes(&gpu_hal::SIZES);
        assert_eq!(size(choose(&m, 2)), Some((1920, 1080)));
        assert_eq!(size(choose(&m, 16)), Some((1920, 1080)));
    }

    #[test]
    fn um_nucleo_para_em_720p() {
        let m = modes(&gpu_hal::SIZES);
        assert_eq!(size(choose(&m, 1)), Some((1280, 720)));
        assert_eq!(size(choose(&m[2..], 1)), Some((640, 480)));
    }

    #[test]
    fn sem_modo_que_caiba_vale_o_menor() {
        let m = modes(&[(3840, 2160), (1920, 1080)]);
        assert_eq!(size(choose(&m, 1)), Some((1920, 1080)));
        assert_eq!(choose(&[], 4), None);
    }
}
