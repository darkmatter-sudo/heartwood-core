//! Signed slot chains with a scheduled change to the election and inactivity rules.
mod common;
mod fin4_chain;
mod lifted;

use common::{LATE, Net};
use fin4_chain::stored;
use heartwood_blockchain::{RestorePath, restore};
use heartwood_crypto::blocks::decode_block;
use heartwood_crypto::managers::config::election_milestone;
use heartwood_crypto::transactions::{
    Transaction, builders::evidence_transaction, types::Operation,
};
use heartwood_state::digest::csd2;
use heartwood_state::finality::{
    JailView,
    penalties::{Evidence, SignedHeader},
};
use heartwood_state::validators::Activity;
use heartwood_transactions::pool_query::tx_rules;
use lifted::{Lifted, SetHash};

fn scheduled(h: u32) -> Net {
    lifted::net_enforced(24).released(lifted::milestones_enforced_released(
        24,
        &format!(",{}", election_milestone(h)),
    ))
}

fn check_store(net: &Net, chain: &Lifted<'_>, name: &str) {
    let (_scratch, mut store, _, tip) = stored(net, &chain.blocks, name);
    assert_eq!(tip, chain.state);
    let start = restore(&mut store, net, &net.pinned, &net.genesis.bytes).unwrap();
    assert_eq!(start.path, RestorePath::FromRecords);
    assert_eq!(start.state, tip);
    let mut back = start.state;
    let mut expected = tip.clone();
    while back.height() > 1 {
        back.revert_last_block().unwrap();
        expected.revert_last_block().unwrap();
        assert_eq!(csd2(&back).unwrap(), csd2(&expected).unwrap());
    }
    assert_eq!(back, net.genesis_state());
    let mut writer = store.begin().unwrap();
    writer.delete_state().unwrap();
    writer.commit().unwrap();
    let replayed = restore(&mut store, net, &net.pinned, &net.genesis.bytes).unwrap();
    assert_eq!(replayed.path, RestorePath::Replayed);
    assert_eq!(replayed.state, tip);
}

#[test]
fn a_skipped_slot_can_move_the_opening_height_without_moving_the_threshold() {
    for (slots, opener) in [
        (vec![1, 2, 3, 4, 5, 6, 7, 8, 9], 9),
        (vec![1, 2, 3, 4, 5, 8, 9, 10], 7),
        (vec![1, 2, 3, 4, 5, 7, 17, 18], 8),
    ] {
        let net = scheduled(7);
        let mut chain = Lifted::new(&net);
        let mut digests = Vec::new();
        for slot in slots {
            chain.accept(slot, &[]);
            let state = &chain.state;
            let tracked = state
                .ledger()
                .validators()
                .iter()
                .filter(|v| v.activity != Activity::Untracked)
                .count();
            assert_eq!(tracked, if state.height() < opener { 0 } else { 4 });
            digests.push(csd2(state).unwrap().height_digest);
        }
        check_store(&net, &chain, "election-boundary");
        let blocks = chain.blocks;
        let old = net.released(lifted::milestones_enforced(24));
        let mut state = old.genesis_state();
        for (block, digest) in blocks.into_iter().zip(digests) {
            old.process(&mut state, block, LATE).unwrap();
            assert_eq!(
                csd2(&state).unwrap().height_digest == digest,
                state.height() < opener
            );
        }
    }
}

fn pair(net: &Net, chain: &mut Lifted<'_>, slot: u32) -> Transaction<Operation> {
    let header = |bytes: &[u8]| {
        let block = decode_block(bytes, |v, _| v == 1, true).unwrap();
        SignedHeader::new(&block.header, &block.witness).unwrap()
    };
    let other = chain.forge(slot, &[chain.transfer(1, 2, 1)], SetHash::Round);
    let canonical = chain.accept(slot, &[]);
    let object = Evidence::new(header(&canonical), header(&other)).unwrap();
    evidence_transaction(&object.encode(), &tx_rules(net.milestones.at(2))).unwrap()
}

#[test]
fn evidence_uses_the_inclusion_round_even_when_both_pairs_predate_the_change() {
    let net = scheduled(4);
    let mut chain = Lifted::new(&net);
    let first = chain.scheduled(1);
    let second = chain.scheduled(2);
    let before = pair(&net, &mut chain, 1);
    let after = pair(&net, &mut chain, 2);
    chain.accept(3, &[before]); // H is still in round one.
    chain.accept(4, &[after]); // First produced opener at or above H.
    for slot in 5..=18 {
        chain.accept(slot, &[]);
    }
    let rules = chain.state.rules().unwrap();
    for (account, height, end, withheld) in [(first, 4, 216, 129), (second, 5, 207, 130)] {
        let record = rules.penalty(&account).unwrap();
        assert_eq!(
            (
                record.evidence_height,
                record.jail_end,
                record.withheld_until
            ),
            (height, end, withheld)
        );
        assert!(rules.is_jailed(&account, end - 1));
        assert!(!rules.is_jailed(&account, end));
    }
    check_store(&net, &chain, "election-mixed-jails");
}

#[test]
fn an_election_recorded_under_the_prior_cadence_waits_for_its_own_finality() {
    let net = scheduled(5);
    let mut chain = Lifted::new(&net);
    let register = chain.register(0, "extraseat");
    chain.accept(1, &[register]);
    let vote = chain.vote(1, "extraseat");
    chain.accept(2, &[vote]);
    chain.accept(92, &[]); // Round 24.
    let pending = chain.state.rules().unwrap().set_change().pending.unwrap();
    assert_eq!(pending.election_height, 4);
    chain.accept(96, &[]); // H opens round 25.
    assert_eq!(
        chain.state.rules().unwrap().set_change().pending,
        Some(pending)
    );
    for slot in 97..=115 {
        let final_at_parent = chain.state.finalized_height().unwrap();
        chain.accept(slot, &[]);
        if chain.state.set_sequence() == 1 {
            assert!(final_at_parent >= pending.election_height);
            assert_eq!(slot % 4, 0);
            assert!(chain.state.round().seated().contains(&pending.entering));
            break;
        }
        assert_eq!(
            chain.state.rules().unwrap().set_change().pending,
            Some(pending)
        );
    }
    assert_eq!(chain.state.set_sequence(), 1);
    check_store(&net, &chain, "election-pending");
}

#[test]
fn genesis_excludes_only_its_own_round_and_a_fork_can_undo_a_gap() {
    let net = lifted::net_enforced(3).released(lifted::milestones_enforced_with(
        3,
        r#""finality.jailElectionChecks":68,"finality.inactivityRounds":24,"#,
    ));
    let mut chain = Lifted::new(&net);
    chain.accept(100, &[]); // Empty rounds 2..=25, only proven by this block.
    let mut fork = chain.state.clone();
    assert!(fork.ledger().validators().iter().all(|v| v.activity
        == Activity::Pending {
            through: 25,
            height: 2
        }));
    fork.revert_last_block().unwrap();
    let mut alternate = Lifted::new(&net);
    net.process(&mut fork, alternate.accept(96, &[]), LATE)
        .unwrap();
    assert!(
        fork.ledger()
            .validators()
            .iter()
            .all(|v| v.activity == Activity::Tracking(23))
    );
    for slot in 101..=116 {
        chain.accept(slot, &[]);
    }
    assert!(
        chain
            .state
            .ledger()
            .validators()
            .iter()
            .all(|v| v.inactivity_round() == Some(25))
    );
    assert!(chain.state.finalized_height().unwrap() > 2);
    check_store(&net, &chain, "election-genesis-gap");
}

#[test]
fn a_rotated_seat_keeps_its_history_and_evidence_has_departure_priority() {
    let net = scheduled(2);
    let mut chain = Lifted::new(&net);
    let accused = chain.scheduled(1);
    let evidence = pair(&net, &mut chain, 1);
    chain.accept(4, &[evidence]);
    let rotating = chain.scheduled(5);
    let update = chain.rotate(&rotating);
    chain.accept(5, &[update]);
    // The key changes as the chain crosses a gap. No seat produced during
    // the 24 complete rounds (3 through 26) it contains.
    for slot in 104..=115 {
        chain.accept(slot, &[]);
    }
    let rules = chain.state.rules().unwrap();
    assert_eq!(
        rules
            .penalties()
            .history_of(&rotating)
            .unwrap()
            .entries
            .len(),
        1
    );
    assert!(rules.is_jailed(&accused, 29));
    let validators = chain.state.ledger().validators();
    assert_eq!(
        validators.get(&rotating).unwrap().inactivity_round(),
        Some(26)
    );
    assert!(validators.iter().all(|v| v.inactivity_round().is_some()));
    let spare = chain.register(0, "replacement");
    chain.accept(116, &[spare]);
    // Registration in the round-30 opener misses that check. The next
    // check records a departure in round 33 and waits for its finality.
    for slot in 117..=128 {
        chain.accept(slot, &[]);
    }
    let pending = chain.state.rules().unwrap().set_change().pending.unwrap();
    assert_eq!(pending.leaving, accused);
    assert_eq!(pending.election_height, chain.state.height());
    assert_eq!(chain.state.set_sequence(), 0);
    for slot in 129..=144 {
        chain.accept(slot, &[]);
    }
    assert_eq!(chain.state.set_sequence(), 1);
    assert!(!chain.state.round().seated().contains(&accused));
    let inactive = chain.state.ledger().validators().get(&accused).unwrap();
    assert!(inactive.inactivity_round().is_some());
    assert_eq!(
        chain
            .state
            .rules()
            .unwrap()
            .penalty(&accused)
            .unwrap()
            .jail_end,
        207
    );
    check_store(&net, &chain, "election-inactive-jailed");
}

#[test]
fn invalid_activity_cannot_change_status_through_record_encoding() {
    use heartwood_state::persist::{decode_validator, encode_validator};
    let net = scheduled(2);
    let state = net.genesis_state();
    let mut validator = state.ledger().validators().iter().next().unwrap().clone();
    for invalid in [
        Activity::Tracking(24),
        Activity::Inactive(28),
        Activity::Pending {
            through: 25,
            height: 0,
        },
        Activity::Pending {
            through: 24,
            height: 2,
        },
    ] {
        validator.activity = invalid;
        assert!(encode_validator(&validator).is_err());
    }
    validator.activity = Activity::Tracking(23);
    let bytes = encode_validator(&validator).unwrap();
    assert_eq!(
        decode_validator(validator.account, &bytes).unwrap(),
        validator
    );
}
