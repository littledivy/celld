//! Property tests for the reified leaf predicates in `celld_logic` — kept HERE,
//! private, because `celld/` ships verbatim to the public repo and test source
//! must not leak (the private corpus is the moat). The predicates themselves
//! ship as production code; only their coverage lives here. Each test doubles as
//! a tooth: a sabotage of the reified decision fails it.

use celld_logic::cell;
use celld_logic::peer;
use celld_logic::restore;
use celld_logic::sqlite;
use celld_logic::wake;

// ---- sqlite::poisons_actor — poison iff a critical error destroyed a txn ----

#[test]
fn a_critical_error_that_destroys_a_transaction_poisons() {
    for &code in &[
        sqlite::SQLITE_FULL,
        sqlite::SQLITE_IOERR,
        sqlite::SQLITE_NOMEM,
        sqlite::SQLITE_INTERRUPT,
    ] {
        assert!(sqlite::poisons_actor(code, true, true));
        // Extended codes carry the primary in the low byte: masking must hold.
        assert!(sqlite::poisons_actor(code | 0x600, true, true));
    }
}

#[test]
fn recoverable_unless_both_guards_hold() {
    for &code in &[19, 5, 1] {
        // CONSTRAINT, BUSY, ERROR — statement errors, never poison.
        assert!(!sqlite::poisons_actor(code, true, true));
    }
    assert!(
        !sqlite::poisons_actor(sqlite::SQLITE_IOERR, true, false),
        "critical but the transaction survived"
    );
    assert!(
        !sqlite::poisons_actor(sqlite::SQLITE_FULL, false, true),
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
    let separated =
        (0..=0x2ff).any(|rc| sqlite::poisons_actor(rc, true, false) != ignores_gate(rc));
    assert!(
        separated,
        "the transaction-destroyed gate must be observable"
    );
}

// ---- restore — the restore-source durability predicate ----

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

// ---- cell::valid_cell_scope — the scope charset fence ----

#[test]
fn valid_cell_scope_admits_the_shapes_that_actually_occur() {
    // A class and a 64-character hex id, which is what idFromName produces.
    assert!(cell::valid_cell_scope(
        "Counter:32f7ce5ceac27cc99133a1a2d4a0755904ed511d7d07ca992b97f425f80cb53a"
    ));
    // A class and a developer-chosen instance name.
    assert!(cell::valid_cell_scope("Counter:counter-a"));
    // A bare instance, which the runtime prefixes with the single class.
    assert!(cell::valid_cell_scope("new-cell"));
    // `$` is a legal JavaScript identifier character, so a legal class name.
    assert!(cell::valid_cell_scope("My$Class:room_42.v1"));
    assert!(
        cell::valid_cell_scope(&"a".repeat(512)),
        "exactly 512 taken"
    );
}

#[test]
fn valid_cell_scope_rejects_anything_that_could_carry_a_path_segment() {
    assert!(!cell::valid_cell_scope(""), "empty rejected");
    assert!(
        !cell::valid_cell_scope(&"a".repeat(513)),
        "over 512 rejected"
    );
    assert!(
        !cell::valid_cell_scope("Z:../../../../tmp/pwn"),
        "the traversal that escapes the data directory and the bucket prefix"
    );
    assert!(
        !cell::valid_cell_scope("Counter:a/b"),
        "a slash alone is enough to make the scope more than one component"
    );
    assert!(
        !cell::valid_cell_scope("Counter:a\\b"),
        "backslash rejected"
    );
    assert!(!cell::valid_cell_scope("Counter:a\0b"), "NUL rejected");
    assert!(!cell::valid_cell_scope("Counter:a b"), "space rejected");
    assert!(
        !cell::valid_cell_scope("Counter:%2e%2e"),
        "percent rejected"
    );
    assert!(!cell::valid_cell_scope("Counter:a\nb"), "newline rejected");
}

/// The charset is a fence around a filesystem behaviour, so assert the
/// behaviour and not only the predicate: an admitted scope is exactly one path
/// component, which is what makes `..` inside it inert.
#[test]
fn an_admitted_scope_is_one_path_component_under_its_base() {
    let base = std::path::Path::new("/var/lib/celld");
    for scope in [
        "Counter:counter-a",
        "Counter:..",
        "Counter:...",
        "..$",
        "new-cell",
    ] {
        assert!(cell::valid_cell_scope(scope), "{scope} is admitted");
        let joined = base.join(scope);
        assert_eq!(
            joined.parent(),
            Some(base),
            "{scope} must not climb out of its base"
        );
        assert_eq!(
            joined.components().count(),
            base.components().count() + 1,
            "{scope} must add exactly one component"
        );
    }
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
