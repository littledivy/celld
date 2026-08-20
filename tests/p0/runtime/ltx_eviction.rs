// Copyright 2026 Deno Land Inc. Apache-2.0 license.

use crate::ltx_repl::LtxRepl;
use crate::replication::ActivationOptions;
use object_store::memory::InMemory;
use rusqlite::Connection;
use std::sync::Arc;

fn open(path: &std::path::Path) -> anyhow::Result<Connection> {
    crate::fault::open_host_database(&path.to_string_lossy()).map_err(Into::into)
}

#[tokio::test]
async fn eviction_wake_uses_a_new_epoch_and_restores_the_latest_value() -> anyhow::Result<()> {
    let local = tempfile::tempdir()?;
    let store = Arc::new(InMemory::new());
    let repl = LtxRepl::start_with_store_for_test(local.path(), store);
    let cell = "Counter:eviction-lineage";

    let active = repl
        .activate(ActivationOptions {
            cell,
            epoch: 1,
            fresh: true,
            took_over: false,
            resume_local: false,
            prior: None,
        })
        .await?;
    let db = open(&active.path)?;
    db.execute_batch(
        "CREATE TABLE counter (value INTEGER NOT NULL);\
         INSERT INTO counter VALUES (0);",
    )?;
    repl.await_durable(cell, 1, 1).await?;
    for value in 1..=4 {
        db.execute("UPDATE counter SET value = ?1", [value])?;
        repl.await_durable(cell, 1, value as u64 + 1).await?;
    }
    drop(db);
    repl.evict(cell, 1, true).await;

    let active = repl
        .activate(ActivationOptions {
            cell,
            epoch: 2,
            fresh: false,
            took_over: false,
            resume_local: false,
            prior: Some("node-a".into()),
        })
        .await?;
    let db = open(&active.path)?;
    db.execute("UPDATE counter SET value = 100", [])?;
    repl.await_durable(cell, 2, 1).await?;
    drop(db);
    repl.evict(cell, 2, false).await;

    let restored = repl
        .activate(ActivationOptions {
            cell,
            epoch: 3,
            fresh: false,
            took_over: true,
            resume_local: false,
            prior: Some("node-a".into()),
        })
        .await?;
    let db = open(&restored.path)?;
    let value: i64 = db.query_row("SELECT value FROM counter", [], |row| row.get(0))?;
    let integrity: String = db.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;

    assert_eq!(value, 100);
    assert_eq!(integrity, "ok");
    Ok(())
}

// The fresh-epoch rule is the selected safety policy. denoland/celld.dev#182
// tracks a speculative same-epoch path that preserves and validates the full
// LTX position atomically with the SQLite image.
#[tokio::test]
async fn replicator_refuses_to_write_a_restored_image_into_its_source_epoch() -> anyhow::Result<()>
{
    let local = tempfile::tempdir()?;
    let store = Arc::new(InMemory::new());
    let repl = LtxRepl::start_with_store_for_test(local.path(), store);
    let cell = "Counter:used-epoch";

    let active = repl
        .activate(ActivationOptions {
            cell,
            epoch: 7,
            fresh: true,
            took_over: false,
            resume_local: false,
            prior: None,
        })
        .await?;
    let db = open(&active.path)?;
    db.execute_batch("CREATE TABLE counter (value INTEGER); INSERT INTO counter VALUES (1)")?;
    repl.await_durable(cell, 7, 1).await?;
    drop(db);
    repl.evict(cell, 7, true).await;

    let result = repl
        .activate(ActivationOptions {
            cell,
            epoch: 7,
            fresh: false,
            took_over: false,
            resume_local: false,
            prior: Some("node-a".into()),
        })
        .await;
    let Err(error) = result else {
        panic!("a used writer epoch must fail closed")
    };
    assert!(
        error.to_string().contains("used epoch 7"),
        "unexpected activation error: {error:#}"
    );
    Ok(())
}
