# Ingress-abort "regression": a test-config starvation, not an engine bug

**Status: RESOLVED (2026-08-04).** `assertWorkerdRequestCancellation` failed
after `4329d55` (Worker entry always runs in the pool) and read like a lost
cancellation-propagation path. It was not. The engine's cancellation is
correct; the **test starved itself**. Kept for the five wrong theories, the
harness recipe, and one real product consequence.

## Resolution

The cancellation test parks a handler for up to 10 s and then polls a
*second* path to observe it. With `CELLD_WORKERS: "1"`, the parked entry
holds the only pool lane, so every poll times out at ingress **without ever
reaching the actor** — visible in the trace as an `ingress` event with no
matching `do_call`. Nine timed-out polls, then a failed assertion. Before
`4329d55` the entry was routed to a resident cell, so the test's two
prewarmed buddies bought it a free entry lane — an assumption the test's own
comment stated, which is how it became visible once the trace showed polls
never reaching the actor.

**Fix: `CELLD_WORKERS: "4"` for that suite, and correct the two now-false
comments.** With it the pool path passes and the abort count drops from nine
to six — one per mode-pass, identical to the landing-cell run. No engine
change. Measured on the same test code and machine: celld 0.0.2 passes,
the 0.1.0 draft failed; bisected over 25 engine commits (seven probes,
monotone) to `4329d55`, which is right about routing and was not reverted —
a cell serves one fetch at a time, so routing the entry to a "landing cell"
missed its inline path under any real concurrency and paid two routing
round-trips instead of one.

**The real product consequence:** with the entry always in the pool,
`CELLD_WORKERS` now bounds concurrent ingress entries in a way it did not
when entries could land on cells, so one slow request can head-of-line block
ingress on a small pool. Remember this when sizing it. That is what
`CELLD_WORKERS=1` means, by design: a Worker handler that blocks holds its
pool worker.

## Theories that were wrong (five)

Recorded because each cost real time. In order:

1. **celld answers the dead connection with a 500** — impossible, a dropped
   future writes nothing.
2. **The actor never observes the abort** — `aborted: false` is identical on
   the known-good binary (the handler's `ctx.waitUntil(setTimeout(…, 1))`
   never completes before teardown in good and bad alike), so the flag does
   not discriminate; any fix validated against it is validated against
   noise. The instrumented probe also perturbed the race enough to change
   the outcome.
3. **Make the host-side cancel guard unconditional** (a vanished caller's
   dropped sender cancels the dispatched fetch) — implemented, measured,
   strictly worse (the instrumented probe went `rejected` → `RESOLVED`),
   reverted. Two useful facts it surfaced: `fetch_cell` aborts only on an
   explicit `send(())`, so a dropped sender is silently ignored; and
   `dispatch_do_call` is a spawned task that outlives the caller's future,
   so the caller vanishing is not observable there.
4. **Parent/child request-id linkage** — unnecessary; it would rebuild by
   identity what ownership already provides, cost a map insert/remove on the
   ~30k rps path, and need bounding.
5. **Pool starvation "ruled out" by a `CELLD_WORKERS=4` run** — that run
   edited the wrong one of the file's forty `CELLD_WORKERS` settings and was
   a no-op, so a *correct* theory was discarded on a bad measurement. The
   lesson that generalises: **verify the knob moved before trusting a
   negative result.**

## The investigation harness (works — reproduce it, don't reinvent it)

Neither piece is committed (the switch would ship publicly; the logging is
scaffolding), but both are small:

- **One-variable switch.** Gate the pre-`4329d55` landing-cell branch
  (`worker_route` + `fetch_worker_on_cell`, kept under
  `#[allow(dead_code)]`) behind an env var (~30 lines). On **one binary**,
  `CELLD_ENTRY_LANDING_CELL=1` passed and the default pool path failed.
  Every earlier measurement compared two builds, confounding the routing
  change with the rest of the diff and with build-to-build timing.
- **Out-of-band observable.** The harness discards celld's stdout, so
  `tracing` cannot carry a probe out — which is why earlier attempts used
  in-band assertions that perturbed the race. Append to a file named by an
  env var instead. Instrumenting `abort_request`,
  `take_request_cancellation`, `fetch_cell`'s cancel arm, `abort_fetch`,
  and each `op_do_call` dispatch showed a cancellation end to end.

One machinery note that stays true: for an ingress request,
`_signalForSubrequests` is deliberately null — a client disconnect does not
implicitly cancel a Worker's subrequests. That is Workers semantics, not a
bug, and any future change must keep it true at the JS level.

## Why this was not caught

The private `full-tests` nightly had been red since 2026-08-02 (four
consecutive failures), so the signal that would have flagged the failing
suite was already down when `4329d55` landed. The nightly's red and this
failure were different faults, but the first masked the second for two days.
A red gate does not just miss its own regression; it masks every later one.
