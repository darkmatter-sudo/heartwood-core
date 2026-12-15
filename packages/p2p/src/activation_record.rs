//! The record of the activations that seated validators announce and this node does not know
//! (`docs/spec/wire.md`, "Announced activations").
//!
//! A peer's hello states its protocol version and the next activation it knows (`next`). When a
//! peer announces an activation `A = (H, v)` that this node's milestones do not have, with `v`
//! above this node's own protocol version, the node is running software that does not know the
//! network's next rules. Peers' words alone prove nothing, so the record counts them in seats, not
//! in peers: a seated validator counts toward `A` when one of the node keys it registered (role 3)
//! is the key the transport authenticated for a peer that announces `A`, or that already states a
//! protocol version of at least `v` (it has crossed). A relay that hosts several validators shares
//! one node key, so it counts once for each of them; a peer whose key no seated validator
//! registered counts for nothing.
//!
//! What a peer stated is kept after its session closes: a peer that has crossed the activation
//! drops this node, and the count is needed exactly then. A later hello of the same key replaces
//! it, so a peer that stops announcing `A` stops counting toward it. Only the keys of seated
//! validators are kept, so the record stays as small as the seats.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use heartwood_p2p_wire::hello::Hello;
use heartwood_primitives::Address;

use crate::node_id::NodeId;
use crate::view::ChainView;

/// What a peer's hello stated of the protocol: its version and the next activation it announces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stated {
    /// The protocol version the peer runs at its tip.
    pub protocol: u16,
    /// The next activation it announces, by height and protocol version.
    pub next: Option<(u32, u16)>,
}

impl Stated {
    /// What `hello` states.
    pub fn of(hello: &Hello) -> Stated {
        Stated {
            protocol: hello.protocol_version,
            next: hello.next,
        }
    }

    /// Whether this statement counts toward the activation `(height, version)`: the peer announces
    /// exactly it, or it already runs that version or a later one.
    fn supports(&self, (height, version): (u32, u16)) -> bool {
        self.next == Some((height, version)) || self.protocol >= version
    }
}

/// This node's own side of the protocol, against which an announcement is unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Own {
    /// The protocol version of this node at its tip.
    pub protocol: u16,
    /// The next activation this node's milestones announce.
    pub next: Option<(u32, u16)>,
}

/// An activation that seated validators announce and this node does not know, with its count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Announced {
    /// The height the activation takes effect at.
    pub height: u32,
    /// The protocol version from that height.
    pub protocol_version: u16,
    /// The seated validators that announce it (or have crossed it).
    pub seats: u32,
    /// The seats of the network.
    pub of: u32,
}

/// A seated validator and the ids of the node keys it registered.
pub type SeatKeys = (Address, Vec<NodeId>);

/// The statements of the peers whose keys seated validators registered, by node id.
#[derive(Debug, Default)]
pub struct ActivationRecord {
    stated: Mutex<BTreeMap<NodeId, Stated>>,
}

/// The most statements the record keeps: a node key is registered by a seated validator, and the
/// seats are at most 255, each with a few keys.
const MOST: usize = 1_024;

impl ActivationRecord {
    /// An empty record.
    pub fn new() -> ActivationRecord {
        ActivationRecord::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<NodeId, Stated>> {
        self.stated.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Note what the peer whose transport authenticated `authenticated` stated in `remote`, a hello
    /// of this node's chain. A hello that names another node id, or another chain, is ignored, and
    /// so is a peer whose key `seated` does not register. The statement replaces the peer's last.
    pub fn note(&self, authenticated: NodeId, remote: &Hello, seated: &[SeatKeys]) {
        if NodeId(remote.node_id) != authenticated {
            return;
        }
        let registered = seated.iter().any(|(_, ids)| ids.contains(&authenticated));
        let mut stated = self.lock();
        match registered {
            true if stated.len() < MOST || stated.contains_key(&authenticated) => {
                stated.insert(authenticated, Stated::of(remote));
            }
            true => {}
            false => {
                stated.remove(&authenticated);
            }
        }
    }

    /// What the peer `node` last stated, if the record holds it.
    pub fn stated(&self, node: NodeId) -> Option<Stated> {
        self.lock().get(&node).copied()
    }

    /// The activations the statements announce that `own` does not know and `known` does not
    /// have, each with the seated validators of `seated` that count toward it, of `of` seats: the
    /// most seats first, then the lowest height.
    pub fn tally(
        &self,
        own: Own,
        seated: &[SeatKeys],
        of: u32,
        known: &dyn Fn(u32, u16) -> bool,
    ) -> Vec<Announced> {
        let stated = self.lock();
        let mut candidates: Vec<(u32, u16)> = (stated.values())
            .filter_map(|stated| stated.next)
            .filter(|&(height, version)| {
                version > own.protocol
                    && own.next != Some((height, version))
                    && !known(height, version)
            })
            .collect();
        candidates.sort_unstable();
        candidates.dedup();
        let mut found: Vec<Announced> = candidates
            .into_iter()
            .map(|activation| {
                let counted = seated.iter().filter(|(_, ids)| {
                    ids.iter().any(|id| {
                        stated
                            .get(id)
                            .is_some_and(|stated| stated.supports(activation))
                    })
                });
                Announced {
                    height: activation.0,
                    protocol_version: activation.1,
                    seats: u32::try_from(counted.count()).unwrap_or(u32::MAX),
                    of,
                }
            })
            .filter(|announced| announced.seats > 0)
            .collect();
        found.sort_by_key(|announced| (std::cmp::Reverse(announced.seats), announced.height));
        found
    }

    /// [`ActivationRecord::note`] over `chain`: the hello must be of its chain, and the seated
    /// validators are its round's.
    pub fn note_on(&self, chain: &dyn ChainView, authenticated: NodeId, remote: &Hello) {
        let Some(identity) = chain.chain_identity() else {
            return;
        };
        if remote.chain_id != identity.chain_id || remote.genesis_hash != identity.genesis_hash {
            return;
        }
        self.note(authenticated, remote, &seat_keys(chain));
    }

    /// The activations [`ActivationRecord::tally`] finds over `chain`: its protocol at the tip, its
    /// round's seated validators and the network's seats; an activation its milestones schedule is
    /// known.
    pub fn announced(&self, chain: &dyn ChainView) -> Vec<Announced> {
        let (protocol, next) = crate::handshake::announced(chain, chain.network_tip().0);
        let milestones = chain.milestones();
        let known = |height: u32, version: u16| {
            (milestones.entries().iter()).any(|entry| {
                entry.height == height && entry.values.protocol_version == Some(version)
            })
        };
        let own = Own { protocol, next };
        self.tally(own, &seat_keys(chain), milestones.seats(), &known)
    }

    /// The activation the most seats announce over `chain`, if any.
    pub fn leading(&self, chain: &dyn ChainView) -> Option<Announced> {
        self.announced(chain).into_iter().next()
    }

    /// The count of the activation `(height, version)` over `chain`, when seats announce it.
    pub fn of_activation(
        &self,
        chain: &dyn ChainView,
        activation: (u32, u16),
    ) -> Option<Announced> {
        (self.announced(chain).into_iter())
            .find(|found| (found.height, found.protocol_version) == activation)
    }
}

/// The seated validators of `chain`'s round, each once, with the ids of their node keys.
pub fn seat_keys(chain: &dyn ChainView) -> Vec<SeatKeys> {
    let mut seated: Vec<SeatKeys> = Vec::new();
    for validator in chain.active_validators() {
        if seated.iter().any(|(held, _)| *held == validator) {
            continue;
        }
        let ids = (chain.node_keys_of(&validator).iter())
            .map(NodeId::of)
            .collect();
        seated.push((validator, ids));
    }
    seated
}

#[cfg(test)]
mod tests;
