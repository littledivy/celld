# GCE run friction log — 2026-08-10

The first full celld node on Google Compute Engine, against
`gs://celld-lab-dev/gcpvm` (see [[gcs-support]] § Validation for the
run itself). This page records the friction, the seeming bugs, and the
suggested changes, in the order they were hit. Preserved as of its
date.

## What was hit

1. **GCE default access scopes break a gs:// node silently-in-waiting.**
   A console-created VM ships the default service account with the
   `devstorage.read_only` scope. A celld node on it would read the
   bucket fine and then fail every CAS write — ownership, deploys,
   replication — with permission errors, even when the service account
   itself holds `objectAdmin`; the OAuth token is capped by the scope,
   not the IAM grant. The run used a fresh VM with `--scopes
   cloud-platform` and the `celld-dev` SA attached.
   **Suggested change:** one sentence in `celld/docs/README.md`'s GCS
   section — a Compute Engine node must have an access scope that
   permits storage writes (`cloud-platform`), because the default
   scope permits only reads.

2. **Graceful shutdown can exit before its ownership releases commit
   — root-caused 2026-08-10, the same day.** Symptom: `systemctl
   stop`, wipe `CELLD_WATCH`, restart on the same address; the
   successor answered `DurableObjectRoutingError: … owner is currently
   unreachable` until the dead session's node lease expired. First
   reading blamed the routing path and reported a ~40 s window; both
   were wrong. The window is the 10 s lease TTL (`CELLD_TTL_MS`) —
   the rest of the 40 s was the probe simply not sending requests —
   and the routing path behaved correctly: cached route, denial,
   exactly one invalidate-and-redispatch (`logic/routing.rs`), an
   authoritative reread that returned the same stale record, fail.
   Treating the denial as takeover evidence would be unsafe anyway:
   it proves the process at the advertised address is not the
   recorded session, not that the recorded session is dead, and
   taking over early on address reuse is a split-brain invitation.
   The real defect is in the Handoff drain. `StopCause::Evict {
   rebalance: true }` parks the cell in `Phase::Dormant` and only
   then pushes `Effect::ReleaseOwner`, fire-and-forget
   (`logic/lib.rs`, `runtime_stopped`). `Dormant` does not occupy
   capacity, the drain loop exits on `occupied == 0` polled every
   50 ms (`main.rs`), and nothing after the loop waits for in-flight
   effects — so the process exits mid-release. The release itself is
   a GET plus a retry-free conditional PUT
   (`ownership_store.rs::release_owner`): two sequential round trips
   that win a 50 ms race against localhost minio (why the corpus and
   lab never saw this) and lose it against any real bucket. A
   graceful stop therefore leaves the record owned and the successor
   waits out the lease, on every provider, single-node or not — GCS
   only made it visible.
   **Suggested fix:** count cells with an in-flight release
   (`cell.releasing`) in `DrainStatus`, and let the Handoff drain
   wait for `occupied == 0 && releasing == 0` — still bounded by
   `CELLD_SHUTDOWN_DRAIN_MS`. Two adjacent gaps worth closing in the
   same pass: `pump_release` walks `residents()` only, so a cell
   already idle-evicted to `Dormant` (reachable with
   `CELLD_IDLE_EVICT_S`) keeps its record through a Handoff drain
   with no race needed; and a fully drained Handoff exit could
   delete its node lease so a successor sees death immediately even
   for anything the drain missed. Ratchet: a `tests/dst/` case that
   delays the release completion and asserts the drain does not
   report drained while a release is outstanding.

3. **Telemetry stamps `region=us-east-1` on a GCE node.** The
   cell-startup and publication events carried `region=us-east-1` on a
   VM in `us-central1-a` serving a `gs://` fleet with no AWS
   configuration at all. Cosmetic, but it will mislead anyone reading
   telemetry from a mixed or non-AWS fleet.
   **Suggested change:** derive the label from something
   provider-neutral, or omit it when no region is configured.

4. **`celld deploy` vs a Deno-managed esbuild.** The laptop's only
   `esbuild` on PATH was a dangling Deno-install symlink
   (`~/.deno/bin/esbuild` → a moved `.deno` store path), so deploy
   refused. The error message was good — it names `CELLD_ESBUILD`,
   which fixed it, pointed at the native binary inside Deno's npm
   cache (`~/Library/Caches/deno/npm/…/@esbuild/darwin-arm64/…`).
   No celld change suggested; logged because the failure mode
   (symlink exists, target does not) is likely to recur on
   Deno-centric machines.

## What worked better than expected

- **Cross-building from macOS is now a one-liner.** With v8 152.1's
  prebuilt static libs, `cargo zigbuild --profile lab -p celld
  --target x86_64-unknown-linux-gnu.2.31` produced a working 60 MB
  Linux binary in 1m38s on the first attempt — bundled SQLite, ring,
  zstd, and jemalloc all linked under zig cc.
  **Suggested change:** record this path in
  [`release/dev-environment.md`](../release/dev-environment.md) as the
  fast way to get a lab binary onto a Linux box without a runner.
- **The metadata-server credential path needed zero code or
  configuration.** object_store's chain picked it up; the node's only
  GCS setting was `--bucket gs://…`.
