# Resident-cell memory, remeasured — 2026-07-29

Re-derivation of the one number the public cost model rests on: **RAM per
trivial resident cell**, asked as "is that still true if we create an isolate
per cell?" It is, and it always was one — `spawn_cell` (`celld/src/main.rs`)
gives every cell its own OS thread and `Worker::load_config` builds it a fresh
`v8::Isolate`. Nothing shares an isolate between cells.

Host: **`vaporetto-surfing.exe.xyz`**, a freshly provisioned exe.dev box — 2
vCPU, 8 GB, Ubuntu, kernel 6.12.93, nothing else resident (194 MB used at
start). Same class as `knight-spin` (REMEASURE-2026-07-24) and
`lightrail-crane` (RESULTS). celld built from `7e60eac`; V8 **150.3.0**;
litestream **HEAD** (`litestream-head`); MinIO `RELEASE.2025-09-07` local.

Harness: `tests/p0/perf/density.sh` + the `density` fixture, both added in
`7e60eac`. It activates N cells on demand against a DO whose handler is
`return new Response("ok")`, then samples celld and litestream RSS at
checkpoints. **The reported number is the slope between checkpoints, not
total/N** — the intercept is base process cost and does not belong in a
per-cell figure. The 2026-07-24 scripts lived only in `~` on a box and are
gone; that is why this is a re-derivation rather than a re-run.

## §1 The number

| range        | celld KB/cell | litestream KB/cell | total MB/cell |
| ------------ | ------------- | ------------------ | ------------- |
| 1 → 100      | 2,894         | 554                | 3.37          |
| 100 → 250    | 2,720         | 2,037              | 4.65          |
| 250 → 500    | 2,741         | 1,206              | 3.85          |
| 500 → 1,000  | **2,710**     | 757                | 3.39          |

**celld is flat at ~2.71 MB/cell** across every range — linear to 1,000 cells,
1,006 threads, no knee. **litestream is the noisy term**: its per-database cost
depends on where the replication cycle is when you look, not on N. Holding at
1,000 cells and watching for four minutes:

| sample     | litestream RSS | MB/db | total MB/cell |
| ---------- | -------------- | ----- | ------------- |
| at N=1,000 | 1,077 MB       | 1.04  | 3.69          |
| settle+1m  | 1,563 MB       | 1.49  | **4.17**      |
| settle+2m  | 1,119 MB       | 1.08  | 3.73          |
| settle+3m  | 1,119 MB       | 1.08  | 3.73          |
| settle+4m  | 1,174 MB       | 1.14  | 3.78          |

celld's own RSS was **bit-identical (2,782,220 kB) at every one of those five
samples** — the entire fluctuation is litestream.

> **RAM per trivial resident cell = 3.7 MB steady state, 4.2 MB at a
> replication peak** (celld 2.71 + litestream 1.06–1.49).

The published **4 MB is therefore honest and mildly conservative**: it sits
between the settled and peak values, and provisioning has to survive the peak.
Against 2026-07-24's 3.32 MB the composition moved more than the total did —
celld **2.02 → 2.71 MB (+34%)**, litestream **1.30 → 1.06 MB (−18%)**, net
+11%. The engine grew; replication got cheaper.

Also measured at 1,000 cells: **149 KB disk/cell**, 1,006 threads (one per
cell, as designed), RssAnon 2,712 MB of RSS 2,782 MB — the per-cell cost is
private dirty anonymous memory, so it is real and it is not shareable.

## §2 Where the 2.71 MB goes

`tests/p0/p0i` measures isolate cost directly on the V8 the engine links (v8
150 — `p0b` still pins 130), one process, N isolates, RSS sampled as they are
created. Marginal over the last quarter, N=1,000:

| configuration                              | KB/isolate | share of a cell |
| ------------------------------------------ | ---------- | --------------- |
| bare isolate + context                     | **1,188**  | 44%             |
| + celld's eager per-isolate prelude         | **1,499**  | +11% (311 KB)   |
| a real celld cell                          | 2,710      | remainder 45%   |

- **The bare V8 isolate is 1.19 MB** at v8 150 with an empty heap — consistent
  with the 1.24 MB RESULTS measured at v8 130 with a 100 KB retained heap. Two
  threads total for 1,000 isolates; linear throughout. V8 is not the problem.
- **The eager prelude costs 311 KB per isolate.** Every cell recompiles the
  same eight Web-API scripts (`text_encoding`, `url`, `headers`, `streams`, …)
  from source into its own isolate. At 1,000 cells that is **~300 MB of
  identical bytecode and prototype graph**, duplicated because nothing is
  shared between isolates.
- **The remaining ~1.2 MB** is the harness JS (`install_harness`'s boot script
  and the DO object model), the user module's compile and evaluate, the SQLite
  connection, the cell's thread stack, and celld's per-cell Rust state. This
  pass did not split it further; `p0i` can be extended once `install_ops` is
  stubbable outside the engine.

Nothing here argues against isolate-per-cell; the isolate itself is the
cheapest part of the cell.

## §2b A V8 snapshot does not eliminate the duplicate JS — tested

The obvious lever — snapshot the prelude once, deserialize it into every cell
— **does not work.** `p0i snapshot` builds a `SnapshotCreator` context with the
op stubs and all eight prelude scripts run into it, serializes it, and creates
1,000 isolates from that blob (leaked once and borrowed, so no isolate carries
its own copy). Every isolate is probed for `URL`/`Headers`/`TextEncoder`
before the measurement is believed.

| per isolate                        | KB/isolate | vs bare |
| ---------------------------------- | ---------- | ------- |
| bare isolate + context             | 1,188      | —       |
| prelude compiled and run per cell  | 1,499      | +311    |
| **prelude from a snapshot**        | **1,429**  | **+241** |

**The snapshot recovers 70 KB of the 311 — 23%.** `FunctionCodeHandling::Keep`
and `Clear` measure identically (1,429 both ways), which says the rest is not
compilation artifacts at all: it is the **deserialized object graph** —
classes, prototypes, methods, property maps. Every isolate needs its own copy
of those objects, and a snapshot only changes how they are produced, not that
they exist. Across a 1,000-cell node that is 68 MB of 2.6 GB.

V8 flags do not touch the floor either: `--max-semi-space-size=1`, `=2`,
`--single-threaded`, `--jitless`, and `--lite-mode` all leave a bare isolate at
1,196 KB. The 1.19 MB is V8's fixed per-isolate structure.

The snapshot remains worth having for **activation latency** — it skips
compiling ~200 KB of JS on every cold cell — but that is a different budget,
and this pass did not measure it.

## §2c Laziness recovers 96% — prototyped and probed

`p0i lazy` installs the prelude's sixteen globals as **deferred accessors**
(`Object::SetLazyDataProperty`, the mechanism `install_lazy_globals` already
uses for six other groups) and never reads them:

| per isolate                       | KB/isolate | recovers |
| --------------------------------- | ---------- | -------- |
| bare isolate + context            | 1,188      | —        |
| eager prelude (today)             | 1,499      | —        |
| prelude from a snapshot           | 1,429      | 70 (23%) |
| **prelude deferred, untouched**   | **1,200**  | **299 (96%)** |

Sixteen deferred accessors cost **12 KB per isolate**. That is 299 KB/cell
recovered — **11% of celld's 2.71 MB, 8% of the 3.7 MB total, 292 MB across a
1,000-cell node** — and it is an upper bound: it assumes the cell touches none
of the eight scripts.

**What each script costs** (prefix measurements, differenced, N=400), i.e. the
menu of what deferring each one is worth:

| script                   | KB/isolate |
| ------------------------ | ---------- |
| streams.js               | 79.0       |
| writable_stream.js       | 76.4       |
| text_encoding.js         | 61.2       |
| url.js                   | 36.4       |
| url_search_params.js     | 28.6       |
| headers.js               | 24.8       |
| text_encoding_streams.js | 7.5        |
| atob_btoa.js             | 3.1        |

**The streams family is 163 KB — 51% of the prelude** — and a handler that
returns `new Response("ok")` never touches it. `Headers` is 25 KB and most
workers touch it on the first request, so it would come back immediately.

### Two things the probe settled that were otherwise assumptions

**1. Reading a global is not the only way to touch it, and the harness picks
the wrong one.** The stub loop in `celld/src/js/harness.js` fills missing Web
APIs with
`if (!globalThis[n]) globalThis[n] = class {};` over a list that includes
`ReadableStream`, `WritableStream`, `TransformStream`, `TextEncoderStream`, and
`TextDecoderStream` — all of them prelude-provided. That `[[Get]]` fires the
getter at install time and would defeat the whole thing. Measured, per probe
(`getters_fired`):

| expression                                      | fired |
| ----------------------------------------------- | ----- |
| `'ReadableStream' in globalThis`                | **0** |
| `Object.keys(globalThis)`                       | **0** |
| `Object.getOwnPropertyNames(globalThis)`        | **0** |
| `!globalThis['ReadableStream']` (today's line)  | **1** |
| `!('WritableStream' in globalThis)` (the fix)   | **0** |
| `typeof URL`                                    | 1     |

`[[HasProperty]]` and key enumeration leave a deferred global alone; only a
read materializes it. So the harness line must become an `in` test.

**2. A deferred script must not assign its own global.** The prelude scripts
do `globalThis.URL = ...`, and assigning to the accessor whose getter is
currently on the stack is a **fatal V8 CHECK** (`LookupIterator::ACCESSOR ==
it.state()`) — the prototype crashed the process on the first attempt, which
is why the existing `LAZY_GLOBALS` scripts return an exports object instead.
That does **not** require rewriting the eight sources: wrapping each in
`(function (globalThis) { …src…; return globalThis; })({})` shadows the global
object with a sandbox the getter reads back, and defines the script's sibling
names as data properties on the way out. Verified working — `typeof URL`
returns `"function"` after exactly one getter call.

### What is still unmeasured

Which of the eight a **real** worker touches at module scope. A bundle that
constructs a `Headers` or a `TextEncoder` while evaluating pays that script's
cost immediately, and the 299 KB shrinks accordingly. That number needs the
conversion done in celld and the density harness re-run against a real bundle,
not a trivial fixture.

## §3 The descriptor limit — a real ceiling nobody had written down

The first 1,000-cell run **stalled at 149 cells**, with celld logging `unable
to open database file` and axum logging `accept error: Too many open files`.

A resident cell holds **~7 descriptors** (measured: 7,021 celld fds at 1,000
cells, 28 at baseline; litestream separately holds ~6/db). Against the stock
**1024 soft limit that is ~128 cells** — a node advertised at 1,000 residents
stops at an eighth of that, and says so only as a SQLite open failure on
whichever activation happens to be next.

Fixed in `7e60eac`: celld raises `RLIMIT_NOFILE` to its hard ceiling at startup
(litestream inherits it as our child) and warns when even that caps residency
below 1,000 cells:

```
WARN celld::startup: the open-file limit caps this node near 128 resident
cells; raise it (ulimit -n 8000, or LimitNOFILE= in the unit file)
event="file_limit_bounds_residency" open_files=1024 resident_cells=128
```

**Provisioning requirement: ≥ 8 × intended resident cells in `LimitNOFILE`**,
i.e. 8,000 for a 1,000-cell node. Where the hard limit is itself low (this box
shipped 1024/4096), the raise cannot help and the warning is the whole defence.

## §4 What this changes

- `wiki/spec-sheet.md` §2: resident-cell marginal 3.32 → **3.7 MB** (peak 4.2),
  bare isolate 1.24 → **1.19 MB** at v8 150, plus the descriptor row.
- The landing page's `SPEC.rssMB = 4` **stands** — no change to the cost model,
  the chart, or the 1,000-residents-per-node cap (now 4.0 GB of 8 at the
  modelled cap, 4.2 GB at a replication peak).
- Density is still bounded by application state, not runtime overhead. At
  3.7 MB the extrapolated 8 GB ceiling is ~1,620 trivial cells (was ~1,800);
  the model monetizes 1,000 and that gap remains explicit headroom.

## Not covered

Hibernated-cell RSS, activation and wake latency, throughput, and bucket ops
were not re-run — this pass was scoped to the memory question. The
REMEASURE-2026-07-24 figures stand for those, with the caveat that its celld
per-cell number is now 34% low.
