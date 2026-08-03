use celld_logic::dead_node_reconciliation::{
    node_record_is_dead, parse_marker_key, retry_delay_ms,
};

#[test]
fn retries_back_off_and_saturate() {
    assert_eq!(retry_delay_ms(1_000, 1), 1_000);
    assert_eq!(retry_delay_ms(1_000, 2), 2_000);
    assert_eq!(retry_delay_ms(1_000, 7), 64_000);
    assert_eq!(retry_delay_ms(1_000, 100), 64_000);
    assert_eq!(retry_delay_ms(u64::MAX, 100), u64::MAX);
}

#[test]
fn every_generation_under_a_dead_node_is_collectable() {
    assert_eq!(
        parse_marker_key("node-cells/node-a/old/Agent:cell/with/slashes"),
        Some(("node-a", "Agent:cell/with/slashes")),
    );
    assert_eq!(
        parse_marker_key("node-cells/node-a/current/Agent:cell"),
        Some(("node-a", "Agent:cell")),
    );
    assert_eq!(parse_marker_key("node-cells/node-a/current/"), None);
    assert_eq!(parse_marker_key("cells/Agent:cell/own.json"), None);
}

#[test]
fn only_the_expired_record_for_the_listed_identity_is_dead() {
    assert!(node_record_is_dead("node-a", "node-a", 1_000, 1_000));
    assert!(!node_record_is_dead("node-a", "node-a", 1_001, 1_000));
    assert!(!node_record_is_dead("node-a", "node-b", 0, 1_000));
}
