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

**The fix (next iteration).** A fresh cell with no durable state does not
need its creation fsynced; only its first real write does, and the output
gate (`await_durable`) already enforces that separately. Create the
database with `synchronous=OFF`, take the WAL-header and schema fsyncs off
the activation path, and restore `NORMAL` before the cell serves writes.
This is a durability no-op — there is no committed data to lose on a fresh
cell — and it should lift the cold-start ceiling off the journal. To
measure: the closed-loop c=1..64 sweep above, before and after, expecting
the cold curve to rise toward the warm 22k as concurrency climbs.

Risk to watch: the first write after creation must still be durable, and
alarm restore on activation must not depend on the creation fsync. Both
are checked by the private conformance corpus (RPO and alarm suites).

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
