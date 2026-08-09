# Pathological load: where celld strains on the fleet

Findings from deliberately hostile load against a two-node Vultr pair
(16-vCPU EPYC, celld on one node, an open-loop generator on the other over
a private VPC). The aim is not a headline number; it is to find the load
shapes that make celld behave badly and fix the behaviour without changing
the system's structure. Each section is one pathology: what it is, what it
does to the node, why, and the fix.

## 1. Cold-cell storm — a fresh cell fsyncs for data it does not have

**The pathology.** Address many never-seen cells at once — `/c/noop` with
the cell name spread over a large space, so every request activates a cell
that has never existed. The handler does no storage work; it returns a
small JSON body.

**What it does to the node.** Cold-cell activation is ~100x slower than a
warm hit and barely uses the machine:

| workload | throughput | per-request |
|---|---:|---:|
| warm cell (100 reused) | 22,319 rps | 1.4 ms |
| cold cell, closed-loop c=1 | 201 rps | 5.0 ms |
| cold cell, closed-loop c=4 | 451 rps | 8.9 ms |
| cold cell, closed-loop c=16 | 710 rps | 22.6 ms |
| cold cell, closed-loop c=64 | 949 rps | 68.2 ms |

Sixty-four times the concurrency buys 4.7x the throughput: the creation
path is ~85% serialized, and it asymptotes near **1,000 cold cells per
second no matter the core count**. The server's CPU sits at 6-8% busy the
whole time. Under open-loop overload the picture is worse — at 2,000
cold-cells/s offered, served throughput falls to **zero** (everything
times out) and RSS climbs past 3.7 GB, because nothing bounds the in-flight
pileup by default (see pathology 2).

**Why.** A timed strace of the filesystem calls during a cold burst finds
the cost is **fsync**, not `mkdir` or `open`: 2,040 fsyncs summing 0.85 s
in a 4 s window, ~0.4-1 ms each, and they serialise on the ext4 journal —
independent fsyncs still commit through one journal, so the whole node's
fresh-cell rate is bounded by the journal commit rate. `mkdir` does not
even appear in the timed list; the shared-parent-directory lock was the
first guess and the measurement ruled it out.

The fsync is `schema()` in `storage.rs` setting `journal_mode=WAL` on the
new database. Changing the journal mode is a durable operation, so SQLite
fsyncs the header regardless of the `synchronous=NORMAL` that follows. The
sting is that `/c/noop` never writes: **a read-only activation pays a
durability fsync to protect an empty database that has nothing to lose.**
Warm cells never create a file, which is the entire 22k-vs-201 gap.

**The fix, landed.** `schema()` now wraps its work in `synchronous=OFF`
and restores `NORMAL` at the end. schema() writes only pragmas and celld's
own tables — never user data — so a crash mid-schema loses nothing a
re-open does not rebuild, and OFF is the one level under which the
WAL-mode switch does not fsync the header. A repeat of the strace finds
**zero fsync calls from celld on the cold path**. The closed-loop sweep,
before and after:

| concurrency | before | after |
|---|---:|---:|
| c=1 | 201 rps | 380 rps |
| c=4 | 451 rps | 962 rps |
| c=16 | 710 rps | 1,506 rps |
| c=64 | 949 rps | 1,939 rps |

Cold-cell throughput doubles across the board and per-request cost halves
(5.0 → 2.6 ms at c=1), at no durability cost — the first real write is
still gated by `await_durable`, unchanged.

**What still caps it (next lead).** Even with every fsync gone, cold-start
still asymptotes — c=64 is only 1.3x c=16 — and CPU stays near 1%. That
signature is a single serialized thread doing ~1 ms of work per event: the
node's one actor runs `on_event` synchronously, and if any effect or check
on the activation path is O(resident cells), each activation slows as the
cell map grows (~19k cells accumulate in a 10 s c=64 run). One thread at
~1 ms/event is ~1% of sixteen cores, which is exactly what the meter
shows. `occupied()` and the node-lease dependency count were two such
walks already removed (`engine/load-under-pressure.md`); the next
iteration hunts for the survivor on the activation path.

## 2. No default backpressure on the cell ingress path

**The pathology.** The same cold-cell storm, run without setting
`CELLD_MAX_REQUESTS`.

**What it does.** In-flight requests accumulate without bound: at 4,000
cold-cells/s offered against a ~1,000/s ceiling, three quarters of the
requests are in flight at any moment, each pinning a connection and its
buffers, and RSS grows until the node is useless. Setting
`CELLD_MAX_REQUESTS=512` bounds it cleanly — RSS holds, the excess sheds
(or waits, with the admission middle gear), and served throughput stays at
the ~300-360/s the disk allows.

**Why.** The `/c/...` ingress is a stateless Worker request that holds an
affiliation while it awaits the cell RPC, so `CELLD_MAX_REQUESTS` and the
admission wait (`admit_or_wait`) already bound it — but only when the knob
is set, and it is unset by default, so out of the box the cell path has no
backpressure at all.

**The fix (open question for a human).** A sensible default
`max_requests` — some multiple of the worker count — would give every node
backpressure without an operator having to know to set it. This is a
default-policy decision, not a mechanism change, so it is recorded here
rather than taken: the safe default depends on the memory a suspended
request pins, which pathology 1's fix changes.

---

_Rig: `tests/lab/chart/` collectors plus the ad-hoc drivers in the loop's
scratchpad. celld built with frame pointers and no strip for profiling;
jemalloc is the global allocator as of `ffd2fa30`._
