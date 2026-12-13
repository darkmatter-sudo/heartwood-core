//! Vote and revoke admission use the same attestation record. Only a vote can also
//! use recent production by the validator with its active key.

mod common;

use std::collections::BTreeSet;

use common::*;
use heartwood_crypto::transactions::types::ResignKind;
use heartwood_pool::PoolCode;

#[test]
fn a_vote_for_an_unattested_validator_is_refused_and_then_admitted() {
    let mut world = World::new();
    let (v, w, b) = (Actor::new(), Actor::new(), Actor::new());
    world.register_validator(&v, "vera", &key(), &key());
    world.register_validator(&w, "wolf", &key(), &key());
    world.activate(&b, 100 * ONE_ROOT);
    let dir = TempDir::new("offline-vote");
    let mut pool = pool_in(&dir, |_| {});

    let vote = world.tx(&b, 2, &|builder| {
        builder.vote(&[("vera", 10_000)]).expect("a vote")
    });
    let refused = post(&mut pool, &mut world, &vote).expect_err("vera is not shown online");
    assert_eq!(refused.refusal.code, PoolCode::Offline);
    assert_eq!(refused.refusal.reason, "validator_offline");
    assert!(!refused.refusal.attributable);
    assert_eq!(pool.size(), 0);

    // An attestation of round 7 arrives: the same vote, unchanged, is admitted.
    world.online.set(v.bytes(), 7, "0.1.0".to_owned());
    post(&mut pool, &mut world, &vote).expect("vera is online");

    // The record is by validator: a vote that names a second validator is refused for that one.
    let two = world.tx(&b, 3, &|builder| {
        builder
            .vote(&[("vera", 5_000), ("wolf", 5_000)])
            .expect("a vote")
    });
    assert_eq!(
        reason(&post(&mut pool, &mut world, &two)),
        Some("validator_offline")
    );
    world.online.set(w.bytes(), 7, "0.1.0".to_owned());
    post(&mut pool, &mut world, &two).expect("both are online");

    // The entries expire five rounds on: round 7 still counts at round 12, not at round 13.
    let dir = TempDir::new("offline-expiry");
    let mut pool = pool_in(&dir, |_| {});
    let vote = world.tx(&b, 2, &|builder| {
        builder.vote(&[("vera", 10_000)]).expect("a vote")
    });
    world.online.expire(12);
    let id = post(&mut pool, &mut world, &vote).expect("round 7 plus five is round 12");
    pool.flush().expect("flush");
    assert!(!pool.contains(&id));
    world.online.expire(13);
    assert_eq!(
        reason(&post(&mut pool, &mut world, &vote)),
        Some("validator_offline")
    );
}

#[test]
fn a_resigned_validator_needs_no_attestation_to_be_voted_for_and_a_revoke_does() {
    let mut world = World::new();
    let (v, w, b) = (Actor::new(), Actor::new(), Actor::new());
    world.register_validator(&v, "vera", &key(), &key());
    world.register_validator(&w, "wolf", &key(), &key());
    world.activate(&b, 100 * ONE_ROOT);
    let resign = world.make(v.address, 2, &[(0, &v.secret)], Some(0), &|builder| {
        builder
            .validator_resign(ResignKind::Temporary)
            .expect("a resignation")
    });
    world.confirm(&resign).expect("a temporary resignation");
    let dir = TempDir::new("offline-resigned");
    let mut pool = pool_in(&dir, |_| {});

    // Nothing is attested, and the validator has resigned: a vote for it is not the offline rule's.
    let vote = world.tx(&b, 2, &|builder| {
        builder.vote(&[("vera", 10_000)]).expect("a vote")
    });
    post(&mut pool, &mut world, &vote).expect("a resigned validator is not asked to be online");

    // A revoke after the delay is the validator's own transaction and needs its node online.
    world.advance(6);
    let revoke = world.make(v.address, 3, &[(0, &v.secret)], Some(0), &|builder| {
        builder
            .validator_resign(ResignKind::Revoke)
            .expect("a revocation")
    });
    let refused =
        post(&mut pool, &mut world, &revoke).expect_err("vera's node is not shown online");
    assert_eq!(refused.refusal.code, PoolCode::Offline);
    assert!(!refused.refusal.attributable);
    world.online.set(v.bytes(), 9, "0.1.0".to_owned());
    post(&mut pool, &mut world, &revoke).expect("vera is online");
}

#[test]
fn without_a_seat_set_every_validator_is_expected_online() {
    // A record never told which validators are seated keeps the earlier rule (the first test).
    let mut world = World::new();
    let (v, b) = (Actor::new(), Actor::new());
    world.register_validator(&v, "vera", &key(), &key());
    world.activate(&b, 100 * ONE_ROOT);
    let dir = TempDir::new("offline-no-seats");
    let mut pool = pool_in(&dir, |_| {});
    let vote = world.tx(&b, world.nonce(b.address) + 1, &|builder| {
        builder.vote(&[("vera", 10_000)]).expect("a vote")
    });
    assert_eq!(
        reason(&post(&mut pool, &mut world, &vote)),
        Some("validator_offline")
    );
}

#[test]
fn a_vote_for_a_validator_no_round_seats_needs_no_attestation() {
    let mut world = World::new();
    let (v, w, b) = (Actor::new(), Actor::new(), Actor::new());
    world.register_validator(&v, "vera", &key(), &key());
    world.register_validator(&w, "wolf", &key(), &key());
    world.activate(&b, 100 * ONE_ROOT);
    // Vera is seated; wolf waits for a seat. Neither shows an attestation.
    world.online.set_seated(BTreeSet::from([v.bytes()]));
    let dir = TempDir::new("offline-unseated");
    let mut pool = pool_in(&dir, |_| {});

    let waiting_nonce = world.nonce(b.address) + 1;
    let waiting = world.tx(&b, waiting_nonce, &|builder| {
        builder.vote(&[("wolf", 10_000)]).expect("a vote")
    });
    post(&mut pool, &mut world, &waiting).expect("a validator no round seats is not judged");

    // A seated validator that is silent is still refused, and so is a vote that names it with others.
    let next_nonce = waiting_nonce + 1;
    let seated = world.tx(&b, next_nonce, &|builder| {
        builder.vote(&[("vera", 10_000)]).expect("a vote")
    });
    let refused = post(&mut pool, &mut world, &seated).expect_err("vera is seated and silent");
    assert_eq!(refused.refusal.code, PoolCode::Offline);
    assert_eq!(refused.refusal.reason, "validator_offline");
    let both = world.tx(&b, next_nonce, &|builder| {
        builder
            .vote(&[("wolf", 5_000), ("vera", 5_000)])
            .expect("a vote")
    });
    assert_eq!(
        reason(&post(&mut pool, &mut world, &both)),
        Some("validator_offline")
    );

    // Once vera attests, the same votes are admitted.
    world.online.set(v.bytes(), 7, "0.1.0".to_owned());
    post(&mut pool, &mut world, &both).expect("vera is online, wolf is not judged");
}

#[test]
fn a_revoke_needs_the_senders_attestation_whether_or_not_it_is_seated() {
    let mut world = World::new();
    let (v, w, b) = (Actor::new(), Actor::new(), Actor::new());
    world.register_validator(&v, "vera", &key(), &key());
    world.register_validator(&w, "wolf", &key(), &key());
    world.activate(&b, 100 * ONE_ROOT);
    let resign_nonce = world.nonce(v.address) + 1;
    let resign = world.make(
        v.address,
        resign_nonce,
        &[(0, &v.secret)],
        Some(0),
        &|builder| {
            builder
                .validator_resign(ResignKind::Temporary)
                .expect("a resignation")
        },
    );
    world.confirm(&resign).expect("a temporary resignation");
    // The seat set names nobody: vera is not expected for a vote, a revoke still needs its node.
    world.online.set_seated(BTreeSet::new());
    let dir = TempDir::new("offline-revoke");
    let mut pool = pool_in(&dir, |_| {});
    world.advance(6);
    let revoke_nonce = world.nonce(v.address) + 1;
    let revoke = world.make(
        v.address,
        revoke_nonce,
        &[(0, &v.secret)],
        Some(0),
        &|builder| {
            builder
                .validator_resign(ResignKind::Revoke)
                .expect("a revocation")
        },
    );
    let refused = post(&mut pool, &mut world, &revoke).expect_err("vera is not shown online");
    assert_eq!(refused.refusal.code, PoolCode::Offline);
    world.online.set(v.bytes(), 9, "0.1.0".to_owned());
    post(&mut pool, &mut world, &revoke).expect("vera is online");
}

#[test]
fn a_recent_producer_cannot_revoke_without_an_attestation() {
    use heartwood_crypto::blocks::BlockId;
    use heartwood_state::machine::Tip;
    use heartwood_transactions::pool_query::{OnlineValidators, VoteProduction};

    let mut world = World::new();
    let validator = Actor::new();
    world.register_validator(&validator, "vera", &key(), &key());
    world.register_validator(&Actor::new(), "wolf", &key(), &key());
    let resign = world.tx(&validator, world.nonce(validator.address) + 1, &|b| {
        b.validator_resign(ResignKind::Temporary).unwrap()
    });
    world.confirm(&resign).unwrap();
    world.advance(6);
    let tip = Tip {
        height: world.tip,
        timestamp: 144,
        id: BlockId::from_bytes([3; 32]),
    };
    world
        .ledger
        .modify_validator(validator.address, |v| {
            v.production.last_block = Some(*tip.id.as_bytes());
            Ok(())
        })
        .unwrap();
    let proof = VoteProduction::new(
        world.milestones,
        tip,
        world.ledger.validators(),
        &world.apply_ctx(),
        [
            (tip.height - 1, tip.timestamp - 8, [1; 32], [2; 32], &[][..]),
            (
                tip.height,
                tip.timestamp,
                validator.bytes(),
                *tip.id.as_bytes(),
                &[][..],
            ),
        ],
    );
    world
        .online
        .set_vote_view(BTreeSet::from([validator.bytes()]), proof);
    assert!(world.online.entries().is_empty());
    assert!(!world.online.is_online(&validator.bytes()));
    let dir = TempDir::new("revoke-producer");
    let mut pool = pool_in(&dir, |_| {});
    let revoke = world.tx(&validator, world.nonce(validator.address) + 1, &|b| {
        b.validator_resign(ResignKind::Revoke).unwrap()
    });
    assert_eq!(
        reason(&post(&mut pool, &mut world, &revoke)),
        Some("validator_offline")
    );
    world
        .online
        .set(validator.bytes(), tip.height, "0.2.0".into());
    post(&mut pool, &mut world, &revoke).unwrap();
}

#[test]
fn slot_gaps_age_production_and_a_rotation_must_have_taken_effect() {
    use heartwood_crypto::{Milestones, blocks::BlockId};
    use heartwood_primitives::Hrp;
    use heartwood_state::machine::Tip;
    use heartwood_transactions::pool_query::{OnlineValidators, VoteProduction};

    let mut world = World::new();
    let validator = Actor::new();
    world.register_validator(&validator, "vera", &key(), &key());
    let text = MILESTONES.replace(
        "\"activeValidators\": 1",
        "\"activeValidators\": 4, \"finality.roundsBySlot\": true, \"finality.fieldsFrom\": true",
    );
    let settings = Milestones::load(&text, Hrp::Tice).unwrap();
    let mut check = |since, produced: u32, current: u32, id, want_offline| {
        world
            .ledger
            .modify_validator(validator.address, |v| {
                v.production.last_block = Some([9; 32]);
                v.keys.consensus.since = since;
                Ok(())
            })
            .unwrap();
        let tip = Tip {
            height: 16,
            timestamp: current * 8,
            id: BlockId::from_bytes([10; 32]),
        };
        let rows = [
            (14, 15 * 8, [1; 32], [8; 32], &[][..]),
            (15, produced * 8, validator.bytes(), [id; 32], &[][..]),
            (16, tip.timestamp, [2; 32], *tip.id.as_bytes(), &[][..]),
        ];
        let records = world.ledger.validators();
        let v = records.get(&validator.address).unwrap();
        let production = VoteProduction::new(&settings, tip, records, &world.apply_ctx(), rows);
        world
            .online
            .set_vote_view(BTreeSet::from([validator.bytes()]), production);
        assert!(world.online.entry(&validator.bytes()).is_none());
        assert_eq!(
            world.online.vote_offline_at(tip.id.as_bytes(), v),
            Some(want_offline)
        );
    };
    // The parent at slot 15 ends round 4. Slots 16, 20, 24 and 28 open rounds 5 through 8.
    check(11, 16, 24, 9, false);
    check(11, 16, 28, 9, true);
    check(11, 16, 24, 7, true); // another branch's block
    check(13, 16, 24, 9, false); // update before the parent
    check(14, 16, 24, 9, true); // last-block update still pending in round 5
    check(14, 20, 24, 9, false); // a whole empty round passed before production
    check(15, 16, 24, 9, true); // block carrying the update used the old key
}

#[test]
fn a_registration_and_an_update_in_the_same_block_use_the_actual_signer() {
    use heartwood_crypto::blocks::{BlockId, BlockWitness, encode_block_witness};
    use heartwood_primitives::{SigningTag, sign};
    use heartwood_state::machine::Tip;
    use heartwood_transactions::pool_query::{OnlineValidators, VoteProduction};

    let mut world = World::new();
    let actor = Actor::new();
    let active = key();
    world.register_validator(&actor, "vera", &active, &key());
    let h = world.tip;
    world
        .ledger
        .modify_validator(actor.address, |v| {
            v.production.last_block = Some([4; 32]);
            Ok(())
        })
        .unwrap();
    let tip = Tip {
        height: h + 2,
        timestamp: 104,
        id: BlockId::from_bytes([5; 32]),
    };
    let records = world.ledger.validators();
    let v = records.get(&actor.address).unwrap();
    assert_eq!(v.registered, h);
    assert_eq!(v.keys.consensus.since, h);
    // One seat per round. A replacement requested at h activates at h + 2. Its
    // registration height alone cannot identify the signer of block h + 1.
    for (signer, offline) in [(&active, false), (&key(), true)] {
        let message = world.scope.message(SigningTag::Block, &[4; 32]);
        let witness =
            encode_block_witness(&BlockWitness::Signature(sign(signer, &message).unwrap()));
        let blocks = [
            (h, 88, [1; 32], [3; 32], &[][..]),
            (h + 1, 96, actor.bytes(), [4; 32], witness.as_slice()),
            (h + 2, 104, [1; 32], [5; 32], &[][..]),
        ];
        let proof = VoteProduction::new(world.milestones, tip, records, &world.apply_ctx(), blocks);
        world
            .online
            .set_vote_view(BTreeSet::from([actor.bytes()]), proof);
        assert_eq!(world.online.vote_offline(v), offline);
    }
}

#[test]
fn an_inactivity_preview_does_not_change_the_offline_check_before_commit() {
    use heartwood_crypto::blocks::BlockId;
    use heartwood_state::machine::Tip;
    use heartwood_state::validators::{Activity, ValidatorStatus};
    use heartwood_transactions::pool_query::{OnlineValidators, VoteProduction};

    let mut world = World::new();
    let actor = Actor::new();
    world.register_validator(&actor, "vera", &key(), &key());
    let records = world.ledger.validators();
    let tip = Tip {
        height: 40,
        timestamp: 320,
        id: BlockId::from_bytes([7; 32]),
    };
    let proof = VoteProduction::new(world.milestones, tip, records, &world.apply_ctx(), []);
    world
        .online
        .set_vote_view(BTreeSet::from([actor.bytes()]), proof);
    let mut v = records.get(&actor.address).unwrap().clone();
    assert!(world.online.vote_offline(&v));
    v.status = ValidatorStatus::ResignedTemporarily;
    v.activity = Activity::Inactive(35);
    v.resigned = 41;
    assert!(world.online.vote_offline(&v));
    v.resigned = 40;
    assert!(!world.online.vote_offline(&v));
}
