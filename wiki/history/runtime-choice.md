# Runtime choice: workerd vs deno_core, and the Workers scope question

> **Decision update, 2026-07-24:** celld embeds **raw `rusty_v8` directly, not
> `deno_core`**. Maximum control over the runtime, event loop, DO concurrency
> semantics, and compatibility surface won. The comparison below records the
> reasoning that led away from embedding workerd; references to `deno_core` as
> the plan are historical. `deno_core`/`deno3` remain useful references, and
> `deno_core_icudata` is used only as a version-aligned ICU data artifact.

**Summary.** ry, 2026-07-22: "if we're doing DOs we could also do Workers?"
Technically we already are, partly — **you cannot deploy a Durable Object
without deploying a Worker script**, since the DO class is an export of one. So
accepting a Worker bundle and running its exported handlers is not scope creep,
it is a prerequisite. But **"Workers-compatible" is an unbounded surface where
"DO-compatible" is a bounded one**, so: run the Worker script, do not become the
Workers platform. On workerd itself this page originally overreached and is
corrected below — **it is a candidate _component_, not a competing product**.
The product is the fleet: install a binary, get a thousand addressable durable
objects, without operating a distributed system. The runtime choice is therefore
an implementation decision settled by [[spec-sheet]], not a strategic one.

## We are already doing Workers, whether we like it or not

A `wrangler.jsonc` describes a Worker; DO classes are exports of that Worker's
script, declared via `durable_objects.bindings` and `migrations`. To accept
`wrangler deploy` at all ([[deployments]]) we must:

- accept a Worker bundle (modules + metadata + bindings),
- evaluate the module,
- instantiate the exported DO classes,

at which point the default export's `fetch` handler is sitting right there. The
marginal cost of running it is small.

⇒ **Run the Worker script. Do not become the Workers platform.** That line is
the whole answer, and it needs writing down because the two are easy to
conflate.

## Why the platform is a trap

[[design-principles]] #4 ("the stateless tier is not our problem") and #10 ("out
of scope permanently: stateless compute, static hosting") say this already, and
the reason is surface area:

| DO API                            | Workers platform                                                                                                                |
| --------------------------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| bounded, frozen, ~a dozen methods | routing, static assets, KV, R2, D1, Queues, service bindings, cron triggers, tail workers, cache API, custom domains, TLS, WAF… |
| we can conform and be done        | conformance is a moving target owned by a competitor                                                                            |

The DO surface is small enough to freeze and simulate ([[design-principles]]
#3). The Workers surface is a growing product roadmap belonging to someone else.
Committing to it means permanent catch-up on features that are not our thesis.

Note that the _fraud_ objection does not apply here: under single tenancy
([[product-shape]]) the customer runs their own Worker on their own box, which
is no more "selling compute" than running their own cell. The objection is scope
and sprawl — the failure mode that killed v1 ([[cells-v1-lessons]]) — not
principle #11.

## Correction 2026-07-22: workerd is a component, not a product

The section that stood here called workerd's existence "the decisive fact" and
framed the choice as whether to compete with it. **That was a category error**
(ry: "workerd isn't this — this is something you can install somewhat trivially
on any machine and suddenly have a fleet of DOs").

workerd is a runtime you would have to build everything else around: addressing,
ownership, replication, hibernation policy, fleet membership, install. Saying
"workerd already exists" to this project is like saying "SQLite already exists"
to a database service. **The runtime was never the hard part or the value.**

What remains true and useful from that section, narrowly:

- If someone's actual need is _self-hosted Workers-the-platform_, workerd is
  their answer, not us. That is a **scope argument** for staying out of the
  platform business — nothing more.
- workerd's DO storage is experimental local-disk with no replication and no
  uniqueness ([[competitors]]), which is a factual gap in a candidate component,
  not a competitive opening we are exploiting.

### What the product actually is

DESIGN.md's own one-sentence framing already says it, and this page had drifted
from it: _"a single Rust binary that turns N stateless machines and one
S3-compatible bucket into a fleet of addressable, exactly-once, durable JS/TS
actors."_

Nobody's unmet need is "run JavaScript." The unmet need is **a thousand
addressable durable stateful things without operating a distributed system** —
install, fleet, density, survival. The JS runtime is a component of that, in the
same category as SQLite and the S3 client.

⇒ **The runtime question is therefore an implementation decision, not a
strategic one: pick whichever component hits [[spec-sheet]].** That is exactly
what P0-B measures, so the recommendation below stands while the reasoning for
it changes.

## The two candidate components

[[design-principles]] has carried an open tension since 2026-07-16: _"workerd
embed vs deno_core reimplementation, decided by M2 spike."_ Both are components
to be judged against the spec sheet; the Workers question adds one argument to
the workerd side (semantic fidelity) and changes nothing else.

|                                   | embed workerd                                                                                 | deno_core (current plan)                                                        |
| --------------------------------- | --------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------- |
| DO **semantic** fidelity          | **exact by construction** — I/O gates, `blockConcurrencyWhile`, WS hibernation, alarm retries | reimplemented; the risk flagged in [[do-migration]] and [[measurement-plan]] §8 |
| Workers compatibility             | free side effect                                                                              | separate work                                                                   |
| `agents` package conformance      | very likely high                                                                              | the open blocking question                                                      |
| Language/build                    | C++, Cap'n Proto, large build; FFI from Rust                                                  | native Rust, matches the rest of celld                                          |
| Control over hibernation/eviction | constrained by their model                                                                    | ours                                                                            |
| Dependency posture                | tracking a competitor's runtime                                                               | tracking Chrome's V8 cadence                                                    |
| Density/hibernation economics     | **unknown** — the entire cost thesis rides on this                                            | designed for it                                                                 |

**The semantic-fidelity column is the strongest argument that has appeared for
workerd**, because it retires the one risk I flagged as untested in ry's belief
that reimplementing DO is straightforward: subtle behavioural differences
produce heisenbugs in ported code rather than clean failures.

**The density column is the strongest argument against**, and it is unresolved:
the whole cost model depends on hibernating ~10k cells and holding hundreds
resident per box ([[spec-sheet]] §2). Whether workerd can be driven that way
from an embedding host is unknown.

### Open questions this creates — cheap, and worth answering in Phase 0

1. **Is workerd's DO storage layer cleanly pluggable?** If there is a seam where
   a bucket-backed, leased, LTX-replicated store can be substituted, the project
   becomes dramatically smaller. If not, embedding buys much less.
2. Can an embedder control isolate lifetime — evict and rehydrate on demand — or
   does workerd own that policy?
3. What is workerd's per-isolate memory and startup cost versus deno_core's?
   This is the same measurement as [[measurement-plan]] §0 P0-B, just run twice.
4. Does embedding workerd expose any seam to observe — let alone redesign — the
   I/O-gate scheduler, or is its deadlock backstop (a 30 s reset,
   `api__state.md`) inherited whole? deno_core lets us design the gate
   deadlock out and make it a tested invariant; workerd inherits DO's footgun
   with its semantics. This is the sharpest case where semantic fidelity and
   "we own the failure mode" conflict ([[do-reliability]]).

**Recommendation: add a workerd arm to P0-B.** Running the density and lifecycle
harness against both runtimes costs little more than running it against one, and
it turns a long-open architectural bet into a measurement — which is the same
discipline applied everywhere else this week.

## The scope line, stated for the record

**In**: accept a Worker bundle via wrangler; evaluate the module; run exported
DO classes; run the default `fetch` handler for requests routed to it.

**Out, permanently**: static asset hosting, custom domains and TLS
([[adding-nodes]]), KV/D1/Queues/R2 binding emulation, cron triggers beyond our
own alarms, tail workers, cache API, and anything else whose specification is
authored by Cloudflare's roadmap rather than by a frozen contract.

If a customer needs those, the honest answer is that their stateless tier stays
where it is ([[design-principles]] #4) — which is also the topology the design
already assumes.

## Sources

Inference over [[design-principles]] #4/#10/#11, [[competitors]] (workerd's
experimental DO storage), [[deployments]] (wrangler bundle shape),
[[do-migration]] and [[measurement-plan]] (semantic-compatibility risk),
[[cells-v1-lessons]] (sprawl). workerd's internal pluggability is **not
researched** as of 2026-07-22 and is the load-bearing unknown here.


