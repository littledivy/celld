// Read-only restore-plan inspector: prints the exact object list a takeover
// of this prefix would read, as JSON. Never writes.
//
//   restore-plan 's3://BUCKET/PREFIX/cells/CELL/ltx/eN?endpoint=...&region=auto'
//
// Credentials come from the standard AWS_* environment (source the lab's
// r2-credentials.env). The URL query accepts the same overrides celld's own
// client accepts.
use celld_ltx::client::object_store::ObjectStoreConfig;
use celld_ltx::replica::calc_restore_plan;
use celld_ltx::replica_url::parse_replica_url_with_query;
use celld_ltx::ObjectStoreClient;
use celld_ltx::TXID;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let url = std::env::args()
        .nth(1)
        .expect("usage: restore-plan <s3-url>");
    let parsed = parse_replica_url_with_query(&url).expect("parse replica url");
    let config = ObjectStoreConfig::from_url(&parsed).expect("build config");
    let client = ObjectStoreClient::new(config);
    let plan = calc_restore_plan(&client, TXID(0))
        .await
        .expect("calc_restore_plan");
    let mut by_level = std::collections::BTreeMap::<i32, usize>::new();
    for info in &plan {
        *by_level.entry(info.level).or_insert(0) += 1;
    }
    let objects = plan
        .iter()
        .map(|info| {
            serde_json::json!({
                "level": info.level,
                "min_txid": info.min_txid.0,
                "max_txid": info.max_txid.0,
                "size": info.size,
            })
        })
        .collect::<Vec<_>>();
    println!(
        "{}",
        serde_json::json!({
            "objects": plan.len(),
            "bytes": plan.iter().map(|info| info.size.max(0) as u64).sum::<u64>(),
            "by_level": by_level,
            "plan": objects,
        })
    );
}
