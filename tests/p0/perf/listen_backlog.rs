// A 6,000-room lab run schedules a deliberate 1,200-client reconnect cohort.
// With six ingress nodes, the old implicit listen backlog of 128 overflowed on
// every node and reset 149 otherwise healthy WebSockets. Keep this test
// private: it is operational capacity evidence, not public engine coverage.

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn listener_queues_more_than_the_legacy_128_reconnects() {
    use std::collections::HashMap;
    use std::time::Duration;
    use tokio::net::TcpStream;
    use tokio::task::JoinSet;
    use tokio::time::timeout;

    let settings = super::run(
        super::parse_action(
            vec![
                "--control-plane".to_string(),
                "--listen".to_string(),
                "127.0.0.1:0".to_string(),
            ],
            &HashMap::new(),
        )
        .unwrap(),
    );
    let bound = super::super::bind_listener(&settings).await.unwrap();
    let address = bound.listen;
    let mut attempts = JoinSet::new();
    for _ in 0..256 {
        attempts.spawn(TcpStream::connect(address));
    }

    let connections = timeout(Duration::from_secs(5), async {
        let mut connections = Vec::with_capacity(256);
        while let Some(result) = attempts.join_next().await {
            connections.push(result.unwrap().unwrap());
        }
        connections
    })
    .await
    .expect("the listen queue stalled below 256 simultaneous connections");

    assert_eq!(connections.len(), 256);
}
