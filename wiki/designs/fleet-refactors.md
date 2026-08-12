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
  writes env only when `LAB_LTX_COMPACTION=on`, so when the engine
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

## Engine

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

## Measurement

- **Driver ledgers deserve first-class analytics.** The mix driver's
  ten-second windows and terminal-failure events answered every
  question tonight, but only through ad-hoc jq over journalctl.
  Export them (and `restore_plan` / `ltx_compaction` events) to
  Parquet continuously so duckdb can join client-side windows against
  engine events; `export-mix-telemetry.sh` is most of the way there.

- **Lease renewals need an attempt bound tied to proven authority.**
  The 2026-08-12 10:15Z R2 brownout fenced 9 of 18 nodes the same way:
  one renewal in flight, hung, still inside the S3 client's 15 s
  timeout when the watchdog expired — a single stuck CAS eats the
  whole authority window. Bound each attempt to
  min(~2.5 s, remaining/2) on the lease's own transport and retry at
  once on timeout; two or three fresh attempts fit where one hung one
  died, and a fresh attempt escapes a black-holed connection. Timeout
  maps to the existing Ambiguous outcome, so safety is unchanged.
  This is the concrete form of 4c1e9af8's "budget lease I/O against
  proven authority."
