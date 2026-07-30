# Dev environment + handoff (the road-crib box, build loop, where to pick up)

**Summary.** The engine lives at `celld/` in this monorepo
(`raw/cells-monorepo-design.md`): `deno task test:private` and the release
gate build the in-repo engine, and `CELLD_REPO` exists only for out-of-tree
tests. celld is edited here but **built and run on `road-crib.exe.xyz`** —
local rustc 1.94 can't build the aws crates (needs 1.94.1+); the box has
1.97.1. This page records the box, the edit→build→test loop, what's deployed,
and the current worker-compat example state, so the next session can resume
without re-deriving any of it. History: until 2026-07-25 the engine was the
standalone `denoland/cells` repo at `~/src/cells`; that checkout is deleted
and the repo frozen, imported here with full history.

**Runtime decision:** celld embeds **raw `rusty_v8` directly, not
`deno_core`**. This is deliberate: owning the V8 integration and event loop
gives us maximum flexibility over the runtime, DO concurrency semantics, and
the compatibility surface. The `deno_core_icudata` crate in `Cargo.toml` is
only a version-aligned ICU data artifact; it does not make `deno_core` part of
the runtime.

## Working contract

The public `celld/AGENTS.md` is intentionally only a pointer here. Keeping
implementation detail in this private wiki avoids duplicating facts that will
bitrot and avoids publishing the private testing and research layout.

- **Orient before broad changes:** read [[index]], then the relevant topic
  pages, then the most recent entries in [[log]]. The log records the latest
  measurements, regressions, and decisions that may supersede older prose.
- **Preserve the repository boundary:** `celld/` is the public engine tree
  (exported at release). Workerd-derived conformance tests, the deterministic
  simulator, internal research, raw sources, and authored project writing live
  outside it in this repo — tests for cells live in `tests/` and never move
  (root AGENTS.md carries the monorepo contract). The public tree must remain
  independently buildable and testable; it may expose a narrow injection point
  for private tests, but must not copy the private corpus back in.
- **Keep the public root insanely simple:** do not increase the number of
  top-level items in `celld/` lightly. Every root entry must be necessary to
  understand, build, use, or legally distribute celld; fold small release
  metadata into an existing source of truth and place supporting machinery
  outside the exported tree whenever possible.
- **Protect established fast paths:** exceptional semantics pay their own
  costs. Buffered responses and unsignaled requests must not acquire
  streaming/cancellation-only allocations, channels, tasks, registries, or
  wrappers. Start with a red behavioral test, identify the cost on the ordinary
  path, and preserve direct paths where the extra machinery is unnecessary.
  See [[design-principles]].
- **Treat `raw/` as immutable:** copied source material is evidence. Synthesis,
  decisions, and updates belong in `wiki/`; executable private tests and
  benchmarks belong in `tests/`.

## The box: `road-crib.exe.xyz`

- Linux 6.12, `ssh road-crib.exe.xyz` (user `exedev`). rustc/cargo at
  `~/.cargo/bin` (1.97.1).
- **MinIO** (the bucket / object-storage spine): `~/bin/minio server
  ~/minio-data --address :9000 --console-address :9001`, creds
  `minioadmin/minioadmin`, region `us-east-1`, bucket **`cells`**. CLI: `~/bin/
  mc` (alias `local`). Export `AWS_ACCESS_KEY_ID/SECRET=minioadmin` for mc/aws.
- **Control plane** on `:8787` (up; celld doesn't need it — the bucket is the
  deploy channel).
- **litestream**: `~/bin/litestream` → **`litestream-head`** (our shipped HEAD
  build from `~/src/litestream`, with the dynamic directory-watch membership
  celld's replication depends on — 0.5.15 lacks it). We ship this binary in the
  container, so "unreleased" = a pinned commit.

## Edit → build → test loop

1. Edit locally in `celld/src/`.
2. Sync the changed paths to `road-crib.exe.xyz:~/cells-v2/` (include the
   root `Cargo.toml` and `Cargo.lock` when dependencies change).
3. Build on box: `ssh road-crib.exe.xyz 'cd ~/cells-v2 && ~/.cargo/bin/cargo
   build --release'`. Binary: `~/cells-v2/target/release/celld`
   (~20s incremental).
4. Run a test script (below). Commit/push from local when green.

## Deploys in MinIO

Layout: fleet-wide `deploy/current.json` (→ `prefix`), plus immutable
`deploy/<script>/<version>/manifest.json`, modules, and assets. Named current
pointers may remain in older test buckets for migration and service-binding
resolution, but are not application selectors. Present:
- **`dactyl`** — the current example: the full 22.7 MB Wrangler upload from
  `~/src/dactyl/platform`, including its three text modules.
- **`agents`** — the smaller Cloudflare Agents compatibility milestone.
- `echo`, `conc`, `wsecho`, `asyncdo`, `counter`, `router`, `alarmtest` — the
  fixtures the test scripts use.

## Test scripts (`~/*.sh` on the box)

Each pkills, cleans `cells/`+`nodes/` in the bucket, launches celld with env,
curls, greps the log. Key ones:
- `ondemand.sh` — on-demand activation + hibernate + local-ingress wake (echo).
- `bodytest.sh` — single + **cross-node** request bodies.
- `hibtest2.sh` — multi-cycle hibernate/wake **data integrity**.
- `conctest2.sh` — **concurrency** (10 cells parallel vs same-cell serial).
- `wshib.sh` — **hibernatable WebSocket** (socket survives isolate hibernation).
- `specmeasure.sh` / `densdrop.sh` / `lsrss2.sh` — **density** (RSS per active/
  idle cell/db; run in background, poll the `.out`).
- `dacload.sh` — load the `dactyl` bundle (compat probe).
- `agtest.sh` — load + hit the smaller `agents` worker.

celld env vars: `S3_ENDPOINT`, `CELLS_BUCKET=cells`,
`CELLS_CELLS=""` (pure on-demand) or a comma list, `CELLS_WATCH=<dir>`,
`CELLS_NODE`, `CELLS_TTL_MS`, `CELLS_IDLE_EVICT_S`, `CELLS_WORKERS`,
`CELLD_ADDR`, `CELLS_ADVERTISE`, `CELLS_MAX_RESIDENT_CELLS`,
`CELLS_RESIDENT_LOW_WATER`, `CELLS_MAX_RSS_MB`, `CELLS_MAX_CPU_PERCENT`,
`LITESTREAM_BIN=$HOME/bin/litestream`.

## THE CURRENT EXAMPLE — full Dactyl

**Goal:** run the unmodified worker uploaded by
`~/src/dactyl/platform/wrangler.jsonc`, not a reduced fixture. Its Wrangler
dry-run output is about 22.7 MB plus three text modules and includes the Hono
front door, PlatformDO, AgentDO, RelayDO, Cloudflare Agents/PartyServer, model
and tool loops, hibernatable WebSockets, assets, R2, Workers AI, and Web
Crypto.

**Working on road-crib as of 2026-07-24:**

- the full module graph evaluates and stateless routes serve;
- auth, sessions, projects, project files, and PlatformDO's 48-table schema;
- AgentDO model turns and a real bash+gzip tool turn;
- SQL/KV persistence plus Litestream restore after process restart;
- WebSocket attach/events/ping, missing-project close, RelayDO broadcast, and
  hibernation/wake with serialized attachments;
- exact static assets and binary proxy responses;
- the Workers AI binding via a configurable host adapter; and
- the exercised crypto paths: digest, HMAC webhook verification, AES-GCM
  stored-key encryption, and RSA key generation/JWK persistence.

The runtime accepts manifest bindings and development env fallbacks for the
manual deploy (`CELLS_AI_URL`, `CELLS_ASSETS_DIR`, `CELLS_VARS_FILE`). The
test instance is a manual MinIO upload, so a later pass must prove the same
behavior from control-plane-produced metadata.

**R2 bindings are deliberately not implemented** ([[scope-beyond-do]]: out,
definitively). Declared `r2_buckets` bindings load but every method throws —
the earlier filesystem-backed shim that served Dactyl's `get`/`head`/`put`/
`delete` was removed because node-local durable-looking storage contradicts
the bucket-as-authority model. Dactyl's R2 paths (image storage from the tool
loop) fail loudly instead of working node-locally; re-verify which Dactyl
features this takes down.

**Streaming is proven end to end.** Outbound `fetch()` resolves after headers,
its host body is exposed through the deno3 `ReadableStream` implementation,
and a host-native `tee()` supports Dactyl's simultaneous client stream and
usage scanner. Final Worker responses move through a bounded channel into
Axum rather than being materialized. On the real
`/api/llm/chat/completions` route, a delayed upstream produced headers and the
first SSE chunk at about 245 ms and the second at 4.25 s: a 4.00 s observed
lead.

Worker and Durable Object events now have scoped `waitUntil()` tracking.
Top-level responses are published before background work finishes; DO events
also drain handler-started I/O, which PartyServer and Dactyl use from
synchronous callbacks. A regression caught and fixed the latter distinction:
otherwise AgentDO's fire-and-forget attach handshake was aborted before its
snapshot.

Restart durability was tightened at the same time. Every activation claims a
fresh fencing epoch even when a restarted process reuses its node ID, and a
failed Litestream restore now fails closed instead of opening an empty
database. A same-node restart advanced the tested cells through fresh epochs
and restored project state.

**Alarm wake** is on by default (`CELLS_ALARM_WAKE=off|shadow`
to opt out/observe): alarm-bearing cells hibernate behind durable
`wake/<minute>/<cell>` entries and wake via owner heap, boot scan, or the
per-fleet waker ([[alarms]]). Knobs: `CELLS_ALARM_RESIDENT_MS` (stay-resident
threshold, default 1 h), `CELLS_WAKER_TICK_MS` (default 60 s). **macOS
caveat**: litestream-HEAD's live sync loop does not track WAL frames on
macOS (fstat 1802; only the shutdown flush uploads), so replica-verified
hibernation fails closed there — cells stay resident with one "hibernate
blocked: no bucket replica" warning per cell epoch while silent retries
continue. Full wake cycles need Linux
(tests/p0/alarm/wake-e2e.sh, green on exe.dev).

Other honest gaps: aborting a signal does not cancel a host fetch; cross-node
WebSocket message/close routing is incomplete; generic Node streams, multipart
FormData serialization, and arbitrary binary ingress are partial. `setInterval`
now throws instead of silently returning 0 (unimplemented surface must fail
loudly); R2 bindings throw on every method, per the scope line above.

## Reuse the raw-rusty_v8 work in `~/src/deno3`

`~/src/deno3` made the same architecture choice: raw `rusty_v8`, with
web-platform behavior implemented as small JS modules over typed Rust host
ops. Do not reproduce that surface ad hoc in celld. Lift and adapt, in roughly
this order:

1. `src/js/crypto.js` plus its ops and conformance tests — lifted;
2. streams — the readable-stream implementation is lifted; writable streams
   remain;
3. Request/Response/Headers and fetch body handling;
4. Blob/File/FormData, events/DOMException, text encoding, and URL APIs.

Cells needs additional Cloudflare algorithms (RSA-OAEP, ECDSA, Ed25519) beyond
deno3's current HMAC/AES set, but deno3 already has the better Web Crypto
validation, `CryptoKey` shape, DOMException names, random-value limits, and
zero-copy typed-array host-op pattern. Reuse those semantics while retaining
Cells-specific algorithms and the Cells event loop.

## Sources

Box state captured 2026-07-24 from `road-crib`; monorepo layout 2026-07-25.
Cross-ref [[running-real-workers]]
(the compat work), [[replication-density]], [[worker-do-dispatch]],
[[websocket-hibernation]]. Box artifacts: `~/cells-v2` (synced source),
`~/bin/{litestream,mc,minio}`, `~/*.sh` (tests), `deploy/*` in MinIO.
