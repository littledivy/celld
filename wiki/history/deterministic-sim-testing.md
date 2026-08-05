*Historical, 2026-07. Superseded by [dst](../designs/dst.md).*

# Deterministic simulation testing (DST)

**Summary.** v1 died partly because migration/handoff under unreliable networks
was untestable in practice ([[cells-v1-lessons]]). The v2 answer: (1) shrink the
coordination surface until the main thing to simulate is a CAS-capable object
store ([[ownership]]); (2) build the coordination core sans-IO — pure
state machines behind clock/store/rand traits — and drive it with a seeded
scheduler. Keep V8 OUTSIDE the simulation boundary: every serious DST
practitioner excludes foreign nondeterminism (JIT, GC) and simulates cells as
scripted/random event sources behind a trait. The harness is the product's
credibility (the FoundationDB effect).

## Facts — ecosystem (July 2026)

- **turmoil** (tokio-rs): active, v0.7.2 Apr 2026; now a family — turmoil-net,
  turmoil-fs (NEW, unstable: simulated fs with durability/torn-write modeling),
  turmoil-io-uring; 0.7.x seeds tokio's internal RNG, adds determinism-check
  API. Limitation: all I/O must go through turmoil types; deps doing real
  syscalls/SystemTime/getrandom break determinism. [1]
- **madsim**: drop-in tokio/tonic replacement via cfg flag; intercepts libc
  (clock_gettime, getrandom) so deps stay deterministic; used by RisingWave
  (maintainer) and Sui (mysten-sim fork). Alive but single-vendor, chases
  tokio/tonic releases. [2]
- **Antithesis**: deterministic hypervisor over unmodified Docker; $105M Series
  A (Jane Street, Dec 2025); no self-serve, annual reserved-core minimums; Polar
  Signals rejected on price. OSS program is curated partnership. Not practical
  for us initially; Turso runs it in CI via partnership. [3]
- **FDB/TigerBeetle requirements**: whole cluster + clients in one
  single-threaded process; all I/O behind simulated interfaces; (seed, commit) =
  exact replay; BUGGIFY-style sim-only fault points armed probabilistically;
  simulate STORAGE faults (torn writes, fsync lies), not just network; safety
  AND liveness checkers; byte-identical state assertions. [4]
- **Current best-practice recipes**: S2.dev (Apr 2025) — current- thread tokio +
  time::pause + rng_seed + turmoil + libc interception (released as
  mad-turmoil); verify determinism itself in CI by byte-diffing same-seed trace
  logs. Polar Signals (Jul 2025) — purest sans-IO: everything a sync
  StateMachine trait behind a message bus, explicit tick(timestamp), bus = fault
  injector, no framework. sled's simulation guide remains canonical; loom is for
  lock-free data structures, not protocol DST. [5]
- asupersync (Dicklesworthstone): experimental Rust runtime — regions,
  multi-phase cancellation, lab runtime with virtual time + replay; Lean proofs.
  Single-author, 242 stars. [6]

## Position (inference)

- **Architecture requirement, day one**: coordination core = pure state machines
  (per-cell lifecycle: inactive → acquiring → restoring → active → draining,
  plus hibernation, alarm truth with replication lag, and wake entries;
  per-node: lease renewal, takeover, and uncoordinated wakers — all driven in
  the DST harness, tests/dst, against the real `celld-logic` core, [[alarms]])
  over traits for clock,
  CAS-store, cell-runtime events. Production impl = tokio + real S3. Sim
  impl = in-memory CAS store with injectable latency, 412/409 races, stale
  ETags, clock skew,
  torn leases, node crashes at every await point.
- Framework: Polar-Signals-style hand-rolled state-machine harness (the sim
  surface is small — ONE external interface) over adopting turmoil/madsim
  wholesale; borrow BUGGIFY and the same-seed trace-diff meta-test. Revisit
  turmoil-fs for local-disk fault modeling of the SQLite/LTX cache layer.
- Do NOT adopt asupersync as a dependency. Adopt its diagnosis: v1's bugs were
  cancellation/lifecycle races. Get the property via DST + structured state
  machines.
- **The harness is marketing**: publish it, document seeds/replays in bug
  reports, make "run 10^9 simulated handoffs" a README claim. This is the trust
  story DO cannot match ([[do-reliability]]).
- Simulating cells: cell behavior (JS execution) enters the sim as
  scripted/adversarial event sources (slow handler, infinite loop, crash
  mid-write) — never actual V8 in the loop. [4-adjacent]

## Sources

- [1] https://github.com/tokio-rs/turmoil ;
  https://github.com/tokio-rs/turmoil/releases
- [2] https://github.com/madsim-rs/madsim ;
  https://github.com/MystenLabs/mysten-sim
- [3] https://antithesis.com/docs/resources/deterministic_simulation_testing/ ;
  https://newsletter.pragmaticengineer.com/p/antithesis ;
  https://www.prnewswire.com/news-releases/jane-street-leads-antithesiss-105m-series-a-to-make-deterministic-simulation-testing-the-new-standard-302631076.html
- [4] https://apple.github.io/foundationdb/testing.html ;
  https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/internals/vopr.md ;
  https://transactional.blog/simulation/buggify
- [5] https://s2.dev/blog/dst ;
  https://www.polarsignals.com/blog/posts/2025/07/08/dst-rust ;
  https://sled.rs/simulation.html ;
  https://notes.eatonphil.com/2024-08-20-deterministic-simulation-testing.html
- [6] https://github.com/Dicklesworthstone/asupersync

(Fetched 2026-07-16, partly via research agent.)


