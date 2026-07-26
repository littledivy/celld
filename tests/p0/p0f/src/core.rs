//! The ownership + alarm-wake state machine — SANS-IO.
//!
//! v1's lock became a 2,175-line async actor that owned the Deno process and
//! litestream, and deadlocked twice (wiki/v1-failure-modes.md class 5). The
//! discipline that prevents that: this module has no async, no I/O, no clock
//! reads, no channels, no locks. It is a pure function of (state, event) ->
//! actions. It cannot deadlock because there is nothing here to await.
//!
//! Extended 2026-07-24 with the wiki/alarms.md lifecycle: alarm truth in the
//! cell's own storage (replication-lagged), fail-closed hibernation behind a
//! durable wake entry, tier-2 heap wake (sticky owner), tier-3 waker hints
//! (advisory, uncoordinated), claim-then-run with owner retries.
#![allow(dead_code)]

/// Set at build time to reproduce v1's run-then-reconcile alarm ordering, to
/// prove the at-most-once invariant actually has teeth.
pub const V1_RUN_FIRST: bool = cfg!(feature = "v1_alarm");
/// Teeth: hibernate even when the wake-entry PUT failed. Breaks I6/I7.
pub const NO_FAIL_CLOSED: bool = cfg!(feature = "no_fail_closed");

pub type Ms = u64;
pub type Etag = u64;
pub type Epoch = u64;
pub type Gen = u64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Own {
    pub node: u8,
    pub epoch: Epoch,
    pub expires_wall_ms: Ms, // wall clock: advisory only, may be skewed
}

/// The node's in-memory view of the cell's alarm row (tier-2 "heap" entry
/// while hibernated; the live scheduler row while resident).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlarmLocal {
    pub gen: Gen,
    pub due_wall_ms: Ms,
    pub attempt: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Tick,
    /// user code on a resident cell called setAlarm (gen assigned durably
    /// unique by the harness)
    ArmAlarm { gen: Gen, due_wall_ms: Ms },
    /// the fail-closed hibernate hook's wake-entry PUT result
    WakeEntryOk,
    WakeEntryFailed,
    /// activation finished restoring the cell's storage; alarm is the
    /// DURABLE truth at restore time (None = no alarm / not yet durable)
    RestoreOk { alarm: Option<AlarmLocal> },
    /// a waker or demand says: this cell may need to be owned/activated here
    WakeHint,
    /// eviction-sweep policy decision (harness-driven adversary)
    BeginHibernate,
    /// the durable claim record of "attempt N of alarm gen runs at epoch E"
    AlarmCommitted { gen: Gen, attempt: u32, epoch: Epoch },
    AlarmCommitFailed { gen: Gen, attempt: u32 },
    /// the handler finished (harness sampled the outcome)
    AlarmOutcome { gen: Gen, ok: bool },
    GetOk { own: Own, etag: Etag },
    GetNotFound,
    GetFailed,
    CasOk { epoch: Epoch, etag: Etag },
    CasRejected, // 412 — someone else moved first
    CasFailed,   // network/timeout
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Get,
    /// Claim the alarm attempt by writing its record BEFORE running the
    /// handler. v1 ran the handler first and reconciled after; that is what
    /// makes an alarm fire twice when ownership moves mid-flight.
    ClaimAlarm { gen: Gen, attempt: u32, epoch: Epoch },
    /// the externally visible part — the thing that must not happen after a
    /// durable success, and never twice for one (gen, attempt)
    RunAlarmHandler { gen: Gen, attempt: u32, epoch: Epoch },
    /// durable truth writes into the cell's replicated storage (lagged)
    ArmDurable { gen: Gen, due_wall_ms: Ms },
    ConsumeAlarm { gen: Gen },
    /// the fail-closed hibernate hook
    PutWakeEntry { gen: Gen, due_wall_ms: Ms },
    /// activation consumed the hints — delete every entry for this cell
    DeleteWakeEntries { upto_gen: Gen },
    /// load durable truth (activation restore, or tier-2 self-wake)
    RestoreTruth,
    CasCreate { epoch: Epoch, expires_wall_ms: Ms },
    CasTakeover { etag: Etag, epoch: Epoch, expires_wall_ms: Ms },
    CasRenew { etag: Etag, epoch: Epoch, expires_wall_ms: Ms },
    StartServing { epoch: Epoch },
    StopServing, // the self-fence
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Idle,
    Probing,
    Claiming { epoch: Epoch },
    Owned { epoch: Epoch, etag: Etag },
    Fenced,
}

pub struct Cell {
    pub node: u8,
    pub state: State,
    pub serving: bool,
    /// MONOTONIC time of the last SUCCESSFUL renewal. Never wall clock —
    /// see p0/P0D-PROTOCOL.md §4: a wall-clock fence never fires if the clock
    /// steps backward.
    pub last_ok_mono: Ms,
    pub ttl: Ms,
    pub inflight: bool,
    /// isolate live + truth loaded. Owned && !resident == hibernated-owned.
    pub resident: bool,
    /// sticky: keep renewing while hibernated (tier-2 heap wake).
    /// lazy (!sticky): stop renewing once hibernated — linger=0, tier-3.
    pub sticky: bool,
    pub alarm: Option<AlarmLocal>,
    /// wake-entry PUT in flight (fail-closed hibernate)
    pub hibernating: bool,
    pub restore_inflight: bool,
    /// took ownership at a fresh epoch and still owes a completed activation
    pub owes_activation: bool,
    /// monotonic time that debt was incurred, for retry backoff
    pub owes_since: Ms,
    pub claim_inflight: Option<(Gen, u32)>,
    /// handler in flight: no re-claim, no hibernate until the outcome lands
    pub running: Option<Gen>,
    /// lease-liveness memory: (etag, first seen at mono). If the etag has not
    /// moved for a full TTL on MY monotonic clock, the owner is dead no matter
    /// what its (possibly skew-inflated) expiry timestamp claims.
    pub seen_lease: Option<(Etag, Ms)>,
    pub backoff_until_mono: Ms,
    /// demand gate: probing only happens on a hint (celld activation is
    /// demand-driven; nodes do not spontaneously acquire cells)
    pub wake_pending: bool,
}

impl Cell {
    pub fn new(node: u8, ttl: Ms, now_mono: Ms, sticky: bool) -> Self {
        Cell { node, state: State::Idle, serving: false, last_ok_mono: now_mono,
               ttl, inflight: false, resident: false, sticky, alarm: None,
               hibernating: false, restore_inflight: false, owes_activation: false,
               owes_since: 0,
               claim_inflight: None,
               running: None, seen_lease: None,
               backoff_until_mono: 0, wake_pending: false }
    }

    fn backoff_for(attempt: u32) -> Ms {
        100u64 << attempt.min(4)
    }

    /// The whole protocol. Pure: no I/O, no awaits, no clock reads.
    pub fn on_event(&mut self, now_mono: Ms, wall_ms: Ms, ev: Event) -> Vec<Action> {
        let mut out = Vec::new();

        // THE SELF-FENCE, evaluated before anything else and on every event.
        // Monotonic only, so a wall-clock step cannot suppress it. A fenced
        // node drops its heap: it may not fire alarms it no longer owns.
        if self.serving && now_mono.saturating_sub(self.last_ok_mono) > self.ttl {
            self.serving = false;
            self.resident = false;
            self.alarm = None;
            self.state = State::Fenced;
            out.push(Action::StopServing);
            return out;
        }

        match (self.state, ev) {
            (State::Idle, Event::WakeHint) => { self.wake_pending = true; }
            (State::Idle, Event::Tick) if !self.inflight && self.wake_pending => {
                self.state = State::Probing;
                self.inflight = true;
                out.push(Action::Get);
            }
            (State::Probing, Event::GetNotFound) => {
                self.inflight = false;
                self.state = State::Claiming { epoch: 1 };
                self.inflight = true;
                out.push(Action::CasCreate { epoch: 1, expires_wall_ms: wall_ms + self.ttl });
            }
            (State::Probing, Event::GetOk { own, etag }) => {
                self.inflight = false;
                let stale_etag = match self.seen_lease {
                    Some((e, first)) if e == etag =>
                        now_mono.saturating_sub(first) > self.ttl,
                    _ => { self.seen_lease = Some((etag, now_mono)); false }
                };
                // Contend if the lease looks expired by WALL clock, or if it
                // has visibly stopped renewing for a full TTL (a skew-inflated
                // expiry must not defer takeover by the skew — wiki/alarms.md).
                // Being wrong costs a rejected CAS, never a second writer.
                if own.expires_wall_ms <= wall_ms || stale_etag {
                    let epoch = own.epoch + 1;
                    self.state = State::Claiming { epoch };
                    self.inflight = true;
                    out.push(Action::CasTakeover { etag, epoch, expires_wall_ms: wall_ms + self.ttl });
                } else {
                    // a live owner exists; the hint is its problem now
                    self.state = State::Idle;
                    self.wake_pending = false;
                }
            }
            (State::Probing, Event::GetFailed) => {
                self.inflight = false;
                self.state = State::Idle;
            }
            (State::Claiming { epoch }, Event::CasOk { etag, .. }) => {
                self.inflight = false;
                self.state = State::Owned { epoch, etag };
                self.last_ok_mono = now_mono;
                self.serving = true;
                self.wake_pending = false;
                // activation includes restore; resident only after RestoreOk
                self.owes_activation = true;
                self.owes_since = now_mono;
                self.restore_inflight = true;
                out.push(Action::StartServing { epoch });
                out.push(Action::RestoreTruth);
            }
            (State::Claiming { .. }, Event::CasRejected) | (State::Claiming { .. }, Event::CasFailed) => {
                self.inflight = false;
                self.state = State::Idle;
            }
            (State::Owned { epoch, etag }, Event::Tick) => {
                // Lazy hibernated owners stop renewing — linger=0. The lease
                // lapses and tier-3 revives the cell elsewhere.
                let renews = self.resident || self.sticky || self.restore_inflight
                    || self.hibernating;
                if !self.inflight && renews {
                    self.inflight = true;
                    out.push(Action::CasRenew { etag, epoch, expires_wall_ms: wall_ms + self.ttl });
                }
                // tier-1: the resident scheduler
                if self.resident && self.serving && self.claim_inflight.is_none()
                    && self.running.is_none() && !self.hibernating
                    && now_mono >= self.backoff_until_mono {
                    if let Some(a) = self.alarm {
                        if wall_ms >= a.due_wall_ms {
                            if V1_RUN_FIRST {
                                // v1's order: run on the belief we own the
                                // cell, reconcile after. This is the bug.
                                self.running = Some(a.gen);
                                out.push(Action::RunAlarmHandler {
                                    gen: a.gen, attempt: a.attempt, epoch });
                            } else {
                                self.claim_inflight = Some((a.gen, a.attempt));
                                out.push(Action::ClaimAlarm {
                                    gen: a.gen, attempt: a.attempt, epoch });
                            }
                        }
                    }
                }
                // Owned but never activated: the CAS won and the restore
                // failed. A sticky owner then renews this lease forever for a
                // cell it is not running, so the alarm is invisible to the
                // waker (no entry yet) AND to the owner-death sweep (this
                // lease is alive). Ownership you do not honour is v1 failure
                // class 5.
                //
                // Not gated on `inflight`: the renewal above sets it every
                // tick and would starve the retry forever. Gated on a backoff
                // for correctness rather than politeness — an immediate retry
                // can restore truth inside the window where a completed
                // alarm's consume has not replicated, and resurrect it (I4').
                if !self.resident && !self.restore_inflight && !self.hibernating
                    && self.alarm.is_none() && self.owes_activation
                    && now_mono.saturating_sub(self.owes_since) > self.ttl
                {
                    self.owes_since = now_mono;
                    self.restore_inflight = true;
                    out.push(Action::RestoreTruth);
                }
                // tier-2: hibernated-owned with a due heap entry — self-wake.
                // Re-acquisition at epoch+1, exactly like any activation:
                // a same-epoch restore would let a superseded lineage's late
                // replication land in ours.
                if !self.resident && !self.restore_inflight && !self.hibernating
                    && !self.inflight {
                    if let Some(a) = self.alarm {
                        if wall_ms >= a.due_wall_ms {
                            self.inflight = true;
                            out.push(Action::CasTakeover { etag, epoch: epoch + 1,
                                expires_wall_ms: wall_ms + self.ttl });
                        }
                    }
                }
            }
            (State::Owned { epoch: old, .. }, Event::CasOk { epoch, etag }) => {
                self.inflight = false;
                self.state = State::Owned { epoch, etag };
                self.last_ok_mono = now_mono; // monotonic
                if epoch != old {
                    // re-acquired at a fresh epoch: activation restores truth
                    self.owes_activation = true;
                    self.owes_since = now_mono;
                    self.restore_inflight = true;
                    out.push(Action::StartServing { epoch });
                    out.push(Action::RestoreTruth);
                }
            }
            (State::Owned { .. }, Event::CasRejected) => {
                // Someone fenced us. Stop immediately; do not wait for the TTL.
                self.inflight = false;
                self.serving = false;
                self.resident = false;
                self.alarm = None;
                self.state = State::Fenced;
                out.push(Action::StopServing);
            }
            (State::Owned { .. }, Event::CasFailed) => {
                self.inflight = false; // retry next tick; fence handles the deadline
            }
            // ---- residency and truth ----
            (State::Owned { .. }, Event::ArmAlarm { gen, due_wall_ms }) if self.resident => {
                self.alarm = Some(AlarmLocal { gen, due_wall_ms, attempt: 0 });
                out.push(Action::ArmDurable { gen, due_wall_ms });
            }
            (State::Owned { .. }, Event::BeginHibernate)
                if self.resident && !self.hibernating && self.claim_inflight.is_none()
                    && self.running.is_none() => {
                match self.alarm {
                    Some(a) => {
                        // FAIL CLOSED: no eviction until the entry is durable
                        self.hibernating = true;
                        out.push(Action::PutWakeEntry { gen: a.gen, due_wall_ms: a.due_wall_ms });
                    }
                    None => { self.resident = false; }
                }
            }
            (State::Owned { .. }, Event::WakeEntryOk) if self.hibernating => {
                self.hibernating = false;
                // Re-check activity AFTER the entry PUT round trip: the alarm
                // may have started firing inside the window. Completing the
                // eviction anyway hibernates a mid-handler cell and invites a
                // stale-truth refire on re-wake (found by seed 14641).
                if self.running.is_none() && self.claim_inflight.is_none() {
                    self.resident = false; // heap keeps self.alarm (tier-2)
                }
            }
            (State::Owned { .. }, Event::WakeEntryFailed) if self.hibernating => {
                self.hibernating = false;
                if NO_FAIL_CLOSED {
                    self.resident = false; // teeth: evict anyway — loses wakes
                }
                // else: stay resident; the pin is the fallback
            }
            // A restore we are no longer waiting for is stale: two activations
            // can be in flight at once (a retry plus a fresh-epoch CasOk), and
            // the late response used to re-arm an alarm the completed run had
            // already cleared, which then reran after durable success (I4',
            // seed 1795). Applying only the response we are expecting makes a
            // duplicate activation harmless.
            (State::Owned { .. }, Event::RestoreOk { .. }) if !self.restore_inflight => {}
            (State::Owned { .. }, Event::RestoreOk { alarm }) => {
                self.restore_inflight = false;
                self.owes_activation = false;
                self.resident = true;
                self.alarm = alarm; // durable truth wins over any heap value
                let upto = alarm.map(|a| a.gen).unwrap_or(Gen::MAX);
                out.push(Action::DeleteWakeEntries { upto_gen: upto.saturating_sub(1) });
            }
            (State::Owned { epoch, etag }, Event::WakeHint) if !self.resident
                && !self.restore_inflight && !self.hibernating && !self.inflight => {
                // a waker noticed our hibernated cell has a due entry:
                // re-acquire at epoch+1, then restore — never a stale-epoch
                // restore
                self.inflight = true;
                out.push(Action::CasTakeover { etag, epoch: epoch + 1,
                    expires_wall_ms: wall_ms + self.ttl });
            }
            // ---- alarm claim-then-run ----
            (State::Owned { epoch, .. }, Event::AlarmCommitted { gen, attempt, epoch: e }) => {
                self.claim_inflight = None;
                // only run if the claim landed at the epoch we still hold AND
                // we are still serving+resident — re-checked after the trip
                if e == epoch && self.serving && self.resident {
                    self.running = Some(gen);
                    out.push(Action::RunAlarmHandler { gen, attempt, epoch });
                }
            }
            (_, Event::AlarmCommitFailed { gen, attempt }) => {
                self.claim_inflight = None;
                // attempt collided (or we were fenced): bump and back off
                if let Some(a) = &mut self.alarm {
                    if a.gen == gen && a.attempt == attempt {
                        a.attempt += 1;
                        self.backoff_until_mono = now_mono + Self::backoff_for(a.attempt);
                    }
                }
            }
            (State::Owned { .. }, Event::AlarmOutcome { gen, ok }) => {
                if self.running == Some(gen) { self.running = None; }
                if let Some(a) = self.alarm {
                    if a.gen == gen {
                        if ok {
                            self.alarm = None;
                            out.push(Action::ConsumeAlarm { gen });
                        } else if a.attempt + 1 >= 6 {
                            // DO's retry ceiling: counted failures abandon the
                            // alarm (a durable delete), api__alarms.md:25
                            self.alarm = None;
                            out.push(Action::ConsumeAlarm { gen });
                        } else if let Some(a) = &mut self.alarm {
                            a.attempt += 1;
                            self.backoff_until_mono =
                                now_mono + Self::backoff_for(a.attempt);
                        }
                    }
                }
            }
            (State::Fenced, _) => {}
            _ => {
                // any other combination is a no-op, but never a block
            }
        }
        out
    }
}
