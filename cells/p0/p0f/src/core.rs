//! The ownership state machine — SANS-IO.
//!
//! v1's lock became a 2,175-line async actor that owned the Deno process and
//! litestream, and deadlocked twice (wiki/v1-failure-modes.md class 5). The
//! discipline that prevents that: this module has no async, no I/O, no clock
//! reads, no channels, no locks. It is a pure function of (state, event) ->
//! actions. It cannot deadlock because there is nothing here to await.
#![allow(dead_code)]

pub type Ms = u64;
pub type Etag = u64;
pub type Epoch = u64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Own {
    pub node: u8,
    pub epoch: Epoch,
    pub expires_wall_ms: Ms, // wall clock: advisory only, may be skewed
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Tick,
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
}

impl Cell {
    pub fn new(node: u8, ttl: Ms, now_mono: Ms) -> Self {
        Cell { node, state: State::Idle, serving: false, last_ok_mono: now_mono, ttl, inflight: false }
    }

    /// The whole protocol. Pure: no I/O, no awaits, no clock reads.
    pub fn on_event(&mut self, now_mono: Ms, wall_ms: Ms, ev: Event) -> Vec<Action> {
        let mut out = Vec::new();

        // THE SELF-FENCE, evaluated before anything else and on every event.
        // Monotonic only, so a wall-clock step cannot suppress it.
        if self.serving && now_mono.saturating_sub(self.last_ok_mono) > self.ttl {
            self.serving = false;
            self.state = State::Fenced;
            out.push(Action::StopServing);
            return out;
        }

        match (self.state, ev) {
            (State::Idle, Event::Tick) if !self.inflight => {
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
                // Only contend if the lease looks expired by WALL clock. Being
                // wrong here costs a rejected CAS, never a second writer.
                if own.expires_wall_ms <= wall_ms {
                    let epoch = own.epoch + 1;
                    self.state = State::Claiming { epoch };
                    self.inflight = true;
                    out.push(Action::CasTakeover { etag, epoch, expires_wall_ms: wall_ms + self.ttl });
                } else {
                    self.state = State::Idle;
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
                out.push(Action::StartServing { epoch });
            }
            (State::Claiming { .. }, Event::CasRejected) | (State::Claiming { .. }, Event::CasFailed) => {
                self.inflight = false;
                self.state = State::Idle;
            }
            (State::Owned { epoch, etag }, Event::Tick) if !self.inflight => {
                self.inflight = true;
                out.push(Action::CasRenew { etag, epoch, expires_wall_ms: wall_ms + self.ttl });
            }
            (State::Owned { epoch, .. }, Event::CasOk { etag, .. }) => {
                self.inflight = false;
                self.state = State::Owned { epoch, etag };
                self.last_ok_mono = now_mono; // monotonic
            }
            (State::Owned { .. }, Event::CasRejected) => {
                // Someone fenced us. Stop immediately; do not wait for the TTL.
                self.inflight = false;
                self.serving = false;
                self.state = State::Fenced;
                out.push(Action::StopServing);
            }
            (State::Owned { .. }, Event::CasFailed) => {
                self.inflight = false; // retry next tick; fence handles the deadline
            }
            (State::Fenced, _) => {}
            _ => {
                // any other combination is a no-op, but never a block
            }
        }
        out
    }
}
