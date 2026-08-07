# AbortSignal over RPC is absent, and the suite that proves it costs 5 minutes

**Status: RECORDED (2026-08-06).** `abortsignal-test.js` was vendored, run,
and then *removed* rather than landed. Both halves of that decision matter.

## What running it found

24 groups; **9 fail**. Two are core `AbortSignal`, seven are
`AbortSignal` crossing JS RPC:

- `abortcontroller` — `new AbortSignal()` must throw `TypeError: Illegal
  constructor`; celld allowed direct construction. **Fixed** — the
  constructor now demands an internal brand that only `AbortController`
  and the static factories hold.
- `onabortPrototypeProperty` — `'onabort' in AbortSignal.prototype` must
  hold, and `signal.onabort = handler` must survive `delete`. celld's
  `onabort` is a plain own property that **nothing ever invokes**;
  `dispatchEvent` walks registered listeners only. So `signal.onabort =
  fn` is silently inert today. Not fixed: an accessor that adds a listener
  made three passing groups fail (`timedAbort`, `anyAbort`, `anyAbort2`
  each counted two invocations where one was expected), and the cause is
  not yet understood. Recorded rather than guessed at.
- `rpcRequestSignal`, `rpcAbortSignalTimeout`, `rpcAbortSignalAny`,
  `rpcAbortSignalManyClients`, `rpcAbortControllerSignalNoReasonProvided`,
  `rpcCrossRequestSignal`, `rpcDestroySignalUnclean` — a signal passed
  over RPC does not abort the far side. celld brands `AbortSignal` so it
  reaches the RPC lift rather than flattening, but nothing carries the
  abort across.

## Why it is not landed

`rpcRequestSignal` does not fail fast; it **stalls until celld's handler
budget expires**, and the suite takes **302 s**. The rest of the
conformance corpus is ~10 s. Ledgering the group does not help — a
ledgered entry still runs.

Landing it would be a 30x corpus regression for one test that hangs, which
contradicts the rule this repo already applies elsewhere (the
`opt-level = 3` dev-profile override exists because a 62 s suite was
unacceptable). So the file is removed, not left registered-and-ignored and
not left vendored-but-unregistered — that second shape is exactly the trap
`wpt-harness.md` describes, where a suite's absence gets read as "this
surface is untested" instead of "nobody ran it".

## What to do

Implement `AbortSignal` propagation over RPC, then re-vendor: `git show`
this commit has the file, or copy it again from
`~/src/workerd/src/workerd/api/tests/abortsignal-test.js`. The stall
disappears with the feature, because `rpcRequestSignal` stalls *waiting
for an abort that never arrives*.

Until then `cloudflare-compat.md` must not claim `AbortSignal` without
qualification — corrected in the same commit.
