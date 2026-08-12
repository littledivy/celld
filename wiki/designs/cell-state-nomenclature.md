# Cell state nomenclature

**Status: PROPOSED (2026-08-05).** ry set the five-state model; this page is
the audit of where the project contradicts it and the plan to fix it.

## The five states

1. **active, in-memory** — running, handling requests.
2. **idle, in-memory, hibernatable** — done working, meets the hibernation
   criteria.
3. **idle, in-memory, non-hibernatable** — done working, does not meet them.
4. **hibernated** — left memory, but the WebSocket clients stay connected,
   parked at the network layer, and the runtime has not moved the object off
   its host.
5. **inactive** — gone from the host entirely, needs a cold start. The initial
   state of every Durable Object.

ry, 2026-08-05, and this is the part the codebase gets wrong:

> When hibernated, in-memory state is discarded, and the next request re-runs
> `constructor()` — exactly like a cold start. From inside the object, waking
> from hibernation and cold-starting are indistinguishable. The only real
> difference is external: hibernated objects keep their websocket clients
> connected, parked at the network layer, and the runtime hasn't yet decided
> to move you off the host.

So **hibernation preserves nothing in memory.** Any page implying that a
hibernated cell is cheaply parked, or that its wake skips a cold start, is
wrong. State 4 and state 5 differ only in two external facts: sockets are
still connected, and the cell is still on this host.

## Cloudflare's exact words

From the [Durable Object lifecycle
page](https://developers.cloudflare.com/durable-objects/concepts/durable-object-lifecycle/),
verbatim, because paraphrase is how this drifted in the first place:

- **Inactive** — "The Durable Object is completely removed from the host
  process and might need to cold start."
- **Hibernated** — "The Durable Object is removed from memory. Hibernated
  WebSocket connections stay connected."
- **Idle, in-memory hibernateable** — "The Durable Object waits for the next
  incoming request/event and satisfies the criteria for hibernation."
- **Idle, in-memory non-hibernateable** — "The Durable Object waits for the
  next incoming request/event, but does not satisfy the criteria for
  hibernation."
- **Active, in-memory** — "The Durable Object runs, in memory, and handles
  incoming requests."

Cloudflare's timings: hibernation removes the object from memory after about
10 seconds; eviction removes it from the host entirely after about 70 to 140
seconds.

### "Evict" means different things to us and to Cloudflare

This is the trap, and it is why `Phase::OwnedDormant` must NOT be renamed to
`Evicted`:

- **Cloudflare evicts a cell off its host.** Eviction is the transition that
  produces **Inactive**. Hibernation is the earlier, separate transition that
  merely removes it from memory.
- **celld evicts a cell out of memory.** `Event::Evict`, `StopCause::Evict`
  and `CELLD_IDLE_EVICT_S` all produce `Phase::Dormant` — still owned, still
  on this node. Publishing the cell unowned is a further step, and celld calls
  that *shedding*.

So a celld eviction is closer to a Cloudflare hibernation, and a celld shed is
closer to a Cloudflare eviction. Naming the still-owned phase `Evicted` would
have asserted the Cloudflare meaning and been exactly wrong.

### workerd's internal "inactive" is a different state again

`~/src/workerd` uses the word for the idle transition, not for state 5.
`RequestTracker::Hooks::inactive()` (`src/workerd/io/request-tracker.h:19`)
fires when the active request count reaches zero — states 2 and 3. Its
implementation in `src/workerd/server/server.c++:499` then starts a shutdown
task if the namespace is evictable, and deliberately keeps the hibernation
manager alive across that shutdown:

> "The hibernation manager needs to survive actor eviction and be passed to
> the actor constructor next time we create it."

That single comment is the mechanism behind state 4: the isolate goes, the
socket manager stays, and the constructor runs again on the next event.
Anyone reading workerd for vocabulary will find "inactive" meaning *idle* and
should not carry that back here — the public lifecycle page is the contract we
match.

## The root error

The project treats "hibernated" as a synonym for "evicted from memory".
Hibernation is not the transition — **eviction** is. Hibernation is one of the
two states eviction can land in, and it is the rarer one. Almost every
"hibernated cell" in the repo is an inactive cell.

`wiki/engine/websocket-hibernation.md:46` states the wrong model outright:
"Our model is 'hibernation = eviction; the isolate is destroyed, SQLite
persists'". That sentence is the source the rest of the wiki inherits.

## celld already implements the distinction; it cannot say it

The logic core encodes both states and has no name for either:

- `validate()` (`logic/lib.rs:1381`) permits `Hibernatable` sockets on a
  non-resident cell and forbids `Regular`/`Outbound` ones. `is_active()`
  (`lib.rs:1414`) ignores hibernatable sockets, so eviction proceeds while
  they stay open. `runtime_stopped` does not clear `cell.websockets`.
- Therefore an evicted cell is **state 4 iff `websockets` is non-empty** and
  state 5 otherwise — and `Phase` is `OwnedDormant`/`Dormant` in both cases.
- The two `Phase` variants track the *other* axis, on-host versus off-host:
  `OwnedDormant` still holds the lease, `Dormant` does not.

So the two axes ry names — sockets parked, still on this host — exist
separately in the code and are never combined into one word.

## Four contradictions that prove the confusion is real

1. `wiki/market/cost.md:34` calls a cell "unowned when idle", then line 38
   prices its activation as "wake from hibernation p50 1.9 ms". Unowned is
   inactive by definition. The number is a cold start.
2. `tests/dst/src/lazy_node_lease.rs:201` is named
   `lazy_lease_renews_while_resident_then_releases_after_hibernation`. The
   test asserts the lease **releases** — which under the corrected definition
   means the cell is not hibernated.
3. `logic/lib.rs:1428` uses the word in both senses inside one sentence:
   "Hibernated cells do not pin a lazy lease by themselves, but a host-held
   WebSocket does even after its isolate has hibernated." The first clause
   means inactive; the second means hibernated.
4. `control-plane/` renders a bucket-only cell (`epoch: null`) as
   "hibernated" in the fleet inventory
   (`tests/control-plane/html_test.ts:257`). That is state 5 wearing state
   4's name in the operator UI.

## A pricing claim that is now wrong

`wiki/commercial/economics.md:20` says "hibernated cells are free" and
`market/product-shape.md:92` says they "should not be charged as resident
compute". But a host-held hibernatable WebSocket keeps the node lease renewing
(`tests/runtime/runtime_modes.ts:6782`), so **state 4 is not free** — it pins
a node. Inactive cells are the free ones. If CMCP ever meters, these two
sentences promise the wrong thing.

## The naming collision to resolve first

"inactive" is already taken at the node level: `NodeAuthority::Inactive` and
`HeldNodeLease.inactive_since_mono_ms` mean "lazy node lease not currently
held", across roughly fifteen sites. Adopting "inactive" for cell state 5
without renaming these gives the project's flagship term two meanings.

Proposal: rename the node-lease vocabulary first — `inactive_since_mono_ms` →
`idle_since_mono_ms`, `NodeAuthority::Inactive` → `NodeAuthority::Lapsed`.
`NodeAuthority` is private, so this is non-breaking.

## The vocabulary

Public surface (`celld/docs/`, `celld/README.md`, landing) — five words:

- **active** — in memory, doing work.
- **idle** — in memory, doing no work.
- **hibernated** — left memory; WebSocket clients stay connected and the cell
  stays on its node. The next event re-runs the constructor, and the wake
  performs zero bucket operations.
- **inactive** — exists only as an object in the bucket. The initial state of
  every cell; a request performs a cold activation that restores it.
- **resident** — the umbrella for active and idle. The unit of RAM density
  and of cost.

"hibernatable" survives only as the Cloudflare API name for the WebSocket
feature. Internally, prefer the engine's own unambiguous words —
**evicted**, **dormant**, **owned-dormant** — and reserve "hibernated" for the
surviving-socket case.

## Plan

**Step 0 — unblock the word.** Rename the node-lease "inactive" vocabulary.
Non-breaking, private enum.

**Step 1 — definitions first.** Record a dated terminology note in the landing
commit's message (the precedent is the 2026-08-01 dead-node-reconciliation
note, now in the retired log in git history) and fix `wiki/index.md`, since everything else
cites them.

**Step 2 — the load-bearing pages**, whose numbers are quoted elsewhere:
`market/cost.md`, `commercial/economics.md`, `release/spec-sheet.md`,
`engine/replication.md`, `engine/alarms.md`, and the model statement at
`engine/websocket-hibernation.md:46`. These need rethinking, not word
swaps — the density and RSS numbers measured evicted cells with node
bookkeeping still present, which is neither state cleanly, so the honest
label is "evicted" and the page must say what was measured.

**Step 3 — the public surface.** The highest-traffic errors, in order: the
schematic label "10,000s of hibernated cells" and its alt text; the spec row
"Idle (hibernated) cell cost"; `celld/docs/README.md:19` "An idle cell
hibernates to the bucket"; `celld/README.md:11` "Idle cells hibernate to
nearly nothing". All four mean inactive.

  Also add the missing companion number. "Wake a hibernated cell ~4 ms" is
  correctly labelled and is a genuine state-4 measurement (ownership retained,
  zero bucket ops), but the page never states the state-5 cost — a cold
  activation restores from the bucket, measured 1.35 s for a 62 MB cell
  (`celld/docs/testing.md:120`). Without it, a reader takes 4 ms for the cold
  start, which is off by orders of magnitude.

**Step 4 — mechanical wiki sweep**, roughly fifteen files.

**Step 5 — free test renames**: six files whose test names lie and whose names
nothing asserts. Note the one test that earns the word and must keep it:
`tests/runtime/celld.ts:2268`, "reactivates a hibernated chatroom from a
WebSocket frame" — the client socket survives `/evict/` and a frame on it
reactivates the cell. That is state 4.

**Step 6 — engine rename**, its own decision because it is operator-visible:
`Config::max_hibernations` → `max_evictions` (public API of `celld-logic`),
`CELLD_HIBERNATIONS` → `CELLD_EVICTIONS`, `RuntimeManager::hibernate` →
`evict`, `LtxReplicator::hibernate` → `evict`, `stop_cell(hibernate:)` →
`evict:`, and the log lines and error strings. The engine's own help text
already says "Concurrent evictions" for `CELLD_HIBERNATIONS`, so this is a
restoration rather than an invention.

## What landed in the engine, 2026-08-05

Steps 0, 1 and 6 are done for `celld-logic` and the `celld` crate:

- `Phase::Dormant` → **`Phase::Inactive`** — out of memory, owned by nobody.
  Matches Cloudflare's state 5 exactly.
- `Phase::OwnedDormant` → **`Phase::Dormant`** — out of memory, still owned
  here, so the cell has not left its host. Deliberately not `Evicted`, for the
  reason above. Cloudflare has no name for this state without sockets, so
  celld keeps a neutral one.
- **`Core::is_hibernated(id)`** — new. `Phase::Dormant` plus a surviving
  `WebSocketKind::Hibernatable` socket. The first time the code can state
  state 4 rather than imply it.
- `NodeAuthority::Inactive` → `Lapsed`, `inactive_since_mono_ms` →
  `idle_since_mono_ms`, so "inactive" means one thing in this codebase.
- `Config::max_hibernations` → `max_evictions`; `hibernation_permits` →
  `eviction_permits`; `hibernation_refused_mono_ms` →
  `eviction_refused_mono_ms`. These bound every eviction, not only the ones
  landing in state 4.
- `RuntimeManager::hibernate` and `LtxReplicator::hibernate` → `evict`.
- `CELLD_HIBERNATIONS` → **`CELLD_EVICTIONS`**. The compatibility fallback
  was removed after the fleet and examples moved to the precise name.
- The preserved snapshot extension `.hibernated` → **`.evicted`**, with the
  old name still read, so an upgrade reuses the snapshots already on disk
  instead of restoring every cell from the bucket.

Still open: `Phase::Inactive` is now correct but the *initial* state of a cell
is constructed as `Phase::Inactive`, which is right; audit that nothing
depended on the old name meaning "never seen". The public docs, landing page
beyond the schematic, and the wiki sweep are steps 2 to 5 and remain.

## Breaking surface

`Config::max_hibernations` (public API, exported verbatim on release),
`CELLD_HIBERNATIONS` (operator env var), the `.hibernated` on-disk snapshot
extension (a hard rename discards every warm local cache on upgrade — safe,
because the bucket is authoritative, but every cell then pays one restore),
the control-plane `"hibernated"` UI state, and `Phase::Dormant` if renamed.
Everything else is internal or prose.

## Not touched

`wiki/history/` keeps its original wording — it is a dated archive, and
`wiki/index.md` already carries that rule. The retired log is frozen in git
history; the
terminology note lands in the commit message. `tests/workerd/**` uses the upstream
Cloudflare sense throughout. `tests/p0/` filenames stay, because the dated
reports in `history/p0/` link them.
