//! An activation one relay schedules and another does not know, on loopback: the first relay's
//! milestones set a protocol version at a height and it hosts the seated validator; the second
//! has the same chain with milestones that end before that height (an older release). The second
//! counts the seat that announces the activation in its hellos and follows below it; one seat of
//! one is the finality supermajority, so it holds below the activation's height, keeps the hold
//! across a restart of the same software, and follows on, with nothing taken back, once it runs
//! the milestones that know the activation. No devnet, no long run, plain well-formed inputs only.

use std::net::Ipv4Addr;

use heartwood_p2p::NodeServices;
use heartwood_p2p::activation_record::Announced;

use crate::app::api_views::{PeerSource, RelayPeers};
use crate::app::relay::Serving;

use super::{
    Shape, Tree, attach, core_profile, free_port, genesis_shaped, id_at, iso, now_seconds, reach,
    serving_at, tree_shaped, until,
};

/// The height of the activation the first relay schedules.
const AT: u32 = 1_000;

/// The milestone document `text` without its entries at `height`.
fn without_entry(text: &str, height: u32) -> String {
    let mut document: serde_json::Value = serde_json::from_str(text).unwrap();
    let list = document["milestones"].as_array_mut().unwrap();
    list.retain(|entry| entry["height"].as_u64() != Some(u64::from(height)));
    document.to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_relay_without_the_schedule_counts_the_seat_that_announces_it_and_follows_below_it() {
    let epoch = iso(now_seconds() - 1);
    let shape = Shape {
        block_time: Some(4),
        activations: vec![(AT, 2)],
    };
    let (tree_a, _) = tree_shaped("announce-a", &epoch, &shape);
    let (a_ip, b_ip) = (Ipv4Addr::new(127, 0, 0, 41), Ipv4Addr::new(127, 0, 0, 42));
    let (a_port, b_port) = (free_port(a_ip), free_port(b_ip));
    let config_a = core_profile(&tree_a);
    let (a, plan) = serving_at(&config_a, a_ip, a_port).await;
    let forger = attach(plan, &a).await;
    reach(&a, 3).await;

    // B holds the same chain with milestones that do not have the entry at AT.
    let genesis_b = genesis_shaped(1, &epoch, &shape);
    assert_eq!(
        genesis_b.network.genesis_hash,
        tree_a.genesis.network.genesis_hash
    );
    let tree_b = Tree::of("announce-b", genesis_b);
    let older = without_entry(&tree_a.genesis.milestones_text, AT);
    std::fs::write(tree_b.config().join("crypto/milestones.json"), older).unwrap();
    heartwood_cli::node_key::generate(&tree_b.config(), false).unwrap();
    tree_b.peers(&[serde_json::json!({
        "ip": a_ip.to_string(), "port": a_port, "nodeId": a.relay.transport.node_id.to_hex(),
    })]);
    let (b, _) = serving_at(&tree_b.load(), b_ip, b_port).await;

    // A hosts the one seat and announces (AT, 2): B counts that seat, of one.
    let counted = Announced {
        height: AT,
        protocol_version: 2,
        seats: 1,
        of: 1,
    };
    until(
        "B to count the seat that announces the activation",
        30,
        || b.relay.activations.leading(b.view.as_ref()) == Some(counted),
    )
    .await;
    // A schedules the activation itself: nothing it does not know.
    assert_eq!(a.relay.activations.leading(a.view.as_ref()), None);

    // Below AT the announcement changes nothing: B follows A block for block.
    let next = a.handle.committed().tip.height + 2;
    reach(&a, next).await;
    reach(&b, next).await;
    assert_eq!(id_at(&b, next), id_at(&a, next));

    forger.stop().await;
    b.stop(Ok(())).await.expect("a clean stop");
    a.stop(Ok(())).await.expect("a clean stop");
}

/// The height of the activation of the hold test: a few blocks in.
const NEAR: u32 = 6;

/// What `serving`'s API would say of the activation.
fn status_of(serving: &Serving) -> Option<heartwood_api::views::UnknownActivation> {
    RelayPeers {
        monitor: std::sync::Arc::clone(&serving.relay.monitor),
        view: std::sync::Arc::clone(&serving.view),
        hidden: std::sync::Arc::clone(&serving.relay.hidden),
        activations: std::sync::Arc::clone(&serving.relay.activations),
    }
    .unknown_activation()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_relay_holds_below_an_activation_the_seats_announce_keeps_the_hold_and_follows_once_upgraded()
 {
    let epoch = iso(now_seconds() - 1);
    let shape = Shape {
        block_time: Some(4),
        activations: vec![(NEAR, 2)],
    };
    let (tree_a, _) = tree_shaped("hold-a", &epoch, &shape);
    let (a_ip, b_ip) = (Ipv4Addr::new(127, 0, 0, 43), Ipv4Addr::new(127, 0, 0, 44));
    let a_port = free_port(a_ip);
    let config_a = core_profile(&tree_a);
    let (a, plan) = serving_at(&config_a, a_ip, a_port).await;
    let forger = attach(plan, &a).await;

    let tree_b = Tree::of("hold-b", genesis_shaped(1, &epoch, &shape));
    let older = without_entry(&tree_a.genesis.milestones_text, NEAR);
    std::fs::write(tree_b.config().join("crypto/milestones.json"), older).unwrap();
    heartwood_cli::node_key::generate(&tree_b.config(), false).unwrap();
    let to_a = serde_json::json!({
        "ip": a_ip.to_string(), "port": a_port, "nodeId": a.relay.transport.node_id.to_hex(),
    });
    tree_b.peers(std::slice::from_ref(&to_a));
    let (b, _) = serving_at(&tree_b.load(), b_ip, free_port(b_ip)).await;

    // The one seat of one announces it: B holds below NEAR, and only there.
    until("B to hold for the activation", 30, || {
        b.relay.activations.hold_height() == Some(NEAR)
    })
    .await;
    reach(&b, NEAR - 1).await;
    let below = id_at(&b, NEAR - 1);
    assert_eq!(below, id_at(&a, NEAR - 1));
    reach(&a, NEAR + 2).await;
    until("B to see A's tip above the hold", 30, || {
        b.handle.committed().tip.height == NEAR - 1
    })
    .await;
    assert_eq!(
        b.handle.committed().tip.height,
        NEAR - 1,
        "B applies nothing at NEAR"
    );
    // B's forgers would be refused the round at NEAR, and its status says why it is not synced.
    assert!(b.relay.services.forging_held());
    assert!(b.relay.services.holds_after(NEAR - 1));
    let status = status_of(&b).expect("the activation is named");
    assert!(status.upgrade_required);
    assert_eq!(
        (status.height, status.seats, status.of, status.quorum),
        (NEAR, 1, 1, 1)
    );
    // A knows the activation: it holds nothing.
    assert_eq!(a.relay.activations.hold_height(), None);
    b.stop(Ok(())).await.expect("a clean stop");

    // The same software again, with no peer to hear: the kept statements make the hold at once.
    tree_b.peers(&[]);
    let (b, _) = serving_at(&tree_b.load(), b_ip, free_port(b_ip)).await;
    assert_eq!(b.relay.activations.hold_height(), Some(NEAR));
    assert!(status_of(&b).is_some_and(|status| status.upgrade_required));
    assert_eq!(b.handle.committed().tip.height, NEAR - 1);
    b.stop(Ok(())).await.expect("a clean stop");

    // The release that knows the activation: no hold, nothing taken back, and B follows A on.
    std::fs::write(
        tree_b.config().join("crypto/milestones.json"),
        &tree_a.genesis.milestones_text,
    )
    .unwrap();
    tree_b.peers(std::slice::from_ref(&to_a));
    let (b, _) = serving_at(&tree_b.load(), b_ip, free_port(b_ip)).await;
    assert_eq!(b.relay.activations.hold_height(), None);
    assert_eq!(id_at(&b, NEAR - 1), below);
    let next = a.handle.committed().tip.height + 1;
    reach(&a, next).await;
    reach(&b, next).await;
    assert_eq!(id_at(&b, next), id_at(&a, next));
    assert_eq!(id_at(&b, NEAR - 1), below);
    assert!(status_of(&b).is_none_or(|status| !status.upgrade_required));

    forger.stop().await;
    b.stop(Ok(())).await.expect("a clean stop");
    a.stop(Ok(())).await.expect("a clean stop");
}
