//! The node-local record of the software versions the validators announce, which feeds the
//! offline rule (`ERR_OFFLINE`, attestation v2). Never consensus.

use std::collections::{BTreeMap, BTreeSet};

use heartwood_transactions::pool_query::{OnlineValidators, VoteProduction};

/// The rounds after which an announcement no longer counts.
pub const EXPIRY_ROUNDS: u32 = 5;

/// One validator's last announcement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionEntry {
    /// The validator's account address.
    pub validator: [u8; 32],
    /// The round of the announcement.
    pub round: u32,
    /// The announced software version.
    pub version: String,
}

/// The build metadata prefix reserved for the signed release in attestation v2.
const RELEASE_MARKER: &str = "+hw.";

fn triple(text: &str) -> bool {
    let number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    text.split('.').count() == 3 && text.split('.').all(number)
}

/// Whether the software version and release have the display syntax of `wire.md`.
fn release_pair(software: &str, release: &str) -> bool {
    let tag = release.strip_prefix('v').unwrap_or(release);
    let mut parts = tag.splitn(2, '-');
    triple(software)
        && parts.next().is_some_and(triple)
        && parts.next().is_none_or(|pre| {
            pre.split('.').all(|part| {
                !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        })
}

/// The signed version text and the exact stamp it carries for status, within the wire limit.
/// An absent, malformed or oversized stamp leaves the software version alone.
pub fn announcement<'a>(base: &str, tag: Option<&'a str>, max: usize) -> (String, Option<&'a str>) {
    let prefix = base.len().saturating_add(RELEASE_MARKER.len());
    match tag {
        Some(tag) if tag.len() <= max.saturating_sub(prefix) && release_pair(base, tag) => {
            (format!("{base}{RELEASE_MARKER}{tag}"), Some(tag))
        }
        _ => (base.to_owned(), None),
    }
}

impl VersionEntry {
    /// Interpret the verified, length-bounded text for display only. Preserve unknown formats.
    pub fn announced_version(&self) -> (&str, Option<&str>) {
        match self.version.split_once(RELEASE_MARKER) {
            Some((version, tag)) if release_pair(version, tag) => (version, Some(tag)),
            _ => (&self.version, None),
        }
    }
}

/// The announcements held, by validator.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ValidatorVersions {
    entries: BTreeMap<[u8; 32], VersionEntry>,
    /// Kept apart from announcements so production can never authorize a revoke.
    production: Option<std::sync::Arc<VoteProduction>>,
    /// The validators seated in the current round or the next, when the node has told the record;
    /// not an announcement, so it is not in [`ValidatorVersions::entries`]. `None`: every
    /// validator is expected online.
    seated: Option<BTreeSet<[u8; 32]>>,
}

impl ValidatorVersions {
    /// An empty record.
    pub fn new() -> ValidatorVersions {
        ValidatorVersions::default()
    }

    /// A record made of `entries`.
    pub fn from_entries(entries: impl IntoIterator<Item = VersionEntry>) -> ValidatorVersions {
        entries.into_iter().fold(Self::new(), |mut record, entry| {
            record.set(entry.validator, entry.round, entry.version);
            record
        })
    }

    /// Every entry, ascending by validator.
    pub fn entries(&self) -> Vec<VersionEntry> {
        self.entries.values().cloned().collect()
    }

    /// The retained announcement for one account, independent of vote production.
    pub fn entry(&self, validator: &[u8; 32]) -> Option<VersionEntry> {
        self.entries.get(validator).cloned()
    }

    /// Tell the record which validators the current round and the next seat: only those are held to
    /// the online rule for a vote. A record that is never told expects every validator.
    pub fn set_seated(&mut self, seats: BTreeSet<[u8; 32]>) {
        self.seated = Some(seats);
        self.production = None;
    }

    /// Replace the seat and production snapshots together after a commit or restart.
    pub fn set_vote_view(&mut self, seats: BTreeSet<[u8; 32]>, production: VoteProduction) {
        self.seated = Some(seats);
        self.production = Some(production.into());
    }

    /// Record the announcement of `validator` in `round`; a later round replaces an earlier one.
    pub fn set(&mut self, validator: [u8; 32], round: u32, version: String) {
        let held = self.entries.get(&validator);
        if held.is_none_or(|e| e.round <= round) {
            let entry = VersionEntry {
                validator,
                round,
                version,
            };
            self.entries.insert(validator, entry);
        }
    }

    /// The version `validator` announced last, if it is held.
    pub fn version(&self, validator: &[u8; 32]) -> Option<&str> {
        self.entries.get(validator).map(|e| e.version.as_str())
    }

    /// Forget the announcements older than [`EXPIRY_ROUNDS`] rounds before `round`.
    pub fn expire(&mut self, round: u32) {
        self.entries
            .retain(|_, e| e.round.saturating_add(EXPIRY_ROUNDS) >= round);
    }
}

/// A validator is online while the record holds an entry for it; the node expires the entries at
/// each round start ([`ValidatorVersions::expire`]).
impl OnlineValidators for ValidatorVersions {
    fn is_online(&self, validator: &[u8; 32]) -> bool {
        self.version(validator).is_some()
    }

    fn vote_production(&self) -> Option<&VoteProduction> {
        self.production.as_deref()
    }

    fn expects_online(&self, account: &[u8; 32]) -> bool {
        self.seated.as_ref().is_none_or(|s| s.contains(account))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_round_replaces_an_earlier_one_and_old_ones_expire() {
        let mut record = ValidatorVersions::new();
        record.set([1; 32], 3, "1.0.0".to_owned());
        record.set([1; 32], 2, "0.9.0".to_owned());
        assert_eq!(record.version(&[1; 32]), Some("1.0.0"));
        record.set([2; 32], 1, "1.0.0".to_owned());
        record.expire(7);
        assert_eq!(record.version(&[2; 32]), None);
        assert_eq!(record.version(&[1; 32]), Some("1.0.0"));
    }

    #[test]
    fn the_seat_set_is_no_announcement_and_survives_a_clone_and_an_expiry() {
        let mut record = ValidatorVersions::new();
        assert!(record.expects_online(&[1; 32]), "a record never told");
        record.set([1; 32], 1, "1.0.0".to_owned());
        record.set_seated(BTreeSet::from([[1; 32], [2; 32]]));
        assert!(record.expects_online(&[2; 32]));
        assert!(!record.expects_online(&[3; 32]));
        assert_eq!(record.entries().len(), 1);
        let copy = record.clone();
        record.expire(100);
        assert!(record.entries().is_empty());
        assert!(!copy.expects_online(&[3; 32]));
        assert!(!record.expects_online(&[3; 32]));
        record.set_seated(BTreeSet::new());
        assert!(!record.expects_online(&[1; 32]));
    }
}
