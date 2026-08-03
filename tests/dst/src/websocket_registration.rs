//! Seeded connection-registration schedules: the pending->live upgrade must
//! never strand a frame.
//!
//! A cell buffers WebSocket frames while its isolate is still pre-upgrade
//! (`WsMeta::pending` in `js.rs`). When the live sender arrives,
//! `WsRegistry::register` must drain every buffered frame into it *and* mark
//! the connection live as one atomic step. The `c5af775` regression drained and
//! published under two separate locks: a frame emitted in the gap buffered into
//! an already-drained queue and was never sent. That bug carries a
//! 1,000-iteration barrier-race process test (`p0/runtime/`
//! `websocket_registration.rs`); this sim ratchets the invariant
//! deterministically instead of racing threads.
//!
//! The abstract state machine mirrors the registry: a connection is pending
//! (frames buffer) or live (frames deliver); `emit` buffers-or-delivers and
//! `register` drains-then-goes-live. A seeded schedule interleaves emits with
//! the registration step(s). Invariant: once registration completes, every
//! emitted frame reached the sender exactly once and nothing is left buffered.
//! The `SplitDrainFromPublish` tooth performs the drain and the publish as
//! separate steps, so an emit interleaved between them strands — exactly the
//! shape `c5af775` fixed.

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
        self.next() % n
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bug {
    None,
    /// `c5af775`: the drain and the go-live are not one atomic step, so a frame
    /// emitted in the gap buffers into an already-drained queue and is dropped.
    SplitDrainFromPublish,
    /// A cruder shape: the connection goes live without draining at all, so any
    /// pre-upgrade frame is stranded.
    PublishWithoutDrain,
}

#[derive(Default)]
struct Conn {
    live: bool,
    buffered: Vec<u64>,
    delivered: Vec<u64>,
    emitted: Vec<u64>,
    buffered_ever: bool,
    live_delivered: bool,
}

impl Conn {
    fn emit(&mut self, seq: u64) {
        self.emitted.push(seq);
        if self.live {
            self.delivered.push(seq);
            self.live_delivered = true;
        } else {
            self.buffered.push(seq);
            self.buffered_ever = true;
        }
    }

    fn drain(&mut self) {
        for frame in std::mem::take(&mut self.buffered) {
            self.delivered.push(frame);
        }
    }

    fn stranded(&self) -> bool {
        if !self.buffered.is_empty() {
            return true;
        }
        let mut delivered = self.delivered.clone();
        let mut emitted = self.emitted.clone();
        delivered.sort_unstable();
        emitted.sort_unstable();
        delivered != emitted
    }
}

#[derive(Clone, Copy)]
enum Reg {
    Whole,
    Drain,
    Publish,
}

/// Run one seeded schedule; `Ok((saw_buffering, saw_live_delivery))` records
/// which regimes it exercised, `Err` reports a stranded frame.
fn run(seed: u64, bug: Bug) -> Result<(bool, bool), String> {
    let mut rng = Rng(seed);
    let mut conn = Conn::default();
    let emit_count = rng.below(4) + 2;
    let emits: Vec<u64> = (1..=emit_count).collect();
    let register: &[Reg] = match bug {
        Bug::None => &[Reg::Whole],
        Bug::SplitDrainFromPublish => &[Reg::Drain, Reg::Publish],
        Bug::PublishWithoutDrain => &[Reg::Publish],
    };

    let (mut ei, mut ri) = (0usize, 0usize);
    while ei < emits.len() || ri < register.len() {
        let take_register = if ei >= emits.len() {
            true
        } else if ri >= register.len() {
            false
        } else {
            rng.below(2) == 0
        };
        if take_register {
            match register[ri] {
                Reg::Whole => {
                    conn.drain();
                    conn.live = true;
                }
                Reg::Drain => conn.drain(),
                Reg::Publish => conn.live = true,
            }
            ri += 1;
        } else {
            conn.emit(emits[ei]);
            ei += 1;
        }
    }

    if conn.stranded() {
        return Err(format!(
            "seed {seed}: {bug:?} stranded a frame — emitted {:?} delivered {:?} left {:?}",
            conn.emitted, conn.delivered, conn.buffered,
        ));
    }
    Ok((conn.buffered_ever, conn.live_delivered))
}

#[test]
fn atomic_registration_never_strands_a_frame() {
    let mut saw = (false, false);
    for seed in 0..5_000 {
        let cover = run(seed, Bug::None).unwrap_or_else(|error| panic!("{error}"));
        saw.0 |= cover.0;
        saw.1 |= cover.1;
    }
    assert_eq!(
        saw,
        (true, true),
        "the schedule must exercise both pre-upgrade buffering and live delivery"
    );
}

#[test]
fn split_drain_from_publish_tooth_is_caught() {
    assert!(
        (0..5_000).any(|seed| run(seed, Bug::SplitDrainFromPublish).is_err()),
        "an emit interleaved between the drain and the publish must be seen to strand"
    );
}

#[test]
fn publish_without_drain_tooth_is_caught() {
    assert!(
        (0..5_000).any(|seed| run(seed, Bug::PublishWithoutDrain).is_err()),
        "going live without draining the pre-upgrade buffer must strand a frame"
    );
}
