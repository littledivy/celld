use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
async fn capacity_record_reads_are_bounded_and_parallel() {
    let active = Arc::new(AtomicUsize::new(0));
    let maximum = Arc::new(AtomicUsize::new(0));
    let started = Instant::now();
    let records =
        collect_capacity_records((0..48).map(|index| format!("node-{index}")).collect(), {
            let active = active.clone();
            let maximum = maximum.clone();
            move |node| {
                let active = active.clone();
                let maximum = maximum.clone();
                async move {
                    let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                    maximum.fetch_max(current, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(40)).await;
                    active.fetch_sub(1, Ordering::SeqCst);
                    Ok(Some(node))
                }
            }
        })
        .await
        .unwrap();

    assert_eq!(records.len(), 48);
    assert_eq!(maximum.load(Ordering::SeqCst), CAPACITY_LOOKUP_CONCURRENCY);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "48 delayed reads regressed to a serial scan"
    );
}

#[test]
fn capacity_candidates_drop_ancient_objects_but_keep_a_generous_window() {
    let now = 1_000_000;
    assert!(capacity_object_is_recent(970, now, 10_000));
    assert!(!capacity_object_is_recent(900, now, 10_000));
}

#[test]
fn capacity_reservations_spread_a_burst_across_equal_peers() {
    let mut cache = CapacityPeerCache {
        refreshed_at: Some(Instant::now()),
        peers: ["a", "b", "c"]
            .into_iter()
            .map(|node| NodeRec {
                node: node.to_string(),
                expires_ms: now_ms() + 10_000,
                addr: format!("{node}:8080"),
                probe_public_key: String::new(),
                peer_protocol: 2,
                ownership_index_generation: String::new(),
                load: NodeLoad {
                    sampled_ms: now_ms(),
                    resident_cells: 100,
                    ..NodeLoad::default()
                },
            })
            .collect(),
        reservations: HashMap::new(),
    };

    let selected: Vec<_> = (0..6)
        .map(|_| {
            select_capacity_peer(&mut cache, "local", None, now_ms())
                .unwrap()
                .node
        })
        .collect();
    assert_eq!(selected, ["a", "b", "c", "a", "b", "c"]);
}
