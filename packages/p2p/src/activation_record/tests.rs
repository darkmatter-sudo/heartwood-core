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
        record.note(id(n), &hello(id(n), 2, Some(A)), &seated);
    }
    // The same relay twice is the same seat.
    record.note(id(3), &hello(id(3), 2, Some(A)), &seated);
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
    record.note(id(100), &hello(id(100), 2, Some(A)), &seated);
    assert_eq!(count(&record, &seated)[0].seats, 10);
}

#[test]
fn a_key_no_seated_validator_registered_counts_for_nothing_and_is_not_kept() {
    let seated = own_relays(53);
    let record = ActivationRecord::new();
    for n in 1_000..1_100 {
        record.note(id(n), &hello(id(n), 2, Some(A)), &seated);
    }
    assert!(count(&record, &seated).is_empty());
    assert_eq!(record.stated(id(1_000)), None);
    // A validator that is no longer seated no longer counts, though its statement is kept.
    record.note(id(7), &hello(id(7), 2, Some(A)), &seated);
    assert_eq!(count(&record, &own_relays(5)), []);
    assert_eq!(count(&record, &seated)[0].seats, 1);
}

#[test]
fn a_hello_that_names_another_node_than_the_authenticated_key_is_ignored() {
    let seated = own_relays(53);
    let record = ActivationRecord::new();
    // The hello names node 1, the transport authenticated node 2.
    record.note(id(2), &hello(id(1), 2, Some(A)), &seated);
    assert!(count(&record, &seated).is_empty());
    assert_eq!(record.stated(id(1)), None);
    assert_eq!(record.stated(id(2)), None);
}

#[test]
fn a_known_activation_or_one_at_or_below_the_own_protocol_is_not_counted() {
    let seated = own_relays(53);
    let record = ActivationRecord::new();
    record.note(id(0), &hello(id(0), 2, Some(A)), &seated);
    record.note(id(1), &hello(id(1), 2, Some((40_000, 2))), &seated);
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
    record.note(id(0), &hello(id(0), 2, Some(A)), &seated);
    // Peers that already run version 3 (refused as incompatible_protocol) count toward A.
    for n in 1..5 {
        record.note(id(n), &hello(id(n), 3, None), &seated);
    }
    assert_eq!(count(&record, &seated)[0].seats, 5);
    // Crossed peers alone name no height: nothing to count toward.
    let alone = ActivationRecord::new();
    alone.note(id(1), &hello(id(1), 3, None), &seated);
    assert!(count(&alone, &seated).is_empty());
}

#[test]
fn a_later_hello_of_the_same_key_replaces_what_it_stated() {
    let seated = own_relays(53);
    let record = ActivationRecord::new();
    for n in 0..3 {
        record.note(id(n), &hello(id(n), 2, Some(A)), &seated);
    }
    assert_eq!(count(&record, &seated)[0].seats, 3);
    // A corrected release moves the activation: node 0 now announces another height.
    record.note(id(0), &hello(id(0), 2, Some((37_000, 3))), &seated);
    // Node 1 announces nothing any more.
    record.note(id(1), &hello(id(1), 2, None), &seated);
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
    record.note(id(0), &hello(id(0), 2, Some((30_000, 3))), &seated);
    for n in 1..4 {
        record.note(id(n), &hello(id(n), 2, Some(A)), &seated);
    }
    let found = count(&record, &seated);
    assert_eq!((found[0].height, found[0].seats), (36_000, 3));
    assert_eq!((found[1].height, found[1].seats), (30_000, 1));
}
