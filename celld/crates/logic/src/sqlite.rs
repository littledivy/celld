//! SQLite failure classification, reified sans-IO. When a storage operation
//! fails, does it POISON the actor — the engine destroyed an active transaction,
//! so every later operation on this scope must fail closed — or is it merely
//! RECOVERABLE, a statement error that left the transaction intact? Getting this
//! wrong is a safety bug in both directions: a poisoned actor kept serving
//! observes corrupt half-rolled-back state, while a healthy actor wrongly
//! poisoned is killed on a benign constraint violation. Production reads SQLite's
//! autocommit flag over FFI; the classification over the resulting scalars is
//! pure, and this is where it lives.

/// SQLite primary result codes that mean the ENGINE failed (not just one
/// statement) — stable values from the SQLite C API. Production asserts these
/// match `rusqlite::ffi::*`, so any drift is caught in debug/test builds.
pub const SQLITE_NOMEM: i32 = 7;
pub const SQLITE_INTERRUPT: i32 = 9;
pub const SQLITE_IOERR: i32 = 10;
pub const SQLITE_FULL: i32 = 13;

/// What a failed SQLite operation does to the actor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition {
    /// A critical engine error destroyed an active transaction. The scope is
    /// poisoned: fail every subsequent operation closed rather than serve state
    /// SQLite half-rolled-back.
    Poison,
    /// A statement error that left the transaction open. The actor recovers.
    Recoverable,
}

/// Classify a failed SQLite operation. Poison ONLY when a critical engine error
/// (`FULL`/`IOERR`/`NOMEM`/`INTERRUPT`) coincides with a destroyed transaction —
/// SQLite rolled an active transaction back, observable as autocommit being
/// re-enabled. Extended result codes carry the primary code in the low byte, so
/// mask before comparing. Anything else — a statement error, a critical error
/// that spared the transaction, or a failure outside a transaction — recovers.
pub fn classify_failure(
    result_code: i32,
    started_in_transaction: bool,
    now_autocommit: bool,
) -> Disposition {
    let primary = result_code & 0xff;
    let critical = matches!(
        primary,
        SQLITE_FULL | SQLITE_IOERR | SQLITE_NOMEM | SQLITE_INTERRUPT
    );
    let transaction_destroyed = started_in_transaction && now_autocommit;
    if critical && transaction_destroyed {
        Disposition::Poison
    } else {
        Disposition::Recoverable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A critical engine error that destroyed the transaction poisons — for every
    // critical code, and through the extended-code high bits (masking must hold).
    #[test]
    fn a_critical_error_that_destroys_a_transaction_poisons() {
        for &code in &[SQLITE_FULL, SQLITE_IOERR, SQLITE_NOMEM, SQLITE_INTERRUPT] {
            assert_eq!(classify_failure(code, true, true), Disposition::Poison);
            // e.g. SQLITE_IOERR_WRITE = SQLITE_IOERR | (3<<8): same primary.
            assert_eq!(classify_failure(code | 0x600, true, true), Disposition::Poison);
        }
    }

    // The two guards are load-bearing; drop either and the actor is mis-handled.
    #[test]
    fn recoverable_unless_both_guards_hold() {
        // Statement errors (CONSTRAINT=19, BUSY=5, ERROR=1) never poison.
        for &code in &[19, 5, 1] {
            assert_eq!(classify_failure(code, true, true), Disposition::Recoverable);
        }
        // Critical, but the transaction survived (autocommit still off).
        assert_eq!(classify_failure(SQLITE_IOERR, true, false), Disposition::Recoverable);
        // Critical + transaction gone, but we were never in a transaction.
        assert_eq!(classify_failure(SQLITE_FULL, false, true), Disposition::Recoverable);
    }

    // The transaction-destroyed gate must be OBSERVABLE: a variant that poisons
    // on any critical code regardless of the transaction disagrees with the real
    // classifier somewhere. A seeded sweep must find the separating case — if it
    // cannot, the gate has been reduced to dead code.
    #[test]
    fn the_transaction_gate_is_not_dead_code() {
        let ignores_gate = |rc: i32| {
            let primary = rc & 0xff;
            matches!(primary, SQLITE_FULL | SQLITE_IOERR | SQLITE_NOMEM | SQLITE_INTERRUPT)
        };
        let separated = (0..=0x2ff).any(|rc| {
            // transaction intact: the real classifier recovers, the buggy one poisons.
            (classify_failure(rc, true, false) == Disposition::Poison) != ignores_gate(rc)
        });
        assert!(separated, "the transaction-destroyed gate must be observable");
    }
}
