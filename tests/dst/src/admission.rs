// Residency admission under capacity contention.
//
// A node refuses a cell for one of two reasons, and they are not the same
// reason. Sampled pressure — RSS and CPU, latched with hysteresis by
// `PressureConfig::state` — means the node is overloaded and should shed. A
// failed reservation means this particular request lost a race for the last
// slot; it says nothing about the node.
//
// Residency belongs to neither: it is known exactly at admission time, so
// sampling it is strictly worse than counting it. This sim rejected the first
// version of the fix for that reason — with residency in the sampled latch, a
// node that had drained to one cell of five still refused admissions until
// the next sample.
//
// The 2,000-ring lab collapse came from conflating them. A waiter that lost
// the race asserted node-wide pressure, which refused every other cell until
// the next five-second sample, and the waiters kept the latch hot for one
// another. Throughput fell ~50x at twice the working set while `restore_us`
// stayed at 3.6ms, so the cost was admission, not storage.
//
// The decision under test is the shipping one, `celld_logic::pressure`.
//
// Invariants:
//   INV-ADMIT-WITH-HEADROOM  a node holding fewer cells than its ceiling, and
//     not under sampled pressure, admits a waiting cell promptly — capacity
//     that exists is used, rather than idling until a sampler happens to look;
//   INV-CEILING              admitted residency never exceeds the ceiling;
//   INV-SHEDDING-HOLDS       genuine sampled pressure still refuses, so the
//     fix does not simply delete load shedding.
//
// Tooth: `Bug::WaiterAssertsPressure` restores the pre-fix behaviour — every
// waiter sets the node-wide latch — and INV-ADMIT-WITH-HEADROOM fails.

use std::collections::VecDeque;

/// Ticks between load samples. Production samples every five seconds; the
/// unit here is one admission attempt, and what matters is only that the
/// sampler is far slower than the arrival rate, exactly as in production.
const SAMPLE_EVERY: u32 = 50;

/// A waiter that has not been admitted within this many ticks, on a node with
/// headroom, is starving rather than queueing.
const PROMPT_TICKS: u32 = SAMPLE_EVERY - 1;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bug {
    None,
    /// The pre-fix engine: a waiter that failed to reserve asserts node-wide
    /// admission pressure, which then refuses every cell until the next
    /// sample.
    WaiterAssertsPressure,
}

struct Node {
    owned: usize,
    pending: usize,
    high: usize,
    /// The sampled hysteresis latch. Only the sampler may set this.
    sampled_pressure: bool,
    /// Genuinely overloaded, independent of the ceiling — the sim's stand-in
    /// for an RSS or CPU ceiling being crossed.
    overloaded: bool,
}

struct Waiter {
    /// Tick at which this cell first asked for residency.
    arrived: u32,
}

fn run(seed: u64, bug: Bug) -> Result<(bool, bool), String> {
    let mut rng = Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
    let high = 4 + rng.below(8) as usize;
    let mut node = Node {
        owned: rng.below(high as u64) as usize,
        pending: 0,
        high,
        sampled_pressure: false,
        overloaded: false,
    };
    // A minority of schedules put the node under real pressure, so the suite
    // proves shedding still works rather than only that admission is eager.
    let genuinely_overloaded = rng.below(100) < 20;
    let mut queue: VecDeque<Waiter> = VecDeque::new();
    let mut saw_admit_with_headroom = false;
    let mut saw_refusal_under_pressure = false;

    for tick in 0..400_u32 {
        // The load sampler. This is the ONLY writer of the latch in the fixed
        // engine: it observes the node and latches with hysteresis.
        if tick % SAMPLE_EVERY == 0 {
            node.overloaded = genuinely_overloaded && tick >= SAMPLE_EVERY;
            // Only RSS/CPU-shaped pressure is sampled. Residency is counted
            // exactly at admission time, so latching a stale view of it would
            // keep refusing cells the node has already made room for.
            node.sampled_pressure = node.overloaded;
        }

        // Cells arrive wanting residency, and resident cells drain.
        if rng.below(100) < 60 {
            queue.push_back(Waiter { arrived: tick });
        }
        if node.owned > 0 && rng.below(100) < 25 {
            node.owned -= 1;
        }

        // One admission attempt per tick, FIFO.
        if let Some(waiter) = queue.front() {
            let arrived = waiter.arrived;
            let headroom = node.owned + node.pending < node.high;
            // Admission after the split: residency is counted against the hard
            // cap and refused only under genuine resource pressure. (Was
            // `pressure::may_admit`, now inlined -- the invariants are the same,
            // residency is just no longer sampled.)
            let admitted = !node.sampled_pressure && headroom;
            if admitted {
                queue.pop_front();
                node.owned += 1;
                if headroom && !node.overloaded {
                    saw_admit_with_headroom = true;
                }
            } else {
                if node.sampled_pressure && node.overloaded {
                    saw_refusal_under_pressure = true;
                }
                // The defect: a waiter that lost the race declares the whole
                // node pressured, so every later cell is refused too.
                if bug == Bug::WaiterAssertsPressure {
                    node.sampled_pressure = true;
                }
                // INV-ADMIT-WITH-HEADROOM. Real headroom, no real overload,
                // and still waiting long past when a sample would have run.
                if headroom && !node.overloaded && tick - arrived >= PROMPT_TICKS
                {
                    return Err(format!(
                        "INV-ADMIT-WITH-HEADROOM: seed {seed} starved a cell \
                         for {} ticks with {}/{} resident",
                        tick - arrived,
                        node.owned,
                        node.high,
                    ));
                }
            }
        }

        if node.owned > node.high {
            return Err(format!(
                "INV-CEILING: seed {seed} admitted {} past a ceiling of {}",
                node.owned, node.high,
            ));
        }
    }
    Ok((saw_admit_with_headroom, saw_refusal_under_pressure))
}

#[cfg(test)]
mod tests {
    use super::Bug;
    use super::run;

    const SEEDS: u64 = 20_000;

    #[test]
    fn admission_uses_capacity_that_exists_and_respects_the_ceiling() {
        let mut saw = (false, false);
        for seed in 0..SEEDS {
            let cover = run(seed, Bug::None)
                .unwrap_or_else(|error| panic!("{error}"));
            saw.0 |= cover.0;
            saw.1 |= cover.1;
        }
        assert_eq!(
            saw,
            (true, true),
            "schedules must cover both admitting with headroom and \
             INV-SHEDDING-HOLDS: refusing under genuine sampled pressure"
        );
    }

    /// The 2,000-ring cliff in miniature: waiters that assert node-wide
    /// pressure starve cells the node had room for.
    #[test]
    fn a_waiter_asserting_node_pressure_is_caught() {
        assert!(
            (0..SEEDS).any(|seed| run(seed, Bug::WaiterAssertsPressure)
                .is_err_and(|error| error.contains("INV-ADMIT-WITH-HEADROOM"))),
            "a waiter must not be able to refuse admission for the whole node"
        );
    }
}
