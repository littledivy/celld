use celld_logic::pressure::Load;
use celld_logic::pressure::PressureConfig;

#[test]
fn rss_hysteresis_latches_at_high_and_releases_at_low() {
    let config = PressureConfig {
        rss_high_bytes: Some(1_000),
        cpu_high_x100: None,
    };

    let sample = |rss_bytes| Load {
        resident_cells: 100,
        rss_bytes,
        cpu_percent_x100: 0,
    };

    let full = config.state(sample(1_000), false);
    assert!(full.shedding);
    assert_eq!(full.trigger, Some("rss"));

    // Inside the hysteresis band the latch holds without a fresh trigger,
    // and the same sample without the latch sheds nothing: this is
    // hysteresis, not a second, lower threshold.
    let recovering = config.state(sample(900), true);
    assert!(recovering.shedding, "the latch must hold inside the band");
    assert_eq!(recovering.trigger, None);
    assert!(!config.state(sample(900), false).shedding);

    // At 80% of high the latch releases.
    let relieved = config.state(sample(800), true);
    assert!(!relieved.shedding);

    // Residency is a hard cap enforced at admission, never a pressure
    // trigger: any cell count with quiet resources sheds nothing.
    let crowded = config.state(
        Load {
            resident_cells: 1_000_000,
            rss_bytes: 0,
            cpu_percent_x100: 0,
        },
        false,
    );
    assert!(!crowded.shedding);
}
