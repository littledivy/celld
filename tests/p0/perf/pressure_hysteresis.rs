use celld_logic::pressure::Load;
use celld_logic::pressure::{Latches, PressureConfig};

/// The latch state after a crossing of the ordinary ceiling.
fn latched() -> Latches {
    Latches {
        memory: true,
        rss_hard: false,
    }
}

#[test]
fn memory_hysteresis_latches_at_high_and_releases_at_low() {
    let config = PressureConfig {
        high_bytes: Some(1_000),
        rss_hard_bytes: None,
    };

    let sample = |bytes| Load {
        resident_cells: 100,
        rss_bytes: bytes,
        in_use_bytes: bytes,
    };
    let sheds = |load, was| config.classify(load, was).1.is_some();

    assert!(sheds(sample(1_000), Latches::default()));

    // Inside the hysteresis band the latch holds without a fresh trigger,
    // and the same sample without the latch sheds nothing: this is
    // hysteresis, not a second, lower threshold.
    assert!(
        sheds(sample(900), latched()),
        "the latch must hold inside the band"
    );
    assert!(!sheds(sample(900), Latches::default()));

    // At 80% of high the latch releases.
    assert!(!sheds(sample(800), latched()));

    // Residency is a hard cap enforced at admission, never a pressure
    // trigger: any cell count with quiet resources sheds nothing.
    let crowded = sheds(
        Load {
            resident_cells: 1_000_000,
            rss_bytes: 0,
            in_use_bytes: 0,
        },
        Latches::default(),
    );
    assert!(!crowded);
}
