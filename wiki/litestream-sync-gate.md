# Litestream sync ack: an output gate without owning capture

> **Superseded 2026-08-04.** The output gate shipped, but on the in-process
> `celld-ltx` replicator (default), not on Litestream's control socket — celld
> owns capture now. This page is the research that showed the gate was feasible
> without owning capture; it is history, not the shipped design. See
> [[designs/rpo-zero]].

**Summary.** Research (2026-08-01) into whether the durability contract can be
upgraded to output-gate semantics — success ⇒ recoverable — while Litestream
keeps the sidecar form. Answer: yes. The pinned v0.5.15 daemon already exposes
a control socket whose `POST /sync {wait:true}` runs WAL→LTX capture plus a
*blocking* upload and returns `{txid, replicated_txid}`. Because TXID order is
commit order, a sync-wait issued after a commit returns only once that commit
is in the bucket — the gate needs no in-process WAL hooks, no TXID
bookkeeping, and none of the in-process capture rewrite deferred in
[[designs/dst]] ("the durability punt"). What sidecar form cannot give is
seeded storage-DST; the honest substitute is model conformance: keep the sim's
durability oracle, and falsify it against real Litestream code under injected
faults via the Go-library route below. This page records the verified
mechanism, the gate economics, the upstream ask-list, and the issue-tracker
findings; it reconciles [[replication-density]]'s "in-process rewrite is
optional" with the Stage-1 pressure recorded in [[log]] by deferring the Rust
writer without giving up the gate.

## Facts — pinned binary and source (verified 2026-08-01)

Verified against the bundled v0.5.15 binary (`.release-assets/v0.0.1/`) and
the Litestream HEAD checkout (`~/src/litestream`, 4bae662); endpoint details
read at HEAD, command surface confirmed in the pin.

- **Control socket.** Config block `socket: {enabled, path, permissions}`;
  disabled by default. celld writes the daemon config
  (`celld/src/replication.rs`), so one socket per node is a config-file edit.
- **`POST /sync {path, wait, timeout}`** (CLI `litestream sync -wait
  -timeout N -socket PATH`, present in the pin) → `Store.SyncDB` →
  `DB.SyncAndWait` = `db.Sync` (WAL→LTX capture) then `Replica.Sync`
  (LTX→remote, blocking until the upload completes). Response `{status, txid,
  replicated_txid}`; `replicated_txid` is read from the cached
  `Replica.Pos()` after the upload (store.go `SyncDB`, db.go `SyncAndWait`).
  `wait:false` captures locally and leaves the upload to the monitor.
- **Gate corollary.** TXID order is commit order, so any sync-wait *issued
  after* a commit implies that commit is durable when the call returns. The
  gate is: handler settles → join the in-flight sync-wait for the cell's db →
  release the response. Concurrent gates on one db serialize on the per-db
  sync locks and each pass picks up all accumulated frames — group commit for
  free; one PUT settles a batch of responses.
- **Other endpoints** (HEAD): `GET /txid`, `GET /list`, `GET /info`,
  `GET /debug/sync-status`, register/unregister, start/stop, pprof. Caution:
  `/debug/sync-status` calls `Replica.calcPos(ctx)`, which appears to consult
  the remote — do not poll it as a free watermark without verifying; the
  cheap cached position (`Replica.Pos()`) surfaces only in the `/sync`
  response today.
- **No push interface.** No `/events`/subscribe endpoint, no fault-injection
  hooks anywhere in the tree. `ReplicaClient` is a clean interface with an
  existing `file://` backend; Litestream is importable as a Go library
  (tracker #942).
- **What this retires in celld if adopted:** the `hibernate` 1500 ms
  sleep-past-the-sync-interval and the `epoch_replicated` LIST-per-eviction
  boolean both exist only because celld cannot see the replicator's position;
  sync-wait/position queries replace both and *reduce* bucket ops. The
  macOS live-sync defect ([[litestream-05]]) might be worked around by
  explicit sync forcing the capture path on demand — lab test required.
- **celld gate insertion point** (from the write-path survey): the response
  await in `run_do_local` (`celld/src/lib.rs`), on tokio, off the cell
  thread. There is no per-request transaction — a request produces 0..N
  commits — but the sync-wait corollary makes that irrelevant. Output edges
  beyond the HTTP reply (streaming bodies, WebSocket sends, `waitUntil`
  commits after publish, RPC replies) need an explicit scope decision; half a
  gate must not be labeled DO-equivalent. Alarm gate = do not consume/clear
  until durable, closing the two-write window class of [[v1-failure-modes]].

## Economics

- Forced sync per gate batch: one UDS round trip (~negligible) plus one S3/R2
  PUT RTT (~10–40 ms) per settled batch; write-heavy cells produce more,
  smaller L0 files → more class-A ops and compaction. A few-ms linger before
  firing trades latency for cost. Measure, don't assume.
- Zero-op alternative: wait on the *natural* 1 s cadence (no forced upload) —
  identical PUT count to today, latency ≤ sync-interval. Today this requires
  polling the socket; the `/wait` ask below makes it a blocking call. The
  choice becomes a per-call dial: `/wait` free ≤1 s; `/sync wait:true` ~30 ms
  for latency-sensitive paths (repricing the `stash()` tension in
  [[design-principles]] — flush-on-stash piggybacks a sync, not a hand-rolled
  bucket round-trip); `allowUnconfirmed` skips both.

## Upstream ask-list (all UDS-local; zero S3 delta)

1. **`GET /events`** — push ndjson/SSE position feed: register/unregister,
   wal-captured `{db, txid}`, ltx-sealed, upload-done `{db,
   replicated_txid}`, checkpoint, restore lifecycle, stall/error events.
   Supported replacement for log-tailing; also the watchdog that would have
   made the macOS frozen-txid defect visible immediately.
2. **`POST /wait {path, min_txid, timeout}`** — block until the *cached*
   replicated position ≥ min_txid without forcing a sync; `min_txid`
   defaulting server-side to the local position as-of-now removes all client
   bookkeeping. Optional `force_after_ms` bounds latency.
3. **Cheap cached-position read** — `{txid, replicated_txid}` from
   `Replica.Pos()` with no remote calls (today only `/sync` returns it).
4. **Fault-injection test mode** — torn LTX write, crash between capture and
   seal, skipped fsync, upload failure/duplicate, retention-deletes-
   mid-restore. Not needed to start: see harness route below. The vehicle, if
   proposed, is #1221's extraction proposal.

## DST position: model conformance, not seeded capture

A Go subprocess can never replay under the seeded simulator; no upstream API
changes that. The sim keeps its durability oracle ([[designs/dst]]), and the
oracle becomes *falsifiable*: a small Go harness imports Litestream as a
library, wraps `ReplicaClient` in a fault-injecting decorator over the
`file://` backend (zero S3, zero upstream patches), drives real
capture/restore code, and asserts that observed behavior stays within what
the sim's model permits. `tests/runtime/fake_litestream` graduates to "real
litestream, hostile universe." If torn frames must ever run *inside* the
seeded loop, that is the in-process-capture door again — the deferred punt
stands, unchanged, as the escalation path.

## Facts — issue tracker (surveyed 2026-08-01)

- **#868 "Synchronous replication?"** (2025-12): Ben Johnson proposed exactly
  the watermark scheme — "an API for reading the current TXID & the furthest
  replicated TXID… poll replicated TXID until at least the previously read
  TXID + 1." Closed 2026-02 by `sync --wait` (referenced as #1134) plus
  `replicated_txid` in the sync response (PR #1141, merged). The semantics
  are maintainer-endorsed and shipped; only the no-forced-sync wait and the
  cheap cached read are missing.
- **#129 "Change Data Capture"**: closed wontfix ("fairly complicated") —
  row-level logical changesets, distinct from a position feed; a `/events`
  proposal does not collide with it.
- **#1203** (open): replica sync logging floods INFO — demand for structured
  sync visibility; people scrape logs for this today. #424 (closed) asked for
  healthcheck pings. VFS precedent: `litestream_txid()` / `litestream_lag()`
  SQL functions shipped (#851/#852) — upstream builds position observability
  when asked, so far only on the VFS path we rejected.
- **#1221** (open): maintainer-side structural proposal documenting that
  sync/checkpoint fixes cascade (7 follow-ups to one #1210 optimization)
  because of shared mutable state and implicit phases. Independently
  corroborates [[litestream-05]]'s degraded-primitive risk register, and its
  extractions are the seams fault hooks would need.
- **#942** (closed): Litestream importable as a Go library — the enabling
  fact for the conformance harness.
- Testing investment upstream is statistical soak (#1183, #1220, #1273,
  nightly CI); no fault-injection or simulation issues exist.

## Upstream posts

**Post 1 is FILED: litestream #1420, "Blocking wait on replicated position
without forcing a sync" (opened by ry, 2026-08-01, open).** It asks for (a)
a cheap read of the cached `{txid, replicated_txid}` pair (today only the
forcing `POST /sync` returns it, and `/debug/sync-status` recomputes the
remote position instead of reading the cached `Replica.Pos()`); (b) `POST
/wait {path, min_txid?, timeout?}` blocking on the natural sync cadence
without triggering an upload, `min_txid` defaulting server-side to the local
position at call time, optional `force_after_ms`. Framed as the #868 polling
loop packaged as one blocking call; PR offered.

**Post 2 is FILED: litestream #1421, "Position event stream over the control
socket (`GET /events`)" (opened by ry, 2026-08-01, open).** It proposes a
streaming ndjson endpoint on the control socket — register/unregister, sync
completion with local TXID, upload completion with replicated TXID,
checkpoint, restore lifecycle, and repeated-failure/stall events — scoped
explicitly to positions, not row data (distinct from the #129 CDC wontfix),
citing the VFS `litestream_txid()`/`litestream_lag()` precedent and the
stall event as a watchdog for #1083-style silent failure; PR offered.

Do NOT post the fault-injection ask — the library harness needs no
permission, and a later comment on #1221 with the harness in hand is a
stronger opening.

## Open items

- Watch litestream #1420 (/wait + cached-position) and #1421 (event
  stream); on acceptance signals, decide who writes the PRs.
- Lab-verify sync-wait under directory-watch dynamic membership (register/
  unregister races, the 409 `ErrDatabaseNotOpen` path vs hibernation), and
  the latency distribution under load.
- Lab-test whether explicit sync circumvents the macOS live-sync defect.
- Decide gate failure policy (sync error/timeout ⇒ fail the response, DO
  style, vs degrade to unconfirmed) and the gated-output-edge scope.
- Build the Go library fault harness; wire its scenarios to the sim oracle's
  allowed behaviors.
