# v2 design principles (working set)

**Summary.** Conclusions accumulated from the July 2026 revisit conversations,
held as principles to test candidate designs against. These are OURS
(inference), grounded in [[cells-v1-lessons]], [[litestream-05]],
[[fly-sprites]], [[rivet]], [[durable-objects-reliability]],
[[agent-tooling-signals]].

## The principles

1. **The bucket is the only coordinator.** Data AND ownership live in object
   storage. Leases are CAS'd objects; nodes never talk to each other about
   ownership. No membership, no gossip, no consistent hashing, no failure
   detector. Storage-level fencing: stale writers' CAS fails at the bucket
   ([[object-storage-cas]]). A hibernating per-fleet DO may carry deployment
   commands and advisory presence, but cannot authorize takeover or cause
   self-fencing; a DO outage must remain an inconvenience (hosted exception
   evaluated and rejected 2026-07-24, [[hosted-coordination]]).
2. **Nodes are cattle — within one durability domain.** Any node can serve any
   cell by winning the lease; a dead node is just an expired lease. Routing
   hints are an optimization added later, never a correctness dependency.
   Under bucket-per-region sharding a cell can only be served where its state
   lives, so acquiring a cell outside its home bucket is a correctness bug (it
   silently creates a second empty cell), not a slow path
   ([[global-topology]], 2026-07-22).
3. **Every deleted mechanism is a mechanism you don't simulate.** Scope-cut and
   testability are the same axis ([[deterministic-sim-testing]]). v1's
   `distributed_lock.rs` was touched in **89 of 197 commits** and reached
   2,175 lines with 16 message types; its deadlocks (#106, #117) came from
   coupling coordination to resource lifecycle in one async actor. ⇒ **the
   thing that decides ownership must not also own the process**
   ([[v1-failure-modes]] class 5) — the sans-IO core is what enforces this,
   and it is the discipline most easily lost.
4. **Delegate to a strong primitive; never re-implement one — unless you own
   the hard part.** Ownership arbitration is the bucket's compare-and-swap;
   durability is object storage's ~11 nines. Replication used to be delegated to
   Litestream, but celld is the *sole writer* of every cell, so it now owns the
   LTX write path in-process (`celld-ltx`) — validated byte-for-byte against
   Litestream as the reference rather than merely rewritten. That is the
   exception the principle allows: re-implement when owning the writer makes the
   hard part tractable (see [[designs/rpo-zero]]); otherwise reach for the bucket
   before a new protocol.

   **But do not read a large subsystem as a badly factored one.** Alarm
   discovery is ~11 mechanisms and was long treated here as evidence of
   the opposite failure. It was tested by building the strongest rival —
   a per-node replicated index, leaning on litestream exactly as this
   principle recommends — and the rival landed at *ten*
   ([[designs/wake-index-per-node-p0f]]). Discovery is a **coordination**
   problem wearing a storage problem's clothes: who is responsible for
   waking this cell, and how does that responsibility move when a node
   dies. No storage primitive answers that. ⇒ before concluding a
   subsystem is large because it is wrong, build the smallest honest
   rival and count; if it lands in the same place, that count is the
   problem's floor and the right move is to stop.
5. **The stateless tier is not our problem.** No independent static-hosting
   product, no Host-header tenancy, no Workers clone. A script deployment may
   include immutable files from Wrangler's `assets.directory`; those files
   share the script's version, fleet bucket, and URL and have no independent
   hosting lifecycle ([[designs/static-assets]], 2026-07-27). Client SDK from
   any existing app remains the general ingress story. Alarms stay in the
   runtime; workflows are a userland library on alarms.
6. **Tiny runtime surface in-cell; rich SDK out-of-cell.** In-cell API: V8 +
   SQLite + fetch + timers/alarms (+ WS). No npm-compat promises in-cell. Agent
   "computers" (fs/bash/tools) are userland JS over SQLite
   ([[agent-tooling-signals]]).
7. **Idle must cost ~zero — but idle is not where the money is.** The idle
   invariant: zero bucket operations per cell (MEASURED, p0/RESULTS.md,
   re-confirmed p0/REMEASURE-2026-07-24), plus O(1) per fleet per wake tick
   while hibernated alarms are pending ([[alarms]]); no cost term scales with
   cells × time. Alarm-bearing cells hibernate with durable wake entries —
   alarm wake is always part of the runtime — instead of pinning resident.
   Hibernation frees the isolate/thread, but Litestream and local database
   state remain real per-cell costs. Density requires isolates, not
   process-per-cell, and is still the moat vs VM/container-per-agent
   ([[fly-sprites]], E2B). The release lab has measured 10,000 resident cells
   across ten 8-GB nodes; the per-node ceiling still depends on application
   heap, replication peaks, and required failure reserve.
   It is NOT the moat vs DO, whose idle is also ~free (10k idle cells ≈
   $1/mo). Our cost advantage is **residency** — DO bills 128 MB × wall-clock
   including time merely blocked on an LLM response, ~9× at conservative
   assumptions ([[do-cost-crossover]]). Idle-cheapness is table stakes;
   resident-cheapness is the wedge.
8. **Single tenant: isolates for density, not security** (ry, 2026-07-22:
   "this is clearly a single tenant thing"). The operator and the tenant are
   the same party — cells run the operator's own code against the operator's
   own bucket. This deletes tenant-process/cgroup/seccomp, per-tenant quotas,
   spend caps and egress-scoped `fetch`, and **retires "V8 isolate is not a
   hard boundary" from the risk register** ([[product-shape]]). Isolate escape
   degrades to "your own code reaches your own data." Keep the bucket layout
   tenant-prefixed regardless: the multi-tenant door stays closed but
   unlocked, because re-adding isolation later is far cheaper than re-adding
   a layout.
   History: reversed 2026-07-22 from "Tenant = OS process + cgroup first"
   ([[isolate-multitenancy]]).
9. **BYO-bucket portability is the product spine.** Any operator — a
   self-hoster, a hosting partner, anyone — runs the same binary against the
   customer's bucket; leaving an operator = `docker run` elsewhere. The
   structural answer to DO's lock-in. If any deployment mode ever needs state
   another mode lacks, the promise is broken. Hosted advisory presence may use
   a different backend, but it cannot become a lease authority or change the
   durable cell format ([[hosted-coordination]]). There is no "our hosted vs
   self-hosted" split — we do not sell compute (#11, 2026-07-16).
10. **Legible failure over promised perfection.** Inspectable LTX in your
   bucket + reproducible evidence from the private deterministic simulation
   corpus beats a status page.
11. **Scope is a permanent commitment.** Litestream stayed lovable by saying no
    for years. Out of scope permanently: stateless compute, an independent
    static-hosting/CDN product, autoscaling, service mesh. Deploy tooling is in
    scope (removed from the permanent-no list 2026-07-22): shipping code to
    cells is unavoidably ours, because a cell is code + state and nobody else
    can roll it. Co-deployed immutable assets are part of that bundle, not a
    new storage product ([[designs/static-assets]], 2026-07-27). The surface
    stays thin: Wrangler compatibility via `CF_API_BASE_URL`, bundles written
    to the customer's bucket, canary-by-population ([[deployments]]). We do
    not build a build system, an image pipeline, or CI. Running a Worker
    _script_ is in scope (a DO class is an export of one — unavoidable), but
    the Workers _platform_ is not, and workerd already solves self-hosted
    Workers anyway ([[runtime-choice]]).
12. **We do not sell compute — but holding STATE is fine** (ry + cofounder,
    2026-07-16, from Deploy experience: stolen cards, card testing,
    chargebacks, permanent fraud team). No self-serve compute tier, ever;
    managed state plane (CMCP: bucket + console) is acceptable — private
    SQLite state has no fraud resale value. Not S3-resale: the product is
    cell-native semantics (conformant CAS coordination, PITR/fork,
    server-side compaction, attested restore drills, hot tiering);
    credential-vending, never a data-path proxy. Revenue = OSS artifact +
    CMCP + console + invoiced enterprise support + hosting partners who take
    the compute/fraud fight. Abuse controls ship as OPERATOR equipment, not
    as our moat. Under #7 this is not a policy choice but a _consequence_ —
    single-tenancy means hosting cells would BE multi-tenancy, so
    control-plane-only is forced. The control plane's contents, in order of
    defensibility: **deployment orchestration** ([[deployments]]), fleet
    console, bucket-side maintenance, support. ry's own "control-plane only
    is too thin" (2026-07-16) remains formally unanswered; Litestream is the
    cautionary precedent.
    History: a "hosted waker" once sat first on the defensibility list, with
    a "natural billing meter" claim attached; both are dead. The waker
    shipped 2026-07-25 as a per-fleet ADVISORY role inside the MIT engine
    ([[alarms]]) — a bucket LIST any node can run; not a hosted component,
    not always-on for us, not a meter.

13. **Concurrency is owned, never detached** (2026-07-23, from the async-op
    layer + the asupersync read). Every spawned future belongs to a scope that
    outlives it and aborts it on close — no fire-and-forget, no obligation
    tracked by a side-channel counter that can desync from the tasks it counts.
    The async-op region is the pattern (`run_loop` owns a `JoinSet`; drop aborts
    survivors) and **every future subsystem follows it**: streaming bodies,
    WebSocket pumps, `waitUntil`. This is #3 applied to _time_ instead of
    ownership — a leaked task is a leaked mechanism, and it fails the same
    invisible way v1 did ([[v1-failure-modes]] class 6, `poll_fn` hangs). The
    corollary for what a local scope _cannot_ own — a committed cross-node
    effect — is idempotency made explicit, never a silently-dropped retry
    ([[async-op-hazards]], [[async-op-layer]]).

14. **Exceptional semantics pay exceptional costs.** Cancellation and
    streaming may require IDs, controllers, registries, bounded channels,
    wrappers, and owned tasks; buffered and unsignaled operations do not.
    Changes must keep those costs on the path that asks for them, preserve the
    direct buffered path, and state what changed on the ordinary path. A red
    behavioral regression comes first; performance-sensitive changes also get
    an allocation, scheduling, or stress check appropriate to the risk. This
    is how compatibility work remains additive instead of quietly taxing every
    request ([[async-op-layer]], [[workerd-tests]]).

15. **Public engine, private falsification corpus.** The engine lives at
    `celld/` inside this monorepo and is the independently buildable
    open-source (MIT) runtime; release snapshots are exported to the public
    `denoland/celld` repository (export design in
    `raw/cells-monorepo-design.md`). Workerd-derived conformance tests, the
    deterministic simulator, internal research, raw sources, and authored
    project writing stay in `celld.dev`. The public engine may provide
    narrow, empty-by-default test injection points, but it must not depend on
    private source files to build or run. The boundary protects project
    knowledge without turning private tests into hidden production behavior.

## Open tensions

- Lease-renewal economics at 10k+ active cells: RESOLVED structurally by
  per-node bucket leases + write-once ownership, but REOPENED economically for
  a no-card tier — the current 10-second TTL costs about $2.92 per
  continuously running R2 node-month. Authoritative DO liveness is rejected.
  The lazy-lease decision corpus is integrated into the p0f simulator;
  runtime measurement of
  lazy acquisition/release and short free-tier ownership linger remains open
  ([[object-storage-cas]], [[hosted-coordination]]).
- Runtime choice: RESOLVED 2026-07-24 — embed raw `rusty_v8` and own the event
  loop and compatibility surface. `deno_core` and workerd remain reference
  implementations, not runtime dependencies ([[runtime-choice]]).
- GTM: RESOLVED 2026-07-16 — standalone OSS decoupled from Deno Deploy; no
  self-serve hosted (principle #11); enterprise support + partner-operated
  hosting as revenue optionality.
- **`agents` package compatibility: thin adapter or reimplementation?
  UNRESOLVED and now blocking two promises** — [[do-migration]] ("bring your
  existing DOs") and [[deployments]] (wrangler compatibility) are both only
  as good as what runs afterwards. Highest-value open research item as of
  2026-07-22.
- **`stash()` durability: RESOLVED for the write path.** The synchronous-
  durability output gate shipped and is default-on, so an acknowledged write
  already pays the bucket round-trip and is durable (RPO=0); a `stash()` would
  ride the same gate. DST asserts no early ack ([[designs/rpo-zero]]).
- **Rebalancing: OPEN** — sticky ownership means a new node absorbs no
  existing load, so "add a node" is a false promise until load-publication +
  LRU shedding exist ([[adding-nodes]]).
- Resident isolate density: MEASURED 2026-07-24 — ~3.32 MB marginal per
  resident cell, ~6k cells per 8 GB box, memory-bound
  (p0/REMEASURE-2026-07-24). ry's 30 MB/cell worst case did not materialize;
  cost ratios now rest on the measured basis ([[do-cost-crossover]]).
