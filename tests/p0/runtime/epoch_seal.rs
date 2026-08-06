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

use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use celld_ltx::object_store::memory::InMemory;
use celld_ltx::object_store::ObjectStore;

use crate::ltx_repl::LtxRepl;
use crate::replication::ActivationOptions;

const CELL: &str = "SealCell:0000000000000000000000000000000000000000";

fn watch_dir() -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "celld-epoch-seal-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed),
    ));
    std::fs::create_dir_all(&dir).expect("watch dir");
    dir
}

async fn node(store: &Arc<dyn ObjectStore>) -> (PathBuf, LtxRepl) {
    let dir = watch_dir();
    let repl = LtxRepl::start_with_store_for_test(&dir, store.clone());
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
