//! Animações por tempo, com redução de movimento.

use crate::tree::{NodeId, Tree};
use alloc::vec::Vec;

/// Curva de tempo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Easing {
    /// Velocidade constante.
    Linear,
    /// Começa devagar.
    EaseIn,
    /// Termina devagar.
    EaseOut,
    /// Devagar nas duas pontas.
    EaseInOut,
}

const UNIT: i64 = 1 << 16;

impl Easing {
    /// Progresso suavizado: `t` e o resultado em 16.16 (0 a 65536).
    #[must_use]
    pub fn apply(self, t: i64) -> i64 {
        let t = t.clamp(0, UNIT);
        let sq = |v: i64| v * v / UNIT;
        match self {
            Self::Linear => t,
            Self::EaseIn => sq(t),
            Self::EaseOut => UNIT - sq(UNIT - t),
            Self::EaseInOut => {
                if t < UNIT / 2 {
                    2 * sq(t)
                } else {
                    UNIT - 2 * sq(UNIT - t)
                }
            }
        }
    }
}

/// Propriedade animada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prop {
    /// Deslocamento horizontal de desenho (px).
    OffsetX,
    /// Deslocamento vertical de desenho (px).
    OffsetY,
    /// Opacidade (0 a 255).
    Opacity,
}

/// Uma animação de `from` a `to` em `duration_ms`.
#[derive(Clone, Copy, Debug)]
pub struct Tween {
    /// Nó animado.
    pub node: NodeId,
    /// Propriedade.
    pub prop: Prop,
    /// Valor inicial.
    pub from: i32,
    /// Valor final.
    pub to: i32,
    /// Duração em ms (0 = instantânea).
    pub duration_ms: u32,
    /// Curva.
    pub easing: Easing,
}

struct Running {
    tween: Tween,
    start_ms: u64,
}

/// Anima propriedades da árvore. Com [`Animator::reduced_motion`] ligado,
/// toda animação vai direto ao valor final, sem quadros intermediários.
pub struct Animator {
    /// Redução de movimento (preferência de acessibilidade).
    pub reduced_motion: bool,
    running: Vec<Running>,
}

fn set(tree: &mut Tree, node: NodeId, prop: Prop, v: i32) {
    if let Some(s) = tree.style_mut(node) {
        match prop {
            Prop::OffsetX => s.offset.0 = v,
            Prop::OffsetY => s.offset.1 = v,
            Prop::Opacity => s.opacity = v.clamp(0, 255) as u8,
        }
    }
}

impl Animator {
    /// Animador sem nada em curso.
    #[must_use]
    pub const fn new(reduced_motion: bool) -> Self {
        Self {
            reduced_motion,
            running: Vec::new(),
        }
    }

    /// Começa uma animação em `now_ms`; uma nova no mesmo nó e propriedade
    /// substitui a anterior.
    pub fn start(&mut self, tree: &mut Tree, tween: Tween, now_ms: u64) {
        self.running
            .retain(|r| !(r.tween.node == tween.node && r.tween.prop == tween.prop));
        if self.reduced_motion || tween.duration_ms == 0 {
            set(tree, tween.node, tween.prop, tween.to);
            return;
        }
        set(tree, tween.node, tween.prop, tween.from);
        self.running.push(Running {
            tween,
            start_ms: now_ms,
        });
    }

    /// Avança até `now_ms`; devolve `true` enquanto houver animação em curso.
    pub fn tick(&mut self, tree: &mut Tree, now_ms: u64) -> bool {
        self.running.retain(|r| {
            let t = r.tween;
            let el = now_ms.saturating_sub(r.start_ms);
            if el >= u64::from(t.duration_ms) {
                set(tree, t.node, t.prop, t.to);
                return false;
            }
            let p = (el as i64 * UNIT) / i64::from(t.duration_ms);
            let e = t.easing.apply(p);
            let v = i64::from(t.from) + (i64::from(t.to) - i64::from(t.from)) * e / UNIT;
            set(tree, t.node, t.prop, v as i32);
            true
        });
        !self.running.is_empty()
    }

    /// Quantas animações estão em curso.
    #[must_use]
    pub fn active(&self) -> usize {
        self.running.len()
    }
}
