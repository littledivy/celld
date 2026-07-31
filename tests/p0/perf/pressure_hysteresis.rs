use super::*;

#[test]
fn shedding_hysteresis_does_not_hide_admission_capacity() {
    let config = PressureConfig {
        resident_high: Some(1_250),
        resident_low: 1_000,
        rss_high_bytes: None,
        cpu_high_x100: None,
    };

    let sample = |resident_cells| Load { resident_cells, rss_bytes: 0, cpu_percent_x100: 0 };

    let full = config.state(sample(1_250), false);
    assert!(full.admission_blocked);
    assert!(full.shedding);
    assert_eq!(full.trigger, Some("resident_cells"));

    let recovering = config.state(sample(1_100), true);
    assert!(
        !recovering.admission_blocked,
        "a node below its high watermark must remain an admission candidate"
    );
    assert!(
        recovering.shedding,
        "the same node should keep shedding toward its low watermark"
    );
    assert_eq!(recovering.trigger, None);

    let relieved = config.state(sample(1_000), true);
    assert!(!relieved.admission_blocked);
    assert!(!relieved.shedding);
}

#[tokio::test]
async fn alarm_wake_batch_is_bounded_and_concurrent() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let started = Instant::now();
    let results = run_alarm_wake_batch((0..32).collect(), {
        let active = active.clone();
        let peak = peak.clone();
        move |item| {
            let active = active.clone();
            let peak = peak.clone();
            async move {
                let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(25)).await;
                active.fetch_sub(1, Ordering::SeqCst);
                item
            }
        }
    })
    .await;

    assert_eq!(results.len(), 32);
    assert_eq!(peak.load(Ordering::SeqCst), ALARM_WAKE_ACTIVATION_CONCURRENCY);
    assert!(
        started.elapsed() < Duration::from_millis(250),
        "the wake batch regressed toward serial execution"
    );
}
