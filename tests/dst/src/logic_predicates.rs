//! Property tests for the reified leaf predicates in `celld_logic` — kept HERE,
//! private, because `celld/` ships verbatim to the public repo and test source
//! must not leak (the private corpus is the moat). The predicates themselves
//! ship as production code; only their coverage lives here. Each test doubles as
//! a tooth: a sabotage of the reified decision fails it.

use celld_logic::peer;
use celld_logic::restore;
use celld_logic::sqlite::{self, Disposition};
use celld_logic::wake;

// ---- sqlite::classify_failure — poison iff a critical error destroyed a txn ----

#[test]
fn a_critical_error_that_destroys_a_transaction_poisons() {
    for &code in &[
        sqlite::SQLITE_FULL,
        sqlite::SQLITE_IOERR,
        sqlite::SQLITE_NOMEM,
        sqlite::SQLITE_INTERRUPT,
    ] {
        assert_eq!(
            sqlite::classify_failure(code, true, true),
            Disposition::Poison
        );
        // Extended codes carry the primary in the low byte: masking must hold.
        assert_eq!(
            sqlite::classify_failure(code | 0x600, true, true),
            Disposition::Poison
        );
    }
}

#[test]
fn recoverable_unless_both_guards_hold() {
    for &code in &[19, 5, 1] {
        // CONSTRAINT, BUSY, ERROR — statement errors, never poison.
        assert_eq!(
            sqlite::classify_failure(code, true, true),
            Disposition::Recoverable
        );
    }
    assert_eq!(
        sqlite::classify_failure(sqlite::SQLITE_IOERR, true, false),
        Disposition::Recoverable,
        "critical but the transaction survived"
    );
    assert_eq!(
        sqlite::classify_failure(sqlite::SQLITE_FULL, false, true),
        Disposition::Recoverable,
        "critical but never in a transaction"
    );
}

#[test]
fn the_transaction_gate_is_not_dead_code() {
    let ignores_gate = |rc: i32| {
        let primary = rc & 0xff;
        matches!(
            primary,
            sqlite::SQLITE_FULL
                | sqlite::SQLITE_IOERR
                | sqlite::SQLITE_NOMEM
                | sqlite::SQLITE_INTERRUPT
        )
    };
    let separated = (0..=0x2ff).any(|rc| {
        (sqlite::classify_failure(rc, true, false) == Disposition::Poison) != ignores_gate(rc)
    });
    assert!(
        separated,
        "the transaction-destroyed gate must be observable"
    );
}

// ---- restore — the three restore-source durability predicates ----

#[test]
fn previous_epoch_reuse_needs_an_advance_and_no_takeover() {
    assert!(restore::previous_epoch_reusable(2, false));
    assert!(
        !restore::previous_epoch_reusable(1, false),
        "epoch 1 has no previous"
    );
    assert!(
        !restore::previous_epoch_reusable(5, true),
        "a takeover invalidates the stale snapshot"
    );
}

#[test]
fn a_strictly_newer_replica_beats_the_local_epoch() {
    assert!(restore::local_epoch_wins(5, None));
    assert!(
        restore::local_epoch_wins(5, Some(5)),
        "equal: local carries the same writes, cheaper"
    );
    assert!(restore::local_epoch_wins(6, Some(5)));
    assert!(
        !restore::local_epoch_wins(4, Some(5)),
        "replica strictly newer: it may hold unseen writes"
    );
}

#[test]
fn recovery_is_fenced_strictly_below_the_activation_epoch() {
    assert!(restore::recoverable(4, 5));
    assert!(
        !restore::recoverable(5, 5),
        "the activation epoch itself is fenced off"
    );
    assert!(
        !restore::recoverable(6, 5),
        "a later epoch must never be recovered"
    );
}

#[test]
fn restore_equality_boundaries_are_observable() {
    assert_ne!(
        restore::local_epoch_wins(5, Some(5)),
        5 > 5,
        "equal-epoch reuse must hold"
    );
    assert_ne!(
        restore::recoverable(5, 5),
        5 <= 5,
        "the fence must exclude the activation epoch"
    );
}

// ---- peer — the three peer-auth security predicates ----

#[test]
fn valid_identity_admits_the_charset_and_nothing_else() {
    assert!(peer::valid_identity("node_17.abc-DEF9"));
    assert!(
        peer::valid_identity(&"a".repeat(128)),
        "exactly 128 accepted"
    );
    assert!(!peer::valid_identity(""), "empty rejected");
    assert!(!peer::valid_identity(&"a".repeat(129)), "over 128 rejected");
    assert!(
        !peer::valid_identity("has/slash"),
        "a slash could smuggle a path segment"
    );
    assert!(!peer::valid_identity("has space"));
    assert!(!peer::valid_identity("percent%"));
}

#[test]
fn the_clock_window_is_two_sided() {
    assert!(peer::within_clock_window(1000, 1000, 100));
    assert!(peer::within_clock_window(1000, 1100, 100), "future edge");
    assert!(peer::within_clock_window(1000, 900, 100), "past edge");
    assert!(
        !peer::within_clock_window(1000, 1101, 100),
        "too far future"
    );
    assert!(
        !peer::within_clock_window(1000, 899, 100),
        "too far past — a one-sided window replays it"
    );
}

#[test]
fn replay_retention_outlives_the_clock_window() {
    assert!(
        !peer::replay_entry_expired(1000, 1000, 100),
        "just seen: keep"
    );
    assert!(
        !peer::replay_entry_expired(1000, 900, 100),
        "at the retention edge: keep"
    );
    assert!(
        peer::replay_entry_expired(1000, 899, 100),
        "past retention: evictable"
    );
    for age in 0..=100 {
        assert!(
            !peer::replay_entry_expired(1000, 1000 - age, 100),
            "a nonce within the clock window must never be evicted (age {age})"
        );
    }
}

// ---- wake::waker_may_claim — the singleton waker-role lease claim ----

#[test]
fn waker_lease_claim_covers_the_expiry_boundary() {
    assert!(
        wake::waker_may_claim(true, i64::MAX, 0),
        "we already hold it"
    );
    assert!(
        wake::waker_may_claim(false, 100, 100),
        "exactly expired must be claimable"
    );
    assert!(wake::waker_may_claim(false, 99, 100), "expired: claimable");
    assert!(
        !wake::waker_may_claim(false, 101, 100),
        "still live and not ours: skip"
    );
}
