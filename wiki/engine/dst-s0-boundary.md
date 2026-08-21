# Whole-system DST S0 boundary

Status: current through the S5b filesystem checkpoint, 2026-08-20.

S0 adds the execution domain, the steppable Actor, and the decision-tape
substrate. It does not add a fault schedule or a distributed-systems coverage
claim. The smoke World records and replays one boot and one request through the
real Actor.

The executable inventory is
[`tests/dst/boundary_audit.ts`](../../tests/dst/boundary_audit.ts). `deno task
check` runs it. The inventory scans both Rust crates and fails when a site has
no classification. Its current verdict is 763 classified sites and zero
unclassified sites.

## Boundary

The S0 World boundary contains these execution paths:

- the Actor mailbox, effect executor, and timer arms;
- ownership and wake-entry effects;
- the LTX replication, compaction, ship, and bundle loops;
- the dead-node GC loop;
- the node-log timers, retries, clocks, and task launches;
- the bucket CAS probe identity and the machine identity generators.

The World replaces the Actor selector and the process connection shell. V8,
the web-platform implementation, the real peer transport, the management
plane, telemetry, and the asset executor stay outside the boundary. The
node-log member-transport boundary joins the World in S3, but its authenticated
HTTP implementation stays outside. S5b adds the in-scope node filesystem. The
SQLite VFS and dependency-owned file operations stay outside this inventory.
The execution facade owns the production filesystem-capability probe. The
simulation facade returns the fleet component limit without reading the host.

## Member-transport inventory

S3 freezes `LogTransport` as the one member-POST boundary used by production
and the World. The audit classifies the trait, `SignedPeerTransport`, its
implementation, the production installation, and the shared constructor as
five migrated sites. It classifies the `celld_internal_tests` constructor as
one replaced site. The World dispatches production codecs and follower
handlers, but it does not claim HTTP framing, PeerAuth, or socket behavior.

## Spawn and blocking inventory

| classification | sites | reason |
| --- | --- | --- |
| migrated | Actor effect jobs and local reload; `ltx_repl` loops, capture jobs, and compaction; `node_log` maintenance, repair, and GC jobs; wake and dead-node-GC jobs; the startup jobs named by the design | `asyncrt::spawn`, `asyncrt::blocking`, and `asyncrt::block_on` give each job a domain-owned identity and executor |
| migrated | `celld-ltx` compactor reads and CPU work | `LtxHost::read_file` and `LtxHost::run_blocking` route through the celld domain on the engine path |
| outside-with-reason | `asyncrt.rs` | this file is the production backend, so it owns Tokio task and blocking calls and the deterministic lane threads |
| outside-with-reason | `celld-ltx::host` | the lower crate keeps a default Tokio backend for its public stand-alone tests; celld always injects an `LtxHost` |
| outside-with-reason | `main.rs` and `main/*` | the process and connection shell does not execute in the World |
| outside-with-reason | `js*`, `runtime.rs`, `pool.rs`, and `storage.rs` | these files implement the V8 `CellHost` arm, which S0 does not simulate |
| outside-with-reason | `assets.rs` | asset filesystem and cache work is not an Actor decision path |
| outside-with-reason | `control_plane.rs`, `deploy.rs`, and `fleet.rs` | management and deployment tasks are not serving-path World tasks |
| outside-with-reason | `peer_auth.rs`, `peer_probe.rs`, and `ws_client.rs` | the real authenticated transport is replaced by later World transports |
| outside-with-reason | `telemetry.rs` | observability pumps do not feed an Actor decision |
| outside-with-reason | `celld-ltx` integration tests | each test owns its host runtime and is not an engine execution path |

No boundary module calls a raw Tokio spawn or blocking API. Clippy enforces
that rule for ordinary and private builds.

## Clock, RNG, counter, and identity inventory

The domain now owns the wall and monotonic clocks used by the Actor,
`ownership_store`, `wake`, `dead_node_gc`, `ltx_repl`, and `node_log`. The
production arm delegates to `SystemTime`, `Instant`, and Tokio time. The
simulation arm reads one clock pair per incarnation and exposes each timer by a
stable `TimerId`.

The domain also owns these identities:

- `machine.rs` uses the `session`, `peer_key`, and `generation` RNG streams;
- `bucket.rs` uses the `cas_probe` RNG stream plus the domain wall clock and
  process tag;
- Actor requests use the per-incarnation core-request counter;
- WebSocket identifiers live in the per-domain WebSocket service;
- each deterministic RNG label derives from the node incarnation and the World
  seed.

The remaining raw clock and RNG sites have these classifications:

| files | classification and reason |
| --- | --- |
| `asyncrt.rs` | outside-with-reason: this is the production clock, RNG, and process-tag backend |
| `host_services.rs` and `memory.rs` | outside-with-reason: the production host sampler reads process time and memory; a simulation service returns a scripted sample |
| `main*` | outside-with-reason: process lifetime, request telemetry, connection grace, and shutdown timing stay in the shell |
| `js*`, `runtime.rs`, `pool.rs`, `storage.rs` | outside-with-reason: V8 execution, web timers, crypto, and SQLite host state stay outside S0 |
| `assets.rs` | outside-with-reason: temporary-file identity and modification time are asset-cache concerns |
| `control_plane.rs`, `deploy.rs`, and `fleet.rs` | outside-with-reason: rollout, management retry, and diagnostic timing stay outside the World |
| `peer_auth.rs` and `peer_probe.rs` | outside-with-reason: production wire keys, nonces, and freshness use host entropy and time |
| `telemetry.rs` | outside-with-reason: trace identifiers and export timing are observations, not decision inputs |
| `celld-ltx::host` | outside-with-reason: this is the lower crate's default backend; the engine injects the domain clock |
| `celld-ltx` integration tests | outside-with-reason: live-fixture names and readiness deadlines belong to those tests |

## Select inventory

`asyncrt::select!` polls its first arm first. Seven boundary selects use it:

| file | arms and priority | classification |
| --- | --- | --- |
| `main.rs` | cancel before route; cancel before remote response | migrated; these are two of the five formerly unbiased sites |
| `dead_node_gc.rs` | lease renewal and cancellation before pass completion | migrated; this is one of the five formerly unbiased sites |
| `ltx_repl.rs` sync loop | dirty notification before the backstop timer | migrated; this is one of the five formerly unbiased sites |
| `ltx_repl.rs` ship loop | dirty notification before the backstop timer | migrated; this is one of the five formerly unbiased sites |
| `ltx_repl.rs` compactor | cancellation before compaction completion | migrated without narrowing; this select was already biased in production |
| `node_log.rs` folded-log writer | lease-write completion before the write deadline | migrated; the lease-fold added this current-main wait after the frozen S0 baseline |

The production Actor keeps one unbiased three-arm `tokio::select!`. The World
replaces it with `Actor::step`, so the tape selects the mailbox item, effect
completion, or timer arm. The connection, WebSocket pump, control-plane, pool,
runtime, and telemetry selects stay outside for the reasons in the tables
above.

## Iterated-container inventory

`LtxRepl.cells` is a `BTreeMap<(String, u64), CellHandle>`. Its sync, ship, and
bundle scans therefore launch work in key order. This is the only container
conversion required by the frozen S0 table.

The other boundary containers have these classifications:

| container | classification |
| --- | --- |
| Actor pending operations, waiters, timer slots, ready state, and published cells | deterministic `BTreeMap`, `BTreeSet`, `Vec`, or `VecDeque`; their iteration can affect emitted work |
| Actor asset resolver `HashMap` | outside-with-reason: it is an immutable keyed shell input and the Actor never schedules by iterating it |
| `dead_node_gc` swept, retry, indexed, and summary sets/maps | deterministic `BTreeSet` and `BTreeMap`; marker deletion order can affect the schedule |
| `FollowerStore.logs` and `FollowerStore.guards` | outside-with-reason: both maps use keyed lookup only |
| node-log `covered` maps | outside-with-reason: they are lookup-only memo caches; gathered rows and upload groups use `BTreeMap` |
| node-log ensembles and uncovered rows | deterministic `BTreeSet` and `BTreeMap` |
| `celld-ltx` database and replica page maps | outside-with-reason: consumers materialize pages in numeric page order |
| `celld-ltx` WAL maps and salt set | outside-with-reason: maps use keyed lookup or a commutative maximum, and the set uses membership semantics |

The executable audit pins the exact count of every remaining `HashMap` and
`HashSet` token in these files. A new unordered boundary container therefore
fails `deno task check` until its iteration semantics receive a classification.

## Process-global inventory

`HostServices` replaces these state-bearing globals:

- `NODE_LOAD`;
- the wake-entry arm gate and its pending response gates;
- `WS_REGISTRY`;
- `REGULAR_WS_COUNTS`;
- `NEXT_WS_ID`;
- `WS_AUTO_RESPONSE`;
- the host CPU and memory sample state.

Production creates one service set with the set-once process domain. A
simulation domain owns one service set per node. The audit rejects the old
global names and requires the service fields.

`asyncrt` keeps a set-once production domain plus scoped current-domain and
current-task stacks. This state is replaced by a selected per-incarnation
domain during a World poll. Private tests also keep a weak domain per Tokio
runtime identity, so detached work cannot target a runtime owned by an earlier
test. `wake.rs` keeps one immutable environment-derived configuration value.
It cannot change after startup and is common to the configuration recorded in
a tape.

The other state-bearing statics and thread locals are outside-with-reason:
V8 registries and caches in `js*`, SQLite and isolate state in `storage.rs` and
`fault.rs`, management state in `control_plane.rs`, telemetry export state,
the process log guard, and the peer TLS/probe caches. `WS_PULL` and
`WS_DEFERRED` remain in this group because they belong to the V8/WebSocket pump,
not the four Actor-visible WebSocket globals extracted in S0.

## SQLite callback inventory

The SQLite fault VFS delegates `xRandomness`, `xSleep`, `xCurrentTime`, and
`xCurrentTimeInt64` to the default VFS. S0 classified all eight declarations
and table entries as outside-with-reason. S5a moved that VFS into the private
corpus, so the classifier no longer scans those sites and the category is
absent from the verdict below. The domain-backed callback VFS and its
`Db::open` selector are frozen S1 changes, so S0 does not claim SQLite
byte-level determinism.

`LtxHost` covers the S0 lower-crate surface only: LTX wall timestamps, file age,
the compactor input read, and its blocking dispatch. Direct filesystem and VFS
persistence ordering remain later storage-World work.

The runtime creates the data directory through the injected filesystem before
it checks the component-name limit. The production execution facade owns the
ambient `fpathconf` call because the injected file handle does not expose an OS
descriptor. The simulation facade returns the fleet-wide limit, so a replay
does not depend on the host filesystem.

## Executable verdict

The current classification totals are:

| category | migrated | replaced | outside-with-reason |
| --- | ---: | ---: | ---: |
| spawn and blocking | 29 | 0 | 50 |
| time | 102 | 0 | 101 |
| RNG | 4 | 0 | 20 |
| process identity | 5 | 0 | 5 |
| select | 8 | 1 | 19 |
| iterated containers | 0 | 0 | 38 |
| process globals | 21 | 3 | 59 |
| member transport | 5 | 1 | 0 |
| filesystem | 83 | 0 | 101 |
| filesystem compiler gate | 59 | 0 | 0 |
| filesystem surface | 14 | 0 | 0 |
| private observers | 0 | 4 | 0 |
| runtime facade | 0 | 31 | 0 |
| **total** | **330** | **40** | **393** |

The sum is 763, and the unclassified count is zero. These counts describe a
boundary inventory, not test coverage. An intentional boundary expansion or
contraction must update the executable classifier and this page in the same
change. The SQLite callback sites left this inventory when the fault VFS moved
into the private corpus, so that category no longer appears.
