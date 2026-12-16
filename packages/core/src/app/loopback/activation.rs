//! An activation one relay schedules and another does not know, on loopback: the first relay's
//! milestones set a protocol version at a height far ahead and it hosts the seated validator; the
//! second has the same chain with milestones that end before that height (an older release). The
//! second counts the seat that announces the activation in its hellos; nothing else changes below
//! that height. No devnet, no long run, plain well-formed inputs only.

use std::net::Ipv4Addr;

use heartwood_p2p::activation_record::Announced;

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
