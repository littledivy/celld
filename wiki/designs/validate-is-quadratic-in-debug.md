# `State::validate` makes debug builds quadratic in live cells

**Status: ROOT-CAUSED (2026-08-07). No fix chosen yet — see the options.**

`on_event` ends with a full-state invariant check:

```rust
if cfg!(debug_assertions) {
    state.validate().expect("state invariant");
}
```

`validate` walks every cell. It runs on every event. Creating N cells
therefore costs N walks over a map that is growing towards N, which is
O(N²) — in debug builds only. Release compiles the check out.

## Measured

One node, one DO class, N distinct instances of it, no nesting and no
re-entrancy — each request activates one cold cell and returns.

| cells | debug | release | debug per cell |
|------:|--------:|---------:|---------------:|
|   128 |   503ms |   144ms |          3.9ms |
|   256 | 1,769ms |   267ms |          7.1ms |
|   512 | 6,798ms |   535ms |         13.8ms |
| 1,024 | 36,660ms | 1,173ms |         35.6ms |

Release is flat: ~900 cells/sec at every size. Debug per-cell cost
doubles as the cell count doubles, which is the quadratic stated as a
rate. At 1,024 cells the two builds are 31x apart.

Confirmed CPU-bound before profiling: at 1,024 cells the server burned
61s of CPU over 35s of wall time. `sample` then put `celld_logic
State::validate` at the top, with the BTreeMap traversal frames
(`find_key_index`, `search_tree`, `next_unchecked`) beneath it.

## What this is not

Worth recording, because the first two write-ups of this were wrong:

- **Not nested dispatch, and not re-entrancy.** The original suspicion
  came from a 10-hop waterfall test. Holding depth and concurrency fixed
  and only sharing the cells instead of minting fresh ones made the same
  workload 113x faster (216s -> 1.9s). Depth was never the variable; the
  waterfall was just a machine for minting 11 cells per request. The
  failing case has no cycle in it at all.
- **Not per isolate.** Forcing 512 isolates, 16, or 1 with
  `CELLD_MAX_CELLS_PER_ISOLATE` changes nothing (7.5s / 6.8s / 7.0s).
  The cost is per cell.
- **Not ingress, the listen backlog, the activation budget or the
  worker count.** Each was varied; none moved the boundary. `/health`
  answers in under 2ms while 256 waterfalls are in flight.
- **Not the O(n) scans in `owner_read` and `worker_request`.** They are
  real O(n) walks on hot paths, but ~500k integer compares cannot
  explain 36 seconds. They are worth fixing on their own merits, not
  this one's.

## What it breaks

`actorFetchCyclesRemainReentrant` and two other tests are disabled
behind `SKIP_FLAKY_UNDER_LOAD` in `tests/runtime/runtime_modes.ts`. They
were annotated "flaky on constrained CI runners". They are not flaky —
five failures in five runs on an idle laptop — and the runner is not the
cause. The gate's `build` stage is `cargo build -p celld` with no
`--release`, so those tests have been timing out against an invariant
checker rather than against the engine.

## Options, none taken

1. **Run those tests against a release build.** Smallest change, and it
   makes the test measure the engine. But it splits the gate across two
   binaries and the tests lose the invariant check that debug gives
   every other test for free.
2. **Sample the check.** Run `validate` every Nth event, or only below a
   cell-count threshold. Cheap, but it weakens an invariant check that
   has been earning its keep, and it adds a knob to the core.
3. **Make `validate` incremental.** Check only the cells an event
   touched. Strongest result, most work, and the most ways to get wrong
   — a full-state check that silently stops being full-state is worse
   than a slow one.
4. **Leave it and document.** The quadratic is confined to debug builds
   and production is linear, so this is arguably a test-harness problem
   and not an engine one.

Option 1 plus a note is probably right, but this is a judgment about
what the private gate is for, so it wants a human decision.
