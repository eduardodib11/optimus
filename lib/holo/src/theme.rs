//! Tema em arquivo (ADR 0041, itens 5 e 8): a paleta e as poucas métricas da
//! interface ficam em `data/themes/*.tema`, para criar variantes sem mudar o
//! código. O alto contraste é um desses arquivos.
//!
//! Formato: uma linha `chave = valor` por campo; linhas vazias e as que
//! começam com `#` são ignoradas. Cores são `#rrggbb` ou `#rrggbbaa`;
//! `borda`, `raio` e `profundidade` são px lógicos (antes da escala); `vidro`
//! é a opacidade da face dos cartões, em %. Todas as chaves são obrigatórias,
//! sem repetição nem chave desconhecida.
//!
//! `cobre` e `aco` são o tom de base dos metais, legível como texto; `-claro`
//! e `-escuro` são o brilho e a sombra da moldura (ADR 0091, item 11).

use forge::Color;

/// Maior arquivo de tema aceito, em bytes.
pub const MAX_THEME_LEN: usize = 4096;
/// Maior valor de métrica em px lógicos (`borda`, `raio`, `profundidade`).
pub const MAX_METRIC: i32 = 64;

/// Métricas do arquivo, na ordem de [`Theme::build`], com o maior valor de
/// cada uma.
const METRIC_KEYS: [(&str, i32); 4] = [
    ("borda", MAX_METRIC),
    ("raio", MAX_METRIC),
    ("vidro", 100),
    ("profundidade", MAX_METRIC),
];

/// Por que o arquivo de tema foi recusado. `line` começa em 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeError {
    /// Passa de [`MAX_THEME_LEN`].
    TooLong,
    /// Linha sem `=`.
    Syntax {
        /// Linha.
        line: usize,
    },
    /// Chave que não existe.
    UnknownKey {
        /// Linha.
        line: usize,
    },
    /// Chave repetida.
    DuplicateKey {
        /// Linha.
        line: usize,
    },
    /// Cor ou número inválido.
    BadValue {
        /// Linha.
        line: usize,
    },
    /// Falta a chave.
    MissingKey(&'static str),
}

macro_rules! theme {
    ($($(#[$doc:meta])* $field:ident = $key:literal),+ $(,)?) => {
        /// Cores e métricas de um tema.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct Theme {
            $($(#[$doc])* pub $field: Color,)+
            /// Largura de borda (chave `borda`).
            pub border_width: i32,
            /// Raio dos cantos (chave `raio`).
            pub radius: i32,
            /// Opacidade da face dos cartões, de 0 a 100 % (chave `vidro`).
            pub glass: i32,
            /// Deslocamento de cada um dos três degraus sob os cartões e o
            /// núcleo; 0 desliga os degraus (chave `profundidade`).
            pub depth: i32,
        }

        const COLOR_KEYS: &[&str] = &[$($key),+];

        impl Theme {
            fn build(c: [Color; COLOR_KEYS.len()], m: [i32; METRIC_KEYS.len()]) -> Self {
                let [$($field),+] = c;
                let [border_width, radius, glass, depth] = m;
                Self { $($field,)+ border_width, radius, glass, depth }
            }
        }
    };
}

theme! {
    /// Fundo da tela (`fundo`).
    background = "fundo",
    /// Fundo de painéis (`painel`).
    surface = "painel",
    /// Texto principal (`texto`).
    text = "texto",
    /// Texto secundário (`texto-fraco`).
    text_dim = "texto-fraco",
    /// Destaque principal (`destaque`).
    accent = "destaque",
    /// Destaque secundário (`destaque-2`).
    accent_2 = "destaque-2",
    /// Bordas e divisórias (`borda-cor`).
    border = "borda-cor",
    /// Estado bom (`ok`).
    ok = "ok",
    /// Alerta e erro (`alerta`).
    alert = "alerta",
    /// Cobre: moldura do núcleo e títulos (`cobre`).
    copper = "cobre",
    /// Brilho do cobre (`cobre-claro`).
    copper_light = "cobre-claro",
    /// Sombra do cobre (`cobre-escuro`).
    copper_dark = "cobre-escuro",
    /// Aço: aros e marcas (`aco`).
    steel = "aco",
    /// Brilho do aço (`aco-claro`).
    steel_light = "aco-claro",
    /// Sombra do aço (`aco-escuro`).
    steel_dark = "aco-escuro",
}

fn color(v: &str) -> Option<Color> {
    let h = v.strip_prefix('#')?;
    if !matches!(h.len(), 6 | 8) || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    let a = if h.len() == 8 { byte(6)? } else { 255 };
    Some(Color::rgba(byte(0)?, byte(2)?, byte(4)?, a))
}

fn metric(v: &str, max: i32) -> Option<i32> {
    v.parse().ok().filter(|n| (0..=max).contains(n))
}

impl Theme {
    /// Sem vidro e sem degraus: o tema pede desenho chapado, então também não
    /// há gradiente (alto contraste, ADR 0091, item 11).
    #[must_use]
    pub fn is_flat(&self) -> bool {
        self.glass == 100 && self.depth == 0
    }

    /// Lê um arquivo de tema.
    ///
    /// # Errors
    /// [`ThemeError`] no primeiro problema encontrado.
    pub fn parse(src: &str) -> Result<Self, ThemeError> {
        if src.len() > MAX_THEME_LEN {
            return Err(ThemeError::TooLong);
        }
        let mut colors: [Option<Color>; COLOR_KEYS.len()] = [None; COLOR_KEYS.len()];
        let mut metrics = [None; METRIC_KEYS.len()];
        for (i, text) in src.lines().enumerate() {
            let line = i + 1;
            let text = text.trim();
            if text.is_empty() || text.starts_with('#') {
                continue;
            }
            let (key, value) = text.split_once('=').ok_or(ThemeError::Syntax { line })?;
            let (key, value) = (key.trim(), value.trim());
            let bad = ThemeError::BadValue { line };
            let repeated = if let Some(k) = METRIC_KEYS.iter().position(|m| m.0 == key) {
                let v = metric(value, METRIC_KEYS[k].1).ok_or(bad)?;
                metrics[k].replace(v).is_some()
            } else {
                let k = COLOR_KEYS.iter().position(|&k| k == key);
                let k = k.ok_or(ThemeError::UnknownKey { line })?;
                colors[k].replace(color(value).ok_or(bad)?).is_some()
            };
            if repeated {
                return Err(ThemeError::DuplicateKey { line });
            }
        }
        let mut out = [Color::rgb(0, 0, 0); COLOR_KEYS.len()];
        for ((o, c), key) in out.iter_mut().zip(colors).zip(COLOR_KEYS) {
            *o = c.ok_or(ThemeError::MissingKey(key))?;
        }
        let mut m = [0; METRIC_KEYS.len()];
        for ((o, v), (key, _)) in m.iter_mut().zip(metrics).zip(METRIC_KEYS) {
            *o = v.ok_or(ThemeError::MissingKey(key))?;
        }
        Ok(Self::build(out, m))
    }
}
