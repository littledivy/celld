# Runtime perf + the per-cell-lease deviation

Measured in the real celld runtime (not a p0 harness). 2026-07-23.

## Warm path — validates the spec sheet, at the good end

Hello worker (pure dispatch, no storage, no bucket), bombardier `-c 20 -d 12s`,
single cell / single JS thread, all 2xx:

| metric                              | spec (min/typ/max) | measured    |
| ----------------------------------- | ------------------ | ----------- |
| warm request p50                    | 0.2 / 1 / 5 ms     | **0.21 ms** |
| warm request p99                    | 0.2 / 1 / 3 ms     | **0.50 ms** |
| single-cell RPS                     | 20k / 60k / 150k   | **90,357**  |
| RPS as fraction of Deno (154k here) | 0.5 / 0.8 / 1.0×   | **0.58×**   |

All within range. The p50 includes the tokio→mpsc→JS-thread→V8→oneshot round
trip (the one-thread-per-cell architecture), so it is dominated by the channel
hop and HTTP, not V8 dispatch (140 ns in isolation, p0/RESULTS.md).

## Idle bucket ops — a DEVIATION from the design (not a spec-sheet error)

**Legible from the code**, so stated without a live measurement (the box was
unstable this session): celld's current lease is **per-cell** `own.json`,
**renewed every `ttl/3`**. At TTL 10 s that is a PUT every ~3.3 s = **1,080 idle
bucket ops per cell per hour**; at TTL 30 s, ~360/hr.

This contradicts [[idle-economics]] ("an idle cell costs bytes only") — but the
spec sheet is **not wrong**. It predicts idle→0 for the _designed_ coordination
model, which is **per-NODE lease + write-once per-cell ownership**
([[object-storage-cas]]: "per-cell renewal is ruinous at scale, ~$4.3k/mo @ 10k
cells — per-node leases mandatory"). celld hasn't implemented that model yet; it
took the simplest first cut (per-cell renewal). So this is an **implementation
deviation**, and it is the next build.

### RESOLVED — per-node lease built (2026-07-23, next loop iteration)

`crates/celld/src/ownership.rs` rewritten to the per-node model, and the fix is
verifiable from the code:

- **`own.json` is written exactly ONCE** — `acquire_cell` does a
  create-if-absent or a single takeover CAS, and **no code path renews it** (it
  has no expiry field). Grep confirms: the only `put_object` on `own.json` is in
  `acquire_cell`.
- The **only heartbeat is `nodes/<node>.json`** — one object per NODE, renewed
  every ttl/3, shared by all the node's cells.
- Cell liveness = ownership record exists AND owner node's lease is fresh.

⇒ **Idle bucket ops per cell = 0 by construction.** A node hosting N idle cells
generates only its single node-lease heartbeat (constant in N), so per-cell idle
cost → 0 as the design requires. The self-fence is now per-node and monotonic
(halts the node, dropping all its cells, on node-lease renewal failure).

**Functionally confirmed against real minio**: celld logged
`acquired node
lease` then `acquired cell ownership epoch=1`. Also added a
startup retry (30 × 500ms) on the first bucket op so a transient bucket blip no
longer exits celld.

Full live idle-ops-over-time re-measurement was blocked by exe.dev environment
instability this session (accumulated orphan processes + intermittent ssh drops
after ~2h of testing; the box wants a clean reset). The fix is code-certain and
acquisition is confirmed; the timed idle-ops=0 measurement is deferred to a
clean box.

### (original plan, now implemented): per-node lease

- One `nodes/<node>.json` lease per NODE, heartbeat-renewed (the only renewal).
- `cells/<cell>/own.json` written **ONCE** on acquisition, carrying
  `{node,
  epoch}`. Cell liveness = ownership record + owner node's lease
  freshness.
- Takeover CASes the ownership record (epoch++) and points at the new node's
  lease. Cost scales with nodes + activations, not cells × time.

This restores the idle-cost nameplate (idle cell → bytes only) and is the
coordination model p0d/p0f validated in principle. Until it lands, celld's
idle-cost claim is unmet — the loop's stop condition does **not** trigger,
because the spec sheet's prediction is correct for the design; the runtime just
hasn't caught up to it.

## Environment note

The exe.dev box was flaky this session: minio crashed and restarted several
times, and **celld exits on startup if the bucket is unreachable** (no retry) —
a robustness gap worth a small fix (retry the initial acquire with backoff).


