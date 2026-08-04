# Retire fake litestream: the test suite runs the production replicator

**Status: DONE (2026-08-04).** Executed same-day. The migration caught a
real P0 on its first full run: the owner-side peer handler acknowledged
proxied Durable Object writes without consulting the output gate — zero
replica uploads before the ack, an RPO=0 violation invisible to the fake
(its control socket answered "durable" unconditionally) and to the live
fleet drills (WebSocket fan-in rides the gated WS path). Fixed in main.rs
by gating the peer reply on `write_position` exactly as local dispatch
does; `twoBareManagedNodesProxyAndFailOver` and the dead-owner redispatch
test pin it. Other findings while porting: ltx restores issue ranged GETs
(fixtures answer real 206/416 now); unacked writes are discarded on
restart (epoch advances; the parity test now pins that instead of the
fake-era acked-but-unreplicated recovery); the fixtures grew
`faults.failReplicaWrites`/`failReplicaReads` as the replacement fault
injectors. Suites run the production ltx replicator throughout; the fake
crate is deleted. Known reds, both pre-existing: the truncated-peer
response test and the workerd request-cancellation check (red on main
with either engine and either test file — surfaced now because the
truncated-peer red stops run.ts before runtime_modes in the gate).

## Why

`celld-ltx` is the default replicator, but the black-box suite pins
`CELLD_REPLICATOR=litestream` in every `celld.ts` test and threads a fake
litestream binary through 43 more scenarios in `runtime_modes.ts`. The
production replication path — in-process ltx through object_store — gets
almost no black-box coverage, while a 374-line fake (own cargo tree with
bundled SQLite, a curl dependency, a Unix control socket, per-write IPC)
simulates a backend that is *structurally incapable of RPO=0* (its `/sync`
acks before upload; the SIGKILL drill lost 20/20). Tests should default to
what ships.

## Shape of the work

The inventory: **5 adapter-specific scenarios (A)**, **6 fault-injection
scenarios (C)**, and **~85 mechanical sites (B)** where litestream is pure
scaffolding — including 17 `celld.ts` tests with no bucket at all, where the
replicator env is inert.

### Phase 1 — flip the harness to the production default (mechanical)

- `celld.ts` `start()` (lines 16–39): drop `CELLD_REPLICATOR` and
  `LITESTREAM_BIN`; drop the fake's positional arg (lines 3–7). Bucket-backed
  tests then replicate through ltx into the existing S3 fixture; the 17
  bucket-less tests need no replicator at all.
- `waitForReplica()` (line 744) waits for the fake's `snapshot.sqlite` shape;
  under ltx it must wait for `/ltx/` objects (4 tests: managed-credentials,
  Litestream-adapter restore, covered-alarm wake, boot-scan restore). The
  real-litestream lane's `replicationKeys()` matcher is the model.
- `runtime_modes.ts`: delete the 44 `LITESTREAM_BIN` sites and the
  scaffolding `CELLD_REPLICATOR` sets (38 B-class functions).
- `native_deploy.ts` (581), `assets_runtime.ts` (290): drop the env.
- `deno.json`: remove the fake build from `test:celld` and the 11
  `CELLD_TEST_LITESTREAM_BIN=` prefixes across the process tasks.
- `tests/run.ts` (84–161): delete the fake's clippy/build steps and arg/env
  threading.
- `tests/p0/perf/{bench-runtime,density}.sh`, `p0/alarm/wake-e2e.sh`: the
  `LITESTREAM_BIN` threading is already dead (none set `CELLD_REPLICATOR`,
  so they run ltx today); remove it, and remove density.sh's now-empty
  `litestream_kb` RSS column. Note in the density ledger that the published
  per-cell figure loses its `+0.21 MB litestream` term.

### Phase 2 — port the six fault scenarios to S3-fixture faults

The fixtures already fault at the right layer (`failReplicaWrites`, stalls);
ltx uploads on the gate path, so bucket-level faults now reach the gate
directly instead of impersonating a control socket.

1. `gates every co-hosted DO write` (`SYNC_LOG` counting) → count replica
   PUTs under the cell's `/ltx/` prefix per acked write.
2. `refuses to hibernate state the bucket cannot restore`
   (`SYNC=reject|ok`) → fixture fails replica PUTs → ltx sync fails →
   hibernation refused; healthy fixture → eviction proceeds.
3. `refuses to hibernate a cell with no replica objects` → already
   S3-level (`failReplicaWrites`); just runs on ltx. Its `/ltx/` assertions
   become real instead of vacuously true (the fake never wrote `/ltx/`).
4. `sameWorkerServesAcrossRuntimeModes` (`PAUSE_FILE` stall + SIGKILL) →
   fixture holds `/ltx/` PUTs open (the real-litestream lane's
   `delayNextReplicationPut` pattern), then kill/unpause/restart.
5. `replicationGateHoldsConsumeDelete("reject"|"ok")` (`SYNC_MODE_FILE`) →
   fixture starts healthy, then fails replica PUTs post-arm; same
   wake-entry-delete assertions.
6. `replicationProcessExitSelfFences` (`EXIT_FILE`) — the *mechanism*
   (external process death) has no ltx analogue. Decide: (a) delete with the
   lane, treating persistent gate errors + DST as the invariant's coverage,
   or (b) add a `CELLD_TEST_*` hook that aborts the ltx replicator task to
   keep a "replication engine died → self-fence" black-box pin. Default:
   (a), revisit if the fleet ever self-fences on ltx internal failure.

### Phase 3 — the five adapter-specific scenarios

- **Port (better than before):** the two managed-credential tests
  (`enrolls and serves…`, `rebuilds every managed adapter after a live
  credential rotation`) captured the fake's inherited env. Under ltx, assert
  from the fixture's `signedAccessKeys`/per-request credential record that
  replica PUTs are signed with the managed (then rotated) key — observing
  the wire instead of the subprocess env.
- **Port:** `restores a taken-over cell through the production Litestream
  adapter` becomes the same scenario on ltx restore (rename accordingly);
  the takeover-restore path is the product guarantee, not the CLI.
  The embedded restore-hang probe (`RESTORE_MODE_FILE=hang` → explorer
  `inspection_failed`) becomes a fixture-side stall of `/ltx/` GETs.
- **Delete with the lane (no analogue in-process):**
  `litestreamDiesAfterSigkill` (supervisor/PDEATHSIG/reaping/log-draining)
  and `invalidLitestreamBinaryFailsBeforeServing`.
- The engine hook `CELLD_TEST_SKIP_ACTIVATION_REGISTER`
  (`replication.rs:731`) and the `unregistered` consume-delete variant die
  here too — registration repair is a control-socket concept.

### Phase 4 — delete the fake and measure

Remove `tests/runtime/fake_litestream/` entirely. Gates: the standard three
plus a suite wall-clock comparison — the fake's cargo build (bundled SQLite)
leaves the critical path, and per-write control-socket IPC leaves every
bucket test. Expect the conformance mode to get measurably faster.

## Release/CI surfaces — DONE 2026-08-04

Removed same-day (ry's call; the public `release.yml` had already dropped
its litestream build): the `litestream-version/commit` Cargo metadata pin
and every same-repo reader — the nightly `full-tests.yml` litestream
checkout/Go/build steps and the `Real Litestream (non-blocking)` step
(`tests/runtime/real_litestream.ts` stays for manual runs with an
operator-provided binary), the lab artifact chain (`prepare-artifacts.sh`,
`fast-candidate.sh`, `fleet.sh` deploy loop, `fleet_test.ts` inventory
assertions) now packages celld only. `uninstall.sh` keeps removing the
`bin/litestream` link older installs created, marked as legacy cleanup.

## Full retirement — DONE 2026-08-04 (second pass)

Executed same-day on ry's call ("kinda nice to have — but if it induces
massive complexity then get rid of it"): the external litestream backend is
gone from the engine — `replication.rs` went 1130 → 133 lines (`NodeRepl`,
the supervisor, control socket, register API, YAML config, GOMEMLIMIT and
log plumbing all deleted; `Backend` collapsed to ltx-only, `CELLD_REPLICATOR`
and `LITESTREAM_BIN` no longer read). The lab fleet machinery is
celld-only (upload flows, docker image extraction, status/inventory
sampling, and the litestream-socket `sync-loaded`/`replication-coverage`
commands deleted — per-write gating makes a pre-handoff drain moot).
`real_litestream.ts` and the `real-litestream` run.ts mode are deleted.
The landing schematic labels the replication wire "SQLite → LTX", the
chalkboard credits the LTX format, and the copy names celld's built-in
replicator. Binary effect: ~80 KB — the complexity was the point.
Surviving on purpose: `crates/ltx` (the replicator itself, vendored
lineage documented), its differential tests against a real litestream
binary, `uninstall.sh`'s legacy link cleanup, and `install_test.sh`'s
foreign-entrypoint refusal check.

## Risks

- The S3 fixtures must carry ltx's traffic; the object_store port already
  upgraded them (list metadata, DELETE, bucket-root paths) and ltx shares
  that client, so the risk is residual, not structural.
- The consume-delete gate suite is the RPO=0 guard — port it (Phase 2.5)
  before deleting anything it depends on; never leave a window where neither
  variant runs.
- Fixture PUT-counting (Phase 2.1) must tolerate ltx coalescing: acked
  writes batch onto shared uploads, so assert per-write durability proofs by
  count lower-bounds, not exact equality.

## Validation gates

`deno task check`, `cargo test --locked`, the celld.ts suite at 52/1
(known-red only), full `runtime_modes.ts` matrix, `native_deploy.ts`,
`assets_runtime.ts` — all on the ltx default — plus one run of the
real-litestream nightly lane to confirm it still passes untouched. Record
before/after suite wall-clock in the log.
