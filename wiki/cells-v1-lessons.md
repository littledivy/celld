# Cells v1: what it was, why it stopped

**Summary.** Cells v1 (2025, this repo) was a self-hosted Durable Objects: Deno
subprocess + private SQLite per cell, Litestream to S3,
exactly-one-active-instance across a cluster. ~9.5k lines of Rust. It stopped
for two reasons: (1) the distributed-systems layer (membership, routing,
migration/leader-election) was too hard to build AND too hard to test —
failure-mode combinatorics under unreliable networks; (2) no clear GTM — OSS
tool vs multi-tenant product vs Deploy feature was never decided. Diagnosis: v1
was two projects, and the cluster was the one that didn't need to exist.

## Facts (from this repo)

- Guarantee: per-ID single active instance cluster-wide; SQLite per cell
  replicated async to S3 (~seconds); cold start ~100ms small cells; DB best
  under ~500MB for activation speed; in-flight requests lost on crash; workflows
  resume from last step. [README]
- Architecture: Pingora proxy router; tenant from Host header; static file
  serving per tenant; `/cell/{id}` routed via consistent hashing (PeerManager);
  S3 used for durable state, distributed locking, AND cluster service discovery
  (node registration). [docs/ARCHITECTURE]
- Modules tell the story (src/, wc -l ≈ 9,466 total): router.rs (1,259),
  sqlite_replica.rs (720, per-cell `litestream replicate` subprocess + per-cell
  YAML config + shutdown backups), cluster_membership.rs, heartbeat_service.rs,
  peer_manager.rs, consistent_hash.rs, distributed_lock.rs, alarm_scheduler.rs,
  alarm_processor.rs, process_reaper.rs, cell_manager.rs.
- Late bug archaeology: "fix: prevent deadlock in recursive alarm processing
  (#106)", "fix: clean up SQLite auxiliary files during restore (#109)" —
  concurrency/lifecycle bugs in coordination code.
- Cell = Deno _subprocess_ (not shared-process isolate) + litestream subprocess
  ⇒ density capped at O(hundreds)/node.
- Hand-rolled minimal runtime surface was a deliberate security choice (small
  API surface per cell).
- Also built: workflow API (durable steps, retries), system cell (alarm
  scheduler), SDK (jsr:@ry/cells), Docker image.

## Lessons (inference)

1. **The cluster was scope creep.** Membership + gossip + consistent hashing
   existed to optimize routing; correctness always came from the S3 lock. A
   design where nodes coordinate ONLY through the bucket deletes
   membership/heartbeat/peer/hash modules entirely ([[design-principles]]).
2. **Tenancy-by-Host-header + static serving was rebuilding Deno Deploy inside
   Cells.** The stateless tier already exists everywhere; the client SDK is the
   "Workers replacement."
3. **Per-cell subprocesses (Deno + litestream) are an economics ceiling.** Agent
   workloads need 10k+ mostly-idle cells/node ([[agent-tooling-signals]]);
   litestream 0.5 wildcard replication removes half of this ([[litestream-05]]);
   isolates the other half ([[isolate-multitenancy]]).
4. **Untestable ⇒ untrustable ⇒ unshippable.** The killer wasn't writing the
   migration logic, it was gaining confidence in it. Design for deterministic
   simulation from day one ([[deterministic-sim-testing]]); shrink the sim
   surface by shrinking the coordination surface.
5. **GTM is a design input, not a launch detail.** v1 sat between "too
   infrastructural to be a library" and "too unfinished to be a product."

## Sources

- README.md, docs/ARCHITECTURE.md, src/ in this repo (read 2026-07-16); git log.


