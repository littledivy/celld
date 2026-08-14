//! Unit tests for celld_logic::pressure. The classifier answers only the
//! memory question; residency is a hard cap enforced at admission, not a pressure
//! watermark, so it is not exercised here.

#[cfg(test)]
mod tests {
    use celld_logic::pressure::*;

    /// An RSS ceiling of 100 bytes (low watermark is 80% = 80).
    fn cfg() -> PressureConfig {
        PressureConfig {
            high_bytes: Some(100),
            rss_hard_bytes: None,
        }
    }

    /// A sample whose whole RSS is memory a cell holds.
    fn load(rss: u64) -> Load {
        Load {
            resident_cells: 0,
            rss_bytes: rss,
            in_use_bytes: rss,
        }
    }

    /// The latch state after a crossing of the ordinary ceiling.
    fn memory_latched() -> Latches {
        Latches {
            memory: true,
            rss_hard: false,
        }
    }

    /// The latch state after a crossing of the absolute cap.
    fn cap_latched() -> Latches {
        Latches {
            memory: false,
            rss_hard: true,
        }
    }

    fn shed(c: &PressureConfig, l: Load, was: Latches) -> bool {
        c.classify(l, was).1.is_some()
    }

    fn reason(c: &PressureConfig, l: Load, was: Latches) -> Option<&'static str> {
        c.classify(l, was).1
    }

    /// A sample from a node whose allocator keeps freed pages.
    fn retained(rss: u64, in_use: u64) -> Load {
        Load {
            resident_cells: 0,
            rss_bytes: rss,
            in_use_bytes: in_use,
        }
    }

    // The latch: shedding starts at the high watermark, persists through the
    // hysteresis band, and releases only at the low watermark — never chatters
    // at the boundary.
    #[test]
    fn shedding_latches_across_the_hysteresis_band() {
        let c = cfg();

        // below high, never shed
        assert!(!shed(&c, load(90), Latches::default()));

        // cross high: shed
        assert!(shed(&c, load(100), Latches::default()));

        // drift back into the band while shedding: still latched
        assert!(shed(&c, load(90), memory_latched()));

        // reach the low watermark (80% of 100): latch releases
        assert!(!shed(&c, load(80), memory_latched()));

        // the same in-band sample with the latch already off stays off
        assert!(!shed(&c, load(90), Latches::default()));
    }

    // The classifier reads the memory a cell holds, not RSS. Pages the
    // allocator keeps after a free belong to no cell, so shedding cannot
    // return them and they must not hold the latch — the fault that left a
    // fleet latched with 98% of its working set already given back.
    #[test]
    fn pages_the_allocator_kept_do_not_hold_the_latch() {
        let c = cfg();

        // RSS far over the ceiling, but only 50 bytes are in use: no crossing.
        assert!(!shed(&c, retained(400, 50), Latches::default()));

        // The same RSS with the latch already hot still releases, because the
        // 50 bytes are under the low watermark of 80.
        assert!(!shed(&c, retained(400, 50), memory_latched()));

        // In-use bytes over the ceiling shed, whatever the gap to RSS.
        assert!(shed(&c, retained(400, 100), Latches::default()));
    }

    // The floor under the retention subtraction. Excluding the allocator's
    // kept pages is what lets a node recover, but the exclusion is not exact:
    // the allocator also holds metadata and fragmentation behind live
    // allocations, which an eviction does not return either. Without an
    // absolute cap a node keeps admitting while its true resident set climbs,
    // which trades the wedge of #36 for a kill by the operating system.
    #[test]
    fn an_absolute_cap_sheds_however_the_retention_is_accounted() {
        let c = PressureConfig {
            high_bytes: Some(100),
            rss_hard_bytes: Some(400),
        };

        // In use is far under the ceiling, so the ordinary rule says nothing.
        // The resident set size is at the cap, so the node must still shed.
        assert!(shed(&c, retained(400, 10), Latches::default()));
        assert_eq!(
            reason(&c, retained(400, 10), Latches::default()),
            Some(SHED_RSS_HARD)
        );

        // Under the cap, with in-use quiet: nothing.
        assert!(!shed(&c, retained(300, 10), Latches::default()));

        // The cap latches on its own crossing. 80% of 400 is 320.
        assert!(shed(&c, retained(350, 10), cap_latched()));
        assert!(!shed(&c, retained(320, 10), cap_latched()));

        // The ordinary ceiling still reports itself as the ordinary reason.
        assert_eq!(
            reason(&c, retained(300, 150), Latches::default()),
            Some(SHED_MEMORY)
        );
    }

    // The two ceilings latch separately.
    //
    // One shared latch was worse than no cap at all. A crossing of the
    // ordinary ceiling set the latch, and from the next sample the hard cap's
    // low watermark -- which reads the resident set size -- held the node.
    // A node that had given back every cell stayed closed on allocator
    // retention, which is #36 under another name, and every ordinary shed
    // reported the serious reason.
    #[test]
    fn a_crossing_of_one_ceiling_does_not_latch_the_other() {
        // The production proportions: the cap sits above the ceiling, and the
        // cap's own low watermark (80% of 125 = 100) is close enough to the
        // ceiling that an ordinary crossing sits above it. That overlap is
        // what a shared latch turned into a wedge.
        let c = PressureConfig {
            high_bytes: Some(100),
            rss_hard_bytes: Some(125),
        };

        // An ordinary crossing: every byte is in use.
        assert_eq!(reason(&c, load(110), Latches::default()), Some(SHED_MEMORY));

        // The next sample must still call it the ordinary reason, even though
        // the resident set size is above the cap's low watermark of 100.
        assert_eq!(
            reason(&c, load(110), memory_latched()),
            Some(SHED_MEMORY),
            "an ordinary crossing must not be reported as the hard cap"
        );

        // The node gives its cells back. The allocator keeps the pages, so the
        // resident set size stays above the cap's low watermark. The node must
        // still recover, because no cell holds that memory.
        assert_eq!(
            reason(&c, retained(110, 5), memory_latched()),
            None,
            "WEDGE: the hard cap's low watermark held the node on retention"
        );
    }

    // The separation holds in BOTH directions. A first fix applied it only to
    // the cap, leaving `was.is_some()` on the ordinary ceiling, so a hard-cap
    // crossing armed the ordinary low watermark and the node stayed closed on
    // a ceiling it had never crossed.
    #[test]
    fn a_cap_crossing_does_not_latch_the_ordinary_ceiling() {
        let c = PressureConfig {
            high_bytes: Some(100),
            rss_hard_bytes: Some(125),
        };

        // The cap crosses on the resident set size. The in-use figure, at 85,
        // never reaches the ordinary ceiling of 100.
        let (latches, why) = c.classify(retained(125, 85), Latches::default());
        assert_eq!(why, Some(SHED_RSS_HARD));
        assert!(!latches.memory, "the ordinary ceiling was never crossed");

        // The cap clears. Nothing may still be holding the node.
        assert_eq!(
            reason(&c, retained(99, 85), latches),
            None,
            "WEDGE: the cap crossing armed the ordinary ceiling, so the node is \
             held on a limit it never reached"
        );
    }

    // A monotone climb then descent visits shed-on exactly once and shed-off
    // exactly once, across a seeded sweep of the band.
    #[test]
    fn latch_is_monotone_over_a_sweep() {
        let c = cfg();
        let mut latches = Latches::default();
        let mut on_edges = 0;
        let mut off_edges = 0;
        let ramp = (70..=110).chain((70..110).rev());
        for r in ramp {
            let (next, why) = c.classify(load(r), latches);
            if why.is_some() && !latches.memory {
                on_edges += 1;
            }
            if why.is_none() && latches.memory {
                off_edges += 1;
            }
            latches = next;
        }
        assert_eq!(on_edges, 1, "shed engaged more than once");
        assert_eq!(off_edges, 1, "shed released more than once");
    }

    // The watermarks an operator actually gets. This had no coverage at all,
    // and that is why the absolute cap shipped twice in a form that could not
    // work: once collapsed onto the ceiling, once at 100% of the machine.
    //
    // The invariant is one line: the ceiling must be reachable, the cap must be
    // above the ceiling, and the cap must be below the machine. A cap at or
    // above the machine is not a floor, because the kernel arrives first.
    #[test]
    fn the_cap_stays_between_the_ceiling_and_the_machine() {
        // The t4g.large the fault was found on: `MemTotal: 8001240 kB`, read
        // from /proc/meminfo on the node rather than assumed.
        let total = 8_193_269_760_u64;
        let mb = |bytes: u64| bytes / 1_048_576;

        for setting in [None, Some(1), Some(1000), Some(4000), Some(6000)] {
            let c = PressureConfig::from_limits(Some(total), setting);
            let high = c.high_bytes.expect("a ceiling");
            let cap = c.rss_hard_bytes.expect("a cap");
            assert!(
                high < cap,
                "CELLD_MAX_RSS_MB={setting:?}: ceiling {} MB is not below the cap {} MB, so the \
                 cap fires first on every sample and the node decides on its resident set size",
                mb(high),
                mb(cap),
            );
            assert!(
                cap < total,
                "CELLD_MAX_RSS_MB={setting:?}: cap {} MB is not below the machine {} MB, so the \
                 kernel arrives before the floor does",
                mb(cap),
                mb(total),
            );
        }

        // The default in particular, which is what ships.
        let default = PressureConfig::from_limits(Some(total), None);
        assert_eq!(
            mb(default.high_bytes.unwrap()),
            6250,
            "ceiling is 80% of the machine"
        );
        assert_eq!(
            mb(default.rss_hard_bytes.unwrap()),
            7423,
            "cap is 95% of the machine"
        );
        assert!(!default.ceiling_above_cap());

        // Zero disables both. A node with no ceiling needs no floor under it.
        let off = PressureConfig::from_limits(Some(total), Some(0));
        assert_eq!(off.high_bytes, None);
        assert_eq!(off.rss_hard_bytes, None);

        // A ceiling above the cap is the operator's choice, and it is reported
        // rather than silently rewritten: the cap becomes the effective limit.
        let over = PressureConfig::from_limits(Some(total), Some(7600));
        assert!(over.ceiling_above_cap());

        // An unknown machine still gets a floor when the ceiling is explicit.
        let blind = PressureConfig::from_limits(None, Some(4000));
        assert_eq!(mb(blind.rss_hard_bytes.expect("a fallback cap")), 5000);
        // And no ceiling at all when there is nothing to derive one from.
        assert_eq!(PressureConfig::from_limits(None, None).high_bytes, None);

        // An absurd setting must not invert the invariant through overflow.
        // Both numbers saturate, so the cap equals the ceiling rather than
        // falling below it -- which is the failure that matters, because a cap
        // below its ceiling fires first on every sample. Neither can be reached
        // by a sample, since no resident set size is u64::MAX.
        let huge = PressureConfig::from_limits(None, Some(u64::MAX));
        assert_eq!(huge.high_bytes, Some(u64::MAX));
        assert_eq!(huge.rss_hard_bytes, Some(u64::MAX));

        // A machine that reports nothing usable must not produce a ceiling of
        // zero, which every sample crosses and no sample can clear.
        for blind_total in [Some(0), Some(1), Some(4)] {
            let c = PressureConfig::from_limits(blind_total, None);
            assert_eq!(
                c.high_bytes, None,
                "a total of {blind_total:?} produced a ceiling of {:?}, which latches on the \
                 first sample and never releases",
                c.high_bytes
            );
            assert_eq!(c.rss_hard_bytes, None);
        }
        // And an explicit ceiling on such a machine still gets its fallback cap.
        let explicit = PressureConfig::from_limits(Some(0), Some(10));
        assert!(
            explicit
                .rss_hard_bytes
                .is_none_or(|cap| cap > explicit.high_bytes.unwrap()),
            "cap {:?} is not above the ceiling {:?}",
            explicit.rss_hard_bytes,
            explicit.high_bytes
        );
    }

    // A resource trigger sizes its walk down as a proportion of what is
    // resident now — the effect on RSS is not visible until the next sample, so
    // it takes a fixed cut and re-measures rather than aiming at a cell count
    // that means nothing to memory pressure.
    #[test]
    fn release_target_is_a_proportional_cut_with_a_floor() {
        assert_eq!(PressureConfig::release_target(100), 90);
        assert_eq!(PressureConfig::release_target(90), 81);
        // The floor keeps a small node making progress rather than stalling.
        assert_eq!(PressureConfig::release_target(5), 4);
        assert_eq!(PressureConfig::release_target(1), 0);
    }

    /// The resume line is exactly the sample a latched ceiling releases at.
    ///
    /// Two callers read it: `classify`, which decides whether the latch still
    /// holds, and the walk down's stopping condition, which asks whether
    /// shedding can still get the sample down to it. A walk down aiming at a
    /// number the latch does not release at either stops above a line it could
    /// have reached, or never stops at all -- so the two are swept against each
    /// other here rather than asserted to a constant.
    #[test]
    fn the_resume_line_is_where_the_latch_releases() {
        for ceiling in [1_u64, 2, 5, 100, 999, 1_500, u64::MAX / 4] {
            let config = PressureConfig {
                high_bytes: Some(ceiling),
                rss_hard_bytes: None,
            };
            let line = config
                .resume_line(Metric::InUse)
                .expect("a configured ceiling has a resume line");
            assert!(
                !shed(&config, load(line), memory_latched()),
                "ceiling {ceiling}: a latched node at its resume line {line} \
                 must release"
            );
            if line > 0 {
                assert!(
                    shed(&config, load(line + 1), memory_latched()),
                    "ceiling {ceiling}: a latched node one byte above its \
                     resume line {line} must hold"
                );
            }
        }
    }

    /// A measurement with no ceiling has no line to walk down to.
    #[test]
    fn a_measurement_with_no_ceiling_has_no_resume_line() {
        let config = PressureConfig {
            high_bytes: Some(100),
            rss_hard_bytes: None,
        };
        assert_eq!(config.resume_line(Metric::InUse), Some(80));
        assert_eq!(config.resume_line(Metric::Rss), None);
    }
}
