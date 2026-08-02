//! Unit tests for celld_logic::lifecycle, kept private — celld/ ships verbatim.

#[cfg(test)]
mod tests {
    use celld_logic::cell::Owner;
    use celld_logic::lifecycle::*;

    fn owner(node: &str, epoch: Epoch) -> Owner {
        Owner {
            node: node.into(),
            epoch,
        }
    }

    /// A cell driven to resident-and-serving, for the alarm tests.
    fn resident_cell() -> Cell {
        let mut c = Cell::new("a");
        c.on_event(0, 0, Event::Activate);
        c.on_event(0, 0, Event::GetMissing);
        c.on_event(
            0,
            0,
            Event::CasOk {
                epoch: 1,
                etag: "e".into(),
            },
        );
        c.on_event(0, 0, Event::RestoreOk { alarm: None });
        c.on_event(0, 0, Event::RuntimeReady);
        c.on_event(0, 0, Event::PublishOk);
        assert!(c.ready());
        c
    }

    #[test]
    fn new_cell_creates_and_becomes_resident() {
        let mut c = Cell::new("a");
        assert_eq!(c.on_event(0, 0, Event::Activate), vec![Effect::Get]);
        assert_eq!(
            c.on_event(0, 0, Event::GetMissing),
            vec![Effect::CasCreate { epoch: 1 }]
        );
        assert_eq!(
            c.on_event(
                0,
                0,
                Event::CasOk {
                    epoch: 1,
                    etag: "e1".into()
                }
            ),
            vec![Effect::RestoreTruth { epoch: 1 }]
        );
        assert!(!c.ready());
        assert_eq!(
            c.on_event(0, 0, Event::RestoreOk { alarm: None }),
            vec![Effect::StartRuntime { epoch: 1 }]
        );
        assert!(!c.ready());
        assert_eq!(
            c.on_event(0, 0, Event::RuntimeReady),
            vec![Effect::PublishResident { epoch: 1 }]
        );
        assert!(!c.ready());
        assert_eq!(
            c.on_event(0, 0, Event::PublishOk),
            vec![Effect::StartServing { epoch: 1 }, Effect::DeleteWakeEntries]
        );
        assert!(c.ready());
    }

    // Hibernating an alarm-bearing cell is FAIL-CLOSED: it publishes a wake entry
    // and only drops residency once the PUT is durable.
    #[test]
    fn hibernation_is_fail_closed() {
        let mut c = resident_cell();
        c.on_event(
            0,
            0,
            Event::ArmAlarm {
                gen: 5,
                due_wall_ms: 9_000,
            },
        );
        // begin hibernate: publish the entry, stay resident until it lands
        assert_eq!(
            c.on_event(0, 0, Event::BeginHibernate),
            vec![Effect::PutWakeEntry {
                gen: 5,
                due_wall_ms: 9_000
            }]
        );
        assert!(c.resident && c.hibernating);
        // entry failed: fail closed — stay resident.
        assert!(c.on_event(0, 0, Event::WakeEntryFailed).is_empty());
        assert!(c.resident && !c.hibernating);
        // retry, entry OK: now evict.
        c.on_event(0, 0, Event::BeginHibernate);
        assert_eq!(
            c.on_event(0, 0, Event::WakeEntryOk),
            vec![Effect::StopServing]
        );
        assert!(!c.resident && !c.hibernating, "hibernated");
        assert!(c.alarm.is_some(), "the heap keeps the alarm for tier-2");
    }

    // A cell with no alarm hibernates immediately (nothing to wake for).
    #[test]
    fn hibernation_without_an_alarm_is_immediate() {
        let mut c = resident_cell();
        assert_eq!(
            c.on_event(0, 0, Event::BeginHibernate),
            vec![Effect::StopServing]
        );
        assert!(!c.resident);
    }

    // Tier-2: a hibernated-owned cell re-activates when its alarm comes due, then
    // fires (sticky — same epoch, a local restore).
    #[test]
    fn tier2_self_wake_reactivates_and_fires() {
        let mut c = resident_cell();
        c.on_event(
            0,
            0,
            Event::ArmAlarm {
                gen: 8,
                due_wall_ms: 1_000,
            },
        );
        c.on_event(0, 0, Event::BeginHibernate);
        c.on_event(0, 0, Event::WakeEntryOk);
        assert!(!c.resident, "hibernated");
        // not due: stays hibernated
        assert!(c.on_event(0, 500, Event::Tick).is_empty());
        // due: tier-2 restore
        assert_eq!(
            c.on_event(0, 1_000, Event::Tick),
            vec![Effect::RestoreTruth { epoch: 1 }]
        );
        assert_eq!(
            c.on_event(0, 1_000, Event::RestoreOk { alarm: c.alarm }),
            vec![Effect::StartRuntime { epoch: 1 }]
        );
        assert_eq!(
            c.on_event(0, 1_000, Event::RuntimeReady),
            vec![Effect::PublishResident { epoch: 1 }]
        );
        assert_eq!(
            c.on_event(0, 1_000, Event::PublishOk),
            vec![Effect::StartServing { epoch: 1 }, Effect::DeleteWakeEntries]
        );
        assert!(c.resident);
        // now resident and due: fires
        assert_eq!(
            c.on_event(0, 1_000, Event::Tick),
            vec![Effect::RunAlarm {
                gen: 8,
                retry: 0,
                epoch: 1
            }]
        );
    }

    // `Cell::owned` reproduces the post-CasOk state, so an already-held epoch
    // drives restore→resident through the same transitions as a fresh acquire.
    #[test]
    fn owned_constructor_drives_restore_to_resident() {
        let mut c = Cell::owned("a", 4, "e");
        assert_eq!(
            c.on_event(0, 0, Event::RestoreOk { alarm: None }),
            vec![Effect::StartRuntime { epoch: 4 }]
        );
        assert_eq!(
            c.on_event(0, 0, Event::RuntimeReady),
            vec![Effect::PublishResident { epoch: 4 }]
        );
        assert_eq!(
            c.on_event(0, 0, Event::PublishOk),
            vec![Effect::StartServing { epoch: 4 }, Effect::DeleteWakeEntries]
        );
        assert!(c.ready());
    }

    #[test]
    fn own_record_advances_epoch() {
        let mut c = Cell::new("a");
        c.on_event(0, 0, Event::Activate);
        let ops = c.on_event(
            0,
            0,
            Event::GetOwner {
                owner: owner("a", 7),
                etag: "e".into(),
            },
        );
        assert_eq!(
            ops,
            vec![Effect::CasWrite {
                etag: "e".into(),
                epoch: 8,
                takeover: false
            }]
        );
    }

    #[test]
    fn foreign_dead_owner_is_taken_over() {
        let mut c = Cell::new("a");
        c.on_event(0, 0, Event::Activate);
        let ops = c.on_event(
            0,
            0,
            Event::GetOwner {
                owner: owner("b", 4),
                etag: "e".into(),
            },
        );
        assert_eq!(ops, vec![Effect::GetOwnerLease { node: "b".into() }]);
        let ops = c.on_event(0, 0, Event::OwnerLive { live: false });
        assert_eq!(
            ops,
            vec![Effect::CasWrite {
                etag: "e".into(),
                epoch: 5,
                takeover: true
            }]
        );
    }

    #[test]
    fn live_foreign_owner_is_deferred() {
        let mut c = Cell::new("a");
        c.on_event(0, 0, Event::Activate);
        c.on_event(
            0,
            0,
            Event::GetOwner {
                owner: owner("b", 4),
                etag: "e".into(),
            },
        );
        assert!(c.on_event(0, 0, Event::OwnerLive { live: true }).is_empty());
        assert_eq!(c.phase, Phase::Idle);
    }

    #[test]
    fn rejected_claim_returns_to_idle() {
        let mut c = Cell::new("a");
        c.on_event(0, 0, Event::Activate);
        c.on_event(0, 0, Event::GetMissing);
        assert!(c.on_event(0, 0, Event::CasRejected).is_empty());
        assert_eq!(c.phase, Phase::Idle);
    }

    #[test]
    fn node_fence_stops_a_serving_cell() {
        let mut c = resident_cell();
        assert_eq!(
            c.on_event(0, 0, Event::NodeFenced),
            vec![Effect::StopServing]
        );
        assert_eq!(c.phase, Phase::Fenced);
        assert!(!c.serving && !c.resident);
    }

    #[test]
    fn cas_rejection_while_owned_fences() {
        let mut c = resident_cell();
        assert_eq!(
            c.on_event(0, 0, Event::CasRejected),
            vec![Effect::StopServing]
        );
        assert_eq!(c.phase, Phase::Fenced);
    }

    // ---- alarm ----

    // Arm -> the due tick runs the handler (run-first) -> success consumes it.
    #[test]
    fn alarm_arms_fires_and_consumes_on_success() {
        let mut c = resident_cell();
        assert_eq!(
            c.on_event(
                0,
                0,
                Event::ArmAlarm {
                    gen: 3,
                    due_wall_ms: 500
                }
            ),
            vec![Effect::ArmDurable {
                gen: 3,
                due_wall_ms: 500
            }]
        );
        // not due yet
        assert!(c.on_event(0, 400, Event::Tick).is_empty());
        // due: run-first
        assert_eq!(
            c.on_event(0, 500, Event::Tick),
            vec![Effect::RunAlarm {
                gen: 3,
                retry: 0,
                epoch: 1
            }]
        );
        // running: no double-fire on the next tick
        assert!(c.on_event(0, 600, Event::Tick).is_empty());
        // success consumes durably
        assert_eq!(
            c.on_event(
                0,
                600,
                Event::AlarmOutcome {
                    gen: 3,
                    ok: true,
                    counts_against_limit: true
                }
            ),
            vec![Effect::ConsumeAlarm { gen: 3 }]
        );
        assert!(c.alarm.is_none());
    }

    // Failures reschedule the due time forward (production's backoff), and the
    // seventh COUNTED failure hits the ceiling and abandons — production's
    // policy, driven through `on_event`.
    #[test]
    fn alarm_retries_then_abandons_at_the_ceiling() {
        let mut c = resident_cell();
        c.on_event(
            0,
            0,
            Event::ArmAlarm {
                gen: 9,
                due_wall_ms: 0,
            },
        );
        let mut wall = 0;
        for retry in 0..6 {
            let run = c.on_event(0, wall, Event::Tick);
            assert_eq!(
                run,
                vec![Effect::RunAlarm {
                    gen: 9,
                    retry,
                    epoch: 1
                }]
            );
            let out = c.on_event(
                0,
                wall,
                Event::AlarmOutcome {
                    gen: 9,
                    ok: false,
                    counts_against_limit: true,
                },
            );
            assert!(out.is_empty(), "a retry does not consume");
            // advance past the max backoff (2000 * 2^6) for the next fire
            wall += 200_000;
        }
        // the seventh counted failure hits the ceiling and abandons durably
        assert_eq!(
            c.on_event(0, wall, Event::Tick),
            vec![Effect::RunAlarm {
                gen: 9,
                retry: 6,
                epoch: 1
            }]
        );
        assert_eq!(
            c.on_event(
                0,
                wall,
                Event::AlarmOutcome {
                    gen: 9,
                    ok: false,
                    counts_against_limit: true
                }
            ),
            vec![Effect::ConsumeAlarm { gen: 9 }]
        );
        assert!(c.alarm.is_none());
    }

    // An excused failure (counts_against_limit=false) reschedules but never
    // reaches the ceiling — it retries indefinitely.
    #[test]
    fn an_uncounted_failure_never_abandons() {
        let mut c = resident_cell();
        c.on_event(
            0,
            0,
            Event::ArmAlarm {
                gen: 4,
                due_wall_ms: 0,
            },
        );
        let mut wall = 0;
        for _ in 0..20 {
            c.on_event(0, wall, Event::Tick);
            let out = c.on_event(
                0,
                wall,
                Event::AlarmOutcome {
                    gen: 4,
                    ok: false,
                    counts_against_limit: false,
                },
            );
            assert!(out.is_empty(), "excused failure never consumes");
            wall += 200_000;
        }
        assert!(c.alarm.is_some());
    }

    // An alarm never fires before its due time (I5), by the firing node's clock.
    #[test]
    fn alarm_never_fires_before_due() {
        let mut c = resident_cell();
        c.on_event(
            0,
            0,
            Event::ArmAlarm {
                gen: 1,
                due_wall_ms: 1_000,
            },
        );
        for wall in [0, 100, 500, 999] {
            assert!(
                c.on_event(0, wall, Event::Tick).is_empty(),
                "fired early at {wall}"
            );
        }
        assert!(
            !c.on_event(0, 1_000, Event::Tick).is_empty(),
            "should fire at due"
        );
    }

    // A non-resident owner (restoring) does not fire.
    #[test]
    fn alarm_does_not_fire_before_resident() {
        let mut c = Cell::new("a");
        c.on_event(0, 0, Event::Activate);
        c.on_event(0, 0, Event::GetMissing);
        c.on_event(
            0,
            0,
            Event::CasOk {
                epoch: 1,
                etag: "e".into(),
            },
        );
        // Owned + serving but NOT resident (restore not done); a heap alarm...
        assert!(!c.resident);
        // ...even if due, no fire until resident.
        assert!(c.on_event(0, 9_999, Event::Tick).is_empty());
    }
}
