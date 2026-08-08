# celld segfaults on AMD Zen 4 with v8 152.1.0, and not on Intel

**Status: BISECTED to a celld commit (2026-08-08). Root cause not yet
found.**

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

Faulting instruction `movzwl 0x8(%r10,%rbx,1),%ebx` — V8 reading an
object's type field through a bad pointer. The fault address sits about
2 GB below the thread stack, so it is not a stack overflow.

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
- **Not thread migration.** `CELLD_TOKIO_THREADS=1` still crashes.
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
repro holds exactly one.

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
say where to get it.

## What this blocks

The 10-node lab fleet is Intel and unaffected, so the fleet charts
(fault injection, cutover, cross-node broadcast, RPO) can proceed. The
throughput charts wanted dedicated 16-core machines, and Vultr's
`voc-c-*-amd` line is all Genoa, so those need either an Intel
dedicated plan or a fixed archive.

More broadly: Zen 4 is most of the current generation of cloud compute.
Shipping against this archive means shipping a runtime that segfaults
on the first request for a large share of users.
