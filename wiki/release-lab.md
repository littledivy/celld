# Release lab: the hill-climb loop

The multi-node release lab is the project's empirical hill-climb mechanism,
not a one-time demo. Its job is to make a runtime or operating-policy change
cheap to falsify under realistic load, preserve the evidence, and promote only
surviving candidates into the expensive release gate.

The executable harness lives in `tests/release-lab/`. This page records how to
use and improve the loop; the harness README remains the command reference.

## Two lanes

**Fast candidate lane.** Build an exact committed `celld/` tree locally with
the public Dockerfile, reuse BuildKit caches, and load the ungated
`linux/amd64` image onto the five exe.dev nodes. This lane exists to answer one
focused question quickly. It is never release evidence.

**Release lane.** After the focused candidate is green, run the complete
private gate. A public release tag builds native amd64 and arm64 images and
publishes the multi-architecture result to `ghcr.io/denoland/celld`. Release
fleet nodes pull the immutable public-commit tag or digest; version and
`latest` tags are conveniences.

Do not spend the complete release gate to discover a five-minute lab bug.
Conversely, do not turn a green fast-lane result into a release claim.

## One hill-climb iteration

1. State one falsifiable change and its expected effect. Change one runtime or
   operating-policy variable at a time.
2. Commit the candidate. Every build names an exact Git commit; a dirty
   worktree is never a candidate.
3. Preregister the workload, duration, timeout, error bound, resource bound,
   and expected ownership transition before running it.
4. Build with `tests/release-lab/fast-candidate.sh --build-only` while provider
   setup is still in flight, then rerun without the flag to upload. Reuse the
   exact image and archive when they already exist.
5. Preserve rather than delete prior node state. Use a fresh workload
   namespace for an independent repetition.
6. Reproduce the smallest known-red transition first. For the current
   scale-out gate this is four loaded nodes at the measured operating
   watermark, then a fifth empty node, followed by the 400-cell sweep.
7. Capture driver JSONL, fleet diagnostics, service restart counts, journals,
   installed image identity, resource samples, ownership distribution, and
   egress-deny counters. Capture failures before recovery changes the state.
8. If red, write the failure signature and cause here or in `wiki/log.md`,
   make one correction, and repeat the same experiment. Do not loosen a bound
   after seeing the result without recording the falsification.
9. If green, run a fresh independent repetition, then the full private gate,
   then reinstall the exact gated runtime before collecting release evidence.

## When to stop optimizing one hill

Connection latency remains an active hill while a captured phase is both
substantial at p50 or p99 and avoidably serialized, and the correction
preserves the ownership protocol's simplicity. A lab outlier without
phase-level evidence is a reason to improve measurement before changing the
runtime. Every causal invariant the lab discovers should be preserved by the
cheapest deterministic test that can express it—not necessarily a unit test.

Move on to the next fleet-size or workload step when the remaining time is a
measured network or object-store floor, the tail is sparse and does not
localize to a repeatable phase, or the proposed correction adds
disproportionate state or protocol complexity. Record the residual, keep its
regression coverage, and expand the lab. The purpose of the hill climb is
release confidence across successively more realistic conditions, not a local
minimum on a single latency chart.

Each collected snapshot includes `phase-timings.json`. It summarizes the
canonical `cell_route_timing` event (latch, ownership and node lookup,
capacity lookup, lease permit, conditional ownership acquisition, replica
discovery, restore, and registry insertion), the asynchronous
`cell_isolate_startup_timing` event, the stateless Worker queue and execution
phases in `worker_fetch_timing`, and the
`websocket_route_timing` event (route resolution and local dispatch or peer
proxy), plus the outer `websocket_connection_timing` event (body read and
Worker dispatch), at p50, p95, p99, max, and mean. The outer event ends when
celld has prepared the HTTP 101; the remote tunnel connects afterward and is
not mislabeled as handshake time.

## Cache and distribution boundaries

The public `celld/Dockerfile` deliberately gives independent cache identities
to:

- Cargo registry and Git downloads;
- the Rust target directory, keyed by target architecture;
- Litestream's pinned Git source;
- Go modules and Go build output; and
- the pinned esbuild stage.

A source edit should rebuild the `celld` crate, not V8, the AWS graph,
Litestream, or esbuild. Local BuildKit owns these caches; do not create another
large host or remote `target/` tree. Exact-commit images and their compressed
archives are also reused. Uploads are parallel and skip nodes that already
hold the matching image revision.

For a gated release, GHCR is the distribution cache. Native x86-64 and ARM64
runners reuse architecture-specific registry-backed BuildKit caches; nodes
pull only missing image layers. Before a release is announced, the version tags
may be repointed while v0.0.1 is being defined. After announcement, treat the
Git tag and human-readable container tags as immutable; digest pins are always
immutable. The lab's `pull-image` command accepts only a GHCR manifest digest,
validates the public revision and Cargo version on every node, and records the
extracted component hashes.

## Current measured loop

The first local arm64-to-linux/amd64 cold build on 2026-07-30 compiled celld in
4 minutes 7 seconds. The resulting image archive was 256 MiB before and 86 MiB
after zstd compression. Warm source-only rebuilds now compile in 23–27 seconds;
build, pack, stop, parallel transfer, and load complete in 56–62 seconds. The
runtime image installs CA certificates before the commit-dependent label, so
changing only the candidate commit no longer invalidates that layer.

The superseded remote builder had accumulated a 13 GB Cargo target tree:
8.7 GB debug and 3.9 GB release. The rebuildable debug cache was removed.
That incident is why cache ownership and bounded disk use are part of this
playbook rather than an implementation detail.

The same failure mode later appeared on the fleet itself. Eight 545 MB
candidate images plus their extracted runtime triples filled each 10 GB root
disk before candidate `80b314a` could install. Removing only superseded,
rebuildable candidates recovered 3.2–3.7 GB per node (100% down to 61–67%).
`upload-image` now performs that bounded cleanup before transfer, retaining the
installed rollback point and incoming candidate, and requires at least 1 GiB
free. It never prunes collected results or preserved cell state.

The 2026-07-30 pressure runs proved why the loop matters:

- A 400-cell sweep starved a 10-second node lease because synchronous
  Litestream restore work blocked the only Tokio runtime thread. Moving restore
  work off that thread stopped the self-fencing/restart collapse.
- A pressured ingress then told the client to retry instead of forwarding to a
  healthy spare. Server-side capacity forwarding removed that client-visible
  admission failure.
- A client timeout could cancel the request-owned activation future after its
  blocking restore had already begun. Activation now finishes in an independent
  lifecycle task while retaining the per-cell serialization guard.
- Serial pressure shedding imposed a 1.5-second replication-settle wait per
  cell: at least 37.5 seconds for a 25-cell shed. Unbounded parallel shedding
  made the opposite mistake and caused a 100-cell restore burst (56/400
  timeouts). A four-cell-per-node bound reduced but did not eliminate active
  migration timeouts (19/400).
- The successful path is admission before migration. Candidate
  `aa075cc1ff627bf845022ab0f87dc76de57fd816` routed new unowned cells to a
  lower-load peer with a signed, single-hop admission marker. Its fresh
  300-to-400 expansion completed 100/100 activations and 1,200/1,200
  post-expansion requests with no restart or request error. The fleet converged
  to 76–81 residents per node.
- The first realistic 100-room/200-client chat run found a second queueing
  boundary: per-isolate round-robin queues stranded cross-node WebSocket opens
  behind slow peer requests. Candidate `ac58af6` replaced them with one shared
  oldest-first queue. A fresh 100-room connection probe then opened all 200
  sockets with no error. Under the complete write/churn/alarm trace, every
  connection also opened and all 100 durable ledgers verified; the apparent
  residual failures were sends scheduled while their handshake was still in
  progress and an intentional churn-close superseding one pending open.
  Candidate `c9dcf36` made the driver wait for the existing bounded handshake,
  classify intentional supersession, and report attach latency. The identical
  full trace then passed with 2,562 transported message IDs, 2,563 durable IDs
  including the alarm, no errors, and connect p50/p95/p99/max of
  158/3,083/3,793/4,496 ms on the shared DERP-relayed fleet.
- The first 400-room/800-client step appeared to hit a replication wall: four
  kernels killed Litestream near 1.48–1.50 GiB RSS, after which celld correctly
  self-fenced and the socket/verification errors cascaded. That was not an
  80-room/node capacity result. The lab had pinned every restart to the same
  `/var/lib/celld` watch, so Litestream registered SQLite files from every
  earlier experiment while celld's live inventory correctly began at zero.
  The harness now follows the production lifecycle: a fresh random node
  session and fresh persistent watch directory per process, with dead
  directories retained outside the active watch for local crash recovery.
  Readiness enumerates current leases, and snapshots record celld RSS,
  Litestream RSS, whole-container memory/processes, and local SQLite file
  count separately.
- Fresh session IDs then exposed that automatic fleet diagnostics treated
  every expired session object as a permanent failure. Lease objects are
  intentionally retained, so one restart made unfiltered discovery red
  forever. Automatic enumeration now reports and skips expired sessions while
  continuing to fail malformed or unhealthy live peers. An explicit
  `--peer <expired-session>` still fails, preserving the targeted diagnostic.
- The corrected `b921fa081d92d74e949ae635a7c641d98bed6f0a` candidate then
  passed 400 rooms and 800 clients under the same two-minute shape: 7,846
  transported client IDs, 7,850 durable messages including alarms, 947
  opens/reconnects, all 400 ledgers independently verified, zero errors, and
  no process restart or OOM. Connection p50/p95/p99/max was
  469/3,846/6,006/7,472 ms. The fleet settled at 76/76/76/78/94 resident rooms.
  A post-run sample put celld at 377–442 MiB RSS and Litestream at
  220–818 MiB RSS; whole-container memory was 552 MiB–1.11 GiB. The wide
  Litestream transient remained below the 2 GiB guest limit. Roughly three
  minutes later it settled to 78–90 MiB and whole-container memory to
  413–497 MiB while all 400 rooms stayed resident.
- That green snapshot revealed one more evidence bug: its top-level candidate
  came from an older preregistration even though installed paths and hashes
  named `b921fa0`. Collection now derives the candidate from the installed
  image selector, copies its artifact inventory and exact workload
  manifest/results, hashes them, and separates active-watch SQLite files from
  retained crash history.
- The next 500-room/1,000-client boundary was red with no OOM or restart.
  Under the same per-room message rate, 126 opens crossed the ten-second
  deadline; connect p50/p95/p99/max was 1,330/9,023/9,798/9,883 ms and
  verification timed out after 125 rooms. The first open timeout occurred at
  41 seconds, before pressure shedding. Late in the run all five nodes reached
  the configured 100-cell high watermark, found no peer below it, and
  independently shed 27–30 cells toward the 75-cell low watermark. The fleet
  finished with 371 resident rooms and 142 cumulative sheds. This separates
  two variables for the next identical runs: stateless attach throughput at
  two workers/node, then 20% capacity headroom instead of placing the target
  exactly at the high watermark. Runtime policy is now embedded in each
  evidence manifest rather than inferred from mutable lab state.
- Raising only the stateless pool from two to eight workers cut failures from
  126 timeouts to 61 explicit capacity responses, but made the 100-cell
  watermark arrive sooner. Holding eight workers and adding 25% headroom
  removed pressure and shedding; 500/500 ledgers verified, but four opens
  through one ingress still crossed ten seconds while their owners completed
  activation 11–32 seconds later. This showed that cancellation safety was
  working and isolated the remaining bottleneck to ingress isolates occupied
  by remote cold activation.
- Sixteen stateless workers with the same 125/100 headroom then passed twice
  from fresh node sessions. The first trace transported 7,838 client IDs,
  durably verified 7,843 messages, opened/reopened 1,170 connections, verified
  all 500 ledgers, and reported zero errors; attach p50/p95/p99/max was
  371/671/2,509/7,649 ms. The independent trace transported 7,877 client IDs,
  durably verified 7,882 messages, opened/reopened 1,210 connections, verified
  every ledger, and again reported zero errors; attach p50/p95/p99/max was
  328/543/2,420/3,012 ms. Both runs kept all five services on their original
  process with no pressure shedding or OOM during the experiment. The repeat
  converged to 99/100/100/100/101 resident cells and its checksum is
  `200edea3fa31f7bd`. Its bound snapshot is
  `20260730T085224Z-chat-500x2-workers16-repeat-green-scoped`; service and
  kernel journals are scoped from the trace's recorded start so historical
  host incidents cannot be mistaken for failures in the measured run.
- The stateless pool is therefore I/O concurrency rather than a CPU-sized
  execution pool: an isolate remains occupied while a remote owner restores a
  cold cell. v0.0.1 defaults it to 16. The environment override remains for
  unusually small or large hosts, and future work should make remote
  activation non-occupying rather than indefinitely increasing the pool.
- The first 750-room/1,500-client step opened connections successfully
  (p50/p95/p99/max 349/2,338/3,032/5,298 ms) but then reproduced a real density
  boundary. Litestream reached roughly 1.13–1.16 GiB RSS and was OOM-killed on
  four nodes during the captured workload window; the fifth followed while
  evidence was being collected. celld self-fenced and systemd restarted it,
  correctly turning the replication loss into a visible socket cascade rather
  than serving outside the durability window. The red trace checksum is
  `2a2aafb037aa80a4` and its bound snapshot is
  `20260730T090056Z-chat-750x2-56baf78-red`.
- Litestream sends each small LTX object through the AWS uploader's 5 MiB
  buffering path, with an uploader per watched database. A synchronized
  database population can therefore create far more temporary Go heap than
  the LTX payloads imply. Replaying the identical 750-room shape with a
  Litestream-only `GOMEMLIMIT=512MiB` passed: 11,922 transported IDs, 11,929
  durable messages, 1,799 opens/reconnects, all 750 ledgers, and zero errors.
  Attach p50/p95/p99/max was 360/1,353/3,375/6,285 ms; residency converged to
  145/145/146/152/162 without pressure or shedding. No process restarted or
  OOMed. Post-run Litestream RSS was 197–568 MiB and whole-container memory
  859 MiB–1.26 GiB. Candidate `56baf78` now applies that child-process default
  while preserving an operator-provided `GOMEMLIMIT`. The trace checksum is
  `27d1cd2f1254f8d6`; bound snapshot:
  `20260730T090938Z-chat-750x2-gomem512-green`.
- Exact candidate `24bd3dd` then proved the built-in memory default: the
  service environment omitted `GOMEMLIMIT`, each Litestream child received
  `512MiB`, no process OOMed or restarted, and all 750 ledgers verified.
  Two initial opens through the busiest ingress still crossed ten seconds,
  however. Raising the stateless pool from 16 to 32 reduced that to one miss
  but did not remove it; successful attach max reached 9,978 ms. Because the
  current exe.dev account shares only two vCPUs across all five guests, adding
  another 40–50 MiB/node of idle isolate memory is not a justified default
  change. Keep 16, preserve these near-green runs, and evaluate the fixed
  ten-second cold-activation SLO on dedicated machines.

The earlier 300-to-400 focused green was not release evidence and exposed
bursty placement: the fifth node admitted the expansion, reached its high
watermark, and shed 25 cells before convergence. The later 500-room runs show
that capacity headroom avoids the burst, but deterministic multi-node
placement or activation reservations are still preferable before the 10,000
cell experiment. exe.dev's shared, DERP-relayed fleet also remains a latency
probe rather than a website-cost denominator.

The density driver now fails on any individual hold sweep above the error
bound, retains a bounded sanitized body for non-2xx responses, and reports the
real container PID's memory, threads, and descriptors. Fleet snapshots also
separate the Litestream child and whole container so a sidecar boundary cannot
hide behind the main PID. A Dockerized celld at 50 resident cells used about
221 MB RSS per node; at 75 cells it used about 374 MB in the earlier candidate.
These are lab observations, not yet the website cost denominator.

## Optimization backlog

- Measure cold and warm build, pack, transfer/pull, configure, readiness, and
  experiment durations separately on every substantial harness change.
- Use the implemented GHCR digest pull instead of archive upload once a
  candidate has passed the private gate and its public source snapshot exists.
- Replace lowest-load burst placement with deterministic, capacity-aware
  placement and enforce the high watermark across in-flight activations.
- Add a verifier that reads every seeded value and confirms fencing epochs
  advance, rather than treating HTTP success alone as correctness.
- Emit one machine-readable run manifest joining Git commit, image digest,
  workload parameters, preregistration, fleet inventory, and evidence paths.
- Add local BuildKit disk accounting and conservative cache pruning; remote
  candidate retention is now bounded.
- Keep the focused reproduction below five minutes once caches are warm.
- Repeat the clean 300-to-400 transition from empty local state before
  promotion.
- Move the final 10,000-cell chatroom/cost proof to independent fixed-price
  machines. The current exe.dev account pools two vCPUs and 8 GB across all
  five guests and cannot validate either 10,000 resident cells or the website's
  per-machine cost model.
- The harness now supports that run directly on the operator's native Vultr
  account: `LAB_PROVIDER=vultr`, ten loaded `vc2-4c-8gb` nodes plus an
  eleventh failure-test spare, provider inventory captured with every
  snapshot, and guarded tag-scoped destruction. The paid staircase grows
  explicitly through 1→2→4→6→8→10 nodes; node 11 exists only for the
  failure/takeover phase. `provider-check` reads the current SKU price from the
  Vultr API and validates the region, live availability, OS, SSH key, and
  complete instance inventory before provisioning. It records the current
  requested-step exposure, the ten-loaded-node hourly/monthly website
  denominator, and the eleven-node maximum separately in
  `provider-quote.json`.
- A stopped Vultr instance remains billable, so an explicitly finished lab is
  destroyed rather than powered off. A brief operator absence or pending
  authorization is not a finished lab: at about $0.33/hour for six workload
  nodes, preserving a warm fleet for six hours is cheaper than repeatedly
  paying its cold-start time. Every paid instance has an exact four-tag,
  six-hour lease. A
  dedicated 1-vCPU/1-GB Vultr reaper sits outside the workload and cost-model
  denominator, uses a separate seven-day token stored root-only, and checks
  every five minutes; the operator token never leaves the operator machine. It
  deletes only expired instances whose ownership, run-prefix, reaper, and
  expiry tags all agree with the instance label. Its own lease is seven hours,
  and deletion ordering keeps it alive until expired workload VMs are gone,
  then revokes the token after scheduling its own deletion. Normal cleanup
  still uses the stricter interactive, explicitly requested
  `destroy --confirm PREFIX` path and deletes the reaper last. Provisioning
  fails closed until the remote dry run succeeds and the reaper is explicitly
  armed locally. The remaining manual prerequisite is temporary object
  credentials for the fresh R2 bucket.
- The original engineering bucket is not a valid clean cost denominator. A
  read-only inventory found 251,037 retained objects totaling 188,323,016
  bytes from the hill-climb runs. `storage-check --require-empty` now verifies
  that credentials match the configured account and bucket, performs a
  one-key existence/emptiness probe, records credential timing and the
  non-secret storage target, and refuses paid provisioning against historical
  state. The collector binds that preflight into every later snapshot.
  Credential loading explicitly exports the scoped temporary session, so an
  ambient AWS profile or key cannot silently select different authority. The
  stored bucket-scoped Cloudflare token cannot create a new bucket through the
  REST API. The authenticated Wrangler session created
  `celld-v0-0-1-release-proof-20260730` with Standard storage and the ignored
  final-run config now points to it. A bucket-scoped Object Read & Write token
  for that bucket is still required before provisioning.
- The driver side is also bounded before the paid run. `run-chat.ts` generates
  one trace, starts eight local Deno shards at a shared future timestamp,
  treats more than one second of start skew as an error, assigns one durable
  verifier, and produces both per-shard raw files and one joined evidence
  stream. Every controller invocation also chooses a unique recorded room
  prefix, separating durable namespaces from the fixed seed that holds the
  stimulus distribution constant. The 10,000-room shape is 20,000 WebSockets
  and 0.25 messages per room-second for five minutes, with the existing churn,
  idempotency, idle, slow-reader, and alarm stimulus. The staircase is
  1,000→2,500→5,000→7,500→10,000 fresh rooms at fixed per-room rate and
  1,250/1,000 high/low watermarks. Each room now allocates, initializes, and
  retains the preregistered 100 KiB application heap for its full resident
  lifetime. The trace records 102,400 bytes, the room verification endpoint
  reports it, and the independent verifier rejects any mismatch.
- The controller's real positive-path check used two synchronized shards
  against all five standalone exe.dev nodes. It opened 40 WebSockets for 20
  uniquely prefixed rooms, transported 44 client message IDs, verified 45
  durable messages including the alarm across every ledger, and reported zero
  error. Global attach p50/p95/p99/max was 662/942/1,111/1,111 ms; shard-start
  and event-scheduling maxima were both 4 ms. The trace checksum is
  `972842810b104840`; bound snapshot:
  `20260730T094428Z-controller-sharded-green`. This validates the driver and
  evidence path, not the shared fleet's density.
- The complete known-green boundary then passed through the same controller:
  four synchronized shards drove 500 fresh rooms, 1,000 clients, churn,
  reconnects, duplicates, idle cohorts, paused readers, and alarms for two
  minutes across all five standalone nodes. It opened/reopened 1,193 sockets,
  transported 11,936 client IDs, durably verified 11,941 messages across all
  500 ledgers, and reported zero error. Global attach p50/p95/p99/max was
  312/609/3,867/5,735 ms; maximum shard-start skew was 5 ms and maximum event
  lateness 11 ms. The trace checksum is `070e4216ce0ed021`; bound snapshot:
  `20260730T100715Z-controller-500x2-sharded-green`. This closes the
  four-loaded-plus-spare and realistic-driver rehearsal checkboxes. It does
  not replace the dedicated 10,000-room denominator.
- The first 1,000-room/2,000-client step found a dependency-level memory
  boundary rather than a celld capacity limit. With the tagged Litestream
  v0.5.15 commit, every small LTX object passed through its own AWS multipart
  uploader. Each database retained a 5 MiB part buffer, so all five 2 GiB
  nodes OOM-killed Litestream and celld correctly self-fenced. Reducing
  `GOMEMLIMIT` from 512 MiB to 256 MiB did not help because the per-uploader
  buffers remained live. The two bound red snapshots are
  `20260730T103037Z-chat-1000x2-gomem512-oom-red` and
  `20260730T103742Z-chat-1000x2-gomem256-oom-red`.
- Upstream Litestream PR 1328 fixes that exact allocation pattern by sending
  small seekable LTX files with one `PutObject`; its tests enforce less than
  0.1 MiB of allocation per small upload instead of 5.08 MiB. celld pins the
  clean, upstream-green commit `5a2624418478f358cf85ed7d4606eb55029194ec`
  while the PR is open. Repeating the same workload shape with the normal
  512 MiB child limit kept Litestream at 118–143 MiB during the synchronized
  load instead of 456–1,005 MiB and whole-container memory below 1.04 GiB.
  All four shards passed: 2,375 opens/reconnects, 20,046 transported IDs,
  20,056 durable messages, all 1,000 ledgers, and zero errors, OOMs, or
  restarts. Attach p50/p95/p99/max was 750/1,690/2,238/2,663 ms; checksum
  `19651dbbcb2367c1`; bound snapshot
  `20260730T104508Z-chat-1000x2-litestream-pr1328-green`. This clears the
  intermediate 1,000-room staircase step. The final cost claim still requires
  1,000 rooms on each representative 8 GiB node, not five pooled exe.dev
  guests.
- An exploratory 1,250-room/2,500-client step on those same five pooled
  2 GiB guests confirmed that the Litestream fix continues to hold. All
  1,250 ledgers verified, with 23,485 transported IDs and 23,497 durable
  messages; Litestream stayed at 151–160 MiB and each whole container at
  roughly 1.01–1.06 GiB, with no OOM or runtime restart. The workload was red
  because 13 initial WebSocket opens crossed the fixed ten-second deadline,
  causing 144 later sends to find no open socket. The misses clustered in
  seven rooms and primarily on two ingress guests. Every affected room
  resolved to the same owner: node 2 finished its activation tail 12 seconds
  after the other four nodes, and the failed requests had waited as long as
  21 seconds from their scheduled start by then. Successful attach
  p50/p95/p99/max was 707/1,680/2,387/9,792 ms; checksum
  `dc546662e0f36876`; bound snapshot
  `20260730T105354Z-chat-1250x2-connect-timeout-red`. This is evidence of a
  shared-exe.dev attach-throughput boundary, not a replication or durability
  failure and not the preregistered 2,500-room step. Do not tune the runtime
  default or relax the SLO from this pool; repeat on the representative
  dedicated fleet. Subsequent driver errors record client, room, ingress
  index, and ingress URL directly so another failure no longer requires a
  manual manifest join. The collector also verifies the terminal trace
  checksum and the controller's manifest SHA-256 before binding a result,
  preventing an unrelated trace and result stream from being packaged
  together. This exploratory run predates the explicit 100 KiB retained-heap
  fixture, so it proves the replication fix and pooled attach boundary but is
  not evidence for the final heap-inclusive capacity claim.
- On the two-node dedicated Vultr fleet, raising the stateless ingress pool to
  64 Worker isolates per node cleared the connection-throughput boundary and
  exposed periodic SQLite write locks instead. “Worker” in this measurement
  is one stateless JavaScript ingress isolate, not a process, VM, or cell.
  Structured workload errors localized 26 failures in one repetition and 24
  in the next to the message-insert phase. Suppressing a Linux Litestream
  journal flood did not remove them. Their narrow cohorts aligned with
  Litestream's default one-minute checkpoint timer across databases activated
  together.
- Candidate `c44b5b08812811dec916ae8f455f76ca1e65d2e8` disables the time-based
  checkpoint and retains the 1,000-page size checkpoint. The exact generated
  configuration is covered deterministically and was verified inside both
  live containers. Two independent fresh-state 2,000-room/4,000-client runs
  passed: all 2,000 ledgers and 93,155 durable messages verified in each,
  with zero workload errors or process failures. Connection p50/p95/p99/max
  was 537/1,302/3,432/4,544 ms and 561/1,673/2,664/4,612 ms. Checksums:
  `bbbbc1739613c70d`, `676f9db2e810aa99`; bound snapshots:
  `20260730T204703Z-worker64-checkpoint-policy-green`,
  `20260730T205509Z-worker64-checkpoint-policy-repeat-green`.
- The same candidate then passed at four nodes and 4,000 rooms, preserving the
  1,000-room-per-node density. It attached 8,000 clients, completed 9,504
  opens/reconnects, and verified 148,122 durable messages across every ledger
  with no workload or process failure. Connection p50/p95/p99/max was
  533/1,492/4,072/5,959 ms and event lateness p99/max was 4/36 ms. Checksum
  `6d366522aa9f9fe5`; snapshot
  `20260730T211818Z-four-node-4000-green`.
- At that boundary each node retained 998–1,001 cells, 4.88–5.07 GiB celld
  RSS, 398–441 MiB Litestream RSS, about 1,075 celld threads, and 1.6–1.9 GiB
  available host memory. Post-run container CPU remained 92–196% of one core
  (23–49% of the four-core guest) after clients disconnected. Record this as
  an idle-density cost, not a failed gate; changing the one-second replication
  cadence requires a separate RPO and hibernation-drain experiment.
- Six-node growth stopped before runtime configuration because n5/n6 never
  joined the overlay. Teardown deleted all six workload VMs and the reaper,
  revoked the reaper API key, removed its source allowlist entry, and confirmed
  an empty live Vultr inventory. `destroy` now performs that authoritative
  empty-inventory poll itself and refreshes both local caches before returning.
- The ten-node Vultr run reached 10,000 resident rooms and 20,000 active
  clients with exact ledger verification. A process `SIGKILL` and a one-VM
  provider halt both preserved all 10,000 ledgers. The VM test also proved
  that static ingress rotation is not health checking: dead endpoints consumed
  the complete client timeout even while surviving nodes recovered ownership.
- With n1 and n2 withdrawn from ingress and halted together, the eight
  survivors eventually recovered every ledger without an integrity error, but
  availability was unacceptable: 1,123 HTTP 500s, 27,966 failed recovery
  attempts, and recovery p50/p95/p99/max of
  66.2/128.0/212.0/345.4 seconds. All survivors shared a 1,250-cell high and
  1,000-cell low watermark. The same hysteretic `pressured` bit controlled
  shedding and advertised admission eligibility, so nodes below their high
  watermark remained invisible until reaching the low watermark. This made
  nominally available slots unusable and induced fleet-wide shedding cycles.
  Evidence:
  `fault-vm-n1-n2-20260731T0408Z` and
  `20260731T042040Z-two-node-halt-admission-degraded`.
- Eventual exact recovery no longer makes that result green. The fault probe
  has a 30-second p99 recovery budget and a fleet-wide final-recovery deadline.
  Runtime admission pressure is now separated from the longer-lived shedding
  state: a node can keep draining toward its low watermark while advertising
  capacity again as soon as it falls below the high trigger. A private
  deterministic regression preserves that distinction. Repeat the identical
  N-2 transition before advancing density.
- After the N-2 repeat, add two independent hills rather than folding them into
  one opaque workload: a deterministic recurring-alarm staircase across
  eviction and faults, and a mostly-idle hibernatable-WebSocket density
  staircase that finds both the actual connection ceiling and a
  headroom-adjusted operating point.
- The exact N-2 repeat on corrected runtime `0f58469` showed that the runtime
  fix was necessary but not sufficient at a 1,250/1,000 high/low policy.
  Early recovery improved to roughly 5–13 seconds, but the eight survivors
  eventually reached exactly 10,000 / 8 = 1,250 cells per node. With no hard
  capacity reserve, distributed skew again induced shedding and admission
  churn: 1,509 HTTP 500s, 34,131 failed recovery attempts, 2,409 rooms still
  unavailable at the shared deadline, and recovery p99 121.9 seconds. The new
  availability gate correctly exited red while ledger integrity remained
  exact. Evidence: `fault-vm-n1-n2-admission-fix-20260731T0445Z`.
- Holding the same runtime, workload, ingress withdrawal, and provider fault
  while changing only high/low to 1,563/1,250 passed. The eight survivors held
  all 10,000 cells at 1,237–1,262 residents each, advertised no pressure, and
  performed no shedding. Across 60,001 requests, 185 transient takeover
  failures recovered with 293 attempts; recovery p50/p95/p99/max was
  4.9/10.9/11.2/11.2 seconds. All 10,000 ledgers matched, none were
  unrecovered, and the 30-second p99 gate passed. Evidence:
  `fault-vm-n1-n2-headroom-20260731T0502Z`; post-rejoin snapshot:
  `20260731T051106Z-two-node-halt-headroom-green`.
- The release policy is therefore explicit: ordinary 1,000-cell/node density
  uses 1,250/1,000 admission headroom, but claiming N-2 at that workload
  requires high/low 1,563/1,250 or equivalent spare capacity. A hard ceiling
  is not an operating target.
- The next independent workload hills are recurring alarms, static assets, and
  WebSocket connection density. The asset hill must measure both steady-state
  throughput (small HTML, hashed JS/CSS, and a larger binary) and an A-to-B
  deploy under continuous reads. During a rolling cutover every body and its
  metadata must be exactly version A or B; 404s, truncation, or cross-version
  manifest/blob mixtures are correctness failures, not latency samples.
- The hibernated recurring-alarm canary passed at 100 rooms and two
  generations: 200/200 durable effects and ledger messages, with no early,
  duplicate, missing, or pending schedule. Lateness p50/p95/p99/max was
  7.1/35.4/41.4/42.0 seconds under the one-minute waker cadence. Evidence:
  `alarm-hibernate-100-20260731T0525Z`.
- The first 1,000-room/three-generation step was red. Its 60-second lead was
  shorter than the arming pass; six schedules were correctly rejected as
  already past due. That explains only 18 of 335 generations missing at the
  one-shot verification boundary. Observed lateness p99 was 216.8 seconds,
  and final status reads were valid wake stimuli that caused later catch-up.
  Journals eventually showed exactly 2,982 fires—the three generations for
  all 994 successfully armed rooms—with no pressure or self-fence. Ratchet
  per-room firing evidence and an arming-overlap failure, then isolate one
  generation from recurring re-arm before changing the runtime. Evidence:
  `alarm-hibernate-1000-20260731T0532Z`.
- The valid 1,000-room/single-generation isolation proved the bottleneck was
  the tier-2 wake scheduler itself. All 1,000 schedules armed before their
  due time and all cells hibernated, but the owner processed due restores
  serially. With each R2/Litestream restore taking about 3.4–3.8 seconds, only
  486/1,000 effects were visible at the final boundary; p50/p95/p99/max
  lateness was 70.1/155.3/174.2/178.3 seconds. The audit then activated the
  overdue cells and journals reached exactly 1,000 fires, proving backlog
  rather than durable loss. Evidence:
  `alarm-hibernate-1000-single-20260731T0540Z`.
- Runtime `c5546ef` wakes each owner's due heap with bounded concurrency 16,
  matching the already-concurrent request activation path. A private timing
  regression requires concurrent progress and enforces the bound; the batch
  completion event records candidates, outcomes, concurrency, and elapsed
  time. The exact live repeat passed 1,000/1,000 with no early, missing,
  duplicate, pending, arm, room, or ledger errors. Lateness
  p50/p95/p99/max fell to 8.6/15.7/19.2/21.7 seconds. The largest observed
  24-cell batch finished in 8.5 seconds instead of roughly 90 seconds
  serially. Evidence:
  `alarm-hibernate-1000-single-concurrent-c5546ef-20260731T0610Z`; fleet
  snapshot:
  `20260731T061341Z-alarm-hibernate-1000-single-concurrent-green-c5546ef`.
- The corrected 1,000-room/three-generation recurring comparison also passed:
  3,000/3,000 durable effects and matching ledger messages, with zero early,
  missing, duplicate, pending, arm, room, or message errors. Lateness
  p50/p95/p99/max was 10.1/42.7/55.7/61.2 seconds, inside the 90-second gate.
  Roughly three quarters of repeated firings required a hibernated-cell
  activation; the remainder fired while still resident. A longer-interval
  every-generation-hibernates control remains useful, but is not a reason to
  delay the independent static-asset hill. Evidence:
  `alarm-hibernate-1000-recurring3-concurrent-c5546ef-20260731T061558Z`.
- Native `celld deploy` now authors the versioned asset protocol directly from
  an asset-only or Worker-plus-assets Wrangler JSON/JSONC project. It hashes
  and uploads bodies before the index, manifest, and pointers; reuses only
  blobs whose size and SHA-256 metadata verify; includes the asset index in
  version identity; and refuses unsupported or unsafe filesystem behavior.
  The private receiver/runtime suite covers directives, bindings,
  worker-first routing, content types, write ordering, deduplication, metadata
  repair, asset-only deployments, and real runtime serving. Exact runtime
  candidate: `152e8fa`.
- The corrected ten-node A-to-B asset rollout was green. Across 120.3 seconds
  of native deployment plus rolling process restarts, the credentialless n11
  driver attempted 50,167 direct-node reads and received 49,963 responses
  whose complete body and metadata were exactly A or B. It accepted no 404,
  status, integrity, truncation, or cross-version mixture. All ten nodes were
  observed on both versions. The 204 transport interruptions (0.41%) comprised
  202 connections interrupted before response headers and two 1 MiB bodies
  interrupted after HTTP 200 while their directly addressed node was
  deliberately restarted. A health-checked ingress should withdraw that
  endpoint; direct static rotation cannot make a restarted process
  continuously available. Evidence:
  `static-assets-ab-b722cc4-20260731T0712Z`.
- One Deno load-generator process, not celld, capped the first steady small
  asset measurement around 1.3–1.5k requests/s. Four processes raised exact,
  error-free aggregate HTML/JS/CSS rates to about 5.1k/5.0k/4.5k requests/s
  while consuming roughly 2.5 driver cores; celld nodes remained around
  0.08–0.29 cores and 197–204 MiB. A new-connection isolation check measured
  n11-to-n1 Tailscale at 1 ms, n11-to-n1 HTTP p50 connect/TTFB/total at
  1.5/4.5/5.4 ms, and n1 loopback total at 1.6 ms. The 45–55 ms p50 under
  concurrency was therefore generator queueing, not base asset-serving
  latency. Do not claim a celld throughput ceiling until independent driver
  VMs or a more efficient native generator saturate the servers. Evidence:
  `static-assets-saturation-b-b722cc4-20260731T0718Z`.
- The first 20,000-socket density run opened every handshake but lost 5,277
  sockets with code 1006. An ingress could cache owner epoch N, the owner could
  restore at epoch N+1, and the ingress then overwrote the authoritative
  WebSocket target epoch with its stale route. Runtime `208405d` preserves the
  owner response epoch and refreshes ownership only for compatibility with an
  older peer that omits it. The exact repeat held 20,000/20,000 sockets with
  zero unsolicited close, protocol error, or checksum error. A private
  same-identity owner-restart test reproduces the stale-cache transition.
- The same run exposed an application maintenance-scheduler bottleneck. One
  five-second task coupled load sampling to serial alarm reconciliation,
  activation retry, wake, replica verification, and eviction work. At density,
  published load was 63–309 seconds old. Runtime `208405d` gives load/pressure
  sampling an independent five-second task with skipped missed ticks. Live
  samples remained at 1.4–8.8 seconds during subsequent cold restore storms;
  a private test blocks maintenance R2 LIST for 15 seconds and requires a
  fresh sample.
- Hibernatable sockets and resident cells are separate density axes. A host
  transport intentionally survives isolate hibernation; its next frame
  reactivates the cell. Therefore an idle-socket run with an eviction window
  shorter than its duration may keep every socket while resident count falls.
  The 300-second resident control reached exactly 10,000 resident cells and
  20,000 host sockets across ten nodes. The remote wrapper now synchronizes on
  the driver's actual start, captures `diagnose-hold.txt` and
  `fleet-hold.json`, and can fail independently on resident count, socket
  count, peer completeness, or stale load.
- That new fleet gate found another scale-only race on the old runtime: all
  20,000 clients passed while the hold snapshot had only 8,314 residents. The
  long eviction sweep had selected cells from an old idle snapshot, performed
  slow replica checks, then evicted cells touched by the new run after their
  request guards drained. Runtime `cb021d9` re-reads idle time after atomically
  excluding new work and aborts ordinary eviction when the cell was refreshed.
  The private regression advances the old binary from epoch 1 to 2 and keeps
  the fixed binary at epoch 1. Exact live evidence
  `ws-density-20000-resident-gate-2239f35-20260731T0858Z` is red at 8,314
  residents; `ws-density-20000-resident-eviction-green-cb021d9-20260731T0915Z`
  is green at 10,000 residents, 20,000 sockets, 33.9 GiB RSS, zero pressured
  nodes, and 7.35-second maximum load age. Its cold connection latency was
  4.17/12.04/16.06 seconds p50/p95/p99, still dominated by R2/Litestream
  restore. The next connection step should add low-rate chat frames, then
  raise clients per room while keeping resident and load-freshness gates.
- Keep migration soak and capacity hills on different buckets. The historical
  release-proof bucket contains at least 250,000 generated cell namespaces and
  596 pre-index process sessions; it is an upgrade/recovery fixture, not a
  controlled workload population. New density, alarm, and working-set runs use
  a fresh empty bucket and create every cell under the generation index. A
  migration run may continue independently, but it never gates a clean capacity
  step and must persist prefix progress before another from-zero legacy scan.
