# Finding parallel implementations

A sans-IO core only pays off if production runs the code the simulation
drives. When a decision gets written twice — once in `celld-logic` for the
DST, once in the shell for real I/O — the tests stay green while
production diverges, and the divergence is invisible precisely because the
tests look thorough.

Two of these were found on 2026-08-04. Grepping for words like "mirror",
"twin" or "shadow" would have found neither.

## The detector

A `pub fn` in `celld-logic` that **neither production nor `celld-logic`
itself** calls, while the DST does. That is a function production is
supposed to be running and isn't — so production has its own copy.

    cd celld
    for f in $(rg --no-filename -oN '^\s*pub (?:async )?fn (\w+)' crates/logic/ -r '$1' | sort -u); do
      prod=$(rg -c --no-filename "\b$f\b" crates/celld/ | awk '{s+=$1} END{print s+0}')
      dst=$(rg -c --no-filename "\b$f\b" ../tests/dst/src/ | awk '{s+=$1} END{print s+0}')
      internal=$(rg -c --no-filename "\b$f\s*\(" crates/logic/ | awk '{s+=$1} END{print s+0}')
      defs=$(rg -c --no-filename "fn $f\b" crates/logic/ | awk '{s+=$1} END{print s+0}')
      [ "$prod" -eq 0 ] && [ "$dst" -gt 0 ] && [ $((internal - defs)) -le 0 ] &&
        printf '%s\n' "$f"
    done

Twelve names came back before the internal-caller filter; three survived
it as genuine query accessors (`is_fenced`, `websocket_count`,
`activation_waiting` — `&self` helpers the tests use to inspect state,
which is fine), and two were real:

- **`wake::sweep_cell`** — the flush loop. Its own doc called it "the
  sans-IO twin of the production flush loop", and `logic/wake.rs`'s module
  doc claimed `WakeFlusher` wrapped the `ObjectStore` port. It did not; it
  retyped the loop with async S3 calls, including a second copy of the
  entry's JSON body format. Both copies carried the ordering rules —
  abort the batch on a failed PUT, re-check a delete before issuing it —
  and only one was tested.
- **`pressure::admit`** — FIFO admission. Production instead pops a
  `VecDeque` inline in `pump_capacity`. Same policy, two implementations.

Status, later that day: both are resolved. The wake twin: the loop lives
once in `wake::Reconcile`, and the sync `ObjectStore` port plus its
whole-plan drivers (`wake::reconcile`, `sweep_cell`) were deleted
outright; the test executor now lives with its only callers in
`tests/dst`. The `admit` twin: `pressure::admit` and `Waiter` are deleted,
and the FIFO/no-starvation properties now drive the real
`capacity_waiters` queue through `State` events
(`capacity_waiters_are_admitted_in_arrival_order_not_id_order` and the
seeded `capacity_admission_never_reorders_arrivals` in `tests/dst`).
Both new tests catch a `pop_front → pop_back` mutation; the pre-existing
single-waiter FIFO test did not, so the model tests they replace were the
only order coverage and pointed at the wrong implementation. The racing
anti-vacuity tooth went with the model: an exact-sequence assertion
cannot go vacuous the way a "nobody waited too long" bound can. The
detector now returns only the three known `&self` accessors.

## Why a sync port invites this

`ObjectStore` was a sync trait (`fn put`, `fn delete`). Production S3 is
async. You cannot implement a sync port with `.await`, so the port went
unused and the loop was rewritten — the duplication was not carelessness,
it was the only way to satisfy both the type and the runtime. (The trait
is deleted now; the step iterator below is the only shape that remains.)

The resolution is a sans-IO **step iterator**: the core hands out the next
step and takes back the outcome, so both executors run the same ordering
without the core needing to know whether the I/O is sync or async.

    let mut plan = core.reconcile_plan(cell, next_alarm_ms, consume_durable);
    while let Some(step) = plan.next(&mut core) {
        match step { Step::Put { .. } => { /* await */ plan.put_done(..) | plan.put_failed() } .. }
    }

Anywhere the core would otherwise need a port that performs I/O, prefer
this shape. A port whose methods must be sync is a standing invitation to
a twin.

Note this removes *policy* duplication, not executor bugs: the first
production driver written against the iterator deadlocked, because a
`MutexGuard` in a `while let` scrutinee is held until the end of the body
and the body locks again. The simulation is single-threaded and could not
have caught it.

## Keeping it honest

Now a gate: `tests/dst/src/twin_gate.rs` runs the same detection on
every DST run and fails on any new name. The known `&self` accessors
are an allowlist in that file; a new entry needs a reason next to it.

The same class shows up in the other direction — behaviour the docs claim
and no code performs. `CELLD_PRESSURE_OWNERSHIP` was documented in
`--help` and the README and read by nothing; `NodeLoadWire`'s
cell-derived fields were published as `Default` forever. For those, the
detector is: a documented flag with no reader, and a serialized field with
no writer.
