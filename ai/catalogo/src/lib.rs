//! Catálogo de ferramentas da IA (ADR 0085, itens 9 a 11; T-832).
//!
//! A tabela [`FERRAMENTAS`] sai dos `@tool` de `idl/optimus` na compilação e é
//! fixa na imagem. O `policyd` lê dela a classe de risco; o `ai-exec`, o rótulo
//! de IPC e os tipos, na ordem do layout de fio (ADR 0033), para checar o plano
//! e codificar a chamada. O esquema que o planejador vê é o mesmo catálogo em
//! JSON (`oidlc catalogo idl/optimus`), sem os parâmetros que não são dele.

#![no_std]
#![forbid(unsafe_code)]

/// Classe de risco (SDD 12.5). R4 não existe no catálogo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Risco {
    /// Leitura.
    R0,
    /// Efeito reversível e sem perda.
    R1,
    /// Efeito que muda ou expõe dados; pede autorização.
    R2,
    /// Irreversível; pede confirmação física.
    R3,
}

/// Origem do retorno.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origem {
    /// `SYSTEM`.
    System,
    /// `LOCAL`.
    Local,
    /// `EXTERNAL`.
    External,
    /// A gravada no arquivo ou na memória; vem no campo `origin` do retorno.
    Stored,
    /// A união das origens dos argumentos.
    Args,
}

/// Quem preenche um parâmetro.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Papel {
    /// O plano.
    Plano,
    /// A autorização do `policyd`; o `ai-exec` preenche (ADR 0086).
    Auth,
    /// A origem dos dados gravados; o `ai-exec` preenche (ADR 0083, item 4).
    Rotulos,
}

/// Tipo de um parâmetro ou retorno.
#[derive(Debug, PartialEq, Eq)]
pub enum Tipo {
    /// `()`.
    Vazio,
    /// `bool`.
    Bool,
    /// `u8`.
    U8,
    /// `u16`.
    U16,
    /// `u32`.
    U32,
    /// `u64`.
    U64,
    /// `i8`.
    I8,
    /// `i16`.
    I16,
    /// `i32`.
    I32,
    /// `i64`.
    I64,
    /// `string<N>`.
    Texto(u64),
    /// `Timestamp`: nanossegundos UTC (`i64`).
    Data,
    /// `enum`.
    Enum {
        /// Bytes do tipo-base.
        bytes: u8,
        /// Se o leitor aceita valores novos.
        aberta: bool,
        /// Nomes e valores.
        valores: &'static [(&'static str, u64)],
    },
    /// `flags`.
    Bits {
        /// Bytes do tipo-base.
        bytes: u8,
        /// Nomes e bits.
        bits: &'static [(&'static str, u64)],
    },
    /// `vec<T, N>`.
    Lista(&'static Tipo, u64),
    /// `struct`, com os campos na ordem do layout.
    Registro(&'static [(&'static str, Tipo)]),
}

/// Parâmetro de ferramenta.
#[derive(Debug, PartialEq, Eq)]
pub struct Param {
    /// Nome.
    pub nome: &'static str,
    /// Quem preenche.
    pub papel: Papel,
    /// Tipo.
    pub tipo: Tipo,
}

impl Param {
    /// O plano escreve este parâmetro? Ficam de fora a autorização, as
    /// etiquetas e a paginação, que o `ai-exec` preenche.
    #[must_use]
    pub fn do_plano(&self) -> bool {
        self.papel == Papel::Plano && !matches!(self.nome, "cursor" | "offset")
    }
}

/// O plano vê este campo de um retorno? Ficam de fora a origem, que vira
/// etiqueta, a paginação, que o `ai-exec` percorre, e a precisão do relógio.
#[must_use]
pub fn campo_do_plano(nome: &str) -> bool {
    !matches!(nome, "origin" | "next" | "mono_ns" | "uncertainty_ns")
}

/// Um campo `x` do tipo [`Tipo::Data`] chega ao plano como `x`, o dia, e
/// `x_time`, a hora em texto: a `data` do OPS não tem hora.
pub const SUFIXO_HORA: &str = "_time";

/// Uma ferramenta.
#[derive(Debug, PartialEq, Eq)]
pub struct Ferramenta {
    /// Nome usado no plano.
    pub nome: &'static str,
    /// Descrição para a IA.
    pub desc: &'static str,
    /// Classe de risco.
    pub risco: Risco,
    /// Origem do retorno.
    pub origem: Origem,
    /// `<pacote>.<Interface>@<maior>`.
    pub interface: &'static str,
    /// Rótulo de IPC do pedido.
    pub rotulo: u64,
    /// Parâmetros, na ordem do fio.
    pub params: &'static [Param],
    /// Sucesso.
    pub saida: Tipo,
    /// Erro.
    pub erro: Tipo,
}

impl Ferramenta {
    /// O planejador conhece esta ferramenta? Desfazer é só do usuário: o
    /// `ai-exec` o pede com um comando fixo (ADR 0100, item 2).
    #[must_use]
    pub fn do_plano(&self) -> bool {
        self.nome != "files.undo"
    }

    /// O modelo conhece esta ferramenta? Apagar de vez só sai do comando fixo
    /// do roteador (ADR 0102).
    #[must_use]
    pub fn do_modelo(&self) -> bool {
        self.do_plano() && self.nome != "files.delete_forever"
    }
}

/// As ferramentas que um plano pode chamar.
pub fn do_plano() -> impl Iterator<Item = &'static Ferramenta> + Clone {
    FERRAMENTAS.iter().filter(|f| f.do_plano())
}

/// As ferramentas que um plano do modelo pode chamar.
pub fn do_modelo() -> impl Iterator<Item = &'static Ferramenta> + Clone {
    FERRAMENTAS.iter().filter(|f| f.do_modelo())
}

#[allow(clippy::unreadable_literal)]
mod tabela {
    use super::{Ferramenta, Origem, Papel, Param, Risco, Tipo};
    include!(concat!(env!("OUT_DIR"), "/catalogo.rs"));
}

pub use tabela::FERRAMENTAS;

/// A ferramenta de nome `nome`.
#[must_use]
pub fn ferramenta(nome: &str) -> Option<&'static Ferramenta> {
    let i = FERRAMENTAS.binary_search_by(|f| f.nome.cmp(nome)).ok()?;
    FERRAMENTAS.get(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acha_pelo_nome() {
        let f = ferramenta("files.trash").expect("está no catálogo");
        assert_eq!((f.risco, f.origem), (Risco::R2, Origem::System));
        assert_eq!(f.interface, "optimus.fs.Files@1");
        assert_eq!(f.params[0].papel, Papel::Auth);
        assert!(ferramenta("files.format").is_none());
    }

    #[test]
    fn desfazer_nao_e_do_plano() {
        let undo = ferramenta("files.undo").expect("está no catálogo");
        assert_eq!(undo.risco, Risco::R3);
        assert!(do_plano().all(|f| f.nome != undo.nome));
        assert_eq!(do_plano().count(), FERRAMENTAS.len() - 1);
    }

    #[test]
    fn apagar_de_vez_nao_e_do_modelo() {
        let apaga = ferramenta("files.delete_forever").expect("está no catálogo");
        assert!(apaga.do_plano() && !apaga.do_modelo());
        assert_eq!(do_modelo().count(), do_plano().count() - 1);
    }

    #[test]
    fn a_tabela_esta_em_ordem_e_os_rotulos_sao_unicos() {
        assert!(FERRAMENTAS.windows(2).all(|w| w[0].nome < w[1].nome));
        for (i, f) in FERRAMENTAS.iter().enumerate() {
            assert!(FERRAMENTAS[i + 1..].iter().all(|g| g.rotulo != f.rotulo));
        }
    }

    #[test]
    fn auth_so_abre_r2_e_r3() {
        for f in FERRAMENTAS {
            let primeiro_e_auth = f.params.first().is_some_and(|p| p.papel == Papel::Auth);
            assert_eq!(
                primeiro_e_auth,
                matches!(f.risco, Risco::R2 | Risco::R3),
                "{}",
                f.nome
            );
        }
    }
}
