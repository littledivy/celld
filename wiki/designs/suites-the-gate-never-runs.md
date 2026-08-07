# Five suites the private gate never runs, and two of them fail

**Status: FOUND (2026-08-07). Two real failures, unfixed.**

`tests/runtime/runtime_modes.ts` dispatches 51 test functions. Only 46
are reachable under `selectedSuite === "all"`, which is what
`deno task test:private` runs. The other five are reachable only by
naming their suite on the command line, so nothing runs them.

| suite | test | result |
|---|---|---|
| `outbound-ws` | `outboundWebSocketClients` | passes |
| `peer-retry` | `transientlyUnreachableOwnerIsRedispatched` | passes |
| `truncated-body` | `truncatedPeerBodyIsNotReportedAsSuccess` | passes |
| `ws-stress` | `outboundWebSocketsSurviveConcurrentLoad` | **fails** |
| `replication-gate` | `replicationGateHoldsConsumeDelete` | **fails** |

Both failures reproduce against the **release** binary, so neither is
the debug-build artifact described in
`validate-is-quadratic-in-debug.md`.

## `ws-stress` — outbound sockets are leaked under load

```
every outbound socket must be closed while the node is still running:
opened 521, closed 481
40 !== 0
```

Forty outbound WebSockets stayed open while the node was still running.
The test opens 521, so this is about 8%. A socket that outlives its
request pins whatever its cell was holding, which is the shape of a
slow leak on a long-running node rather than a test artifact.

## `replication-gate` — a wake entry is deleted before it is replicated

```
an unreplicated consume must not delete the wake entry
1 !== 0
```

The `"reject"` half of `replicationGateHoldsConsumeDelete` makes the
replicator refuse the upload, then asserts that the consume did not
delete the wake entry. It deleted one. The test's own guard passes
first — `ltx upload failed` is in the log — so the gate was consulted
and did refuse, and the delete happened anyway.

That ordering is a durability claim: a wake entry deleted before its
replication is durable is a wake that can be lost if the node dies in
between. This is the more serious of the two.

## Why they were invisible

The `all` branch is a hand-maintained list of calls, parallel to the
per-suite branches. Adding a test to a named suite does not add it to
`all`; nothing enforces that the two agree. All five of these have a
named suite and were left out of the list.

The check is cheap and mechanical — compare the set of functions called
under `all` against the set called anywhere in the dispatch — which is
how these were found. Worth making the harness assert it at startup, so
the next test that misses the list says so instead of going quiet.

## Not fixed here

Both failures are engine behaviour, not harness bugs, and both want
their own investigation. Recorded rather than repaired so that the next
person starts from a reproduction instead of a suspicion.
