// Copyright 2026 Deno Land Inc. Apache-2.0 license.

//! The isolate pool, reified sans-IO.
//!
//! celld runs JS on a set of isolates that grow and shrink with demand. An
//! isolate is not bound to a thread: `v8::Locker` installs the entering
//! thread's per-isolate state, so any worker can take an isolate and run a
//! turn in it. What an isolate *is* bound to is the JS state it holds, and
//! that is what every decision here is about.
//!
//! Two quantities, because they answer different questions:
//!
//! - **turns** — turns in flight on this isolate: queued for it plus the
//!   one running. CPU demand. A request awaiting I/O contributes nothing,
//!   because the isolate is released across the await, so this is what
//!   placement balances. It must count the queue, not just the runner: an
//!   isolate serves one turn at a time, so "executing" never exceeds one
//!   and could never signal that another isolate would help.
//! - **requests** — requests affiliated with this isolate. A request runs
//!   its first turn somewhere and its promise then lives in that isolate's
//!   heap, so every later turn must come back. Affiliation is memory, not
//!   CPU, and is what admission and shedding care about.
//!
//! Everything here is a predicate over observed load. The shell reports what
//! it sees and performs what it is told; it never decides. See
//! `wiki/designs/isolate-threading.md`.

/// Which isolate. An index the shell keeps, stable for that isolate's life.
/// Never a thread id — an isolate has no thread.
pub type IsolateId = usize;

/// What an isolate is for.
///
/// The two are not interchangeable, even though every isolate in a
/// single-tenant node runs the same script, because what binds work to them
/// has opposite lifetimes:
///
/// - a **stateless** isolate holds requests, which finish on their own, so
///   the pool of them is *elastic*: it can grow for a burst and give the
///   isolates back afterwards;
/// - a **cell** isolate holds cells, which stay until deactivated, so the
///   pool of them is *sticky*: an isolate holding one cell can never retire,
///   however idle it looks.
///
/// Mixing them makes the elastic pool hostage to the sticky one — a single
/// resident cell would pin an isolate that a burst created and no longer
/// needs. Keeping them apart also lets pressure drain transient work before
/// it touches a working set; see [`shed_from`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IsolateType {
    /// Hosts cells. Retiring one means migrating every cell on it.
    Cell,
    /// Runs stateless requests. Retiring one means waiting for them to
    /// finish, which they do on their own.
    Stateless,
}

/// What the shell observes about one isolate.
///
/// No `Default`: an isolate is built for one purpose or the other, and a
/// default kind would let a caller forget to say which.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IsolateLoad {
    /// What this isolate is for. Placement never crosses the two.
    pub kind: IsolateType,
    /// Turns in flight: waiting for this isolate plus the one running in it.
    /// Released across an await, so this is CPU demand rather than total
    /// outstanding work. Counting only the runner would cap this at one,
    /// since an isolate serves one turn at a time.
    pub turns: usize,
    /// Requests whose JS state lives here, running or awaiting. Each one
    /// pins a promise and its closures in this isolate's heap.
    pub requests: usize,
    /// Cells resident here. A cell is affiliation without end: only a
    /// deactivate and reactivate can move it.
    pub cells: usize,
    /// The shell has stopped affiliating new work and is draining this
    /// isolate.
    pub retiring: bool,
}

/// Pool-wide limits, built once from configuration by the caller. The core
/// never reads the environment itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolLimits {
    /// Turns in flight at which an isolate is considered busy, so the pool
    /// prefers to grow rather than queue another turn behind those. Small:
    /// a couple of turns already waiting means another isolate would help.
    pub grow_at: usize,
    /// Per-isolate turn level the pool must stay under for a retirement to be
    /// worth starting. Below `grow_at`, and the gap is the hysteresis that
    /// stops growth and retirement chasing each other.
    pub shrink_under: usize,
    /// Ceiling on live stateless isolates. Past it the pool queues rather
    /// than grows.
    pub max_stateless: usize,
    /// Ceiling on live cell isolates. Separate from `max_stateless` because
    /// the two are different resources: a burst of stateless traffic must not
    /// be able to consume the headroom cells need to stay resident.
    pub max_cell: usize,
    /// Affiliated stateless requests the node may hold at once, across every
    /// isolate. `None` leaves admission unbounded, which is only correct
    /// while something else caps concurrency.
    ///
    /// A node-wide figure rather than a per-isolate one, because the memory
    /// it bounds is the node's: a suspended request pins its promise and
    /// buffers wherever it landed, and spreading the same requests over more
    /// isolates does not make them cheaper.
    pub max_requests: Option<usize>,
}

/// The pool as the shell sees it. Indexed by [`IsolateId`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoolLoad {
    pub isolates: Vec<IsolateLoad>,
    pub limits: PoolLimits,
}

/// Why a request was refused. The shell maps this to a status; a refusal is
/// a 503, because the node is the thing that is unavailable, not the request
/// that is wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The node already holds all the stateless requests it may.
    NodeFull,
    /// The node is shedding: it is over a resource ceiling and recovering.
    NodePressured,
}

/// Where a new request runs its first turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    Existing(IsolateId),
    /// Build an isolate of this kind and use that. Growth is a placement
    /// outcome rather than a separate command, because an isolate cannot be
    /// addressed before the shell has built it — and it carries the kind so
    /// the shell cannot grow the wrong sort by reading it from context.
    Grow(IsolateType),
}

impl PoolLoad {
    fn live(&self) -> impl Iterator<Item = (IsolateId, &IsolateLoad)> {
        self.isolates
            .iter()
            .enumerate()
            .filter(|(_, l)| !l.retiring)
    }

    fn live_of(&self, kind: IsolateType) -> impl Iterator<Item = (IsolateId, &IsolateLoad)> {
        self.live().filter(move |(_, l)| l.kind == kind)
    }

    fn ceiling(&self, kind: IsolateType) -> usize {
        match kind {
            IsolateType::Cell => self.limits.max_cell,
            IsolateType::Stateless => self.limits.max_stateless,
        }
    }
}

/// Take a stateless request, or refuse it.
///
/// Admission and placement are one decision — *may this run, and where* —
/// so they are one call against one snapshot. Split apart they were two
/// views of the same node that could disagree, and the shell could admit a
/// request and then fail to place it, or place one it had never admitted.
///
/// Called after the connection is accepted, not before. A node that stops
/// accepting leaves connections in its kernel backlog, where they wait
/// without an answer until the client's own deadline — the failure this
/// bound exists to prevent, arriving one layer lower. Accepting and refusing
/// costs a syscall and gives the caller a 503 it can act on.
///
/// **Pressure does not close stateless admission.** It used to, and that was
/// wrong twice over.
///
/// It contradicted [`shed_from`], which drains stateless work first precisely
/// because transient work gives memory back on its own — a request that is
/// already cheap enough to shed first is not the thing to refuse.
///
/// And it wedged the node's clients. The stateless Worker entry is also the
/// ingress that routes a cell to whichever node owns it, so refusing it does
/// not move load off a latched node; it removes that node's ability to move
/// load anywhere. A latched node must keep answering and place its cells on a
/// spare.
///
/// What pressure does instead is **stop the pool growing**: a node over its
/// memory ceiling may keep serving on the isolates it already has, but must
/// not build another. Growth is still allowed when there is nothing to place
/// onto, because an isolate the node cannot build is a request it cannot
/// answer at all.
///
/// Stateless memory is bounded by `max_requests`, which is the figure that
/// actually measures it.
pub fn admit(load: &PoolLoad, shedding: bool) -> Result<Placement, Refusal> {
    if let Some(max) = load.limits.max_requests {
        let held: usize = load.isolates.iter().map(|l| l.requests).sum();
        if held >= max {
            return Err(if shedding {
                // Reported ahead of fullness: a full node drains on its own,
                // a pressured one does not, so pressure is the more
                // actionable thing to tell the caller.
                Refusal::NodePressured
            } else {
                Refusal::NodeFull
            });
        }
    }
    Ok(if shedding {
        place_without_growing(load)
    } else {
        place(load)
    })
}

/// [`place`], except that it will not build an isolate while one exists to
/// use. The node is over a memory ceiling; another heap is the last thing it
/// needs.
fn place_without_growing(load: &PoolLoad) -> Placement {
    let kind = IsolateType::Stateless;
    match load.live_of(kind).min_by_key(|(_, l)| l.turns) {
        Some((id, _)) => Placement::Existing(id),
        None => Placement::Grow(kind),
    }
}

/// Choose the isolate for a request's first turn.
///
/// This is the only free choice a stateless request gets. Every later turn of
/// that request is addressed to the isolate chosen here, because its promise
/// lives in that heap — so the shell must remember the affiliation, and this
/// function is not consulted again for that request.
///
/// Balanced on turns in flight rather than affiliations, because an awaiting
/// request occupies nothing: an isolate holding a thousand suspended
/// requests and running no JS is idle and should be given work. Affiliation
/// count is a memory signal and belongs to admission, not here.
///
/// Retiring isolates are skipped: the point of retiring one is that it stops
/// taking new affiliations.
pub fn place(load: &PoolLoad) -> Placement {
    let kind = IsolateType::Stateless;
    match load.live_of(kind).min_by_key(|(_, l)| l.turns) {
        // No stateless isolate, or every one of them is draining.
        None => Placement::Grow(kind),
        Some((id, l)) => {
            if l.turns >= load.limits.grow_at && load.live_of(kind).count() < load.ceiling(kind) {
                Placement::Grow(kind)
            } else {
                // At the ceiling the pool queues. Refusing work is
                // admission's job: see `worker::may_admit`.
                Placement::Existing(id)
            }
        }
    }
}

/// Place a cell.
///
/// By residency, not by turns. A cell outlives any request, so a bad choice
/// is paid for far longer, and a momentarily busy isolate is still the right
/// home for one.
///
/// Returns [`Placement::Grow`] on an empty or wholly draining pool, the same
/// as [`place`], so the shell has one thing to do in both cases rather than
/// an `Option` it has to interpret.
pub fn place_cell(load: &PoolLoad) -> Placement {
    let kind = IsolateType::Cell;
    match load.live_of(kind).min_by_key(|(_, l)| l.cells) {
        None => Placement::Grow(kind),
        Some((id, l)) => {
            // Spread until the ceiling, then pack. Not because placement
            // is permanent, but because an isolate runs one turn at a time:
            // two cells sharing one isolate serialise against each other for
            // as long as they both live, where two cells on separate
            // isolates run in parallel. Packing is what you do when there is
            // no more parallelism to buy.
            if l.cells > 0 && load.live_of(kind).count() < load.ceiling(kind) {
                Placement::Grow(kind)
            } else {
                Placement::Existing(id)
            }
        }
    }
}

/// Which isolate to shed from when the node is over a memory ceiling.
///
/// Distinct from [`retire`], and the distinction matters. Retirement is
/// voluntary and happens when the pool is over-provisioned: it picks the
/// isolate that is *cheapest* to empty. Shedding is involuntary and happens
/// when memory must be given back now: it picks the isolate holding the
/// *most*, because that is where the memory actually is.
///
/// **Stateless isolates are drained first**, and this is the point of the
/// type. Transient work gives memory back on its own; a cell's working set
/// does not, and evicting one destroys something that has to be rebuilt. A
/// node whose memory went to stateless traffic used to shed cells instead —
/// relieving nothing and losing the working set — which is precisely the
/// ordering an untyped rule reintroduces, because a cell isolate is usually
/// the one holding the most.
///
/// Within a kind, the fullest goes. Returns `None` when there is nothing to
/// shed, so a caller under pressure learns that shedding will not save it
/// rather than being handed an isolate that frees nothing.
pub fn shed_from(load: &PoolLoad) -> Option<IsolateId> {
    let fullest = |kind: IsolateType, weight: fn(&IsolateLoad) -> usize| {
        load.live_of(kind)
            .filter(move |(_, l)| weight(l) > 0)
            .max_by_key(|(id, l)| (weight(l), std::cmp::Reverse(*id)))
            .map(|(id, _)| id)
    };
    fullest(IsolateType::Stateless, |l| l.requests)
        .or_else(|| fullest(IsolateType::Cell, |l| l.cells))
}

/// Which isolate to retire, if any.
///
/// Worth starting only when the rest of the pool can absorb the current turns
/// without immediately wanting to grow again.
///
/// The victim is cheapest to empty, and the kind decides that before
/// anything else: a stateless isolate empties itself as its requests finish,
/// where a cell isolate has to migrate every cell on it. So stateless
/// isolates go first, and a cell isolate is retired only when there is no
/// elastic capacity left to give back.
///
/// Within a kind: fewer cells, then fewer affiliated requests, then the
/// newest, so a pool that grew for a burst gives back what the burst added.
///
/// This returns a candidate, not a command. The shell still stops affiliating
/// new work, migrates the cells, and lets outstanding requests finish before
/// the isolate goes away.
pub fn retire(load: &PoolLoad) -> Option<IsolateId> {
    let live = load.live().count();
    if live == 0 {
        return None;
    }

    let turns: usize = load.live().map(|(_, l)| l.turns).sum();
    let remaining = live - 1;
    if turns > remaining.saturating_mul(load.limits.shrink_under) {
        return None;
    }

    load.live()
        .min_by_key(|(id, l)| {
            let sticky = matches!(l.kind, IsolateType::Cell);
            (sticky, l.cells, l.requests, std::cmp::Reverse(*id))
        })
        .map(|(id, _)| id)
}
