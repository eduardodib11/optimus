//! Os nomes de arquivo que a IA mudou (ADR 0100, item 3). A autorização de um
//! passo R3 prende o caminho, e não o arquivo: com um `files.move`, que não
//! pergunta nada, a IA poria outro arquivo no nome que o usuário vai
//! confirmar, ou que já confirmou.

/// Caminhos que a lista guarda.
pub const MAX_MOVED: usize = 64;
/// Bytes guardados de cada caminho. O mais comprido é comparado só por eles.
const KEPT: usize = 118;
/// A lixeira do `optfs` (`optfs::TRASH`). O que entra nela pode dar outro nome
/// ao que já estava lá: vale por todos os nomes dela.
pub const TRASH: &str = ".lixeira";
/// O aviso na Faixa.
pub const WARNING: &str = "a IA deu este nome há pouco";

/// Um caminho, ou o começo dele.
#[derive(Clone, Copy)]
pub struct Path {
    bytes: [u8; KEPT],
    len: u16,
}

impl Path {
    pub fn new(text: &str) -> Self {
        let mut bytes = [0; KEPT];
        for (to, from) in bytes.iter_mut().zip(text.bytes()) {
            *to = from;
        }
        let len = u16::try_from(text.len()).unwrap_or(u16::MAX);
        Self { bytes, len }
    }

    /// O mesmo caminho, ou um dentro do outro. Na dúvida, sim.
    fn touches(&self, other: &Self) -> bool {
        let (short, long) = if self.len <= other.len {
            (self, other)
        } else {
            (other, self)
        };
        let len = usize::from(short.len);
        let known = len.min(KEPT);
        short.bytes[..known] == long.bytes[..known]
            && (len == 0
                || short.len == long.len
                || long.bytes.get(len).is_none_or(|next| *next == b'/'))
    }
}

/// Os últimos caminhos mudados, em círculo a partir de `next`.
pub struct Names {
    moved: [Option<(u64, Path)>; MAX_MOVED],
    next: usize,
    /// O instante do mais novo que já saiu da lista.
    lost: Option<u64>,
    /// O último `files.undo`: a pasta inteira passou a ser outra.
    reverted: Option<u64>,
}

impl Names {
    pub const fn new() -> Self {
        Self {
            moved: [None; MAX_MOVED],
            next: 0,
            lost: None,
            reverted: None,
        }
    }

    /// A IA mudou o que `path` quer dizer em `now`.
    pub fn changed(&mut self, now: u64, path: Path) {
        if let Some((at, _)) = self.moved[self.next].replace((now, path)) {
            self.lost = Some(at);
        }
        self.next = (self.next + 1) % MAX_MOVED;
    }

    /// A pasta inteira voltou ao que era, em `now`.
    pub const fn reverted(&mut self, now: u64) {
        self.reverted = Some(now);
    }

    /// `path`, perguntado em `asked`, ainda é o que o usuário leu?
    pub fn stands(&self, asked: u64, path: &Path) -> bool {
        self.reverted.is_none_or(|at| at < asked) && !self.since(asked, path)
    }

    /// A IA mudou `path` de `since` em diante? Se a lista já perdeu algo desse
    /// tempo, a resposta é sim.
    pub fn since(&self, since: u64, path: &Path) -> bool {
        self.lost.is_some_and(|at| at >= since)
            || self
                .moved
                .iter()
                .flatten()
                .any(|(at, moved)| *at >= since && moved.touches(path))
    }
}
