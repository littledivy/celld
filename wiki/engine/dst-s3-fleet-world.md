# Whole-system DST S3 fleet World

Status: implemented and current through the S5b filesystem checkpoint,
2026-08-20.

S3 runs two or three complete node executors in one deterministic World. Each
node has its own incarnation domain, Actor, clocks, RNG streams, host services,
local directory, bucket facade, ownership adapter, `LtxRepl`,
`NodeLogManager`, `FleetShipper`, and `FollowerStore`. The World uses the one
shipping node-lease policy; the retired lazy and shadow modes are not coverage
dimensions.

This is the first slice that makes multi-node and fleet-proof claims. The World
still scripts the JavaScript cell body, and it does not claim a real peer wire
or physical filesystem behavior.

## Frozen member-transport seam

`LogTransport` is the one production-used member POST boundary. Production
installs `SignedPeerTransport`, which retains the `reqwest` client, PeerAuth
signing, response validation, HTTP-status classification, and request deadline.
The private constructor injects the World transport only under
`celld_internal_tests`.

The World dispatches the production append decoder, tail encoder, JSON seal and
tail controls, and real `FollowerStore` handlers. It records follower state
before it delivers an append reply. A tape can deliver, duplicate, delay,
refuse, rate-limit, lose, or time out a request, and it can partition one
directed member link.

This seam does not simulate HTTP framing, TLS, `reqwest` connection reuse,
socket timeouts, PeerAuth signatures, nonces, or the replay cache. Process tests
remain authoritative for those surfaces. The executable boundary audit pins
the five production markers and the one test-only replacement.

## Session and folded-log contract

Every wire leader is the generation-qualified `<node>/<generation>` session.
Follower fragments therefore live below a session directory and cannot collide
with fragments from a restarted process. Fragment GC enumerates both these
nested sessions and the former flat identity used during an upgrade.

The node-log record is folded into `nodes/<node>.json`. The World reads and
writes the folded `log` field through the matching ownership generation. Its
`OwnLog` adapter nudges the Actor and waits for the lease CAS, so the World
drives the Actor mailbox while a log operation is pending.

## Fleet proof and bucket proof

The accepted fleet tape recruits node-b and node-c, opens an active record,
appends a real LTX entry to both followers, persists both fragments, and
releases the write through write-all/ack-all proof. The trace records every
follower-persistence observation before it records the released fleet proof.

A faulted member schedule degrades the leader and falls back to a bucket proof.
That proof does not release directly. The real Actor performs the C1 ownership
read after the LTX upload, and it rejects the response when a peer has taken
the cell. The named `CelldPersistence` split-brain tape keeps both Actors local
during that overlap and proves that the old Actor cannot acknowledge its
bucket proof.

These observations bind `INV-PROOF-SOURCE-GATE`, `INV-ACKED-COVERED`, and
`INV-RECORD-GATE` to the executor. The recovery, reconfiguration, and GC tapes
also cover log-epoch monotonicity, recovery pinning, activation fencing, and
safe collection.

## Named fleet tapes

| tape | real executor boundary |
| --- | --- |
| R2 crash before seal | an accepted LTX PUT commits after node-a is quarantined, and node-b takes over and restores the row |
| R3 late prefix | a later stale upload extends the contiguous prefix, the next restorer reads the full prefix, and no retired epoch-seal object appears |
| R4 takeover | C1 rejects node-a after ownership moves, and the rejection does not depend on an epoch-seal object |
| BUG-1 | an initial lease CAS returns late, but the Actor fence stays anchored at the sampled deadline |
| BUG-2 | a renewal commits after the prior expiry, but the Actor fences instead of resurrecting authority |
| BUG-3 | an initial lease create lands expired, installs no authority, and arms only a retry |
| BUG-4 | a failed initial create performs ambiguity read-back, retries, and becomes authoritative |
| `CelldPersistence` split brain | node-a and node-b overlap as local Actors, but node-a's pending bucket proof fails C1 |
| clock skew | node-b takes over on its advanced wall clock, and node-a stops serving at its monotonic fence |

The R2 through R4, BUG-1 through BUG-4, and split-brain tapes run twice and
require the same result and trace hash. The clock tape applies a backward wall
step and a monotonic suspend window to one node without moving another node's
clocks.

## Lifecycle and convergence

A logical crash quarantines one incarnation's tasks, timers, and future bucket
calls. The retained-disk branch is explicitly a simulated clean reload: it
closes the current node log before quarantine, copies visible directory bytes,
and supplies the prior generation to the successor. It does not claim that an
arbitrary crash can resume local state.

The disk-loss branch starts with an empty directory and a new generation. Both
branches create a new domain, task tree, RNG stream, store facade, and complete
node-log stack. A successor recovers predecessor logs before its Actor starts,
and both branches restore the proven row.

Additional named tapes cover these mechanisms:

- harness-mediated `Route::Remote`, duplication, refusal invalidation, and
  target execution;
- cross-node route cancellation while an ownership read is in flight;
- `ReleaseAll`, zero drain accounting, ownership release, and peer takeover;
- orphaned wake-entry adoption and consumption;
- dead-generation marker reconciliation and node-record retirement;
- per-node store partition and heal while an incarnation remains alive;
- current-session reopen, active amnesia, graceful close, bundle credit,
  per-cell coverage, and reconfiguration.

## S3 engine teeth

All thirteen S3 hooks are test-only, schedule-armed, and absent from a normal
build. Each positive executor tape passes, and each armed variant produces its
required bad observation twice.

| engine tooth | red observation |
| --- | --- |
| suppress a `releasing()` decrement | drain remains nonzero |
| skip the bucket-proof C1 read | an orphaned bucket proof releases |
| skip the takeover interlock | restore starts before the prior log marker is recovered |
| skip the post-PUT bundle record read | an invalidated bundle receives credit |
| skip `observe_epoch` | prior-epoch coverage truncates the first new-epoch follower row |
| clear capture-to-credit in-flight early | reconfiguration observes a shipped but uncredited batch as idle |
| delete an uncovered bundle | a restorable row loses its bundle witness |
| collect an open current fragment | the active fragment disappears |
| use credited bundle coverage for graceful seal | an incomplete per-cell frontier seals |
| accept append past a follower seal | a fenced leader extends the fragment |
| filter recovery bundles by record epoch | an older retained bundle is omitted |
| seal an amnesiac active ensemble without a loss record | acknowledged loss becomes silent |
| skip the activation-fence CAS | fleet credit appears while the record remains inactive |

Lease folding removed the former foreign-open reopen tooth. Maintenance now
reopens only the current session's folded record, and S3 verifies that positive
contract without inventing a sabotage that production cannot reach.

## Seed sweep and formal ratchets

The dedicated test runs 64 master seeds twice. The derivation covers two and
three nodes, fleet and bucket proofs, member and store partitions, and simulated
clean-reload and disk-loss successors. It requires an identical result and
trace hash for every replay. The ordinary private Cargo invocation ignores the
test, so its 128 complete Worlds do not contend with the other private Rust
tests. `tests/run.ts` follows that invocation with the serial `s3-sweep` stage.
The stage uses one libtest thread and defaults `CELLD_S3_SEEDS` to 64.

The S3 module passes 35 ordinary tests, and the private gate also runs the
serial 64-seed sweep. The TLA+ fast set returns every pinned pass and
expected-fail verdict. The boundary audit reports 763 classified sites and
zero unclassified sites, including the six member-transport markers.

The local acceptance also runs both Rust formatters and strict Clippy gates,
the public engine tests, and the repository check, test, and private-test
tasks. The private-test task owns the serial S3 sweep stage. The SimStore
conformance lane tests the model. The separate Versity lane exercises the
shipping `celld-ltx` S3 client and can skip when Docker is not available; it
does not validate SimStore.

## Reset-seal candidate status

The reset-seal candidate and its R3-prime counterexample remain external design
evidence. S3 follows the current no-epoch-seal restore policy and does not make
the candidate an implementation claim.

## Scope limits and external gates

The World has no V8, real request-forwarding codec, authenticated peer wire,
real socket, physical follower disk, torn write, kernel page cache, or
`SIGKILL`. Credentialed cloud probes, CMCP activation, production deployment,
release-lab qualification, nightly long horizons, and the standing swarm
remain external.

S4 owns replay artifacts, shrinking, and dedicated CI lanes. Later storage
slices own SQLite VFS faults, filesystem ordering, and subprocess-kill
validation. Those changes are not part of S3.
