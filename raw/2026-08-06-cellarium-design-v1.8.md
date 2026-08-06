# Self-hostable Durable Objects — a full design from first principles

**Version v1.8 (2026-08-02; freezes at PR #2 merge).**

A self-contained design document for the question "how should one build
self-hostable Durable Objects" — not a proposal to any particular
repository. A private reference implementation and public prior art
(Cloudflare DO / Aurora / Neon / WarpStream / SlateDB) are cited as
sources of evidence and measurements. Lineage is in Appendix C.

**v1.1–v1.7.1**: incorporates the findings of eight rounds of external
review (see Revisions). The eighth round's verdict: "approve v1.7 as the
architecture specification; no new P0; freeze and move to the executable
model." v1.7.1 applies only the consistency fixes enumerated by that
review (no design changes) and freezes the document. **Verification moves
to the executable M0 model, whose acceptance criteria are the versioned
scenario corpus.**

**v1.8**: resolves exactly one measurement-gated decision left open by
v1.7.1 — the §8.4 capture mechanism — from the M1 spike's measurement
table (`docs/capture-spike.md`), per the §11 discipline that this
decision waits for the spike. Beyond §8.4 itself, the revision's
cross-cutting consequences are three, all recorded there: the cell SQL
contract excludes `ATTACH`, every pin-mutating PRAGMA, and plain
`VACUUM` — the last becoming a runtime-owned maintenance operation
behind a parser-verified scoped window (a narrowing of §8.1's
"arbitrary user SQL" to the DO-shaped surface, which exposes no
filesystem namespace or engine-configuration reach); a non-clean
Tier 2 activation restart re-opens only through an epoch transition
(an application of §6.5's provisional default, not a new mechanism);
and invariant 13's rebuild rule is generalized from fenced activations
to any non-clean activation stop (§6.2.1/§10.5 — a strengthening). No
other section's semantics change. The
revision followed the same external-review discipline as v1.1–v1.7.1:
six external review rounds (Codex), APPROVE at round 6 with no
findings, then post-APPROVE adversarial review rounds on PR #2
(tallied in the review record; incorporated before merge) — the full
record lives in `docs/reviews/design-v1.8-codex-review.md`. **v1.8
re-freezes the document at PR #2's merge.**

## TL;DR

- The center of the product contract is the **output gate**: "no output
  that depends on non-durable state ever becomes externally observable."
  The choice of durability backend is demoted to an implementation detail
  of this contract.
- The design space is organized along **two orthogonal axes: authority
  (who decides who serves) and durability (who says what survived)**.
  This design places authority in object-storage CAS and durability in a
  "witness quorum (the bucket is witness #0)." A consensus protocol
  (Raft), which fuses the two axes, is rejected as the default because it
  breaks the self-hosting premise.
- Coordination is **per-node leases + write-once ownership records +
  epoch fences** — nothing else. No membership, no gossip, no failure
  detector. **Write correctness** derives from the total order of CAS
  operations, not from clocks; the only place a clock touches semantics
  is the authority check of default reads (the guarantee split of §5.7).
- A write is two steps: "**PUT immutable data unconditionally → CAS
  exactly one pointer (head)**." A successful head CAS is the condition
  for opening the gate; a zombie cannot ack because it gets a 412. The
  gate requires **authority** in addition to the data frontier, and the
  default read is current-owner (leader-lease style, no extra RTT).
- Durability is a **ladder**: Tier 0 (local) / Tier 1 (bucket-synchronous,
  the default) / Tier 2 (relay quorum, ~1ms acks, optional). Tiers switch
  per OwnerEpoch; on relay loss the system retreats to Tier 1 **only via
  a CAS switch after establishing the frontier condition
  (acked ≤ archived)** — never by unconditional fallback.
- The storage engine is in-process SQLite. **Change capture always
  happens in-process** (an external process tailing the filesystem causes
  both measured operational accidents and unverifiability). The mechanism
  is **WAL-frame capture at a custom VFS**, paired with an in-process
  commit-boundary witness — decided in v1.8 from the M1 four-candidate
  spike (§8.4, `docs/capture-spike.md`).
- Verifiability is a consequence of the architecture: putting capture
  in-process brings even SQLite inside the deterministic simulation
  boundary. Only V8 stays outside, behind a coroutine boundary that
  yields host calls, driven by a two-speed harness.
- The coordination core is small and **amenable to formalization and
  machine checking** (it connects directly to the classics — Disk Paxos
  and the universality of CAS; §10.7).

## 1. What is being built

### 1.1 The Durable Object abstraction — as a contract, not an implementation

- An actor with a **unique identifier**: the ID always reaches the same
  instance
- **Private durable state** (KV + SQL), shared with no other object
- **Single-threaded serialization**: one object's events never run
  concurrently
- **Wakes on events/schedules**: requests, WebSockets, alarms
- **Long hibernation**: idle cost ≈ 0 with no state loss

The abstraction has won the market (Cloudflare DO, Fly Sprites, and
Rivet converged on the same shape; agent-state workloads are a tailwind).
What has not won is the availability of an implementation.

### 1.2 The definition of "self-hostable" — the constraint that shapes everything

1. The minimal deployment is **one process + one S3-compatible bucket**
2. It **never requires** a resident quorum, an external database, or a
   dedicated metadata service
3. State lives in the customer's bucket in an open format; **leaving is
   one synchronous copy**
4. Operator = user (single tenant) is an acceptable initial premise
5. Nodes are cattle: add or remove at any time; node disks may be lost

### 1.3 Why this gap exists

| Existing system | What's missing |
|---|---|
| Cloudflare DO | Not self-hostable. workerd's DO storage is EXPERIMENTAL local disk (no replication, no uniqueness) |
| Rivet | Production storage tier requires self-operating Postgres/FDB |
| Restate / Golem / Akka | BSL-class licenses |
| Fly Sprites | Proprietary; fencing undocumented |

## 2. Requirements and non-goals

### 2.1 Functional requirements

- The DO class contract: `fetch`/RPC, `ctx.storage` (KV + `sql.exec` +
  alarms), WebSocket hibernation, `blockConcurrencyWhile`, web-standard
  globals
- PITR / fork (create a new incarnation from a snapshot + delta chain)
- Hibernation with ms-class wake

### 2.2 Non-functional requirements — the ordering IS the design

1. **Verifiability of correctness** (maximize the simulatable surface)
2. **Density**: a hibernated cell ≈ bucket bytes only; 10k+ hibernated
   cells/node
3. **Simplicity of the minimal deployment** (§1.2)
4. **Portability**: carrying the bucket away completes a migration
5. Wake latency (warm < 5ms / cool < 150ms class)
6. Commit latency (tens of ms acceptable in the default tier; not the
   dominant term for LLM/agent workloads)

**That 6 ranks last is this design's personality.** Prioritizing commit
latency first leads to consensus protocols and loses 1–4 (§6.7).

### 2.3 Non-goals

- A stateless execution tier, static serving, CDN-class cold starts
- Cross-object transactions (explicitly unsupported initially)
- Horizontal scaling of a single cell (single-threaded by definition;
  the answer is "split the entity," §7.1)
- Multi-tenant isolation (initially; the bucket layout reserves tenant
  prefixes — "the door is closed but not locked")
- Exactly-once for arbitrary external HTTP effects (§3.4)

### 2.4 Decision summary table (an index into the document)

| Decision | Driving requirement | Rejected alternative | Section |
|---|---|---|---|
| Output gate as the central contract (authority included) | correctness, DO compat | bounded staleness as the default | §3, §6.8 |
| Authority = bucket CAS | minimal deployment, cattle | Raft leader election / placement service | §4, §6.7 |
| Per-node lease + write-once own + epoch | density (idle 0 ops) | per-cell lease renewal | §5 |
| Default read = current-owner (lease-based) | DO compat (single-activation observability) | bounded-stale default (v1.0 → Revisions #2) | §6.8 |
| OwnerEpoch / ActivationId / Incarnation split | zero-RTT warm wake + fencing | bucket epoch per activation (v1.0) | §5.2 |
| v1 write path = per-cell basic only | verification surface, honest cost model | cross-cell aggregation as default (v1.0 §6.3) | §6.3 |
| Default turn execution = serial | verification surface (avoid transitive taint) | optimistic pipeline default (v1.1) | §6.2.1 |
| Alarm index = precommit PUT + attempt-unique token | structural alarm-delivery guarantee | via outbox (v1.1) / generation matching (v1.2 — uncommitted value reuse) | §7.7 |
| Delivery liveness unified onto the wake index (incl. outbox) | eliminating circular dependency | assuming autonomous outbox dispatch implicitly | §7.7 |
| Bucket close = CLOSING drain (all tokens terminal or migrated) | discoverability without timing assumptions | recheck-after-PUT only (v1.4 — precommit race remained) | §7.7 |
| Output = certificate-bearing responses ⊕ authority-gated continuous output | consistency with the upper contract | treating strong mode as an authority exception (v1.4) | §6.8 |
| A PUT into a closable bucket counts only after observing OPEN post-PUT | discoverability (writer-independent general rule) | per-site individual disciplines (v1.4/v1.5) | §7.7 |
| Reclaim = S(H) snapshot decision | eliminating the two-independent-reads TOCTOU | ordering rules (v1.6 — state-first still races) | §7.7 |
| Wake entries survive until completion | at-least-once delivery | delete at claim (v1.3 — delivery loss) | §7.7 |
| Unconditional data PUT + conditional head PUT | correctness (no false acks) | prefix isolation alone / lease checks alone | §6.2 |
| Durability ladder (Tier 0/1/2) | minimal deployment → staged low latency | requiring a quorum from everyone | §6.5 |
| In-process change capture | verifiability, density | external-process WAL tailing | §8.2 |
| Capture = custom VFS / WAL-frame capture + commit-boundary witness (v1.8, measured) | verifiability (zero-gap M1 evidence), §8.3 Pages native | libSQL virtual WAL (crate immaturity) / hooks (replay-format surface, no durability signal) / session changesets (PK-less hole) | §8.4 |
| V8 outside the sim boundary, cut at the op boundary | verification speed, reproducibility | simulating V8 itself / compiling JS to wasm | §10.4 |
| Hibernation = eviction | density | snapshotting a live V8 heap | §9.1 |

## 3. The central contract — the output gate

### 3.1 The one-sentence contract

> **No output that depends on non-durable state ever becomes externally
> observable.**

A concrete example of what breaks without it:

```text
1. client -> "increment the counter"
2. node A writes to local SQLite
3. A responds "it is now 5"
4. A's machine vanishes immediately afterward
5. another node restores from the bucket -> the bucket only had up to 4
-> the client heard 5, but the world's truth is 4 (we lied)
```

The gate holds step 3 "until that write is durable." Developers get
correct code by simply "write, then respond." Cloudflare DO publishes a
mechanism of the same name ("holds the response until all storage writes
relevant to the response have been confirmed").

### 3.2 Frontiers — decomposing "durable" into stages

The safety staircase a single write climbs. Because **what a host crash
means differs per stage**, the word "saved" is forbidden without naming
a stage.

| Stage | Meaning | If the host dies here |
|---|---|---|
| overlay | inside the handler, tx uncommitted | all lost (correctly) |
| local commit | SQLite tx committed (locally) | lost if the machine is lost |
| capture | replication layer formed a CommitRecord | lost |
| **durable** | a witness (bucket / relay quorum) persisted it | **survives** |
| **observed** | we received that ack | survives (gap vs durable = ack-loss window) |
| applied | (in replica setups) applied and readable | survives |
| **released** | the gate opened and output left | survives (once emitted, absence would be a lie) |
| archived | folded into LTX; subject to PITR/fork | survives + rewindable |

**Gate release condition = (a) every commit the output depends on is
observed, and (b) the current activation holds authority (§6.8). Reads
are outputs too.** The sole exception to (b) is responses bound to a
linearization point — write responses and strong-read value responses
carrying a one-shot linearization certificate (the dichotomy of §6.8,
v1.5).

### 3.3 One commit domain

The following four **always commit in the same SQLite transaction**.
Splitting them yields "state exists but the alarm vanished (the reminder
never comes)," "no receipt (retry double-applies)," "no outbox (lost or
duplicated sends)."

- object state / **alarm mutations** / **request dedupe receipts** /
  **outbox records**

### 3.4 Peripheral contracts

- Alarms are **at-least-once**. Concurrent execution of the same
  generation is forbidden; retries are allowed
- We **do not claim** exactly-once for arbitrary external HTTP effects.
  Compose transactional outbox + stable effect IDs + provider idempotency
  keys + receiver-side dedupe. **Delivery liveness is guaranteed by
  unification onto the wake index** (§7.7, v1.3 — an outbox alone cannot
  create its own drain trigger)
- **Hibernation is forbidden while the gate is closed** (never evict
  while holding unreleased responses or non-durable state). The general
  form: "never take an irreversible action that depends on state the
  bucket does not know"
- **A stale activation (zombie) can succeed at neither commits nor
  output releases** (the head CAS of §6.2 and the authority gate of §6.8
  are the mechanisms). Certificate-bearing responses are compatible with
  this rule — a certificate is evidence of "not stale at the
  linearization point," and a zombie cannot obtain one (its CAS gets a
  412; its GET shows another epoch)
- The read promise is explicit (§6.8): the default is current-owner
  (lease-based); bounded-stale is explicit opt-in

### 3.5 A touchstone: `stash()`

The CF Agents SDK fiber API states that stash() writes to SQLite
**synchronously** — "there is no async gap between deciding to save and
having saved." That guarantee is free when storage co-resides with the
object, as in DO; it is not free when the bucket is the truth. **With a
gate, stash folds into a special case** (one knob on the release
condition). Without a gate, this API's compatibility spawns endless
one-off problems.

## 4. Coordinates of the design space — authority and durability are orthogonal

| System | Authority (decides who serves) | Durability (says what survived) | Adding one node |
|---|---|---|---|
| **This design** | bucket CAS | bucket or relay quorum | **can immediately serve any cell** |
| Raft-style (shard) | Raft leader election | the same Raft log | serves nothing (shard rebalancing required) |
| Cloudflare DO | internal placement service | SRS: 5 followers / 3 ACKs | (not public) |
| Aurora | external control plane | 6 copies / W=4 / R=3 | storage and compute scale independently |
| Neon | control plane | safekeeper (Paxos) quorum → S3 | same |

Observations:

1. **A consensus protocol fuses the two axes.** Keeping them separate is
   what lets durability be swapped later (why the ladder of §6.5 works)
2. Production systems for DO/DB workloads (CF/Aurora/Neon) converged not
   on per-shard Raft but on "**mostly stateless compute + a small quorum
   + object storage**"
3. The separation yields the unifying formula "**the bucket is witness
   #0** (slow, retention-infinite)": gate release = the configured
   witness set's quorum confirms durability — one line that contains
   every tier

## 5. The coordination layer

### 5.1 Objects on the bucket (five primary kinds + auxiliary markers)

```text
nodes/<node>.json                one per node. The lease; heartbeat CAS
cells/<id>/own.json              one per cell. CAS'd at takeover
cells/<id>/head.json             one per cell. ★the linearization point;
                                 CAS'd on every commit
cells/<id>/i<M>/commits/e<N>/…   hot path: CommitRecords (own codec,
                                 §8.3). Immutable, unique keys
cells/<id>/i<M>/archive/ltx/…    cold path: LTX (projection target, §8.5)
wake/<time-bucket>/...           derived discovery index for alarms /
                                 outbox (§7.7)
```

(M = ObjectIncarnation, §5.2. Later examples omit `i<M>` for brevity.
Additional auxiliary markers: the takeover seal / activation markers
(§5.6) and the wake-bucket state objects (OPEN/CLOSING/CLOSED, §7.7).)

The **path/format split between hot and cold is v1.3** — through v1.2,
CommitRecords lived under `ltx/`, contradicting §8.5. head.json carries
`{ object_incarnation, owner_epoch, head_revision, target_txid,
commit_object_key, commit_hash }`, used for ambiguous-CAS readback
(§6.2), corruption detection, and as the entry point for restore.
**head_revision** (v1.7) is a monotonic protocol revision independent of
the SQLite data frontier (target_txid) — it expresses no-op head
advances (the orphan cleanup of §7.7) without touching the data
frontier. **Transition rules (v1.7.1)**:

```text
every head mutation:     new.head_revision == old.head_revision + 1
                         new.target_txid  >= old.target_txid
data commit:             target_txid advances per the CommitRecord
no-op cleanup:           target_txid and commit pointer/hash unchanged;
                         head_revision alone advances
takeover/self-takeover:  owner_epoch and head_revision both advance
```

### 5.2 Per-node leases + write-once ownership + epoch fences

- **Liveness judgment**: a cell is live ⟺ own.json exists and the node
  it points at has an unexpired lease
- Node death = one lease expiring. Every cell of that node (even 10,000)
  becomes ownerless automatically, with zero per-cell operations
- Takeover = CAS own.json, **incrementing the epoch**
- **Self-fencing**: a node that cannot renew its lease within the TTL
  halts all its cells on its own. The judgment uses **monotonic time
  since the last successful CAS**, not the wall clock (immune to
  wall-clock steps)
- **Three kinds of generations (v1.1)**:
  - **OwnerEpoch** — the epoch in own.json. Incremented **per
    serving-authority generation transition** — both takeovers to
    another node and self-takeovers for config changes (§6.5) are
    transitions (v1.5: v1.1's "only on ownership movement" contradicted
    §6.5's self-takeover in wording). The unit of fencing. Every
    transition gets a fresh prefix + a seal (§5.6)
  - **ActivationId** — monotonically incremented **locally** on every
    isolate wake/restart. Never touches the bucket (which is what makes
    the zero-RTT warm wake of §9.2 possible). Delayed completions from
    an old ActivationId are discarded (enforced by the owned concurrency
    of §9.3)
  - **ObjectIncarnation** — advanced on delete / restore / fork.
    Distinguishes ID reuse
  - Note: v1.0's "every activation ⇒ a new epoch" was a leftover
    workaround for a sidecar-capture defect (re-registering the same
    prefix resumed stale replica state), unnecessary with in-process
    capture, and it contradicted warm wake (Revisions #3)
- **Node identity is the pair { node_id, node_incarnation }** (v1.1),
  recorded in both the lease and own.json. Even if another process
  reuses the same node ID (an operational mistake like copied
  configuration), an old ownership record can never appear to point at
  the new process; the only path is a regular takeover

### 5.3 Economic necessity — per-cell leases cannot work

S3 PUTs ≈ $0.005/1k. Renewing per cell on a 30s TTL:

```text
10,000 cells / 30s = 333 PUT/s ≈ 864M PUT/month ≈ $4,320/month (even idle)
per-node:            1 node / 30s ≈ 86.4k PUT/month ≈ $0.43/month/node
```

"An idle cell generates zero bucket operations" is a constraint, not a
preference. It forces the shape: per-node leases + write-once own.

### 5.4 Fencing is meaningless unless it reaches the data path

Our code is what judges lease possession — **S3 never checks it**. The
moment a GC pause breaks the code's assumption, a lease-only defense is
breached (the SlateDB lesson). The epoch plays two roles in two places:

- **The epoch in the path** (`commits/e<N>/`): data isolation. A zombie
  writes into a dead prefix that never mixes into the new owner's reads
  — **protects B's data**
- **The epoch in head** (the CAS on head.json): ack validity. A zombie's
  gate never opens (412) — **protects the promise to the client**

The former alone still allows "silently write somewhere invalid and
answer success." Both are required.

### 5.5 Takeover, concretely

Example: after A's (epoch 1) lease expires, a request for cell X arrives
at B.

```text
1. GET cells/X/own.json           -> { node:A, epoch:1 }
2. GET nodes/A.json -> compare {node_id, node_incarnation} with own.json
   (v1.3):
     match    -> check expiry (if unexpired, forward to A)
     mismatch -> the old incarnation is already dead. DO NOT fence the
       current lease (it would stop a restarted, unrelated process).
       Skip step 3; claimants arbitrate via the own CAS (step 4) alone
3. PUT nodes/A.json If-Match      -> fence A (generation++, fenced:true)
     <- only on incarnation match. The first irreversible move. If B and
        C race, this CAS arbitrates
4. PUT cells/X/own.json If-Match  -> { node:B, node_incarnation, epoch:2 }
5. GET head.json -> restore from e1 up to the txid it points at (orphans
   head does not point at are discarded — gate never opened = never
   acked, so discarding is correct)
6. PUT e2/activation-marker; PUT head.json If-Match ->
   { epoch:2, txid:same }
     <- from here on, every head CAS by A gets a 412
   ★ THIS IS A LOOP (v1.2 fix): the node fence of step 3 does not stop
     A's head CAS (If-Match only sees the ETag), so A can advance the
     txid and ack between B's steps 5 and 6. When B's CAS gets a 412:
       own.json still B's -> re-read head and RE-RESTORE through the
         advanced txid before retrying the CAS (refreshing only the ETag
         and re-CASing discards an acked commit — forbidden)
       own.json lost      -> stop (a newer claimant won)
7. Start the isolate and open. Writes go to e2; the gate keys off the
   new head
```

Properties:

- **The authority transition point is step 6 (the head epoch CAS), not
  step 4 (the own.json CAS)** (v1.2 clarification). own.json is only a
  routing claim; what structurally stops the old owner's acks is the
  head transition. The seal (§5.6) is ordered **after** this transition
- **A is never contacted.** Nothing is guaranteed to reach a partitioned
  A, so correctness never depends on reaching it. Every arbitration is
  "who wins a CAS on the bucket"
- **If B dies at any intermediate state, the next claimant C runs the
  same procedure from the start** (the whole procedure is idempotent;
  recovering a takeover that died mid-takeover is just another takeover)
- With Tier 2, between steps 5 and 6 comes "collect unarchived frames
  from a majority of the old epoch's relays, apply them, and have the
  relays seal e1" (§6.6)

### 5.6 The empty-epoch resurrection hole and seals

If the restore rule is naively "the highest non-empty epoch":

```text
B takes e2 but dies without writing (e2 empty) -> meanwhile zombie A
keeps writing e1 -> C takes e3 and "highest non-empty" picks e1
-> the zombie's writes resurrect two generations later
```

Countermeasures (both):

1. **Takeover immediately makes the new epoch non-empty** (PUT a marker
   or initial snapshot at once)
2. **Takeover seals the old epoch** (a seal marker). Sealed prefixes are
   excluded from restore candidates, and later writes into them are
   detectable. GC of old epochs is treated as **part of the restore
   rule**, not as housekeeping

### 5.7 Clocks — write safety does not depend on clocks; only read authority does

There is **exactly one** place in this design where two different clocks
are compared: evaluating another node's `expires_ms` against one's own
wall clock.

- Large skew causes **premature or delayed takeovers** (a healthy node
  gets fenced and cells bounce = an availability loss)
- **Safety is untouched**: a zombie's ack dies on the head-CAS 412, and
  a takeover "cannot advance head until it has absorbed everything
  acked" (the If-Match chain). Double acks and lost acks occur **under
  no skew setting** — this is checked explicitly as a DST invariant
- Mitigations: build a skew budget into the TTL (the budget is the knob
  for how rare flapping is) / self-judgment uses monotonic time (§5.2) /
  the read-authority judgment (§6.8) is also tied to "monotonic time
  since the last successful lease CAS < TTL." Consequence: **read
  linearizability holds under the skew-budget assumption** (write safety
  remains clock-assumption-free) — the single place where clocks touch
  semantics is stated explicitly
- **The guarantee split (v1.3 — v1.2 wrote "check all invariants at
  skew ±∞," contradicting itself)**:

  ```text
  WriteSafety:            no skew bound. Guaranteed by head CAS
                          (invariants 1-4)
  CurrentOwnerReadSafety: pairwise skew <= eps AND monotonic drift <= rho
                          AND renewal/ack delays delta defined
                          (invariant 10)
  ```

  eps is defined as "the pairwise skew bound between any two nodes" (if
  defined as error against UTC, pairwise is 2x). NTP steps, monotonic
  clock rate drift, and VM-pause resume go into the fault contract
  (§10.6). On a detected (or unknown) bound violation, close the gate or
  drop to strong mode (§6.8)
- The honest lower bound: failover time ≥ lease TTL + skew budget. If a
  seconds-class RTO is mandatory, that is a different product category
  (§6.7)

### 5.8 CAS provider requirements

Required: create-if-absent (If-None-Match:*) + conditional overwrite
(If-Match) + strong read-after-write + **strong LIST-after-write
(v1.3)** — the waker (§7.7) depends on LIST, so new-object visibility,
pagination consistency, key ordering, and behavior under concurrent PUTs
join the provider requirements, and `check-bucket` gains LIST-visibility
tests.

| Provider | Verdict | Notes |
|---|---|---|
| AWS S3 / S3 Express | ✅ | ETag=MD5 **ABA hazard** → pointer bodies must carry a monotonic value (txid/expires) |
| GCS | ✅ best | generation preconditions are monotonic, ABA-immune |
| Azure Blob | ✅ | |
| Tigris | ✅ | conditional DELETE undocumented |
| R2 | ⚠️ | no conditional DELETE → lease release via CAS-overwritten tombstones. **1 write/s per key** (affects §6.4) |
| MinIO community | ❌ | no full CAS (repository archived) |
| Backblaze B2 etc. | ❌ | 501 |

Ship the conformance test as a product subcommand (`check-bucket`) and
make the support matrix a product statement. Because "no atomicity ever
spans multiple objects," **one decision commits through exactly one
object**.

### 5.9 What this design does not have

Membership / gossip / consistent hashing / failure detectors / placement
schedulers. The reason is §10.1: **a deleted mechanism is a mechanism
you never have to simulate.** (The reference implementation's v1
distributed lock was touched in 89 of 197 commits, grew to 2,175 lines,
and still had deadlocks — deleting mechanisms is the strongest
verification strategy.)

## 6. The durability layer — a ladder

### 6.1 The unifying formula

> Gate release = **when the configured witness set's quorum confirms
> durability**. The bucket is witness #0 (slow, retention-infinite,
> nearly never down).

Tiers are mere parameterizations of this policy; capture / CommitRecords
/ epochs / own / head / restore are identical across all tiers.

### 6.2 The write procedure (Tier 1, basic form)

```text
local:
 1. SQLite tx commit -> txid=1044
 2. capture changed pages into a CommitRecord
bucket:
 3. PUT cells/X/commits/e2/0000001044-<hash>.cr
      <- unconditional, unique key. The CommitRecord (S8.3). Durable here
 4. PUT cells/X/head.json If-Match:<ETag>
      <- { incarnation, epoch:2, head_revision, txid:1044,
          commit_object_key, commit_hash } (v1.7.1: revision propagated)
      200 -> ★data gate satisfied + one-shot response certificate
             obtained (continuous output separately needs current
             authority — S6.8, v1.6)
      412 -> ★fenced. Gate stays closed; halt (three-way analysis below)
 5. return the response
```

- The 3→4 order is invariant (never create a state where head points at
  data that does not exist)
- **The three-way 412 (v1.3 — v1.2's "412 = always ownership loss" was
  inaccurate)**. A 412 has three possible meanings:
  (a) fenced (ownership lost)
  (b) **our own previous CAS succeeded but only the response was lost**
      (a retry after response loss — blind automatic retry of
      conditional PUTs is forbidden)
  (c) losing as a takeover claimant
  Disambiguation is by **readback**: GET head; if the `commit_hash` /
  origin op ID matches our candidate, **and (i) the dependent data/index
  objects (CommitRecord, wake entry) are verified present and (ii) the
  authority evidence under the chosen read/output contract is still
  valid** (v1.4), then (b) = success and the gate may open (a handoff
  after readback reduces to the authority contract of §6.8). On
  mismatch: the owner path takes (a) = halt (re-reading head and
  re-CASing is forbidden — a zombie would succeed), a claimant takes the
  loop of §5.5 step 6. The complete decision table is an M0 deliverable
  (§11) — enumerate response loss for each of CommitRecord PUT / wake
  PUT / head CAS / readback GET, lost takeover-CAS successes, and
  authority loss after readback

Crash tolerance (no crash point yields "said it but it's gone"):

| Crash point | Result |
|---|---|
| after 1-2 | nothing remains, no response was sent. A retry re-executes |
| after 3 | **orphan data** (head never points at it). Nobody reads it. GC target |
| after 4 (before responding) | the write survives; no response → the retry is absorbed by the dedupe receipt |

The zombie's path: local write (harmless) → PUT into e1 (orphan) → head
CAS 412 → **cannot ack** → client errors/times out → drops the hint and
re-resolves → reaches the true owner.

### 6.2.1 The input gate and local-state rollback (added in v1.1)

A local commit always runs ahead of bucket truth. Without specifying
what happens to that lead when the head CAS fails (fenced), later serves
would observe state beyond what the bucket knows.

- **The default turn pipeline is serial (changed in v1.2)**: one turn →
  remote durable → next turn. The state machine becomes trivial, and it
  resolves v1.1's asymmetry of "deferring cross-cell batching for
  verification-surface reasons while defaulting to the more complex
  speculative pipeline" (Revisions v1.2 #5). The latency cost is exactly
  the gate hold — already accepted for the target workload (§2.2
  priority 6)
- **The optimistic pipeline (isomorphic to DO's published behavior) is
  demoted to a gated optimization.** Its adoption requires specifying
  the state machine: strict prefix order of the commit queue / later
  commits depending on earlier durability / **transitive** output-taint
  propagation / discarding all descendants on the first failure or
  ambiguous fence / no later head CAS before the earlier one succeeds /
  turn redelivery after rebuild. On durability failure, **kill the
  activation, discard the local DB, rebuild from the durable frontier,
  and release none of the dependent outputs** (kill-and-rebuild)
- The overlay approach (never applying to the authoritative DB until
  durable) is one implementation candidate for the serial default
- Either way, an **input gate** is required: besides excluding event
  interleaving during storage ops and `blockConcurrencyWhile` (DO
  compat), it guarantees no new turn starts once a fence is known
- **Invariant: a fenced activation's local DB is never used for any
  serve without a rebuild from the durable frontier** (v1.8
  generalization: the same rule applies to any non-clean activation
  stop — crash or kill without clean hibernation — not only fences;
  invariant 13, §8.4)

### 6.3 Batching — the v1 write path is per-cell basic, only (v1.1 fix)

The official v1 write path is the per-cell basic path of §6.2, **alone**.
Batching is limited to coalescing consecutive commits of the same cell
(micro-batching). Flush on whichever comes first: a gate is waiting
(immediately or a very short window) / max_delay / max_bytes /
max_records / hibernate, shutdown, or explicit flush.

**Honest cost model**: the basic path's conditional writes are
**proportional to cell count** (one head CAS per cell). v1.0's "cost
does not scale with cells" was a wrong claim that implicitly assumed the
optimization of §6.4(2) (Revisions #4). Cross-cell aggregation is the
gated optimization of §6.4 and is not adopted until its full protocol
spec exists. In Tier 2, bucket batching becomes a cost/archive-RPO knob
(responses are acked by relays).

### 6.4 Two optimizations — both piggyback on a CAS already being paid for

**(1) Inlining small commits**: since a PUT is atomic per object,
embedding the data in head.json makes "becoming durable" and "advancing
head" one event, collapsing the ordering constraint into one CAS (~25ms,
one round trip). Overflow beyond a cap (e.g., 64KB) falls back to the
two-step §6.2. Costs: a fat head burdens every reader (routing/restore),
and there are now two code paths = twice the verification surface.
**Restore-chain validity (v1.2)**: so that overwriting head does not
destroy the previous inline delta, specify one of (a) head contains a
full snapshot / (b) head references an immutable predecessor / (c) the
inline payload is evicted to an immutable archive before overwrite /
(d) provider object versioning is part of the contract — before adopting.

**(2) Node-level fencing**: by design, "a cell's ownership moved ⟹ the
original node's lease had expired." If takeover also invalidates the old
node's record via CAS (§5.5 step 3), the contrapositive "my node record
intact ⟹ all my cells intact" holds, and **one node-level CAS protects a
whole batch** (independent of cell count). Costs: recovery must extract
per-cell frames from the old node's segment tails (bounded but no longer
simple) / two pointers (the gate pointer and the per-cell restore head)
/ hot cells interfere with quiet cells in the same batch / **R2's
1 write/s per key effectively caps this at one batch per second**
(separate this as a provider-dependent decision).

Neither is a default. Get the basic form (2 PUTs, per cell) right first
and adopt only after passing the measurement gates (§11). **Items
requiring formal specification before adopting (2) (v1.1)**: node/shard
shared head, in-segment cell index, per-cell frontiers, partial
visibility, recovery-time filtering, shared-log compaction/GC, bounds on
hot/cold cell interference — not adopted until these are written and
included in the formal model of §10.7.

### 6.5 Tier definitions and switching

| Tier | Witness set | Gate hold | Use |
|---|---|---|---|
| 0 | local disk only | ~0 | development (`file://`); passes the same conformance suite |
| **1 (default)** | { bucket } | ~25ms (S3) / a few ms (Express-class) | minimal deployment: 1 node + 1 bucket |
| 2 (optional) | { relay × N, k-of-N } + bucket as async archive | **~1ms** | operators with latency requirements |

- **What a relay is**: a small device with no DB and no understanding of
  SQL that "fsyncs recent commit frames and holds them until the bucket
  catches up." CF's SRS (send to 5, confirm on 3 ACKs, batch to object
  storage at ≤10s/16MB) and Aurora (6 copies, W=4) are public instances
  of the same shape
- **Switching is per epoch**: the relay configuration (witness set and
  k) is recorded atomically with the epoch in the ownership record and
  is **immutable within an epoch**. On/off = the set changes from the
  next epoch; no mixed state exists, and switch correctness reduces to
  takeover correctness
- **What to bump for a same-owner config switch (v1.2 — left dangling
  when v1.1 #3 restricted OwnerEpoch to takeovers)**. Two options:
  (a) **self-takeover with OwnerEpoch++ (provisional default)** — the
  "flush/collect → seal → switch" that degradation requires is exactly
  the takeover procedure, so existing machinery and verification are
  reused and no new generation kind appears. (b) a separate
  `ProtocolEpoch` (config generation) — conceptually cleaner once relay
  reconfiguration is included. Decide via the M5 formal model
- **Safe degradation (v1.1 fix — v1.0's unconditional fallback could
  lose acked writes)**: switching Tier 2 → 1 is safe only when
  `acked_frontier <= bucket_archive_frontier` can be proven.
  - Owner alive: acked-but-unarchived content also exists locally on the
    owner, so flush the backlog to the bucket to establish the
    condition, **then CAS the config**, then continue as Tier 1 (new
    acks stop until established)
  - Owner also lost: the new owner **does not open** until it can
    collect and seal from the old epoch's recovery quorum (availability
    sacrificed for safety; owner + all relays lost at once is outside
    the declared fault model)
  - A difference from consensus protocols still remains: quorum loss
    resolves into "retreat via flush or collection," not "writes stop
    forever"

### 6.6 What relays really add (four things) and the fault model

1. Recovery is no longer "just read the bucket": **there are periods
   when acked-but-unarchived frames exist only on relays**, and the new
   owner collects from the old epoch's **recovery quorum** and seals
   before opening (write quorum ∩ recovery quorum ≠ ∅)
2. Atomic recording of the relay configuration in the ownership record
   (above)
3. Reconfiguration (adding/removing relays) — the genuinely hard part is
   here, not steady state
4. GC couples to the archive frontier (relays cannot drop frames until
   the bucket passes them)

State the fault model explicitly: protection covers "owner + some relays
dying together." If the owner and every relay die before archiving, data
is lost (hence anti-correlated placement — separate racks/AZs — has
meaning). Relay fsync lies and crash-restarts also enter the fault
contract (§10.6).

### 6.7 Rejected: a consensus protocol (Raft) as the default

- **State location and exit break (wording fixed in v1.1)**: cold
  objects can be records in a shared page store and isolates fully
  evict — the "per-object residency cost" criticism does **not** hold
  (v1.0 read as if it did). What does hold: 3x state on disk, no
  cluster-wide scale-to-zero (three always-on nodes), and **the truth
  moves from the customer bucket's open format into the shard store,
  losing §1.2's "leaving = carrying the bucket away."** Keeping S3 for
  DR/archive requires a dual-durability-regime handoff, canceling the
  adoption rationale of "delegate to a mature implementation to shrink
  protocol surface"
- **The minimal deployment breaks**: 1 box + bucket → three always-on
  boxes + shard placement/split/merge (no mature libraries exist for
  those; all custom = reintroducing the machinery deleted in §5.9)
- **"Start small, add later" does not work**: a one-node Raft group's
  durability is one local disk — worse than Tier 1 — and making the
  bucket the truth requires a separate path anyway; you end up building
  two systems
- **The motivation (tens of ms of gate hold) does not fire for the
  target workload**: LLM calls dominate at seconds; where latency
  matters, Tier 2 gives ~1ms
- **The fair inverse conditions**: if HA is the top priority, three
  always-on nodes are acceptable, leader failure must be detected in
  hundreds of ms to seconds, and an RTO within seconds is mandatory —
  then Raft is right. That is a **different product category** that
  abandons §1.2 of this document. Even then, the actor core /
  CommitRecord / capture / gate / DST checkers can be shared — keep
  **core compatibility only, out of scope of this document**, as a
  "profile that abandons §1.2" (v1.1, see Revisions). Shipping two
  durability regimes at once means two test matrices, two recovery
  procedures, and two meanings of "durable" — not done within this
  document's scope
- Production corroboration: CF SRS / Aurora / Neon each chose
  relay-quorum shapes, not per-shard Raft (§4)

### 6.8 The read promise — authority is part of the gate (v1.1 fix)

Reads are outputs. If a zombie serves a read-only request, not just
query results but WS sends, external HTTP, and state-based authorization
decisions execute against old state — **two activations of the same
object emit external output concurrently**, violating DO's observable
single-activation contract. v1.0's "default = bounded staleness"
contradicted §3.4 (Revisions #2).

The fix: the gate takes **authority** as a condition alongside the data
frontier.

```text
release condition:
  output.requires_data_frontier <= observed_frontier     (as before)
  AND the current activation holds authority              (added)
     — the owner lease is within TTL by monotonic time, and not fenced
```

Because takeover can only happen after lease TTL + skew budget elapse
(§5.5), this lease check functions as a **leader lease**, guaranteeing
current-owner without a bucket round trip per read. Hence:

- **Default: current-owner reads** — no extra RTT. Linearizability holds
  **under the skew-budget assumption** (write safety stays
  clock-assumption-free; §5.7)
- **Opt-in: bounded-stale reads** — for uses (dashboards etc.) that may
  return the last known state even after lease expiry or during
  takeover. An explicit flag and a documented staleness bound are
  mandatory
- **Opt-in: strong linearization** (`{ linearizable: true }`) — for
  reads that must not depend even on the skew budget. **Contract
  limitation (v1.3)**: this guarantees **value linearizability**. Before
  serving, GET head.json and verify
  `head.object_incarnation == activation.object_incarnation AND
  head.owner_epoch == activation.owner_epoch AND
  response_snapshot_frontier == certified_head.target_txid` (exact
  equality — made normative in v1.7.1; a scalar `<=` alone admits
  non-linearizable responses from old snapshots, so it is demoted to a
  future independent optimization requiring read-set proofs / an MVCC
  linearization point), **with the GET response receipt as the
  linearization point** (v1.7: the earlier
  `local_applied_frontier >= head.frontier` was a hole permitting
  dependence on uncertified overlay — committed locally but not yet
  head-CAS'd). **Authority at release time is a separate guarantee**
  that one GET cannot prove (a takeover can complete right after the
  GET) — state explicitly that the response may arrive after handoff.
  For value responses this is harmless (observationally indistinguishable
  from the read completing just before the takeover)

**The output dichotomy (v1.5 — option A: operation linearizability as
the contract)**: v1.4's "use the head CAS as authority evidence" was
inaccurate — a head CAS proves authority **at CAS time**, not at release
time. The correct unifying principle is "**a response's harmlessness
derives from its linearization point, not from authority**":

- **Responses bound to a linearization point (one-shot linearization
  certificates)**: write responses (evidence = head CAS) and strong-read
  value responses (evidence = head GET). **They may arrive after
  handoff** — the write is committed and the read is linearized, so the
  execution is indistinguishable from one that completed just before the
  takeover. This role of the head CAS is called **operation
  linearization evidence**, not "release-time authority evidence"
- **Continuous outputs with no linearization point**: WS pushes,
  internal RPC, external effects, state-based authorization decisions.
  These require **current lease authority** (the same gate as default
  reads). Strong mode is a degraded mode that cannot emit them; even a
  turn promoted to a write turn still **needs authority for the effect
  release itself** (the certificate protects only the response bound to
  the linearization point)
- §3.2 / §3.4 / invariant 10 reference this dichotomy as their explicit
  exception

**Certificate schema and consumption (v1.6)**: a certificate is not "the
result of a head CAS/GET" but a **one-shot egress capability** bound to:

```text
certificate { cell_id, object_incarnation, owner_epoch, activation_id,
              turn_id/op_id, head frontier + commit_hash, response kind,
              dependency frontier, single-use state }
```

Only responses **fully materialized at the linearization point** are
sent, once, by the platform shell — treated as **consuming the
certificate**, not as a completion of the old activation (the invariant
12 exception holds only in this form; without the binding, a past
GET/CAS result could be reused for another turn's response).
**Streaming / SSE / lazily generated long bodies are not one-shot** —
generation continues past the linearization point, so they are
continuous output under the authority gate, like WS.
**Tier scoping (v1.6)**: the certificates of this section (head CAS /
head GET) are the **Tier 1 definitions**. In Tier 2 the relay-acked
frontier runs ahead of the bucket head, so a head GET is not a
strong-read certificate for the latest value — quorum certificates /
read barriers are defined separately in M5 (§6.5).

**Strong-read generation order (v1.7)**: the pre-v1.7 "GET → verify →
serve" description permitted a handoff between the GET and
materialization. The fixed order:

```text
1. pin local snapshot F
2. fully materialize response bytes R from F
3. GET head H
4. verify H's incarnation / epoch / frontier / hash against F and R's
   dependencies (response_snapshot_frontier == certified_head.target_txid
   — exact equality is the baseline, v1.7.1)
5. mint a single-use egress capability owning R
6. the shell atomically consumes and sends
```

**Binding to the response (v1.7)**: the certificate binds to the
response body — `response_hash = H(canonical bytes)`, or (friendlier to
implement) the capability owns a **shell-held, non-clonable immutable
buffer handle**. Single-use is implemented not as a copyable data field
but as the **atomic compare-and-consume** state of the egress registry
(a capability API design item for M0–M3).

**Lease safety conditions (added in v1.2 — mandatory for the formal
model)**: "within TTL" alone is not a specification. Must be defined:
who issues `expires_ms` (the owner stamps it with its own clock at
renewal send time) / the tolerated skew bound eps / accounting for
renewal round-trip delay delta / equality boundaries (resolved toward
fencing) / paused-owner resume (check the self-fence deadline on the
monotonic clock before opening the gate). The required inequality:

```text
owner self-fence deadline (monotonic clock, renewal-send basis):
  t_fence = t_send(last acked renewal) + T_grant - delta - eps
contender's earliest takeover:
  t_take >= expires_ms + eps
requirement: t_fence < t_take under all tolerated eps and delta
```

## 7. Horizontal scale

### 7.1 The unit of scale

What scales is **the number of cells**, not one cell's throughput
(single-threading is definitional). The answer to a hot single cell is
"split the entity." Stated as a non-goal (§2.3).

### 7.2 Routing — the directory is the bucket; hints are optimizations

- Any node can accept a request: forward internally via own.json →
  nodes/<owner>.json's addr (requires body streaming and cancellation
  propagation)
- Responses carry a "next time go here" hint that clients/SDKs learn
- **Contract: a hint is never authority. A stale hint's failure mode
  must be "try elsewhere," never "a wrong answer"** — for writes the
  head CAS of §6.2 and for reads the authority gate of §6.8 satisfy
  this automatically (a wrong node can produce neither an ack nor a
  response)
- Liveness judgment of a forwarding target requires **node_incarnation
  match**, not just node_id (§5.2, v1.3 — never mistake a restarted
  same-name process for the owner own.json points at)

### 7.3 Placement = demand-driven first-come

An ownerless cell is taken, via the own.json CAS, by "the first node to
receive a request or alarm for it." No entity makes placement decisions.
The cost is imbalance (→ 7.4).

### 7.4 `release(cell)` — one mechanism, four triggers

Rebalancing (load publication after node addition + overloaded nodes
letting go) / memory pressure / deploy draining / scale-to-zero
(linger=0) are **all implemented as the same release operation with
different triggers**. Building them as separate features creates four
paths × races. Load publication rides on the node's own lease record (no
new object kind). Only the release policy (what to let go, when) remains
open (§12).

### 7.5 Shrinking, failures, and thundering herds

Node removal = lease expiry = the path of §5.5. Because revival is
demand-driven, takeover herds are structurally absent. **The exception
is alarms** (scheduled wakes can cluster at the same instant) — keep the
wake-scan cost within the cost formula of §7.7
(O(due + pending + unresolved + retained), unified in v1.7.1) and apply
activation rate limits.

### 7.6 Scale range and partitioning

State the intended range explicitly: 1–100 nodes and 10^4–10^6 cells per
durability domain (= one bucket). Beyond that, partition buckets (by
region/tenant). A cell can only run where its state lives — **acquiring
a cell outside its home bucket is a correctness bug** (it silently
creates a second, empty cell).

### 7.7 Alarm discovery — the derived wake index (added in v1.1)

Alarm mutations are part of the commit domain (§3.3) and authoritative,
but "how to find due alarms among 10^5–10^6 hibernated cells" is an
independent subsystem. v1.0 wrote only the goal "keep the scan O(due)"
(Revisions #6). The design:

- **Authoritative**: the alarm state inside object state — due time, the
  generation as a logical attempt number, and the **alarm_token** (in
  the cell's SQLite, durable via CommitRecords)
- **alarm_token (v1.3 — P0 fix)**: an attempt-unique identifier never
  reused across commit attempts.
  `H(object_incarnation, owner_epoch, target_txid,
  alarm_mutation_ordinal, exact_due_time)`, or a 128-bit unique ID per
  attempt. **v1.2's generation matching was wrong** (Revisions v1.3 #1):
  as long as the generation is a monotonic counter inside SQLite,
  **uncommitted values get reused** (head CAS fails → rebuild → the same
  number is issued again), so an orphan entry can match a later
  authoritative generation and fire early. The rule: **a monotonic
  counter is only monotonic once committed** — identifiers that leave
  the process at precommit time must be attempt-unique
- **The derived index**:
  `wake/<time-bucket>/<cell>/<incarnation>/<alarm_token>` — immutable
  entries. Duplicates/staleness tolerated. The wake-time check is
  `current.token == entry.token AND current.exact_due == entry.exact_due
  AND current.due <= now` — the handler starts only when all hold
- **Index durability is guaranteed by precommit PUT (v1.2)**:

  ```text
  1. PUT CommitRecord (data)            \ both unconditional & immutable
  2. PUT wake/<t>/<cell>/<inc>/<token>  /  -> can be issued in parallel
  3. CAS head (after 1 and 2 complete)
  4. release the gate
  ```

  "A head commit containing token T succeeds ⇒ entry T is durable"
  (invariant 14, strengthened to token basis in v1.3). Orphans (2
  succeeded, 3 failed) are harmless via token mismatch. 1 and 2 are
  parallel PUTs, so the latency increase is near zero. v1.1's "guarantee
  it via the outbox" was wrong due to circular dependency (Revisions
  v1.2 #1)
- **The scheduler protocol (v1.3; two liveness races fixed in v1.4)**:
  - **Late inserts**: alarms with due ≤ now are indexed into the
    **current open bucket**, not a past one. The waker rescans the
    current bucket + a bounded lookback each tick
  - **Bucket close has three states (v1.4 — P0 fix)**: entries and the
    watermark are separate objects, so a TOCTOU exists ("judged open →
    final scan → close → PUT lands") and v1.3's "no inserts into closed
    buckets" was underivable. The fix:

    ```text
    bucket states: OPEN -> CLOSING -> CLOSED (CAS transitions)

    Producer: 1) read the open bucket G  2) PUT wake/G/token
              3) re-read G's state AFTER the PUT
        OPEN            -> proceed to the head CAS
        CLOSING/CLOSED  -> duplicate-PUT the same token into the current
                           open bucket -> 3)  (duplicates are harmless —
                           token matching absorbs them)
    Waker:    CAS to CLOSING -> final scan -> CAS to CLOSED
              (only this ordering is required)
    ```

    Recheck-after-PUT guarantees the entry is **visible** at the final
    scan. **But that alone does not make close safe (v1.5 — P0 fix)**:
    at the final scan the entry may still be a precommit orphan (head
    not yet CAS'd) — "PUT → recheck (OPEN) → CLOSING → final scan
    (uncommitted, no-op as orphan) → CLOSED → **head CAS succeeds**"
    strands an authoritative work's token in a CLOSED bucket. v1.4
    proved LIST visibility while believing it had proved continued
    discoverability. A post-head-CAS recheck cannot fix it either (crash
    right after the CAS)
  - **The CLOSED transition requires drain/migration (v1.5)**: during
    CLOSING the waker **classifies and disposes every token**; only when
    all are "terminal/provably stale" or "migration certified (below)"
    may it CAS to CLOSED:

    ```text
    token class (CLOSING drain)            disposition
    ────────────────────────────────────── ────────────────────────────
    authoritative and terminal/stale        reclaim (GC)
    authoritative and pending               migrate (re-PUT) to the
      (READY / CLAIMED / RETRY)             current open bucket
    precommit, head still at the            migrate (may be in-flight;
      candidate's basis ETag                if it commits it is found at
                                            the destination)
    precommit, head moved off the basis     reclaim — ★a time-free
                                            determination: the candidate's
                                            head CAS is an If-Match
                                            against a specific
                                            predecessor ETag, so once
                                            head moves it can never
                                            succeed
    ```

    The ★determination is possible without time because the
    linearization point is concentrated at one place (head) — "a future
    that can no longer happen" is provable with one GET. **Safety
    (invariant 14) needs no timing assumptions; only close/GC liveness
    depends on partial synchrony.** This table is the **definition** of
    the classes; the **procedure** that establishes a class is the
    snapshot-consistent classify below (v1.7) — an implementation that
    lines up independent reads does not realize this table correctly
  - **Migration certified (v1.6 — P0 fix)**: v1.5's "migrate to the open
    bucket" carried the same race as v1.4 against the **destination
    closing concurrently** (the PUT lands after the destination's final
    scan → both buckets CLOSED with zero discoverable tokens). Fix:

    ```text
    migrate(T):
      loop:
        D = current open bucket
        PUT wake/D/T
        GET D.state
          OPEN            -> migration certified. done
          CLOSING/CLOSED  -> loop (re-PUT into the next open bucket)
    ```

    The source bucket may go CLOSED only when every token is
    "terminal/provably stale" or "**migration certified**."
    **The general rule (v1.6)**: a PUT into a closable bucket, by any
    writer (producer or migrator), counts as established
    (= discoverable) **only after observing OPEN post-PUT**. The v1.4
    producer discipline and this migration discipline are two
    applications of this one rule — re-inventing the rule per call site
    was the root cause of the v1.5 miss
  - **Reclaim is a snapshot-consistent decision (v1.7 — P0 fix)**:
    v1.6's "check state first" ordering had a race where the candidate's
    head CAS lands **between** the state read and the head read (observe
    state-absent → candidate commits → observe moved head → rule 3
    **wrongly reclaims a committed pending work**). Plugging v1.5's
    head-first hole by inverting the order created the opposite hole —
    what is needed is not an order but **binding state and head to the
    same frontier** (composing two independently linearizable reads does
    not yield a linearizable composite read):

    ```text
    classify(T):
      H = GET head
      if H.identity == T.expected_head.identity:
        migrate(T)          // the candidate can still commit
      else:
        S = S(H)            // authoritative state exactly at H
        if W is nonterminal in S -> migrate(T)
        else                     -> reclaim(T)   // settled
      fetch failures / epoch changes etc. (ambiguous) -> safe side = migrate
    ```

    Argument: the moment H ≠ expected is observed, the candidate can
    never commit after H (basis expired). If the candidate committed at
    or before H, W appears in S(H); if it never committed, W never will
    — **one snapshot S(H) completes the decision; re-checking later head
    advances is unnecessary.** Two ways to obtain S(H):
    (a) **restore from the bucket up to H and evaluate** — state derives
    from the commit chain, so "exactly at H" is well-defined (a dividend
    of the event-sourced design; with mutable state in a separate store
    this option would not exist)
    (b) **a serialized RPC to the current owner**
    `ClassifyWakeToken(T) -> { observed_head_identity, work_state }` —
    executed inside the input gate, binding head identity and work state
    to one local snapshot; owner/epoch/incarnation changes are treated
    as ambiguous → migrate.
    **Lining up independent state GETs and head GETs (in either order)
    is not a fix.** The tempting patch "if head == candidate then
    migrate" is also insufficient — further commits after the
    candidate's still require S(H)
  - **The entry body carries the decision material (v1.6)**: the ★ and
    classify decisions need the basis and candidate identifiable from
    the entry itself. Besides the wake_token (the key), the entry body
    carries `expected_head { incarnation, epoch, base_head_revision,
    base_txid, base_commit_hash, provider_version }` and
    `candidate_head { target_head_revision = base + 1, target_txid,
    commit_object_key, commit_hash }` (v1.7.1: head_revision propagated
    as the primary identity), with comparisons using the **monotonic
    head body identity (head_revision)**, not just ETags (consistent
    with the S3 ABA countermeasures of §5.8)
  - **Permanent orphans are cleaned up by the owner (v1.6)**: v1.5's
    "settles on the next commit or lease expiry + takeover" was false —
    in the execution where only the turn dies before the head CAS, **the
    node stays healthy renewing its lease**, and no traffic ever reaches
    the cell again, the orphan migrates forever as "maybe in-flight"
    (safety intact, but cost degrades to
    O(due + pending + unresolved precommit + retained stale)). Fix:
    **when an aborted turn left precommit entries, the runtime writes a
    no-op head advance** (added to the kill-and-rebuild path of §6.2.1).
    **Unified onto the no-op head CAS in v1.7**: it contends on the same
    expected head as the candidate, so one CAS arbitrates (candidate
    first → the no-op 412s and the work is authoritative / no-op first →
    the candidate 412s and the token becomes provably stale; ambiguous
    goes through the usual readback table of §6.2). **A standalone abort
    tombstone is not a reclaim proof** — v1.6's presentation of it as an
    equal alternative was wrong: there is no atomicity across objects,
    and a candidate CAS can succeed after the tombstone PUT (a missed
    application of §5.4's "one decision goes through one object").
    Tombstones are demoted to audit data for the head-advancing CAS.
    **The head schema for no-ops (v1.7)**: head carries the monotonic
    **`head_revision`** independent of the SQLite data frontier
    (overwriting with the same txid and body would reintroduce ETag ABA
    and restore-chain ambiguity / an empty-CommitRecord approach forces
    restore to handle no-op records / self-takeover per abort costs a
    seal + fresh prefix each time). Once head moves, the next drain's
    classify settles it. If the owner died too, the takeover's head
    transition plays the same role. Reconciliation is demoted to a
    backstop. Track unresolved counts and dwell times as metrics;
    require a self-takeover above thresholds
  - **Watermark**: CLOSED buckets leave the scan set (bounding scan cost
    — steady-state target O(due + pending + unresolved + retained), with
    unresolved/retained kept bounded by owner cleanup and GC; unified
    with the cost formula in v1.7.1). GC also only after CLOSED
  - **Deletion happens after completion (v1.4 — P0 fix)**: with v1.3's
    "delete after the claim is durable," a crash between deletion and
    handler start/completion leaves **the claim in place with no event
    left to wake the cell**. The work-state machine:

    ```text
    READY -> CLAIMED(attempt_id, deadline) -> COMPLETED / RESCHEDULED / RETRY
    ```

    **Two-layer clarification (v1.5)**: this state machine belongs to
    **the cell's authoritative SQLite state**. A wake entry is merely an
    immutable discovery token and is **never CAS-updated** — v1.4's
    phrase "the entry's state machine" invited a design with mutable
    wake objects. Entries are not deleted until **the completion commit
    (COMPLETED / terminal failure)**. An implementation that wants to
    delete at claim time must have the claim commit itself precommit the
    next retry token. A CLAIMED past its deadline is re-discovered as
    RETRY. Outbox likewise: never delete at dispatch start / delete
    after the provider ACK or terminal failure is durably recorded /
    ambiguous results keep the token with a retry deadline
  - **The waker's position (v1.3 correction)**: safety does not depend
    on the waker (multiple wakers are harmless; the own CAS arbitrates).
    But **alarm-delivery liveness requires at least one fair waker** —
    "advisory" describes safety, not an exemption from liveness
- **The general outbox unifies onto the same machinery (v1.3)**: an
  external-effect outbox has the same circularity as alarms (it cannot
  create its own drain trigger). Therefore **a commit containing outbox
  records places a `kind=outbox` wake entry (same token rules) in the
  same precommit**, unifying delivery liveness onto the wake index. A
  configuration that declines this must explicitly weaken the contract
  to "the outbox is retry material for the next activation; autonomous
  eventual delivery is not guaranteed." **The implementation unit is an
  M0 decision (v1.4)**: "1 effect = 1 entry" (simple, but N effects mean
  N precommit PUTs) vs "1 commit = 1 drain entry" (cheap, but the
  drain-token-to-pending-set correspondence must be defined). The token
  generalizes to a shared concept over alarms/outbox:

  ```text
  wake_token { kind, cell_id, object_incarnation, owner_epoch,
               target_txid, mutation_ordinal, work_id, due_or_retry_at }
  ```

  (alarm_token is the kind=alarm specialization.) **The first choice is
  "1 commit = 1 drain entry" (v1.5)**: drain the authoritative outbox
  set and dedupe individual effects by stable effect ID. Fix, in M0, a
  schema under which invariant 14 holds for both shapes, so a
  per-effect-entry extension remains possible for the case where one
  effect has a distant retry time
- Reconciliation (a low-frequency sampling scan) is **defense in depth**
  (insurance against provider-side loss), not the basis of any guarantee
- **Tier 2 needs a separate design (M5 scope)**: if relay acks alone
  finalize alarm commits, the waker cannot see alarms not yet archived
  to the bucket. Candidates: keep the gate closed until the index PUT
  for alarm mutations only / relays also hold and enumerate the wake
  index / a scheduler that always drains the relay log
- Placement: the semantics (alarms in the commit domain + token
  matching) are M0; the bucket implementation of the index + waker +
  watermark/GC + repair job are M2 (§11)

## 8. Storage engine and change capture

### 8.1 The engine is in-process SQLite

Bundled as an in-process library (the reference implementation uses
rusqlite with the bundled feature). This preserves both the
"world's-most-tested" trust and compatibility with arbitrary user SQL.

### 8.2 Change capture always happens in-process (the single most important decision)

The measured harms of an external process tailing the filesystem (the
litestream-sidecar shape), from the reference implementation:

- ~2.5MB RSS per database → active density becomes replication-bound
- an external `wal_checkpoint(TRUNCATE)` silently loses data
- bulk directory deletion drops fsnotify events, leaks registrations,
  and the log lines are unreliable
- and decisively, §10: **it sits outside the verification boundary** (no
  faults can be injected into the byte path, making restore correctness
  — the scariest part — the least testable)

Going in-process puts everything from SQLite's page writes to the
witness's fsync into one deterministic causal chain.

### 8.3 The CommitRecord — the single unit flowing through the durability layer

```text
CommitRecord {
  cell_id, object_incarnation, owner_epoch,
  origin: { node_id, node_incarnation, activation_id, turn_id },
  base_txid -> target_txid,
  pages: [(page_no, bytes)],      // changed SQLite pages
  alarm_mutations, dedupe_receipts, outbox_records,  // the commit domain, S3.3
  checksum,
}
```

The same record goes to the bucket and to relays (its shape does not
change when tiers are swapped). Being pure data, encode→decode→apply is
directly property-testable and fuzzable.

**Generation propagation (v1.2)**: ObjectIncarnation is included in
**all** of own.json / head.json / CommitRecords / storage paths
(`cells/<id>/i<M>/commits/e<N>/` and `archive/ltx/`) / alarm tokens /
dedupe keys / outbox and effect IDs / snapshot metadata. Omit it
anywhere, and on delete → recreate-same-ID or restore, the old
incarnation's commits, alarms, dedupe receipts, and delayed completions
leak into the new object. Operation handles carry
`(cell_id, object_incarnation, owner_epoch, node_incarnation,
activation_id, turn_id, op_id)` (extended in v1.4); delayed-completion
rejection (invariant 12) checks **incarnation/epoch directly**, so it
does not depend on activation restarts even when OwnerEpoch advances via
self-takeover or config changes (§6.5). **The incarnation transition
protocol** (which CAS advances the incarnation on delete / restore /
fork, and when old heads, alarms, outboxes, and operations are fenced)
is a mandatory spec before starting M4 (§11, §12).

### 8.4 The capture mechanism — custom VFS / WAL-frame capture (decided in v1.8)

Through v1.7.1 this section was a four-way comparison, deliberately left
undecided until the M1 spike measured all four candidates under one
acceptance harness (differential oracle per §10.3 + a crash sweep at
every sync boundary per §11 M1). The measurement table and per-candidate
findings live in `docs/capture-spike.md` (regenerable; the reproduction
chain is documented there) — that table is the evidence base for this
decision.

**Decision: change capture is WAL-frame capture at a custom VFS, paired
with an in-process commit-boundary witness.**

| Candidate | Verdict | Deciding measurements (M1) |
|---|---|---|
| **custom VFS / WAL-frame capture** | **adopted** | zero divergences over the full workload matrix; zero violations in exhaustive every-boundary crash sweeps (3 fault modes, disk-level granularity); §8.3 Pages produced natively; record emission aligned with the sync that makes the commit durable; 322 LoC, no `unsafe` |
| libSQL virtual WAL | rejected (as a dependency, today) | the seam shape is the best of the four (`insert_frames`: per-frame, commit-flagged, db-size included) and cross-engine replay held on the runner's tape (WAL-only, incremental blob writes skipped — declared gaps; its cells are not directly comparable to the in-process rows) — but `libsql-sys` hardcodes page_size 4096 (upstream TODO), cannot link beside bundled-SQLite users (duplicate symbols force process isolation), and is effectively an internal API of sqld (sparse documentation, evolving) |
| commit/preupdate hooks | rejected | v1.7.1's estimate "a full replay format must be built" was confirmed and itemized (DDL invisible to preupdate → `trace_v2` fn-pointer side channel; no savepoint-rollback signal → phantom ops, measured through to replay failure; schema-lifecycle ordering); emits at commit *intent*, so there is no durability signal to align an ack to |
| session changesets | rejected | leanest (161 LoC) and the only logical candidate that is savepoint-correct (net diff) — but PK-less tables are silently untracked (measured), unacceptable against a product contract of arbitrary user SQL (§8.1); still needs the DDL side channel and a logical→Pages transformation |

Why this follows from §2.2's ordering:

1. **Verifiability (priority 1)**: the VFS row is the only unconditional
   one — no KnownGap divergences, the finest fault granularity
   (disk-level; the libSQL sweep runs at the coarser Wal-trait
   boundary), and "emitted ⇒ durable" held at every crash boundary in
   both journal modes **within the declared fault contract** (§10.6):
   under lying fsyncs durability guarantees do not exist for SQLite
   itself, and the M1 harness *classifies* those outcomes (it reproduced
   SQLite's own documented corruption behavior) rather than asserting
   them away — the implication is claimed under the non-lying
   contract. The logical candidates concentrate risk exactly
   where §11 names M1's characteristic risk — the transformation
   breaking transaction semantics. M1's review produced a concrete
   itemization of that surface (DDL ordering, trigger lifecycle under
   auto-drop, generated/hidden columns, identifier parsing) and it is a
   *permanent* surface: it grows with SQLite's SQL, not with our
   protocol. Pages replay has no such surface.
2. **Density (priority 2) — the honest cost**: ~12× the captured bytes
   of the logical candidates on the M1 workload; VACUUM produces a
   near-whole-file record (measured max 184 KB at page 4096). Accepted
   because density's binding constraint is the *hibernated* footprint
   (§2.2: hibernated ≈ bucket bytes), which the LTX cold path bounds by
   compaction (§8.5, M4); the hot-path byte cost is a measured M2 input
   (bytes/PUT → group-commit parameters; the §11 measurement-gate
   table), not a structural regression. The logical candidates' 1/12
   byte discount is bought with precisely the replay-format surface
   priority 1 forbids.
3. **Simplicity and portability (priorities 3–4)**: in-process, one
   capture dependency, zero `unsafe`, both journal modes supported, and
   the engine stays exactly rusqlite-bundled SQLite. Adopting the
   virtual WAL would make the production engine libsql-sys's build —
   §8.6 already rejects changing the DO-compatibility denominator.

The v1.7.1 meta-signal ("libSQL went out of its way to add a virtual
WAL") resolved as corroboration of the **seam**, not of the dependency:
the spike confirmed that frames-at-the-WAL-boundary is the right
interception point, and that a custom VFS reaches the same point without
inheriting the crate's immaturity.

**The proven limit, and the commit-boundary witness.** The one limit M1
*proved* rather than assumed (candidate alternatives were implemented
and empirically refuted — see the spike report and the M1 review
record): SQLite may pad the WAL to a sector boundary by appending a
valid duplicate of the commit frame, and the information distinguishing
"padding copy" from "a genuinely identical adjacent commit" lives in the
wal-index (`mxFrame`), which is invisible from the VFS seam; under the
pinned `locking_mode=EXCLUSIVE` (single-connection cells — a pin whose
normative statement is under Production pins below) the wal-index is
heap-backed, so its *memory* cannot be co-read either.
Content-identity normalization alone is also not a sufficient contract:
the CommitRecord envelope carries turn/origin, alarm, dedupe, and
outbox data (§3.3, §8.3), so **logical-commit cardinality is
semantic**, not a representation detail. Resolution: the capture layer
pairs the VFS with an **engine-level commit-boundary witness**. The
primary candidate is **`sqlite3_wal_hook`** — a supported callback that
fires *after* each successful WAL-mode commit, once per modified
database — a single signal per commit under the one-database pin below
(the heap-backed wal-index makes the memory unreadable, not this
callback unavailable) — and carries the current WAL frame count:
precisely the
wal-index-derived boundary information M1 proved missing at the VFS
seam, exported through a supported channel. `sqlite3_commit_hook` is
the secondary signal only — it fires *before* commit phase one (an
intent signal), so it can serve as a cross-check but never as the
bracket. Either way the hook is a *boundary signal only*: none of the
M1 hook candidate's costs apply (no row capture, no replay format;
durability alignment stays with the VFS, which observes the syncs).
The composition is new design, not something M1 measured — so it is
pinned as an executable M2 gate (§11), which also pins the behaviors
this document deliberately does not guess at: whether the reported
frame count lands before or after padding copies, the process-crash
failpoints in the post-sync pairing window (§11), and the
autocheckpoint interaction — **in both directions**: registering a `wal_hook`
displaces the autocheckpoint callback (acceptable only because
checkpoint scheduling belongs to the capture layer), and inversely
`PRAGMA wal_autocheckpoint` calls `sqlite3_wal_autocheckpoint()`,
which would register autocheckpoint's own hook **over the witness** —
user SQL silently removing the load-bearing signal. The
pin-preserving SQL policy below therefore denies that PRAGMA, and the
M2 gate verifies the witness is still registered after the denial.
The M1 content-identity normalization is retained as a cross-check.

**Commit occurrence is defined at the WAL boundary, not by the SQL API
result** (PR #2 review). `sqlite3_wal_hook` runs *after* the commit:
if the callback — or anything downstream of it (frame-count pairing,
record formation, handoff to the durability layer) — fails, SQLite
reports an error on the statement **but the commit has still
occurred** and is durable in the local WAL (reproduced on SQLite
3.53.1 in the PR #2 review: the hook returned an error, the statement
errored, the row stayed visible). Such a failure is therefore *not* a
zero-record commit, and it must never surface as an SQL error the
cell can catch and outlive: a later record formed from local pages
would silently contain the omitted commit, breaking replay and
envelope binding. The rule is **poison-and-kill**: on any post-commit
witness/pairing/handoff failure the capture layer poisons the
activation before user code resumes — no output releases, no read or
further transaction serves from the contaminated image (the input
gate, §6.2.1) — then the activation is killed, the local image
discarded, state rebuilt from the prior durable frontier, and the
turn redelivered. This invents no machinery: it is the kill-and-
rebuild discipline already imposed by §6.2.1 and invariant 13 (as
generalized above); a witness failure is simply one more non-clean
stop. The pre-commit cross-check behaves differently by construction:
`sqlite3_commit_hook` returning nonzero converts the commit into a
rollback — genuinely zero-record. The distinction is normative:
**pre-commit abort = rollback = no record; post-commit failure =
commit exists = poison-and-kill.**

**Production pins.** Cells run `journal_mode=WAL`,
`locking_mode=EXCLUSIVE`, `synchronous=EXTRA`, and a single connection
— **this paragraph is the normative statement of the one-connection
pin**: the cell runtime owns the sole connection to the cell database
(§9.1's isolate-plus-private-SQLite shape and §9.3's owned-concurrency
discipline are the surrounding structure, not the contract). This is
the configuration the spike swept exhaustively — and
**exactly one database: `ATTACH` is outside the cell SQL contract**
(authorizer-enforced; consistent with the DO class contract, which
exposes no filesystem namespace to user SQL). The one-database pin is
load-bearing for the witness: with attached databases,
`sqlite3_wal_hook` fires once per modified database in a transaction,
which would break "one signal per countable commit"; excluding
`ATTACH` removes that case, and the authorizer enforcement is itself
part of the M2 gate (§11). The pins generalize into a
**pin-preserving SQL policy**: every SQL-reachable mutation of a
production pin is denied (authorizer `SQLITE_PRAGMA` denial or runtime
interception — the mechanism is pinned in M2), because at least one
such mutation is load-bearing, not hygienic — `PRAGMA
wal_autocheckpoint` would overwrite the commit-boundary witness (the
paragraph above). `VACUUM` required its own resolution (PR #2 review,
probed against the exact bundled SQLite 3.53.2): plain `VACUUM` is
implemented via an internal `ATTACH` that goes through the normal
authorizer — denying `SQLITE_ATTACH` fails `VACUUM` with
`SQLITE_AUTH` — and the internal attach's authorizer-visible tuple
(`SQLITE_ATTACH`, empty filename, null context) is
**indistinguishable from user SQL `ATTACH ''`**, so no allowlist can
admit one without the other (an earlier draft claimed an authorizer
bypass; the probe refuted it). Resolution: **plain `VACUUM` leaves
the user SQL contract and becomes a runtime-owned maintenance
operation** — consistent with the design's existing posture that
checkpoint scheduling belongs to the capture layer and concurrency is
owned (§9.3). The window mechanism must not be a duration-wide grant:
a permission scoped to "while `sqlite3_step(VACUUM)` runs" is ambient
to any nested SQL entered by callbacks during that step — reproduced
in the PR #2 review on the exact bundled 3.53.2, where an indexed
custom collation re-entered the connection mid-`VACUUM` and slipped
`ATTACH ''` through the open window; a second probe then preempted a
naive first-match permit from a `SQLITE_TRACE_STMT` callback, which
runs at statement start *before* the internal attach — the attacker
consumed the permit, `VACUUM`'s legitimate attach was denied, and the
attacker database stayed attached. Three rules close it — and the
rest of this subsection through rule (c) is **the M2
implementation-requirements block**: accumulated and adversarially
probed through PR #2 review rounds 4–11, normative for the
production capture component, and dischargeable only by the §11
gate. A prose review can check these rules' mutual consistency, not
their sufficiency — that is what the gate's regression families
exist for — so further findings at this altitude (implementation
mechanics of the pinned mechanism) are filed against the M2
implementation and its gate, per the scope line in the review
record; contract- or invariant-level errors in this document remain
review blockers as always.
(a) **an SQLite-ABI trampoline as the enforceable confinement
boundary**: SQLite's callback ABI hands the connection to callbacks
by construction — the witness receives `sqlite3*` directly, trace
callbacks can recover it from `sqlite3_stmt*` via
`sqlite3_db_handle()`, SQL functions via
`sqlite3_context_db_handle()`, and `SQLITE_TRACE_CLOSE` /
`sqlite3_collation_needed` receive it outright — so "callbacks cannot
reach the handle" is unenforceable at the ABI and is *not* the
claim. Instead, every registered callback and destructor — the
witness, the pre-commit cross-check, the authorizer, trace
(STMT/PROFILE/ROW/CLOSE), progress, busy, `collation_needed`,
function/collation callbacks and their `xDestroy`/auxdata
destructors, and VFS hooks — enters through a minimal trampoline
that (i) advances the authorizer-visible callback-depth guard
*before* any callback logic runs and restores it via scoped cleanup
on every exit path, and (ii) is the only code that may receive or
derive the raw handle: the handle, statement, context, and
handle-bearing registration state never cross the trampoline's API
boundary, enforced statically. The guard state lives in a **stable
sidecar whose lifetime brackets the connection's true extent, not
the wrapper's**: allocated *before* `sqlite3_open*()` (VFS callbacks
receive `sqlite3_file*`, not `sqlite3*`, and `xOpen` runs before the
caller even holds the handle), propagated into every VFS file and
registration userdata (function/collation `xDestroy` receives only
its `void*`, and under `sqlite3_close_v2()` it can run *after* close
returns, when the last statement finalizes; `SQLITE_TRACE_CLOSE` can
fire before an ordinary close returns `SQLITE_BUSY`), and retained
until SQLite's final zombie/resource destruction. Identity and
release are mechanisms, not timing: each open registers a **uniquely
named per-open proxy VFS** carrying that open's sidecar — `xOpen`
receives no per-open connection argument, so concurrent
`sqlite3_open*()` calls are distinguished by which proxy they route
through, never by allocation order — and the sidecar is
**reference-counted** by every VFS file and registration userdata,
with a final-destruction sentinel making the last release
observable — and **the SQLite VFS registry holds its own explicit
reference**: `sqlite3_vfs_register()` hands SQLite a raw pointer
that participates in no refcount, so `sqlite3_vfs_unregister()` must
complete — synchronized against concurrent VFS name lookup and open
— *before* the final drop (unregistering at wrapper close is too
early: failed-open handles and `close_v2` zombies still route
through the proxy). The enumerated cleanup paths: open failure with
a null handle; open failure that still returns a handle (it must be
closed before VFS state is released); repeated `SQLITE_BUSY` close;
and `close_v2` zombie destruction. Every trampoline is additionally
**no-unwind at the C ABI boundary**: a panic/exception in callback
logic is caught inside the trampoline, depth is restored, the
connection is poisoned — a callback failure is a witness-layer
failure, so this reduces to the poison-and-kill rule above — and the
callback-family-specific failure result is returned; unwinding
through SQLite frames is never a recovery path, and executor unlock
and permit disarm are panic-safe. Catching the panic is not by
itself enforcement: `xDestroy`, auxdata destructors,
`collation_needed`, and `xShmBarrier` return void, and a collation
comparator has no error channel — SQLite continues and can report
success after the trampoline set poison. Poison is therefore
**lock-free sidecar state, settable while callback/TLS context is
active**, and every enclosing path — open, prepare, step, finalize,
close — performs a **mandatory post-ABI poison check** before
exposing rows, acknowledging writes, treating a close as clean, or
releasing any output; pre-open failures use the same sidecar, and
the deferred kill never reacquires the held executor lock. (The cell
SQL surface can register none of these; the PR #2 probes registered
them from the harness, which is exactly why the boundary must be
enforceable code, not "our callbacks don't do that.")
(b) **The guard is a depth counter with prior-depth semantics,
owned by the connection** — a boolean would self-deny: the
authorizer is itself one of the guarded callbacks, so on its own
entry it would see the guard set by its own trampoline frame and
reject `VACUUM`'s legitimate internal attach. Each trampoline entry
captures `prior_depth` before incrementing; the authorizer permits
the armed single-use internal attach only when its own
`prior_depth == 0` — SQLite invoked it from the statement the
runtime is stepping, with no callback frame beneath — while SQL
entering from any other callback reaches the authorizer with
`prior_depth > 0` and is denied. The counter is **per cell
connection, never process-global or thread-local**: a runtime
process hosts many cell connections (§7.1, §9.1), so shared depth
state would let an unrelated callback on connection B falsely deny
connection A's legitimate internal attach. (c) **The capability's authentication is negative**: a
first-match permit cannot tell SQLite's internal vacuum attach from
an attacker's identical tuple (the round-3 indistinguishability), so
the design does not authenticate the consumer positively — it makes
the permit consumable only under (a) and (b), which guarantee no
other SQL can be running on the connection while it is armed. That
guarantee needs one more piece beyond callback depth: a
**sole-executor critical section on the connection**. Every
raw-handle entry goes through the runtime's single SQL executor, and
validation → arm → step → disarm is one critical section of it —
`SQLITE_OPEN_FULLMUTEX` serializes SQLite's core, but the
wrapper-side gaps (after arm, before `sqlite3_step()` takes the
mutex; after step returns, before disarm) are outside any SQLite
mutex, and a second same-handle caller in those gaps would present
`prior_depth == 0`. The executor lock, not the mutex, closes them —
and it is deadlock-free by one companion rule: **executor entry from
callback context is forbidden, failing fast before lock
acquisition**. The outer `sqlite3_step()` holds the lock while
SQLite invokes callbacks synchronously, so nested SQL that tried to
take it would self-deadlock before any guard could reject it;
instead, entry is rejected on **callback-origin evidence that
propagates through executor dispatch** — not thread-local state
alone, which a callback defeats by synchronously handing
executor-capable work to another thread and waiting (the worker
carries no TLS marker and blocks on the very lock the callback's
step holds, recreating self-deadlock and A↔B ABBA through handoff).
The origin token travels with dispatched work and is rejected before
locking; stated equivalently as the normative rule, **callbacks
never synchronously wait on executor-capable work, on any thread**.
No executor lock is ever requested from inside — or downstream of —
any trampoline frame, on any connection; the per-connection depth
guard remains as defense in depth at the authorizer.
The permit is likewise **connection-owned state, bound to (connection,
exact prepared statement, step invocation)** — process-global
capability state would let direct SQL on another cell connection
consume this connection's armed token at that connection's own
`prior_depth == 0`. It is armed for a parser-verified
single-statement plain `VACUUM` (never `INTO`, never inside a
batch), consumed once, and disarmed on every success/error/unwind
path — the same single-use compare-and-consume shape as §6.8's
egress certificates. User SQL can never arm it. The capture matrix keeps its `VACUUM` coverage (the
runtime issues it); `VACUUM INTO` — a filesystem write — stays
denied; and the adversarial M2 gate proves the window does not leak
(§11).
DELETE-mode capture was proven in M1 (it is evidence that the seam
generalizes, and it hardens the harness) but is not a production path.
`synchronous=NORMAL` (checkpoint-relative durability) and
multi-connection / shm-backed WAL stay outside the contract (§12).

**Who owns the capture layer's own durability and recovery** (the M1
review's central follow-up question): nobody — by construction there is
nothing left to own. M1's durable capture sink (`capture.log`) and
cold-attach reconciliation existed to make "emitted ⇒ durable"
*checkable at every sync boundary in a harness*; they are harness
machinery, not product components. In production the capture layer's
contract is one-way — form the CommitRecord and hand it to the
durability layer — and the durable sink is **the tier's witness set**
(§6.5): under Tier 1 (the default) the bucket PUT itself (§6.2 step 3);
under Tier 2 the relay write quorum, with the bucket as async archive
and takeover collecting from the old epoch's recovery quorum before
opening (§6.6, invariant 4); under Tier 0 the local store as witness #0
(M1's DurableSink is that path's prototype). In every tier "capture" is
deliberately a non-durable frontier stage (§3.2), and the output gate is
what holds outputs across the gap. Recovery follows invariant 13,
which v1.8 generalizes for exactly this purpose (§6.2.1, §10.5):
v1.7.1 stated the rebuild rule for *fenced* activations; the same rule
now covers any non-clean activation stop — an activation that did not
hibernate cleanly rebuilds from the durable frontier — **a tier-defined
notion**: the bucket frontier under Tier 1; under Tier 2 what
collection-and-seal from the old epoch's recovery quorum establishes,
so acked-but-unarchived state is recovered by collection, never by
re-reading a local WAL. Tier 2 adds one discipline to make that
unconditional across restart paths: a non-clean activation restart
re-opens only through an epoch transition — self-takeover with
OwnerEpoch++, which §6.5 already designates as the provisional default
for same-owner transitions precisely because it reuses the takeover
machinery's collect → seal → switch — so collection is always fenced
by a seal and a dead activation's late relay writes cannot land behind
the recovered frontier. The detailed relay protocol remains M5's
deliverable (§11); the v1.8 commitment is only the capture-layer half
of the contract: no re-emission, in any tier. The local WAL being ahead of the durable
frontier after a crash — the hazard M1's cold-attach reconciliation
handled — is resolved by **discarding the lead**, which is correct in
every tier because the gate guarantees nothing beyond the tier's
durable frontier was ever acked (Tier 2 acks require the relay quorum,
and that quorum is exactly what collection recovers). Consequently the
production capture layer has **no cold-attach or re-emission path at
all**: attach always begins on a freshly restored, quiesced image whose
frontier equals the durable frontier, and the hibernation precondition
(gate open + the bucket holds this epoch's data, §3.4/§9.1) makes the
warm path equally clean.

**Matrix carry-forward.** The cases M1's review discovered outside the
original workload matrix join the standing acceptance matrix from M2 on
— they harden the differential oracle and the canonical-dump spec even
where Pages replay makes them trivially correct: generated columns
(VIRTUAL and STORED), `ROLLBACK TO` interleaved with DDL, trigger
lifecycle under `DROP TABLE` auto-drop, quoted / `IF EXISTS` /
schema-qualified identifiers, incremental blob I/O, and the monotonic
state witness that makes state-membership oracles sound (M1 review
round 3).

### 8.5 LTX is the cold-path format

The hot path (up to the response) completes when the CommitRecord
reaches the witnesses; conversion and compaction into LTX (a page-delta
archive format with an open spec) happens in the background. **Hot
objects use the CommitRecord codec (`commits/`); cold uses LTX
(`archive/ltx/`) — both the paths and the formats are split** (v1.3,
§5.1; a background projection folds commits → LTX). Uses: snapshots /
increments / **PITR** / **fork** / offline inspection / GC of old epochs
/ recovery drills. Format compatibility and tool (litestream CLI)
compatibility are different things — state the guaranteed scope, and
claim compatibility only if cross-tool restores run in CI.

### 8.6 Rejected engine alternatives

Full libSQL adoption / Turso Database (the Rust rewrite) / Postgres all
change the denominator of DO compatibility (real SQLite semantics), so
none is adopted today. That swapping the engine changes nothing in
§3–§7 is itself a sanity check that the abstraction is cut correctly.

## 9. The execution layer

### 9.1 A cell = an isolate + private SQLite; hibernation = eviction

A live V8 heap cannot be snapshotted. Hibernation = discard the isolate;
state stays in SQLite (and the bucket). Reference-implementation
measurements: **active ≈ RAM/3MB** (isolate + thread + connection + db);
hibernated ≈ bucket bytes only. The active/hibernated split is the only
density lever. **Preconditions for hibernation**: the gate is not
closed, and the bucket holds this epoch's data (replica-verified)
(§3.4).

### 9.2 The wake hierarchy

| Tier | State | Target | Mechanism |
|---|---|---|---|
| hot | isolate live | ~0 | routing only |
| warm | hibernated on the same node | <5ms | context snapshot + local DB re-open (ActivationId++ only, zero bucket round trips — §5.2) |
| cool | ownerless, small DB | <150ms (<50ms Express-class) | own CAS + restore (measured 40–62ms for a 500-row DB) + boot |
| cold | ownerless, large DB | O(pages touched) | a lazy VFS reading the LTX page index (deferrable) |

Auxiliaries: sticky ownership (making warm the norm) / alarm pre-warming
(the scheduler knows the future) / WS connections stay in the gateway
while only the isolate is evicted.

### 9.3 Concurrency is owned

All async work belongs to a scope that can abort it (no
fire-and-forget). Ops only enqueue; the drive authority lies with a loop
owning a per-request JoinSet (the shape of the reference
implementation's async runtime). This discipline is for safety and is
simultaneously **the sim replacement point of §10.4**. Violating it
breaks concurrency safety and DST-ability at once, so it is stated as an
invariant.

### 9.4 The API compatibility posture

Not "own API + shim" but **the DO class contract itself as the API**
(gaining the ecosystem and conformance suites for free). Compatibility
is semantic, not syntactic — differing gate/serialization behavior turns
ported code into heisenbugs. Known honest differences are documented:
the default read strength (§6.8), the stash release condition, and the
failover lower bound (§5.7).

## 10. Verifiability — a consequence of the architecture

### 10.1 Seam choice is a design decision

DST capture boundaries come in three kinds: Io-level (convention-based,
leaky) / VM-level (structurally sealed, heavy, effectively commercial) /
domain-level (by construction, impossible to retrofit). A greenfield
design can choose domain-level from day one — this design's core
advantage. **Putting capture in an external process leaves only the
VM-level seam (Antithesis-class) for that part** (the decisive reason of
§8.2). "A deleted mechanism is a mechanism you never simulate" (§5.9) is
the same axis.

### 10.2 The map of inside/outside determinism

| Target | Position | Method |
|---|---|---|
| ownership / lease / epoch / takeover | **inside** | state machines + seed sweeps; exhaustive at small configs (§10.7) |
| gate / frontier / relay protocol | **inside** | same + taint tracking |
| CommitRecord codec / apply / LTX / compaction / restore | **inside** (pure functions) | property + fuzz + differential oracle vs real SQLite |
| **SQLite itself + capture** | **can be brought inside** | sim VFS (§10.3) |
| clocks / timers | inside | virtual clock |
| **V8 / JS execution** | **outside** (the only big one) | coroutine-ized at the op boundary (§10.4) |
| real providers | outside | check-bucket conformance + soak |

### 10.3 SQLite can be brought inside

The VFS is an official interface designed for replacement
(xOpen/xRead/xWrite/xSync/xLock/xRandomness). A test VFS injects "power
loss right after the Nth xSync," sector-granular torn writes, fsync
lies, and ENOSPC — the SQLite project itself does crash/power-loss
simulation this way. The **differential oracle** against real SQLite:
run the same build and the same SQL workload through (A) the standard
VFS → a reference DB and (B) the capture VFS → log → replay into a fresh
DB, then compare integrity_check / schema / canonical query results /
state hashes (DB-file byte equality is unsuitable as a sole oracle due
to free pages etc.).

### 10.4 Handling V8 — precisely

- JS computation is practically deterministic **on the same build and
  platform**. JIT/GC change only elapsed time; the paths that leak into
  the simulator are almost entirely the host boundary (ops). Randomness
  and time are already ops. However, Intl/ICU/locale/timezone,
  SharedArrayBuffer/Atomics (not exposed), engine version/architecture
  differences, and stack-overflow/resource limits need separate
  treatment (v1.1's "pure JS is deterministic" was too strong —
  Revisions v1.2 #7). Claim evidence in three tiers: (1) transcript
  exact replay of the pure core, (2) measured repeatability on a pinned
  V8/build/platform, (3) differentials across versions/architectures
- **The real trap is not V8 but the simulator reading the real clock**
  (Promise.race + setTimeout branches on measured time). Handler
  duration is modeled, never measured (as in FDB/TigerBeetle)
- Even with the op boundary intact, two **semantic** leaks remain:
  FinalizationRegistry/WeakRef (firing time unspecified → effectively
  banned or treated as divergence) and OOM (never observed, only
  injected as a fault). Build/platform differences (Intl/ICU,
  version/arch) fall under the three-tier scheme above (organized in
  v1.3)
- The reason to keep V8 outside is not principle but **speed (100–1000×
  vs scripted cells) and blast radius** (rare divergence destroys the
  ability to tell "bug or determinism leak")
- **The shape of the boundary = a coroutine yielding host calls**:

```text
trait CellRuntime {
  deliver(input)      -> CellStep   // fetch / alarm / ws
  resume(op_id, res)  -> CellStep
}
CellStep = HostCall(op) | Completed(resp) | Failed | Idle
```

- The production implementation = V8 (the op set maps to HostCall). The
  sim implementation = scripted cells (declaratively expressing
  slowness, infinite loops, throwing mid-write, hammering storage)
- **The two-speed harness**: fast (scripted cells, 10^6+ seeds, protocol
  bugs) + slow (real V8, 10^3, gate-JS-integration bugs). The slow side
  permanently runs the same-seed twice-run byte-compare meta-test,
  measuring that determinism itself holds

### 10.5 The division of verification labor, and the invariants

Division: pure functions → property/fuzz ⇔ protocol small configs →
exhaustive model checking ⇔ composition → DST (seed sweep → PCT) ⇔ real
providers → conformance ⇔ long duration → soak (the teacher of faults
you forgot to model).

Core invariants:

1. A write acked under epoch e had e current (zombies cannot ack)
2. Acked writes are never lost within the declared fault model (under
   every skew setting)
3. Successor uniqueness (split in v1.7.1 — no-op advances allow multiple
   head states in sequence on one txid):
   **DataInvariant**: each data predecessor has at most one committed
   data successor.
   **HeadInvariant**: each (cell, incarnation, head_revision) has at
   most one successor; head_revision forms a strict chain; target_txid
   is nondecreasing along it
4. Post-takeover state ⊇ everything acked in the old epoch (seal
   correctness)
5. write quorum ∩ recovery quorum ≠ ∅ (across reconfigurations)
6. No state-dependent output leaves before its commit is durable
   (checked via taint)
7. Writes into sealed epochs are detected / zombies never resurrect
   through empty epochs
8. Hibernation loses no promised state
9. Relay GC never overtakes the archive frontier
10. **Continuous outputs** (WS pushes / internal RPC / external effects
    / authorization decisions) release only under current authority.
    **Responses bound to a linearization point** (write acks,
    strong-read values) carry a one-shot certificate (head CAS / head
    GET) and may arrive post-handoff (the dichotomy of §6.8, v1.5).
    Bounded-stale opt-ins never exceed the declared bound (monotonic
    time basis)
11. Tier/config switches preserve
    `acked_frontier <= archive/recovery frontier` (§6.5 — degradation
    loses nothing acked)
12. Delayed completions from old ActivationIds change no state and
    release no output. Exception: consuming a verified certificate
    (§6.8 — an egress capability detached from the activation, not a
    delayed completion)
13. A fenced activation's local DB is never used to serve without a
    rebuild from the durable frontier (§6.2.1). **Generalized in v1.8**
    (a strengthening — it forbids strictly more): the same rule covers
    *any non-clean activation stop* (crash or kill without clean
    hibernation), not only fences — §8.4's no-re-emission recovery
    relies on this form
14. **Discoverability (strengthened in v1.6)**: for every authoritative
    non-terminal work W there exists at least one wake token T with
    `Covers(T, W) AND Discoverable(T)`.
    **Discoverable(T)** := T's writer **observed the bucket OPEN after
    the PUT** (bucket state ∈ {OPEN, CLOSING} alone cannot exclude
    "tokens inserted after CLOSING's final scan" — the general rule of
    §7.7).
    The v1.7 refinement: this is precisely **RegistrationCertified(T,
    B)** (the registration proof licensing source close / head commit),
    distinct from physical scannability. The formal model decomposes
    into four predicates — EntryVisible / BucketScannable /
    RegistrationCertified / CoveredByClosingDrain — and states this
    invariant as `Covers(T,W) AND (RegistrationCertified OR
    CoveredByClosingDrain)` (an entry whose writer died before the GET
    response is scannable but uncertified — safe under conservative
    retry, hence not a P0).
    **Covers(T, W)** := for single entries, token/work_id equality. For
    grouped drains (1 commit = 1 drain entry): "W falls in the coverage
    range of the **drain work D** that T denotes, and before the commit
    that makes D terminal, either W is terminal or a successor drain D'
    covers W" (v1.7 correction: what becomes terminal is the
    authoritative drain work D, not the immutable token T — consistent
    with the §7.7 two-layer split; the schema fixes drain_id /
    drain_from_txid / drain_through_txid / covered kind / successor
    drain identity / claim attempt & deadline / terminal condition in
    M0).
    **The CLOSED transition condition**: every token in the bucket is
    "terminal/provably stale" or "migration certified." Precommit tokens
    whose head candidate can still commit are never discarded or made
    undiscoverable (the §7.7 drain decision procedure)

### 10.6 The harness's own trustworthiness

- **The fault contract is physically honest**: torn writes are
  sector-granular (byte-granular models have produced false
  counterexamples in the wild), S3's ABA/409, R2's 1 write/s, relay
  fsync lies. Exaggeration produces false counterexamples; leniency
  produces false green — publish the contract as a document
- **The simulator TCB is an audit target** (ownership, cancellation,
  rollback on trace failure, allocation failure). Being able to tell "a
  system bug or a sim bug" when a counterexample appears is the
  precondition for selling the harness as a feature
- The evolution of search: seed sweeps → **typed decision tapes**
  (recording the choice sequence; replayable across code changes) →
  **choice reduction** (shrink choices, not seeds, to minimize
  counterexamples) → **PCT** (guided search targeting low-depth ordering
  inversions)

### 10.7 The place of formal methods — this core has a provable shape

- Modeling the premise: the bucket = "a set of linearizable registers
  with conditional put." The assumption itself is validated by
  check-bucket (real-provider conformance)
- Theoretical grounding: **CAS has consensus number ∞** (Herlihy's
  hierarchy) — that consensus is solvable for any process count given a
  linearizable CAS register is classical. Further, **Disk Paxos**
  (Gafni & Lamport) showed consensus on shared storage with only
  read/write — with CAS it simplifies greatly, and this design's
  own/head protocol is that simplified point (a degenerate Vertical
  Paxos, with the bucket as the reconfiguration master)
- Practical tools: **write the spec in TLA+/Quint and exhaustively check
  finite configurations with TLC/Apalache** (strongest at bug finding);
  machine-prove all configurations with **TLAPS** if desired. On the
  implementation side, model-check the same state machines in Rust with
  **stateright**, so spec and code are not duplicated
- What to prove is safety (invariants 1–7, 11–14 of §10.5). **Liveness
  (a takeover eventually succeeds) holds only under partial synchrony,
  fairness, and bounded skew.** The precise statement of the split
  (v1.1, Revisions #8): **safety does not depend on time or delay
  bounds — but assumes the stated storage/fault contract (linearizable
  per-key conditional operations, PUT atomicity and durability,
  ETag/version semantics, handling of ambiguous responses, non-colliding
  unique keys, relay fsync contracts) as axioms.** "CAS is powerful,
  therefore this protocol is correct" does not follow — universality
  guarantees possibility; the correctness of this own/head protocol is
  established only by checking/proving the invariants of §10.5 on the
  model
- Ordering: before M2 (distribution), write the own/head/lease spec
  (~200 lines) and put exhaustive checking in CI. Proof is an optional
  strengthening "after exhaustively squashing spec bugs"

## 11. Build order and measurement gates

Each phase is "implementation + acceptance gates matched to that phase's
characteristic failure modes." Tests target the contract of §3, not the
implementation — so they survive tier swaps.

### M0 — contract and core (sans-io)

- Implement: gate/frontier (authority included, §6.8), input gate + turn
  pipeline (§6.2.1), the three-generation model (§5.2), alarm semantics
  (commit domain + token matching), **the wake scheduler state
  machines** (bucket OPEN/CLOSING/CLOSED + authoritative work state
  READY/CLAIMED/COMPLETED — §7.7, v1.4/v1.6), dedupe, outbox, the
  own/head/lease state machines, an in-memory adapter, the simulator
  skeleton + virtual clock
- Gates: write invariants 1,3,6,8,12,13 under DST **including skew ±∞**.
  Invariant 10 (authority reads) checked **within |skew| ≤ eps, drift ≤
  rho**, plus separate checks that the gate closes / drops to strong
  mode on bound violation (the guarantee split of §5.7, v1.3). The
  own/head/lease TLA+/Quint spec with exhaustive checking (§10.7). The
  spec must include (v1.2): the old owner's final-commit race during
  takeover (the §5.5 loop) / the authority transition point = the head
  epoch CAS / the lease skew inequality (§6.8) / ambiguous CAS responses
  / the two config-epoch options (§6.5). (v1.3 additions) orphan
  alarm-token reuse scenarios / the incarnation-mismatch takeover branch
  / separated write (any skew) vs read (bounded skew) checking /
  separating strong-read value linearization from authority-at-release
  / the ambiguous-CAS readback decision table. (v1.4 additions) the
  producer-PUT × bucket-close race / post-claim, pre-completion crashes
  / the discoverability invariant (14) / the wake/outbox unit decision.
  (v1.5 additions) the counterexample interleaving "PUT → recheck OPEN →
  CLOSING → final scan (uncommitted) → CLOSED → head CAS succeeds" / the
  CLOSED drain condition (every token terminal or migrated) / time-free
  staleness determination for precommit tokens (head basis movement) /
  the output dichotomy (certificate vs authority). (v1.6 additions) the
  **destination close race** (migration certified = PUT + OPEN
  observation) / the head-basis and candidate-identity schema /
  **forbidding reclaims that skip the authoritative-state check** / the
  permanent-orphan execution (healthy node, dead turn) and owner cleanup
  / certificate scope, single-use, the invariant-12 exception /
  Covers(T,W). (v1.7 additions) **the state-absent read → candidate CAS
  → moved-head read → attempted reclaim** interleaving (expected:
  forbidden, or snapshot re-acquisition) / exact S(H) binding /
  migration GET response loss (Registered not established → retry) /
  no-op fence × candidate CAS contention / tombstones never being proofs
  / the head_revision schema / the strong-read materialize × handoff
  race / atomic consumption of egress capabilities / grouped-drain
  terminal transitions.
  The same-seed trace byte-equality meta-test
- Characteristic risk: semantic holes (gate definition gaps, commit
  domain splits)

### M1 — the change-capture spike

- Implement: compare the four candidates (§8.4) under one harness, the
  CommitRecord codec, snapshot + tail replay
- Gates: full agreement with the real-SQLite differential oracle (a
  workload matrix of DDL/triggers/BLOBs/VACUUM/multiple page
  sizes/crash-reopen). A full sweep of crashes at every xSync boundary
  with zero violations of "acked prefix preserved, rolled-back
  transactions never appear, replay determinism"
- Characteristic risk: the transformation breaking transaction semantics

### M2 — Tier 1 durability + wiring coordination to reality

- Implement: the bucket-synchronous write path (per-cell basic, §6.3),
  the production capture component (§8.4 v1.8 decision: VFS/WAL-frame
  capture + commit-boundary witness) feeding CommitRecords into that
  path, the takeover procedure, seals, node_incarnation, the wake index
  + waker + repair job (§7.7), check-bucket
- Gates: invariants 1–4, 7 against real S3-class stores + a fault proxy.
  Measured gate-hold p50/p95/p99 and PUT costs (→ adoption decisions for
  optimizations 1/2). The provider conformance matrix
  (S3/GCS/Azure/Tigris/R2/MinIO — **including LIST visibility**, §5.8).
  Alarms: precommit-order verification (invariant 14), **injecting
  orphan tokens from uncommitted attempts with zero spurious fires**,
  late-insert (due ≤ now) discovery, **verifying the CLOSED-transition
  drain** (walking the counterexample interleavings with precommit
  tokens on real providers; no non-terminal token remains in a CLOSED
  bucket — v1.5), **real-provider verification of migration success =
  PUT + OPEN observation (migration certified), and that committed
  tokens with later commits are never wrongly reclaimed (v1.6)**, **that
  post-claim crashes before completion are redelivered**, under
  watermark advancement **scan cost ≤ O(due + pending + unresolved +
  retained) with operational bounds (steady-state convergence) on
  unresolved/retained counts and dwell times** (v1.7 — aligned with the
  v1.6 cost formula), **that the state-absent read → candidate CAS →
  moved-head read interleaving never wrongly reclaims (real-provider
  verification of the S(H) binding)**, injected index loss → recovery
  via reconciliation.
  Takeover: walking the §5.5 step-6 loop and the incarnation-mismatch
  branch under real CAS races. Ambiguous CAS: correct (a)/(b)/(c)
  discrimination via readback (§6.2).
  Capture: the M1 acceptance harness (differential oracle +
  every-sync-boundary crash sweep, matrix extended per §8.4 v1.8) re-run
  against the composed production component. The commit-cardinality
  gate in executable form — define a **countable commit** := a write
  commit that reaches the WAL commit boundary (appends a
  commit-flagged frame group to the cell's main-database WAL); commit
  occurrence is defined at that boundary, **not by the SQL API
  result** (§8.4 — a post-commit witness failure errors the statement
  while the commit stands). Then assert (i) a bijection countable
  commits ↔ CommitRecords, with padding frame groups mapped to their
  owning commit and the zero-record cases enumerated (no-op commits,
  TEMP-only writes, and pre-commit aborts — a nonzero
  `sqlite3_commit_hook` converts the commit into a rollback; a
  post-commit failure is **never** a zero-record case),
  (ii) txid progression follows the bijection's order, and (iii)
  **binding as identity, not distinctness** — for each countable
  commit the harness derives the *expected* envelope (turn/origin and
  commit-domain content, known to the workload driver that issued the
  commit) and asserts that the record carries exactly that envelope
  and a page set replaying to the per-txid reference dump; the
  injected identical-adjacent-commits regression (two real commits
  with identical page bytes) must yield two records each matching its
  own expected envelope, so a swap or shift fails the identity check
  even where state comparison cannot distinguish the commits. The
  witness behaviors §8.4 leaves unpinned are pinned here by test: the
  post-commit witness (`sqlite3_wal_hook`) must itself pass this gate
  — the only selection left open is whether `sqlite3_commit_hook` is
  *additionally* retained as a pre-commit cross-check; the reported
  frame count's position relative to padding copies; autocheckpoint
  displacement in both directions (`PRAGMA wal_autocheckpoint` denied
  with the witness verified still registered afterward); and the
  pin-preserving SQL policy with its `VACUUM` capability (user
  `ATTACH` denied — including `ATTACH ''` and URI/memory-filename
  variants, the former presenting the same authorizer tuple as the
  internal vacuum attach; runtime-owned plain `VACUUM` succeeds
  through the armed single-use capability; harness-registered
  reentrant callbacks cannot consume it at *any* point — the
  pre-internal-attach preemption case (`SQLITE_TRACE_STMT` at
  statement start attempting `ATTACH ''` while the permit is armed —
  the PR #2 round-5 reproduction: denied, `VACUUM` still succeeds)
  and the mid-statement case (collation/function during vacuum's
  work) both regress; nested `VACUUM` and multi-statement batches
  cannot inherit the capability; failure/unwind paths disarm it, with
  later user `ATTACH` still denied and `PRAGMA database_list`
  verified clean on every callback/destructor/prepare/step/finalize/
  unwind exit; the trampoline boundary verified — every
  callback/destructor family (witness, cross-check, authorizer, trace
  STMT/PROFILE/ROW/CLOSE, progress, busy, `collation_needed`,
  function/collation callbacks with their `xDestroy`/auxdata
  destructors, VFS hooks) enters guard-first, the raw handle never
  crosses the trampoline API (statically enforced), first-match
  probes run through *each* handle-bearing callback both before and
  after the internal attach, and the authorizer-specific prior-depth
  regression proves both halves — legitimate runtime `VACUUM`
  succeeds (`prior_depth == 0` at the authorizer's own entry) while
  nested-callback SQL is denied (`prior_depth > 0`) — with depth
  restored by scoped cleanup on every exit; a concurrent
  two-connection regression proves the connection-owned scoping:
  with connection A's permit armed, direct `ATTACH` on connection B
  is denied and does not consume A's token (checked both before and
  after A's consumption), B's callbacks/destructors and recursive
  authorizer entries never perturb A's depth, and scoped cleanup
  restores each connection's state independently; sidecar-lifetime
  regressions prove the guard outlives every callback family —
  open failure inside `sqlite3_open*()` (pre-open VFS callbacks
  bound), repeated `SQLITE_BUSY` close, and `sqlite3_close_v2()`
  delayed finalization running destructors after close returns;
  and deterministic same-connection races — a second raw-handle
  caller paused immediately after arm and immediately after step —
  are proven excluded by the sole-executor critical section
  (validation → arm → step → disarm); sidecar identity/lifecycle
  regressions — interleaved concurrent opens through distinct
  per-open proxy VFS instances (identity proven), fail-after-`xOpen`
  with and without a returned handle, zero leaks and no
  use-after-free through repeated `SQLITE_BUSY` close and `close_v2`
  zombie destruction; deadlock-freedom regressions — watchdog-backed
  nested executor-entry attempts from same-connection callbacks
  (prompt fail-fast denial, never a hang) and deterministic A→B/B→A
  cross-connection callback orders; no-unwind regressions — injected
  panics immediately before and after arm and in every
  callback/destructor family including delayed `close_v2`
  destruction, proving depth restoration, lock release, permit
  disarm, connection poisoning, and no unwind across the C ABI;
  registry-lifetime regressions — VFS name lookup/open racing
  unregister (exclusion proven), failed opens, fileless/in-memory
  opens, zombie finalization ordering before the final drop;
  cross-thread handoff regressions — watchdog-backed same-connection
  and A↔B orders where a callback dispatches executor-capable work
  to another thread and waits (prompt rejection via the propagated
  origin token, never a hang); void-callback poison regressions —
  injected panics in `xDestroy`/auxdata
  destructors/`collation_needed`/`xShmBarrier`/comparators,
  including pre-open and delayed-zombie paths, where SQLite would
  otherwise report success — proving the post-ABI poison check
  blocks row exposure, write acks, clean-close status, and output
  release; `VACUUM INTO` denied; every pin-mutating PRAGMA denied).
  The sweep itself is **extended beyond M1's xSync boundaries** (PR #2
  review): the composition introduces a post-sync window of in-memory
  steps that no xSync-anchored crash can land inside, so explicit
  process-crash failpoints are added — after a successful WAL sync but
  before `sqlite3_wal_hook` runs / during frame-count pairing / after
  pairing but before CommitRecord handoff to the durability layer —
  each restarting from tier-durable bytes only and verifying that the
  unacknowledged local commit is discarded (no re-emission) and that
  subsequent txid/page replay stays anchored to the durable frontier.
  And the poison-and-kill rule (§8.4) gets its own regression: after
  an injected post-commit witness failure, prove that no read and no
  subsequent transaction proceeds on the contaminated image, no
  output releases, the rebuild lands on the prior durable frontier,
  and the turn is redelivered
- Characteristic risk: distributed races (takeover intermediate states,
  CAS races), index loss

### M3 — the execution layer

- Prerequisite (v1.7): fix the API for certificates as shell-owned
  non-clonable capabilities, and the strong-read materialization order
  (§6.8)
- Implement: the isolate host, coroutine-izing the op boundary,
  hibernation/wake, alarms, WS
- Gates: DO conformance (ported public tests + differentials against
  real CF DO), measured density (active RAM/cell, state preservation
  across hibernate→wake cycles), the two-speed harness running,
  invariants 8/10
- Characteristic risk: density and wake, gate integration at the JS
  layer

### M4 — the cold archive

- Prerequisite (v1.4): **specify the ObjectIncarnation transition
  protocol** — which CAS advances the incarnation on delete / restore /
  fork, and when old heads, alarms, outboxes, and operations are fenced
  (§8.3)
- Implement: LTX projection/compaction, the PITR/fork/inspection CLI, GC
  (integrated with seals)
- Gates: recovery drills from the bucket alone (assuming cluster-wide
  loss), PITR point accuracy, cross-tool compatibility (if claimed)
- Characteristic risk: restore corruption; GC accidents crossing into
  correctness

### M5 (conditional) — Tier 2 relays

- Start condition: M2 measurements identify a customer class whose SLO
  the Tier 1 gate hold cannot meet
- Implement: relays, collection + seals, per-epoch config switching,
  frontier-conditioned degradation (§6.5)
- Gates: exhaustive model checking of seal/recovery/reconfiguration/
  degradation (written first), invariants 4, 5, 9, 11, and comparison
  against Tier 1 under identical workloads/fault schedules/checkers

### The measurement-gate table (what stays undecided until measured)

| Measurement | Decision it holds back |
|---|---|
| gate-hold p50/p95/p99 (Tier 1) | the need for Tier 2; inline-head adoption |
| commits/PUT, bytes/PUT, $/month | group-commit parameters; node-level fencing |
| overheads + differential-oracle results of the 4 capture candidates | the capture mechanism — **measured in M1, decided in v1.8 (§8.4)** |
| RSS per active cell, wake times | density claims; lazy-page priority |
| restore-drill failure rates | revisiting the archive format / compaction scheme |

## 12. Open questions

- The release policy: by what criterion, and which cells first
- The default for a synchronous-durability API (stash-like): always
  flush, or with an opt-out
- Cross-object transactions: permanently unsupported, or a future
  extension limited to one bucket
- Details of the relay reconfiguration protocol (the minimal joint
  overlap)
- The promised scope of LTX tool compatibility
- The path to adding multi-tenancy later (the layout is reserved; the
  mechanism is undesigned)
- Details of the ObjectIncarnation transition CAS procedure
  (delete/restore/fork) — specified before M4 (§8.3, §11)
- The wake/outbox implementation unit (1 effect = 1 entry vs 1 commit =
  1 drain entry) — decided in M0 (§7.7)
- Real demand for the bounded-stale opt-in read, and usage rates of the
  skew-budget-independent strong read (validating the three-mode design
  of §6.8)
- Whether the optimistic turn pipeline (a gated optimization) is ever
  worth enabling — depends on measured latency of the serial default
  (§6.2.1)
- Capture under `synchronous=NORMAL` (checkpoint-relative durability)
  and multi-connection / shm-backed WAL — both outside the v1.8 pins
  (§8.4); revisit only if the single-connection `EXCLUSIVE` pin is ever
  relaxed
- Whether VACUUM commits (near-whole-file CommitRecords — measured
  184 KB at page 4096 on the M1 workload) should instead cut a snapshot
  boundary — interacts with M4 compaction (§8.5)

## Appendix A: prior-art comparison

| System | Authority | Durability | Self-host | Relation to this design |
|---|---|---|---|---|
| Cloudflare DO | internal placement | SRS: send to 5 / 3 ACKs; ≤10s/16MB batch to S3; output gate | ✗ | public instance of the contract (gate) and of Tier 2 |
| Aurora | control plane | 6 copies W=4 R=3 | ✗ | proof of the relay-quorum shape; AZ+1 correlated-failure design |
| Neon | control plane | safekeeper (Paxos) → pageserver → S3 | △ | compute/storage split + the same "WAL to a quorum, truth in S3" shape |
| WarpStream | metadata service | S3 direct | △ | the economics of a shared log + object storage |
| SlateDB | external (single writer) | S3 + manifest CAS | ✓ | source of the fencing-in-the-data-path lesson |
| Turbopuffer | S3 CAS | S3 | ✗ | production example of "leader election with S3 alone" |
| Rivet | custom | Postgres/FDB | △ | the in-process-actor instinct was right; the state requirement was the downfall |

## Appendix B: mini-glossary

- **durable**: having reached a place that survives this machine
  vanishing
- **frontier**: the progress line of how far durability has advanced
  (the stages of §3.2)
- **gate**: the barrier stopping outputs that depend on non-durable
  state
- **witness**: a party that attests durability (bucket / relay)
- **relay**: a device holding no DB that fsyncs frames and keeps them
  temporarily
- **OwnerEpoch**: a cell's serving-authority generation. Monotonically
  increases **per transition** (takeovers to other nodes and
  self-takeovers alike); the unit of fencing
- **ActivationId**: a local generation per isolate wake; used to discard
  delayed completions
- **ObjectIncarnation**: the delete/restore/fork generation;
  distinguishes ID reuse
- **authority**: the current activation's standing as current owner
  (monotonic-time lease judgment); part of the gate's release condition
- **input gate**: the barrier against event interleaving while
  durability is unresolved or storage ops are in flight
- **wake index**: the derived time-bucket discovery index for
  alarms/outbox (written by precommit PUTs; §7.7)
- **alarm_token**: the attempt-unique alarm identifier never reused
  across commit attempts (§7.7 — "a monotonic counter is only monotonic
  once committed")
- **wake_token**: the shared alarm/outbox discovery token (kind,
  generations, work_id, due; alarm_token is its kind=alarm
  specialization; §7.7)
- **fence**: the machinery that structurally invalidates writes/acks of
  old generations
- **CommitRecord**: the transport unit of one tx's changes +
  alarm/dedupe/outbox
- **head**: the CAS-target object pointing at a cell's commit tip (the
  linearization point)
- **orphan**: a data object head does not point at (never acked; GC
  target)
- **seal**: the marker excluding an old epoch from restore candidates
- **TCB**: the base whose incorrectness voids all verification (here,
  the sim itself)
- **decision tape**: the record of every choice during a run; the basis
  of replay and minimization
- **soak**: long continuous-operation testing; the teacher of faults you
  forgot to model

## Appendix C: origin and lineage

This document consolidates a multi-session design discussion:

- An initial zero-based rethink (making the gate first-class, moving
  capture in-process, the witness quorum, the DST plan)
- An independent second analysis proposing deployment-profile
  alternatives; its frontier staging, capture-candidate comparison, and
  differential-oracle design were adopted here, while its proposal of
  shard-Raft as the HA-first default is rejected in §6.7 (hibernation
  economics, minimal deployment, prior art)
- Points added in later sessions: the concrete write procedure and why
  the two optimizations work, the takeover walkthrough, the
  safety/availability split for clock skew, the empty-epoch resurrection
  hole, the read promise, the precise V8 boundary (op coroutine, the
  two-speed harness), libSQL's virtual WAL, and horizontal scale (§7)
- Two early corrections: the witness protocol surface was initially
  underestimated (now stated in §6.6) / "V8 has no replacement seam" was
  wrong (the op boundary is the seam)

## Revisions

Eight rounds of external review were conducted against successive prose
revisions of this document (v1.1–v1.7.1); each round's findings and
their fixes are recorded below. Review-round numbers refer to that
sequence. v1.8 — the first post-freeze revision, resolving a
measurement-gated decision rather than revising prose — carries its own
external review, recorded round by round in
`docs/reviews/design-v1.8-codex-review.md`.

### v1.1 — 2026-07-27 (first review round)

Eight findings incorporated:

1. **Tier 2→1 degradation became a frontier-conditioned CAS switch**
   (§6.5). v1.0's unconditional fallback was a safety bug that could
   lose acked writes. Added analysis: a surviving owner can establish
   the condition by flushing its backlog
2. **The default read became current-owner** (§6.8 and throughout §3).
   v1.0's bounded-stale default contradicted §3.4. Added analysis:
   because takeover waits out TTL + skew budget, a leader-lease scheme
   works with **no per-read RTT** (linearizability under the skew-budget
   assumption)
3. **OwnerEpoch / ActivationId / ObjectIncarnation split** (§5.2).
   v1.0's "activation ⇒ new epoch" was a leftover workaround from the
   sidecar-capture era and contradicted zero-RTT warm wake (§9.2)
4. **The v1 write path fixed to per-cell basic only, and the cost model
   corrected** (§6.3: conditional writes scale with cell count).
   Cross-cell aggregation became a gated optimization contingent on a
   full spec (the item list of §6.4)
5. **The input gate and post-fence local-DB rebuild specified** (§6.2.1,
   invariant 13)
6. **Alarm discovery added** (§7.7: the derived wake index + waker +
   repair; placed in M0/M2)
7. **node_incarnation introduced** (§5.2, §5.5)
8. **"Safety is assumption-free" corrected** (§10.7): independent of
   time/delay, but assuming the storage/fault contract as axioms

The Raft section (§6.7): fixed v1.0 wording that implied per-object
residency (cold objects are records in a shared store; isolates evict).
The critique narrowed to disk tripling, no cluster scale-to-zero, and
loss of exit ease; the Raft profile reframed as "a separate product
abandoning §1.2, core-compatible only, out of scope." The exclusion
itself is maintained (never ship two durability regimes).

### v1.2 — 2026-07-27 (second review round)

Verdict "M0/M1 may start; M2 after closing the P0/P1s" accepted;
incorporated:

1. **P0: wake-index durability guaranteed by precommit PUT** (§7.7,
   invariant 14). v1.1 #6's "guarantee via outbox" was wrong — outbox
   draining depends on someone touching the cell, and alarms are the
   mechanism that creates such touches: circular. The index PUT moved
   before the head CAS (parallel with the data PUT). Tier 2 alarm
   finality added as an M5 design item
2. **P0: the takeover head-CAS race specified as a loop** (§5.5 step 6).
   The node fence does not stop the old owner's head CAS, so re-restore
   through the advanced txid before re-CASing. **The authority
   transition point is the head epoch CAS, not the own.json CAS.** The
   write path's "412 = halt" contrast noted in §6.2
3. **P1: the leader-lease safety-inequality framework added** (§6.8);
   the linearization point of `linearizable: true` defined; promoted to
   formal-model requirements
4. **P1: generation propagation through schemas/paths** (§8.3, §5.1);
   operation handles = (node_inc, activation_id, turn_id, op_id). The
   **config-epoch ambiguity** (a side effect of v1.1 #3) got two
   options, with self-takeover (OwnerEpoch++, reusing takeover
   machinery) as the provisional default (§6.5)
5. **P1: the default turn pipeline became serial** (§6.2.1); the
   optimistic pipeline demoted to a gated optimization contingent on a
   transitive-taint state machine (restoring symmetry with the exclusion
   of cross-cell batching)
6. Inline-head restore-chain validity conditions stated (§6.4)
7. V8 determinism wording fixed; evidence split into three tiers (§10.4)
8. Formal-model requirements, precommit-order verification, and
   real-race takeover tests added to the M0/M2 gates (§11)

### v1.3 — 2026-07-27 (third review round)

Verdict "Architecture accepted with conditions; M0/M1 GO." Incorporated:

1. **P0: the alarm_token (attempt-unique identifier) introduced** (§7.7,
   invariant 14 strengthened). v1.2's generation matching was wrong —
   uncommitted monotonic-counter values get reused after rebuilds, so an
   orphan index could match a later authoritative generation and fire
   early (the counterexample also dies on a due-equality check, but the
   token is the case-analysis-free robust fix). Rule: "a monotonic
   counter is only monotonic once committed"
2. **P1: the scheduler protocol specified** (§7.7): due ≤ now goes to
   the open bucket / bounded lookback / a CAS close watermark / deletion
   after the claim is durable / the waker is advisory for safety but
   delivery liveness needs one fair waker. **LIST-after-write added to
   provider requirements and check-bucket** (§5.8)
3. **P1: the clock-guarantee split** (§5.7, TL;DR, M0 gates):
   WriteSafety (no skew bound) vs CurrentOwnerReadSafety (pairwise eps,
   drift rho, defined delays). v1.2 had written "check invariant 10 at
   skew ±∞," contradicting itself
4. **P1: the strong-read contract limited to value linearization**
   (§6.8): the three readback conditions defined; stated as separate
   from authority-at-release
5. **P1: the incarnation branch in takeover** (§5.5 steps 2–3): on
   own-vs-lease node_incarnation mismatch, do not fence the current
   lease. Incarnation match also made mandatory for routing liveness
   (§7.2)
6. **P1: hot/cold path and format split** (§5.1, §6.2, §8.5):
   `commits/e<N>/` (CommitRecord codec) vs `archive/ltx/`; head gains
   `commit_object_key / commit_hash` (readback, corruption detection)
7. **P1: general-outbox delivery liveness unified onto the wake index**
   (§7.7, §3.4): outbox has the same circularity as alarms, so
   `kind=outbox` entries go in the same precommit (or the contract is
   explicitly weakened)
8. **The three-way ambiguous CAS** (§6.2): 412 = fenced / own prior
   success / claimant loss — discriminated by readback (commit_hash).
   v1.2's "412 = always ownership loss" was inaccurate. The decision
   table is an M0 deliverable
9. Minor: Appendix B's wake-index description (outbox → precommit), the
   stale optimistic-pipeline item in §12, invariant 14 added to §10.7's
   proof targets, the "unremovable leaks" scoping in §10.4, the TL;DR
   clock phrasing

### v1.4 — 2026-07-27 (fourth review round)

Verdict "**Architecture accepted** — M0/M1 GO; M2 after closing the
close barrier and claim/retry lifecycle in M0." Incorporated:

1. **P0: the bucket-close TOCTOU fixed** (§7.7): entries and the
   watermark are separate objects, so v1.3's "no inserts into closed
   buckets" was underivable. OPEN → CLOSING → CLOSED +
   **recheck-after-PUT** (re-read the bucket state after the PUT; on
   CLOSING/CLOSED duplicate-PUT into the current open bucket —
   duplicates absorbed by token matching). This revision's ordering
   argument closes it without timing assumptions; the reviewer's
   "wait out the max in-flight time" variant was demoted to an
   alternative for introducing a timing assumption into the write path
2. **P0: entry deletion moved to after the completion commit** (§7.7):
   v1.3's "delete after the claim is durable" loses delivery on a
   crash between deletion and handler start. The READY →
   CLAIMED(attempt, deadline) → COMPLETED/RETRY state machine specified.
   **Invariant 14 generalized into a discoverability invariant**
   (pending work ⇒ ≥1 discoverable wake token)
3. **P1: the two-layer contract of strong reads vs turn output
   authority** (§6.8): value linearization exempts nothing at release;
   strong mode = "value responses only"; effect-emitting turns promote
   to write turns
4. **P1: operation handles extended to seven elements** (§8.3); the
   incarnation transition protocol pinned as an M4 prerequisite (§11,
   §12)
5. **P1: ambiguous-CAS gate-release conditions refined** (§6.2): hash
   match + dependent-object verification + valid authority evidence;
   the decision table's case list stated
6. **The wake/outbox unit made an M0 decision item and generalized to
   wake_token** (§7.7)
7. Minor: stale `ltx/` paths in §5.4/§8.3, the "generation matching"
   remnant in M0, the §5.7 heading, §5.1's counting, the scheduler state
   machines added to the M0 implementation list

### v1.5 — 2026-07-27 (fifth review round)

Verdict "Architecture accepted as the M0/M1 baseline — M2 wake scheduler
GO only after strengthening the CLOSED transition." Incorporated:

1. **P0: the CLOSED transition replaced by a drain/migration protocol**
   (§7.7). v1.4's recheck-after-PUT proved only "visible at the final
   scan" and could not handle "a token that was precommit at the final
   scan commits after close" (PUT → recheck OPEN → CLOSING → scan
   (uncommitted) → CLOSED → head CAS succeeds) — visibility (a
   safety-flavored property) had been mistaken for continued
   discoverability (liveness). The four-way CLOSING drain table added.
   **This revision's extra analysis**: staleness of precommit orphans is
   determinable **without timing assumptions** — "once head moves off
   the candidate's If-Match basis, it can never succeed" (a dividend of
   concentrating the linearization point at head). Safety needs no time;
   only close/GC liveness rests on partial synchrony
2. **P0: closing buckets containing non-terminal tokens forbidden**
   (invariant 14 strengthened to the reviewer's form:
   `bucket(T).state ∈ {OPEN, CLOSING}` + the CLOSED transition condition
   + never destroying viable precommit tokens)
3. **P1: the output dichotomy (option A) adopted** (§6.8, §3.2, §3.4,
   invariant 10): responses bound to a linearization point (one-shot
   certificates — the write's head CAS / the strong read's head GET) may
   arrive post-handoff; continuous outputs (WS/RPC/effects/authz)
   require current authority. v1.4's "head CAS as authority evidence"
   proved only CAS-time authority — renamed operation linearization
   evidence
4. **P1: the two-layer clarification** (§7.7):
   READY/CLAIMED/COMPLETED/RETRY belongs to the cell's authoritative
   SQLite state; wake entries are immutable discovery tokens, never
   CAS-updated
5. **OwnerEpoch redefined as "per serving-authority generation
   transition"** (§5.2 — resolving the wording clash with §6.5's
   self-takeover)
6. The wake/outbox first choice = "1 commit = 1 drain entry" stated
   (§7.7)
7. The counterexample interleaving and drain verification added to the
   M0 model items / M2 gates (§11)

### v1.6 — 2026-07-27 (sixth review round)

Incorporated:

1. **P0: migration certified introduced** (§7.7). v1.5's migration
   carried the same race as v1.4 against the destination's concurrent
   close (the discipline imposed on producers in v1.4 had not been
   applied to migration). **Promoted to a general rule**: "a PUT into a
   closable bucket, by any writer, counts only after observing OPEN
   post-PUT" — invariant 14's Discoverable(T) fixed to this definition
2. **The reclaim decision procedure specified** (§7.7): "head moved ⇒
   stale" is wrong (committed + later commits is the counterexample);
   reclaim must be preceded by the authoritative-state check
3. **expected_head / candidate_head added to entry bodies** (§7.7): the
   v1.5 time-free staleness determination had no data path in the
   schema; comparisons use the monotonic head body identity, not ETags
4. **Owner-side cleanup of permanent orphans** (§7.7, §6.2.1): v1.5's
   "always settles" was false (the healthy-node, dead-turn, no-traffic
   execution). The runtime writes a no-op head advance (or an abort
   tombstone) for aborted turns' precommit entries. The cost model
   honestly stated as O(due + pending + unresolved + retained)
5. **Certificate schema and consumption conditions** (§6.8, invariant
   12): seven-field binding + single-use, consumed once by the platform
   shell as an egress capability (invariant 12 gains the exception).
   **Streaming/SSE are continuous output, not one-shot** (authority
   gated). Certificates are Tier 1 definitions; Tier 2 gets M5's quorum
   certificates / read barriers
6. **Covers(T, W) generalized** (invariant 14): coverage, not equality,
   for grouped drains
7. Minor: the "entry READY/CLAIMED" phrasing in M0, the glossary's
   OwnerEpoch, §6.2's gate wording updated to certificate vocabulary

### v1.7 — 2026-07-27 (seventh review round; final prose revision)

Incorporated:

1. **P0: reclaim became a snapshot-consistent decision** (§7.7). v1.6's
   "state-first ordering" had a race where the candidate's head CAS
   lands between the state read and the head read — plugging v1.5's
   head-first hole by inverting the order created the opposite hole.
   What is needed is not an order but **binding state and head to the
   same frontier** (two independently linearizable reads do not compose
   into a linearizable read). classify(T) = read H; if H = basis,
   migrate; otherwise decide from **S(H)** (two implementations: bucket
   restore — a dividend of the event-sourced design — or a serialized
   owner RPC)
2. **Owner cleanup unified onto the no-op head CAS** (§7.7): standalone
   abort tombstones are separate objects with no atomicity and are not
   reclaim proofs (v1.6's equal-alternative framing was a missed
   application of the §5.4 principle); demoted to audit data
3. **head_revision added to the head schema** (§5.1): a monotonic
   protocol revision independent of the data frontier, expressing no-op
   advances without ABA
4. **The strong-read generation order fixed** (§6.8): pin → materialize
   → GET → verify → mint → atomic consume. The former
   `local_applied_frontier ≥ head.frontier` permitted dependence on
   uncertified overlay, so it became
   `response_dependency_frontier ≤ certified_head_frontier`
5. **Certificates bound to response bytes** (§6.8): response_hash or a
   shell-owned non-clonable buffer; single-use as the egress registry's
   atomic compare-and-consume
6. **Covers(T,W)'s terminal subject corrected** (invariant 14): what
   becomes terminal is the drain work D, not the immutable token T; the
   schema items enumerated for M0
7. **Refinement to RegistrationCertified** (invariant 14): the
   four-predicate decomposition (EntryVisible / BucketScannable /
   RegistrationCertified / CoveredByClosingDrain) adopted as the formal
   model's vocabulary
8. The M2 gates' cost phrasing aligned with the v1.6 formula; nine M0
   model items and the M3 prerequisite added (§11)

**With this revision, iterated prose review ends and verification moves
to the executable M0 model (TLA+/Quint + stateright)** — the
counterexample scenarios accumulated over seven rounds (30+) are M0's
acceptance criteria.

### v1.7.1 — 2026-07-27 (consistency patch; no design changes — the frozen revision)

The eighth review round's verdict: "**approve v1.7 as the architecture
specification; no new P0.**" Only the consistency fixes it enumerated
were applied:

1. head_revision propagated into the §6.2 head-body example,
   expected_head (base_head_revision), and candidate_head
   (target = base + 1); the four transition rules stated in §5.1
2. Invariant 3 split into **DataInvariant / HeadInvariant** (no-op
   advances put multiple head states on one txid, so the old wording was
   falsified by the design's own normal operation)
3. Strong reads made **exact-equality normative**
   (`response_snapshot_frontier == certified_head.target_txid`; a scalar
   `≤` alone admits non-linearizable responses, demoted to an
   independent optimization requiring read-set proofs)
4. The old O(due) phrasing in §7.5 / §7.7 unified with the cost formula
   O(due + pending + unresolved + retained)
5. The scenario corpus is executed not as prose but as **M0's first
   artifact** (versioned; all-scenarios-pass is the gate)

**This v1.7.1 freezes the document.**

### v1.8 — 2026-08-02 (the §8.4 capture decision — evidence-driven, not a prose round)

The only revision kind v1.7.1's freeze anticipated: a measurement-gated
decision coming due. M1 (the four-candidate capture spike, PR #1,
merged `d58e844`) produced the comparison table this decision was
declared to wait for (§11 measurement-gate table; `docs/capture-spike.md`).
Incorporated:

1. **§8.4 decided: capture = custom VFS / WAL-frame capture, paired
   with an in-process commit-boundary witness.** Grounds, in §2.2
   order: the only candidate with unconditional evidence (zero
   divergences over the full matrix; zero violations in exhaustive
   disk-level crash sweeps; "emitted ⇒ durable" at every boundary
   within the declared non-lying fault contract, §10.6);
   §8.3 Pages produced natively (no logical→Pages transformation and no
   replay-format surface — M1 itemized that surface for the logical
   candidates); the ~12× captured-byte cost accepted with the density
   argument stated honestly (hibernated footprint is bounded by LTX
   compaction; hot-path bytes are a measured M2 input). libSQL virtual
   WAL rejected as a dependency while its seam shape is adopted as
   corroboration; hooks rejected (replay format + no durability
   signal); session changesets rejected (PK-less silent hole vs
   arbitrary user SQL)
2. **The logical-commit-identity limit closed by design, not
   heuristic**: WAL padding copies vs identical adjacent commits are
   indistinguishable from the VFS seam (proved in M1; the wal-index
   *memory* is heap-backed and unreadable under the `EXCLUSIVE` pin)
   and envelope cardinality is semantic (§3.3), so an engine-level
   commit-boundary witness is paired with the VFS — primary candidate
   `sqlite3_wal_hook` (a supported *post-commit* signal carrying the
   WAL frame count, available under the pin), with
   `sqlite3_commit_hook` demoted to a pre-commit cross-check. A
   boundary signal only — none of the hook candidate's capture costs.
   The composition is new design and is pinned as an executable M2
   gate (countable-commit bijection, zero-record case enumeration,
   txid progression, and page-set/envelope binding as *identity*
   against driver-derived expectations — §11). The PR #2 review added
   the normative failure split — pre-commit abort = rollback = no
   record; **post-commit witness/pairing failure = the commit exists =
   poison-and-kill** (commit occurrence is a WAL-boundary fact, not an
   SQL API result; recovery is §6.2.1's kill-and-rebuild) — and
   process-crash failpoints in the post-sync pairing window that
   xSync-anchored sweeps cannot reach
3. **Capture-layer durability/recovery ownership stated**: the durable
   sink is the tier's witness set — Tier 1: the bucket PUT (§6.2
   step 3); Tier 2: the relay write quorum with collection-and-seal
   recovery (§6.6, invariant 4); Tier 0: the local store. "Capture"
   stays a non-durable frontier stage (§3.2) held by the output gate;
   recovery is rebuild from the tier-defined durable frontier (§6.2.1
   / invariant 13) — local WAL lead beyond that frontier is discarded
   (never acked, by the gate; Tier 2's acked-but-unarchived state is
   recovered by collection, not from the local WAL, and a non-clean
   Tier 2 restart re-opens only through an epoch transition/seal —
   self-takeover per §6.5, relay details remaining M5's), so the
   production layer has no cold-attach/re-emission path. To make the
   rebuild rule actually cover this, invariant 13 is generalized from
   fenced activations to any non-clean activation stop (§6.2.1/§10.5
   — a strengthening). M1's DurableSink and cold-attach
   reconciliation are classified as harness machinery (and the Tier 0
   prototype)
4. **Production pins recorded** (§8.4): `journal_mode=WAL`,
   `locking_mode=EXCLUSIVE`, `synchronous=EXTRA`, single connection,
   and exactly one database (`ATTACH` outside the cell SQL contract,
   authorizer-enforced — load-bearing for the witness's
   one-signal-per-commit property) — the spike-swept configuration.
   The pins generalize into a pin-preserving SQL policy: every
   SQL-reachable pin mutation is denied, because `PRAGMA
   wal_autocheckpoint` would overwrite the registered witness via
   `sqlite3_wal_autocheckpoint()`. Plain `VACUUM` moved out of the
   user SQL contract into a runtime-owned maintenance operation —
   the PR #2 probes on the exact bundled 3.53.2 refuted the draft's
   authorizer-bypass claim (the internal vacuum attach's tuple is
   indistinguishable from user `ATTACH ''`) and then showed a
   duration-scoped window is ambient to SQL-reentrant callbacks and
   a naive first-match permit can be preempted from a trace callback
   before the internal attach, so the mechanism is a parser-verified
   **single-use capability with negative authentication**: an
   SQLite-ABI trampoline (the ABI hands callbacks the connection, so
   confinement is enforced at the runtime's code boundary — the raw
   handle never crossing the trampoline API) plus a
   connection-owned callback-depth guard with prior-depth semantics
   (a boolean self-denies: the authorizer's own trampoline frame
   would block the legitimate internal attach; the permit —
   likewise connection-owned, bound to connection + statement +
   step — is consumable only at the authorizer's
   `prior_depth == 0`) make the permit consumable only while no
   other SQL can run on the connection (positive authentication is
   impossible — the tuples are identical). The guard lives in a
   pre-open sidecar retained through zombie destruction (VFS and
   destructor callbacks outlive the wrapper's view of the
   connection), with identity via per-open proxy VFS and release via
   refcount + destruction sentinel; a sole-executor critical section
   spans validation → arm → step → disarm (the wrapper-side gaps
   around `sqlite3_step()` are outside SQLite's mutex), with
   executor entry from callback context fail-fast-forbidden
   (deadlock freedom) and every trampoline no-unwind at the C ABI
   (panic ⇒ poison-and-kill); disarmed on every unwind path;
   `VACUUM INTO` denied.
   DELETE-mode capture retained as harness evidence only;
   `synchronous=NORMAL` and multi-connection WAL moved to §12
5. **The M1-review out-of-matrix cases folded into the standing
   acceptance matrix** (generated columns VIRTUAL/STORED, `ROLLBACK TO`
   × DDL, trigger auto-drop lifecycle, quoted/`IF EXISTS` identifiers,
   incremental blob I/O, the monotonic state witness), and the M2 gates
   extended to re-run the M1 harness against the composed production
   component (§11)
6. Consistency propagation: the TL;DR capture bullet, the §2.4 decision
   row, the §11 M2 implement/gates lists, the measurement-gate table
   row marked decided, §12 additions, and the Follow-ups spike item
   closed. The header's scope statement names the revision's three
   cross-cutting consequences explicitly (the cell SQL contract
   excludes `ATTACH`, every pin-mutating PRAGMA, and plain `VACUUM` —
   runtime-owned behind the scoped window; non-clean Tier 2 restart =
   epoch transition; invariant 13 generalized to any non-clean
   activation stop), and the one-connection pin's normative home is
   §8.4's Production pins paragraph

The revision's external review ran six rounds (Codex, 2026-08-02):
5 P1 + 1 P2, then 4 P1 + 1 P2, 2 P2, 1 P1 + 2 P2, 1 P2, and
**APPROVE at round 6 with no findings**; post-APPROVE adversarial
review rounds on PR #2 then reopened and amended the revision (the
post-commit failure semantics, the post-sync crash-window failpoints,
and the runtime-owned `VACUUM` single-use capability, above), all
folded in before merge — the rounds are tallied in
`docs/reviews/design-v1.8-codex-review.md`. **v1.8 re-freezes the
document at PR #2's merge.** The next anticipated revisions remain the
ObjectIncarnation transition protocol (before M4) and
measurement-gated decisions as they come due (§11).

## Evidence / sources

- [SQLite in Durable Objects](https://blog.cloudflare.com/sqlite-in-durable-objects/)
  — 5 followers/3 ACKs, ≤10s/16MB batching, the output gate (quoted in
  §4 / Appendix A)
- [Durable Objects: Easy, Fast, Correct](https://blog.cloudflare.com/durable-objects-easy-fast-correct-choose-three/)
  — the origin of input/output gates
- [SQLite VFS](https://www.sqlite.org/vfs.html) /
  [SQLite Testing](https://www.sqlite.org/testing.html) — crash/power-loss
  simulation via test VFSes
- [Aurora quorum](https://aws.amazon.com/blogs/database/amazon-aurora-under-the-hood-quorum-and-correlated-failure/)
- [SlateDB manifest RFC](https://slatedb.io/rfcs/0001-manifest/) —
  fencing in the data path
- [WarpStream architecture](https://docs.warpstream.com/warpstream/overview/architecture)
- [superfly/ltx](https://github.com/superfly/ltx)
- [Disk Paxos (Gafni & Lamport)](https://lamport.azurewebsites.net/pubs/disk-paxos.pdf)
- Measurements from a private reference implementation: per-node lease
  economics, sidecar RSS ~2.5MB/db, active ≈ RAM/3MB, restore 40–62ms,
  replica-verified hibernation, the op-enqueue async-runtime structure

## Follow-ups

- [ ] Write the own/head/lease TLA+/Quint spec (~200 lines) and put
  exhaustive TLC/Apalache checking in CI (an M0 gate). The model must
  include the authority gate (invariant 10), ActivationId (12), the
  degradation frontier condition (11), the takeover head-CAS race (the
  §5.5 loop), the lease skew inequality (§6.8), ambiguous CAS responses,
  and the comparison of the two config-epoch options (§6.5)
- [ ] Design details of the wake-index reconciliation (loss detection /
  repair) job
- [ ] Fix the concrete form of alarm_token (hash vs random 128-bit) with
  collision analysis
- [ ] The complete ambiguous-CAS decision table (including post-timeout
  resend conditions — an M0 deliverable)
- [ ] Decide the wake/outbox implementation unit and fix the wake_token
  schema (M0 — first choice: 1 commit = 1 drain entry)
- [ ] Formalize CLOSING-drain GC liveness (exhaustive coverage of
  staleness determination via head-basis movement, lease expiry, and
  owner cleanup)
- [ ] Detailed design of the certificate's egress-capability
  implementation (single-use consumption by the platform shell; M0–M3)
- [ ] Specify the ObjectIncarnation transition protocol (before M4)
- [x] The four-candidate capture spike (including libSQL's virtual WAL)
  under the M1 harness — done (M1, `docs/capture-spike.md`); the
  decision is incorporated as v1.8 §8.4
- [ ] Measure gate hold / PUT costs (inputs to optimizations 1/2 and
  Tier 2 decisions)
- [ ] Fault-contract document v1 (sector tears, S3 ABA/409, R2
  1 write/s, relay fsync lies)
- [ ] A stateright model of relay seal/reconfiguration (before starting
  M5)
- [ ] Back-porting decisions into the reference implementation (e.g.,
  closing the gate today with a replication sync barrier) are tracked
  separately

## Notes

- This document is written as an independent design document, not as a
  proposal to any implementation. Reference-implementation-specific
  migration ordering is deliberately kept out of the body and confined
  to Follow-ups and Appendix C.
- No private implementation details or credentials are included.
