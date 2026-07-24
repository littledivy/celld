# `actor-cache-test.c++` coverage

Upstream:
`src/workerd/io/actor-cache-test.c++` at
`191a27f941300dd8956f2afeb66c10a651108c0b`.

This suite is being translated in upstream order. Status applies to individual
upstream cases:

- `[x]` portable behavior is asserted against Cells
- `[~]` Workerd-internal mechanism absent from Cells, with reason
- `[ ]` not translated yet

## Initial storage operations

- [x] `ActorCache single-key basics` — absent/present reads, overwrite,
  counted delete, and repeated delete.
- [x] `ActorCache multi-key basics` — sorted multi-get with absent keys,
  atomic multi-put, and counted multi-delete.
- [x] `ActorCache more puts` — redundant and overwriting puts preserve the
  expected final value. Workerd's cache-hit/RPC-count observations are omitted.
- [x] `ActorCache more deletes` — present and absent delete counts plus
  put-after-delete.
- [x] `ActorCache more multi-puts` — mixed overwrite/insert and sorted
  multi-get.
- [x] `ActorCache more multi-deletes` — mixed present/absent deletion and
  returned count.
- [~] `ActorCache batching due to maxKeysPerRpc` — Workerd splits remote
  Cap'n Proto RPCs; Cells performs one local SQLite transaction.
- [~] `ActorCache batching due to max storage RPC words` — Workerd's Cap'n
  Proto message-size boundary does not exist in Cells.
- [x] `ActorCache deleteAll()` — all KV is deleted, the alarm can be preserved,
  post-delete writes work, and the explicit delete-alarm form removes it.
- [~] `ActorCache deleteAll() during transaction commit` — a Workerd
  remote-flush race; Cells' local SQLite delete is synchronous.
- [~] `ActorCache deleteAll() again when previous one isn't done yet` — tests
  coalescing two outstanding remote `deleteAll` RPCs, which Cells cannot have.

## Cache scheduling, retries, and output gates

- [~] `ActorCache coalescing` — asserts the exact remote transaction/RPC calls
  produced by the write-back cache.
- [~] `ActorCache canceled deletes are coalesced` — promise cancellation and
  remote write coalescing have no local-SQLite analogue.
- [~] `ActorCache get-put ordering` — controls completion order of concurrent
  remote reads; Cells' storage operations execute synchronously on the cell
  thread.
- [~] `ActorCache put during flush` — Cells has no asynchronous remote flush.
- [~] `ActorCache flush retry`
- [~] `ActorCache output gate blocked during flush`
- [~] `ActorCache output gate bypass`
- [~] `ActorCache output gate bypass on one put but not the next`
- [~] `ActorCache flush hard failure`
- [~] `ActorCache flush hard failure with output gate bypass`
- [~] `ActorCache flush hard failure includes internal error reference id`
  — the preceding flush/output-gate cases inject Workerd storage-RPC failures;
  Cells commits SQLite writes before returning and has no output gate.
- [~] `ActorCache read retry`
- [~] `ActorCache read retry on flush containing only puts`
- [~] `ActorCache read hard fail`
- [~] `ActorCache read cancel`
- [~] `ActorCache get-multiple multiple blocks`
- [~] `ActorCache get-multiple partial retry` — the preceding read cases drive
  Workerd's streaming Cap'n Proto storage RPC and retry/cancellation policy.

## Forward listing

- [x] `ActorCache list()` — half-open range, limits, and endpoint behavior.
- [x] `ActorCache list() all` — unbounded and one-sided ranges.
- [x] `ActorCache list() with limit` — zero, partial, exact, and larger limits.
- [x] `ActorCache list() with limit around negative entries` — absent keys do
  not consume the result limit.
- [x] `ActorCache list() start point is not present` — the first returned key
  is the next key in range.
- [x] `ActorCache list() multiple ranges` — disjoint range boundaries remain
  independent.
- [~] `ActorCache list() with some already-cached keys in range`
- [~] `ActorCache list() with seemingly-redundant dirty entries` — these merge
  delayed remote list blocks with Workerd's positive/negative dirty cache.
- [x] `ActorCache list() starting from known value` — the inclusive start key
  is returned.
- [x] `ActorCache list() starting from unknown value` — listing begins at the
  next stored key.
- [x] `ActorCache list() consecutively, absent midpoint`
- [x] `ActorCache list() consecutively reverse, absent midpoint`
- [x] `ActorCache list() consecutively, present midpoint`
- [x] `ActorCache list() consecutively reverse, present midpoint` — adjacent
  half-open ranges compose in either call order, with or without the midpoint.
- [x] `ActorCache list() starting in known-empty gap`
- [x] `ActorCache list() ending in known-empty gap` — direct range results are
  correct when either boundary falls in an empty interval; Workerd's cached-gap
  RPC-shortening optimization is not reproduced.
- [x] `ActorCache list() with limit and dirty puts that end up past the limit`
  — new values participate in key order before the result limit is applied.
- [x] `ActorCache list() overwrite endpoint`
- [x] `ActorCache list() delete endpoint`
- [x] `ActorCache list() delete endpoint empty range`
- [~] `ActorCache list() interleave streaming with other ops`
- [~] `ActorCache list() end of first block deleted at inopportune time`
- [~] `ActorCache list() retry on failure` — Cells does not receive remote
  storage list blocks and therefore cannot interleave, retry, or mutate between
  those blocks.
- [~] `ActorCache get() of endpoint of previous list() returning negative is cached correctly`
  — regression for Workerd's moved-from negative-cache entry.

## Reverse listing

- [x] `ActorCache listReverse()` — descending half-open range and limits.
- [x] `ActorCache listReverse() all` — descending unbounded and one-sided
  ranges.
- [x] `ActorCache listReverse() with limit`
- [x] `ActorCache listReverse() with limit around negative entries`
- [x] `ActorCache listReverse() start point is not present`
- [x] `ActorCache listReverse() multiple ranges`
- [~] `ActorCache listReverse() with some already-cached keys in range`
- [~] `ActorCache listReverse() with seemingly-redundant dirty entries` — merge
  behavior for Workerd's delayed remote blocks and dirty cache.
- [x] `ActorCache listReverse() starting from known value`
- [x] `ActorCache listReverse() starting from unknown value`
- [x] `ActorCache listReverse() consecutively, absent midpoint`
- [x] `ActorCache listReverse() consecutively reverse, absent midpoint`
- [x] `ActorCache listReverse() consecutively, present midpoint`
- [x] `ActorCache listReverse() consecutively reverse, present midpoint`
- [x] `ActorCache listReverse() starting in known-empty gap`
- [x] `ActorCache listReverse() ending in known-empty gap`
- [x] `ActorCache listReverse() with limit and dirty puts that end up past the limit`
- [x] `ActorCache listReverse() overwrite endpoint`
- [x] `ActorCache listReverse() delete endpoint`
- [~] `ActorCache listReverse() interleave streaming with other ops`
- [~] `ActorCache listReverse() end of first block deleted at inopportune time`
- [~] `ActorCache listReverse() retry on failure` — Cells has no remote
  streaming list blocks to interleave or retry.

LRU/pressure and transaction cases follow these in the upstream source.

## LRU, pressure, and cache bypass

The following cases are Workerd cache implementation tests. Cells keeps no
second in-process KV cache: SQLite's own page cache is below the DO storage
contract and is tested with SQLite/replication-native tests.

- [~] `ActorCache LRU purge` (single-key soft limit)
- [~] `ActorCache LRU purge ordering`
- [~] `ActorCache LRU purge larger`
- [~] `ActorCache LRU purge` (multi-key entry too large to fit)
- [~] `ActorCache evict on timeout`
- [~] `ActorCache backpressure due to dirtyPressureThreshold`
- [~] `ActorCache lru evict entry with known-empty gaps`
- [~] `ActorCache lru evict gap entry with known-empty gaps`
- [~] `ActorCache lru evict entry with trailing known-empty gap (followed by END_GAP)`
- [~] `ActorCache timeout entry with known-empty gaps`
- [~] `ActorCache evictStale entire list with end marker`
- [~] `ActorCache purge everything while listing`
- [~] `ActorCache purge everything while listing; has previous entry`
- [~] `ActorCache exceed hard limit on read`
- [~] `ActorCache exceed hard limit on write`
- [~] `ActorCache skip cache`

## Transactions

- [x] `ActorCache transaction read-through` — point, multi-key, forward-list,
  and reverse-list reads share the transaction snapshot.
- [x] `ActorCache transaction overlay changes` — puts and counted deletes are
  visible inside the transaction and commit atomically.
- [x] `ActorCache transaction overlay changes precached` — the same result
  holds after reading the underlying range before opening the transaction.
- [~] `ActorCache transaction output gate blocked during flush`
- [~] `ActorCache transaction output gate bypass`
- [~] `ActorCache transaction output gate bypass on one put but not the next`
  — Cells commits local SQLite transactions before returning and has no remote
  output gate or `allowUnconfirmed` flush.
- [x] `ActorCache transaction multiple put batches` — translated as an atomic
  multi-call transaction, including rollback of all earlier puts when a later
  write fails. Workerd's RPC batch boundaries are not reproduced.
- [x] `ActorCache transaction multiple counted delete batches` — the delete
  count spans present and absent keys and commits atomically.
- [x] `ActorCache transaction negative list range returns nothing`

## List stream lifetime and non-flushing cache mode

- [~] `ActorCache list stream cancellation` — guards the lifetime of a remote
  Cap'n Proto `ListStream` capability after its owning cache is destroyed.
  Cells lists synchronously from local SQLite and owns no remote stream.
- [~] `ActorCache never-flush` — exercises a Workerd test-only cache mode that
  retains dirty values without a backing storage service. Cells has no
  write-back cache or non-flushing storage mode.

## Alarms and deleteAll ordering

- [x] `ActorCache alarm get/put` — absent, set, replace, due, and delete
  behavior is covered, including atomic alarm-plus-KV commit and rollback.
  Workerd's cache-hit and private alarm-handler-state observations do not apply.
- [x] `ActorCache uncached nonnull alarm get` — an alarm survives closing and
  reopening the SQLite connection and is read back from persisted storage.
- [~] `ActorCache alarm delete when flush fails` — injects retry failures into
  Workerd's asynchronous `deleteAlarm` storage RPC. Cells has no write-back
  alarm flush; each SQLite write completes before returning.
- [x] `ActorCache deleteAll() with deleteAlarm deletes alarm after deleteAll succeeds`
  — KV and alarm tables are deleted atomically and recreated empty.
- [x] `ActorCache deleteAll() without deleteAlarm preserves alarm` — user KV
  is removed while the persisted alarm remains.
- [~] `ActorCache deleteAll() with deleteAlarm does not overwrite subsequent setAlarm`
  — specifically interleaves `setAlarm` while a remote `deleteAll`
  RPC is in flight. Cells' local `deleteAll` is synchronous, so that overlap
  cannot occur; the equivalent old-handler/new-alarm safety invariant is
  covered below.
- [~] `ActorCache deleteAll() with deleteAlarm during alarm handler cancels deferred delete`
- [~] `ActorCache deleteAll() without deleteAlarm during alarm handler preserves deferred delete`
  — both inspect Workerd's private
  `DeferredAlarmDelete` cache state and pre/post-RPC flush ordering. Cells'
  scheduler records alarms directly in SQLite and has no deferred cache state.
- [x] `ActorCache deleteAll() failure with deleteAlarm does not delete alarm`
  — a forced SQLite read-only failure leaves both KV and alarm state intact.
- [~] `ActorCache deleteAll() failure includes internal error reference id` —
  validates Workerd's output-gate exception rewriting and internal log
  reference IDs, neither of which is part of Cells storage.

## Flush, shutdown, and alarm abandonment

- [~] `ActorCache can wait for flush` — Cells has no scheduled or in-flight
  write-back flush to join.
- [~] `ActorCache can shutdown` — tests cancellation and output-gate behavior
  of the Workerd cache object. Cells closes its SQLite connection when a cell
  hibernates and exposes no independent cache lifecycle.
- [~] `ActorCache alarm cleared by abandonAlarm` — `abandonAlarm()` is a
  private handshake between Workerd's AlarmManager and ActorCache. Cells clears
  a successfully fired alarm through its scheduler instead.
- [~] `ActorCache alarm preserved after ALARM_RETRY_MAX_TRIES uncounted (internal) failures`
  — Cells now has the user/infrastructure split (`AlarmRunError`, js.rs) and
  `uncounted_failures_do_not_abandon_alarm` covers it in actor_sqlite.rs; this
  ActorCache-layer variant remains untranslated because the cache layering it
  exercises is workerd-internal.
- [x] `ActorCache abandonAlarm is a no-op when a newer alarm has replaced the abandoned one`
  — translated to Cells' scheduler boundary:
  `clear_alarm_if_due(old_time)` cannot delete a newer re-armed alarm.
- [~] `ActorCache abandonAlarm returns kj::none when no alarm is stored`
- [~] `ActorCache abandonAlarm returns kj::none when alarm is DIRTY, not the uncommitted time`
  — return values and CLEAN/DIRTY state belong to Workerd's
  private write-back cache; Cells has neither an `abandonAlarm()` call nor an
  uncommitted alarm cache.


