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

2. **Single-node restart serves `owner unreachable` for ~40 s —
   suspected routing bug.** Sequence: `systemctl stop` (graceful
   SIGTERM drain), wipe `CELLD_WATCH`, start a fresh node on the same
   address. The counter cell's ownership record still named the dead
   session at `127.0.0.1:8080`. The new node forwarded to that address
   — itself — and got back the authoritative answer `peer no longer
   owns Counter:…`, four times in under a second, then failed the
   request with `DurableObjectRoutingError: The Durable Object owner
   is currently unreachable`. Takeover happened only ~40 s later, at
   lease expiry, and then restore was instant and correct.
   The suspicious part: `peer no longer owns` is not "unreachable" —
   it is a live, authoritative denial from the recorded owner. That
   answer could invalidate the cached record and trigger the
   authoritative reread + takeover immediately, instead of being
   retried and then surfaced as unreachability. Separately, the drain
   docs say a stopping node "hands every resident cell to a peer by
   releasing its ownership" — with zero peers the release either did
   not happen or did not cover this idle cell, which is worth a look
   on its own: a graceful single-node stop should leave nothing that
   forces the successor to wait out a lease.
   **Suggested change:** treat an authoritative ownership denial as
   record invalidation on the routing path; check what the drain
   releases when no peer takes the handoff.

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
