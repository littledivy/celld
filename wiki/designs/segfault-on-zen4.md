# celld segfaults on AMD Zen 4 with v8 152.1.0, and not on Intel

**Status: BISECTED (2026-08-08). Cause not yet assigned; a from-source
build of the same tag is the outstanding test.**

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
| Aug 3 CI build | pre-merge branch | EPYC-Genoa | serves, stays up |
| `5e2f00d8` (pre-session) | released 152.1.0 | EPYC-Genoa | segfault |
| `25e8dff9` (the v8 bump) | released 152.1.0 | EPYC-Genoa | segfault |
| `10425f3d` (HEAD) | released 152.1.0 | EPYC-Genoa | segfault |
| `10425f3d` (HEAD) | released 152.1.0 | Intel Skylake | 2,500/2,500 ok |

The second row is the important one: celld code from before any of this
week's engine work crashes just as reliably once the released v8 is
swapped in. **It is not celld code.**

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

## What it is

**`--jitless` survives.** It is the only flag that does. So the fault
is in generated code rather than in the runtime, the GC, or threading.

Combined with the CPU split, that leaves two candidates:

1. The published Linux archive is built in a way that produces bad
   code on Zen 4 — a release-job problem, fixed by republishing.
2. A genuine V8 regression on Zen 4 in the V8 revision 152.1.0 carries
   — fixed upstream in V8.

Two facts favour the first. Deno 2.9.5, which embeds a different
rusty_v8 build, runs JS fine on the same Genoa box. And the pre-merge
branch, built from source, ran fine there too. The published 152.1.0
archive is the only thing that has ever crashed on this CPU.

**The outstanding test** is a from-source release build of the
`v152.1.0` tag on a Genoa box, linked into celld. Source build works →
candidate 1. Source build crashes → candidate 2.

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
