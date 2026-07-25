# Cells v2 — Design

2026-07-16; rewritten 2026-07-25 to fold that week's amendments into present
truth. Grounded in `wiki/` (sourced facts); candidates and scoring in
`designs/`. This is the recommendation — and it is now partly built. The
engine (`celld`, MIT) lives at `cells/` in this monorepo, embeds raw
`rusty_v8`, and runs real Wrangler bundles, Cloudflare Agents, and the full
Dactyl Worker ([[runtime-choice]], [[running-real-workers]]). Hibernation
with wake-on-alarm is shipped and on by default ([[alarms]]).

## One sentence

A single Rust binary (`celld`) that turns N stateless machines and one
S3-compatible bucket into a fleet of addressable, exactly-once, durable JS/TS
actors — the Durable Objects abstraction, self-hosted or partner-hosted, with
the bucket as the sole source of truth for both data and ownership.

## Why this is important

**The abstraction won; the implementation is a hostage.** Every serious platform
converged on "one SQLite per entity, durable on object storage": Cloudflare DO,
Fly Sprites, Rivet (wiki/competitors.md). Developers love the model. But the
reference implementation is Cloudflare-only, and mid-2026 sentiment has turned:
a 2/10 operability review ("never a system of record"), the June/Nov/Dec 2025
incident record, the mid-July 2026 DO outage, the "$34k in 8 days" billing
story at 307 points on HN, and a front-page "why we're moving off Durable
Objects" exit post ([[durable-objects-reliability]], [[agent-state-market]]).
Cloudflare's own escape hatch doesn't exist: workerd's DO storage is
EXPERIMENTAL local-disk, no replication, no uniqueness (wiki/competitors.md).

**Agents made the gap urgent.** A long-lived agent is a durable actor to the
letter: identity, private memory, wake on schedule/webhook/message, alive for
months, idle 97% of the time. Demand is proven at freak scale — OpenClaw: 369k
stars in 5 months, Mac mini shortages, a paid-hosting cottage industry in weeks
— and the incumbent implementation is an always-on daemon whose security record
(40k+ exposed instances, ~13k RCE-able) proves always-on is the wrong shape.
Frameworks punt ("serialize messages to Postgres yourself", with documented
bloat, TTL, and duplicate-resume pain); workflow engines fight LLM
nondeterminism and 2MB payload caps; sandboxes bill for existence. The unclaimed
middle is exactly: durable state + hibernate + wake-on-event + exactly-once,
self-hostable (wiki/agent-state-market.md).

**The building blocks finally exist.** In 2025 the hard parts of v1 were
hand-rolled; in 2026 they are commodities: S3 true CAS (If-Match) on every major
store; litestream 0.5.x with LTX compaction, one-process wildcard replication,
native CAS leases with fencing generations, and PITR/fork; a production-proven
single-object-CAS + fencing-epoch pattern (delta-rs, SlateDB, Turbopuffer); a
mature DST playbook (wiki/object-storage-cas.md, wiki/litestream-05.md,
wiki/deterministic-sim-testing.md). v1 died building what can now mostly be
bought.

**And the position is empty.** Self-hosted + permissive license + real
isolation + bucket-native + documented exactly-once: every near-neighbor fails
at least two (CF: no self-host; Sprites: proprietary, fencing undocumented;
Rivet: open-core with the production storage tier paywalled, actors in your Node
process; Restate/Golem/Akka: BSL; sandboxes: no actor model; DBOS: no runtime).
Full matrix in wiki/competitors.md.

## The design (candidate A; details in designs/design-a-runtime.md)

Principles first ([[design-principles]]): the bucket is the only coordinator;
nodes are cattle; every deleted mechanism is a mechanism you don't simulate;
tiny in-cell surface, rich out-of-cell SDK; idle costs ~zero; legible failure
over promised perfection.

Cost thesis: idle-cheapness is table stakes, not the wedge — DO's idle is also
near-free. The wedge is **residency**: DO bills 128 MB × wall-clock including
time merely blocked on an LLM call, about $4.15 per resident cell per month,
roughly 9x at conservative assumptions ([[do-cost-crossover]]). The idle
floor: zero bucket operations per idle cell (measured), plus O(1) per fleet
per wake tick and a waker-lease GET per node per tick while any hibernated
cell holds a pending alarm ([[idle-economics]], [[alarms]]).

- **Coordination = two object kinds, one pattern.** Per-NODE lease (CAS'd;
  the shipped default TTL is 10 s via `CELLS_TTL_MS` — ~$1.30/node-mo at S3
  list, ~$0.43 at a 30 s TTL; the free-tier economics of the short TTL are
  an open tension in [[design-principles]]) + per-CELL ownership record
  (CAS'd once per acquisition,
  carries a fencing epoch). Liveness is derived, never gossiped. Per-cell lease
  renewal is banned: at 10k cells it's $4.3k/mo; per-node it's pennies
  ([[object-storage-cas]]). Multi-region is bucket-per-region with
  region-prefixed cell IDs; acquiring a cell outside its home bucket is a
  correctness bug, not a slow path ([[global-topology]]). Open gap: sticky
  ownership means a new node absorbs no existing load until load-publication
  and shedding exist ([[adding-nodes]]).
- **Fencing reaches the data path** (the SlateDB lesson): the epoch is in the
  LTX replica path, and litestream's own native lease guards the destination
  independently. A zombie's writes land dead at the bucket even if our lease
  logic is wrong. Correctness is anchored in S3, not in our code being right
  about time.
- **Cell = V8 isolate (raw `rusty_v8`) + private SQLite.** Hibernation is
  eviction — the only proven pattern; you cannot snapshot a live V8 heap
  ([[isolate-multitenancy]]). Cells are pre-adapted: state lives in SQLite by
  design, the heap is disposable. Measured: ~3.32 MB marginal per resident
  cell; hibernated RSS ~3.58 MB (eviction frees threads and the isolate, not
  most RAM); density ceiling ~6k hibernated cells on an 8 GB node,
  memory-bound. Wake p50 1.9 ms / p99 68 ms; 0.72 s restoring a 62 MB cell.
- **Single tenant: isolates for density, not security** (ry, 2026-07-22). The
  operator and the tenant are the same party, which deletes the tenant
  process/cgroup/seccomp tier, per-tenant quotas, spend caps, and egress
  scoping, and retires "the isolate is not a hard boundary" from the risk
  register — isolate escape degrades to your own code reaching your own data.
  One reason to retain a process split regardless: stock V8's 4GB-per-process
  pointer cage still bounds a single process.
- **In-cell API = exactly the Durable Objects class contract.** Not a
  cells-native API with a DO shim — the DO API IS the API: constructor(ctx,
  env), fetch/RPC, `ctx.storage` (KV + `sql.exec` + alarms), WebSocket
  hibernation (`acceptWebSocket`, `serializeAttachment`,
  webSocketMessage/Close/Error), `blockConcurrencyWhile`, web-standard globals.
  The S3-compatibility playbook applied to stateful compute: the API is already
  the de facto protocol (Agents SDK 732k dl/wk writes against it), the exodus
  needs no migration, portability runs BOTH ways, and the conformance suite is
  free — run cloudflare/agents + partyserver + community DO libraries in CI,
  with DST verifying the subtle semantics (gates, alarm retries, single-threaded
  guarantees). Compat is semantic, not syntactic: I/O gate behavior must match
  or ported code heisenbugs. Cells-specific power (fork/PITR, spend caps, direct
  db handle) lives in a separate extension namespace, x-amz-style; DO's
  PITR-bookmark API is fork's grafting point. Agent "computers" (fs, bash,
  tools) stay userland JS over SQLite — the just-bash thesis
  ([[agent-tooling-signals]]). Workflows: userland library over alarms; the
  durable-execution fiber API is adopted verbatim, with `stash()`'s
  synchronous-durability contract still unresolved
  ([[durable-execution-fibers]]).
- **Alarm wake — shipped 2026-07-25, on by default.** Alarms survive
  hibernation: a durable wake entry commits with the cell's truth replication;
  hibernation is replica-verified and fail-closed; a per-node heap wakes owned
  cells; a boot scan plus SIGTERM drain covers restarts and deploys; and a
  per-fleet advisory waker in the MIT engine covers orphaned and unowned
  alarms — O(due) LIST per tick plus one lease GET per node per tick. Eviction
  uses an explicit stay-resident threshold: alarms due within
  `CELLS_ALARM_RESIDENT_MS` (default 1 h, from the measured break-even band)
  keep the cell resident; later ones hibernate behind a wake entry. Fire-late
  is legal, fire-early is not; delivery is at-least-once; alarm durability
  inherits the fleet RPO — a declared divergence from DO's output-gate
  durability ([[alarms]]).
- **Runtime settled: raw `rusty_v8`.** The M2 comparison rejected both embedding
  workerd and adopting `deno_core`. celld owns module loading, the event loop,
  Durable Object gates, resets, timers, and Web-standard shims directly against
  `rusty_v8`. That maximizes control and keeps the host small, but semantic
  fidelity and observability are now our responsibility and must stay locked
  down by the Workerd-derived conformance suite. `deno_core` and `~/src/deno3`
  remain reference implementations from which compatible Web-standard pieces
  can be lifted without adopting their runtime.
- **Fork/PITR first-class**: `cells fork agent:x agent:x-experiment` — LTX gives
  it nearly free; DO cannot match it (30-day PITR, no fork). The single most
  demo-able agent feature.
- **Complaint-driven defaults** (each maps to a sourced pain in
  [[agent-state-market]]): hibernation observable and testable; blob-pointer
  pattern documented; local dev = same binary + `file://` store backend passing
  the same conformance suite (no silent dev/prod divergence; also the answer to
  MinIO-community's death); default-private networking. Spend caps and egress
  allowlists survive as operator equipment, not per-tenant enforcement (single
  tenancy).
- **DST is the product's credibility**: sans-IO lifecycle state machines over a
  CAS-KV trait; the simulator injects 412/409 races, ABA ETags, clock skew,
  torn leases, crash-at-every-await. The falsification corpus stays private
  while the engine stays public (principle #14); what ships is reproducible
  evidence — seeds, step counts, "300k schedules, zero violations" — the trust
  story a status page can't answer ([[deterministic-sim-testing]]).

What v1 had that v2 deletes: cluster_membership, heartbeat_service,
peer_manager, consistent_hash, per-cell litestream processes, Host-header
tenancy, static file serving ([[cells-v1-lessons]]).

History: the 2026-07-16 text mandated a tenant OS-process/cgroup/seccomp tier
(deleted by single tenancy) and claimed 10k disk-bound sleeping cells per node
(measured ~6k, memory-bound).

## Cold start: the product metric

For a hibernation-based system, wake latency IS the product. Four activation
tiers, each with a budget and a mechanism; the design goal is to make the cheap
tiers overwhelmingly common:

| Tier | State                          | Budget (p50)                            | Path                                                                 |
| ---- | ------------------------------ | --------------------------------------- | -------------------------------------------------------------------- |
| hot  | isolate live                   | ~0                                      | route to it                                                          |
| warm | hibernated, owned by this node | < 5ms                                   | V8 context from snapshot + open NVMe SQLite; ZERO bucket round trips |
| cool | unowned, small DB in bucket    | < 150ms Standard / < 50ms Express-class | lease CAS (~25ms) + LTX restore (~dozen parallel GETs) + spawn       |
| cold | unowned, large DB              | bounded by pages touched, not DB size   | lazy-page mode (below)                                               |

Measured (REMEASURE-2026-07-24): wake p50 1.9 ms / p99 68 ms; 57 ms with LTX
restore; 0.72 s at 62 MB.

Mechanisms, in priority order:

1. **Sticky ownership makes warm the common case.** Ownership moves only on
   node death or pressure, never per-request. A sleeping fleet is thousands of
   warm cells per node, not cool ones. v1 measured ~100ms cold starts; v2's
   warm path removes the bucket from the loop entirely. Stickiness has a
   price — idle cells pin running nodes — so residency is the `linger` policy
   (∞ sticky / 30-60s / 0 = zero idle footprint, deployable on Cloud Run).
   `linger=0` is viable even for alarm-driven cells: the fleet waker covers
   unowned alarms ([[alarms]]). The competitive twist: `linger=0` competes
   where DO is _free_, while sticky residency competes where DO charges
   ~$4.15/cell-mo — the sticky default is competitively correct, not merely
   latency-correct ([[idle-economics]], [[do-cost-crossover]]).
2. **Alarm pre-warm: the scheduler knows the future.** Due alarms are visible
   in advance in the wake index, which is real and shipped ([[alarms]]);
   restoring BEFORE the deadline is a waker scheduling choice, not yet
   implemented. Early wake is legal because activation is not firing — the
   cell's own scheduler enforces the deadline. For the ambient-agent workload
   (cron/heartbeat wakes dominate), this makes scheduled wakes effectively
   free of perceived cold start.
3. **WS hibernation hides wakes**: connections stay open in the gateway while
   the isolate is evicted (the DO pattern, part of the API contract); the
   reconnect storm after node death is demand-paced by design — cells
   reactivate on first request/alarm, never in a takeover herd.
4. **Lazy-page activation for big DBs**: a Rust SQLite VFS in the host reading
   the LTX page index — serve the first queries from bucket pages while
   hydrating in background (the litestream-VFS / Sprites hydration model, but
   ours is feasible because cell SQLite runs in OUR process). This converts
   worst-case restore from O(DB size) to O(pages touched). Hedge already in the
   risk register (litepages); ship after M3, not before.
5. **Storage-class tiering (hosted)**: hot LTX levels on
   Express-One-Zone/Tigris-class storage (~5ms GETs, $0.03/M), snapshots on
   Standard — cold-start SLA becomes a PAID feature without forking the
   architecture (wiki/object-storage-cas.md latency table).
6. V8 boilerplate: shared startup snapshot + per-deployment code cache (<5ms
   context creation, [[isolate-multitenancy]]).

Anti-goal: we do not chase Workers' ~0ms edge cold starts. Cells are identities,
not CDN functions; 5ms warm / 150ms cool with an honest table beats an
asterisked zero.

## Abuse: what the runtime can and cannot fix

Under single tenancy (principle #7) the operator and the tenant are the same
party, so per-tenant defenses are not our problem to enforce — everything
below is equipment celld ships for operators who choose the multi-tenant
fight ([[product-shape]]).

**The governing fact (Deploy scar tissue, ry 2026-07-16): the worst abuse
problem in selling compute is not technical, it is FRAUD** — stolen credit cards
buying instantly-provisioned compute, card-testing against the billing form,
chargebacks, and the abuse team you are forced to become. No egress allowlist or
CPU meter touches that problem; it is a property of being the MERCHANT. The only
real fixes are heavy identity friction, sales-gated provisioning, or not being
the merchant at all. This is a primary input to the GTM decision below (we do
not operate self-serve hosted compute). With that frame, the technical
posture:

Free compute tiers die by mining, proxying, spam egress, and phishing hosting.
The design is unusually well-positioned IF the defaults are right, because
several standard abuse vectors are structurally absent:

- **No static hosting ⇒ no phishing pages** — the classic #1 serverless abuse is
  out of scope by architecture, permanently.
- **Hibernation kills parasitic compute.** There is no free idle CPU: an isolate
  busy mining is by definition active, and active time is metered per-isolate
  (V8 interrupt-based CPU accounting). Mining is uneconomical when CPU is the
  billed unit and there is no always-on VM to squat.
- **Default-deny egress with per-domain allowlists.** Cells declare their egress
  domains (LLM APIs, a webhook target); everything else is refused. Agents need
  a handful of domains; spammers need the open internet. One default kills the
  spam/proxy vector AND is the prompt-injection-exfiltration defense users want
  post-OpenClaw (40k exposed instances, wiki/agent-state-market.md). Nobody else
  ships this as the default. fetch-only egress (no raw TCP) and tiered shared
  egress-IP pools (cordon network reputation by trust level, paid tiers get
  cleaner pools) — the Deploy playbook.
- **Namespace bombs**: implicit cell-creation-on-first-request is a cost
  amplifier (10M IDs = 10M ownership records + bucket PUTs). Defenses:
  per-tenant cell-count quotas, creation rate limits, and coordination-write
  budgets enforced node-side BEFORE the bucket is touched. The same spend-cap
  machinery that protects customers from the $34k alarm loop protects US from
  being the victim of it: free tier gets minimum alarm intervals and daily
  CPU/alarm-frequency budgets that hard-stop, not bill (planned — not yet
  enforced).
- **Inbound economic DoS**: cells are default-private (auth token per cell
  unless explicitly exposed) + per-cell rate limits + spend caps — a firehose
  pointed at a victim's cell hits a cap, not an invoice.
- **Trust ladder** (for operators who sell): identity friction before
  provisioning, capabilities widen with payment history — egress breadth, alarm
  frequency, cell counts, dedicated IPs. Cordons by trust tier at the process
  level (wiki/isolate-multitenancy.md). Note honestly: this raises the cost of
  fraud, it does not eliminate it.

All of it ships as celld config — self-hosters and hosting partners running
multi-tenant platforms get the same knobs, which is itself a selling point vs
workerd's "bring your own limits enforcement." What celld deliberately does NOT
ship: a billing/fraud stack. That is the operator's fight, chosen with eyes
open.

## How it becomes immediately popular

Sequenced wedges, cheapest first, each riding a current wave:

1. **`litecell` (weeks in)** — the library facade over the finished core
   (designs/design-b-library.md): exclusive bucket-backed SQLite handles + wakes
   for ANY process. Adapters that name sourced pains: LangGraph checkpointer (vs
   85%-bloat Postgres tables), Claude Agent SDK SessionStore that is primary
   rather than best-effort mirror, pi session persistence. Small, useful this
   month, zero lock-in — litestream-shaped marketing.
2. **The DO exodus (launch story)** — no shim, no migration guide needed: the
   API IS Cloudflare's (`class Counter extends DurableObject`), so leaving DO is
   a config change and the code stays portable back. "Moving off Durable
   Objects" is front-page material NOW; be the answer to the post — and the
   Agents SDK ecosystem (732k dl/wk) potentially runs self-hosted, unmodified.
   Positioning line: S3-compatible changed object storage; this is the same
   move for stateful compute. Migration mechanics: enumeration works but
   `idFromName` is one-way, so lazy read-through is the primary path
   ([[do-migration]]).
3. **Fork/PITR demos** — checkpoint an agent, fork it, run two futures, diff
   outcomes. Nobody else can show this.
4. **One flagship demo: cell-drives-sandbox** — a durable agent whose SELF is a
   cell (identity, memory, schedule, inbox; hibernating, default-private, ~$0
   idle) and whose HANDS are a rented sandbox (E2B/Sprites/Daytona) spun up per
   task and discarded. This shows the taxonomy (wiki/competitors.md) as product:
   constrained durable identity orchestrating general ephemeral compute. It
   replaces the earlier "moltbox" OpenClaw-pattern demo, which over-promised:
   the OpenClaw wave wants full computers with a shell — cells are not that and
   never will be (out of scope, permanently). The wave still matters as proof of
   wake-on-event demand, not as our user base.
5. **The DST harness itself** — FDB-style credibility content; HN-native.

## How it makes money

**Standing decision (ry + cofounder, recorded 2026-07-16): we do not sell
compute.** Deploy taught the full cost of self-serve metered compute — stolen
cards, card testing, chargebacks, the permanent fraud/abuse team — and that
business is not being rebuilt here. Every revenue path below is software or
services revenue on OTHER people's infrastructure. This supersedes the earlier
hosted-tier plan; it also deletes most of the ops burden and the entire fraud
surface from the project. Single tenancy (principle #7) later made this
structural rather than chosen: hosting cells would BE multi-tenancy, so
control-plane-only is forced (principle #11). What remains:

1. **The artifact, as OSS (primary).** M0-M3 never depended on a hosted tier.
   The goal that survives every business scenario is: the open DO implementation
   exists, is provably correct, and is adopted. Cost held near zero
   (agent-built, no headcount) makes "no revenue, by choice" a coherent end
   state, bounded by the kill criteria.
2. **The thing we actually SELL: CMCP, framed as THE AGENT-STATE DATABASE
   — managed state plane + console + SDK. Execution compute stays the
   customer's, and that is NORMAL, not a gap.** The framing matters (settled
   after a same-day detour, below): do not sell "a DO platform minus compute" —
   that sounds incomplete. Sell a DATABASE whose rows are actors: managed,
   exactly-once, PITR, forkable, attested. In the database category (Neon:
   managed Postgres storage + branching; Turso; PlanetScale), the customer
   running their own app compute is expected and unremarkable; celld / embedded
   mode is the open-source CLIENT of this database. Holding the bucket is
   acceptable (ry: it is compute we will not sell); storage is fraud-tolerable
   because private SQLite state has no resale value — a stolen card cannot mine
   with it, spam from it, or distribute content through it. WarpStream BYOC
   (~$220M to Confluent) is the state-plane precedent; Neon is the
   business-shape precedent.

   **Routing plane: considered and REJECTED (ry, 2026-07-16).** The "own the
   routing layer" detour proposed a public gateway fleet (URL per cell,
   webhook/WS ingress over outbound tunnels). Rejected on six liabilities: TLS
   termination, custom domains, feature creep toward routing logic at the proxy
   (mini-CDN), our outage = emergency, content/phishing abuse desk (public front
   door = ngrok-class moderation burden), and the customer STILL runs nodes —
   hosting-company liabilities without product completeness. The Temporal Cloud
   analogy fails precisely here: Temporal has NO public ingress (server talks
   only to customers' authenticated SDKs). The gateway also violated principle
   #4 ("the stateless tier is not our problem; the client SDK is the ingress
   story"): cell-as-public-URL is a Cloudflare-ism — DO needs public routing
   because on their platform Workers ARE the web tier. Our customer has a web
   tier by premise: webhooks land on THEIR /api/webhook and become SDK calls;
   browser WebSockets pass through THEIR app via an npm middleware
   (`app.use("/cells", cellsProxy)`) — the same way WebSockets reach every
   Postgres-backed app. Reachability dissolves; no request-path pager, no
   ingress abuse surface. Revenue commitment itself is DEFERRED until adoption
   data exists (the benbjohnson path — kill criteria bound the downside); the
   database framing is the working hypothesis, and M0 is identical under every
   scenario. Access-protocol corollary (wiki/access-protocols.md; pgwire
   proposed and RETRACTED same day — it only pays when the database IS the
   product interface, i.e. serverless Postgres, not actors): state is queryable
   at rest through NATIVE tools, no wire service, no pager — `cells sqlite <id>`
   (LTX → temp replica → sqlite3) for one cell; DuckDB over an LTX reader or
   Parquet export for fleet-wide SQL across sleeping agents. Interface
   formulation: three surfaces, all existing standards, none invented — DO class
   contract (code), SQLite semantics (state), documented bucket/LTX layout
   (ops/analytics). The client SDK remains the only ingress. ryx.dev's keepable
   parts: ssh-key zero-signup auth and pipe-to-deploy CLI UX.

   **"Aren't we just reselling S3?" At the bytes layer yes — and that is as
   irrelevant as calling Neon "reselling disks" or DO "reselling S3" (which it
   literally is, at $0.20/GB-mo over object storage, wiki/competitors.md). The
   product is cell-NATIVE storage semantics** that raw buckets do not have:
   guaranteed-conformant CAS coordination (leases, fencing — the bucket here is
   the consensus layer, not passive bytes), per-cell PITR and forking,
   server-side compaction and retention (offloaded from customer nodes),
   continuous restore drills with SIGNED attestation, hot-tier placement for
   the cold-start SLA. Two disciplines keep it from decaying
   into actual resale: (a) NO DATA-PATH PROXY — we vend scoped credentials to
   provider buckets we own (Tigris/R2/Express-class under negotiated rates);
   nodes talk straight to the provider, our services run out-of-band
   (compaction, drills, metering) — zero middleman latency/bandwidth COGS; (b)
   if the storage-services layer ever stalls at "tokens + markup," kill the SKU
   — markup-only resale is thin AND hollow, and BYO-bucket + console is the
   honest fallback.

   What holding the bucket unlocks: **zero-setup onboarding**
   (`celld --token XYZ`, no AWS account, no IAM wrangling, no CAS-conformance
   anxiety — kills BYO-bucket's #1 friction, and free dev buckets replace the
   dead MinIO local-dev story); **the console becomes native** (no credential
   handshake — designs/console.md's biggest open question disappears for managed
   customers); **real recurring margin** ($/GB-mo + per-op/awake-cell metering,
   Orb-shaped, fleet-correlated); and **portability stays structural** — state
   is LTX in a documented open format, `cells export` (or a plain object copy)
   to your own bucket and repoint celld; leaving is a sync, and we advertise
   that. BYO-bucket mode remains fully supported forever. Honest cost: we are
   back on a pager — but the storage pager (credential vending + out-of-band
   services over a provider's durability), not the multi-tenant-execution pager
   that made Deploy miserable. Composition bonus: a hosting partner can sell
   compute against our managed state plane — the full "hosted DO" experience
   exists via composition, and we still never bill for cycles.

   **The Neon objection and the Tailscale mechanics** (ry, 2026-07-16): "when
   you buy Neon you get a full DB — here the customer still runs compute"; and
   the reason Tailscale feels frictionless is that "you've already got the
   machines" — nothing is ever provisioned FOR Tailscale. Conclusion: the wedge
   must ATTACH TO COMPUTE THE CUSTOMER ALREADY RUNS, never demand new machines.
   That is embedded/sidecar mode — the litecell/@cells npm package + sidecar in
   the backend they already operate: add a dependency, set CELLS_TOKEN, and the
   existing app fleet IS the cell compute plane, coordinated and made durable by
   our managed state. Nothing new to provision ⇒ Neon-grade "it just works,"
   with the only running compute being compute they already paid for. This
   rehabilitates Design B from stepping-stone to adoption mechanics
   (designs/design-b-library.md) — it is our tailscaled — and it is exactly
   where Rivet's instincts were right (in-process actors) while their weakness
   (you must run Postgres/FDB for state) is our managed half. Isolation caveat,
   segment-aligned: embedded mode runs YOUR code in YOUR process — no isolate
   boundary needed; dedicated celld nodes are the graduation path for
   isolation/density/third-party code. Same bucket protocol, DO API, and
   console in both modes. The segmented ladder: OSS free (laptop/VPS, any
   bucket) → embedded mode + CMCP state (the volume product: attach,
   don't provision) → dedicated celld self-run or BYOC-MANAGED (one-click into
   the customer's own cloud account, Console operates it under SLA; customer
   pays their cloud for VMs — fraud lives with the cloud's KYC, single-tenant
   kills neighbor abuse; validate with design partners, BYOC ops in foreign
   accounts is known misery) → endpoint-only long tail goes to partners on our
   state plane, or to Cloudflare, and that is fine — that segment was never
   winnable without becoming Deploy again.
3. **Cells Console standalone** (for BYO-bucket customers): the
   Buildkite/Tailscale pane of glass — fleet dashboard, per-cell observability,
   PITR/fork browser, alarm/schedule visibility, upgrade orchestration,
   SSO/audit, signed restore-drill attestations. Never load-bearing (bucket
   remains the only coordinator; console down = fleet fine), never required
   (headless celld is complete — no open-core crippling). Pricing: free ≤1
   cluster; team per-cluster + active-cell band; enterprise license + SLA. Full
   shape: designs/console.md.
4. **Enterprise support/SLAs — invoiced B2B, never metered cards.** The
   on-prem/VPC compliance crowd (validated by Rivet) runs celld on THEIR nodes
   against THEIR bucket; we sell assurance on annual contracts with named
   companies, typically bundled with a Console license. Fraudsters do not sign
   invoices through a sales call. The DST harness is the pitch
   ("simulator-verified exactly-once" is a sentence compliance reviewers can
   use). OEM/embedded licensing for platforms shipping cells inside their
   product belongs here too.
5. **Hosting partners sell the compute.** BYO-bucket makes cells unusually
   operator-friendly: Vultr-class clouds, PaaS vendors, and the hoster cottage
   industry can run "managed cells" and fight the fraud war they are already
   staffed for. We ship the operator equipment (the abuse-defense config,
   quotas, metering hooks — Orb-compatible by experience) and optionally certify
   partners. The Litestream→Fly arc is this model: be the benbjohnson, not the
   Fly.
6. **Acquisition optionality, unpriced** — the pattern this category actually
   exhibits (PartyKit→CF, litestream→Fly), plus the Deno relationship.

Recorded but NOT recommended: sales-gated hosted (no self-serve, no free tier,
prepaid annual contracts only) does neutralize the stolen-card vector — fraud
needs instant provisioning — but it is still pager duty for other people's
workloads. If anyone exercises this option it should be a partner.

**Operator economics** (retained below because it is now part of the PRODUCT:
the pitch deck we hand self-hosters and partners, and proof the model works for
whoever does run it — plus the source of the pricing anchors a partner should
charge):

**COGS bounds for active cells.** Idle-cost claims are easy; the awake side is
where COGS and margin live, and paging makes it look unboundable. It isn't.
Three structural bounds (all infra figures are order-of-magnitude estimates from
commodity pricing — Vultr-class bare metal ~$185-350/mo for ~24 cores /
128GB / NVMe → RAM ~$1.5-7/GB-mo ($0.002-0.01/GB-hr), CPU ~$0.01-0.04/vCPU-hr;
firm up with real quotes at M4):

1. **Residency-vs-churn crossover: paging is an optimization, never a cost.** An
   awake 20MB isolate costs ~$0.0001/hr in RAM. A warm wake costs ~5ms of
   CPU (~$0.00000005). A cool wake costs ~a dozen bucket GETs. Eviction is an
   explicit stay-resident threshold, not an LRU: a cell whose next alarm is
   due within `CELLS_ALARM_RESIDENT_MS` (default 1 h, the measured break-even
   band) stays resident; later ones hibernate behind a durable wake entry
   ([[alarms]]). Therefore per-cell COGS ≤ min(full residency, churn) — and
   full residency is already tiny: a cell awake 24/7 at 20MB is ~$0.07/mo of
   RAM. Thrash is not a cost failure mode; forced-activation storms (an attacker
   waking many distinct cold cells) are an abuse vector, handled by activation
   rate limits + billable activations, not by COGS.
2. **The single-thread ceiling caps per-cell worst case.** A cell cannot burn
   more than one core. Absolute worst per-cell COGS = 1 vCPU 24/7 + ~128MB + max
   replication cadence ≈ $10-30/mo — and that pathological cell is also
   generating maximal billable CPU/duration. No cell can be a loss leader by
   accident; fleets scale linearly from there.
3. **BYO-bucket converts the volatile COGS lines into pass-through.** Bucket ops
   are the genuinely unpredictable cost (a write-hot cell replicating every ~1s
   ≈ 2.6M PUTs/mo ≈ $13/mo at S3 Class-A rates; litestream #1171
   idle-PUT overhead lands here too). Under BYOB these hit the CUSTOMER's
   bucket bill transparently, not our margin. What stays on our books —
   RAM, CPU, NVMe cache, gateway bandwidth — is exactly the tightly boundable
   part. Caveat that must shape the product: cross-cloud restore traffic
   means BYOB on AWS S3 incurs customer egress ($0.09/GB); the recommended BYOB
   targets are the zero-egress CAS-capable stores (R2, Tigris), with same-region
   S3 supported when compute is co-located. Adaptive sync cadence (hot 1s,
   backoff when quiet) is a COGS feature, not a nicety.

Worked personas (COGS per cell-month, estimates): ambient agent (48 wakes/day
× 30s, warm) ≈ $0.001-0.01 — true under alarm wake, which hibernates the cell
between wakes ([[alarms]]). Session/chat cell (awake 8h/day, 30MB, light CPU)
≈ $0.03-0.10. Hot cell (24/7, 128MB, 5% CPU duty) ≈ $1-2.50 — vs
DO's duration price alone for the same residency, ~$4/mo ($12.50/M GB-s ⇒
$0.045/GB-hr), i.e. 10-25x price/COGS headroom even matching Cloudflare's hated
pricing. Reference points: our awake-cell-hour floor at 2-5k awake cells/node on
a $185-350 node is ~$0.00005-0.00025 — note Rivet's $0.05/1k awake-actor-hrs
sits AT that floor, which means their pricing assumes higher density than they
likely achieve in-process, or it's loss-leading; either way don't anchor below
it.

**The real early-stage COGS risk is utilization, not unit cost**: fixed node
spend with few customers. Bounded by node count (2-3 nodes ≈ $400-1k/mo total
burn ceiling) and by the density work being the same work as the product
(hibernation). Margin at scale is >90% on duration/CPU meters if priced at
DO-comparable rates; the honest sensitivity is average awake-density per node,
which M2 must measure, not assume.

**Reference pricing for operators** (anchors: Rivet $0.05/1k awake-actor-hrs,
Sprites idle ≈ storage-only, DO's hated-but-familiar request/duration model —
wiki/competitors.md): free tiers with HARD-STOP daily budgets (never bill) and
allowlist-only egress; paid tiers selling quota breadth, cold-start SLA via
storage-class tiering (costs the operator pennies), and cleaner egress pools;
metered awake-cell-hours + CPU-s at Scale, spend-capped by default. The
economically right end customer is the platform running ENTITY FLEETS —
per-user/per-conversation/per-device cells in the 10k-10M range, where the
density economics are unmatchable — not the clawhoster prosumer, who needs a
full computer with a shell (wiki/competitors.md taxonomy).

**Sequencing**: the metering/quota/caps machinery is the SAME machinery as abuse
defense and ships in celld as operator equipment (M4). There is no hosted-tier
milestone anymore; the enterprise-support motion starts only when inbound exists
(kill criteria still apply). Cell-drives-sandbox resale margin noted as partner
optionality, NOT scope.

History: a mid-July 2026 framing made a "hosted waker" the control plane's
keystone and its only natural billing meter; the waker shipped 2026-07-25 as a
per-fleet advisory role inside the MIT engine — not hosted, not a meter. And
the ambient-agent persona figure above was 4-40x understated while the old
scheduler pinned alarm-bearing cells resident; alarm wake made it true again
([[alarms]]).

## How agents build it (and why this project especially)

This design is unusually agent-buildable, by construction:

- **The core is pure logic.** Sans-IO state machines over two traits (CAS store,
  clock). No flaky integration surface; agents iterate against the simulator at
  millions of steps/second with deterministic repro (seed in every failure). The
  DST harness IS the agent feedback loop — the same property that makes it
  trustworthy makes it cheap to build.
- **Crate boundaries = task boundaries**: `store` (CAS trait, S3 + file
  impls, conformance suite), `core` (lifecycle), `sim`, `host` (raw
  `rusty_v8`), `gateway`, `celld`, `sdk` (TS), `cli`. Each independently
  verifiable; agents work in parallel without contention; the human reviews
  two things — state-machine transitions and public API surface.
- **The wiki is the shared memory** (this directory): agents load wiki pages as
  context instead of re-deriving decisions; contradictions get filed, not
  re-litigated. CLAUDE.md carries the scope contract so every session enforces
  it.
- **Toil is automated**: rusty_v8 4-week bump treadmill, litestream version
  pins + restore-verification suite, bucket conformance runs against real
  providers — all cron-shaped agent work.
- Milestones (each gated on: sim green across N seeds, conformance green,
  `cargo clippy` clean, one human review): M0 store+core+sim (the exactly-once
  claim, proven) → M1 litecell facade + adapters → M2 single-node celld (isolate
  host, alarms, hibernation; the completed runtime-choice spike) → M3 multi-node
  (the already-simulated logic bound to real S3) + TS SDK + fork CLI → M4 DO-API
  conformance (cloudflare/agents + partyserver suites green) +
  cell-drives-sandbox demo + operator equipment (quotas, caps, metering hooks).
  No hosted-tier milestone exists (see money section). The schedule risk
  concentrated in M2's runtime work, which has since landed: raw `rusty_v8`
  runs real Workers, and alarm wake through the fleet waker is merged and
  default-on ([[runtime-choice]], [[alarms]]).

## How it does not become a sprawling nightmare

v1 sprawled because scope was open on three axes: cluster machinery,
tenancy-by-hostname, and an undecided GTM. v2 closes all three structurally, not
aspirationally:

1. **The bucket-only rule is load-bearing.** No mechanism may coordinate nodes
   except CAS on the bucket. This single rule deletes membership, gossip,
   hashing, failure detectors — and caps the simulator's surface forever.
2. **The NEVER list, in CLAUDE.md, enforced by every agent session**: no
   stateless request tier, no static hosting, no build system or CI, no
   autoscaler, no service mesh, no npm-compat-in-cell, no consumer
   channels/integrations. (Thin deploy tooling IS in scope — wrangler via
   `CF_API_BASE_URL`, bundles in the bucket, canary-by-population;
   [[deployments]], principle #10.) New in-cell APIs require a design-doc
   amendment, not a PR.
3. **Numbers, not vibes**: core (everything except tests/sim) ≤ 15k LoC Rust —
   v1 spent 9.5k and didn't ship; the frozen in-cell API fits on one page; two
   coordination object kinds, ever.
4. **GTM decided before code** (the v1 failure, inverted): standalone OSS +
   managed state plane (CMCP), decoupled from Deno Deploy. Written here, not
   revisited per-feature.
5. **Kill criteria with teeth** (designs/comparison.md): no external adoption
   signal by end of M4 → archive, wiki intact. Litestream's restore-issue
   cluster still bleeding at M2 → hold at M1 (library + adapters remain useful
   standalone).

## Risks (top five, eyes open)

1. Litestream restore-path bugs — mitigated: post-restore integrity check
   always-on, pinned versions, LTX spec small enough for a Rust reader hedge
   (litepages exists); kill-criterion armed.
2. CF ships real self-host DO / Fly open-sources Sprites — the
   4-years-of-EXPERIMENTAL record and their incentives argue not, but speed
   matters: the wedge moments (DO exodus, OpenClaw security) are 2026 moments.
   Related squeeze: if persistent-sandbox idle economics keep improving
   (Sprites, Daytona, exe.dev — a different category, but the same budget), "a
   computer per agent" absorbs mid-scale entity workloads from above. Our
   defensible ground is density + provability (thousands-to-millions of
   entities, sub-cent/mo each, simulator-verified exactly-once) — stay anchored
   there.
3. Category monetization stays thin — mitigated by near-zero cost structure and
   pre-committed kill criteria; this is an adoption play with revenue
   optionality, and is honest about it.
4. V8 patch treadmill — automated bump toil. Single tenancy retired
   isolate-escape from the risk register; hardening belongs to operators who
   choose multi-tenancy, using our equipment.
5. Founder attention — the same risk that ended v1. The agent-built methodology
   is the mitigation, and M0-M1 are sized to prove or disprove it within weeks.

## Recommendation

**Build it — as candidate A staged through B, demoed via C, with D's kill
criteria pre-committed.** (Full scoring: designs/comparison.md.) Start at M0:
`store` + `core` + `sim`, the exactly-once guarantee as provable code. It is the
cheapest possible probe of the two real bets — that the coordination core is now
small enough to hold in your head, and that agents can build it to a standard v1
never reached. Everything after M0 is optional; M0 itself is two crates, one
simulator, and a claim nobody else in the market can make.

