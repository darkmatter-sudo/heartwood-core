//! The record of announced activations: what counts, how often, and what replaces a statement.

use super::*;

const A: (u32, u16) = (36_000, 3);
const OWN: Own = Own {
    protocol: 2,
    next: None,
};

fn id(n: u16) -> NodeId {
    let mut bytes = [0u8; 32];
    bytes[..2].copy_from_slice(&n.to_be_bytes());
    NodeId(bytes)
}

fn validator(n: u16) -> Address {
    let mut bytes = [0u8; 32];
    bytes[..2].copy_from_slice(&n.to_be_bytes());
    Address::from_bytes(bytes)
}

fn hello(node: NodeId, protocol: u16, next: Option<(u32, u16)>) -> Hello {
    Hello {
        chain_id: 27_668,
        genesis_hash: [0xbf; 32],
        protocol_version: protocol,
        next,
        node_id: node.0,
        validator: None,
        p2p_port: 27_668,
        api_port: 0,
        indexer_port: 0,
        version: "0.2.0".to_owned(),
    }
}

/// `seats` validators, each running its own relay (node id `n` for validator `n`).
fn own_relays(seats: u16) -> Vec<SeatKeys> {
    (0..seats).map(|n| (validator(n), vec![id(n)])).collect()
}

fn nothing_known(_: u32, _: u16) -> bool {
    false
}

fn count(record: &ActivationRecord, seated: &[SeatKeys]) -> Vec<Announced> {
    record.tally(OWN, seated, 53, &nothing_known)
}

#[test]
fn each_seated_validator_whose_relay_announces_counts_once() {
    let seated = own_relays(53);
    let record = ActivationRecord::new();
    for n in 0..20 {
        record.note(id(n), &hello(id(n), 2, Some(A)), &seated, OWN);
    }
    // The same relay twice is the same seat.
    record.note(id(3), &hello(id(3), 2, Some(A)), &seated, OWN);
    assert_eq!(
        count(&record, &seated),
        [Announced {
            height: 36_000,
            protocol_version: 3,
            seats: 20,
            of: 53
        }]
    );
}

#[test]
fn a_relay_that_hosts_several_validators_counts_each_of_them() {
    // Validators 0 to 9 registered the one node key of a relay that hosts them all.
    let mut seated: Vec<SeatKeys> = (0..10).map(|n| (validator(n), vec![id(100)])).collect();
    seated.extend((10..53).map(|n| (validator(n), vec![id(n)])));
    let record = ActivationRecord::new();
    record.note(id(100), &hello(id(100), 2, Some(A)), &seated, OWN);
    assert_eq!(count(&record, &seated)[0].seats, 10);
}

#[test]
fn a_key_no_seated_validator_registered_counts_for_nothing_and_is_not_kept() {
    let seated = own_relays(53);
    let record = ActivationRecord::new();
    for n in 1_000..1_100 {
        record.note(id(n), &hello(id(n), 2, Some(A)), &seated, OWN);
    }
    assert!(count(&record, &seated).is_empty());
    assert_eq!(record.stated(id(1_000)), None);
    // A validator that is no longer seated no longer counts, though its statement is kept.
    record.note(id(7), &hello(id(7), 2, Some(A)), &seated, OWN);
    assert_eq!(count(&record, &own_relays(5)), []);
    assert_eq!(count(&record, &seated)[0].seats, 1);
}

#[test]
fn a_hello_that_names_another_node_than_the_authenticated_key_is_ignored() {
    let seated = own_relays(53);
    let record = ActivationRecord::new();
    // The hello names node 1, the transport authenticated node 2.
    record.note(id(2), &hello(id(1), 2, Some(A)), &seated, OWN);
    assert!(count(&record, &seated).is_empty());
    assert_eq!(record.stated(id(1)), None);
    assert_eq!(record.stated(id(2)), None);
}

#[test]
fn a_known_activation_or_one_at_or_below_the_own_protocol_is_not_counted() {
    let seated = own_relays(53);
    let record = ActivationRecord::new();
    record.note(id(0), &hello(id(0), 2, Some(A)), &seated, OWN);
    record.note(id(1), &hello(id(1), 2, Some((40_000, 2))), &seated, OWN);
    // The node's milestones schedule A.
    let known = |height: u32, version: u16| (height, version) == A;
    assert!(record.tally(OWN, &seated, 53, &known).is_empty());
    // The node announces A itself.
    let announcing = Own {
        protocol: 2,
        next: Some(A),
    };
    assert!(
        record
            .tally(announcing, &seated, 53, &nothing_known)
            .is_empty()
    );
    // The node already runs version 3.
    let crossed = Own {
        protocol: 3,
        next: None,
    };
    assert!(
        record
            .tally(crossed, &seated, 53, &nothing_known)
            .is_empty()
    );
    assert_eq!(count(&record, &seated)[0].seats, 1);
}

#[test]
fn a_peer_that_has_crossed_counts_toward_the_activation_of_its_version() {
    let seated = own_relays(53);
    let record = ActivationRecord::new();
    record.note(id(0), &hello(id(0), 2, Some(A)), &seated, OWN);
    // Peers that already run version 3 (refused as incompatible_protocol) count toward A.
    for n in 1..5 {
        record.note(id(n), &hello(id(n), 3, None), &seated, OWN);
    }
    assert_eq!(count(&record, &seated)[0].seats, 5);
    // Crossed peers alone name no height: nothing to count toward.
    let alone = ActivationRecord::new();
    alone.note(id(1), &hello(id(1), 3, None), &seated, OWN);
    assert!(count(&alone, &seated).is_empty());
}

#[test]
fn a_later_hello_of_the_same_key_replaces_what_it_stated() {
    let seated = own_relays(53);
    let record = ActivationRecord::new();
    for n in 0..3 {
        record.note(id(n), &hello(id(n), 2, Some(A)), &seated, OWN);
    }
    assert_eq!(count(&record, &seated)[0].seats, 3);
    // A corrected release moves the activation: node 0 now announces another height.
    record.note(id(0), &hello(id(0), 2, Some((37_000, 3))), &seated, OWN);
    // Node 1 announces nothing any more.
    record.note(id(1), &hello(id(1), 2, None), &seated, OWN);
    let found = count(&record, &seated);
    assert_eq!(
        found
            .iter()
            .map(|a| (a.height, a.seats))
            .collect::<Vec<_>>(),
        [(36_000, 1), (37_000, 1)]
    );
}

#[test]
fn the_activation_most_seats_announce_comes_first() {
    let seated = own_relays(53);
    let record = ActivationRecord::new();
    record.note(id(0), &hello(id(0), 2, Some((30_000, 3))), &seated, OWN);
    for n in 1..4 {
        record.note(id(n), &hello(id(n), 2, Some(A)), &seated, OWN);
    }
    let found = count(&record, &seated);
    assert_eq!((found[0].height, found[0].seats), (36_000, 3));
    assert_eq!((found[1].height, found[1].seats), (30_000, 1));
}

/// The finality supermajority of `seats`, as the node gives the record.
fn supermajority(seats: u32) -> u32 {
    seats * 2 / 3 + 1
}

#[test]
fn the_hold_needs_the_supermajority_of_the_seats_and_no_fewer() {
    let seated = own_relays(53);
    let record = ActivationRecord::holding(supermajority);
    for n in 0..35 {
        record.note(id(n), &hello(id(n), 2, Some(A)), &seated, OWN);
    }
    // 35 of 53 seats: a count, no hold.
    assert_eq!(holding(&count(&record, &seated), supermajority), None);
    record.note(id(35), &hello(id(35), 2, Some(A)), &seated, OWN);
    let hold = holding(&count(&record, &seated), supermajority).expect("36 of 53 hold");
    assert_eq!(
        (hold.height(), hold.quorum, hold.announced.seats),
        (36_000, 36, 36)
    );
    // Peers that have crossed count toward it too.
    let crossed = ActivationRecord::holding(supermajority);
    crossed.note(id(0), &hello(id(0), 2, Some(A)), &seated, OWN);
    for n in 1..36 {
        crossed.note(id(n), &hello(id(n), 3, None), &seated, OWN);
    }
    assert!(holding(&count(&crossed, &seated), supermajority).is_some());
}

#[test]
fn many_peers_of_a_few_seats_never_make_a_hold() {
    // 35 seated validators share the node key of one relay; thousands of unregistered keys and
    // every unseated validator announce the same activation as well.
    let mut seated: Vec<SeatKeys> = (0..35).map(|n| (validator(n), vec![id(500)])).collect();
    seated.extend((35..53).map(|n| (validator(n), vec![id(n)])));
    let record = ActivationRecord::holding(supermajority);
    record.note(id(500), &hello(id(500), 2, Some(A)), &seated, OWN);
    for n in 1_000..3_000 {
        record.note(id(n), &hello(id(n), 2, Some(A)), &seated, OWN);
    }
    let found = count(&record, &seated);
    assert_eq!(found[0].seats, 35);
    assert_eq!(holding(&found, supermajority), None);
    assert!(
        record.entries().len() <= 1,
        "unregistered keys are not kept"
    );
}

#[test]
fn a_statement_that_announces_nothing_unknown_is_not_kept_and_the_hold_falls_with_the_count() {
    let seated = own_relays(53);
    let record = ActivationRecord::holding(supermajority);
    for n in 0..36 {
        assert!(record.note(id(n), &hello(id(n), 2, Some(A)), &seated, OWN));
    }
    // The same statement again changes nothing.
    assert!(!record.note(id(0), &hello(id(0), 2, Some(A)), &seated, OWN));
    assert!(holding(&count(&record, &seated), supermajority).is_some());
    // One seat stops announcing it (a corrected release): its statement goes, and 35 do not hold.
    assert!(record.note(id(0), &hello(id(0), 2, None), &seated, OWN));
    assert_eq!(record.stated(id(0)), None);
    assert_eq!(holding(&count(&record, &seated), supermajority), None);
}

#[test]
fn the_lowest_activation_that_reaches_the_quorum_holds() {
    let found = [
        Announced {
            height: 40_000,
            protocol_version: 3,
            seats: 53,
            of: 53,
        },
        Announced {
            height: 36_000,
            protocol_version: 3,
            seats: 40,
            of: 53,
        },
        Announced {
            height: 30_000,
            protocol_version: 3,
            seats: 20,
            of: 53,
        },
    ];
    assert_eq!(
        holding(&found, supermajority).map(|hold| hold.height()),
        Some(36_000)
    );
    // A one-seat network holds on its one seat.
    let one = [Announced {
        height: 9,
        protocol_version: 2,
        seats: 1,
        of: 1,
    }];
    assert!(holding(&one, supermajority).is_some());
}

#[test]
fn the_statements_come_back_as_they_were_kept() {
    let seated = own_relays(53);
    let record = ActivationRecord::holding(supermajority);
    for n in 0..40 {
        record.note(id(n), &hello(id(n), 2, Some(A)), &seated, OWN);
    }
    let kept = record.entries();
    let again = ActivationRecord::holding(supermajority);
    again.restore(kept.clone());
    assert_eq!(again.entries(), kept);
    assert_eq!(count(&again, &seated), count(&record, &seated));
}

#[test]
fn a_hold_stops_the_block_at_its_height_and_none_below() {
    let record = ActivationRecord::holding(supermajority);
    assert!(!record.holds_after(35_999));
    *record.hold.lock().unwrap() = Some(Hold {
        announced: Announced {
            height: 36_000,
            protocol_version: 3,
            seats: 36,
            of: 53,
        },
        quorum: 36,
    });
    assert!(
        !record.holds_after(35_998),
        "the block at 35,999 is applied"
    );
    assert!(record.holds_after(35_999), "the block at 36,000 is not");
    assert!(record.holds_after(36_002), "nor any above it");
    assert_eq!(record.hold_height(), Some(36_000));
    // A record without a quorum counts and never holds.
    assert_eq!(ActivationRecord::new().hold(), None);
}

#[test]
fn a_seat_that_crossed_the_activation_it_announced_still_names_it() {
    let seated = own_relays(53);
    let record = ActivationRecord::holding(supermajority);
    for n in 0..36 {
        record.note(id(n), &hello(id(n), 2, Some(A)), &seated, OWN);
    }
    // Every one of them crosses: their hellos name no next activation any more.
    for n in 0..36 {
        record.note(id(n), &hello(id(n), 3, None), &seated, OWN);
    }
    let hold = holding(&count(&record, &seated), supermajority).expect("the hold stays");
    assert_eq!(hold.height(), A.0);
    // A peer that goes back to an older version does not keep it.
    record.note(id(0), &hello(id(0), 2, None), &seated, OWN);
    assert_eq!(record.stated(id(0)), None);
}
