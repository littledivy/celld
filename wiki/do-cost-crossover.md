# DO cost crossover: when self-hosting is actually cheaper

**Summary.** "Can you run cheap cells, or only at scale?" is the wrong axis. It
is not a scale question — it is a **residency** question. The two cost models
are exact inverses: DO charges nothing for an idle object and ~$4.15/month for a
resident one; a self-hosted box charges a fixed floor and nothing for residency.
So self-hosting loses on price for light hibernating fleets _at any size_ — you
cannot beat free with a VPS — and wins by 10–40× the moment cells must stay
resident. Crossover is at **~2 always-resident cells**, and at ~1,400 hourly-
waking write-heavy cells. This corrects the headline proposed in
[[idle-economics]], which competed on DO's strongest ground.

## The DO meters that matter (2026-06-19 list, Workers Paid)

Full table in `raw/2026-06-19-cloudflare-do-pricing.md`.

- Duration: **400,000 GB-s/month included**, then $12.50/M GB-s — billed on the
  128 MB allocation "regardless of actual usage," for all wall-clock time the
  object is active **or idle in memory but unable to hibernate**.
- Rows written: 50M/month included, then $1.00/M.
- Rows read: **25 billion**/month included. Effectively never binds — reads are
  free on DO, and any pitch implying otherwise is dishonest.
- Requests: 1M/month included, then $0.15/M. Noise at our scales.
- Storage: 5 GB-month included, then $0.20/GB-month (~9× S3 Standard's $0.023,
  but the 5 GB floor swallows small fleets).

## The one number that decides it

A month is 2,592,000 s. One DO that stays resident and cannot hibernate burns
2,592,000 × 0.128 GB = **331,776 GB-s** — so **1.2 always-resident objects
exhaust the entire monthly duration allowance**, and each one after that costs:

> **~$4.15 per always-resident cell per month.**

| always-resident cells | DO duration cost      | self-hosted      |
| --------------------- | --------------------- | ---------------- |
| 1                     | $0 (inside allowance) | ~$5 box          |
| 2                     | ~$4/mo                | ~$5 box          |
| 10                    | ~$36/mo               | ~$5–10 box       |
| 100                   | ~$410/mo              | ~$10–20 box      |
| 1,000                 | ~$4,140/mo            | one or two boxes |

Hibernating fleets, by contrast:

| workload                                     | DO                                    | self-hosted |
| -------------------------------------------- | ------------------------------------- | ----------- |
| 10 cells, hourly wake, light writes          | **$0**                                | ~$5 box     |
| 10k idle cells (1 MB each)                   | **~$1/mo** (5 GB free + 5 GB × $0.20) | ~$6/mo      |
| 10k cells, hourly wake, 50 rows written/wake | ~$310/mo (360M rows)                  | ~$20–60     |

(Our column assumed hibernation between wakes — false under the resident-only
scheduler, true since 2026-07-25 with alarm wake on by default, [[alarms]].)

## The sharpest version: you are billed for waiting

Duration is **wall-clock**, not CPU. An agent blocked on a 60-second LLM
response is billed 60s × 128 MB = 7.68 GB-s having consumed no CPU at all — and
[[durable-execution-fibers]] shows the Agents SDK's prescribed
`keepAlive()`/`runFiber()` exists precisely to hold the object resident across
such waits. Agent workloads are almost entirely I/O wait on model providers.

Self-hosted, a blocked isolate is RAM and zero CPU.

### Conservative numbers (revised 2026-07-22)

An earlier version of this page compared 100 agents at ~$410/mo against a €3.79
4 GB box. That was two unfair moves at once: it assumed **24/7 residency** (the
most expensive DO profile) _and_ a memory footprint thin enough to fit 100
agents in 4 GB. Both corrected below, using ry's worst-case **30 MB per resident
cell** and ~6 GB usable on an 8 GB box ⇒ ~200 cells/node.

| 100 resident agents | DO duration | self-hosted                       | ratio |
| ------------------- | ----------- | --------------------------------- | ----- |
| 24/7 resident       | ~$410/mo    | 8 GB box + bucket ≈ $15           | ~27x  |
| 8 h/day resident    | ~$133/mo    | same $15 (the box is rented 24/7) | ~9x   |

**~9x is the number to quote**, not 100x. It survives a hostile memory
assumption, a partial-residency workload, and paying for a box around the clock.
It does not survive if the agents are genuinely idle and hibernating — see the
tables above. A four-region worked example is in [[global-topology]].

Worth stating the billing-unit gap separately: **DO charges 128 MB per object
"regardless of actual usage."** At a 30 MB real footprint you pay for 4.3x the
memory you use before any price comparison begins. If the plausible 10x
engineering lands (~3 MB/cell), that gap becomes ~40x.

**Still open and load-bearing: measure resident isolates per GB.** 30 MB is ry's
estimate (2026-07-22), not a measurement, and every ratio above scales directly
with it ([[isolate-multitenancy]]). Measure before publishing any of this.

> **Correction 2026-07-22 (b) — "always-resident" overstates real workloads.**
> DO bills duration only while an object is _executing or unable to hibernate_;
> objects idle and hibernation-eligible are not billed. A bursty agent (100
> turns/day x 20s) has a ~2% duty cycle, so the $4.15/cell/month figure applies
> only to genuinely continuous work. **Defensible ratio is ~5-10x, not 30-100x**
> — see the correction in [[pricing]]. The tables below are a labelled upper
> bound for non-hibernatable workloads, not the typical case.
>
> **Correction 2026-07-22 (a) — bucket request costs were missing.** Every ratio
> on this page counts compute only. Steady-state LTX replication was never
> priced; it is noise for quiet fleets but reaches ~$2/cell/month for
> continuously writing cells, which collapses the advantage on write-heavy
> workloads from ~100x to **~3.5x**. Full model in [[spec-sheet]] §6 and
> [[pricing]]. The ratios below remain valid **only with the condition
> "residency-dominated, low write rate" attached** — which is the ambient-agent
> workload we target, but must be stated rather than assumed.

## Consequences, stated plainly

**1. Retract the [[idle-economics]] headline.** I proposed "10k mostly-idle
cells for under $6/month" as the OSS README's lead. DO does the same fleet for
about **$1**. That number is a loss, and shipping it invites exactly the
comparison that refutes it. The idle-cost work stands as _engineering_ (the
reliability-by-subtraction argument is untouched); it fails as _marketing_.

**2. DO's cheapness is entirely a hibernation subsidy.** The 128 MB × wall-clock
meter is the real price and hibernation is how you dodge it — which is why the
WebSocket Hibernation API exists and why `accept()` on a WebSocket is called out
in the docs as charging for the whole connection lifetime. Every DO best
practice is downstream of avoiding this meter.

**3. Self-hosting has no duration meter at all.** You buy a box; residency is
free; density is the only limit. This inverts the competitive picture from
[[idle-economics]]: `linger=0` scale-to-zero competes on the ground where DO is
free (viable for alarm-driven cells since 2026-07-25 — the waker covers
unowned alarms, [[alarms]]), while `linger=∞` sticky residency competes
where DO charges $4.15/cell/mo.
DESIGN.md's sticky-ownership default is therefore the _competitively_ correct
choice, not just the latency-correct one — a point that section does not
currently make.

**4. The winning benchmark is the resident agent, not the idle one.** 100
always-connected agents: DO ~$410/mo, self-hosted one small box. That is the
number to lead with, and it is the ambient-agent workload this project targets
([[agent-state-market]]) — long-lived connections, in-memory context, streaming,
loops that cannot hibernate between turns. **Open: benchmark how many live
isolates actually fit on a $10–20 box** ([[isolate-multitenancy]] has the
density work); the claim is unshippable until measured.

**5. Below the crossover, do not pitch price.** For a user with a handful of
hibernating cells, DO is free and a VPS is $5. Self-hosting's honest pitch there
is control, no lock-in, inspectable state, local dev, and legible failure
([[durable-objects-reliability]]) — never cost. Claiming a cost win we do not
have is the fastest way to lose credibility with the exact audience most able to
check.

**6. The floor is the whole problem at small scale — so remove it.** A separate
daemon has a hard ~$2–5/mo floor (Hetzner CX22 ≈ €3.79, Fly shared-cpu-1x ≈
$1.94; R2's free tier covers a small fleet's bucket ops at $0). The library
shape ([[design-b-library]]) has a floor of **zero** for anyone already running
a process — the cells ride inside the app they already pay for. That reframes B:
not merely "A's first two crates shipped early," but the permanent answer to
small-scale economics, and the only configuration that beats DO's free tier.

## Where DO genuinely wins, and we should say so

Reads are free to 25 billion rows/month. Idle objects cost storage only. There
is no box to patch, monitor, or back up — the operational floor, not the dollar
floor, is DO's real moat. A read-heavy, cleanly-hibernating, low-write workload
under a few thousand cells has no cost argument for leaving, and pretending
otherwise ([[design-principles]] #9's honesty standard) costs us more than it
gains.

## Sources

`raw/2026-06-19-cloudflare-do-pricing.md` (Cloudflare DO pricing, page updated
2026-06-19, fetched 2026-07-22). Arithmetic is mine: 30-day month, 128 MB
allocation, list prices, no committed-spend discounts. Self-hosted box prices
are public list rates as of 2026-07 and were not re-verified this pass.


