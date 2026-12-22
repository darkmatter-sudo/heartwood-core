//! The builder of finality proofs where an election takes effect before the verifier holds its block
//! final. An elected validator updates its consensus key, so its headers add no votes for the
//! verifier until the update's block is final; an election is recorded about a round later, while
//! another seat misses its slots for two rounds. The node, which counts the updater's headers,
//! makes the election block final and applies its effect; the verifier, with one seat silent and
//! one missing, holds the election block final only after the effect header. It reads the effect
//! first and so never notes the election block final, and a segment that ends while the election is
//! pending in its count is refused (`segment_not_final`): the builder runs such a segment on until
//! the effect header is final too, and answers a target between the election and its effect
//! without the successor extension, since the verifier gives no point there.
//!
//! Every final block is proven from the genesis point, and from trusted points before the election,
//! with and without the extension; the production verifier accepts each proof with the builder's
//! finalizing height and extension. The same at 53 seats, 17 of which miss three rounds, at every
//! ninth block from the election on.
//!
//! Every block is made by the production builders and signed with its producer's valid key, and the
//! processor judges each one; nothing here alters a byte.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

mod common;
mod fin4_chain;
mod lifted;

use std::sync::Arc;

use fin4_chain::{
    Shape, assert_clean, builder, genesis_point, point_at, shaped_chain, stored, verdicts,
};
use lifted::{net_enforced, net_enforced_seats};

/// `extraseat` updates its key in its first slot with a seat, `secondseat` is voted for in the
/// slot after, and one other seat makes no block for the eight slots (two rounds) from there.
fn early_effect() -> Shape {
    Shape {
        last: 70,
        update: Some(0),
        vote: Some(1),
        miss: vec![(0, 0, 8)],
        ..Shape::default()
    }
}

#[test]
fn an_election_whose_effect_comes_before_the_verifier_holds_its_block_final_is_proven() {
    let net = Arc::new(net_enforced(1));
    let blocks = shaped_chain(&net, &early_effect());
    let (_scratch, store, rows, state) = stored(&net, &blocks, "fin4-early-effect");
    assert_eq!(rows.len(), 2, "two elections took effect");
    let b = builder(&net, &store, &state);
    let genesis = genesis_point(&net);
    let all = verdicts(&net, &store, &b, (1, &genesis), 2..=b.finalized);
    assert_clean("from the genesis point", &all);
    assert!(all.accepted > 100, "{all:?}");
    // from trusted blocks before the second election, at every third block after it
    let second = rows[1].election_height;
    let mut points = 0;
    for trusted in (2..second).step_by(3) {
        let Some(point) = point_at(&net, &store, &b, trusted) else {
            continue;
        };
        points += 1;
        let heights = (second..=b.finalized).step_by(3);
        let v = verdicts(&net, &store, &b, (trusted, &point), heights);
        assert_clean(&format!("from block {trusted}"), &v);
        assert!(v.accepted > 0, "from block {trusted}: {v:?}");
    }
    assert!(points > 1, "trusted points before the election: {points}");
}

#[test]
fn the_same_at_53_seats_with_17_seats_missing() {
    let net = Arc::new(net_enforced_seats(53, 1));
    let shape = Shape {
        last: 640,
        update: Some(0),
        vote: Some(1),
        miss: (0..17).map(|place| (place, 0, 159)).collect(),
        ..Shape::default()
    };
    let blocks = shaped_chain(&net, &shape);
    let (_scratch, store, rows, state) = stored(&net, &blocks, "fin4-early-effect-53");
    assert_eq!(rows.len(), 2, "two elections took effect");
    let b = builder(&net, &store, &state);
    let genesis = genesis_point(&net);
    let heights = (rows[1].election_height..=b.finalized).step_by(9);
    let all = verdicts(&net, &store, &b, (1, &genesis), heights);
    assert_clean("53 seats, from the genesis point", &all);
    assert!(all.accepted > 50, "{all:?}");
}
