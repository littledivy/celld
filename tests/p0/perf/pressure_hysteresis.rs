use super::*;

#[test]
fn shedding_hysteresis_does_not_hide_admission_capacity() {
    let config = PressureConfig {
        resident_high: Some(1_250),
        resident_low: 1_000,
        rss_high_bytes: None,
        cpu_high_x100: None,
    };

    let full = config.state(1_250, 0, 0, false);
    assert!(full.admission_blocked);
    assert!(full.shedding);
    assert_eq!(full.trigger, Some("resident_cells"));

    let recovering = config.state(1_100, 0, 0, true);
    assert!(
        !recovering.admission_blocked,
        "a node below its high watermark must remain an admission candidate"
    );
    assert!(
        recovering.shedding,
        "the same node should keep shedding toward its low watermark"
    );
    assert_eq!(recovering.trigger, None);

    let relieved = config.state(1_000, 0, 0, true);
    assert!(!relieved.admission_blocked);
    assert!(!relieved.shedding);
}
