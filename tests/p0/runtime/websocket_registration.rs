use super::{WsMeta, WsOut, WsRegistry};
use std::sync::{Arc, Barrier, Mutex};

fn text(out: WsOut) -> String {
    match out {
        WsOut::Text(value) => value,
        WsOut::Binary(bytes) => panic!("unexpected binary frame of {} bytes", bytes.len()),
        WsOut::Close(code, reason) => panic!("unexpected close {code}: {reason}"),
    }
}

#[test]
fn websocket_registration_cannot_strand_a_concurrent_frame() {
    for iteration in 0..1_000 {
        let id = iteration + 1;
        let registry = Arc::new(Mutex::new(WsRegistry::default()));
        registry.lock().unwrap().metadata.insert(
            id,
            WsMeta {
                scope: format!("room-{iteration}"),
                hibernatable: true,
                tags: Vec::new(),
                attachment: None,
                pending: vec![WsOut::Text("ready".into())],
                auto_response_at: None,
            },
        );
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let barrier = Arc::new(Barrier::new(3));

        std::thread::scope(|scope| {
            let registry_for_register = registry.clone();
            let barrier_for_register = barrier.clone();
            scope.spawn(move || {
                barrier_for_register.wait();
                registry_for_register.lock().unwrap().register(id, tx);
            });
            let registry_for_emit = registry.clone();
            let barrier_for_emit = barrier.clone();
            scope.spawn(move || {
                barrier_for_emit.wait();
                registry_for_emit
                    .lock()
                    .unwrap()
                    .emit(id, WsOut::Text("sequence-1".into()));
            });
            barrier.wait();
        });

        let frames = [rx.try_recv().unwrap(), rx.try_recv().unwrap()]
            .map(text)
            .into_iter()
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(
            frames,
            ["ready".to_string(), "sequence-1".to_string()].into()
        );
        assert!(rx.try_recv().is_err());
        assert!(
            registry
                .lock()
                .unwrap()
                .metadata
                .get(&id)
                .unwrap()
                .pending
                .is_empty(),
            "a frame was stranded after the registration transition"
        );
    }
}
