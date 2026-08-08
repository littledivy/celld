# A thread created before V8 initialises cannot read V8's pointer tables

**Status: ROOT CAUSE FOUND (2026-08-08). Reproduced in 60 lines with no
celld. The crash is a memory-protection-key violation, not a bad
pointer, not a missing mapping, and not AMD Zen 4.**

**The old title was wrong and is kept only so links resolve.** The
variable is not the processor. It is whether the CPU supports
protection keys at all — and, given that, the order in which threads
and V8 are created.

## Root cause

V8 protects its pointer tables with a **memory protection key**. The
`PKRU` register that grants access to a key is **per-thread**, and a
new thread **inherits it from its creator at creation time**. So a
thread created *before* V8 allocates its key never receives access, and
faults on its first read of a protected table.

The kernel says so directly. At the fault:

```
si_code = 4                        -> SEGV_PKUERR
faulting thread PKRU = 0x55555554  -> key 1 access DISABLED
every other thread   = 0x55555558  -> key 1 access enabled
```

`si_code` 4 is `SEGV_PKUERR`, the kernel's protection-key violation.
The faulting address sits inside a mapping that `info proc mappings`
reports as present and readable:

```
0x7fff78000000-0x7fff78010000  r--p  [anon:v8-pointer-table]
0x7fff78010000-0x7fff78020000  rw-p  [anon:v8-pointer-table]  <- fault here
0x7fff78020000-0x7fff88000000  ---p  [anon:v8-pointer-table]
```

A plain read cannot fault on a mapped `rw-p` page. Protection keys are
enforced by the MMU and do not appear in the mapping flags at all,
which is why every earlier reading of this crash was wrong.

celld hits it because it builds its tokio runtime **before** V8
initialises. Those worker threads inherit the default `PKRU`. The main
thread creates and bootstraps the isolate successfully — it is the
thread that allocated the key — and then the first request enters the
isolate from a tokio worker, which traps on the first `JSDispatchTable`
read.

### The 60-line reproduction

No celld. One isolate. Two threads calling the same
`Global<Function>`, differing only in when they were created:

```
thread created AFTER v8 init: OK
thread created BEFORE v8 init: <SIGSEGV, si_code 4, PKRU 0x55555554>
```

Kept at `/root/repro/src/main.rs` on the bench box. This is the
artifact for an upstream report: `v8::Locker` / `SharedIsolate` entry
does not grant the entering thread access to the pointer-table
protection key, so correctness depends on thread creation order — which
no API contract states.

### Why every earlier theory failed

- **Why Intel "worked".** The Vultr Skylake nodes do not expose
  `ospke`, so the key is never allocated and nothing is protected.
  Genoa exposes `pku` and `ospke`. The variable is protection-key
  support, not the vendor and not codegen.
- **Why `--jitless` survived.** It avoids the leaptiering dispatch path
  and so never reads the protected table.
- **Why rusty_v8's 292 tests pass**, including all 21 `shared_isolate`
  tests: they spawn their threads *after* V8 initialises, so those
  threads inherit access.
- **Why nine hand-built repros survived.** Every one spawned its thread
  after V8 init. Matching celld's isolate configuration was never going
  to matter; the one property that mattered was never varied.
- **Why no DCHECK, heap verifier, zapping or `v8_enable_v8_checks` ever
  fired.** There is nothing corrupt for them to find. The data is
  correct and the read is legal; only this thread may not perform it.

### Fixes

Immediate, in celld: initialise V8 before creating the tokio runtime,
so every worker inherits a `PKRU` that grants the key. Upstream: entry
under `Locker` should grant the entering thread access rather than
relying on inheritance.

A caution for whoever takes this upstream. The entry at index 5432 was
**always valid** — correct code pointer, `formal_parameter_count: 5`,
matching the callee, an arrow function in celld's own bootstrap:

```
(url, method, body, headersJson) =>
  __makeRequest(url, method, body, headersJson, undefined, true)
```

Nothing was ever wrong with the table, the handle, or the isolate.

**This note first blamed the published v8 archive. That was wrong** — it
compared two different celld versions and read the difference as a v8
difference. v8 is exonerated: the same celld crashes against the
released tag, against a from-source build of that tag, and against the
pre-merge branch, and the V8 revision is byte-identical across all
three (`c4ca1ecc`). The bisect below is the corrected result.

celld built against the published v8 152.1.0 Linux archive dies with
SIGSEGV on the first request it serves, on AMD EPYC-Genoa. The same
binary serves 2,500 requests on Intel Skylake without incident. This
was found within minutes of pointing a load generator at the first
Vultr bench node, which is the first time celld had run on Linux at
all — the build was impossible before 152.1.0 published, because it
needed a local rusty_v8 checkout.

## What happens

celld starts, binds, logs `celld listening`, and stays up indefinitely
with no traffic. The first HTTP request kills it. Every time.

```
#0  Builtins_CallFunction_ReceiverIsAny
#1  Builtins_JSEntryTrampoline
    ...
#10 Builtins_JSEntry
```

Faulting instruction `movzwl 0x8(%r10,%rbx,1),%ebx`. An early reading
of this as "V8 reading an object type through a bad pointer" was
wrong — see "The faulting read is a JSDispatchTable lookup" below.

## The matrix

| celld | v8 | CPU | result |
|---|---|---|---|
| `5e2f00d8` | pre-merge branch | EPYC-Genoa | segfault |
| `5e2f00d8` | released 152.1.0 | EPYC-Genoa | segfault |
| `5e2f00d8` | tag, built from source | EPYC-Genoa | segfault |
| `10425f3d` (HEAD) | released 152.1.0 | EPYC-Genoa | segfault |
| `10425f3d` (HEAD) | released 152.1.0 | Intel Skylake | 2,500/2,500 ok |

Hold celld fixed and vary v8 across three builds — the branch, the
released tag, and a from-source build of that tag — and the crash does
not move. Hold v8 fixed and change the CPU and it vanishes. v8 is not
the variable.

The trap that produced the first, wrong conclusion: an Aug 3 CI binary
ran fine on Genoa, and it was read as "the branch works". It is celld
`0.0.2` at a local temp commit that is not an ancestor of anything
here, so it differed in celld *and* in v8. Two variables, one
inference.

## What it is not

Each ruled out by measurement, not argument:

- **Not celld's Locker usage.** A minimal program — share an isolate,
  call a `Global<Function>` from another thread 200 times — runs clean
  on the same box, linking the same archive.
- **Not thread migration between tokio workers.**
  `CELLD_TOKIO_THREADS=1` still crashes. Note this does *not* say the
  crash is single-threaded — see "The hand-off is always cross-thread"
  below. An earlier draft read this bullet as ruling out cross-thread
  entry, and it does not.
- **Not the bootstrap code cache.** Disabling it still crashes.
- **Not machine size.** `taskset` to 4 cores and to 1 core still crash,
  so V8 is not mis-sizing its heap from 16 cores / 32 GB.
- **Not the archive.** The linked `librusty_v8.a` is byte-identical
  (sha256 `a61178fc…`) to a fresh download of the release asset.
- **Not kernel JIT policy.** Both boxes run identical kernels
  (`6.8.0-136`) and both allow `mmap` RWX *and* RW→RX `mprotect`
  followed by execution, verified with a C probe.
- **Not CPU feature selection.** `--no-enable-avx`, `-avx2`,
  `-avx-vnni`, `-fma3`, `-sse4-1`, `-sse4-2`, `-bmi1`, `-bmi2`,
  `-lzcnt` all still crash. These flags were confirmed to apply by
  planting a bogus flag, which V8 rejected by name while accepting the
  others.
- **Not one codegen tier.** `--no-turbofan`, `--no-maglev`,
  `--no-sparkplug`, all three together, `--regexp-interpret-all`,
  `--no-short-builtin-calls`, `--single-threaded` and `--predictable`
  all still crash.

## Where it starts

Bisected on a Genoa box, every candidate built against the same v8 so
celld is the only variable:

| celld commit | result |
|---|---|
| `b8a1eab0^` — the commit before D1 | 50/50 requests, stays up |
| `d1a35abc` — first buildable D1 commit | 0/50, segfault |

`b8a1eab0` is *D1 — one runtime, isolates reached by v8::Locker*: the
move from an isolate per thread to a shared isolate entered under a
`Locker` from whichever tokio worker is driving. The crash arrives with
it and has been there since.

**This does not show the bug is celld's**, and an earlier version of
this note claimed it did. Both sides of the bisect were built against
the same v8 — a branch that already contains the `Locker` and
`Global: Send + Sync` work — but `b8a1eab0^` is pre-D1 celld, which
uses an isolate per thread and never enters the shared-isolate path at
all. So the bisect shows only that the crash requires that path to be
*exercised*. It cannot separate celld misusing the API from the
implementation being wrong on Zen 4, because the "good" side does not
use the API.

What is established: the crash needs shared isolates, it is latent on
Intel and fatal on Zen 4, and it is not a v8 *version* difference —
three v8 builds carrying the identical V8 revision all crash.

The test that separates the two is rusty_v8's own suite on a Zen 4 box,
which exercises `SharedIsolate` and `Global` with no celld in the
picture.

## rusty_v8 passes its own suite on the affected CPU

`cargo test` for rusty_v8 152.1.0, built from source on the Genoa box:
**`test_api` 292/292**, including all **21 `shared_isolate` tests**. So
the `Locker` and `Global: Send + Sync` implementation is not broken on
Zen 4 in any way its own tests can see.

Two failures did show up, and both are superficial. They are real bugs
in rusty_v8 but unrelated to this crash, and each has a patch:

- `array_buffer::test_default_allocator` initialises the platform
  directly instead of through the `initialize_v8()` `Once`, so it dies
  with "Invalid global state" depending on test order — rusty_v8
  **#2051**.
- Six `src/scope.rs` doctests do not compile (a duplicate import, four
  undefined `isolate` bindings, an integer where an `f64` is wanted) —
  rusty_v8 **#2052**.

Neither changes runtime behaviour. Both were reverted before the runs
below so they could not confound anything.

## celld crashes against a locally built rusty_v8 too

celld was pointed at the local checkout with

```toml
[patch.crates-io]
v8 = { path = "/root/rusty_v8" }
```

and rebuilt on the Genoa box. It **still segfaults on the first
request**. The published archive was never the variable. This also
gives a fast iteration loop: celld relinks against a changed rusty_v8
in about 35 seconds.

## A debug V8 does not fire a single DCHECK

V8 was rebuilt with `V8_FORCE_DEBUG=true` (`is_debug = true`, a 508 MB
archive against 198 MB for release; `strings` confirms "Debug check
failed" is present in the linked binary). celld was linked against it.

| build | result |
|---|---|
| debug celld, release V8 | segfault, identical stack |
| debug celld, **debug V8 with DCHECKs** | segfault, **no DCHECK fires** |
| debug V8 plus `--verify-heap` | segfault, verifier silent |

This is the strongest negative result so far. V8's own invariant checks
and its heap verifier both consider the state legal right up to the
faulting instruction. So this is not heap corruption that V8 knows how
to describe, and it is not an invariant any DCHECK covers.

The debug build also buys no new frames. gdb still stops at the same
place, because the frames between the trampoline and `JSEntry` are
JIT-compiled JavaScript, which gdb cannot walk without V8's JIT
interface:

```
#0  Builtins_CallFunction_ReceiverIsAny
#1  Builtins_JSEntryTrampoline
#2-9  ?? (JIT frames)
#10 Builtins_JSEntry
Backtrace stopped: frame did not save the PC
```

Every other thread in the core is a parked tokio worker. The missing
frames are not a symbols problem, so no amount of celld debug info
recovers them.

## The faulting read is a JSDispatchTable lookup

The note called the fault "V8 reading an object's type field through a
bad pointer". **That was wrong.** Disassembling around the faulting
instruction shows something much more specific:

```
mov  0x250(%r13),%r10        ; table base, from an isolate field
mov  %r15,%rbx               ; r15 = the dispatch handle
shr  $0x8,%ebx               ; index  = handle >> kJSDispatchHandleShift
shl  $0x4,%ebx               ; offset = index * 16-byte entries
movzwl 0x8(%r10,%rbx,1),%ebx ; <- FAULT: 16-bit parameter count
sub  %rax,%rbx               ; compare against argument count
jle  ...
```

This is V8's leaptiering **`JSDispatchTable`** lookup — the check of a
callee's formal parameter count against the actual argument count. The
constants confirm it: `js-dispatch-table.h` defines
`kParameterCountMask = 0xffff` (the 16-bit read),
`index = handle >> kJSDispatchHandleShift`, and
`kJSDispatchTableEntrySizeLog2` (the `shl $0x4`). The x64
macro-assembler builds this from `IsolateFieldId::kJSDispatchTable`, so
the base is read from an isolate field.

The registers at the fault:

| register | value | meaning |
|---|---|---|
| `r15` | `0x153800` | dispatch handle |
| — | `5432` | `handle >> 8`, the entry index |
| `rbx` | `0x15380` | `5432 * 16`, the byte offset |
| `r10` | `0x7dc4fc000000` | table base, and `*(r13+0x250)` matches |
| `rax` | `5` | argument count |

**So the address is not a wild pointer.** It is a legitimate table base
plus a well-formed index. The table is an `ExternalEntityTable`, a
large reservation whose segments are committed on demand, so entry 5432
faults when this table has fewer than 5433 entries committed. The base
moves between runs (`0x7dc4fc000000`, then `0x7508f4000000`) purely
from ASLR.

That reframes the question. It is not "where does a garbage pointer
come from" but "why does this handle name an entry that this table has
not committed". A handle minted against a table with more segments
would do exactly this.

This also explains the machine dependence without invoking the CPU at
all. Whether the uncommitted read lands on a mapped page is a function
of address-space layout, not of Zen 4 versus Skylake. The Intel box may
have been reading a mapped page and silently getting a wrong parameter
count.

### Why no DCHECK fires

Two settings in rusty_v8's `.gn` matter, and both were missed when the
debug build was called a clean negative:

```
v8_enable_v8_checks = false     # HandleScope LIFO checks
v8_enable_handle_zapping = false
```

rusty_v8 disables the first deliberately, because its scopes are not
stack-ordered. So a debug V8 built through rusty_v8 is **not** a fully
armed debug V8 — the handle-validity checks are compiled out and freed
handles keep their old values instead of being poisoned. Beyond that,
the faulting code is a generated builtin, which carries no DCHECKs at
all. "No DCHECK fired" is therefore much weaker evidence than it looked.

### The handle is deterministic, and one isolate is enough

Two results close off the cross-isolate theory this note floated.

**A single isolate still crashes.** celld built two isolates before the
first request only because of a separate bug (below). With that fixed
the pool grows nothing, serves the request from the warmed isolate, and
**still segfaults**.

**The fault is bit-for-bit reproducible.** Across every run, with one
isolate or two, the handle is `0x153800`, the index is 5432, and the
argument count is 5. Only the table base moves, and only by ASLR. A
racing or corrupted handle would not land on the same index every time,
so this is a deterministic disagreement about one specific callee, not
memory corruption.

So the question narrows again: entry 5432 is asked for every single
time, and this isolate's table never has it. Either the handle is
minted with an index this table never allocated, or the table the
builtin reads is not the table the handle was minted against — with one
isolate, that would mean the base in `r13` is not this isolate's.

### An armed debug V8 still says nothing

The earlier "no DCHECK fired" result was run against a V8 with the
handle checks compiled out. Rebuilt properly, it still finds nothing:

| build | result |
|---|---|
| `v8_enable_handle_zapping = true` | segfault, no diagnostic |
| plus `v8_enable_v8_checks = true` | segfault, no diagnostic |

A trap worth recording. `v8_enable_v8_checks` **cannot** be set from
rusty_v8's `.gn` — `build.rs` overwrites it from a cargo feature:

```rust
gn_args.push(format!(
  "v8_enable_v8_checks={}",
  env::var("CARGO_FEATURE_V8_ENABLE_V8_CHECKS").is_ok()
));
```

Editing `.gn` and rebuilding produces a build that still says
`v8_enable_v8_checks = false` in `args.gn`, and the ten minutes are
wasted. It needs `cargo build --features v8_enable_v8_checks`.
`v8_enable_handle_zapping` has no such override and does work from
`.gn`. Always confirm the flag in the generated `args.gn` before
trusting a negative result.

## A real bug found on the way: the reaper eats the warm isolate

Independent of the segfault, and worth fixing regardless.

`StatelessRuntime::start` warms one isolate so that a script that does
not load fails at startup, and so the first request does not pay for
compiling it. It then spawns a reaper on a 30-second interval. But
`tokio::time::interval` **fires its first tick immediately**, so the
reaper runs at t=0 and retires the isolate `warm()` has just built.

Instrumenting the placement decision shows it plainly, before any
request and 30 seconds before the reaper was meant to run at all:

```
[trace] GROW; slots=1 [id0 retiring=true worker=false]
```

So every start-up throws away the warm isolate, and the first request
builds a new one and pays the compile cost that `warm()` exists to
avoid. The fix is one call:

```rust
let mut tick = tokio::time::interval_at(
    tokio::time::Instant::now() + REAP_INTERVAL,
    REAP_INTERVAL,
);
```

With it, the pool grows nothing and serves the first request from the
warmed isolate. This is what made the single-isolate test above
possible.

### What this does not yet show

**The cross-isolate theory is dead.** It was that a handle minted in
one isolate was being used in another, which would produce exactly this
fault. One isolate reproduces it identically, so it is not that.

An intermediate result on the way there was invalid and is recorded so
nobody repeats it. Forcing `Placement::Grow` to reuse slot 0 made celld
"survive", which looked like a confirmation. It was not: the run
panicked with `entered isolate 0 after it was freed` before reaching
JS, so it proved only that a panic pre-empts a segfault. Any "survived"
result here must be checked for a 200 and for evidence that JS ran.

An attempt to print each isolate's table base from Rust also failed —
it read a stack address rather than the C++ `Isolate*`. Getting that
pointer correctly is still the open instrument, and with one isolate
the question it answers is sharper: is the base in `r13` at the fault
this isolate's dispatch table at all?

## The hand-off is always cross-thread

celld was instrumented to print the thread at `try_into_shared` and at
the first turn:

```
[trace] into_shared on thread ThreadId(1)
[trace] into_shared on thread ThreadId(1)
[trace] first turn on thread ThreadId(2)
```

Two facts follow. First, the isolates are shared on the **main
thread**, not on a tokio worker. Second, this holds at
`CELLD_TOKIO_THREADS=1` as well — the entering thread is `ThreadId(2)`
there too. So creation and entry are on different threads in every
configuration tested, and the "single tokio thread still crashes"
result never ruled out cross-thread entry.

Two isolates are shared before the first turn, because celld runs a
stateless pool isolate alongside cell isolates.

This did not reproduce either. A standalone program that creates and
shares an isolate on the main thread, then calls a `Global<Function>`
from a spawned 2 MB-stack worker 200 times, **survives** on the same
box against the same archive.

## What it is

**`--jitless` survives.** It is the only flag that does. So the fault
is in generated code rather than in the runtime, the GC, or threading.

So D1 produces, or provokes, generated code that is wrong on Zen 4 and
survivable on Skylake. A minimal program that shares an isolate and
calls a `Global<Function>` from another thread runs clean on the same
box against the same archive, so the trigger is something D1 does that
the minimal case does not — the bootstrap, the isolate slots, the heap
limit callback, or the volume of compiled JS.

### The minimal case will not reproduce it

A standalone program was built up to match celld one property at a
time. It survives every one, 500 cross-thread calls each, on the same
box against the same archive:

| matched property | result |
|---|---|
| share an isolate, call a `Global<Function>` cross-thread | survives |
| 2,000 compiled functions and 200k live objects | survives |
| isolate created on a spawned worker, not the main thread | survives |
| isolate created and shared on the **main** thread, entered from a worker | survives |
| 2 MB stacks on both the creating and entering threads | survives |
| explicit `heap_limits(0, 128 MB)`, as celld sets | survives |
| an ES module compiled, instantiated and evaluated | survives |

Meanwhile celld crashes on `/health` — one isolate, one request, a
handler that returns a string. So the trigger is not any single one of
these, and building upward has stopped paying.

The remaining approach is to reduce celld downward instead: take
`d1a35abc`, the first crashing commit, and remove parts of D1 until it
survives. The build-and-test loop is two minutes, and the Genoa box
already has the toolchain and both v8 archives.

### Reducing celld downward

- **The `near_heap_limit` callback is not it.** Removing both the
  registration and the matching removal in `Drop` still crashes.
- **The heap limit value is not it.** 128 MB, 512 MB and 2 GB all
  crash identically, so nothing is running out of heap.

A trap for the next person: removing only the registration and leaving
`remove_near_heap_limit_callback` in `Drop` turns the crash into a V8
`UNREACHABLE` — "Fatal error: unreachable code". That is V8 objecting
to the removal of a callback that was never added, not a new symptom.
It looked briefly like a signal and was an artifact of a half-applied
patch.

Still untested celld-side: the `host_import_module_dynamically`
callback, the isolate slots, and holding several shared isolates at
once — celld runs a stateless pool alongside cell isolates where the
repro holds exactly one. The thread trace above confirms two isolates
are shared before the first turn, so "several at once" is now the most
concrete of these.

## What to try next

The upward path is exhausted; nine matched properties all survive. The
open moves, roughly in order of expected value:

1. **Reduce celld downward.** Take `d1a35abc` and delete parts of D1
   until it survives. The loop is about two minutes now that celld
   relinks in 35 seconds.
2. **Two shared isolates in the repro**, matching the trace above.
3. **Get the JIT frames.** V8's `--gdbjit` (debug builds only) would
   let gdb walk frames `#2`–`#9` and name the JavaScript that faults.
   This is the one instrument that has not been tried and that
   addresses the actual blind spot.
4. **`--single-threaded-gc` and `--stress-compaction`**, to test
   whether a moving GC on another thread is invalidating the pointer
   the trampoline reads.

## Reproducing

The bench pair is Vultr `voc-c-16c-32gb-300s-amd` in `ewr`
(EPYC-Genoa); the lab fleet is `vc2-4c-8gb` (Skylake). celld runs in
standalone test mode with a fixture that does nothing but return JSON,
so no storage or ownership is involved:

```sh
CELLD_ADDR=<ip>:8080 CELLD_TEST_SCRIPT_PATH=worker.js \
CELLD_TEST_DO_CLASSES=Cell CELLD_TEST_DO_BINDINGS=CELL=Cell \
CELLD_TEST_DATA_DIR=/tmp/d celld
curl http://<ip>:8080/health   # first request, then SIGSEGV
```

Building rusty_v8 from source on Ubuntu 24.04 needs libclang 21.1+,
which is not in the distro repositories — add `apt.llvm.org` and
install `libclang-21-dev` first. The README asks for it but does not
say where to get it. The gclient-managed `v8/` directory is a real git
submodule, so a fresh clone needs
`git submodule update --init --recursive`.

To rebuild the debug-V8 setup from scratch, in its own worktree so the
release `gn_out` is not clobbered:

```sh
# ~9 min release, ~11 min debug, on 16 cores
V8_FROM_SOURCE=1 V8_FORCE_DEBUG=true LIBCLANG_PATH=/usr/lib/llvm-21/lib \
  cargo build                      # in the rusty_v8 worktree
# then, in celld, with the [patch.crates-io] above:
RUSTY_V8_ARCHIVE=<worktree>/target/debug/gn_out/obj/librusty_v8.a \
RUSTY_V8_SRC_BINDING_PATH=<worktree>/target/debug/gn_out/src_binding.rs \
  cargo build -p celld             # ~35 s
```

Verify the patch took by checking `Cargo.lock`: a path dependency has
no `source` line under `name = "v8"`. celld carries no V8 flag hook, so
testing flags such as `--verify-heap` needs a temporary
`v8::V8::set_flags_from_string` call before platform initialisation.

## What this blocks

The 10-node lab fleet is Intel and unaffected, so the fleet charts
(fault injection, cutover, cross-node broadcast, RPO) can proceed. The
throughput charts wanted dedicated 16-core machines, and Vultr's
`voc-c-*-amd` line is all Genoa, so those need either an Intel
dedicated plan or a fix.

More broadly: Zen 4 is most of the current generation of cloud compute.
Shipping as it stands means shipping a runtime that segfaults on the
first request for a large share of users. This is a release blocker,
and it is celld's problem to solve whether or not the defect is
ultimately celld's — rusty_v8 passes its own suite on the hardware.
