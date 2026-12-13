//! Canonical block evidence for vote admission (operations.md section 7.7).

use std::collections::BTreeSet;

use heartwood_crypto::Milestones;
use heartwood_crypto::blocks::BlockWitness;
use heartwood_primitives::mldsa::InputKind;
use heartwood_primitives::signing::verify;
use heartwood_primitives::{Address, SigningTag};
use heartwood_state::ApplyContext;
use heartwood_state::machine::Tip;
use heartwood_state::milestone_values::round_rules;
use heartwood_state::slot_rounds::{Parent, pending_key_due, slot_of};
use heartwood_state::validators::ValidatorSet;

/// A tip-stamped set, rebuilt from committed data independently of the attestation cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoteProduction {
    pub(super) tip: Tip,
    pub(super) producers: BTreeSet<[u8; 32]>,
}

impl VoteProduction {
    /// Count the tip block's round and the two preceding rounds, including empty ones.
    pub const ROUNDS: u32 = 3;

    /// Read up to three rounds of headers plus the parent of the earliest possible opener.
    /// Supply (height, timestamp, producer, block id, witness) in ascending order through the tip.
    /// The ledger's last block id ties each credit to the same branch as the validator.
    pub fn new<'a>(
        milestones: &Milestones,
        tip: Tip,
        validators: &ValidatorSet,
        ctx: &ApplyContext<'_>,
        blocks: impl IntoIterator<Item = (u32, u32, [u8; 32], [u8; 32], &'a [u8])>,
    ) -> Self {
        let mut result = Self {
            tip,
            producers: BTreeSet::new(),
        };
        let Ok(rules) = round_rules(milestones, tip.height) else {
            return result;
        };
        let round_of = |height, timestamp| {
            let slot = if rules.is_by_slot() {
                slot_of(timestamp, milestones.at(1).block_time?).ok()?
            } else {
                0
            };
            rules.round_of_block(height, slot).ok()
        };
        let Some(current) = round_of(tip.height, tip.timestamp) else {
            return result;
        };
        let mut previous: Option<Parent> = None;
        let mut opener_parent = None;
        for (height, timestamp, producer, id, witness) in blocks {
            let Some(round) = round_of(height, timestamp) else {
                break;
            };
            if previous.is_none_or(|p| p.round != round) {
                opener_parent = previous;
            }
            previous = Some(Parent { height, round });
            if height <= 1
                || height > tip.height
                || current
                    .checked_sub(round)
                    .is_none_or(|age| age >= Self::ROUNDS)
            {
                continue;
            }
            let Some(record) = validators.get(&Address::from_bytes(producer)) else {
                continue;
            };
            // A rotation's registration height alone does not prove the key had taken effect.
            // A last-block update can wait an extra round, unless that round stayed empty.
            let key = &record.keys.consensus;
            let since = key.since;
            if record.production.last_block != Some(id) {
                continue;
            }
            let same_key = since == 1
                || opener_parent.is_some_and(|parent| {
                    if since <= parent.height && pending_key_due(since, &parent, round) {
                        return true;
                    }
                    // Registration and an update can share the preceding round's last block.
                    // Only in this ambiguous case compare the stored witness with the active key.
                    if since != record.registered || since != parent.height {
                        return false;
                    }
                    let Some(BlockWitness::Signature(signature)) =
                        witness.get(3..).and_then(|b| BlockWitness::signed(b).ok())
                    else {
                        return false;
                    };
                    let message = ctx.scope.message(SigningTag::Block, &id);
                    let kind = InputKind::ConsensusObject;
                    verify(ctx.policy, kind, &key.key, &message, &signature)
                });
            if same_key {
                result.producers.insert(producer);
            }
        }
        result
    }
}
