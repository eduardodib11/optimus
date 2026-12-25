//! Valores de um plano em execução, cada um com as suas etiquetas de origem.

use alloc::rc::Rc;
use alloc::vec::Vec;

use ojson::{MAX_SCALE, Number};
use opl::Labels;

use crate::MAX_LIST;
use crate::types::{Record, Type};

/// Um valor e de onde ele veio. Copiar é barato: o conteúdo é compartilhado.
///
/// Registro e lista guardam a etiqueta de cada campo ou item, e a do todo é a
/// união (ADR 0085, item 4). As etiquetas próprias de um registro ou lista
/// valem para tudo o que está dentro, e só [`Value::child`] chega lá, para
/// ninguém ler um campo sem elas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value {
    /// As que valem para o valor e para tudo o que está dentro.
    own: Labels,
    /// `own` e as de dentro.
    all: Labels,
    data: Data,
}

/// O conteúdo de um [`Value`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Data {
    /// `texto`.
    Text(Rc<str>),
    /// `numero`.
    Number(Number),
    /// `logico`.
    Bool(bool),
    /// `data`, em dias desde 1970-01-01.
    Date(i32),
    /// `lista<T>`.
    List(Items),
    /// `registro`, com os campos na ordem do tipo.
    Record(&'static Record, Items),
}

/// Os itens ou campos, que se leem com [`Value::child`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Items(Rc<[Value]>);

impl Items {
    /// Quantos são.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// `true` se não há nenhum.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// O que há de errado no valor que uma ferramenta devolveu.
pub(crate) enum Misfit {
    /// Tipo, campos ou número fora do contrato.
    Shape,
    /// Lista com mais de [`MAX_LIST`] itens.
    ListTooLong,
}

impl Value {
    const fn simple(data: Data, labels: Labels) -> Self {
        Self {
            own: labels,
            all: labels,
            data,
        }
    }

    /// Um `texto`.
    #[must_use]
    pub fn text(text: &str, labels: Labels) -> Self {
        Self::simple(Data::Text(text.into()), labels)
    }

    /// Um `numero`.
    #[must_use]
    pub const fn number(n: Number, labels: Labels) -> Self {
        Self::simple(Data::Number(n), labels)
    }

    /// Um `logico`.
    #[must_use]
    pub const fn bool(b: bool, labels: Labels) -> Self {
        Self::simple(Data::Bool(b), labels)
    }

    /// Uma `data`, em dias desde 1970-01-01.
    #[must_use]
    pub const fn date(days: i32, labels: Labels) -> Self {
        Self::simple(Data::Date(days), labels)
    }

    /// Uma `lista`. `labels` é a origem do que decidiu quais itens há nela;
    /// cada item traz a sua.
    #[must_use]
    pub fn list(items: Vec<Self>, labels: Labels) -> Self {
        let all = union(&items, labels);
        Self {
            own: labels,
            all,
            data: Data::List(Items(items.into())),
        }
    }

    /// Um `registro`, com os campos na ordem do tipo. `labels` vale para todos
    /// eles, além da que cada um traz.
    #[must_use]
    pub fn record(record: &'static Record, fields: Vec<Self>, labels: Labels) -> Self {
        let all = union(&fields, labels);
        Self {
            own: labels,
            all,
            data: Data::Record(record, Items(fields.into())),
        }
    }

    /// As etiquetas do valor inteiro.
    #[must_use]
    pub const fn labels(&self) -> Labels {
        self.all
    }

    /// O conteúdo.
    #[must_use]
    pub const fn data(&self) -> &Data {
        &self.data
    }

    /// O item ou campo `i`, com as etiquetas dele e as próprias do todo.
    #[must_use]
    pub fn child(&self, i: usize) -> Option<Self> {
        match &self.data {
            Data::List(items) | Data::Record(_, items) => {
                items.0.get(i).map(|v| v.clone().with(self.own))
            }
            _ => None,
        }
    }

    /// O mesmo valor com mais estas etiquetas, em tudo o que está dentro.
    #[must_use]
    pub const fn with(mut self, labels: Labels) -> Self {
        self.own = self.own.union(labels);
        self.all = self.all.union(labels);
        self
    }

    /// `true` se alguma parte não tem etiqueta nenhuma. A própria de uma lista
    /// diz quem decidiu quais itens há nela, e não responde por eles; a de um
    /// registro responde pelos campos.
    pub(crate) fn has_unlabeled(&self) -> bool {
        let none = self.own == Labels::NONE;
        match &self.data {
            Data::List(items) => none || items.0.iter().any(Self::has_unlabeled),
            Data::Record(_, fields) => none && fields.0.iter().any(Self::has_unlabeled),
            _ => none,
        }
    }

    /// Confere o valor contra o tipo do contrato. A recursão segue o tipo, que
    /// é fixo na imagem, e não o valor.
    pub(crate) fn conforms(&self, ty: Type) -> Result<(), Misfit> {
        let ok = match (&self.data, ty) {
            (Data::Text(_), Type::Text)
            | (Data::Bool(_), Type::Bool)
            | (Data::Date(_), Type::Date) => true,
            (Data::Number(n), Type::Number) => n.scale <= MAX_SCALE,
            (Data::List(items), Type::List(item)) => {
                if items.len() > MAX_LIST {
                    return Err(Misfit::ListTooLong);
                }
                items.0.iter().try_for_each(|v| v.conforms(*item))?;
                true
            }
            (Data::Record(got, fields), Type::Record(want)) => {
                if *got != want || fields.len() != want.fields.len() {
                    return Err(Misfit::Shape);
                }
                let mut pairs = fields.0.iter().zip(want.fields);
                pairs.try_for_each(|(v, f)| v.conforms(f.1))?;
                true
            }
            _ => false,
        };
        if ok { Ok(()) } else { Err(Misfit::Shape) }
    }
}

fn union(items: &[Value], labels: Labels) -> Labels {
    items.iter().fold(labels, |l, v| l.union(v.all))
}
