//! Árvore de nós e estilos.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use forge::{Color, Rect};

/// Máximo de nós numa árvore.
pub const MAX_NODES: usize = 4096;
/// Profundidade máxima.
pub const MAX_DEPTH: usize = 32;
/// Maior lado (px) que o layout produz.
pub const MAX_DIM: i32 = 1 << 15;

/// Erros do toolkit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Passou de [`MAX_NODES`].
    TooManyNodes,
    /// Passou de [`MAX_DEPTH`].
    TooDeep,
    /// Identificador que não existe (ou pai de texto).
    BadNode,
}

/// Identificador de nó (índice na árvore).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeId(pub(crate) u32);

/// Direção do eixo principal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Da esquerda para a direita.
    Row,
    /// De cima para baixo.
    Column,
}

/// Distribuição no eixo principal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Justify {
    /// No início.
    Start,
    /// Centralizado.
    Center,
    /// No fim.
    End,
    /// Sobra entre os filhos.
    SpaceBetween,
    /// Sobra em volta de cada filho (meia nas pontas).
    SpaceAround,
    /// Sobra igual entre filhos e nas pontas.
    SpaceEvenly,
}

/// Alinhamento no eixo cruzado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// No início.
    Start,
    /// Centralizado.
    Center,
    /// No fim.
    End,
    /// Preenche (só com tamanho cruzado automático).
    Stretch,
}

/// Tamanho de um eixo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dim {
    /// Pelo conteúdo.
    Auto,
    /// Pixels.
    Px(i32),
}

/// Quatro lados em px.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edges {
    /// Esquerda.
    pub l: i32,
    /// Em cima.
    pub t: i32,
    /// Direita.
    pub r: i32,
    /// Embaixo.
    pub b: i32,
}

impl Edges {
    /// Os quatro lados iguais.
    #[must_use]
    pub const fn all(v: i32) -> Self {
        Self {
            l: v,
            t: v,
            r: v,
            b: v,
        }
    }
}

/// Borda de largura `width` px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Border {
    /// Largura em px.
    pub width: i32,
    /// Cor.
    pub color: Color,
}

/// Estilo de um nó.
#[derive(Clone, Debug)]
pub struct Style {
    /// Eixo principal dos filhos.
    pub direction: Direction,
    /// Distribuição dos filhos no eixo principal.
    pub justify: Justify,
    /// Alinhamento dos filhos no eixo cruzado.
    pub align: Align,
    /// Alinhamento deste nó, se diferente do do pai.
    pub align_self: Option<Align>,
    /// Largura.
    pub width: Dim,
    /// Altura.
    pub height: Dim,
    /// Base no eixo principal do pai (sobrepõe largura/altura).
    pub basis: Dim,
    /// Fator de crescimento.
    pub grow: u32,
    /// Fator de encolhimento.
    pub shrink: u32,
    /// Margem.
    pub margin: Edges,
    /// Enchimento.
    pub padding: Edges,
    /// Espaço entre filhos.
    pub gap: i32,
    /// Fundo.
    pub background: Option<Color>,
    /// Raio dos cantos (0 = reto).
    pub radius: i32,
    /// Borda.
    pub border: Option<Border>,
    /// Recorta os filhos ao conteúdo.
    pub clip: bool,
    /// Opacidade própria, 0 a 255 (multiplica o alfa das cores).
    pub opacity: u8,
    /// Deslocamento só de desenho (não muda o layout).
    pub offset: (i32, i32),
    /// Oculto: ocupa lugar mas não é desenhado.
    pub hidden: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            direction: Direction::Row,
            justify: Justify::Start,
            align: Align::Stretch,
            align_self: None,
            width: Dim::Auto,
            height: Dim::Auto,
            basis: Dim::Auto,
            grow: 0,
            shrink: 1,
            margin: Edges::default(),
            padding: Edges::default(),
            gap: 0,
            background: None,
            radius: 0,
            border: None,
            clip: false,
            opacity: 255,
            offset: (0, 0),
            hidden: false,
        }
    }
}

/// O que o nó é.
#[derive(Clone, Debug)]
pub enum Kind {
    /// Contêiner.
    Box,
    /// Uma linha de texto (`size` em px por em).
    Text {
        /// Texto.
        text: String,
        /// Tamanho em px.
        size: i32,
        /// Cor.
        color: Color,
    },
    /// Imagem `ARGB8888` opaca, `width` × `height`, ajustada ao retângulo do
    /// nó.
    Image {
        /// Pixels, linha a linha.
        pixels: Arc<[u32]>,
        /// Largura em pixels.
        width: u16,
        /// Altura em pixels.
        height: u16,
    },
    /// Gráfico de barras num nó só, por mais barras que sejam (cada nó a
    /// mais custa memória e conta para [`MAX_NODES`]). As barras se apoiam
    /// na base do retângulo, da esquerda para a direita, e encolhem juntas
    /// se não couberem na largura.
    Bars {
        /// Altura de cada barra em px.
        heights: Vec<i32>,
        /// Largura de cada barra em px.
        width: i32,
        /// Vão entre barras em px.
        gap: i32,
        /// Cor.
        color: Color,
    },
    /// Gráfico de linha ou de área que ocupa o retângulo do nó; o tamanho
    /// vem do estilo (não há conteúdo a medir).
    Plot {
        /// Alturas em milésimos do retângulo, de baixo para cima, igualmente
        /// espaçadas; acima de 1000 é cortado. Um ponto só vira reta.
        points: Vec<u16>,
        /// Altura (milésimos) onde a área termina.
        base: u16,
        /// Preenche entre a linha e `base`.
        area: bool,
        /// Espessura da linha em px.
        stroke: i32,
        /// Cor.
        color: Color,
    },
}

pub(crate) struct Node {
    pub kind: Kind,
    pub style: Style,
    pub children: Vec<NodeId>,
    pub rect: Rect,
    pub depth: usize,
}

/// Árvore de nós. O nó 0 é a raiz.
pub struct Tree {
    pub(crate) nodes: Vec<Node>,
}

impl Tree {
    /// Árvore com uma raiz [`Kind::Box`] de estilo `root`.
    #[must_use]
    pub fn new(root: Style) -> Self {
        Self {
            nodes: alloc::vec![Node {
                kind: Kind::Box,
                style: root,
                children: Vec::new(),
                rect: Rect::new(0, 0, 0, 0),
                depth: 0,
            }],
        }
    }

    /// A raiz.
    #[must_use]
    pub const fn root(&self) -> NodeId {
        NodeId(0)
    }

    /// Número de nós.
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Sempre falso: a raiz existe.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        false
    }

    /// Acrescenta um filho ao fim de `parent`.
    ///
    /// # Errors
    /// [`Error`] se o pai não existe ou é folha (texto, imagem ou gráfico),
    /// ou se passa dos limites.
    pub fn add(&mut self, parent: NodeId, kind: Kind, style: Style) -> Result<NodeId, Error> {
        let p = self.nodes.get(parent.0 as usize).ok_or(Error::BadNode)?;
        if !matches!(p.kind, Kind::Box) {
            return Err(Error::BadNode);
        }
        if self.nodes.len() >= MAX_NODES {
            return Err(Error::TooManyNodes);
        }
        let depth = p.depth + 1;
        if depth >= MAX_DEPTH {
            return Err(Error::TooDeep);
        }
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Node {
            kind,
            style,
            children: Vec::new(),
            rect: Rect::new(0, 0, 0, 0),
            depth,
        });
        self.nodes[parent.0 as usize].children.push(id);
        Ok(id)
    }

    /// Estilo de um nó.
    #[must_use]
    pub fn style(&self, id: NodeId) -> Option<&Style> {
        self.nodes.get(id.0 as usize).map(|n| &n.style)
    }

    /// Estilo mutável de um nó.
    pub fn style_mut(&mut self, id: NodeId) -> Option<&mut Style> {
        self.nodes.get_mut(id.0 as usize).map(|n| &mut n.style)
    }

    /// Retângulo calculado pelo último [`crate::layout`] (coordenadas da
    /// raiz).
    #[must_use]
    pub fn rect(&self, id: NodeId) -> Option<Rect> {
        self.nodes.get(id.0 as usize).map(|n| n.rect)
    }

    /// Filhos de um nó.
    #[must_use]
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        self.nodes.get(id.0 as usize).map_or(&[], |n| &n.children)
    }
}
