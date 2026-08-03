use celld_logic::pressure::{Load, PressureConfig};

#[test]
fn shedding_hysteresis_does_not_hide_admission_capacity() {
    let config = PressureConfig {
        resident_high: Some(1_250),
        resident_low: 1_000,
        rss_high_bytes: None,
        cpu_high_x100: None,
    };

    let sample = |resident_cells| Load {
        resident_cells,
        rss_bytes: 0,
        cpu_percent_x100: 0,
    };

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
