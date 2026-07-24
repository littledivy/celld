# Dev environment + handoff (the road-crib box, build loop, where to pick up)

**Summary.** ry, 2026-07-24: the celld runtime is developed locally
(`~/src/cells`) but **built and run on `road-crib.exe.xyz`** — local rustc
1.94 can't build the aws crates (needs 1.94.1+); the box has 1.97.1. This page
records the box, the edit→build→test loop, what's deployed, and the exact
point the current worker-compat example stalls, so the next session can resume
without re-deriving any of it.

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

1. Edit locally in `~/src/cells/crates/celld/src/`.
2. Sync: `rsync -az ~/src/cells/crates road-crib.exe.xyz:~/cells-v2/`
   (target is `~/cells-v2`; Cargo.lock is untracked, so no commit churn).
3. Build on box: `ssh road-crib.exe.xyz 'cd ~/cells-v2 && ~/.cargo/bin/cargo
   build -p celld --release'`. Binary: `~/cells-v2/target/release/celld`
   (~20s incremental).
4. Run a test script (below). Commit/push from local when green.

## Deploys in MinIO (`deploy/<script>/…`)

Layout: `deploy/<script>/current.json` (→ `prefix`), `<prefix>/manifest.json`,
`<prefix>/index.js`, `<prefix>/<text-modules>`. Present:
- **`agents`** — the current example (Cloudflare Agents worker, below).
- **`dactyl`** — the full 22 MB real worker (links, but top-level eval hits
  pi-agent node-init; see [[running-real-workers]]).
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
- `agtest.sh` — **the current example**: load + hit the `agents` worker.

celld env vars: `S3_ENDPOINT`, `CELLS_BUCKET=cells`, `CELLS_SCRIPT=<deploy>`,
`CELLS_CELLS=""` (pure on-demand) or a comma list, `CELLS_WATCH=<dir>`,
`CELLS_NODE`, `CELLS_TTL_MS`, `CELLS_IDLE_EVICT_S`, `CELLS_WORKERS`,
`CELLD_ADDR`, `CELLS_ADVERTISE`, `LITESTREAM_BIN=$HOME/bin/litestream`.

## THE CURRENT EXAMPLE — where to pick up

**Goal:** make a real **Cloudflare Agents** worker fully serve on celld
(Agents = pure DO primitives, so it's the right compat target; the DO surface
underneath already migrates its whole schema — see [[running-real-workers]]).

- Source (local): `~/src/dactyl/platform/agent-test.ts` +
  `agent-test.wrangler.jsonc` — a minimal `Agent` with `onRequest` using
  `this.sql`.
- Bundle it (needs dactyl's node_modules, so run IN that dir):
  `cd ~/src/dactyl/platform && ./node_modules/.bin/wrangler deploy --dry-run
  --outdir /tmp/agent-bundle -c agent-test.wrangler.jsonc` → 1.7 MB
  `/tmp/agent-bundle/agent-test.js` (regenerate; /tmp is ephemeral). Then
  `rsync` it to the box and `mc cp` into `deploy/agents/ag1/index.js` (manifest
  already there: do_class `MyAgent`, binding `MyAgent`, sqlite class).
- Run: `ssh road-crib.exe.xyz ~/agtest.sh`.

**Pickup point (the one remaining blocker):** the worker LOADS (module
resolution + ICU + SQL all clear); partyserver's `Server.fetch` runs; **Agents
migrates all 13 `cf_agents_*` tables on celld's `ctx.storage.sql`.** Then it
stalls: `handler stalled: awaited work with no pending op`. The stall is in
`#ensureInitialized` → `blockConcurrencyWhile(async () => await this.onStart())`
— a promise `run_loop` can't drive (no backing async op). Bundle line refs:
`Server.fetch`≈18210, `#ensureInitialized`≈18342, `_ensureSchema`≈42790 (SQL,
already works). Debug next: wire more `console.*` (celld now routes it to
tracing, target `cell_console`) around partyserver init to see the last log
before the stall, or reconsider whether `run_loop` declares "stalled" too
eagerly on a legitimately-async-but-opless await. That's the single thing
between here and a serving Agents worker.

## Sources

State captured 2026-07-24 from `road-crib`. Cross-ref [[running-real-workers]]
(the compat work), [[replication-density]], [[worker-do-dispatch]],
[[websocket-hibernation]]. Box artifacts: `~/cells-v2` (synced source),
`~/bin/{litestream,mc,minio}`, `~/*.sh` (tests), `deploy/*` in MinIO.
