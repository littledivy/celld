# Fly.io Sprites

**Summary.** Sprites (launched ~late 2025, design post Jan 2026) are the closest
commercial cousin to Cells v2: instant-creation Linux VMs with persistent
storage, auto-sleep when idle, usage-based billing, aimed at AI agents and
prototyping. Their architecture independently validates the bucket-as-spine
design: object storage as root, SQLite + Litestream for all metadata,
checkpoints as metadata shuffles. Key differences: Sprites are full VMs
(heavier, more general) and hosted- only (no self-host, no BYO-bucket).

## Facts

- ~1-2s creation; 100GB durable storage; auto-sleep when inactive; billed only
  for storage blocks actually written and active time. [1]
- Three design moves: (a) no user container images — every worker runs one
  standardized container, pre-provisioned empty Sprites make create ≈ start; (b)
  object storage as root FS via JuiceFS-style split: immutable data chunks on
  S3-compatible storage, metadata in local SQLite made durable with Litestream,
  NVMe as read-through chunk cache — workloads not pinned to hardware; (c)
  inside-out orchestration: user code in an inner container, orchestration
  (storage, services, logging) in the VM root namespace. [1]
- Global orchestrator: Elixir/Phoenix; object storage is primary metadata store;
  each ACCOUNT gets its own SQLite DB durable via Litestream (~300ms restores).
  [1][2]
- Checkpoints "merely shuffle metadata" (chunks immutable) → cheap, routine,
  version-control-like. [1]
- Positioning: interactive/latency-tolerant workloads — prototyping, AI agents;
  NOT for sub-ms production paths. Suggested flow: prototype on Sprites →
  graduate to Fly Machines. [1]
- Litestream writable VFS was built for Sprites ([[litestream-05]]).

## Inferences

- Category (per ry, 2026-07-16): Sprites is a Linux sandbox service, same bucket
  as Daytona/E2B/exe.dev — a persistent COMPUTER, not an actor system (no per-ID
  addressing, no exactly-once). "Closest cousin" refers to its ARCHITECTURE, not
  its category ([[competitors]] taxonomy).
- Fly reached the same conclusions from the VM side that Cells reached from the
  isolate side: object storage is the source of truth; local disk is a cache;
  per-entity SQLite; sleep-by-default economics for agents. Convergent evolution
  = thesis validation.
- Sprites' weight class differs: a VM per agent is general (real bash, real
  packages) but heavy. Cells' bet is the opposite corner — 10k+ mostly-sleeping
  isolates per node, ms wakes, ~zero idle cost. Sprites is rented muscle; a cell
  is the durable self. They compose rather than strictly compete
  ([[agent-tooling-signals]]).
- No self-host/BYO-bucket story → the portability wedge remains open.

## Open questions

- Sprites pricing specifics and traction. (Research pending.)

## Sources

- [1] https://fly.io/blog/design-and-implementation/ (fetched 2026-07-16)
- [2]
  https://simonwillison.net/2026/Jan/15/the-design-implementation-of-sprites/
  (fetched 2026-07-16)


