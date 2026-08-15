// The gray-follower eviction policy (celld_logic::log_evict), unit-ground:
// the decisions E8 will measure live, pinned at the state-machine level.
// The policy's one job is to make write-all's availability price small —
// evict on suspicion, quarantine against flapping, and never let a single
// stuck append pin every ack past the backstop.

use celld_logic::log_evict::{EvictionPolicy, FollowerHealth, Verdict};

fn policy() -> EvictionPolicy {
    EvictionPolicy {
        budget_ms: 25,
        sibling_factor: 4,
        sustain_ms: 2_000,
        backstop_ms: 400,
        quarantine_ms: 300_000,
        min_swap_interval_ms: 10_000,
        window_ms: 3_000,
    }
}

fn siblings() -> Vec<String> {
    vec!["a".to_string(), "b".to_string()]
}

/// Feed one member a steady latency at a given cadence.
fn feed(health: &mut FollowerHealth, member: &str, from_ms: u64, count: u64, latency: u64) -> u64 {
    let mut now = from_ms;
    for _ in 0..count {
        health.append_started(member, now);
        now += latency;
        health.append_completed(member, now, latency);
    }
    now
}

#[test]
fn a_gray_median_evicts_after_the_sustain_window_and_its_sibling_does_not() {
    let policy = policy();
    let mut health = FollowerHealth::default();
    let mut now = 0;
    for _ in 0..40 {
        now = feed(&mut health, "a", now, 1, 3);
        now = feed(&mut health, "b", now, 1, 60);
        let a = health.verdict(&policy, "a", &siblings(), now);
        assert_eq!(a, Verdict::Healthy, "the healthy sibling at {now}ms");
        let b = health.verdict(&policy, "b", &siblings(), now);
        if b == Verdict::Evict {
            assert!(
                now >= policy.sustain_ms,
                "evicted at {now}ms, before the sustain window"
            );
            return;
        }
        assert_eq!(b, Verdict::Suspect, "the gray member at {now}ms");
    }
    panic!("the gray member was never evicted");
}

#[test]
fn one_slow_fsync_is_not_a_dying_disk() {
    // E8's first light on hardware: a single 383ms cold-path append was
    // the window's p99 for longer than the sustain, and the old
    // tail-quantile signal evicted a healthy follower for it. The median
    // signal must stay Healthy through an outlier while fast samples
    // keep arriving — not merely recover after the window ages it out.
    let policy = policy();
    let mut health = FollowerHealth::default();
    let mut now = feed(&mut health, "a", 0, 20, 3);
    now = feed(&mut health, "b", now, 10, 3);
    now = feed(&mut health, "b", now, 1, 383);
    assert_eq!(
        health.verdict(&policy, "b", &siblings(), now),
        Verdict::Healthy,
        "one outlier among fast samples is not gray"
    );
    // Fast samples continue through what would have been the sustain
    // window: still healthy at every step.
    for _ in 0..20 {
        now = feed(&mut health, "b", now, 1, 3);
        assert_eq!(
            health.verdict(&policy, "b", &siblings(), now),
            Verdict::Healthy
        );
    }
}

#[test]
fn the_backstop_fires_on_one_stuck_append() {
    let policy = policy();
    let mut health = FollowerHealth::default();
    let now = feed(&mut health, "b", 0, 5, 3);
    health.append_started("b", now);
    assert_ne!(
        health.verdict(&policy, "b", &siblings(), now + policy.backstop_ms - 1),
        Verdict::Evict,
        "just under the backstop"
    );
    assert_eq!(
        health.verdict(&policy, "b", &siblings(), now + policy.backstop_ms),
        Verdict::Evict,
        "a stuck append is every ack's tail; sustain does not apply"
    );
}

#[test]
fn an_evicted_member_sits_out_the_quarantine() {
    let policy = policy();
    let mut health = FollowerHealth::default();
    health.evicted(&policy, "b", 1_000);
    assert!(health.quarantined("b", 1_000 + policy.quarantine_ms - 1));
    assert!(!health.quarantined("b", 1_000 + policy.quarantine_ms));
    assert!(!health.quarantined("a", 2_000), "only the evicted member");
}

#[test]
fn evictions_are_rate_capped_but_the_ledger_survives_a_reset() {
    let policy = policy();
    let mut health = FollowerHealth::default();
    health.evicted(&policy, "b", 1_000);
    assert!(!health.swap_allowed(&policy, 1_000 + policy.min_swap_interval_ms - 1));
    assert!(health.swap_allowed(&policy, 1_000 + policy.min_swap_interval_ms));
    // A new ensemble resets the members' windows, not the quarantine.
    health.reset();
    assert!(health.quarantined("b", 2_000));
}

#[test]
fn the_absolute_budget_floors_the_relative_signal() {
    let policy = policy();
    let mut health = FollowerHealth::default();
    // Sibling median 2ms makes 4x = 8ms; a 20ms member is still inside
    // the 25ms absolute budget and must not be punished for a fast
    // sibling.
    let mut now = feed(&mut health, "a", 0, 20, 2);
    now = feed(&mut health, "b", now, 20, 20);
    assert_eq!(
        health.verdict(&policy, "b", &siblings(), now),
        Verdict::Healthy
    );
    // A slow-but-even fleet raises the threshold with it: sibling median
    // 10ms makes 4x = 40ms, so a 30ms member is healthy where the
    // absolute budget alone would have called it gray.
    let mut health = FollowerHealth::default();
    let mut now = feed(&mut health, "a", 0, 20, 10);
    now = feed(&mut health, "b", now, 20, 30);
    assert_eq!(
        health.verdict(&policy, "b", &siblings(), now),
        Verdict::Healthy
    );
}

#[test]
fn probes_are_due_only_for_quiet_members() {
    let mut health = FollowerHealth::default();
    assert!(health.probe_due("b", 0, 2_000), "no samples at all");
    let now = feed(&mut health, "b", 0, 1, 3);
    assert!(!health.probe_due("b", now, 2_000), "a fresh sample");
    assert!(health.probe_due("b", now + 2_001, 2_000), "gone quiet");
    health.append_started("b", now + 2_001);
    assert!(
        !health.probe_due("b", now + 3_000, 2_000),
        "an append already in flight is itself the probe"
    );
}

#[test]
fn a_correlated_stall_blames_ourselves_not_the_members() {
    let policy = policy();
    let mut health = FollowerHealth::default();
    let now = feed(&mut health, "a", 0, 5, 3);
    let now = feed(&mut health, "b", now, 5, 3);
    health.append_started("a", now);
    health.append_started("b", now);
    let later = now + policy.backstop_ms;
    assert!(
        health.correlated_stall(&policy, &siblings(), later),
        "both members stuck past the backstop is a common cause"
    );
    // One member stuck is that member's problem, not correlation.
    let mut health = FollowerHealth::default();
    let now = feed(&mut health, "a", 0, 5, 3);
    let now = feed(&mut health, "b", now, 5, 3);
    health.append_started("b", now);
    assert!(!health.correlated_stall(&policy, &siblings(), now + policy.backstop_ms));
    // A single-member ensemble is never "correlated": one stall is not
    // evidence of a common cause, and the ordinary eviction applies.
    let mut health = FollowerHealth::default();
    let now = feed(&mut health, "b", 0, 5, 3);
    health.append_started("b", now);
    assert!(!health.correlated_stall(&policy, &["b".to_string()], now + policy.backstop_ms));
}
