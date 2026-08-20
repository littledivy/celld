//! Unit tests for celld_logic::wake, kept private — celld/ ships verbatim.

#[cfg(test)]
mod tests {
    use celld_logic::wake::*;
    use celld_logic::Ms;
    use std::collections::BTreeSet;

    /// Deterministic in-memory object store. `BTreeSet` gives S3's
    /// lexicographic list order for free; `fail_next` scripts transient errors
    /// on the next N mutating ops. A richer fault-injecting store can replace
    /// it; this is the PoC oracle.
    #[derive(Default)]
    struct MemStore {
        objects: BTreeSet<String>,
        fail_next: u32,
        mutations: u32,
        /// A tripped op APPLIES its mutation and then reports the error —
        /// the ambiguous completion a timeout produces. Storage timeouts
        /// (added 2026-08-01) make this the common failure shape: the
        /// request may well have landed at the server before the deadline.
        ambiguous: bool,
    }

    impl MemStore {
        fn tripped(&mut self) -> bool {
            if self.fail_next > 0 {
                self.fail_next -= 1;
                true
            } else {
                false
            }
        }
        fn has(&self, key: &str) -> bool {
            self.objects.contains(key)
        }
        fn put(&mut self, key: &str, _body: &[u8]) -> Result<(), ()> {
            if self.tripped() {
                if self.ambiguous {
                    self.mutations += 1;
                    self.objects.insert(key.to_string());
                }
                return Err(());
            }
            self.mutations += 1;
            self.objects.insert(key.to_string());
            Ok(())
        }
        fn list(&self, prefix: &str) -> Vec<String> {
            self.objects
                .range(prefix.to_string()..)
                .take_while(|k| k.starts_with(prefix))
                .cloned()
                .collect()
        }
        fn delete(&mut self, key: &str) -> Result<(), ()> {
            if self.tripped() {
                if self.ambiguous {
                    self.mutations += 1;
                    self.objects.remove(key);
                }
                return Err(());
            }
            self.mutations += 1;
            self.objects.remove(key);
            Ok(())
        }
    }

    /// Drive one cell's plan to completion — the test executor for
    /// `WakeCore::reconcile_plan`, with `WakeFlusher::reconcile`'s outcome
    /// rules: a failed PUT keeps core state unchanged so the next tick
    /// retries; a failed delete drops matching state anyway (a stale entry
    /// is one spurious wake, the cheaper error).
    fn reconcile(
        core: &mut WakeCore,
        store: &mut MemStore,
        cell: &str,
        next_alarm_ms: Ms,
        consume_durable: bool,
    ) {
        let mut plan = core.reconcile_plan(cell, next_alarm_ms, consume_durable);
        while let Some(step) = plan.next(core) {
            match step {
                Step::Put { key, due_ms, body } => match store.put(&key, body.as_bytes()) {
                    Ok(()) => plan.put_done(core, key, due_ms),
                    Err(()) => plan.put_failed(),
                },
                Step::Delete { key } => {
                    let _ = store.delete(&key);
                    plan.delete_done(core, &key);
                }
            }
        }
    }

    /// One maintenance cycle for one cell — the composition production's
    /// sweep tick performs. Returns the updated activation hint: `-1` once
    /// the mirror is consumed and nothing is tracked anymore.
    fn sweep_cell(
        core: &mut WakeCore,
        store: &mut MemStore,
        cell: &str,
        mirror_ms: Ms,
        hint_ms: Ms,
        consume_durable: bool,
    ) -> Ms {
        if should_adopt_hint(core.tracks(cell), hint_ms) {
            core.adopt(cell, hint_ms);
        }
        reconcile(core, store, cell, mirror_ms, consume_durable);
        if mirror_ms < 0 && !core.tracks(cell) {
            -1
        } else {
            hint_ms
        }
    }

    /// Seeded LCG: deterministic schedules that reproduce on failure — the
    /// discipline every DST driver owes.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 >> 16
        }
    }

    // The pure transition's op shapes (relocated from celld_logic::wake): nothing
    // armed is a no-op; arming PUTs; a proven entry idles; re-arming across a
    // minute puts the new key before deleting the old; consuming deletes.
    #[test]
    fn decide_emits_the_right_ops() {
        let mut c = WakeCore::new();
        assert!(c.decide("c", -1, true).is_empty());
        let ops = c.decide("c", 5_000, true);
        assert!(matches!(ops.as_slice(), [Op::Put { due_ms: 5_000, .. }]));
        c.confirm_put("c", 5_000, entry_key(5_000, "c"));
        assert!(c.decide("c", 5_000, true).is_empty());
        let ops = c.decide("c", 120_000, true);
        assert!(matches!(
            ops.as_slice(),
            [
                Op::Put {
                    due_ms: 120_000,
                    ..
                },
                Op::Delete { .. }
            ]
        ));
        assert!(matches!(
            c.decide("c", -1, true).as_slice(),
            [Op::Delete { .. }]
        ));
    }

    // Arm-time decision: uncovered or tightening arms pay a synchronous PUT;
    // covered same-minute re-arms and postponements are free. An adopted,
    // unproven entry never satisfies an ack.
    #[test]
    fn arm_pays_only_for_tightening() {
        let mut c = WakeCore::new();
        assert!(c.arm("c", -1).is_none(), "deletes are never synchronous");
        assert!(matches!(
            c.arm("c", 120_000),
            Some(Op::Put {
                due_ms: 120_000,
                ..
            })
        ));
        c.confirm_put("c", 120_000, entry_key(120_000, "c"));
        assert!(c.arm("c", 120_000).is_none(), "same minute is covered");
        assert!(c.arm("c", 150_000).is_none(), "same minute is covered");
        assert!(c.arm("c", 300_000).is_none(), "postponement is lazy");
        assert!(
            matches!(c.arm("c", 5_000), Some(Op::Put { due_ms: 5_000, .. })),
            "tightening below the covered minute pays"
        );
        let mut adopted = WakeCore::new();
        adopted.adopt("c", 5_000);
        assert!(adopted.arm("c", 5_000).is_some(), "unproven never acks");
    }

    // FIXED 2026-08-02 (was a real deep-gate SIGKILL failure): arm's
    // same-or-earlier dedup
    // (`e.key <= want`) can ride on an entry a concurrent consume is deleting,
    // leaving a re-armed alarm entryless — the deep-gate "acked arm left no
    // durable wake entry at SIGKILL" failure. A1 fires and is consumed with
    // nothing pending, so the sweep decides Delete{K1}; in the async window
    // before the delete lands, a fetch re-arms A2 at a LATER minute. `arm` sees
    // K1 still verified and covering, returns None (no PUT), and the delete then
    // removes K1 — A2 was acked but has no durable entry. The one-liner
    // `<= -> ==` was NOT the fix: it orphans the old entry on every
    // postponement (arm cannot express the put-before-delete move). The fix
    // is consume/arm coordination — `decide` marks the entry delete-pending,
    // an arm in the window CANCELS that delete, and the executor re-checks
    // via `take_delete` immediately before performing it.
    // The immortal-orphan reclaim (item-6 audit): the due scan adopts the
    // entry that woke a cell, and when the restored durable truth has NO
    // alarm, the shell reconciles against the empty truth — restored_alarm
    // spawns reconcile(cell, -1, true). This pins the core half of that
    // trigger: an adopted entry with no alarm behind it decides into a
    // delete, and after retire the cell is untracked, so the next scan tick
    // finds nothing and the wake never repeats. Without the trigger the
    // entry was re-adopted and re-woke the cell every tick, forever.
    #[test]
    fn a_scan_adopted_entry_with_no_restored_alarm_is_reclaimed() {
        let mut core = WakeCore::new();
        let scanned_minute = 60_000;
        core.adopt("c", scanned_minute);
        let key = entry_key(scanned_minute, "c");
        assert!(matches!(
            core.decide("c", -1, true).as_slice(),
            [Op::Delete { key: k }] if *k == key
        ));
        assert!(core.take_delete("c", &key));
        core.retire("c", &key);
        assert!(!core.tracks("c"), "reclaimed: nothing left to re-wake on");
    }

    #[test]
    fn arm_during_a_consume_delete_never_leaves_an_alarm_entryless() {
        use std::collections::HashSet;
        let mut core = WakeCore::new();
        let mut bucket: HashSet<String> = HashSet::new();
        let (m1, m2) = (60_000, 180_000); // minute 1, minute 3 (a postponement)
        let k1 = entry_key(m1, "c");
        // A1 armed at m1, entry proven durable (the arm-time PUT + confirm).
        assert!(matches!(core.arm("c", m1), Some(Op::Put { .. })));
        bucket.insert(k1.clone());
        core.confirm_put("c", m1, k1.clone());
        // A1 fires, consumed, nothing pending: the sweep decides to delete K1
        // (async — retire has NOT run yet).
        assert!(matches!(
            core.decide("c", -1, true).as_slice(),
            [Op::Delete { .. }]
        ));
        // In that window, a fetch re-arms A2 at a later minute. The arm-time
        // gate must guarantee A2 is durably covered before it acks.
        if let Some(Op::Put { key, .. }) = core.arm("c", m2) {
            bucket.insert(key.clone());
            core.confirm_put("c", m2, key);
        }
        // The consume's delete + retire now run — through the same guard the
        // real executor uses.
        if core.take_delete("c", &k1) {
            bucket.remove(&k1);
            core.retire("c", &k1);
        }
        // A2 was acknowledged to the app; a durable covering entry MUST remain.
        assert!(
            !bucket.is_empty(),
            "re-armed alarm left entryless (the SIGKILL failure)"
        );
    }

    // FIXED 2026-08-04: past `take_delete` the delete is on the wire and
    // nothing can cancel it, so an arm must not ride on the entry either —
    // the pre-fix `key <= want` dedup did, acking an alarm whose entry then
    // vanished with no belief left to repair it (wake_liveness seed 26).
    // The arm pays a PUT instead, and the executor sequences that PUT after
    // the in-flight delete settles: concurrent same-key writes have no
    // order at the store.
    #[test]
    fn arm_during_an_in_flight_delete_pays_a_put() {
        let m1 = 60_000;
        // Same-minute re-arm (the S3 same-key race) and a later minute.
        for due in [61_000, 180_000] {
            let mut core = WakeCore::new();
            let k1 = entry_key(m1, "c");
            core.confirm_put("c", m1, k1.clone());
            assert!(matches!(
                core.decide("c", -1, true).as_slice(),
                [Op::Delete { .. }]
            ));
            assert!(core.take_delete("c", &k1), "handed out: on the wire");
            // The window: the entry is vanishing and covers nothing.
            assert!(!core.covered("c", m1));
            assert!(core.delete_in_flight("c"));
            let Some(Op::Put { key, due_ms }) = core.arm("c", due) else {
                panic!("an arm in the in-flight window must pay a PUT");
            };
            // The executor sequences: the delete settles, then the PUT.
            core.retire("c", &k1);
            assert!(!core.delete_in_flight("c"));
            core.confirm_put("c", due_ms, key);
            assert!(core.covered("c", due));
        }
    }

    // A settle for a re-armed alarm while the consume-delete flies must
    // re-assert the entry — before the fix, a same-key settle concluded
    // "already present, nothing to do" about an entry that was vanishing.
    // And the in-flight delete is never issued twice.
    #[test]
    fn a_reconcile_during_an_in_flight_delete_reasserts() {
        let mut core = WakeCore::new();
        let k1 = entry_key(60_000, "c");
        core.confirm_put("c", 60_000, k1.clone());
        core.decide("c", -1, true);
        assert!(core.take_delete("c", &k1));
        assert!(matches!(
            core.decide("c", 61_000, true).as_slice(),
            [Op::Put { .. }]
        ));
        assert!(
            core.decide("c", -1, true).is_empty(),
            "an in-flight delete must not be issued twice"
        );
    }

    // FIXED 2026-08-14 (denoland/celld#146, reported with a model + repro by
    // mizchi): a move-delete is handed out AFTER the replacement PUT
    // confirmed, so `flushed` already held the new key and the old per-entry
    // `deleting` flag had nowhere to live — `delete_in_flight` answered
    // false while DELETE(old key) was on the wire. An arm that tightened
    // the alarm back onto that minute PUT the same key concurrently with
    // its own delete; the store gives concurrent same-key writes no order,
    // so the delete could land second and erase the acknowledged alarm's
    // only entry. The fix tracks handed-out delete keys per cell.

    /// Postpone EARLY -> LATE, taking the plan as far as the old-key delete.
    fn hand_out_move_delete(core: &mut WakeCore) -> Reconcile {
        const CELL: &str = "alarm-cell";
        core.confirm_put(CELL, 60_000, entry_key(60_000, CELL));
        let mut plan = core.reconcile_plan(CELL, 120_000, true);
        let Some(Step::Put { key, due_ms, .. }) = plan.next(core) else {
            panic!("the replacement put must precede the move delete")
        };
        plan.put_done(core, key, due_ms);
        let Some(Step::Delete { key }) = plan.next(core) else {
            panic!("the old key must be deleted")
        };
        assert_eq!(key, entry_key(60_000, CELL));
        plan
    }

    #[test]
    fn a_handed_out_move_delete_blocks_same_cell_puts() {
        let mut core = WakeCore::new();
        let mut plan = hand_out_move_delete(&mut core);

        assert!(
            core.delete_in_flight("alarm-cell"),
            "a move delete is on the wire, so a same-key arm PUT must be \
             sequenced after it"
        );
        // The alarm tightens back onto the minute being deleted: the arm
        // pays a PUT, and the executor's gate holds it until the delete
        // settles.
        assert!(
            core.arm("alarm-cell", 60_000).is_some(),
            "an arm onto the deleted key cannot ride on the moved entry"
        );

        plan.delete_done(&mut core, &entry_key(60_000, "alarm-cell"));
        assert!(
            !core.delete_in_flight("alarm-cell"),
            "the settled delete releases the gate"
        );
        assert!(
            core.covered("alarm-cell", 120_000),
            "retiring the old key must not drop belief in the replacement"
        );
    }

    // The arm gate asks about its own key, not about the cell. Only a delete
    // of the key an arm is about to PUT can race that PUT, so parking an arm
    // behind the move-delete that every alarm-minute change performs would
    // hold a response behind store latency for a key the arm never touches.
    #[test]
    fn the_gate_an_arm_waits_on_is_scoped_to_its_own_key() {
        let mut core = WakeCore::new();
        let _plan = hand_out_move_delete(&mut core);
        let erased = entry_key(60_000, "alarm-cell");

        assert!(
            core.key_delete_in_flight("alarm-cell", &erased),
            "an arm of the key being erased must wait for that delete"
        );
        assert!(
            !core.key_delete_in_flight("alarm-cell", &entry_key(120_000, "alarm-cell")),
            "the replacement key has no delete on the wire, so an arm of it \
             must not wait"
        );
        assert!(
            !core.key_delete_in_flight("alarm-cell", &entry_key(180_000, "alarm-cell")),
            "an unrelated minute cannot be raced by this delete either"
        );
        assert!(
            core.delete_in_flight("alarm-cell"),
            "a fresh reconcile has not planned yet, so it cannot name its key \
             and must still assume the whole cell"
        );
    }

    #[test]
    fn a_settled_move_delete_leaves_the_cell_armable_again() {
        let mut core = WakeCore::new();
        let mut plan = hand_out_move_delete(&mut core);
        plan.delete_done(&mut core, &entry_key(60_000, "alarm-cell"));

        let op = core.arm("alarm-cell", 60_000);
        assert!(op.is_some(), "tightening the alarm pays a PUT");
        assert!(
            !core.delete_in_flight("alarm-cell"),
            "nothing is on the wire, so that PUT is not sequenced behind \
             anything"
        );
    }

    /// The consume path keeps its cancel-on-arm window: an arm that rides in
    /// before the delete is handed out owns the entry, and the delete is
    /// dropped.
    #[test]
    fn an_arm_still_cancels_a_pending_consume_delete() {
        let mut core = WakeCore::new();
        core.confirm_put("alarm-cell", 60_000, entry_key(60_000, "alarm-cell"));
        let mut plan = core.reconcile_plan("alarm-cell", -1, true);

        assert!(
            core.arm("alarm-cell", 60_000).is_none(),
            "the entry still covers"
        );
        assert!(
            plan.next(&mut core).is_none(),
            "the arm cancelled the consume delete"
        );
        assert!(
            !core.delete_in_flight("alarm-cell"),
            "a cancelled delete never reached the wire"
        );
        assert!(core.covered("alarm-cell", 60_000), "the arm owns the entry");
    }

    // A consumed alarm's entry outlives the local commit until that commit is
    // replicated: deleting earlier and then losing the commit to the
    // replication lag would leave replicated truth armed with no entry — the
    // one unrecoverable state.
    #[test]
    fn consume_delete_waits_for_replication() {
        let mut c = WakeCore::new();
        c.confirm_put("c", 5_000, entry_key(5_000, "c"));
        assert!(c.decide("c", -1, false).is_empty(), "unreplicated: hold");
        assert!(c.tracks("c"));
        assert!(matches!(
            c.decide("c", -1, true).as_slice(),
            [Op::Delete { .. }]
        ));
    }

    // Put-before-delete plus key-matched retire: after the new entry is
    // confirmed, deleting the old key must not drop belief in the new one,
    // and no point in the schedule leaves the armed alarm entryless.
    #[test]
    fn moved_entry_is_never_absent_mid_schedule() {
        let mut core = WakeCore::new();
        let mut store = MemStore::default();
        reconcile(&mut core, &mut store, "c", 5_000, true);
        assert!(core.covered("c", 5_000));

        // Move across a minute with the DELETE tripping: the new entry is
        // already present and believed; the stale old entry is one spurious
        // wake, retried or ignored — never a lost wake.
        store.fail_next = 0;
        let ops = core.decide("c", 120_000, true);
        let [Op::Put {
            key: new_key,
            due_ms,
        }, Op::Delete { key: old_key }] = ops.as_slice()
        else {
            panic!("expected put-then-delete")
        };
        assert!(store.put(new_key, b"{}").is_ok());
        core.confirm_put("c", *due_ms, new_key.clone());
        // crash before the delete: both entries exist, coverage holds
        assert!(store.has(new_key) && store.has(old_key));
        assert!(core.covered("c", 120_000));
        // the delete finally runs; retiring the old key keeps the new belief
        let _ = store.delete(old_key);
        core.retire("c", old_key);
        assert!(core.covered("c", 120_000), "retire must match keys");
    }

    // A cell revived anywhere but the process that hibernated it has an entry
    // this core never PUT. Before adoption, consuming that alarm produced no
    // Delete and the entry outlived it forever.
    #[test]
    fn adopted_entry_is_deleted_when_its_alarm_is_consumed() {
        let mut c = WakeCore::new();
        assert!(
            c.decide("c", -1, true).is_empty(),
            "no record, nothing to delete"
        );
        c.adopt("c", 5_000);
        assert!(c.tracks("c"));
        assert!(matches!(
            c.decide("c", -1, true).as_slice(),
            [Op::Delete { .. }]
        ));
    }

    // Adopted is believed-present but unproven: the fail-closed gate must
    // reject it until a PUT is re-asserted and lands.
    #[test]
    fn adopted_entry_is_unproven_until_asserted() {
        let mut c = WakeCore::new();
        c.adopt("c", 5_000);
        assert!(!c.covered("c", 5_000));
        assert!(matches!(
            c.decide("c", 5_000, true).as_slice(),
            [Op::Put { .. }]
        ));
        c.confirm_put("c", 5_000, entry_key(5_000, "c"));
        assert!(c.covered("c", 5_000));
        assert!(c.decide("c", 5_000, true).is_empty());
    }

    // Two alarms in one minute share a key: the adopted entry is re-asserted,
    // not deleted and rewritten.
    #[test]
    fn alarms_in_one_minute_share_an_entry() {
        let mut c = WakeCore::new();
        c.adopt("c", 5_000);
        assert_eq!(entry_key(5_000, "c"), entry_key(45_000, "c"));
        assert!(matches!(
            c.decide("c", 45_000, true).as_slice(),
            [Op::Put { .. }]
        ));
    }

    #[test]
    fn adopt_never_overwrites_a_proven_entry() {
        let mut c = WakeCore::new();
        c.confirm_put("c", 5_000, entry_key(5_000, "c"));
        c.adopt("c", 999_000);
        assert!(
            c.covered("c", 5_000),
            "adoption must not unverify a real PUT"
        );
    }

    // The store swaps cleanly for the real client, and the durability contract
    // holds end to end: arm ⟹ a proven entry exists at the right key; re-arm
    // across a minute moves it; consume removes it once replicated.
    #[test]
    fn reconcile_drives_the_port_through_the_lifecycle() {
        let mut core = WakeCore::new();
        let mut store = MemStore::default();
        let cell = "Agent:room/42";

        reconcile(&mut core, &mut store, cell, 5_000, true);
        assert!(store.has(&entry_key(5_000, cell)));
        assert!(core.covered(cell, 5_000));

        // same minute: one key covers both, no churn
        reconcile(&mut core, &mut store, cell, 45_000, true);
        assert!(store.has(&entry_key(5_000, cell)));
        assert_eq!(store.objects.len(), 1);

        // next minute: old entry gone, new present
        reconcile(&mut core, &mut store, cell, 120_000, true);
        assert!(!store.has(&entry_key(5_000, cell)));
        assert!(store.has(&entry_key(120_000, cell)));
        assert!(core.covered(cell, 120_000));

        // consumed but unreplicated: the entry holds its ground
        reconcile(&mut core, &mut store, cell, -1, false);
        assert!(store.has(&entry_key(120_000, cell)));
        assert!(core.tracks(cell));

        // replicated: no entry, no tracking
        reconcile(&mut core, &mut store, cell, -1, true);
        assert!(store.objects.is_empty());
        assert!(!core.tracks(cell));
    }

    // A transient PUT failure must never leave an armed alarm silently
    // uncovered: the core keeps state so the next tick retries, and coverage
    // only becomes true once the entry is really there.
    #[test]
    fn transient_put_failure_is_retried_never_silently_absent() {
        let mut core = WakeCore::new();
        let mut store = MemStore {
            fail_next: 1,
            ..Default::default()
        };
        let cell = "Agent:x";

        reconcile(&mut core, &mut store, cell, 9_000, true); // PUT trips
        assert!(!store.has(&entry_key(9_000, cell)));
        assert!(
            !core.covered(cell, 9_000),
            "must not claim coverage it lacks"
        );

        reconcile(&mut core, &mut store, cell, 9_000, true); // next tick retries
        assert!(store.has(&entry_key(9_000, cell)));
        assert!(core.covered(cell, 9_000));
    }

    // The cross-cutting invariant, checked after every step of a seeded random
    // schedule with injected transient faults: once a reconcile settles (a
    // retry with no fault), the core's belief and the bucket agree exactly —
    // covered(cell, a) ⟺ the entry for a is present and no other entry is.
    #[test]
    fn seeded_schedule_keeps_core_and_bucket_in_agreement() {
        let cells = ["a/1", "a/2", "b/3"];
        let mut rng = Lcg(0x5eed_1234_dead_beef);
        for trial in 0..64u64 {
            let mut core = WakeCore::new();
            let mut store = MemStore::default();
            let mut armed: [Ms; 3] = [-1, -1, -1];
            for _ in 0..40 {
                let i = (rng.next() % 3) as usize;
                let cell = cells[i];
                // arm to a random minute, or consume
                let alarm: Ms = match rng.next() % 4 {
                    0 => -1,
                    _ => ((rng.next() % 30) as Ms) * 60_000 + 1_000,
                };
                store.fail_next = (rng.next() % 2) as u32; // sometimes one fault
                reconcile(&mut core, &mut store, cell, alarm, true);
                store.fail_next = 0;
                reconcile(&mut core, &mut store, cell, alarm, true); // settle
                armed[i] = alarm;

                for (j, c) in cells.iter().enumerate() {
                    let want = armed[j];
                    if want < 0 {
                        // consumed: the core forgets it. A tripped delete may
                        // leave a stale entry in the bucket — accepted, it costs
                        // one spurious wake — so we assert belief, not the store.
                        assert!(!core.tracks(c), "trial {trial}: {c} should be clear");
                    } else {
                        // armed: belief and bucket agree at the wanted key.
                        assert!(core.covered(c, want), "trial {trial}: {c} uncovered");
                        assert!(store.has(&entry_key(want, c)));
                    }
                }
            }
        }
    }

    // The lost-wake invariant under the arm-time contract, checked after EVERY
    // fault-injected step, not only at settle points: while replicated truth
    // holds an armed alarm, some entry for the cell exists at or before the
    // armed minute. Schedules mix acked arms (synchronous PUT), postponements
    // (lazy), consumes with replication lag, transient faults, and crash —
    // restart rebuilds belief by adopting the surviving bucket entries.
    #[test]
    fn replicated_armed_truth_is_never_entryless() {
        let cells = ["a/1", "a/2", "b/3"];
        let mut rng = Lcg(0xa11_ce11_f12e_5eed);
        for trial in 0..64u64 {
            let mut core = WakeCore::new();
            let mut store = MemStore::default();
            // per cell: the alarm in replicated truth, and a pending consume
            // whose commit has not replicated yet (steps remaining).
            let mut armed: [Ms; 3] = [-1, -1, -1];
            let mut consume_lag: [u32; 3] = [0, 0, 0];
            let check = |store: &mut MemStore, armed: &[Ms; 3], when: &str| {
                for (j, c) in cells.iter().enumerate() {
                    if armed[j] < 0 {
                        continue;
                    }
                    let bound = entry_key(armed[j], c);
                    let suffix = format!("/{c}");
                    let covered = store
                        .list("wake/")
                        .iter()
                        .any(|k| k.ends_with(&suffix) && *k <= bound);
                    assert!(
                        covered,
                        "trial {trial} {when}: {c} armed at {} but entryless",
                        armed[j]
                    );
                }
            };
            for step in 0..60 {
                let i = (rng.next() % 3) as usize;
                let cell = cells[i];
                // drain replication lag on a pending consume
                if consume_lag[i] > 0 {
                    consume_lag[i] -= 1;
                    if consume_lag[i] == 0 {
                        armed[i] = -1; // the consuming commit replicated
                    }
                    store.fail_next = (rng.next() % 2) as u32;
                    reconcile(&mut core, &mut store, cell, -1, consume_lag[i] == 0);
                    store.fail_next = 0;
                    check(&mut store, &armed, "after consume tick");
                    continue;
                }
                match rng.next() % 5 {
                    // acked arm: the synchronous PUT must land before the arm
                    // is acked; a tripped PUT means the arm fails and truth
                    // does not change.
                    0..=1 => {
                        let due = ((rng.next() % 30) as Ms) * 60_000 + 1_000;
                        let trip = rng.next().is_multiple_of(4);
                        if let Some(Op::Put { key, due_ms }) = core.arm(cell, due) {
                            store.fail_next = u32::from(trip);
                            if store.put(&key, b"{}").is_ok() {
                                core.confirm_put(cell, due_ms, key);
                                armed[i] = due;
                            }
                            store.fail_next = 0;
                        } else {
                            armed[i] = due; // covered: acked without a PUT
                        }
                        check(&mut store, &armed, &format!("after arm step {step}"));
                    }
                    // lazy repair tick (moves postponed entries, retries)
                    2 => {
                        store.fail_next = (rng.next() % 2) as u32;
                        reconcile(&mut core, &mut store, cell, armed[i], false);
                        store.fail_next = 0;
                        check(&mut store, &armed, "after repair tick");
                    }
                    // consume: replicated truth keeps the alarm until the lag
                    // drains; the entry must survive that window.
                    3 => {
                        if armed[i] >= 0 {
                            consume_lag[i] = 1 + (rng.next() % 3) as u32;
                            reconcile(&mut core, &mut store, cell, -1, false);
                            check(&mut store, &armed, "after local consume");
                        }
                    }
                    // crash: belief is lost, the bucket survives; the boot
                    // scan adopts whatever entries exist.
                    _ => {
                        core = WakeCore::new();
                        for key in store.list("wake/") {
                            if let Some((minute_ms, c)) = parse_entry_key(&key) {
                                core.adopt(&c, minute_ms);
                            }
                        }
                        check(&mut store, &armed, "after crash restart");
                    }
                }
            }
        }
    }

    // Op quiescence: for a fixed committed state, repeated maintenance
    // cycles settle — after the cycle that performs the real work, further
    // cycles emit ZERO bucket operations. The fleet violated this for every
    // woken-then-consumed resident cell: the un-consumed activation hint
    // re-adopted a phantom entry and re-deleted it every 5 seconds, forever
    // (measured at 2.5 s of every cycle across 18 phantoms).
    #[test]
    fn consumed_cells_reach_op_quiescence() {
        let mut core = WakeCore::new();
        let mut store = MemStore::default();
        let cell = "Agent:woken";
        // A woken cell: entry present in the bucket, hint latched from the
        // restored alarm, tracked from the wake adoption.
        store.put(&entry_key(5_000, cell), b"{}").unwrap();
        core.adopt(cell, 5_000);
        let mut hint: Ms = 5_000;
        // The alarm fired and consumed: mirror is -1 from here on.
        for cycle in 0..8 {
            let before = store.mutations;
            hint = sweep_cell(&mut core, &mut store, cell, -1, hint, true);
            if cycle >= 1 {
                assert_eq!(
                    store.mutations, before,
                    "cycle {cycle} emitted ops after the consume settled"
                );
            }
        }
        assert_eq!(hint, -1, "the activation hint must be consumed");
        assert!(store.objects.is_empty());

        // The tooth: a driver that never consumes the hint (the production
        // bug) violates quiescence — ops every single cycle.
        let mut core = WakeCore::new();
        let mut store = MemStore::default();
        store.put(&entry_key(5_000, cell), b"{}").unwrap();
        core.adopt(cell, 5_000);
        let mut phantom_ops = 0;
        for _ in 0..4 {
            let before = store.mutations;
            // hint never updated: the stale latch re-adopts each cycle
            sweep_cell(&mut core, &mut store, cell, -1, 5_000, true);
            phantom_ops += store.mutations - before;
        }
        assert!(
            phantom_ops >= 3,
            "the un-consumed hint must loop ops (got {phantom_ops});              if this stops reproducing, the quiescence invariant is vacuous"
        );
    }

    // Quiescence also holds for the armed steady state: a covered armed cell
    // produces no further ops however many cycles pass.
    #[test]
    fn armed_covered_cells_reach_op_quiescence() {
        let mut core = WakeCore::new();
        let mut store = MemStore::default();
        let cell = "Agent:armed";
        let mut hint: Ms = -1;
        sweep_cell(&mut core, &mut store, cell, 300_000, hint, true);
        let settled = store.mutations;
        for _ in 0..8 {
            hint = sweep_cell(&mut core, &mut store, cell, 300_000, hint, true);
        }
        assert_eq!(
            store.mutations, settled,
            "armed steady state must be silent"
        );
        assert!(core.covered(cell, 300_000));
    }

    // Ambiguous completion: with storage timeouts, a failed op may still
    // have APPLIED at the server. The core must never claim coverage it
    // cannot prove, and must never end a settled cycle believing an armed
    // alarm is covered when the bucket disagrees. Runs the same seeded
    // schedule as the agreement test with every fault applying its
    // mutation before reporting failure.
    #[test]
    fn ambiguous_failures_never_produce_false_coverage() {
        let cells = ["a/1", "a/2", "b/3"];
        let mut rng = Lcg(0x0a3b_1907_c0de_5eed);
        for trial in 0..64u64 {
            let mut core = WakeCore::new();
            let mut store = MemStore {
                ambiguous: true,
                ..Default::default()
            };
            let mut armed: [Ms; 3] = [-1, -1, -1];
            for _ in 0..40 {
                let i = (rng.next() % 3) as usize;
                let cell = cells[i];
                let alarm: Ms = match rng.next() % 4 {
                    0 => -1,
                    _ => ((rng.next() % 30) as Ms) * 60_000 + 1_000,
                };
                store.fail_next = (rng.next() % 2) as u32;
                reconcile(&mut core, &mut store, cell, alarm, true);
                store.fail_next = 0;
                reconcile(&mut core, &mut store, cell, alarm, true);
                armed[i] = alarm;

                for (j, c) in cells.iter().enumerate() {
                    // The load-bearing direction: claimed coverage must be
                    // real. An ambiguous PUT that silently applied may leave
                    // the bucket AHEAD of the core's belief (harmless: a
                    // spurious entry), never behind it (a lost wake).
                    if core.covered(c, armed[j]) {
                        assert!(
                            store.has(&entry_key(armed[j], c)),
                            "trial {trial}: {c} claimed coverage the bucket lacks"
                        );
                    }
                    if armed[j] >= 0 {
                        assert!(
                            core.covered(c, armed[j]),
                            "trial {trial}: {c} uncovered after settling"
                        );
                    }
                }
            }
        }
    }

    // The minute bucket, exercised through the pub `entry_key` wrapper — the
    // bucket helper itself is private and does not ship.
    #[test]
    fn minute_buckets_are_civil_utc() {
        let bucket = |due| {
            entry_key(due, "c")
                .strip_prefix("wake/")
                .unwrap()
                .strip_suffix("/c")
                .unwrap()
                .to_string()
        };
        assert_eq!(bucket(0), "1970-01-01T00:00");
        assert_eq!(bucket(59_999), "1970-01-01T00:00");
        assert_eq!(bucket(60_000), "1970-01-01T00:01");
        // 2026-07-24 12:34:56.789 UTC
        assert_eq!(bucket(1_784_896_496_789), "2026-07-24T12:34");
        // leap day
        assert_eq!(bucket(1_709_164_800_000), "2024-02-29T00:00");
    }

    #[test]
    fn entry_keys_round_trip() {
        // The fixture is a scope the charset fence admits. It used to carry a
        // `/`, which no scope can: every route rejects one, so such a key could
        // only ever have come from a poisoned bucket, and `parse_entry_key` now
        // refuses to turn it back into a scope.
        for due in [0i64, 1_784_896_496_789, 1_709_164_800_000] {
            let key = entry_key(due, "Agent:abc.def");
            let (minute_ms, cell) = parse_entry_key(&key).unwrap();
            assert_eq!(cell, "Agent:abc.def");
            assert_eq!(minute_ms, due.div_euclid(60_000) * 60_000);
        }
        assert_eq!(parse_entry_key("wake/garbage"), None);
        assert_eq!(parse_entry_key("deploy/x"), None);
        assert_eq!(
            parse_entry_key("wake/2026-07-24T12:34/Agent:abc/def"),
            None,
            "a key whose scope carries a path segment is not a scope"
        );
    }

    #[test]
    fn entry_keys_sort_by_due_time() {
        let early = entry_key(1_784_896_496_789, "a/cell");
        let late = entry_key(1_784_896_556_789, "a/cell");
        assert!(early < late);
        assert_eq!(early, "wake/2026-07-24T12:34/a/cell");
    }
}
