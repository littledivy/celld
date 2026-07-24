# `actor-block-concurrency-depth-test` case ledger

Derived from Cloudflare Workerd
`src/workerd/api/tests/actor-block-concurrency-depth-test.{wd-test,js}` at
`191a27f941300dd8956f2afeb66c10a651108c0b` (Apache-2.0).

The executable raw-V8 translation is in `actor_sqlite_runtime.rs`, with its
worker fixture in `actor-sqlite-runtime.js`.

- [x] Entering 63 critical sections and probing once more succeeds at the
  maximum legal depth of 64.
- [x] Entering 64 critical sections and probing once more throws
  `blockConcurrencyWhile() calls are nested too deeply.`
- [x] Catching that depth error unwinds every surrounding section; a later
  shallow call on the same actor succeeds, proving the input gate was not
  broken.

Adjacent lifecycle coverage derived from the documented Durable Object state
contract:

- [x] A synchronous callback failure rejects the current event and evicts the
  failed in-memory actor instance.
- [x] Catching the returned rejection inside the handler does not cancel the
  reset; the next event receives a fresh instance.
- [x] Actor SQLite state remains intact across the reset.
- [x] A failed constructor initialization block rejects the first event, and
  the next event retries initialization on a fresh actor.
- [x] A block that remains pending past the watchdog deadline rejects with
  Workerd's canonical timeout message, resets the in-memory actor, and preserves
  already-committed SQLite state.

Cells-specific implementation note: the first critical section still queues on
the actor's gate, so unrelated events wait. A call made from inside the active
section executes reentrantly and increments an integer depth counter rather
than appending a promise behind its own parent. This removes both the deadlock
and the extra promise-chain allocation at each nested level. The depth check is
constant time. Instance lookup and eviction happen only on the rejection path,
so successful dispatches pay no reset-related branch.
