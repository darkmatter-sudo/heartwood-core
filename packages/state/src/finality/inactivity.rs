//! A branch-local summary of complete, silent assignments. Each qualifying run
//! has a unique first covering block. Its height is sufficient because the
//! tally and this summary are applied and reverted on the same branch.

use heartwood_crypto::Params;
use heartwood_primitives::Address;

use crate::errors::StateError;
use crate::ledger::Ledger;
use crate::machine::Tip;
use crate::round_state::RoundState;
use crate::slot_rounds::slot_of;
use crate::validators::{Activity, ValidatorStatus};

/// The parent and the roster after recovery and the gated effect.
pub struct Observation<'a> {
    /// Last block before the opener.
    pub tip: &'a Tip,
    /// That block's round, including the canonical production counts.
    pub previous: &'a RoundState,
    /// The new round number.
    pub number: u32,
    /// The assignments after any recovery and pending effect.
    pub seated: &'a [Address],
    /// Applied recovery records restart every seat's observation.
    pub recovery: bool,
    /// The tally before the opener votes.
    pub finalized: u32,
}

impl Observation<'_> {
    /// Advance a continuing seat through the parent round and any empty
    /// rounds in a single step. Once latched, even a success cannot erase
    /// the window while its covering block awaits finality.
    fn advance(
        &self,
        activity: Activity,
        produced: bool,
        last_slot: bool,
        threshold: u32,
    ) -> Result<Activity, StateError> {
        let prev = self.previous.number();
        let number = self.number;
        let pending = match activity {
            Activity::Untracked => return Ok(Activity::Tracking(0)),
            Activity::Pending { through, height } => (through, height),
            Activity::Inactive(_) => {
                return Err(StateError::Invariant(
                    "active seat has an inactivity resignation",
                ));
            }
            Activity::Tracking(_) | Activity::Resumed => {
                let start = match activity {
                    Activity::Tracking(n) if !produced => prev.checked_sub(n),
                    _ => prev.checked_add(1),
                }
                .ok_or(StateError::Invariant("invalid beginning of a silent run"))?;
                let count = number
                    .checked_sub(start)
                    .ok_or(StateError::Invariant("invalid observation round"))?;
                if count < threshold {
                    return Ok(Activity::Tracking(count));
                }
                let through = start
                    .checked_add(threshold)
                    .and_then(|end| end.checked_sub(1))
                    .ok_or(StateError::Invariant("invalid end of a silent run"))?;
                let height = if through == prev && last_slot {
                    self.tip.height
                } else {
                    self.tip
                        .height
                        .checked_add(1)
                        .ok_or(StateError::Invariant("opening height overflows"))?
                };
                (through, height)
            }
        };
        let (through, height) = pending;
        Ok(if height <= self.finalized {
            Activity::Inactive(through)
        } else {
            Activity::Pending { through, height }
        })
    }

    /// Apply the opening transition in the caller's ledger scope. A preview
    /// uses a scratch scope, so the same transition governs pool candidates.
    pub fn apply(
        &self,
        ledger: &mut Ledger,
        params: &Params,
    ) -> Result<Vec<(Address, u32)>, StateError> {
        let Some(threshold) = params.inactivity_rounds else {
            return Ok(Vec::new());
        };
        let time = params
            .block_time
            .ok_or(StateError::Invariant("blockTime is unset"))?;
        let n = u32::try_from(self.previous.seated().len())
            .map_err(|_| StateError::Invariant("too many seats"))?;
        let slot = slot_of(self.tip.timestamp, time)?;
        let last_slot = slot.checked_rem(n) == n.checked_sub(1);
        let mut resigned = Vec::new();
        // The old roster includes departures whose partial runs must be discarded.
        let mut accounts = self.previous.seated().to_vec();
        accounts.extend_from_slice(self.seated);
        accounts.sort_unstable();
        accounts.dedup();
        for account in accounts {
            let record = ledger
                .validators()
                .get(&account)
                .ok_or(StateError::Invariant("seat has no validator"))?;
            if record.status != ValidatorStatus::Active {
                continue;
            }
            let activity = if !self.seated.contains(&account) {
                Activity::Untracked
            } else if self.recovery || !self.previous.seated().contains(&account) {
                Activity::Tracking(0)
            } else {
                self.advance(
                    record.activity,
                    self.previous.produced().contains_key(&account),
                    last_slot,
                    threshold,
                )?
            };
            if record.activity != activity {
                ledger.modify_validator(account, |record| {
                    record.activity = activity;
                    if let Activity::Inactive(through) = activity {
                        record.status = ValidatorStatus::ResignedTemporarily;
                        record.resigned = self
                            .tip
                            .height
                            .checked_add(1)
                            .ok_or(StateError::Invariant("opening height overflows"))?;
                        resigned.push((account, through));
                    }
                    Ok(())
                })?;
            }
        }
        Ok(resigned)
    }
}
