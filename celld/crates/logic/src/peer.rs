//! Peer-authentication predicates, reified sans-IO. The signed-request checks in
//! `peer_auth::verify` — a well-formed identity, a timestamp within the clock
//! window, and replay-cache retention — are pure predicates over scalars, and
//! each is a SECURITY fence. A widened identity charset lets a `target` smuggle
//! a path segment past the WrongTarget check; a one-sided clock window replays
//! an old signature forever; retention below the clock window forgets a nonce
//! while a signature bearing it is still acceptable, reopening the replay hole
//! the cache exists to close. Signing/MAC stays in production; the gates move.

pub type Ms = u64;

/// Is a peer identity (`source`/`target`) well-formed? Non-empty, at most 128
/// bytes, and only ASCII alphanumerics plus `_ - .`. The charset is the fence —
/// admit `/` and a `target` could carry a path segment.
pub fn valid_identity(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// Is a request timestamp within the accepted clock window of `now`? The window
/// is TWO-sided (`abs_diff`): a check that accepted arbitrarily old timestamps
/// would let a captured signature replay forever.
pub fn within_clock_window(now: Ms, timestamp: Ms, window: Ms) -> bool {
    now.abs_diff(timestamp) <= window
}

/// May a replay-cache nonce be evicted — has its retention window elapsed?
/// Retention MUST be at least the clock window, or a nonce is forgotten while a
/// signature bearing it is still within the clock window and would be accepted.
pub fn replay_entry_expired(now: Ms, seen_ms: Ms, retention: Ms) -> bool {
    now.saturating_sub(seen_ms) > retention
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_identity_admits_the_charset_and_nothing_else() {
        assert!(valid_identity("node_17.abc-DEF9"));
        assert!(valid_identity(&"a".repeat(128)), "exactly 128 accepted");
        assert!(!valid_identity(""), "empty rejected");
        assert!(!valid_identity(&"a".repeat(129)), "over 128 rejected");
        assert!(!valid_identity("has/slash"), "a slash could smuggle a path segment");
        assert!(!valid_identity("has space"));
        assert!(!valid_identity("percent%"));
    }

    #[test]
    fn the_clock_window_is_two_sided() {
        assert!(within_clock_window(1000, 1000, 100), "exact");
        assert!(within_clock_window(1000, 1100, 100), "future edge");
        assert!(within_clock_window(1000, 900, 100), "past edge");
        assert!(!within_clock_window(1000, 1101, 100), "too far future");
        assert!(
            !within_clock_window(1000, 899, 100),
            "too far past — a one-sided window would replay this old signature"
        );
    }

    #[test]
    fn replay_retention_outlives_the_clock_window() {
        assert!(!replay_entry_expired(1000, 1000, 100), "just seen: keep");
        assert!(!replay_entry_expired(1000, 900, 100), "at the retention edge: keep");
        assert!(replay_entry_expired(1000, 899, 100), "past retention: evictable");
        // The security relationship this predicate must honour: any nonce still
        // inside the clock window is NOT yet expired (retention >= window).
        let (window, retention) = (100u64, 100u64);
        for age in 0..=window {
            assert!(
                !replay_entry_expired(1000, 1000 - age, retention),
                "a nonce within the clock window must never be evicted (age {age})"
            );
        }
    }
}
