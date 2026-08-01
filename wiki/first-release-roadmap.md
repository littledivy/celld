# Roadmap to v0.0.1

**Status: release candidate hardening, 2026-08-01.**

v0.0.1 is a standalone, open-source alpha. It does not require or advertise
the Managed Control Plane. Its release claim is deliberately concrete:

> A stranger can deploy a supported Wrangler project to an S3-compatible
> bucket, run a mutually reachable multi-node celld fleet, and preserve one
> authoritative writer and durable application state through load and node
> loss.

The 10,000-cell lab proof has been reached. Remaining work is consolidation,
honest publication, and a small number of operational edges—not inventing a
second product around the engine.

## Current scorecard

| gate | state | evidence or remaining work |
| --- | --- | --- |
| standalone deploy/run | green | `celld deploy` writes directly to the bucket; daemons need no CMCP |
| peer discovery and routing | green | bucket node leases, signed single-hop routing, stale-route reread |
| private peer security | green | versioned body-bound HMAC; operator supplies WireGuard/Tailscale because peer HTTP has no TLS |
| multi-node WebSockets | green | 20,000 concurrent clients held across ten nodes; owner-loss close is explicit |
| capacity and node loss | green with policy | 10,000 residents; N-2 exact-ledger pass requires admission headroom |
| alarms | green at tested scale | 1,000 hibernating recurring alarms, exactly 3,000 effects; p99 lateness 18.72 s |
| nested actor calls | partially green | 1,000 ten-cell rings exact; explicit self-call/reentrant-cycle contract still needs a focused test |
| static assets and deploy cutover | green | asset-only and Worker-plus-assets deploy; A→B rolling smoke without content mixing |
| distribution | implemented | native installer, GitHub release assets, cached multi-arch GHCR image |
| diagnostics | functional, scale issue | signed live-peer probes work; hundreds of expired sessions can make unfiltered diagnose too slow |
| publication | open | bind the final clean report and website claims to the exact immutable release commit |

Detailed measurements and red frontiers are in
[`release-lab.md`](release-lab.md).

## v0.0.1 contract

### Included

- Public MIT `celld`, explicitly alpha.
- Supported Wrangler module Workers, Durable Object bindings, and co-deployed
  or asset-only static assets through `celld deploy`.
- One node as a complete system and multiple mutually reachable nodes for
  capacity and availability.
- One S3-compatible bucket as deployment, membership, ownership, fencing, and
  durable-state authority.
- Litestream replication and restore for one SQLite database per cell.
- Authenticated private peer routing for buffered/streaming HTTP, supported
  service-binding calls, and hibernatable WebSockets.
- Alarm delivery for resident and hibernated cells, including dead-node
  reconciliation.
- Explicit pressure watermarks, LRU shedding, and fleet diagnostics.
- Native binaries plus a Linux x86-64/ARM64 container that includes the pinned
  Litestream binary and esbuild.
- Exact-version installation and rollback.

### Explicit alpha limits

- celld does not provide public ingress, TLS termination, NAT traversal, or a
  traffic relay. Peer addresses belong on a trusted private network or
  encrypted overlay.
- The runtime does not implement every Cloudflare Workers binding or Node API.
  Unsupported Wrangler configuration fails rather than disappearing silently.
- Durability inherits Litestream replication lag; it is not Cloudflare's
  output-gate durability contract.
- A configured resident ceiling requires spare capacity. Packing every node to
  its hard limit is not an availability configuration.
- Rolling deployment across compatible code is supported. Renaming or deleting
  Durable Object classes with historical replicas has no automatic migration
  policy in v0.0.1.
- Unattended automatic updates, global placement, and arbitrary untrusted
  multi-tenant code are out of scope.

These limits belong in the public README/docs and website, not only in this
private roadmap.

## Completed release work

### Standalone product path

The public CLI, README, docs, installer, and landing path are bucket-first.
Bare help is local and names the documentation and environment variables.
`celld deploy` accepts the supported Wrangler subset and commits an immutable
deployment before updating `deploy/current.json`. Nodes poll and load that
bucket pointer without a serving control plane.

### Multi-node protocol

Each node publishes a random process-session lease containing its reachable
advertise address, protocol version, and coarse load. Owner records point to a
specific node session and fencing epoch. Cached routing is bounded by that
lease. A typed stale response causes one authoritative reread and at most one
retry; peers do not recursively proxy.

The first node creates a fleet peer secret in the bucket. Requests are
protocol-versioned, body-bound, HMAC-authenticated, clock-bounded, and
replay-protected. This prevents another party on the private network from
pretending to be a peer; it does not encrypt payloads.

### Capacity and failure behavior

Nodes publish resident count, WebSocket count, CPU, RSS, file descriptors,
pressure, and cumulative shedding. Admission can forward a cold unowned cell
to a lower-load peer. Under configured pressure, celld replicates and closes an
inactive least-recently-used cell, conditionally releases ownership without
resetting the epoch, and avoids immediately reacquiring while above its low
watermark. Active requests and live host WebSockets pin a cell.

The release lab held 10,000 cells and 20,000 sockets. With ten nodes and
headroom sized for two failures, halting two VMs left all 10,000 cells
available on eight survivors; every ledger matched and availability returned
at p99 11.2 seconds. This is the basis for the multi-node claim.

### Workload breadth

The lab no longer depends on manual poking. Seeded drivers provide exact
oracles for chat/WebSocket traffic, recurring alarms, Worker-only load, static
assets, rolling deploys, actor rings, node loss, connection churn, and durable
ledger contents. Findings have produced process tests and DST ratchets for the
underlying mechanisms.

### Distribution

The public repository builds attested native release assets and a cached
multi-architecture GHCR image. The native installer verifies artifacts and
switches an atomic current pointer. The container is the practical server/lab
distribution and includes runtime dependencies; the binary remains useful for
local CLI workflows and non-container operators.

Before the announcement, the provisional `v0.0.1` tag and image tag may be
redefined while the release itself is still being authored. After announcement
they become immutable. Digest and `sha-<public-commit>` image references are
already immutable identities.

## Remaining gates

### 1. Close the small correctness/operability edges

- Add focused black-box coverage for cellA→cellA, cellA→cellB, and a bounded
  reentrant A→B→A cycle. The ring benchmark proves broad cross-cell traffic but
  should not substitute for an explicit semantic contract.
- Make `celld diagnose` scale with current live peers rather than sequentially
  paying for every expired process generation.
- Decide whether incompatible historical Durable Object classes are an
  explicitly documented v0.0.1 limitation or need a minimal quarantine command
  before release. Do not silently discard their durable markers.
- Keep the full private tier green on the exact release candidate, including
  the alarm, pressure, deployment, and DST ratchets.

The 20,000-addressable/10,000-resident ring hill is valuable architectural
work, but it is not required to claim the already measured 10,000-resident
alpha. Its red result must be documented rather than hidden.

### 2. Produce the final bound report

Run or select one clean, exact-release-commit evidence set and publish a short
report containing:

- provider-derived hourly/monthly hardware denominator;
- exact node plan, region, count, image digest, versions, and bucket isolation;
- workload shape and duration;
- resident cells and concurrent connections;
- request/connect/alarm/failure percentiles;
- celld, Litestream, and whole-container resource distributions;
- R2 storage and operation counts;
- node-loss and rolling-deploy outcomes; and
- every preregistered failure, including residual known-red hills.

Do not average away node imbalance or quote only a successful percentile.

### 3. Reconcile public claims

Update the website, public support matrix, limitations, and docs from the same
report. In particular:

- separate nominal density from required failure headroom;
- distinguish resident alarm precision from hibernated restore lateness;
- describe R2 and Litestream as measured dependencies;
- state the private-network/TLS boundary plainly; and
- keep CMCP, billing, automatic updates, and managed ingress out of the
  standalone launch story.

### 4. Rehearse and publish immutably

1. Rebase the candidate, run repository checks, the full private tier, and the
   public release workflow.
2. Install anonymously with the website command and deploy a fresh example.
3. Pull the public container by digest on both architectures where available.
4. Verify GitHub attestations, checksums, version/help output, documentation
   links, and rollback to an earlier exact version.
5. Confirm the public repository snapshot contains no private paths or corpus.
6. Enable the intended release immutability and publish the final tag/assets.
7. Repeat anonymous installer, container, and docs checks after publication.

## Not a v0.0.1 dependency

- CMCP enrollment, managed deployment history, fleet UI, or presence.
- Billing, quotas, teams, fleet roles, or account deletion.
- The GitHub App and per-PR environments.
- Automatic celld updates.
- Global placement, managed ingress, or built-in peer TLS.
- A 100,000-cell/10,000-resident eviction proof.

Those are important product or robustness projects, but making them release
dependencies would blur the standalone alpha into an unfinished managed
service.

## Release criterion

Ship when the exact public v0.0.1 artifacts can reproduce the documented
standalone multi-node proof, every public claim matches that evidence, the
remaining limits are explicit, and rollback has been rehearsed.
