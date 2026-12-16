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
//!
//! A seat's own word is the second source: a forger whose milestones schedule `A` names it in the
//! version text of the online attestation its consensus key signs (`+at.<H>.<v>`). Whichever peer
//! carried it, the node verified that signature ([`crate::attestation`]), so a seated validator
//! counts toward `A` when its newest verified attestation names `A` and is no more than
//! [`ATTESTED_ROUNDS`] rounds older than the node's round. A newer attestation of the validator
//! replaces its word, an older one never does. A seat counts once, whichever source vouches for it.
//!
//! When at least the finality supermajority of the seats (36 of 53) announce the same activation,
//! the node holds: it applies no block at or above the activation's height and its forgers sign
//! nothing there. Fewer seats cannot make it hold; seats that many already decide finality. The
//! hold is local policy, not a rule of the chain: a held node is, to the network, a node that is
//! offline. It never takes a block back. It lifts when the node runs software whose milestones
//! know the activation, or when the seats stop announcing it.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use heartwood_p2p_wire::hello::Hello;
use heartwood_primitives::Address;

use crate::node_id::NodeId;
use crate::view::{ChainView, OnlineSink};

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

/// The hold of a node whose software does not know an activation that enough seats announce: it
/// applies no block at or above `height` and its forgers sign nothing there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hold {
    /// The activation and its count.
    pub announced: Announced,
    /// The seats the hold needs: the finality supermajority of the network's seats.
    pub quorum: u32,
}

impl Hold {
    /// The first height the node does not apply.
    pub fn height(&self) -> u32 {
        self.announced.height
    }
}

/// What a validator's newest verified attestation names: its round and the activation its version
/// text announces, if any this node does not know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attested {
    /// The round of the attestation.
    pub round: u32,
    /// The activation it announces, by height and protocol version.
    pub activation: Option<(u32, u16)>,
}

/// The rounds after which a validator's attestation no longer counts toward an activation: the
/// rounds the online record keeps an announcement (`ERR_OFFLINE`). The round of a held node does
/// not move, so a hold keeps its seats.
pub const ATTESTED_ROUNDS: u64 = 5;

impl Attested {
    /// Whether the attestation still counts in the node's round `now`.
    fn fresh(&self, now: u64) -> bool {
        u64::from(self.round).saturating_add(ATTESTED_ROUNDS) >= now
    }
}

/// What the record keeps across restarts: the peers' statements and the activations seated
/// validators' own attestations announce.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kept {
    /// The statements, by node id.
    pub stated: Vec<(NodeId, Stated)>,
    /// The attestations that announce an activation, by validator.
    pub attested: Vec<(Address, Attested)>,
}

/// Where the record keeps what it holds across restarts: called with all of it after it changes.
pub type Keeper = Box<dyn Fn(&Kept) + Send + Sync>;

/// What the record holds under its lock.
#[derive(Debug, Default)]
struct Entries {
    stated: BTreeMap<NodeId, Stated>,
    attested: BTreeMap<Address, Attested>,
}

/// The statements of the peers whose keys seated validators registered, by node id, what the
/// validators' own attestations announce, and the hold they make.
pub struct ActivationRecord {
    entries: Mutex<Entries>,
    /// The seats a hold needs, of the network's seats; none holds nothing.
    quorum: Option<fn(u32) -> u32>,
    hold: Mutex<Option<Hold>>,
    keeper: Option<Keeper>,
    /// The tip height the hold was last logged at.
    told: AtomicU32,
}

impl std::fmt::Debug for ActivationRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActivationRecord")
            .field("entries", &*self.lock())
            .field("hold", &self.hold())
            .finish_non_exhaustive()
    }
}

impl Default for ActivationRecord {
    fn default() -> ActivationRecord {
        ActivationRecord {
            entries: Mutex::default(),
            quorum: None,
            hold: Mutex::default(),
            keeper: None,
            told: AtomicU32::new(0),
        }
    }
}

impl Entries {
    /// The attestation of `validator` held, when it announces an activation.
    fn contents_of(&self, validator: &Address) -> Option<Attested> {
        (self.attested.get(validator).copied()).filter(|held| held.activation.is_some())
    }
}

/// The most statements the record keeps: a node key is registered by a seated validator, and the
/// seats are at most 255, each with a few keys.
const MOST: usize = 1_024;

impl ActivationRecord {
    /// An empty record that counts and never holds.
    pub fn new() -> ActivationRecord {
        ActivationRecord::default()
    }

    /// An empty record that holds once `quorum` of the network's seats announce an activation.
    pub fn holding(quorum: fn(u32) -> u32) -> ActivationRecord {
        ActivationRecord {
            quorum: Some(quorum),
            ..ActivationRecord::default()
        }
    }

    /// The record with `keeper` called after each change of its statements.
    #[must_use]
    pub fn kept(mut self, keeper: Keeper) -> ActivationRecord {
        self.keeper = Some(keeper);
        self
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Entries> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Take `kept` as what the record holds, as a restart reads it back.
    pub fn restore(&self, kept: Kept) {
        let mut entries = self.lock();
        entries.stated = kept.stated.into_iter().take(MOST).collect();
        entries.attested = (kept.attested.into_iter())
            .filter(|(_, attested)| attested.activation.is_some())
            .take(MOST)
            .collect();
    }

    /// Every statement, by node id.
    pub fn entries(&self) -> Vec<(NodeId, Stated)> {
        (self.lock().stated.iter())
            .map(|(id, stated)| (*id, *stated))
            .collect()
    }

    /// What the record keeps across restarts: every statement, and the attestations that announce
    /// an activation.
    pub fn contents(&self) -> Kept {
        let entries = self.lock();
        Kept {
            stated: (entries.stated.iter())
                .map(|(id, stated)| (*id, *stated))
                .collect(),
            attested: (entries.attested.iter())
                .filter(|(_, attested)| attested.activation.is_some())
                .map(|(validator, attested)| (*validator, *attested))
                .collect(),
        }
    }

    /// What the newest attestation of `validator` the record holds announces.
    pub fn attested(&self, validator: &Address) -> Option<Attested> {
        self.lock().attested.get(validator).copied()
    }

    /// Note that `validator`'s attestation of `round`, verified, announces `activation` (none when
    /// its version text names none), in the node's round `now`, against `own` and the activations
    /// `known` to the node's milestones. Only the validators of `seated` are kept. An attestation
    /// older than the one held for the validator changes nothing; a newer one replaces it, and one
    /// that announces nothing unknown keeps only its round. Attestations too old to count are let
    /// go. Whether what counts changed.
    pub fn note_attested(
        &self,
        (validator, round): (Address, u32),
        activation: Option<(u32, u16)>,
        seated: &[SeatKeys],
        own: Own,
        known: &dyn Fn(u32, u16) -> bool,
        now: u64,
    ) -> bool {
        let activation = activation.filter(|&(height, version)| {
            version > own.protocol && own.next != Some((height, version)) && !known(height, version)
        });
        let mut entries = self.lock();
        let before = entries.contents_of(&validator);
        let mut changed = (entries.attested.values())
            .any(|held| held.activation.is_some() && !held.fresh(now));
        entries.attested.retain(|_, held| held.fresh(now));
        let held = entries.attested.get(&validator).copied();
        if held.is_some_and(|held| held.round > round) {
            return changed;
        }
        let word = Attested { round, activation };
        let room = held.is_some() || entries.attested.len() < MOST;
        match seated.iter().any(|(seat, _)| *seat == validator) {
            true if room && (activation.is_some() || held.is_some()) => {
                entries.attested.insert(validator, word);
            }
            true => {}
            false => {
                entries.attested.remove(&validator);
            }
        }
        changed |= before != entries.contents_of(&validator);
        changed
    }

    /// Note what the peer whose transport authenticated `authenticated` stated in `remote`, a hello
    /// of this node's chain, against `own`. A hello that names another node id is ignored, and so
    /// is a peer whose key `seated` does not register. The statement replaces the peer's last, but
    /// keeps the activation the last one announced once the peer has crossed it; a statement that
    /// announces nothing `own` lacks (no unknown `next`, no higher protocol version) is not kept.
    /// Whether the statements changed.
    pub fn note(
        &self,
        authenticated: NodeId,
        remote: &Hello,
        seated: &[SeatKeys],
        own: Own,
    ) -> bool {
        if NodeId(remote.node_id) != authenticated {
            return false;
        }
        let registered = seated.iter().any(|(_, ids)| ids.contains(&authenticated));
        let mut entries = self.lock();
        let stated = &mut entries.stated;
        let before = stated.get(&authenticated).copied();
        let mut statement = Stated::of(remote);
        // A peer that crossed the activation it announced names it no more: the record keeps it,
        // so the node still knows where it holds once the seats have crossed.
        if statement.next.is_none()
            && let Some(crossed) = before.and_then(|before| before.next)
            && statement.protocol >= crossed.1
        {
            statement.next = Some(crossed);
        }
        let unknown = statement
            .next
            .is_some_and(|next| next.1 > own.protocol && Some(next) != own.next);
        let relevant = unknown || statement.protocol > own.protocol;
        match registered && relevant {
            true if stated.len() < MOST || before.is_some() => {
                stated.insert(authenticated, statement);
            }
            true => {}
            false => {
                stated.remove(&authenticated);
            }
        }
        before != stated.get(&authenticated).copied()
    }

    /// What the peer `node` last stated, if the record holds it.
    pub fn stated(&self, node: NodeId) -> Option<Stated> {
        self.lock().stated.get(&node).copied()
    }

    /// The activations the statements and the attestations announce that `own` does not know and
    /// `known` does not have, each with the seated validators of `seated` that count toward it, of
    /// `of` seats, in the node's round `now`: the most seats first, then the lowest height. A seat
    /// counts once, by its relay's statement or by its own attestation.
    pub fn tally(
        &self,
        (own, now): (Own, u64),
        seated: &[SeatKeys],
        of: u32,
        known: &dyn Fn(u32, u16) -> bool,
    ) -> Vec<Announced> {
        let entries = self.lock();
        let Entries { stated, attested } = &*entries;
        let word = |validator: &Address| {
            (attested.get(validator))
                .filter(|held| held.fresh(now))
                .and_then(|held| held.activation)
        };
        let mut candidates: Vec<(u32, u16)> = (stated.values())
            .filter_map(|stated| stated.next)
            .chain(seated.iter().filter_map(|(validator, _)| word(validator)))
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
                let counted = seated.iter().filter(|(validator, ids)| {
                    word(validator) == Some(activation)
                        || ids.iter().any(|id| {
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

    /// [`ActivationRecord::note`] over `chain`: the hello must be of its chain, the seated
    /// validators are its round's and `own` is its tip's. A change is kept and the hold judged
    /// again.
    pub fn note_on(&self, chain: &dyn ChainView, authenticated: NodeId, remote: &Hello) {
        let Some(identity) = chain.chain_identity() else {
            return;
        };
        if remote.chain_id != identity.chain_id || remote.genesis_hash != identity.genesis_hash {
            return;
        }
        if self.note(authenticated, remote, &seat_keys(chain), own(chain)) {
            self.changed(chain);
        }
    }

    /// [`ActivationRecord::note_attested`] over `chain`: `own` is its tip's, the activations its
    /// milestones schedule are known, and the round is its node's. The attestation was verified
    /// against `chain` ([`crate::attestation`]). A change is kept and the hold judged again.
    pub fn attested_on(
        &self,
        chain: &dyn ChainView,
        attestation: (Address, u32),
        activation: Option<(u32, u16)>,
    ) {
        let milestones = chain.milestones();
        let known = |height: u32, version: u16| scheduled(milestones, height, version);
        let now = crate::attestation::node_round(chain);
        let seated = seat_keys(chain);
        if self.note_attested(attestation, activation, &seated, own(chain), &known, now) {
            self.changed(chain);
        }
    }

    /// Keep what the record holds and judge the hold again over `chain`.
    fn changed(&self, chain: &dyn ChainView) {
        if let Some(keeper) = &self.keeper {
            keeper(&self.contents());
        }
        self.assess(chain);
    }

    /// The activations [`ActivationRecord::tally`] finds over `chain`: its protocol at the tip, its
    /// round's seated validators and the network's seats; an activation its milestones schedule is
    /// known.
    pub fn announced(&self, chain: &dyn ChainView) -> Vec<Announced> {
        let milestones = chain.milestones();
        let known = |height: u32, version: u16| scheduled(milestones, height, version);
        let now = crate::attestation::node_round(chain);
        self.tally((own(chain), now), &seat_keys(chain), milestones.seats(), &known)
    }

    /// The hold the statements make over `chain`, kept for [`ActivationRecord::hold`]: the lowest
    /// activation that at least the quorum of the network's seats announce. Arming and lifting it
    /// are logged.
    pub fn assess(&self, chain: &dyn ChainView) -> Option<Hold> {
        let quorum = self.quorum?;
        let found = holding(&self.announced(chain), quorum);
        let tip = chain.network_tip().0;
        let mut hold = self.hold.lock().unwrap_or_else(PoisonError::into_inner);
        if *hold != found {
            match (found, *hold) {
                (Some(armed), _) => heartwood_kernel::error!("{}", held_line(&armed, tip)),
                (None, Some(lifted)) => {
                    let (height, version) = (lifted.height(), lifted.announced.protocol_version);
                    heartwood_kernel::warning!(
                        "The hold before height {height} is lifted: fewer than {} seated validators announce protocol version {version} from height {height} that this node does not know",
                        lifted.quorum
                    );
                }
                (None, None) => {}
            }
            *hold = found;
            self.told.store(tip, Ordering::Relaxed);
        }
        found
    }

    /// The hold last judged, if any.
    pub fn hold(&self) -> Option<Hold> {
        *self.hold.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The first height the node does not apply, while it holds.
    pub fn hold_height(&self) -> Option<u32> {
        self.hold().map(|hold| hold.height())
    }

    /// Whether the node holds the block after `tip`: it holds and that block is at or above the
    /// hold's height. The hold is logged again once for each tip it stops at.
    pub fn holds_after(&self, tip: u32) -> bool {
        let Some(hold) = self
            .hold()
            .filter(|hold| tip.saturating_add(1) >= hold.height())
        else {
            return false;
        };
        if self.told.swap(tip, Ordering::Relaxed) != tip {
            heartwood_kernel::error!("{}", held_line(&hold, tip));
        }
        true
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

/// The online record that attestations feed, which also tells the record of announced
/// activations what each validator's own attestation announces.
pub struct AnnouncingOnline {
    /// The online record.
    pub online: Arc<dyn OnlineSink>,
    /// The record of announced activations.
    pub record: Arc<ActivationRecord>,
    /// The chain the attestations were verified against.
    pub chain: Arc<dyn ChainView>,
    /// The activation a signed version text announces, by the grammar of the online record.
    pub activation_of: fn(&str) -> Option<(u32, u16)>,
}

impl OnlineSink for AnnouncingOnline {
    fn set_version(&self, validator: Address, round: u32, version: String) {
        let activation = (self.activation_of)(&version);
        self.online.set_version(validator, round, version);
        (self.record).attested_on(self.chain.as_ref(), (validator, round), activation);
    }
}

/// The lowest activation of `found` that at least `quorum` of its seats announce.
fn holding(found: &[Announced], quorum: fn(u32) -> u32) -> Option<Hold> {
    (found.iter())
        .map(|announced| Hold {
            announced: *announced,
            quorum: quorum(announced.of),
        })
        .filter(|hold| hold.announced.seats >= hold.quorum)
        .min_by_key(|hold| hold.height())
}

/// What the node logs of `hold` at `tip`, with the one step out of it.
fn held_line(hold: &Hold, tip: u32) -> String {
    let Announced {
        height,
        protocol_version,
        seats,
        of,
    } = hold.announced;
    let mut line = format!(
        "Holding below height {height}: {seats} of {of} seated validators announce protocol version {protocol_version} from height {height}, which this node's software does not know. It applies no block at or above height {height} and its forgers sign nothing there. Install the release that knows it (`heartwood update`); the hold lifts when the node runs it."
    );
    if tip >= height {
        line.push_str(&format!(
            " The node already holds blocks up to height {tip}: if the new release refuses to start, run `heartwood snapshot rollback --height {height}`."
        ));
    }
    line
}

/// Whether `milestones` schedule protocol version `version` from `height`.
fn scheduled(milestones: &heartwood_crypto::Milestones, height: u32, version: u16) -> bool {
    (milestones.entries().iter())
        .any(|entry| entry.height == height && entry.values.protocol_version == Some(version))
}

/// What `chain`'s node states of the protocol at its tip.
fn own(chain: &dyn ChainView) -> Own {
    let (protocol, next) = crate::handshake::announced(chain, chain.network_tip().0);
    Own { protocol, next }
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
