# Retire fake litestream: the test suite runs the production replicator

**Status: DONE (2026-08-04), including full engine retirement same day.**
`celld-ltx` was the default replicator, but the black-box suite pinned
`CELLD_REPLICATOR=litestream` everywhere and threaded a 374-line fake
litestream binary (own cargo tree, bundled SQLite, curl, a Unix control
socket, per-write IPC) through 43 scenarios — simulating a backend
*structurally incapable of RPO=0* (its `/sync` acked before upload; the
SIGKILL drill lost 20/20). Tests now run what ships; the fake crate is
deleted.

## The P0 the migration caught on its first full run

The owner-side peer handler acknowledged **proxied Durable Object writes
without consulting the output gate** — zero replica uploads before the ack,
an RPO=0 violation. It was invisible to the fake (its `/sync` acked
unconditionally, so the gate always "passed") and to the live fleet drills
(WebSocket fan-in rides the gated WS path). Fixed in main.rs by gating the
peer reply on `write_position` exactly as local dispatch does;
`twoBareManagedNodesProxyAndFailOver` and the dead-owner redispatch test pin
it. This is the whole argument for the migration in one finding: a fake that
cannot fail cannot guard the invariant.

## Other findings while porting

- ltx restores issue ranged GETs; the fixtures answer real 206/416 now.
- Unacked writes are discarded on restart (the epoch advances); the parity
  test pins that instead of the fake-era acked-but-unreplicated recovery.
- The fixtures grew `faults.failReplicaWrites`/`failReplicaReads` as the
  replacement fault injectors — bucket-level faults reach the gate directly
  instead of impersonating a control socket, and the `/ltx/` assertions
  became real instead of vacuously true (the fake never wrote `/ltx/`).
- Fixture PUT-counting must tolerate ltx coalescing: acked writes batch onto
  shared uploads, so per-write durability proofs assert count lower-bounds,
  not exact equality.
- Scenarios with no in-process analogue were deleted with the lane
  (`litestreamDiesAfterSigkill`, invalid-binary refusal,
  `replicationProcessExitSelfFences`): persistent gate errors + DST carry
  the invariant.

## Full retirement (second pass)

Executed on ry's call — "kinda nice to have, but if it induces massive
complexity then get rid of it." The external litestream backend left the
engine (`a408050`):
`replication.rs` went 1130 → 133 lines (`NodeRepl`, supervisor, control
socket, register API, YAML config, GOMEMLIMIT and log plumbing deleted;
`Backend` collapsed to ltx-only; `CELLD_REPLICATOR` and `LITESTREAM_BIN` no
longer read). Release/CI surfaces went the same day: the Cargo metadata
pin, the nightly litestream build steps, the lab artifact chain. The lab
fleet machinery is celld-only — per-write gating makes a pre-handoff drain
moot. The landing schematic labels the wire "SQLite → LTX" and credits the
LTX format. Binary effect: ~80 KB — the complexity was the point.

**Surviving on purpose:** `crates/ltx` (the replicator itself, vendored
lineage documented), its differential tests against a real litestream
binary at the v0.5.11-line pin, `uninstall.sh`'s legacy `bin/litestream`
link cleanup, and `install_test.sh`'s foreign-entrypoint refusal check.

Validation ran the standard three gates plus the full suites on the ltx
default. Known reds at the time, both pre-existing on main with either
engine: the truncated-peer response test and the workerd
request-cancellation check (the latter later resolved as test starvation —
[ingress-abort-across-do-dispatch](ingress-abort-across-do-dispatch.md)).
