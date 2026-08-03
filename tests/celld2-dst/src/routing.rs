// Cross-node request routing under peer faults.
//
// A cell runs on exactly one node, so every other node forwards to the owner.
// That forward is the most-executed path in the system and the one with the
// sharpest correctness edge: re-sending a request that already reached the
// owner runs it twice, and refusing to re-send one that never arrived fails a
// caller for nothing. The deciding fact is how far the attempt got, and the
// decision itself is the shipping one — `celld_logic::routing::Dispatcher` —
// so a regression there surfaces here and in the engine's routing loop
// together. The teeth are deviations *from* that decision.
//
// Invariants:
//   INV-AT-MOST-ONCE  the owner runs a request at most once, under every
//     schedule, including ones where a reply is lost after the owner ran it;
//   INV-PROGRESS      a request that never hit an ambiguous failure always
//     completes — recoverable faults must actually be recovered, not merely
//     survived;
//   INV-BOUNDED       the routing loop terminates against a peer that fails
//     forever.
//
// Teeth: retrying an ambiguous failure (breaks AT-MOST-ONCE), keeping the
// cached node record across a connect failure (breaks PROGRESS — the sticky
// route the 2026-08-02 lab work found), and never redispatching at all
// (breaks PROGRESS).

use celld_logic::routing::Attempt;
use celld_logic::routing::Dispatcher;
use celld_logic::routing::Next;
use std::collections::BTreeMap;

/// A routing loop that needs more attempts than this is not converging.
const MAX_STEPS: u32 = 16;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bug {
    None,
    /// Treat a failure that reached the wire as a clean miss and re-send it.
    RetryAmbiguous,
    /// Redispatch, but keep the cached node record. The re-resolution then
    /// returns the same dead address and the retry is wasted.
    StickyNodeCache,
    /// Never redispatch; fail the caller on the first fault.
    NeverRedispatch,
    /// Redispatch forever without ever dropping the dead route — the shape a
    /// budget exists to prevent. Retrying is not enough on its own: a retry
    /// that cannot change the outcome is an infinite loop, not resilience.
    UnboundedRetry,
}

/// The fleet's shared truth. Ownership and node addresses both live here;
/// routers hold their own possibly-stale view of the addresses.
struct Store {
    owner: usize,
    /// Address generation per node. A node that restarts on a new address
    /// bumps its generation, and any router still holding the old one cannot
    /// complete a handshake with it.
    addr: Vec<u32>,
}

/// What this schedule does to one request. At most one connect-class fault
/// and at most one ownership move, because each class buys exactly one
/// redispatch — a second of the same class is a legitimate failure, not a
/// liveness bug, and would make INV-PROGRESS false for the wrong reason.
#[derive(Clone, Copy, Debug)]
struct Plan {
    /// The router cached this node's address before the node moved.
    stale_cache: bool,
    /// The handshake stalls once even though the address is current.
    transient_connect: bool,
    /// Ownership moves between resolving the owner and reaching it.
    ownership_move: bool,
    /// The owner runs the request and the reply is lost.
    ambiguous: bool,
}

/// Which paths a seed exercised, so the suite can prove its schedules are not
/// all trivial successes.
#[derive(Clone, Copy, Default, Debug)]
struct Cover {
    stale: bool,
    transient: bool,
    moved: bool,
    ambiguous: bool,
    success: bool,
}

impl Cover {
    fn merge(&mut self, other: Cover) {
        self.stale |= other.stale;
        self.transient |= other.transient;
        self.moved |= other.moved;
        self.ambiguous |= other.ambiguous;
        self.success |= other.success;
    }

    fn complete(&self) -> bool {
        self.stale && self.transient && self.moved && self.ambiguous
            && self.success
    }
}

fn run(seed: u64, bug: Bug) -> Result<Cover, String> {
    let mut rng = Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
    let nodes = 2 + (rng.next() % 3) as usize;
    let mut store = Store {
        owner: (rng.next() % nodes as u64) as usize,
        addr: (0..nodes).map(|_| 1).collect(),
    };
    let stale_cache = rng.chance(35);
    let plan = Plan {
        stale_cache,
        transient_connect: !stale_cache && rng.chance(35),
        ownership_move: rng.chance(30),
        ambiguous: rng.chance(25),
    };
    let mut cover = Cover::default();

    // The router's view of node addresses. A stale entry is the shape that
    // matters: it is written while the address is current and then silently
    // outlives it, because nothing refreshes it until the node's lease
    // expires.
    let mut node_cache: BTreeMap<usize, u32> = BTreeMap::new();
    if plan.stale_cache {
        node_cache.insert(store.owner, store.addr[store.owner]);
        store.addr[store.owner] += 1;
        cover.stale = true;
    }

    let mut dispatcher = Dispatcher::default();
    let mut executions = 0_u32;
    let mut transient_left = u32::from(plan.transient_connect);
    let mut move_left = u32::from(plan.ownership_move);
    let mut ambiguous_left = u32::from(plan.ambiguous);
    let mut steps = 0_u32;

    let outcome = loop {
        steps += 1;
        if steps > MAX_STEPS {
            return Err(format!(
                "INV-BOUNDED: seed {seed} kept redispatching past {MAX_STEPS}"
            ));
        }
        let owner = store.owner;
        let believed = *node_cache
            .entry(owner)
            .or_insert_with(|| store.addr[owner]);

        let attempt = if move_left > 0 && nodes > 1 {
            // Ownership moves between resolving the owner and reaching it, so
            // the node that answers reports it is no longer the owner. Its
            // address is still perfectly good.
            move_left -= 1;
            store.owner = (owner + 1) % nodes;
            cover.moved = true;
            Some(Attempt::NotOwner)
        } else if believed != store.addr[owner] {
            // The cached address no longer belongs to anything listening.
            Some(Attempt::NeverConnected)
        } else if transient_left > 0 {
            transient_left -= 1;
            cover.transient = true;
            Some(Attempt::NeverConnected)
        } else if ambiguous_left > 0 {
            ambiguous_left -= 1;
            cover.ambiguous = true;
            // The owner ran it; only the reply was lost.
            executions += 1;
            Some(Attempt::Ambiguous)
        } else {
            None
        };

        let Some(attempt) = attempt else {
            executions += 1;
            cover.success = true;
            break Ok(());
        };

        match decide(&mut dispatcher, bug, attempt) {
            Some(forget) => {
                if forget {
                    node_cache.remove(&owner);
                }
            }
            None => break Err(attempt),
        }
    };

    if executions > 1 {
        return Err(format!(
            "INV-AT-MOST-ONCE: seed {seed} ran the request {executions} times"
        ));
    }
    if outcome.is_err() && !plan.ambiguous {
        return Err(format!(
            "INV-PROGRESS: seed {seed} failed a recoverable request ({plan:?})"
        ));
    }
    Ok(cover)
}

/// Drive the shipping decision, then apply this schedule's deviation from it.
/// Returns `Some(forget_node)` to redispatch, `None` to fail the caller.
fn decide(
    dispatcher: &mut Dispatcher,
    bug: Bug,
    attempt: Attempt,
) -> Option<bool> {
    let next = dispatcher.on_failure(attempt);
    match bug {
        Bug::NeverRedispatch => None,
        Bug::UnboundedRetry => Some(false),
        Bug::RetryAmbiguous if attempt == Attempt::Ambiguous => Some(true),
        Bug::StickyNodeCache => match next {
            Next::Redispatch { .. } => Some(false),
            Next::Fail => None,
        },
        _ => match next {
            Next::Redispatch { forget_node } => Some(forget_node),
            Next::Fail => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::Bug;
    use super::Cover;
    use super::run;

    const SEEDS: u64 = 20_000;

    #[test]
    fn routing_runs_at_most_once_and_recovers_what_it_can() {
        let mut cover = Cover::default();
        for seed in 0..SEEDS {
            cover.merge(run(seed, Bug::None).unwrap_or_else(|error| {
                panic!("{error}")
            }));
        }
        assert!(
            cover.complete(),
            "schedules must exercise every fault path: {cover:?}"
        );
    }

    #[test]
    fn retrying_an_ambiguous_failure_is_caught() {
        assert!(
            (0..SEEDS).any(|seed| run(seed, Bug::RetryAmbiguous).is_err()),
            "re-sending a request that reached the owner must double-run it"
        );
    }

    /// The defect the lab surfaced on 2026-08-02: the redispatch resolved the
    /// same cached address and failed identically.
    #[test]
    fn a_sticky_node_cache_is_caught() {
        assert!(
            (0..SEEDS).any(|seed| run(seed, Bug::StickyNodeCache).is_err()),
            "a retry that keeps the dead address cannot make progress"
        );
    }

    /// Without a budget the loop never terminates, so INV-BOUNDED is doing
    /// real work rather than decorating a bound nothing approaches.
    #[test]
    fn unbounded_retry_is_caught() {
        assert!(
            (0..SEEDS).any(|seed| run(seed, Bug::UnboundedRetry)
                .is_err_and(|error| error.contains("INV-BOUNDED"))),
            "an unbudgeted redispatch loop must be caught by INV-BOUNDED"
        );
    }

    #[test]
    fn refusing_to_redispatch_is_caught() {
        assert!(
            (0..SEEDS).any(|seed| run(seed, Bug::NeverRedispatch).is_err()),
            "a connect failure that never reached the owner must be re-sent"
        );
    }
}
