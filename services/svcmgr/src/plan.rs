//! Plano de partida (ADR 0034, itens 4 e 5): os manifestos compilados do
//! bootfs (`manifest/<nome>.oman`) viram o [`Broker`] e a ordem de partida
//! por níveis de dependência.
//!
//! Um driver (manifesto com necessidades `dev:`, as regras de `[match]`)
//! não entra nos níveis: ele só parte quando o `devmgr` casa um nó com ele
//! (ADR 0042, itens 1 e 5). Fica em [`Plan::drivers`].
//!
//! Um manifesto ilegível, um binário ausente, um provedor duplicado, uma
//! dependência obrigatória sem provedor ou um ciclo recusam o plano
//! inteiro: o `svcmgr` não sobe um sistema pela metade sem dizer por quê.
//!
//! O desligamento começa pelos drivers e por quem os usa, consumidor antes de
//! provedor ([`Plan::stop_first`]); o resto para na ordem inversa dos níveis.

use alloc::string::String;
use alloc::vec::Vec;

use oman::Oman;

use crate::broker::{Broker, DeliverError};

/// Prefixo das entradas de manifesto no bootfs.
pub const PREFIX: &str = "manifest/";
/// Sufixo das entradas de manifesto no bootfs.
pub const SUFFIX: &str = ".oman";

/// Por que o plano foi recusado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    /// O manifesto `name` não decodifica.
    BadManifest(String),
    /// O binário pedido por `service` não está no bootfs.
    MissingBinary(String),
    /// Recusa do corretor (provedor duplicado, por exemplo).
    Broker(DeliverError),
    /// Dependência obrigatória sem provedor ou ciclo.
    Graph(oman::Error),
}

/// O plano: o corretor e os ids dos serviços por nível.
pub struct Plan {
    /// O corretor, com um serviço por manifesto, na ordem dos nomes.
    pub broker: Broker,
    /// Ids por nível; os de um nível só dependem dos anteriores. Sem os
    /// drivers.
    pub levels: Vec<Vec<u32>>,
    /// Ids dos drivers, na ordem dos nomes.
    pub drivers: Vec<u32>,
    /// Os drivers e quem depende deles, na ordem de parada: cada um antes
    /// de quem lhe provê um contrato, mesmo por necessidade opcional (um
    /// `displayd` vivo depois do `virtio-gpu` perde o vídeo; T-884).
    pub stop_first: Vec<u32>,
}

/// Monta o plano a partir das entradas `(nome, dados)` do bootfs.
///
/// # Errors
/// Ver [`PlanError`].
pub fn build(entries: &[(&str, &[u8])]) -> Result<Plan, PlanError> {
    let mut found: Vec<(&str, &[u8])> = entries
        .iter()
        .copied()
        .filter(|(n, _)| n.starts_with(PREFIX) && n.ends_with(SUFFIX))
        .collect();
    found.sort_by(|a, b| a.0.cmp(b.0));
    let mut manifests = Vec::with_capacity(found.len());
    for (name, data) in found {
        let m = oman::parse(data).map_err(|_| PlanError::BadManifest(String::from(name)))?;
        if !entries.iter().any(|(n, _)| *n == m.binary) {
            return Err(PlanError::MissingBinary(m.name.clone()));
        }
        manifests.push(m);
    }
    let order = oman::levels(&manifests).map_err(PlanError::Graph)?;
    let drivers: Vec<u32> = (0u32..)
        .zip(&manifests)
        .filter(|(_, m)| m.needs.iter().any(|n| n.kind == oman::NeedKind::Dev))
        .map(|(id, _)| id)
        .collect();
    let stop_first = stop_order(&manifests, &drivers);
    let broker = Broker::new(manifests).map_err(PlanError::Broker)?;
    let levels = order
        .into_iter()
        .map(|l| -> Vec<u32> {
            l.into_iter()
                .filter_map(|i| u32::try_from(i).ok())
                .filter(|id| !drivers.contains(id))
                .collect()
        })
        .filter(|l| !l.is_empty())
        .collect();
    Ok(Plan {
        broker,
        levels,
        drivers,
        stop_first,
    })
}

/// `consumer` precisa, mesmo opcionalmente, de um contrato de `provider`?
fn uses(consumer: &Oman, provider: &Oman) -> bool {
    consumer
        .needs
        .iter()
        .filter_map(oman::Need::interface)
        .any(|(name, major, minor)| {
            provider
                .provides
                .iter()
                .any(|p| p.name == name && p.major == major && p.minor >= minor)
        })
}

/// Ver [`Plan::stop_first`]. Os ids são os índices de `manifests`.
fn stop_order(manifests: &[Oman], drivers: &[u32]) -> Vec<u32> {
    let ids: Vec<(u32, &Oman)> = (0u32..).zip(manifests).collect();
    let mut left: Vec<(u32, &Oman)> = ids
        .iter()
        .copied()
        .filter(|(id, _)| drivers.contains(id))
        .collect();
    // Fecho: quem usa alguém do conjunto entra nele.
    let mut i = 0;
    while let Some(&(_, provider)) = left.get(i) {
        for &(id, m) in &ids {
            if uses(m, provider) && !left.iter().any(|&(l, _)| l == id) {
                left.push((id, m));
            }
        }
        i += 1;
    }
    // Quem usa cada um, direta ou indiretamente, contando ele mesmo: um
    // consumidor tem sempre menos que o provedor dele. Só num ciclo (possível
    // por necessidade opcional, como `cockpit`, `ai-router` e `ai-exec`)
    // empatam, e quem lhes provê algo continua depois deles.
    let mut order: Vec<(usize, u32)> = left
        .iter()
        .map(|&first| {
            let mut users = alloc::vec![first];
            let mut i = 0;
            while let Some(&(_, provider)) = users.get(i) {
                for &(id, m) in &left {
                    if !users.iter().any(|&(u, _)| u == id) && uses(m, provider) {
                        users.push((id, m));
                    }
                }
                i += 1;
            }
            (users.len(), first.0)
        })
        .collect();
    // No empate, o último por nome.
    order.sort_by_key(|&(users, id)| (users, core::cmp::Reverse(id)));
    order.into_iter().map(|(_, id)| id).collect()
}

#[cfg(test)]
mod tests;
