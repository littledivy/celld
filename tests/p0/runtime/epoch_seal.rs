// The empty-epoch resurrection counterexample (Cellarium §5.6; tracker
// item 1 in wiki/designs/coordination-hardening.md), driven through the
// real `LtxRepl` against one shared in-memory bucket.
//
// Restore's rule is "highest non-empty epoch". If a takeover's epoch dies
// empty while the fenced old owner keeps uploading into its old prefix —
// its PUTs are unconditional, S3 checks nothing — the next activation
// restores the old prefix again, now including the zombie's tail. The seal
// written by the first restore of a prefix fixes the TXID cut every later
// restore shares, so the tail can never resurrect.

use std::sync::Arc;

use celld_ltx::object_store::path::Path as ObjectPath;
use celld_ltx::object_store::memory::InMemory;
use celld_ltx::object_store::ObjectStore;
use futures_util::TryStreamExt;

use crate::ltx_repl::LtxRepl;
use crate::replication::ActivationOptions;

const CELL: &str = "SealCell:0000000000000000000000000000000000000000";

fn watch_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("celld-epoch-seal-")
        .tempdir()
        .expect("watch dir")
}

async fn node(store: &Arc<dyn ObjectStore>) -> (tempfile::TempDir, LtxRepl) {
    let dir = watch_dir();
    let repl = LtxRepl::start_with_store_for_test(dir.path(), store.clone());
    (dir, repl)
}

async fn activate(
    repl: &LtxRepl,
    epoch: u64,
    fresh: bool,
    took_over: bool,
) -> crate::replication::ActivationResult {
    repl.activate(ActivationOptions {
        cell: CELL,
        epoch,
        fresh,
        took_over,
        resume_local: false,
        prior: None,
    })
    .await
    .expect("activate")
}

fn values(path: &std::path::Path) -> Vec<i64> {
    let connection = rusqlite::Connection::open(path).expect("open");
    let mut statement = connection
        .prepare("SELECT v FROM t ORDER BY v")
        .expect("prepare");
    let rows = statement
        .query_map([], |row| row.get::<_, i64>(0))
        .expect("query")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("rows");
    rows
}

fn write(path: &std::path::Path, sql: &str) {
    let connection = rusqlite::Connection::open(path).expect("open");
    connection.execute_batch(sql).expect(sql);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sealed_epoch_never_resurrects_a_fenced_owners_late_uploads() {
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());

    // Node A, epoch 1: one acknowledged (uploaded) row.
    let (_a_dir, a) = node(&store).await;
    let a_active = activate(&a, 1, true, false).await;
    write(&a_active.path, "CREATE TABLE t(v INTEGER); INSERT INTO t VALUES (1);");
    a.await_durable(CELL, 1, 1).await.expect("A upload");

    // Node B, epoch 2: takes the cell over, restores epoch 1 — sealing it —
    // and dies before ever committing, so epoch 2 stays empty.
    let (_b_dir, b) = node(&store).await;
    let b_active = activate(&b, 2, false, true).await;
    assert!(b_active.restored, "B must restore from the bucket");
    assert_eq!(values(&b_active.path), vec![1], "B sees the acked row");
    drop(b);

    // A is fenced but still running: its late upload lands in epoch 1's
    // prefix unconditionally. Nobody was ever acknowledged this row — the
    // ownership re-read refuses a fenced owner's acks — so no restore may
    // ever serve it.
    write(&a_active.path, "INSERT INTO t VALUES (2);");
    a.await_durable(CELL, 1, 2).await.expect("zombie upload");

    // Node C, epoch 3: epoch 2 is empty, so the highest non-empty epoch is
    // epoch 1 again. Without the seal this restore includes the zombie's
    // tail — the resurrection. With it, C restores exactly B's cut.
    let (_c_dir, c) = node(&store).await;
    let c_active = activate(&c, 3, false, true).await;
    assert!(c_active.restored, "C must restore from the bucket");
    assert_eq!(
        values(&c_active.path),
        vec![1],
        "the fenced owner's late upload resurrected past the seal",
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_takeover_restores_everything_acknowledged_before_it() {
    // The other half of the seal's ordering argument: everything uploaded
    // before the takeover's restore is at or below the seal, so sealing
    // never cuts an acknowledged write.
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());

    let (_a_dir, a) = node(&store).await;
    let a_active = activate(&a, 1, true, false).await;
    write(
        &a_active.path,
        "CREATE TABLE t(v INTEGER); INSERT INTO t VALUES (1); INSERT INTO t VALUES (2);",
    );
    a.await_durable(CELL, 1, 2).await.expect("A upload");

    let (_b_dir, b) = node(&store).await;
    let b_active = activate(&b, 2, false, true).await;
    assert_eq!(values(&b_active.path), vec![1, 2]);

    // B commits and uploads into epoch 2; a later takeover restores from
    // epoch 2, seals *it*, and sees B's write.
    write(&b_active.path, "INSERT INTO t VALUES (3);");
    b.await_durable(CELL, 2, 3).await.expect("B upload");

    let (_c_dir, c) = node(&store).await;
    let c_active = activate(&c, 3, false, true).await;
    assert_eq!(values(&c_active.path), vec![1, 2, 3]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn additive_l1_compaction_bounds_restore_without_deleting_l0() {
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    let directory = watch_dir();
    let repl = LtxRepl::start_with_compaction_for_test(directory.path(), store.clone(), 3, 1);
    let active = activate(&repl, 1, true, false).await;

    write(&active.path, "CREATE TABLE t(v INTEGER); INSERT INTO t VALUES (1);");
    repl.await_durable(CELL, 1, 1).await.expect("first upload");
    write(&active.path, "INSERT INTO t VALUES (2);");
    repl.await_durable(CELL, 1, 2).await.expect("second upload");
    write(&active.path, "INSERT INTO t VALUES (3);");
    repl.await_durable(CELL, 1, 3).await.expect("third upload");

    let l1_prefix = ObjectPath::from(format!("cells/{CELL}/ltx/e1/0001"));
    let l1 = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let files = store
                .list(Some(&l1_prefix))
                .try_collect::<Vec<_>>()
                .await
                .expect("list L1");
            if !files.is_empty() {
                break files;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("L1 compaction deadline");
    assert_eq!(l1.len(), 1, "one bounded L1 object must cover the prefix");

    let l0_prefix = ObjectPath::from(format!("cells/{CELL}/ltx/e1/0000"));
    let l0 = store
        .list(Some(&l0_prefix))
        .try_collect::<Vec<_>>()
        .await
        .expect("list L0");
    assert_eq!(l0.len(), 3, "additive compaction must retain every L0 object");

    let compacted = store
        .get(&l1[0].location)
        .await
        .expect("get L1")
        .bytes()
        .await
        .expect("read L1");
    assert_eq!(
        u16::from_be_bytes([compacted[104], compacted[105]]),
        celld_ltx::ltx::PAGE_HEADER_FLAG_SIZE,
        "the published L1 object must use the v0.5.2 block representation",
    );

    // Remove the redundant inputs only inside the test. The takeover must now
    // use the compacted object, so the assertion below cannot pass through the
    // unchanged L0 restore path.
    for object in l0 {
        store.delete(&object.location).await.expect("remove test L0");
    }

    let (_takeover_dir, takeover) = node(&store).await;
    let restored = activate(&takeover, 2, false, true).await;
    assert_eq!(values(&restored.path), vec![1, 2, 3]);
}
