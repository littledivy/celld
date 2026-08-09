use celld_logic::pressure::Load;
use celld_logic::pressure::PressureConfig;

#[test]
fn rss_hysteresis_latches_at_high_and_releases_at_low() {
    let config = PressureConfig {
        rss_high_bytes: Some(1_000),
    };

    let sample = |rss_bytes| Load {
        resident_cells: 100,
        rss_bytes,
    };

    assert!(config.shedding(sample(1_000), false));

    // Inside the hysteresis band the latch holds without a fresh trigger,
    // and the same sample without the latch sheds nothing: this is
    // hysteresis, not a second, lower threshold.
    assert!(
        config.shedding(sample(900), true),
        "the latch must hold inside the band"
    );
    assert!(!config.shedding(sample(900), false));

    // At 80% of high the latch releases.
    assert!(!config.shedding(sample(800), true));

    // Residency is a hard cap enforced at admission, never a pressure
    // trigger: any cell count with quiet resources sheds nothing.
    let crowded = config.shedding(
        Load {
            resident_cells: 1_000_000,
            rss_bytes: 0,
        },
        false,
    );
    assert!(!crowded);
}
