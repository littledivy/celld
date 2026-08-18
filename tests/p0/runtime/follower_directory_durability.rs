// Copyright 2026 Deno Land Inc. All rights reserved.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;

use super::*;

#[test]
fn follower_state_syncs_every_session_directory_to_the_data_root() {
    let temporary = tempfile::tempdir().unwrap();
    let data_root = temporary.path().join("data");
    std::fs::create_dir(&data_root).unwrap();

    let calls = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
    let observed = calls.clone();
    let store = FollowerStore::new_with_directory_sync_for_test(
        &data_root,
        None,
        "follower-a",
        move |path| {
            observed.lock().unwrap().push(path.to_path_buf());
            sync_directory(path)
        },
    );

    store
        .persist(
            "leader-a/generation-a",
            FollowerState {
                fragment_epoch: 7,
                base: 0,
                end: 1,
                sealed_to: 0,
            },
        )
        .unwrap();

    let leaf = data_root
        .join("peerlog")
        .join("leader-a")
        .join("generation-a");
    let expected = vec![
        leaf,
        data_root.join("peerlog").join("leader-a"),
        data_root.join("peerlog"),
        data_root.clone(),
    ];
    assert_eq!(*calls.lock().unwrap(), expected);

    calls.lock().unwrap().clear();
    let observed = calls.clone();
    let restarted = FollowerStore::new_with_directory_sync_for_test(
        &data_root,
        None,
        "follower-a",
        move |path| {
            observed.lock().unwrap().push(path.to_path_buf());
            sync_directory(path)
        },
    );
    restarted
        .persist(
            "leader-a/generation-a",
            FollowerState {
                fragment_epoch: 7,
                base: 0,
                end: 2,
                sealed_to: 0,
            },
        )
        .unwrap();
    assert_eq!(*calls.lock().unwrap(), expected);
}

#[tokio::test]
async fn follower_append_rejects_the_first_entry_directory_sync_error() {
    let temporary = tempfile::tempdir().unwrap();
    let data_root = temporary.path().join("data");
    std::fs::create_dir(&data_root).unwrap();
    let leaf = data_root
        .join("peerlog")
        .join("leader-a")
        .join("generation-a");

    let calls = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
    let failure = Arc::new(Mutex::new(None::<PathBuf>));
    let observed = calls.clone();
    let injected = failure.clone();
    let store = FollowerStore::new_with_directory_sync_for_test(
        &data_root,
        None,
        "follower-a",
        move |path| {
            observed.lock().unwrap().push(path.to_path_buf());
            let fail = {
                let mut next = injected.lock().unwrap();
                if next.as_deref() == Some(path) {
                    next.take();
                    true
                } else {
                    false
                }
            };
            if fail {
                return Err(std::io::Error::other("injected directory sync error"));
            }
            sync_directory(path)
        },
    );
    store
        .persist(
            "leader-a/generation-a",
            FollowerState {
                fragment_epoch: 7,
                base: 0,
                end: 0,
                sealed_to: 0,
            },
        )
        .unwrap();

    calls.lock().unwrap().clear();
    *failure.lock().unwrap() = Some(leaf.clone());
    let response = store
        .append(AppendReq {
            leader: "leader-a/generation-a".to_string(),
            epoch: 7,
            truncate_to: 0,
            entries: vec![Entry {
                seq: 1,
                cell: "cell-a".to_string(),
                cell_epoch: 3,
                txid: 1,
                bytes: b"entry".to_vec(),
            }],
        })
        .await;

    assert!(!response.ok);
    assert_eq!(response.end, 0);
    let persisted: FollowerState =
        serde_json::from_slice(&std::fs::read(leaf.join("state.json")).unwrap()).unwrap();
    assert_eq!(persisted.end, 0);
    assert_eq!(store.load("leader-a/generation-a").end, 0);
    assert_eq!(*calls.lock().unwrap(), vec![leaf]);
}
