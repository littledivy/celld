# Refactors the fleet keeps asking for

Running log of refactor candidates discovered through fleet
experimentation. Each entry names the incident that motivated it; an
entry with no incident is a smell, not a finding. Started 2026-08-12
during the compaction A/B nights.

## Lab harness

- **Per-prefix state must be per-prefix everywhere.** `overlay.json` is
  shared across fleet configs, so operating two fleets alternately
  clobbers the map and `configure` dies on a silent `jq -er`
  (2026-08-11, fault fleet vs standing fleet, twice). Same class:
  `renew-lease` renews only its config's prefix, which is how both mix
  drivers got reaped mid-rollout. Either key every state file by
  `LAB_PREFIX` or make every command derive state from its config
  rather than a shared file.
- **`configure` cannot express explicit-off.** The compaction plumbing
  writes env only when `LAB_LTX_COMPACTION=1`, so when the engine
  default flipped to on there was no way to configure a node off
  without hand-editing env files. Config vars should write through
  as-given, with absence alone meaning engine default.
- **Unit templates are coupled to engine flags with no probe.** The
  split-port `fleet.sh` wrote `--internal-listen` into units for an
  engine that does not know the flag; 18 nodes were one restart from a
  crashloop and n1 found it (restart counter 69). `configure` should
  ask the image (`celld --help` or a `--print-flags`) before writing
  flags, or unit templates should version with the engine, not the
  harness checkout.
- **Silent fault injection is instrument error.** The fault collector
  built `root@root@ip` ssh targets and three "clean" runs measured
  nothing; the retracted first fault chart failed the same way. Now
  enforced in `collect-fault.ts` (abort when a fault does not land);
  the general rule belongs everywhere the harness mutates a remote:
  every mutation verifies its effect or the run is invalid.
- **Long remote runs must not ride the operator's ssh session.** A
  connection reset orphaned a collector mid-run (it survived by luck).
  Anything longer than a minute belongs under nohup/systemd-run on the
  remote with a poll, which the harness should provide as a helper.
- **The collector must retain drain pins before the outer grace expires.** The
  2026-08-13 required-affinity repeats reached Kubernetes' outer termination
  grace while donors still made intermittent progress. Celld therefore emitted
  no no-progress stall event, and the collector reduced `/state` without its
  `drainPins` field. Retain the bounded pin projection on every quiescing sample
  or take a final snapshot when a Pod enters termination.

## Engine

- **Drain telemetry names every quiescing pin locally, but the loaded candidate
  still fails.** The first 2026-08-13 GKE
  run ended its last two donors with all eight permits in `quiescing`, while
  140 and 518 residents remained. A later zero-load replacement proved that
  some permits retained forwarded requests after their clients disconnected.
  The narrow remote-abort correction passed locally, but its loaded repeat
  still ended one donor at `quiescing=8` with 299 residents. The state surface
  now joins the core pin to the request ID, local or forwarded origin, pin age,
  handler or response phase, header and body state, active-request count,
  output-gate count, durable TXID, acknowledgement point, and cancellation
  state. A three-node test fills all eight permits with forwarded response
  bodies, abandons every caller after SIGTERM, and proves that all residents
  reach the successor. Two required-affinity candidate repeats still ended a
  donor at `quiescing=8`. Weighted terminal loss was 35.40%, compared with
  32.65% for the baseline. The response-body fix improved the L1 restore mix,
  but it did not fix loaded availability.
- **Drain completion needs a celld-native successor-capacity gate.** Soft Pod
  anti-affinity made the one-Pod surge real and cut Kubernetes Deployment
  completion from 198.535 to 13.890 seconds. New empty Pods became Ready before
  they adopted the old Pods' cells, so fleet recovery still took 114.992
  seconds and terminal loss remained 34.15%. Pace each donor's next release
  batch against successor publication or a bounded fleet restore backlog. Do
  not make every deployer implement an ownership-aware rollout controller.
- **Connection failures have structured, rate-limited telemetry.** One
  donor
  emitted 44,571 `eprintln!` records in a short rollout: 43,909 caller closes
  before message completion and 662 response-header timeouts. The log reached
  12.6 MB. The request path now increments cause-specific counters and emits at
  most one structured sample per second with the peer and listener surface.
  Synchronous stderr is no longer on this path. The loaded candidate did not
  improve availability, but per-request lifecycle diagnostics doubled the
  retained log volume and confound the isolated performance effect.
- **Acknowledged operations have a local audit trail through the output gate.**
  A
  no-rollout control acknowledged 91,116 logical operations, but its exact
  operation-ID audit found 91,108 rows. A fresh repeat was exact, so the defect
  is intermittent. The request-lifecycle event now records the request ID,
  acknowledgement point, output-gate decision, durable TXID, and cancellation
  outcome at `timing=debug`. Both loaded candidate audits were exact. No new
  mismatch occurred, so the events did not explain the earlier anomaly.
- **Persist or lazily seed the compaction watermark.** Every
  activation restarts `compacted_txid` at zero, so an above-threshold
  cell pays a LIST pair per restart to rediscover coverage. Measured
  cheap (415-879 ms, once), but at fleet scale it is pure waste; the
  local db meta or the destination listing's first page could seed it.
- **Background work needs a scheduling contract, not case-by-case
  fixes.** Three incidents, one shape: lease renewals starved by
  restore polling on the core thread (n3/n6 fences), durable writes
  starved by compaction merges on runtime workers (the 04:2x roll
  abort), and stdout logging blocking Tokio workers before the lossy
  writer. Each got a local fix (dedicated runtime, spawn_blocking +
  pacing, non-blocking writer). The pattern wants a policy: CPU-bound
  work goes to the blocking pool, background I/O gets a duty-cycle
  bound, and nothing shares a scheduler with the lease timer.
- **Advertised addresses are load-bearing and unversioned.** Ownership
  and lease records carry the owner's address; changing the advertised
  port (a59dd3c6) strands every pre-upgrade record on the old listener
  with no migration. Records could carry a protocol/port set, or
  takeover clients could fall back through known listeners; either
  way, "change what a node advertises" needs a compatibility story
  the same way the LTX format does.
- **The one-shot restore-plan inspector wants to be an engine
  surface.** `tests/lab/restore-plan` rebuilds client config by hand;
  a read-only `celld inspect restore-plan <cell>` would serve
  operators debugging slow takeovers and remove a private tool that
  can drift from the real plan computation.
- **Lease renewals need an attempt bound tied to proven authority**
  — implemented 2026-08-12 (renewal attempts bounded to
  min(2.5 s, remaining/2); timeout maps to the existing Ambiguous
  outcome). The 10:15Z R2 brownout fenced 9 of 18 nodes the same way:
  one renewal in flight, hung, still inside the S3 client's 15 s
  timeout when the watchdog expired — a single stuck CAS ate the
  whole authority window. The bound gives the ambiguity read-back a
  chance to run while authority remains; a truly dead store still
  fences. This is the concrete form of 4c1e9af8's "budget lease I/O
  against proven authority."

## Measurement

- **Driver ledgers deserve first-class analytics.** The mix driver's
  ten-second windows and terminal-failure events answered every
  question tonight, but only through ad-hoc jq over journalctl.
  Export them (and `restore_plan` / `ltx_compaction` events) to
  Parquet continuously so duckdb can join client-side windows against
  engine events; `export-mix-telemetry.sh` is most of the way there.
