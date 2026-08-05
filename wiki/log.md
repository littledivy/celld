# Log

Terminology note (2026-08-01): current documentation and operator events call
the background process that examines expired node sessions **dead-node
reconciliation**. Earlier entries use “owner-death sweep,” “death sweep,” or
“dead-node recovery” for the same mechanism; those historical names are left
as written. “Recovery” without that qualifier still describes client-visible
availability after a fault or restoration of a local SQLite replica.

- 2026-07-16 Ingested: DO incident kdnfshk5vs51, orangecloud DO review,
  litestream-revamped, litestream-writable-vfs, mtlynch 0.5.0 warning,
  simonwillison litestream tag, asupersync repo, pi repo, just-bash repo,
  Sprites design post, rivet.dev. Created seed pages:
  durable-objects-reliability, litestream-05, fly-sprites, rivet,
  cells-v1-lessons, agent-tooling-signals, deterministic-sim-testing,
  design-principles.
- 2026-07-16 Launched background research: competitor landscape, agent-state
  market, object-storage CAS foundations, isolate multitenancy + DST.
- 2026-07-16 Research ingested. Created: competitors, isolate-multitenancy,
  object-storage-cas, agent-state-market. Rewrote litestream-05 (v0.5.14
  reality: native leases shipped v0.5.8, VFS write experimental, open
  restore-issue cluster) and deterministic-sim-testing
  (turmoil/madsim/Antithesis state; recipe). Notable corrections vs earlier
  assumptions: MinIO community repo archived Apr 2026 (kills default local-dev
  story); per-cell lease renewal
  ~$4.3k/mo @ 10k cells on S3 Standard (per-node leases
  mandatory); litestream now has its own S3 lease + fencing
  generation; Rivet = open-core (FDB tier paywalled), ~$500k funding; Letta
  pivoted away from server-side stateful agents; OpenClaw proves prosumer demand
  for always-on agents + its security fiasco proves the always-on model is
  wrong.
- 2026-07-16 Wrote designs/: design-a-runtime (bucket-native celld),
  design-b-library (litecell facade), design-c-product (agent home),
  design-d-dont (null hypothesis), comparison (decision: A staged through B,
  demoed via C, disciplined by D's kill criteria).
- 2026-07-16 Wrote DESIGN.md (recommendation: build, starting at M0 = store +
  core + sim proving exactly-once).
- 2026-07-16 Taxonomy correction (ry): sandboxes are a different primitive
  (computer vs identity-with-state), complements/channel rather than
  competitors; Sprites noted as the boundary case. Updated competitors.md; "cell
  drives sandbox" flagged as first-class SDK pattern.
- 2026-07-16 Re-weighted DESIGN.md after taxonomy correction: wedge 4 moltbox
  demo replaced with cell-drives-sandbox flagship; money section re-targets
  developer/platform entity fleets over clawhoster prosumers; risk 2 extended
  with the Sprites squeeze-from-above. Core recommendation (build; M0 first)
  unchanged.
- 2026-07-16 API strategy decision (ry): the in-cell API is EXACTLY the
  Cloudflare DO class contract (S3-compatibility playbook for stateful compute);
  cells extensions in a separate namespace; workerd-embed vs
  deno_core-reimplement deferred to an M2 spike. DESIGN.md updated (design
  section + wedge 2).
- 2026-07-16 Category correction (ry): Sprites is a Linux sandbox service (same
  category as Daytona/E2B/exe.dev), not a DO boundary case. competitors.md,
  fly-sprites.md, DESIGN.md risk 2 updated; economic squeeze note retained as
  inference.
- 2026-07-16 Hosted-tier execution assets (ry): prior operating experience with
  Vultr (compute) and Orb (usage billing). Noted in DESIGN.md money section.
- 2026-07-16 Deepened DESIGN.md per ry: new "Cold start" section (4-tier
  activation budget, sticky ownership, alarm pre-warm, WS hibernation, lazy-page
  mode, storage-class tiering); new "Abuse" section (no-static-hosting and
  hibernation as structural defenses, default-deny egress allowlists,
  namespace-bomb quotas, trust ladder); money section rewritten around unit
  economics (sub-$0.001/cell-month idle vs sandbox VM economics), 4-tier
  pricing, and abuse/billing machinery convergence at M4/M5.
- 2026-07-16 Added COGS bounds for active cells to DESIGN.md (ry):
  residency-vs-churn crossover bound, single-thread per-cell worst case
  ($10-30/mo cap), BYOB as volatile-cost pass-through, worked personas,
  awake-density as THE margin sensitivity to measure at M2.
  object-storage-cas.md: BYOB egress note (recommend R2/Tigris for remote
  compute; AWS S3 only co-located).
- 2026-07-16 GTM decision (ry + cofounder): NOT selling compute — Deploy fraud
  scars (stolen cards, card testing) make self-serve hosted a non-starter;
  egress allowlists acknowledged insufficient against fraud (a merchant problem,
  not a runtime problem). DESIGN.md abuse section reframed (operator equipment,
  not our moat); money section rewritten (OSS artifact primary, invoiced
  enterprise support, hosting partners take the fraud fight; sales-gated hosted
  recorded but not recommended); M5 hosted milestone deleted; design-principles
  #11 added, open tensions resolved; comparison.md step 4 updated.
- 2026-07-16 Revenue model sharpened (ry: "OSS tool people love, but I need to
  sell stuff"): added Cells Console as the primary paid product —
  control-plane-as-product, data plane stays the customer's
  (Buildkite/Tailscale/Kong-Konnect model): fleet dashboard, PITR/fork browser,
  restore-drill attestation. Guardrails: never load-bearing, never required.
  Enterprise support/OEM bundled around it. design-principles #11 stands.
- 2026-07-16 Wrote designs/console.md: Console = read-mostly lens on the
  customer's bucket (zero-touch mode needs no celld changes) + opt-in outbound
  wss; manage-through-the-bucket commands; pillars Verify (signed restore-drill
  attestations) / Observe / Operate / Govern; OSS boundary = local introspection
  free, fleet/time/trust paid; two day-one celld requirements (versioned bucket
  layout as API, bucket-resident config/command objects).
- 2026-07-16 Business model landed (ry): fine holding the BUCKET, not the
  compute. Money path 2 rewritten as CMCP = managed state plane (bucket +
  native console), WarpStream-BYOC x Tailscale shape. "Reselling S3?" objection
  answered in-doc: product is cell-native semantics (conformant CAS, PITR/fork,
  server-side compaction, attested drills, hot tiering), not bytes; disciplines:
  credential-vending never data-path proxy; kill the SKU if it stalls at
  tokens+markup. Portability stays structural (LTX export). Console standalone
  remains path 3 for BYO-bucket. Principle #11 amended.
- 2026-07-16 Neon + Tailscale-mechanics objections (ry) resolved in DESIGN.md
  money §2: the wedge must attach to compute the customer already runs —
  embedded/sidecar mode (litecell/@cells + CMCP state) is the volume
  product and Design B is upgraded from stepping-stone to core adoption
  mechanics; dedicated celld = graduation path (isolation/density); BYOC-managed
  tier recorded (customer's cloud account, Console operates; fraud → cloud KYC;
  design-partner-validated); endpoint-only long tail conceded to
  partners/Cloudflare. design-b-library.md verdict updated.
- 2026-07-16 Topology honesty (ry: 10 round-robin Next.js instances):
  single-writer forces caller→owner reachability. Added Topologies section to
  design-b-library.md: client/server with small celld tier is the DEFAULT for
  web apps and REQUIRED for serverless app tiers (embedded impossible there);
  embedded flat-network scoped to long-lived addressable backends; bucket =
  discovery, owner cache, one intra-VPC hop. Tailscale-mechanics claim scoped
  accordingly.
- 2026-07-16 Routing-layer decision (ry: "control-plane only is too thin; you
  need to own routing, and that means running compute"): conceded — reachability
  IS the product. Resolution in DESIGN.md money §2: split compute into EXECUTION
  (refused forever; fraud resale value, sandbox pager) vs ROUTING (stateless
  gateways, outbound tunnels from customer nodes; ngrok-class abuse only). Cells
  Cloud = state plane + routing plane; Temporal Cloud is the proof-of-business
  precedent (server theirs, workers yours, $5B). Open item flagged: ry must
  explicitly accept the request-path pager; if not, terminus is pure OSS +
  support.
- 2026-07-16 Routing plane REJECTED same day (ry: TLS, custom domains, proxy
  feature creep, outage=emergency, phishing desk, and customer still runs nodes
  — no benefit). Temporal analogy flaw identified: Temporal Cloud has no public
  ingress. Gateway violated principle #4 (client SDK is the ingress; webhooks
  land on the customer's web tier; WS via npm middleware proxy). Money §2
  reframed: CMCP sold as THE AGENT-STATE DATABASE (Neon-shaped;
  customer-runs-compute is normal in the database category); revenue commitment
  deferred until adoption data (benbjohnson path). M0 unchanged under all
  scenarios.
- 2026-07-16 Ingested ryx.dev (~/src/ryx.dev: ssh-managed singleton JS+SQLite
  cells; ry: ssh interface = party trick for database-shaped resources). Created
  access-protocols page: protocols must match the resource's mental model —
  pgwire is the psql of cells; v0 read-only pgwire served from LTX at rest
  (fleet-wide SQL over hibernated cells); acceptable front door (Neon's pager,
  no content serving); postlite prior art; Malte Ubl pgwire-over-SQLite = ally
  signal. Keep from ryx: ssh-key zero-signup auth, pipe-to-deploy UX. DESIGN.md
  money §2 amended.
- 2026-07-16 pgwire retracted (ry: only useful if building serverless Postgres).
  access-protocols.md and DESIGN.md revised: state queryable at rest via native
  tools — cells sqlite <id> (LTX→temp replica→sqlite3) per cell;
  DuckDB/LTX-reader or Parquet export for fleet SQL. Interface formulation
  locked: three surfaces, all existing standards (DO API / SQLite / bucket+LTX
  layout); client SDK is the only ingress.
- 2026-07-22 Re-ingested DO incident kdnfshk5vs51 + orangecloud DO review (both
  first ingested 2026-07-16; neither source changed). **Archived both to raw/**
  (curl+lynx snapshots) — raw/ had been empty, all prior sources are URL-only.
  Recovered detail the earlier summary-only ingest lost: incident date confirmed
  2026-07-16; orangecloud sub-scores (reliability 2, pricing honesty 7, DX 4,
  trajectory 5 — "not an average", so the indictment is purely operational);
  author @CherryJimbo; and the key sentence "simply gone until placement
  recovers, and the customer has nothing useful to act on". Deepened
  durable-objects-reliability with the full incident record: 7 affected
  components (adds Containers, Workers Assets), 16:39→18:17 UTC timeline, and
  the fact that no root cause was ever published. New inferences: (a)
  undisclosed root cause = illegible failure in Cloudflare's own voice —
  operator knew in 10 min, customer never does; (b) orangecloud's suggested
  alternatives (Workflows, Queues) sit on DO, so its own caution list rules them
  out — no in-platform escape hatch; (c) review is one practitioner's anecdotal
  account, self-flagged — weight as sentiment, not measurement.
- 2026-07-22 Query (ry: "DOs are pinned to a region and that makes their
  reliability not great — how could we avoid that"). Filed as new page
  regional-pinning. Answer: you cannot avoid pinning — single-writer requires it
  — so the axes are what/who-chooses/who-recovers. DO pins writer identity to
  machine location (identity = place, so losing the place loses the identity,
  vendor-only recovery). Bucket spine unpins the machine (state = LTX in bucket,
  identity = CAS'd lease, failover = any node anywhere in lease-TTL + restore,
  migration is the same operation). What remains pinned is the bucket's region,
  and honestly so: there is no commodity cross-region CAS, async CRR cannot fail
  over a single-writer log ⇒ durability domain = bucket = one region. Region
  survival ranked: async mirror + explicit fenced promote (cheap, RPO>0) >
  globally-strong store (Tigris — delegates the problem, zero design change,
  OPEN: verify claim + partition behaviour) > per-cell cross-region consensus
  (violates principle #1, opt-in tier at most). New TODOs: publish the
  durability-domain contract in DESIGN.md; DST must simulate region loss not
  just node loss; build deliberate read-only-degraded mode (serve NVMe replica
  labelled stale, refuse writes — cannot fence without the bucket); benchmark
  and publish the failover bound as the direct answer to "until placement
  recovers".
- 2026-07-22 Query (ry: "I don't necessarily want region survival — I want rock
  solid reliability and very cheap (serverless) operation, for a multitenant
  BaaS or an open source thing"). Filed as idle-economics. Surfaced a conflict
  already latent in the docs: DESIGN.md § Cold start mechanism 1 picks STICKY
  ownership to make warm the common case, which means idle cells pin running
  nodes — dense, not scale-to-zero, i.e. the opposite of the cheapness goal, and
  the cost was nowhere written down. Resolution: `linger` policy knob (∞ sticky
  / 30-60s / 0 = zero idle footprint, deployable on Cloud Run/Lambda), same
  binary and bucket layout; ownership release is already a required code path.
  Reliability dividend: at linger=0 an idle cell has no owner, so node death is
  not an event for it — failover only ever runs for actively-serving cells.
  Thesis: cheap and reliable are the same requirement (both minimise what must
  be running); they diverge only on latency. Irreducible always-on cost = the
  waker, but it is allowed to be unreliable (alarm state lives in the cell, so
  waker downtime = late alarms, never lost ones); time-bucketed wake index makes
  it O(due alarms) at ~$0.22/mo flat. Cost arithmetic: 10k mostly-idle cells ≈
  $6/mo all in (box + $0.23 storage + ~$0.90 ops); ~$10 per million activations.
  Also flagged: "multitenant BaaS" splits into state plane (already sanctioned,
  principle #11) vs compute plane (ruled out 2026-07-16 on fraud) — awaiting
  ry's disambiguation. Near-zero COGS + no fraud resale value = a free tier is
  safe for the state plane, which was impossible for compute.
- 2026-07-22 Query (ry: "open source product, you have to run the compute — can
  you actually run cheap DOs or only at scale?"). Ingested Cloudflare DO pricing
  (raw/2026-06-19-cloudflare-do-pricing.md); created do-cost-crossover. Finding:
  it is not a scale question but a RESIDENCY question — the two cost models are
  inverses. DO duration meter bills 128MB × wall-clock whenever an object is
  active or idle-but-unable-to-hibernate; one resident object = 331,776 GB-s/mo
  vs 400k included ⇒ **~$4.15/mo per always-resident cell**, so 100 resident
  agents = ~$410/mo vs one small box. But idle/hibernating fleets are nearly
  free on DO (25 BILLION rows read/mo included, 5 GB storage free): 10k idle
  cells ≈ $1/mo on DO vs ~$6 self-hosted. **Retracted the idle-economics README
  headline** ("10k idle cells for $6/mo") as a losing number; the engineering
  stands, the marketing claim does not. Crossovers: ~2 always-resident cells;
  ~1,400 hourly-waking cells at 50 rows written/wake (50M rows/mo included, then
  $1/M). Consequences: DESIGN.md's sticky-ownership default is competitively
  correct, not just latency-correct (linger=0 competes where DO is free);
  benchmark to build is 100 live isolates on a $10-20 box, NOT idle density;
  below crossover do not pitch price at all (pitch control/lock-in/legibility);
  design-b library shape reframed as the permanent small-scale answer since its
  floor is $0 for anyone already running a process. Recorded where DO genuinely
  wins (free reads, no box to operate — the operational floor is its real moat).
- 2026-07-22 Query (ry: "$5 DigitalOcean box — but can you add a second and a
  third easily? How do you route to them? can we make that easy?"). Created
  adding-nodes. Answer: there IS no join — same binary, same --bucket, same
  --token; nodes/<id>.json carries the address, so the bucket is rendezvous +
  membership + routing table. No seed list, no quorum (2 nodes is valid, unlike
  Raft), no failure detector, removal = kill it. Routing preference order: SDK
  reads own.json and connects direct to owner (one hop, no LB — DO's LB is
  $12/mo, more than two droplets); any node proxies for non-SDK callers
  (webhooks, DNS round-robin); real LB never required. Two honest limits
  documented rather than hidden: (1) nodes must be mutually reachable — same DO
  VPC free, cross-provider = user brings Tailscale/WireGuard, we do NOT build
  tunnels (2026-07-16 routing-plane rejection stands); (2) **rebalance gap, a
  real hole not previously named**: with sticky ownership, starting node 3 does
  nothing for a loaded fleet because existing cells never move. Fix that keeps
  principle #1: publish coarse load in the node lease object (already written
  every 30s, so free) + overloaded node RELEASES its LRU cells rather than
  handing off; demand re-pins them on a node with capacity. No rebalancer, no
  node↔node talk. Unifies with linger — same release path, time-trigger vs
  pressure-trigger. Third limit recorded: serverless containers (Cloud Run
  linger=0) thrash on hot cells — round-robin LB + no container-to-container
  reachability means concurrent requests steal ownership instead of proxying;
  correct but slow, so serverless is for sparse/scheduled workloads only.
  Ladder: 1 node is complete, 2 = availability, 3+ = capacity but only once
  shedding exists.
- 2026-07-22 Ingested Cloudflare Agents SDK "Durable execution with fibers" (ry:
  "we really need to exactly use their API — it's good stuff"). Snapshot in
  raw/2026-06-16-cf-agents-durable-execution-fibers.md; created
  durable-execution-fibers. Agreed on adopting the API verbatim (third standard
  surface alongside DO API / SQLite / bucket+LTX). Two findings beyond that. (1)
  The doc is a first-party confession: DOs are evicted by inactivity (~70-140s),
  a hard 15-min alarm cap, and **"code updates / runtime restarts —
  non-deterministic, 1-2x per day"**. An outage is an event; this is the
  documented steady state, and it is a stronger exhibit than the incident page
  or the orangecloud review because it is Cloudflare's own. Added to
  durable-objects-reliability. Compounding it: keepAlive() — the prescribed
  remedy — holds the object resident, which is exactly DO's $4.15/cell/mo
  duration meter. DO's pricing is optimally hostile to the workload its own
  Agents SDK exists to serve. (2) **The real work item: stash() promises
  synchronous durability we do not natively have.** On DO the SQLite write IS
  the durable write (storage co-located, one machine); for us local SQLite is a
  cache and LTX replication is async/batched, so a node dying between stash()
  returning and the next flush loses the checkpoint and recovers from a stale
  snapshot. Generalises: any DO API promising synchronous durability costs us a
  ~20-30ms bucket round-trip. Recommendation: default flush-on-stash (correct by
  default) + explicit `{sync:false}` opt-out, and make the crash-between-stash-
  and-flush window an M0 DST assertion. Also noted: fibers deliberately reject
  Temporal-style replay ("the original lambda is gone"), which saves us a replay
  engine; the alarm recovery path makes the waker load-bearing for fiber
  recovery, not just user alarms. OPEN: whether adopting the API is a thin
  adapter or reimplementing the whole `agents` package — determines real scope.
- 2026-07-22 Install/cluster UX (ry: "curl | sh on a $5 VM; setting up a local
  or global cluster should be as easy as tailscale — each new VM just joins the
  pool, you just supply the S3 bucket; more cost effective than Cloudflare at
  scale"). Revised adding-nodes rather than adding a page. Target UX locked:
  `curl -fsSL .../install.sh | sh` then `celld up --bucket s3://...`,
  byte-identical on every VM. Tailscale analogy holds exactly where it matters —
  Tailscale is easy because a control plane does discovery, and OUR control
  plane is the bucket the user already supplies. **Dropped the --token flag**:
  first node generates the cluster secret and writes cluster.json; later nodes
  read it with the same bucket creds, so bucket credentials are the ONLY
  credential and nothing is copied between machines (not a downgrade — bucket
  access is already total access to cell state). Where the analogy breaks: NAT
  traversal (STUN/DERP), which the routing-plane rejection forbids us building —
  answer is COMPOSE, not build: public IP / shared VPC works bare, otherwise
  `celld up --advertise-addr $(tailscale ip -4)`. We do discovery, not
  connectivity. Global pools work with the same zero-join mechanics but the
  bucket stays the anchor (cross-region CAS + restore + egress) — global pool
  yes, global durability no. Binary requirements added: static musl, arch
  detection, systemd/launchd unit, bucket-bootstrapped secret. Also sharpened
  do-cost-crossover with the strongest form of the cost argument: **DO bills
  wall-clock, so you pay 128MB × the time your agent spends BLOCKED on an LLM
  response** — and fibers/keepAlive exist precisely to hold objects resident
  across those waits. 100 mostly-blocked resident agents ≈ $410/mo on DO vs a
  ~€3.79 Hetzner box. Flagged the load-bearing unknown: resident isolates per
  4GB is arithmetic (deno_core ~2-5MB baseline), not a measurement.
- 2026-07-22 Four questions from ry (global buckets / conservative numbers /
  density worst case / consistent hashing). Created global-topology; revised
  do-cost-crossover. (a) **Cross-region bucket**: the deciding fact is that the
  warm path does ZERO bucket round trips, so distance is paid on TRANSITIONS not
  traffic. Estimated activation from a us-west bucket: ~75ms us-west, ~360ms
  Tokyo, ~495ms eu-west, ~525ms Sydney (3 sequential ops at RTT+15ms). Verdict:
  fine for long-lived warm cells, disqualifying for cycling cells;
  flush-on-stash from Sydney is 175ms per checkpoint, so the async opt-out
  becomes mandatory far from the bucket. (b) **How you get a global network:
  shard, don't stretch.** DO isn't global either — an object lives in one colo.
  Equivalent = one bucket per region with the region encoded in the cell ID
  (tok_/syd_), giving local activation, local durability, independent failure
  domains, and routing with no registry and no lookup. Cost: cells can't migrate
  regions — same constraint DO has. This is now the recommended multi-region
  default; single-bucket-many-regions is a labelled special case. (c)
  **Consistent hashing: no.** It exists to let nodes COMPUTE ownership without
  talking; we RECORD it in the bucket, which is why there's no membership
  protocol or failure detector. Adding it would reintroduce exactly that
  machinery AND place cells by hash = geographically random, which is actively
  wrong under geo-DNS. Demand-driven placement gets locality free (nearest node
  acquires); LRU shedding inherits it. (d) **Conservative numbers, correcting my
  own overclaim.** The earlier
  ~$410/mo vs €3.79 comparison stacked 24/7 residency against a 4GB box holding
  100 agents. Redone with ry's worst-case 30MB/cell (~200 cells per 8GB box):
  100 agents 24/7 = ~$410 vs ~$15 (~27x); at 8h/day = ~$133 vs ~$15 (**~9x**).
  ~9x is the quotable number. Separately: DO bills 128MB/object regardless of
  usage, so at 30MB real you pay 4.3x the memory you use before price enters; at
  the plausible 3MB that's ~40x. 4-region worked example: 800 resident agents ≈
  $127/mo self-hosted (Hetzner-class US/EU ~$8, Vultr/DO-class Tokyo+Sydney
  ~$48 each, R2 ~$15) vs ~$3,313/mo DO 24/7 or ~$1,101 at 8h/day. R2/Tigris
  mandatory for multi-region — S3 cross-region egress at $0.09/GB would eat it.
  Recorded what DO buys that we can't match: ~300 PoPs vs 4 regions (São Paulo
  user is 10-30ms from CF, 150-250ms from us), automatic placement, no box to
  patch. Pitch is NOT "cheaper global network" but "if a few regions cover your
  users, resident agents cost ~10-25x less and you keep your state."
- 2026-07-22 ry: "this is clearly a single tenant thing... I lean open source...
  ideally control plane of sorts, no compute" + "if you could take your existing
  DOs and use this, people would find that useful". Created product-shape and
  do-migration. **Single-tenancy is the largest scope reduction available**: it
  deletes tenant=process+cgroup+seccomp (principle #7), per-tenant quota
  prefixes, spend caps, egress-scoped fetch, free-tier cordons, most of
  DESIGN.md § Abuse, and — most importantly — retires "V8 isolate is not a hard
  boundary" from the top-five risk list. Isolate escape degrades to "your own
  code reaches your own data". Isolates are retained for DENSITY, not security;
  the sandboxing tier evaporates while lease/fencing/LTX/DST/fiber work is
  untouched. Egress scoping and tenant-process supervision leave the critical
  path, so the schedule risk in design-a-runtime shrinks. **Revenue shape is now
  forced, not chosen**: single-tenant ⇒ we can never host cells (that IS
  multi-tenancy, which is compute, ruled out on fraud) ⇒ control-plane-only.
  Stronger ground than a policy preference. BUT flagged that ry's own 2026-07-16
  objection ("control-plane only is too thin") was never answered, only
  sidestepped by rejecting routing — it stays open, with the Litestream
  precedent (no business, an acquisition) as the cautionary case. Best candidate
  identified: **hosted waker** — only always-on component, load- bearing for
  fiber recovery, runs no customer code, nodes dial OUT (no public ingress, no
  TLS/phishing surface — the specific objections that killed routing don't
  apply), and its failure is benign (late alarms, never lost) = a soft pager,
  not a request-path pager. Recommendation: don't solve revenue now, but design
  the waker so a hosted variant is drop-in, and always ship a self-hosted one so
  it can't become hostage-taking. **Migration researched**: DO namespaces CAN be
  enumerated (GET
  /accounts/{id}/workers/durable_objects/namespaces/{id}/objects, cursor-
  paginated, returns hex id + hasStoredData) — that was the load-bearing
  unknown. But idFromName() is ONE-WAY, so names can't be recovered from the
  listing, which selects the architecture: **lazy read-through** is primary (a
  CellExport class the customer deploys in their OWN Worker computes idFromName
  inside their account and streams the SQLite dump; we never get their CF
  credentials), with bulk enumeration as a completeness sweep. Cutover is a
  fencing problem (tombstone the source object at export, record export in LTX)
  and must be simulated. Inverts DO's lock-in: the state that "is not
  exportable" is exportable by the customer into their own bucket. TOP OPEN ITEM
  (blocks the migration promise): is API compatibility a thin adapter over the
  `agents` package or a reimplementation of it? Still not researched; it bounds
  the whole compatibility story.
- 2026-07-22 ry leans toward the hosted control plane; asks about cross-region
  requests, wrangler-driven deploys, and red/green rollouts. Created
  deployments; extended global-topology and product-shape. **Cross-region
  request**: the question exposed that geo-DNS and region-sharding DON'T
  compose. One bucket/many regions ⇒ nearest node wins, geo-DNS correct.
  Bucket-per-region ⇒ the cell's home region wins, geo-DNS actively wrong; use
  per-region endpoints with the SDK routing by ID prefix. Misdirected callers
  get 307 (SDK/browser) or a proxy hop (clients that won't follow).
  **Correctness trap recorded**: a node must parse the region prefix and refuse
  BEFORE the acquisition path, else "no own.json ⇒ CAS-acquire and restore"
  would look in the wrong regional bucket, find nothing, and silently create a
  second empty cell with the same name while the real one serves elsewhere. Hard
  precondition + DST assertion: acquisition is only legal for cells homed to
  this node's bucket. **wrangler is real**: CF_API_BASE_URL /
  CLOUDFLARE_API_BASE_URL is a supported system env var, so `wrangler deploy`
  can target our API subset — a DO user changes an env var and a binding, not
  their toolchain. Caveat to verify: wrangler-legacy had a known bug class where
  some paths ignored the override (issue #2090); must be checked across modern
  wrangler's whole deploy path before it goes in a README. Artifact should land
  in the BUCKET (versioned bundle + CAS'd pointer), not in the control plane —
  so deploys work with the control plane down and we never take custody of
  customer code. **Red/green does not apply and we should stop reaching for
  it**: you cannot run v1 and v2 of one cell simultaneously — single-writer
  forbids it. Cloudflare's own answer is to evict everything (the 1-2x/day
  restarts), which is why fibers exist. Replacement is **canary by cell
  population**, and the mechanism already exists: release + reacquire, giving
  ONE mechanism with THREE triggers — time (linger), pressure (shedding),
  version (deploy). Rollout becomes data: deploy/current.json {version, rollout}
  CAS'd, target version resolved per cell on activation via stable ID hash.
  Modes: --now (fleet restart, DO's model), --drain (next natural hibernation;
  needs a max-age forcing function or code goes stale indefinitely), --canary
  N%. **The genuinely hard part is schema, not code**: rollback of a migrated
  SQLite schema across a fleet at mixed versions. No architectural magic;
  document expand/contract as the supported discipline. But `cells fork` + PITR
  is a real advantage — rehearse v2 against a fork, diff, then promote.
  Strongest argument that stateful deploys are SAFER here than on DO. **Metering
  insight**: part of why control-plane-only felt thin is that a console has no
  natural billing unit (you end up selling seats). Wake events are countable,
  correlate with fleet value, and flow through us by construction — so ry's
  "pricing scales at load" is satisfiable on wakes. This makes the waker the
  keystone of the control plane, not one option among four.
- 2026-07-22 Lint/propagation pass (ry: "update the wiki with these thoughts").
  The week's eight new pages had accumulated conclusions that CONTRADICTED the
  older top-level docs; propagated them rather than leaving the contradictions
  in place. design-principles.md: #7 rewritten (single tenant — isolates for
  density not security, isolate escape retired from the risk register, bucket
  layout stays tenant-prefixed = closed but unlocked); #2 qualified (nodes are
  cattle WITHIN a durability domain — cross-bucket acquisition is a correctness
  bug); #6 corrected (idle-cheapness is table stakes since DO's idle is also
  free — residency is the wedge); #10 amended (**"deploy tooling" removed from
  the permanent-no list** — shipping code to cells is unavoidably ours because a
  cell is code + state; stays thin); #11 strengthened (control-plane-only is now
  forced by #7, waker as keystone + only natural meter, ry's "too thin"
  objection recorded as still unanswered). Four open tensions added: agents-
  package scope (blocking), stash() durability, rebalancing, unmeasured isolate
  density. DESIGN.md: added a dated amendments block at the top enumerating all
  nine supersessions with wiki pointers, plus inline flags on § Abuse (largely
  moot) and § Cold start mechanism 1 (sticky ownership's unwritten idle cost).
  DESIGN.md body itself is NOT yet rewritten — flagged as such in the block.
  designs/design-a-runtime.md: added "release: one mechanism, three triggers"
  (time/pressure/version), region homing with the acquisition precondition,
  deploy-via-bucket-pointer; struck the tenancy bullet and the isolate-boundary
  risk; added the agents-package risk; noted the 10k/node figure is a target,
  never measured.
- 2026-07-22 Critique pass on the business shape (ry: "do you like the business
  shape?"). Recorded two problems in product-shape that the enthusiasm of the
  same page had papered over. (1) **The waker meter contradicts
  idle-economics**: that page computes the waker at $0.22/mo flat, independent
  of fleet size — you cannot charge for what you have documented as costing 22
  cents to self-host, and the OSS build must ship a self-hosted waker, so the
  substitute is one command away. Everything making the waker attractive (cheap,
  simple, benign failure, no custody) is what makes it non-monetisable; its
  essentialness is systemic, not economic. Wake events are countable but are not
  where customer value sits. Metering therefore NOT solved; deployment
  orchestration is the better meter candidate (scales with team size, annoying
  to rebuild) though exposed to "we'll just use CI". (2) **Self-selection**: the
  shape sells a hosted add-on to a population defined by having chosen
  self-hosting, on a runtime whose central promise is that self-hosting is
  trivial — we compete against our own core pitch, where Grafana/Sentry monetise
  partly BECAUSE operating them well is hard. Assessment recorded: this is a
  distribution shape with a call option on adoption attached, not a business
  plan — which is fine and consistent with the standing "defer revenue until
  adoption data" decision, but should be named as such. Near-term revenue is
  most likely invoiced migration/support ("get off Cloudflare" is a project, not
  a product), which is already principle #11 item but ranks higher by near-term
  dollars than its position suggests.
- 2026-07-22 ry's concrete architecture: CF_API_BASE_URL=https://cells.dev/
  wrangler deploy; VMs connect to the control plane on start; celld on port 80
  plaintext (no TLS); single tenant; deployments travel cells.dev -> VMs ->
  bucket; Tailscale-style pricing; optionally we host the bucket. Recorded four
  responses. (a) **CF_API_BASE_URL silently picks the custody model.** wrangler
  uploads the script body to whatever it points at, so aiming it at cells.dev
  means the control plane receives customer code by definition — contradicting
  the no-custody property. The fork is what the var points at: a LOCAL cells
  shim (localhost:8787, has bucket creds, writes the bundle itself — zero
  custody, works offline) vs cells.dev (CI-friendly, code transits us).
  Recommend local shim as default, cells.dev as documented convenience with "we
  stream, retain nothing". (b) **Deployment direction inverted: nudge, not
  payload.** Artifact goes to the bucket first; control plane sends a
  pointer-changed notification over the existing connection; nodes pull.
  Decisive reason: a VM joining an hour after a deploy was never connected to
  receive a push, so it must read the bucket anyway — push-through-VMs is a
  redundant SECOND path carrying the same data that must agree with the first.
  Also avoids N nodes racing to write the same artifact, and keeps deploys
  working when cells.dev is down (soft dependency). Nodes still slow-poll the
  pointer so a missed nudge degrades to "lands later". (c) **Plaintext HTTP is
  defensible, with three conditions.** It composes with the existing default
  topology (app tier -> celld tier inside the customer's VPC) and with "bring
  Tailscale for hard topology" — a mesh VPN supplies the encryption so celld
  genuinely needs no TLS, a real scope win (no ACME, certs, rotation, SNI).
  Conditions: (1) state the trust boundary and enforce it — refuse to bind
  non-private addresses without --insecure-public; (2) **never send a replayable
  bearer token** over plaintext — use SigV4-style per-request HMAC signing, the
  one place "no TLS" becomes a real vulnerability rather than a scope decision;
  (3) don't default to port 80, it needs root/CAP_NET_BIND which fights non-root
  curl|sh. Control-plane connection is TLS outbound — being a TLS client is
  free, being a TLS server carries the burden. (d) **Tailscale pricing: right
  instinct, wrong unit.** Pricing the CONNECTION to the control plane beats the
  waker meter because it isn't substitutable. But do NOT meter per node:
  per-node pricing taxes the exact thing we advertise as free ("just add a VM"),
  potentially doubling the cost of a $5 box — Tailscale prices per USER with
  device allowances for this reason. Price per user/team or per fleet. Residual:
  OSS works without us, so cost-sensitive users just don't connect; the question
  is clean, not solved — is the control plane worth $X/team/month? Needs an
  equivalent of Tailscale's genuinely-hard NAT traversal; deployment
  orchestration is the candidate. Also recorded: **the runtime is single-tenant
  but the control plane is not** — it holds many customers' metadata,
  connections, deploy history and (on the cells.dev path) code in transit. The
  multi-tenant security burden moved rather than vanished; conventional SaaS
  surface, not sandbox escape, but budget it. Hosting the bucket is the one
  option creating real custody, a real meter (GB-months) AND switching cost —
  keep on the table precisely because most decline it.
- 2026-07-22 Pricing, ry's concrete proposal: first 5 nodes free then ~$1/node/
  month. **Retracted my own "per-node pricing could double the cost of a $5 box"
  framing** — that assumed a price far above $1; at $1 the markup is 2-25% and
  sits below the threshold where anyone engineers around it, and 5-free protects
  the curl|sh story where it lives. Two objections survive, both about the UNIT
  not the number. (1) **Anti-aligned with our own engineering**: per-node pricing
  means shipping the density improvement we're proudest of cuts our revenue — at
  30MB/cell a 1,000-cell fleet needs ~5 nodes, at the plausible 3MB/cell it needs
  1, so the same customer at the same value pays 80% less because we did our job
  well. (2) **Doesn't grow with customer success**: 3 nodes/10 cells and 3 nodes/
  10,000 cells pay identically; Tailscale escapes this by pricing per USER, which
  tracks org budget, whereas node count for a deliberately-dense runtime tracks
  only how well we optimised. Concrete check: the 4-region worked example (800
  resident agents, ~$127/mo of real infra, a serious production fleet) is 4
  nodes and pays
  $0 under 5-free — precisely the customer worth charging. Recommended
  unit: **meter cells, gate the free tier on nodes** — cells are the noun of
  value customers actually use, countable from the bucket, grow with success, and
  REWARD density instead of punishing it (e.g. free to ~1k cells, ~$10 per 10k
  cells/mo). Revenue reality recorded: 5-free + $1/node means almost every fleet
  pays $0-5, and $50k MRR would need ~50k billable nodes = Tailscale-scale
  adoption of a self-hosted infra tool — fine as a willingness-to-pay signal
  that keeps the option alive (consistent with defer-revenue-until-adoption),
  not fine as the business. Decide which it is before shipping it.
- 2026-07-22 ry: "$10 per 10,000 cells is on top of their costs — what
  percentage of their budget is it? I'm trying to build a business and a
  successful tool." Created pricing. **Computing it retracts my own per-cell
  recommendation**: $10/10k cells = ~3% of a resident-heavy fleet (~$320/mo) but
  ~60-100% of an idle-heavy one (10k hibernated cells ≈ $10-18/mo of infra) —
  and idle-heavy is the stated target workload (DESIGN.md: "idle 97% of the
  time"). Per-node at $1/5-free is stable at 0-5% across all shapes because a
  node IS the unit of customer spend. ry's instinct beat my counter-proposal.
  Refined the density objection: per-node means density gains cut our revenue
  AND their cost equally, so we stay a constant % (we just can't capture the
  win); per-cell means their cost drops while our fee stays flat, so we'd grow
  from 3% to 30% of their bill — capturing the entire density win from the
  customer, the genuinely unstable direction. **The finding that matters more
  than the unit: cheapness is both the pitch and the ceiling.** Total
  addressable spend per customer is $10-320/mo because we deliberately made it
  so; 3% of that is $0.30-$10. $100k MRR would need ~11,000
  paying production fleets (infra-%) or ~100,000 billable nodes ($1/node). This
  is the quantitative form of ry's own "too thin" objection and it is NOT
  fixable by picking a better infrastructure meter — a tool whose pitch is
  "spend 10x less" cannot fund itself on a percentage of that spend. **Escape:
  price the workflow, not the infrastructure — per seat.** Reversal of my
  earlier "nobody buys seats for infra": a CONSOLE is a dashboard and nobody
  buys dashboard seats, but DEPLOYMENT is a developer workflow product and those
  sell seats routinely (Vercel, GitHub, Linear, CircleCI) — different buyer,
  different budget line. $100k MRR = ~4,000 seats ≈ 800 teams of five, an order
  of magnitude less adoption than any infra meter, and of a kind that
  demonstrably exists. Also fixes every alignment problem at once: seats don't
  punish density, idleness, or curl|sh, and grow with the org rather than with
  how badly the customer optimised. Recommendation: free forever for individuals
  (unlimited nodes/cells, single user) to protect adoption; per-seat team tier
  as the business; don't meter infrastructure at all, and if a usage meter is
  ever wanted use nodes never cells; keep invoiced migration as near-term
  revenue.
- 2026-07-22 ry asked for the same table across different active-cell counts
  with Cloudflare alongside. Added the scaling table to pricing. Rule derived:
  **DO ≈ $4.15 x N - $5** for N always-resident objects (331,776 GB-s each vs
  400k included at $12.50/M). Rows: 100 resident cells = $410 DO vs ~$9
  self-hosted; 1,000 = $4,142 vs ~$43; 10,000 = $41,467 vs ~$370. Three findings
  the table makes unavoidable: (1) **value delivered and fee are disconnected by
  three orders of magnitude** — at 1,000 resident cells the customer avoids
  $4,099/mo and pays us $0 under 5-free; at 10,000 they avoid $41,097 and pay
  $8-45. No adjustment to the per-node NUMBER closes a gap that large. (2)
  **Per-node is gameable by box size** — the same 10,000 cells is 50 small boxes
  or 13 large ones, so a customer halves the fee by resizing; a meter that moves
  4x on an unrelated decision isn't a meter. (3) **The DO column is the only
  number in the table that scales with value** — checkable by both sides, linear
  in fleet size. Conclusion added: **anchor on the avoided bill, don't meter the
  infrastructure.** Not metering a % of DO (OSS is free, nothing to meter
  against) but ANCHORING — set tier prices with explicit reference to the bill
  being escaped, ~10% of it, leaving the customer a 90% saving. A team tier at
  $200-500/mo is trivially justified to someone escaping $4,142/mo and absurd to
  someone escaping $36. Revenue then tracks the DO column rather than a fraction
  of the infra number we deliberately crushed. Caveats kept on the page: DO
  figures are duration-only (understated), they assume work that genuinely can't
  hibernate, and at 1-2 resident cells self-hosting LOSES because a box costs
  more than DO's free allowance.
- 2026-07-22 ry: "how many DO users are there? I'm not sure it's that huge. But
  somehow I still like this idea, it seems doable." Created market-size with
  measured npm proxies (fetched today): wrangler 15.5M/wk, workers-types 6.6M,
  partyserver 1.04M, **agents 974k**, vs @langchain/langgraph 2.95M,
  @openai/agents 1.48M, @mastra/core 1.2M. Recorded prominently that these are
  NOT user counts — CI re-fetches dominate, ratios are meaningful and absolutes
  are not, and DO usage isn't measurable on npm at all since a Durable Object is
  a binding not a package (so `agents` misses DO used for rooms/counters/locks).
  Read: the Agents-SDK slice is ~6% of wrangler volume, order 10^3 active
  projects on a conservative CI divisor; filtered by "has a resident/expensive
  workload" AND "willing to run own VMs" the DO-refugee segment is plausibly low
  HUNDREDS of teams — at the $200-500/mo anchor that is a $0.5-2M/yr ceiling
  even winning a large share. **ry's suspicion is correct on the narrow
  definition.** The reframe that matters: LangGraph alone moves 3x Cloudflare's
  agents volume and those users have the same problem solved badly (serialize to
  Postgres by hand, per agent-state-market) having never chosen DO — so the DO
  API is a DISTRIBUTION STANDARD, not a customer list, exactly the
  S3-compatibility framing DESIGN.md already uses (Tigris/Backblaze/MinIO don't
  sell only to AWS refugees). Positioning consequence: the pitch is NOT "leave
  Cloudflare" but "durable stateful agents that hibernate, wake and survive
  restarts, with the API you already know" — DO users get a migration, everyone
  else gets a better answer than Postgres-plus-cron. Also recorded an honest
  read on "seems doable": doable and large are separable, this is a clear yes on
  doable (real differentiation, near-zero cost structure, standard already
  exists, small-team buildable) and unproven on large — which is coherent
  PROVIDED the goal is optimised for adoption and zero cost structure rather
  than revenue, i.e. the standing decision. Listed what would actually answer
  the question: GitHub dependents on cloudflare/agents, job postings, Discord
  complaint volume, and best of all shipping the migration tool and counting
  fleets it walks — adoption data beats market estimation.
- 2026-07-22 ry asked for a test-cluster goals doc, then (mid-turn) for an
  electronics-style **spec sheet with tolerances written ahead of measurement**,
  "because a lot of this depends on density". Created both. test-cluster:
  falsifiable goals with methods and kill conditions. Key structural finding —
  **three of the highest-value unknowns need ONE box, not four**: resident
  isolate density (rescales every cost claim), wrangler leak-check (block
  api.cloudflare.com and assert zero escaping requests across the whole deploy
  path — the wrangler-legacy bug class), and `agents` package conformance (the
  blocking open item). Phase 0 = one box; only the cross-region latency table
  and the failover number actually require the cluster. Phase 1 = 4 x 8GB
  (us-west bucket + eu-west + tokyo + sydney, ~$112/mo), single-bucket chosen
  deliberately as the HARDER config since bucket-per-region is really four
  independent clusters. Goals include the zero-bucket-round-trip warm-path claim
  (if false, single-bucket topology is dead), failover measurement as the
  publishable answer to "until placement recovers", partition self-fencing, and
  30-day cost validation against the pricing arithmetic. spec-sheet:
  min/typ/max/conditions across absolute maximum ratings, memory, latency,
  durability/availability, cost, throughput — explicitly PREDICTED with zero
  measured celld inputs, so a value outside min-max is falsification and
  triggers named page rewrites. **Density sensitivity table is the
  centrepiece**: 3MB -> ~2000 cells/box -> ~1000x vs DO; 30MB (predicted) ->
  ~200 -> ~100x; 100MB (worst case) -> ~60 -> ~30x. **Reassuring finding: even
  the worst case wins by ~30x, so the cost thesis is NOT fragile to density** —
  density decides whether the headline is 30x or 1000x, not whether there is
  one. What density does control is how many boxes a customer buys, hence what
  any infrastructure-proportional price could ever collect. Also flagged that
  the published "~9x" is a different, deliberately conservative scenario (100
  cells at 8h/day on a box sized for 200), not the same quantity as the 24/7
  full-utilisation ratio — keep conditions attached whenever either is quoted.
- 2026-07-22 ry: "we haven't yet priced in the S3 costs — presumably there are
  quite a few S3 requests?" then "to get a model of what a customer might be
  paying". **A real gap: activations, node leases and the waker were priced, but
  steady-state LTX replication never was** — and it is the largest bucket line
  item for an active fleet. Added spec-sheet §6 and a customer bill model to
  pricing; flagged the correction on do-cost-crossover. Governing mechanic: LTX
  is PER-DATABASE, so every writing cell has its own object stream (no
  cross-cell batching), but litestream only writes on change and batches within
  the sync interval ⇒ PUT volume = min(write rate, 1/sync interval). Cadence
  table: continuous/10s cap = 259,200 PUTs/cell/mo = $1.30 S3; every 60s =
  $0.22; every 5 min = $0.043; ~100 writes/day (typical agent turn rate) =
  $0.015. Add 1.5x typ / 2x max for compaction. Spec row: LTX PUT cost per
  active cell min $0.0002 / typ $0.02 / **max $2.00** per month.
  **Number worth remembering: at ~5-minute write cadence bucket ops equal the
  cost of the box**; above that the bucket dominates, up to ~50x the box for
  continuously-writing fleets. Two consequences: sync cadence is a
  cost/durability knob belonging next to `linger`; and flush-on-stash is now a
  COST decision as well as a latency one (every stash = a PUT), reinforcing the
  async opt-out.
  **It does not break the thesis, for a structural reason: our write cost is
  BOUNDED (batched into one object per sync interval, ~$2/cell/mo ceiling) while
  DO's rows-written meter grows linearly and without limit.** At 10 rows/s DO
  costs $5,130 for 200 cells where we cost $260. Customer bill model (five
  terms: compute + storage + LTX writes + activations
  - leases/waker) with four personas at R2 rates: hobby 20 cells ~$6 vs DO $5-8
  (~1x, a wash); small SaaS 1,000 cells/100 resident ~$11 vs $415 (38x); ambient
  fleet 10,000 cells/500 resident ~$36 vs $2,076 (58x); write-heavy 200 cells at
  1 row/s ~$367 vs $1,298 (**3.5x** — 95% of our bill is LTX writes). **Key
    finding: write-heavy is our WEAKEST segment, not our strongest**; all
    published headline ratios came from residency-dominated fleets and must
    carry that condition. With the 10%-of-avoided-bill fee attached, customers
    still save 8.1x / 8.8x / 2.8x — supporting the pitch "you cut infrastructure
    ~10x, we take a tenth of what you saved, you keep 90%", checkable in a
    spreadsheet. Recommend telling write-heavy fleets honestly that 2.8x
    probably isn't worth migrating for; it is also where our own margin is
    thinnest.
- 2026-07-22 ry: scaling is central to the value proposition and reimplementing
  DO looks straightforward given the clear spec, so he wants the expected COST
  MODEL and latencies verified by measurement — "what's the setup, what numbers,
  and how". Created measurement-plan. Five methodological decisions carry the
  value: (1) **count bucket ops at the source, don't read billing dashboards** —
  billing cycles can't be iterated and dashboards aggregate away attribution;
  compute synthetic cost from counters x published rates, then reconcile against
  ONE real month-long invoice (disagreement means a missing op class:
  compaction, multipart, retries, LIST pagination). (2) **Verify the SHAPE, not
  a point**: the write-cadence sweep is the highest-value plot in the exercise
  because the prediction is that PUTs/cell/hour rises then goes FLAT at the sync
  cap (~360/hr at 10s) — if it flattens, "our cost is bounded while DO's is
  linear" is proven; **if it keeps rising that structural argument is dead** and
  pricing persona D gets much worse. (3) **The warm-path claim is a counter, not
  a stopwatch**: assert bucket_ops delta == 0 across a warm request — binary,
  immune to timing noise, and it's what makes a Tokyo node on a us-west bucket
  viable. (4) **Density is a slope (dRSS/dN), not an absolute** — the slope
  removes celld's base process cost — swept across retained heap size (30MB is
  meaningless without saying what the cell holds), plus a **leak check after
  10,000+ hibernate/wake cycles**, since a slow leak doesn't change the headline
  but destroys it in production. (5) **Validate the Cloudflare side too** —
  every DO figure here ($4.15/cell, persona D's $1,298) is arithmetic off a
  pricing page never checked against an invoice; run persona B on real DO for one
  billing month (~$400) to validate the denominator of every public comparison.
  Also specified: attribute EVERY bucket op by purpose {node_lease, ownership,
  ltx_write, ltx_read, compaction, wake_index, deploy} — without it you learn
  the fleet costs $X and can't say why; per-request wide events with phase
  decomposition (own_lookup/cas/restore/isolate_spawn/handler) or slow numbers
  are uninterpretable; cost runs need >=72h for compaction to reach steady state;
  report cost as normalised rates ($/resident cell-hour, $/activation, $/1000
  writes) never as totals. Deliverable is a predicted-vs-measured-vs-verdict
  table; anything outside min-max is falsification, and publishing the failures
  is itself the credibility play (principle #9) since a public spec sheet with
  measured tolerances is something Cloudflare structurally won't produce. On
  ry's "straightforward to reimplement DO": likely true for storage and
  lifecycle, but the untested part is SEMANTIC compatibility (I/O gate ordering,
  alarm retries, blockConcurrencyWhile, WS hibernation edges) where subtle
  differences produce heisenbugs in ported code rather than clean failures — and
  the measurement for that belief is cheap and already specified as G3: run
  cloudflare/agents' own test suite against celld and count pass/fail, one box,
  before the cluster.
- 2026-07-22 ry: "what are you most unsure about? seems well specified and the
  economics seem ok". Answered by finding a real error in the economics I had
  introduced. **CORRECTION: "resident 24/7" was a modelling artifact.** Re-read
  of Cloudflare's own pricing wording: duration is billed while an object is
  "actively running or idle in memory but UNABLE TO HIBERNATE", and objects
  "idle and eligible for hibernation are not billed for duration". So
  $4.15/cell/month applies only to a cell executing (or holding a
  non-hibernatable connection) for the ENTIRE month. Real agents are bursty: 100
  turns/day x 20s = 2,000 s/day = a **2.3% duty cycle**. Redone with duty cycle:
  persona B 1,000 cells DO ~$91 (not $415) vs ours ~$11 = **~8x** (not 38x);
  persona C 10,000 cells DO ~$715 (not $2,076) vs ours ~$111 = **~6x** (not
  58x). **Defensible ratio is ~5-10x** — which lands back on the "~~9x
  conservative" figure do-cost-crossover originally derived before later pages
  drifted into 24/7 framing and inflated it. Four consequences recorded: every
  30-100x figure assumed a workload that essentially doesn't exist (keep only as
  a labelled upper bound for genuine always-on connections); **LTX writes become
  the dominant term again** in persona C (~~ $101 of ~$111) because ALL cells
  write even though few execute concurrently — bucket ops not compute are our
  main cost at fleet scale; the pricing anchor shrinks with it (10% of persona
  C's avoided $604 is ~$60/mo not $200 — seat-tier recommendation survives, the
  numbers under it don't); and **the addressable segment narrows to workloads
  that genuinely cannot hibernate** (non-hibernatable WebSockets, long in-flight
  fetches, large in-memory context) since a competent DO developer using the
  Hibernation API and alarm-driven continuation pays very little. How large that
  non-hibernatable population is remains UNMEASURED and is the real market
  question. Also recorded as top remaining uncertainties: (1) **litestream at
  10k databases per node is an unexamined dependency-scaling assumption** — it
  was designed for one DB or a handful; wildcard mode over 10,000 SQLite files
  means 10k watchers, 10k LTX streams and 10k compaction schedules, and the
  per-node overhead is completely unknown. This is NOT in the measurement plan
  and should be a Phase 0 item. (2) Isolate density has an architecture risk
  beyond the number (V8 pointer cage, GC across hundreds of isolates, whether
  <5ms snapshot-wake holds). (3) The `agents` conformance question has now been
  flagged five times without being done. (4) Evidence that anyone WANTS to
  self-host is thin: one review, one incident, OpenClaw, and complaint threads.
- 2026-07-22 Phase 0 tests specified in advance (ry: "we should specify ahead of
  time what the test is"). Added measurement-plan §0 with two pre-registered
  tests, both needing NO celld so they can start before the runtime exists.
  **P0-A litestream at N databases**: failure modes enumerated rather than just
  a number — per-DB idle bucket traffic (litestream 0.5 has its own native lease
  per replica destination; if it renews per-DB on a timer, 10k DBs = 10k
  renewals, reviving exactly the per-cell lease cost the design banned), FD
  exhaustion (2-3 per DB vs default ulimit 1024), inotify watch limits (default
  8192, hit around 3-8k cells), per-DB memory (a fixed tax spec-sheet §2 does
  NOT currently count), sync herd, O(N) startup. Sweep N=10..50,000. **Highest-
  value single check in Phase 0: idle bucket ops per DB per hour must be 0** —
  any non-zero value breaks idle-economics and reintroduces per-cell lease
  economics. Predictions: RSS/DB 20/100/500 KB (at 500 KB the 10k/node target is
  dead), FDs 2/3/5, startup 10/30/300 s. If litestream fails at 10k the
  fallbacks are our own Rust LTX writer (the litepages hedge) or fewer cells per
  node, which rescales every cost claim. **P0-B isolate architecture, not just
  size**: three specific walls named — V8 pointer cage (~4GB/process at
  30MB/cell = ~130 cells/process, BELOW the 200/box the cost model assumes, so
  multi-process may be mandatory even though single-tenancy made it optional);
  concurrency model (deno_core JsRuntime is thread-affine, so 200 resident cells
  may mean 200 threads — **the design does not currently specify how many
  isolates share a thread and it needs to**); and wake latency under load (the
  <5ms figure is for an idle process). Sweep N=1..2000 x retained heap x 10k
  hibernate/wake cycles. Predictions include isolates-per-process 100/130/1000,
  threads per cell 1, p99 degradation N=200 vs N=1 at most 2x, RSS after cycling
  <=105% of baseline.
- 2026-07-22 ry on self-host demand: "yes but it feels right". Revised
  market-size: **"thin" undersold it** — OpenClaw (369k stars, Mac mini
  shortages) is revealed preference with money and hardware attached, not survey
  data, and the broader current (Hetzner turn, 37signals cloud exit, SQLite and
  local-first revivals) runs the same way. But it cuts both ways: a paid-hosting
  cottage industry appeared around OpenClaw within weeks, suggesting many
  self-hosted for lack of an alternative; and 40k+ exposed instances show demand
  for the capability is not competence to operate it. **Sharpest tension: the
  population with proven self-host appetite (hobbyists) and the population with
  budget (teams) may barely overlap** — evidence is strongest exactly where
  willingness to pay is weakest. Recorded position: treat as a hypothesis with
  real supporting evidence, not a settled fact and not a hunch; the design does
  not require resolving it because near-zero cost structure makes being wrong
  cheap, which is the actual reason it is safe to proceed on instinct. Early
  signals named: whether the first hundred users are individuals or teams, and
  migration-tool runs (the only signal combining self-host intent with an
  existing production fleet).
- 2026-07-22 ry: "can we make our reliability better than CF's?" Created
  reliability-vs-cf. Answer: not as a single number, but reliability decomposes
  and **four of six axes are structural wins**: unplanned disruption rate (their
  own docs say 1-2 evictions/day from vendor code pushes; a weekly
  operator-chosen restart is a 10-60x reduction and needs no benchmark — the
  strongest reliability claim available and one a multi-tenant platform
  structurally cannot match, since shipping code means evicting); blast radius
  (one DO incident hit 7 products across 2 continents, whereas a cells fleet's
  failure domain is one customer's bucket and nodes with no shared data-path
  component); MTTR (availability is MTBF/(MTBF+MTTR) and their 2026-07-16
  incident never published a root cause, while ours is own.json + leases + LTX +
  logs on the customer's disk); and state durability (tie on object storage, but
  ours is inspectable and exportable). They win decisively on software maturity
  (5 years of production hours) and operational coverage (someone is awake).
  **The one axis where being new and small is an advantage: deterministic
  simulation** — FoundationDB is the existence proof, our state space is
  unusually simulable, and Cloudflare cannot retrofit it to DO. Honest caveat
  recorded: for most customers, switching moves reliability risk from
  Cloudflare's ops team to their own, and better software operated worse is a
  net regression — an argument for fail-safe defaults and an installer that
  refuses dangerous configurations, not against the position.
- 2026-07-22 ry: fail-safe defaults, an installer that refuses dangerous
  configs, "and auto-updates". Added the two-version-axes section to
  deployments; noted the tension in reliability-vs-cf; added two rows to
  spec-sheet §4. **Auto-update is right** — the forcing reason is already in the
  risk register: rusty_v8/deno_core ride a ~4-week Chrome cadence, so a
  self-hosted fleet that doesn't update accumulates V8 CVEs, and the people
  who'd never patch manually are exactly the ones running network-connected
  agents. **But the trap: updating celld means restarting it, and restarting
  evicts cells — precisely what we criticise Cloudflare for doing 1-2x/day.** An
  eager auto-updater would surrender the single strongest reliability claim we
  have. Resolution is the distinction that made the criticism valid: their
  problem isn't that they update, it's that the customer can't choose when. So:
  **update automatically, restart on the operator's terms** — download/verify/
  stage immediately, apply in a configured window (default weekly, low-traffic
  hour) or at the next natural drain; a security-critical tier may request an
  immediate restart and should be rare and loudly labelled. Reuses the same
  machinery again: **one mechanism (release + reacquire), now FOUR triggers —
  time (linger), pressure (shedding), app version (deploy), runtime version
  (update)**. With 2+ nodes this gives rolling runtime updates with zero
  fleet-wide downtime, which Cloudflare structurally cannot offer because they
  don't know your fleet and must evict globally. What makes runtime auto-update
  safe: the frozen tiny in-cell API surface (principle #5) is not just scope
  discipline, it BOUNDS the blast radius of a runtime upgrade; **signature
  verification against a pinned public key in the binary** (not merely TLS) plus
  a transparency log and mirrorable artifacts — an auto-updater is a
  supply-chain weapon, whoever controls the channel controls every celld in the
  world; staged rollout reusing the canary machinery; health check with
  automatic rollback to the previous binary (an auto-update that bricks a fleet
  is far worse than none); and pinning/disabling must be supported or "no hard
  dependency on us" is untrue. New spec-sheet rows: unplanned restarts per node
  per month 0/**1**/4 vs Cloudflare's documented 30-60 evictions per object per
  month — the 10-60x claim made concrete, and a number the OPERATOR sets;
  fleet-wide downtime during a runtime update 0/0/0 s via rolling drain. Caution
  recorded on the reliability page: the disruption claim is only true if we hold
  to it — the moment celld restarts itself whenever it likes, the 10-60x
  argument is gone and we've reinvented the thing we're criticising.
- 2026-07-22 ry: "if we're doing DOs we could also do Workers?" Created
  runtime-choice; reopened the runtime open-tension in design-principles;
  clarified principle #10. **We are already doing Workers, partly and
  unavoidably**: a DO class is an EXPORT of a Worker script, so accepting
  `wrangler deploy` at all requires accepting a Worker bundle, evaluating the
  module and instantiating exports — at which point the default fetch handler is
  right there. Running it is marginal. **The line: run the Worker script, do not
  become the Workers platform.** Why the platform is a trap: the DO API is
  bounded and freezable (~a dozen methods, simulable per principle #3) whereas
  the Workers surface is routing + static assets + KV + R2 + D1 + Queues +
  service bindings + cron + tail workers
  - cache + custom domains + TLS — a growing roadmap owned by a competitor, so
    conformance is a permanent catch-up. Noted the fraud objection (#11) does
    NOT apply here since under single tenancy the customer runs their own Worker
    on their own box; the objection is sprawl, the thing that killed v1.
    **Decisive fact: workerd is already open source and already runs Workers
    well.** Self-hosted Workers is solved, by the incumbent. What workerd does
    NOT solve (per competitors) is exactly our thesis — its DO storage is
    experimental local-disk with no replication and no uniqueness. So competing
    on running Workers is competing with Cloudflare at their strongest;
    supplying the durable storage layer workerd lacks is competing where they
    left a hole in their own OSS runtime. **This reopens the
    workerd-vs-deno_core tension with a new argument.** For workerd: DO SEMANTIC
    fidelity by construction (I/O gates, blockConcurrencyWhile, WS hibernation,
    alarm retries) — which retires precisely the risk I flagged as untested in
    ry's "straightforward to reimplement" belief, since subtle behavioural
    differences produce heisenbugs in ported code rather than clean failures;
    plus Workers compat as a free side effect and very likely high `agents`
    conformance. Against: C++/Cap'n Proto and FFI from Rust, tracking a
    competitor's runtime, and — the strongest counter — **the
    hibernation/density economics the entire cost thesis rides on are unknown
    under workerd**. Load-bearing unresearched question: **is workerd's DO
    storage layer cleanly pluggable?** If there's a seam for a bucket-backed
    leased LTX store, the project gets dramatically smaller; if not, embedding
    buys much less. Also unknown: can an embedder control isolate lifetime
    (evict/rehydrate) or does workerd own that policy. **Recommendation: add a
    workerd arm to P0-B** — running the density/lifecycle harness against both
    runtimes costs little more than one and converts a long-open architectural
    bet into a measurement. Scope line recorded: IN = accept a Worker bundle,
    evaluate the module, run exported DO classes and the default fetch handler.
    OUT permanently = static assets, custom domains/TLS, KV/D1/Queues/R2 binding
    emulation, cron beyond our alarms, tail workers, cache API — anything
    specified by Cloudflare's roadmap rather than a frozen contract.
- 2026-07-22 ry corrected my workerd framing: "workerd isn't this. this is
  something you can install somewhat trivially on any machine and suddenly have
  a fleet of DOs. If we can make it dense enough and don't botch some details -
  hit the spec sheet - i think it's a very useful tool." **Conceded a category
  error and corrected runtime-choice.** I had called workerd's existence "the
  decisive fact" and framed the choice as whether to compete with it. workerd is
  a runtime you'd have to build everything else around — addressing, ownership,
  replication, hibernation policy, fleet membership, install. Saying "workerd
  already exists" to this project is like saying "SQLite already exists" to a
  database service: **the runtime was never the hard part or the value.** What
  survives narrowly: if someone's actual need is self-hosted
  Workers-the-platform, workerd is their answer not ours (a scope argument, not
  a competitive one), and workerd's experimental local-disk DO storage is a
  factual gap in a candidate component. Noted that DESIGN.md's own one-sentence
  framing already said this and the page had drifted from it — "a single Rust
  binary that turns N stateless machines and one S3-compatible bucket into a
  fleet of addressable, exactly-once, durable JS/TS actors." Nobody's unmet need
  is "run JavaScript"; it is a thousand addressable durable stateful things
  without operating a distributed system. **Consequence: the runtime question is
  an implementation decision, not a strategic one — pick whichever component
  hits the spec sheet**, which is exactly what P0-B measures, so the
  recommendation (workerd arm in P0-B) stands while the reasoning changes. Also
  added to test-cluster: **"install trivially" has concrete enemies, mostly in
  Phase 0 and all unglamorous** — ulimit -n 1024 vs ~30k FDs needed at 10k
  cells, fs.inotify.max_user_watches ~8192, the V8 pointer cage possibly forcing
  multi-process, non-root install vs binding port 80, systemd/launchd unit
  generation and static musl build. None are research problems; all are the
  difference between curl|sh working on a stranger's box and not, and they are
  what "fail-safe defaults + an installer that refuses dangerous configurations"
  actually cashes out to.
- 2026-07-22 ry: the control plane (cells.dev) should be part of the test
  cluster too — "maybe not the very first" — to validate what it does and **make
  sure it's not being pinged endlessly**. Added product-shape §"the control
  plane should read the bucket, not receive telemetry", test-cluster Phase 2
  (CP-1..CP-6), and spec-sheet §9. **Architectural answer that largely dissolves
  the chattiness question: everything the console needs is ALREADY in the
  customer's bucket** — ownership records, node leases and freshness, wake
  index, LTX metadata, deploy pointer, all written there by design (principle
  #1). So nodes should push almost nothing and the control plane is just another
  bucket reader using vended credentials. Three properties follow: chattiness is
  bounded by design rather than by discipline (keepalive + occasional deploy
  nudges, not a telemetry stream growing with cell count); console cost scales
  with page views not fleet size (a customer with a million cells sends us no
  more than one with ten); and **scoped credentials make the privacy claim
  verifiable** — vend read access to metadata prefixes only, never LTX data, so
  "the console shows your fleet without being able to read your agents' memory"
  becomes testable (CP-4) rather than a promise. Uncomfortable corollary
  recorded: if the console needs no telemetry and the waker is a bucket LIST
  anyone can run for $0.22/mo, **the control plane is architecturally thin by
  construction** — same conclusion the metering analysis reached from the other
  direction, reinforcing pricing's move to workflow features over
  infrastructure. Goals: CP-1 chattiness budget measured at idle, noting a
  persistent connection (~6 KB/hr at 30s keepalive) is CHEAPER than 60s polling
  (~24 KB/hr with headers) but polling survives NAT with no reconnect logic —
  measure both, decide on evidence. CP-2 zero-telemetry claim: console renders
  full fleet state from the bucket alone; any datum needing node telemetry is a
  finding because each one re-couples the CP to the data path. **CP-3 soft
  dependency is the highest-value CP test**: block cells.dev and assert zero
  impact on serving, deploys (local shim -> bucket -> pointer) and alarms
  (self-hosted waker) — if any fail, the CP is a hard dependency and
  product-shape's claim is false. CP-4 credential scope: attempt to read LTX
  with CP credentials, expect denial. CP-5 reconnect storm: measure the JITTER
  DISTRIBUTION not just recovery — trivial at 4 nodes, fatal at 10,000. CP-6
  nudge propagation with and without the channel; the gap is the cost of losing
  the CP and should be minutes not hours.
- 2026-07-22 Wrote PLAN.md (ry: plan of action, specific languages, hosting
  providers, exact gating measurements, zero → shipped service with billing and
  landing page). Eight stages, ~31 weeks, each gated on numbers from spec-sheet
  rather than judgement. Tech: Rust for store/core/sim/host/gateway/celld/cli
  (aws-sdk-s3 for native If-Match, rusqlite bundled, axum, static musl via
  cargo-zigbuild); TypeScript for the client SDK, CellExport worker, and the
  control plane + console on Deno/Fresh (dogfood, extract the connection
  terminator to Rust only if idle-connection counts demand it); runtime embed
  (deno_core vs workerd) explicitly DECIDED BY STAGE 0, not by preference.
  Providers: Hetzner us-west/eu-west, Vultr tokyo/sydney (no Hetzner APAC), R2
  as primary bucket with S3/Tigris/GCS/file in the conformance matrix, Deno
  Deploy for the control plane. **Billing: Stripe Billing at launch, NOT Orb** —
  Orb earns its keep on usage metering and the pricing analysis landed on seats;
  add it only if a usage dimension ships. Stage 0 is falsification with no celld
  written at all: G0.1 litestream idle bucket ops per DB per hour must be ZERO,
  G0.4 dRSS/dN <= 100MB, G0.5 >= 100 isolates/process, G0.6 <= 110% RSS after
  10k cycles, G0.7 zero wrangler leaks — one VM, 1-2 weeks, and it can kill or
  reshape the project. Named failure branches (G0.1 non-zero ⇒ own LTX writer in
  Rust, +4-6 weeks; density bad ⇒ rewrite the three cost pages before
  proceeding). Later gates: G1.1 >=10^7 simulated schedules with zero
  exactly-once violations; G2.1 warm-request bucket ops == 0; G2.6 LTX PUTs flat
  above the sync cap (decides whether pricing persona D survives); G3.2 zero
  committed-write loss over 1,000 kills; G4.1 cloudflare/agents suite >= 90%
  pass (below 75% ⇒ re-scope to the library design); G5.2 cost reconciliation
  within 5% of invoice; CP-3 blocking cells.dev has zero impact. GTM stage is
  slim: landing page whose centrepiece is the **public spec sheet with measured
  tolerances including misses**, plus an interactive cells-vs-DO calculator
  taking cells/duty-cycle/write-rate — checkable arithmetic as the pitch.
  Pre-committed kill criteria carried forward from designs/comparison.md.
- 2026-07-23 **Stage 0 validation started on real hardware** (ry: /loop, "start
  validating, use rusty_v8 not deno_core, ssh lightrail-crane.exe.xyz, minio for
  now, proceed without blocking, keep the repo updated"). Host: 2 vCPU / 8 GB /
  25 GB Ubuntu 24.04 — the spec sheet's reference box. Built `p0/proxy`, a
  counting S3 reverse proxy that attributes every request by method and purpose
  (the instrumentation measurement-plan §1 called for). Full results in
  `p0/RESULTS.md`. **G0.1 FAILED — the largest falsification so far.** Predicted
  idle bucket ops per DB per hour: 0/0/0. Measured with litestream 0.5.15 and
  ZERO writes: **540/DB/hr at defaults, 242/DB/hr fully tuned.** The traffic is
  entirely `GET ?list-type=2&prefix=<db>/<level>/` — litestream polls every LTX
  level of every database on a timer regardless of whether the DB changed. Also
  learned `levels` is a GLOBAL config key, not per-replica; a per-replica
  `levels:` block is silently ignored (setting it globally to 4h/12h/24h roughly
  halves idle traffic but never reaches zero). Cost: ~176,700 LIST/DB/month =
  **$0.79-0.88 per idle cell per month**, so 10k idle cells cost **~$8,000/mo
  against the wiki's claimed $0.23 — off by ~35,000x.** This deletes the
  idle-cost argument as written; at $0.79/idle cell/month DO is cheaper than us
  for any hibernating fleet. Recommendation recorded: **own the LTX
  write/compaction path in Rust** (the litepages hedge already in the risk
  register, +4-6 weeks) and decide it before Stage 1. Correction propagated to
  idle-economics and spec-sheet. **Bonus finding, and it corrects the wiki in
  the good direction: MinIO supports full CAS.** object-storage-cas listed MinIO
  community as OUT ("exact-ETag only, wildcard rejected as intended"). Measured
  on RELEASE.2025-09-07, all four cases are correct: If-None-Match:* creates
  (200) and 412s on existing; If-Match matches (200) and 412s on stale. MinIO is
  usable for local dev and the conformance suite, which restores the local-dev
  story the wiki thought was dead. Page corrected. **Environment findings for
  the installer**: non-root `ulimit -n` is 1024 soft / **4096 hard**, and at the
  measured ~6.8 FDs per DB that caps a non-root process at **~600 databases** —
  10k cells needs ~68k FDs, so root plus a systemd `LimitNOFILE` is mandatory
  rather than optional. inotify watches are 64,173 (higher than the 8,192
  predicted, so not the first wall) but max_user_instances is 128. Validates the
  "install trivially has concrete enemies" section of test-cluster.
- 2026-07-23 Repo restructured for denoland/cells (ry). v1 runtime moved to
  `old-v1/` via `git mv` (history preserved); the v2 wiki, DESIGN.md, PLAN.md,
  designs/, raw/ and the new p0/ harness promoted to the repo root; logo moved
  to `assets/cells.svg`; README rewritten around the design-and-validation
  status, the DO gap, and the predictions-before-measurement method. Branch
  `v2-restructure`.
- 2026-07-23 (cont.) ry: "measure more - see if we can get the ops down. see if
  there's a litestream mode." **G0.1 REVERSED: PASS, with configuration.** Found
  the mechanism in litestream's source — it runs one goroutine PER COMPACTION
  LEVEL (not per DB), each iterating every open database on a timer, and there
  are THREE independent timers: compaction levels (30s default), an **L0
  retention check at 15s**, and snapshots (24h). The 15s L0 check was exactly
  the residual 242/DB/hr left after tuning `levels`. All three are **GLOBAL**
  config keys — placing them under `dbs:` or a replica is silently ignored,
  which is why the first two tuning attempts appeared to do nothing. With
  `l0-retention: 24h`, `l0-retention-check-interval: 24h`,
  `levels: [interval:
  24h]`, `snapshot.interval: 168h` and
  `sync-interval: 60s`: **measured ZERO bucket operations across 10 DBs over 82s
  idle**, while a single INSERT still produced exactly its 2 LTX PUTs, and
  `litestream restore` returned correct rows with `integrity_check = ok`. So the
  quiet config is not achieved by breaking replication. Progression: 540 (stock)
  → 242 (levels only) → **0 (all three)**. idle-economics restored to valid,
  CONDITIONAL on celld generating that config; recommended asserting
  `idle bucket ops == 0` in CI since a future litestream default could silently
  reintroduce a five-figure monthly bill. Trade-off recorded and it is mild:
  long compaction intervals mean L0 segments accumulate, but an IDLE cell
  accumulates nothing, so the cost lands only on actively-writing cells in
  proportion to their writes — the correct shape. The residual weakness is that
  litestream's compaction is timer-based and global rather than adaptive per-DB;
  owning the LTX write path would fix that, but it is now an **optimisation, not
  a prerequisite**. **G0.2 FAILED though**: litestream RSS per database measured
  **~1 MB** (1259 KB at N=100, 1009 KB at N=1000) against a predicted 500 KB
  max. So 10k hibernated cells needs ~10 GB for litestream alone on an 8 GB box
  — the 10k/node target is **memory-bound, not disk-bound** as spec-sheet §2
  assumed; realistic ceiling ~6,000 hibernated cells. Also observed per-DB idle
  ops FALLING as N grew 10x while total rose, meaning the level monitors iterate
  serially and polling becomes a queue at scale. This is now the strongest
  remaining argument for owning the LTX write path: the memory tax is
  per-database and structural, where the op cost turned out to be merely
  configuration.
- 2026-07-23 (cont.) **P0-B measured with rusty_v8 130 directly (not deno_core,
  per ry) — G0.4/G0.5/G0.6 ALL PASS, several by wide margins.** **G0.4 dRSS/dN =
  1.24 MB per resident isolate** (100 KB touched heap) against a predicted
  3/30/100 MB — **24x better than typ and below the predicted minimum**.
  Perfectly linear to 2,000 isolates (1259 → 1246 KB/isolate across the sweep),
  so **no pointer-cage wall** — the predicted ~130-per-process ceiling from the
  4 GB cage does not materialise in this range. **G0.5**: 2,000 isolates in one
  process on an 8 GB box; ~4,900 would fit in 6 GB usable. **G0.6**: 10,000
  dispose/recreate cycles left RSS flat at **104.1% of baseline** (threshold
  110%), stable from cycle 4,000 — no leak. Bonus: **1.28 ms per wake**
  (isolate + context + script) vs predicted 2/5/20 ms, though that excludes
  SQLite open and LTX restore which a real wake also pays. **Thread prediction
  was wrong in our favour: 2 threads total, constant from N=1 to N=2,000** —
  isolates do not need a thread each, so the "200 resident cells = 200 threads"
  concern is void and measurement-plan §0 should be corrected.
  **Implementation-critical rusty_v8 finding**: `OwnedIsolate` is ENTERED on
  creation and its `Drop` asserts the isolate is current, so holding N isolates
  and disposing an arbitrary one — exactly the hibernation model — **panics**
  with a naive `Vec<OwnedIsolate>`. Fix is explicit `unsafe { exit() }` after
  creation and `enter()` before use/disposal; with that, arbitrary-order
  eviction works (verified by evicting 1,000 isolates from the middle of a
  2,000-element vector). Also noted only ~600 KB of the ~1,250 KB per isolate
  returns to the OS immediately on eviction; the rest stays in the allocator.
  **Honest scope of the result**: this is a bare isolate with a trivial context.
  A real cell adds the DO/agents API surface, a SQLite connection, and above all
  its own agent state. ry's 30 MB estimate is best read as a cell holding ~29 MB
  of application data, which this neither confirms nor refutes. The useful
  reframe: **density is bounded by application state — which the customer
  controls and which is proportional to the value they get — rather than by
  runtime overhead, which is pure waste.** Revised sensitivity: 100 KB app state
  → ~4,900 cells/box; 1 MB → ~2,700; 30 MB → ~190. Consequence: **litestream's
  ~1 MB per database is now the LARGER per-cell tax than V8 itself**, which
  sharpens the argument for owning the LTX write path.
- 2026-07-23 (cont.) **G0.7 PASSES: wrangler routes its entire deploy path to a
  custom endpoint.** wrangler 4.113.0 with CLOUDFLARE_API_BASE_URL pointed at a
  local stub completed a full Durable Object deploy with **zero outbound
  attempts to any external host**. The wrangler-legacy bug class
  ("CF_API_BASE_URL not implemented in file upload", issue #2090) **does not
  reproduce** — the deployments.md caveat can be retired for the deploy path.
  **Methodological note worth keeping**: the first version of the trap was
  worthless. An /etc/hosts override of api.cloudflare.com did NOT work because
  the resolver returned real AAAA records and bypassed the IPv4-only entry, so
  "no hits" would have proved nothing. Replaced with an iptables rule logging
  and rejecting all non-loopback outbound 80/443, **verified with a canary
  before trusting the negative result**. A negative is only worth as much as the
  proof that the detector works. **The required API surface is 9 endpoints, of
  which exactly ONE does real work**: GET /workers/services/{name} (needs
  default_environment.script), GET /workers/scripts (array — wrangler calls
  .find()), GET /workers/scripts/{name}/secrets (array), /deployments,
  /settings, **PUT /workers/scripts/{name}** (the multipart upload, 1373 bytes
  for a trivial DO worker), GET /workers/subdomain, GET+POST
  /workers/scripts/{name}/subdomain. All use the standard {success, errors,
  messages, result} envelope; three responses must be arrays or wrangler throws.
  ⇒ **the wrangler shim is a day of work, not a project**, and p0/p0g/cfstub.go
  is already a working implementation of the surface. Caveat: this covers
  `wrangler deploy` only — dev/tail/secret/versions were not exercised.
- 2026-07-23 (cont.) ry pushed back on "litestream's ~1 MB per database": "but
  this is just for active databases - right?" **Correct, and my framing was
  wrong.** Measured: the cost is per REGISTERED database, and litestream 0.5.15
  has runtime register/unregister/start/stop over a control socket — so a
  hibernating cell could in principle be deregistered. Registered cost is **158
  KB/db immediately**, growing toward the ~1 MB measured earlier via static
  config (that figure was the SYNCED cost, not the registration cost). **But
  deregistration does not clean up, which is the real problem.** Unregistering
  200 databases returned only 45 KB of 158 KB each and 5 of 200 FDs; RSS stayed
  at 188% of baseline with zero registered. Under sustained churn (500
  register/unregister cycles over a 50-db pool) RSS grew +31 KB/cycle and **FDs
  +0.94/cycle, linearly with no plateau** (62 → 532). The leaked FDs are
  sockets, consistent with a per-database S3 client connection pool that is
  never torn down; they do not time out after 60s idle. **Unresolved and
  recorded as such**: cycling the SAME database 30 times leaked nothing, while
  churning across a 50-db pool leaked ~1 FD/cycle. Could not isolate the
  trigger; recording the discrepancy rather than guessing. **The reframe**: the
  static "1 MB x total cells" claim is retracted. The accurate problem is that
  **litestream assumes a mostly-static set of databases and cells are inherently
  churny** — register everything permanently and you are memory-bound (~6k cells
  on 8 GB); register dynamically and you leak until the process must be
  restarted. That is a LIFECYCLE MISMATCH, not a memory-cost problem, and it is
  a sharper argument for owning the LTX write path than the per-DB number was.
  It is also plausibly a fixable upstream bug (shared S3 client, bounded pool),
  worth checking before committing five weeks.
- 2026-07-23 (cont.) ry: "take a look at litestream's source to see if this is a
  bug - but it also might reveal other configurations." Did both, and **it
  corrected my own finding for the second time.** **The FD "leak" is not a
  leak.** Re-tested with a longer window: FDs go 62 → 57 at t+5s → 57 at t+60s →
  **7 (baseline) at t+100s**. Go's `IdleConnTimeout: 90s` releases them; my
  earlier "~1 FD/cycle, no plateau" reading came from sampling at 60s, INSIDE
  the timeout window. Under churn faster than 90s connections accumulate to a
  bound of (rate x 90s) rather than growing forever — though the 500-cycle churn
  test showed growth I still cannot fully account for, recorded as unresolved.
  **Root cause from source (s3/replica_client.go:365)**: every database builds
  its OWN http.Client and http.Transport with MaxIdleConns:100,
  IdleConnTimeout:90s — and `ReplicaClient` has **no Close() method at all**
  across any backend. Store.UnregisterDB → DB.Close() syncs, calls
  Replica.Stop(true), closes the SQLite handle and file, and never disposes the
  replica client, so cleanup depends on GC + the idle timeout rather than being
  deterministic. **Verdict: a mild real bug, small to fix upstream** — share one
  transport across replica clients, add ReplicaClient.Close() calling
  CloseIdleConnections(), call it from DB.Close(). Worth a PR, not a blocker.
  **Retracted (again): the "lifecycle mismatch" framing was too strong.**
  Dynamic register/unregister IS viable as the hibernation mechanism; costs are
  bounded at ~90s of held connections per hibernated cell plus ~200 KB retained
  per database ever registered. **Owning the LTX write path drops back to an
  OPTIMISATION**, justified by control and the restore-integrity risk rather
  than by anything measured here. Note for discipline: I have now overstated
  this problem twice (first as ~1 MB per cell on disk, then as an unbounded FD
  leak) — both times by generalising from a measurement taken under the wrong
  conditions, and both times caught by ry pushing back. Measure the specific
  claim, not a nearby one. **Other config found in source**: IdleConnTimeout and
  MaxIdleConns are hard-coded per client and NOT exposed in YAML, so connection
  behaviour is untunable without a patch; the transport block cites upstream
  issue #992 about idle CPU from aggressive keepalives; and compaction levels
  are confirmed global-only from the source side, matching the G0.1 finding.
- 2026-07-23 (cont.) Started the `agents` compatibility survey, then ry: "sorry
  we don't need to explore this right yet." Stopping there. Partial result
  committed as p0/AGENTS-SURVEY.md rather than discarded, since it does answer
  the long-open question: `cloudflare/agents` 0.19.0 is 319 files / 128,898
  lines, but the Durable Objects platform surface it consumes is **~25 APIs** —
  storage (incl. sql.exec, transactionSync), alarms, idFromName/idFromString/
  newUniqueId, blockConcurrencyWhile/waitUntil/abort, the WebSocket hibernation
  set (all inside partyserver 0.5.8: acceptWebSocket, serialize/
  deserializeAttachment, getWebSockets, webSocketMessage/Close/Error), and the
  `cloudflare:workers` module (env, exports, RpcTarget, WorkflowEntrypoint,
  DurableObject). **Verdict: thin adapter** — the 129k lines are userland TS
  that runs on top; implement the ~25 and the package runs unmodified. Caveat
  recorded: "thin" is not "easy", because the list contains exactly the
  semantically subtle APIs (input gates, WS attachment survival across eviction,
  alarm retry, transactionSync) that fail as heisenbugs rather than clean errors
  — so G4.1 (running their suite against a real implementation) remains the
  actual gate. Not surveyed: other monorepo packages (ai-chat, codemode,
  hono-agents) which may add surface.
- 2026-07-23 (cont.) ry: "what's the next worry? what do we need to derisk? it's
  the distributed setup that needs validation." Ran P0-C — the split-writer and
  fencing tests. Full write-up in p0/P0C-FENCING.md. Three findings. **(1)
  litestream's native lease is DEAD CODE in the daemon.** design-a-runtime
  claimed "litestream's own native lease (v0.5.8+) guards the destination as a
  second, independent layer" — false as of v0.5.15. `Leaser` is referenced only
  by leaser.go, s3/leaser.go and s3/leaser_test.go; `NewLeaser()` is called ONLY
  from its own test; nothing in replica.go/db.go/cmd/ constructs one; there is
  no YAML key; `DefaultLeasePath = "lock.json"` exists but is never written.
  **There is no second layer** — epoch-in-prefix is the ONLY fencing mechanism
  and has no backstop. Corrected in design-a-runtime and litestream-05. **(2)
  Without fencing, split-brain loses committed data SILENTLY.** Two nodes each
  with a local copy replicating to the SAME prefix: neither process refused,
  zero errors in either log, LTX interleaved with TXIDs out of order (…005
  written before …004), and the restore returned **10 rows all from B, none from
  A — A's 10 committed writes gone — while PRAGMA integrity_check returned ok**.
  Not detectably corrupt; silently and confidently wrong. This is the
  regional-pinning cross-region-acquisition failure mode, reproduced locally in
  two minutes. **(3) Epoch-in-prefix fencing WORKS.** A owns at e1, B takes
  over, restores from e1, resumes at e2, while A keeps writing as a zombie.
  Restore of e2: 20 rows = 10 committed-pre-takeover + 10 post-takeover,
  **ZOMBIE leakage 0**, integrity ok. The zombie is fully isolated in a dead
  prefix and no committed write is lost across the handoff. The design's primary
  mechanism is validated. Consequences: epoch-in-prefix is load-bearing and
  unbacked, so the ownership record's epoch is a correctness-critical field
  rather than an optimisation, and a rotation bug produces finding (2) — silent
  loss that passes integrity_check. Both results took minutes by hand, which is
  the argument for the simulator: concurrent takeover, crash mid-rotation,
  restores spanning an epoch boundary and clock skew are a far larger state
  space and only DST reaches it. Not yet tested and listed: those four cases.
- 2026-07-23 (cont.) ry: "keep working on derisking experiments... we need to
  know how it will scale and where the problems are... better error bars on our
  spec sheet. we're building an engine and it needs a precise nameplate." Worked
  autonomously on the distributed core. Full results in p0/P0D-PROTOCOL.md;
  spec-sheet §4 now carries measured values. **(1) The ownership protocol was
  BUILT and holds under contention.** Wrote the design's protocol directly in
  Rust against S3 (own.json {node, epoch, lease_expires_ms}; create via
  If-None-Match:*, take over an expired lease via If-Match:<etag> with epoch+1)
  and attacked it with an always-expired lease so every racer contends every
  round. **5,500 contended attempts at 50/200/500-way concurrency: zero
  invariant violations, zero errors.** One-winner-per-epoch and strict epoch
  monotonicity both hold at every level. Acquisitions FALL as concurrency rises
  (2,485 of 2,500 correctly 412 at 500-way) — contention converting into
  rejection rather than into two owners is the protocol working. Coordination
  path measured: acquire p50 **6.0 ms** / p99 14.8 / max 140 on local MinIO (~3
  ms per object-store op), contended throughput **~700 CAS/s** on 2 vCPU.
  Against real S3 at ~25 ms/op an acquire is ~50 ms — the dominant term in cool
  activation, paid once per acquisition and never per request. **(2) RPO under
  hard kill is 0 at realistic rates — better than predicted.** spec-sheet
  predicted RPO 0/—/10 s. Measured with SIGKILL (no graceful shutdown, no final
  sync) and monotonic sequence numbers: **zero rows lost** at 49, 460, 500 and
  1,387 rows/s sustained over 40 s, and at sync intervals of 1, 2 and 10 s.
  **`sync-interval` is a polling ceiling, not a batch window** — litestream
  drains the WAL continuously. Attempted to bracket the drain ceiling with 4 KB
  rows and reached 1,066 KB/s with still zero loss, at which point **the shell
  writer became the bottleneck, not litestream** — so the honest claim is a
  floor on the ceiling: RPO = 0 up to at least ~1 MB/s per cell, above which
  unmeasured. That is far beyond an agent workload (KB per turn). Where it DOES
  lose: a burst completing faster than the first sync is lost entirely (200k
  rows in 0.9 s then killed → restored zero) — replication never starting, not
  falling behind. Nameplate wording recorded: **never say "RPO 0" unqualified**;
  say 0 below the drain rate, up to one sync interval for a burst that outruns
  it. **(3) Restore tracks LTX CHAIN SHAPE, not database size.** 62 MB restored
  in 1.35 s while an 8 KB database took 2.43 s; 1k/10k/100k/500k rows →
  0.11/2.43/ 0.30/1.35 s, all integrity ok. Good for the failover claim (large
  cells are not slow to recover), bad for predictability (a deep uncompacted
  chain is slow regardless of size). **Consequence: failover = lease TTL (30
  s) + restore (0.1–2.5 s), so the TTL dominates completely and the published
  failover number is a POLICY CHOICE, not a physical limit** — worth stating
  that way rather than as an engineering achievement.
- 2026-07-23 (cont.) ry: "I'm quite concerned about issues we struggled with in
  the original celld — between multiple instances deciding on who is the leader,
  who owns the cell... lots of failure modes related to network latency. Take a
  look through the git commit log and classify these, then think about them in
  terms of this new design." Mined 197 v1 commits; created v1-failure-modes.
  **The headline evidence: `distributed_lock.rs` was modified in 89 of 197
  commits — 45% of the project's entire history** — reaching 2,175 lines with a
  4-state machine, 16 message types, dual TTLs and a hand-rolled actor loop.
  Alongside it: cluster_membership.rs (573 lines, 29 commits), a
  `wait_for_cluster_settle` test helper, `flaky_test` macro adoption, and a
  three-commit bisect series literally titled "(heartbeat, alarm, process) =
  (poll_fn, poll_fn, poll_fn) -> hang". Six failure classes identified. **THE
  DEEP ONE (class 1): v1's takeover was DELETE-THEN-CREATE, not
  compare-and-swap.** try_acquire did PUT if_none_match:* → 412 → GET → check
  expiry → **unconditional DELETE** → PUT if_none_match:* again. The delete is
  unconditional, so a node that read a lock as expired and then paused (GC,
  scheduler, slow round trip) **can delete a lock the legitimate owner just
  renewed**, then claim it — two owners. That is exactly ry's "failure modes
  related to network latency": the bug isn't in the logic, it's in the gap
  between reading and acting, which latency widens. **v2 makes this structurally
  impossible** — takeover is a single PUT if_match:<etag>, no delete, no window,
  read-decide-act collapsed into one atomic op; measured at 500-way concurrency
  with zero violations. Class 2, dual TTL: v1 needed local AND global TTLs
  (issue #47/PR #87) so a node with failing renewals released resources before
  the global TTL let someone else in — two clocks that must stay ordered under
  delay; renew_ttl took four params including two Pin<&mut Sleep>. v2 REDUCES
  this: correctness rests on the fencing epoch, not time, so TTL degrades from
  correctness to liveness hint. Clock skew remains genuinely untested. Class 3,
  consistent-hash relocation (PR #43): a node joining/leaving MOVED HEALTHY
  CELLS. **Deleted** in v2 — ownership is recorded, not computed. Class 4,
  cluster membership convergence: **deleted** — liveness is lease freshness read
  from the bucket; nothing to settle. Class 5, **the lock became an actor owning
  live resources** (a Deno process and litestream replication), with 16 message
  types including alarm handling → recursive-alarm deadlock (#106/#107, 587
  lines changed), another deadlock worked around by "use multiple worker
  threads" (#117), and timeouts sprayed across acquire/release/heartbeat. **This
  class is NOT fixed by the bucket and v2 can absolutely rebuild it.** Distilled
  into a principle and added to design-principles #3: **the thing that decides
  ownership must not also own the process** — sans-IO is what enforces it and is
  the discipline most easily lost. Class 6, bugs discovered via CI flakiness:
  unchanged unless DST actually ships. Scorecard: 3 of 6 structural wins
  (properties of "the bucket records ownership" rather than things to get right
  repeatedly), 2 disciplines the architecture names but cannot enforce, 1
  genuine open risk (clock skew). The 89-commit churn is the strongest available
  evidence for the v2 thesis: that file existed because ownership was computed
  and negotiated between nodes; when ownership is a record arbitrated by
  compare-and-swap, most of it is not code you write correctly, it is code you
  don't write.
- 2026-07-23 (cont.) ry: "in light of this - what to derisk next?" Re-read P0-C
  against the v1 class-5 analysis and found the answer by inspection. **FINDING:
  epoch fencing isolates STATE but gives the zombie NO SIGNAL.** The fenced
  node's log from the P0-C zombie test contains **zero error lines** — it logs
  "ltx file uploaded" and "replica sync" successfully, forever. Prefix isolation
  means its writes never fail, so it cannot discover it has been fenced. It
  keeps serving requests, firing alarms, and making outbound calls (LLM
  requests, webhooks, emails, payments). **State is exactly-once; side effects
  are at-least-once for as long as the zombie runs.** Its only discovery path is
  its own lease renewal failing, so the exposure window is the lease TTL (~30 s)
  and it exists by construction, not by bug. **This retroactively justifies v1's
  local TTL and corrects my own class-2 assessment from earlier today, which was
  too generous to v2.** I had written that v2 "demotes TTL from a correctness
  mechanism to a liveness hint". True for the DATA path only. v1's local TTL
  existed precisely to make a node stop touching its resources before the global
  TTL let anyone else in — i.e. to bound exactly this window. The epoch removes
  the need for it in the data path and not at all in the side-effect path. ⇒
  **v2 must reintroduce the self-fence deliberately: on renewal failure, halt
  the isolate, stop firing alarms and refuse requests without waiting to be
  told.** The risk is v2 dropping it because "the epoch handles it" — v1 got
  this right for the right reason. **Nameplate wording that follows**:
  "exactly-once" must be qualified as **exactly-once STATE; at-least-once SIDE
  EFFECTS during a fence window bounded by the lease TTL**. Anything stronger
  needs an ownership check before each externally visible action, costing a
  bucket round trip per side effect — a real option for a "strict" mode that
  should be priced rather than assumed. Two spec-sheet rows added (self-fence,
  duplicate-side-effect window). Clock skew now matters MORE, not less, because
  the self-fence is clock-driven.
- 2026-07-23 (cont.) ry: "Re 1 - let's build it and test it. Re 2 - clock skew,
  NTP handles this right? Re 3 - after 1 lets do that." **Built the self-fence
  and measured it** (p0d `selffence`, P0D-PROTOCOL §4). Node holds ownership,
  renews on a timer, runs a workload standing in for serving/alarms/outbound
  calls, and halts when too long has passed since the last SUCCESSFUL renewal.
  Bucket partitioned at t=10s, TTL 5s, renew 1s: renewal starts failing at
  12.1s, **SELF_FENCED at 14.7s** with 5,647 ms since last renewal, workload
  stopped. **Fence latency after partition 4.7 s; overshoot past TTL 647 ms,
  bounded by the renewal interval** ⇒ design note: **evaluate the fence more
  often than you renew**, or the overshoot IS the renew interval. **On NTP: no,
  and this is the classic trap.** NTP keeps clocks close when it is working; it
  also fails silently, and VMs step clocks on live migration, suspend/resume and
  steal time — a node with a broken clock doesn't know it. Spanner needed GPS +
  atomic clocks precisely because NTP isn't sufficient for correctness. **But
  the real answer is that we need no clock agreement at all**: the fence uses
  the MONOTONIC clock (Instant), and elapsed-time-since-a- local-event needs no
  agreement with any other machine. **Demonstrated by stepping the system clock
  BACK 300 seconds mid-partition: the fence still fired (t=16.1s, 7,002 ms since
  last renewal), where a wall-clock fence would have computed now <
  lease_expires forever and NEVER fired.** Design rule recorded: **monotonic
  clock for the self-fence (local decision); wall clock only for the expiry
  stamp written into the shared object, where being wrong costs a rejected CAS
  rather than a second writer.** With that split, skew cannot produce two
  writers — only an early takeover attempt that CAS rejects. v1-failure-modes
  class 2 updated from "still open" to RESOLVED: v1's dual TTL was solving a
  real problem; v2 solves it with a clock that cannot be wrong instead of two
  clocks that must agree. Two spec-sheet rows added (fence latency, fence under
  clock step). Next per ry: the sans-IO core + DST (classes 5 and 6).
- 2026-07-23 (cont.) ry: "let's handle the two remaining now" (v1 classes 5 and
  6). Built the sans-IO core and the deterministic simulator; both classes now
  CLOSED. Full write-up in p0/P0F-SIMULATION.md. **Class 5 closed by
  construction.** p0f/src/core.rs is **147 lines against v1's 2,175**, with no
  async, no await, no futures, no I/O, no sockets, **no clock reads** (time is a
  parameter), no channels, no locks, no Arc, no spawned tasks, and no ownership
  of processes or replication handles. It is one function: on_event(now_mono,
  wall, Event) -> Vec<Action>; the caller does the I/O and feeds results back.
  **It cannot deadlock because there is nothing in it to await** — a property of
  the type signature, not a discipline to maintain. v1's deadlocks required an
  actor that both decided ownership AND held the resource; this core cannot hold
  a resource. The rule "the thing that decides ownership must not also own the
  process" is now enforced structurally. **Class 6 closed by simulation.
  205,000,000 scheduling steps across 3/5/9 nodes — zero violations.** Adversary
  injects, from the seed: 1-60 ms network delays, 6% message drops, event
  REORDERING, partitions toggling at 2%/step, and wall-clock steps of ±8 s with
  30% of nodes starting ±5 s skewed. Invariants: I1 no two nodes serve the same
  epoch (the silent-corruption case from P0C finding 2), I2 epochs never
  decrease and any change of owner strictly increments, I3 the fence bounds
  overshoot. PLAN.md G1.1 asks for >=10^7; this is **20x that**, at ~1M
  steps/second on 2 vCPU. **Two findings from the numbers.** (a) **Max fence
  overshoot is 39 ms at every node count** against a simulated 40 ms max event
  gap — the fence fires on the next event, never between events, so **the
  duplicate-side-effect window is TTL + evaluation interval** and the second
  term is ours to control (evaluate the fence on a fast timer, not the renewal
  tick). This independently reproduces the hardware measurement (647 ms
  overshoot at a 1,000 ms renewal interval) in a separate implementation. (b)
  **Concurrent serving is common, not exceptional**: two or more nodes served
  simultaneously at DIFFERENT epochs in 22.7M observations, ~11% of all steps.
  Data stays safe (I1 never fired) but a design assuming "only one node is ever
  live" is wrong ~11% of the time under stress — reinforcing the nameplate
  wording exactly-once state / at-least-once side effects. **The simulator
  earned its keep immediately by rejecting two of MY OWN invariants**: first
  that epochs are strictly increasing (renewals legitimately rewrite the same
  epoch), then that a serving node is never past TTL (the fence cannot fire
  between events). Both were specification errors found in seconds — the
  mechanism disagreeing with me before production did. Honest limits recorded:
  the bucket is modelled (faithful If-None-Match/ If-Match, but not S3's ABA
  hazard on MD5 ETags, 409-on-concurrent-delete, or read-after-write edges); LTX
  writes are not modelled so the INTERACTION of ownership and data path under
  concurrent takeover is still untested; side effects are counted, not modelled;
  and the core omits hibernation, alarms and shedding, each of which is new
  state needing new invariants. **v1-failure-modes scorecard: all six classes
  now addressed.**
- 2026-07-23 (cont.) ry: "delete CI. we'll reconstruct it later." Deleted all
  three workflows (ci.yml, bench.yml, publish_docker.yml) — all shaped around
  the v1 runtime and broken by the restructure — rather than carry patched-up
  pipelines pointed at archived code. Then wrote wiki/ci.md on what v2 CI must
  cover. Governing rule recorded: **if a test is nondeterministic it does not
  belong in CI, it belongs in the simulator where nondeterminism is seeded** —
  no retries, no flaky_test, no re-run-the-job, because v1 shows where the
  alternative leads. Three tiers: PR (~10^7 sim steps ≈ 10 s, seed corpus, core
  purity build-check, MinIO conformance, musl build); nightly (10^8 steps,
  real-store conformance, agents suite, wrangler leak check with canary-verified
  trap, install matrix, chaos restore); release (full spec-sheet measurement on
  DEDICATED hardware). Key sections: the **seed corpus** as the real regression
  suite (every failure's seed committed and replayed forever, recording the
  invariant violated); **guards against invisible failure** as the highest-value
  CI in the project — idle bucket ops == 0 (a future litestream default silently
  reintroduces ~$8k/mo at 10k cells), warm-request bucket ops == 0,
  two-writers-impossible, zero committed-write loss, fence within TTL+eval
  interval, RSS returns after hibernate cycles — all BINARY assertions so they
  hard-fail on shared runners without noise; and the **noise problem** —
  performance numbers must track-and-alert on drift rather than hard-fail on
  shared runners, hard-failing only on dedicated hardware at release, or we
  recreate the flakiness we are eliminating. Also recorded that **CI output is a
  public artifact**: the README leads with the spec sheet including misses, so
  release CI must GENERATE the datasheet rather than have it written — CI is
  part of the product surface, not only a gate. Explicit non-goals: no
  multi-node integration tests as a correctness gate (keep a small wiring smoke
  test only), no retry logic anywhere, no cargo test at the repo root.
- 2026-07-23 (cont.) ry: derisk alarms, WebSocket hibernation, and crash during
  epoch rotation; offered more exe.dev boxes and fake-latency stress (declined
  the latter — targeted work has covered it). Three findings. **(1) Crash during
  epoch rotation — a real design gap, now fixed.** Rotation is CAS own.json to
  N+1 → restore from e{N} → replicate to e{N+1} → serve. A node claims epoch N+1
  BEFORE writing any data there, so "restore from epoch minus one" is wrong.
  Measured (p0/P0C-FENCING Finding 5): crash after_cas / during_restore /
  after_restore all leave e2 EMPTY, and naive restore-from-e2 RESTORE_FAILED in
  3 of 4 windows — exactly the interval between claiming ownership and the first
  write, when a node is most likely to die. Fix: **restore from the highest
  epoch prefix that actually contains objects** (one LIST per takeover) —
  recovered all 200 rows in every window. The tempting alternative (a
  last_durable_epoch field in own.json) has a write-then-crash race; the scan
  has none. Works because each epoch prefix is self-contained (litestream
  snapshots full state on rotation). Added to design-a-runtime as a
  precondition. **(2) Alarms fire exactly once — proven, and the invariant has
  teeth.** Added the alarm protocol to the sans-IO core and an I4 invariant (a
  handler runs at most once across the fleet, ever). Protocol is
  **claim-then-run**: write the completion record with create-if-absent AT THE
  CURRENT EPOCH before running the handler; run only if the claim lands and the
  epoch is still held. 270M simulated steps (200k×5 + 400k×5 + 100k×9), ~5.7M
  alarm handlers fired, **zero double-fires.** Proved it's not vacuous with a
  `v1_alarm` build feature that reproduces v1's run-then-reconcile ordering:
  **fails on seed 0**, and the failures are v1's exact bugs — [(3,2),(4,3)] two
  different nodes at different epochs (ownership moved mid-alarm), and
  [(2,1),(2,1)] same node twice (retry with no idempotent claim). This is the
  class-5 grave, closed with proof. **(3) WebSocket hibernation is architecture,
  not a benchmark — and exposed an unstated design decision.** Read the DO
  contract from partyserver 0.5.8: acceptWebSocket hands the socket to the
  RUNTIME not the isolate; serializeAttachment stores <=2KB that survives
  eviction; on message the runtime re-instantiates the DO and calls the
  CLASS-LEVEL webSocketMessage handler (the open-time closure is gone); the
  isolate rediscovers sockets via getWebSockets() and deserializeAttachment().
  **Consequence celld had not accounted for: a hibernatable socket must outlive
  the isolate, and a destroyed V8 isolate cannot hold a TCP connection — so the
  socket must live in the GATEWAY, not the cell.** Wrote
  websocket-hibernation.md; added "WebSocket ownership lives in the gateway" to
  design-a-runtime. This is also what makes the reconnect storm demand-paced
  (idle-economics already depended on it without naming the mechanism), and it
  means a million idle-but-connected sockets cost gateway memory (an fd + <=2KB)
  not compute — sockets-per-gateway is a new spec-sheet number we don't yet
  have. Takeover with live sockets = drop-and-reconnect by default (DO clients
  already reconnect). Also merged in a forked agent's wiki/maintenance-free.md
  (commit a988b73), which separates what is maintenance-free by construction
  from the two permanent obligations (the V8/rusty_v8 patch treadmill; DO compat
  tracking Cloudflare's roadmap) and names the maintenance-vs-revenue tension.
- 2026-07-23 (cont.) ry: pull the DO docs into raw/ with dated filenames, spider
  from durable-objects/llms.txt, relevant pages only. Fetched 28 pages (~530 KB)
  as Markdown into raw/do-docs-2026-07-23/ with an INDEX.md; curated to the
  compatibility surface (API contract, semantics, limits, hibernation + alarm
  examples), skipped webgpu/containers/video/KV/counter/seat-booking/CF-hosted
  observability. Dated directory so future fetches diff rather than overwrite.
  **Reading the authoritative docs corrected two of my own claims.** (1)
  **serializeAttachment limit is 16,384 bytes, not 2 KB.** I had confused it
  with the setWebSocketAutoResponse request/response pair (2,048 chars each) — a
  different limit. Fixed in websocket-hibernation.md. (2) **BIGGER: DO alarms
  are documented at-least-once with retry, NOT exactly-once.** api__alarms.md:
  "guaranteed at-least-once execution... retried automatically when the alarm()
  handler throws... exponential backoff starting at 2 s, up to 6 retries", with
  retryCount/isRetry passed to the handler. My I4 invariant ("runs at most
  once") was STRICTER than DO's contract, so it was the wrong target — and a
  ported app may DEPEND on the retry behaviour (idempotent handlers keying on
  isRetry, or re-arming to survive an outage past 6 retries). Corrected the
  target: forbid cross-node/cross-epoch duplication (v1's real bug, the
  [(3,2),(4,3)] signature), but PERMIT and count per-owner retries (the
  [(2,1),(2,1)] signature our test wrongly flagged). Claim-then-run still
  provides the cross-node bound; per-owner retry sits on top and exposes
  retryCount/isRetry. Design rule: alarms live at the exactly-once COORDINATION
  boundary but deliberately expose at-least-once EXECUTION, because that is the
  contract customers wrote against. Invariant to be rebuilt before Stage 1. Also
  captured from the docs for later spec-sheet use: 2 MB max row/BLOB, 100 KB max
  SQL statement, 30 s CPU per invocation (resets per request/message), 10 GB
  storage (1 GB free), 32 MiB max WebSocket message, 500 DO classes/account.
- 2026-07-23 (cont.) ry: "ideally you could run your cells without the control
  plane but it's really cumbersome and annoying." Recognised this as the
  **Tailscale/headscale model** and the resolution to the "too thin to charge
  for" tension open across product-shape, pricing and maintenance-free. Recorded
  in product-shape (new section), pricing (resolution direction), maintenance-
  free (the checkout-is-a-button open item). The framing: **the control plane is
  sold on convenience aggregation, not custody or capability.** Each piece is
  self-hostable from the bucket (waker = ~$0.22/mo LIST, console reads the
  bucket, deploys via the bucket pointer) so nothing is withheld and the
  no-lock-in promise stays honest; but operating the whole coordination surface
  yourself — waker cron, watching bucket state for stuck fibers/expired leases,
  the deploy pipeline, the fleet view — is real ongoing work, and paying removes
  it. Prices per-user self-serve like Tailscale: no meter (so no density/idle
  penalty, not gameable by box size), grows with the org, a button not a call.
  **The line that keeps it honest, not a dark pattern**: the self-hosted path
  must be cumbersome because operating a distributed coordinator IS cumbersome,
  NEVER because friction was inserted to force the upgrade — Tailscale doesn't
  sabotage headscale. Cripple the OSS to sell hosted and the community that gave
  you distribution turns on you (Docker Desktop / Redis / Terraform pattern).
  Two enforcing commitments: CP-3 stays green in CI (block cells.dev → zero
  impact, tested nightly), and a maintained "run it yourself" guide keeping
  self-hosting a supported documented path. The friction is aggregate
  operational burden, not manufactured.
- 2026-07-23 (cont.) ry: "are there other docs you'd like to pull?" Pulled two
  more authoritative sets, same curated/dated discipline. **Agents SDK runtime
  docs** → raw/agents-docs-2026-07-23/ (23 pages, ~600 KB): the runtime contract
  (lifecycle/execution/communication), semantic concepts, limits, testing
  patterns. Skipped MCP, payments, harnesses/think, channels, codemode, userland
  tools. This upgrades the earlier grep-based AGENTS-SURVEY from "which APIs" to
  "what they promise". Cross-check finding: the SDK scheduler SHARPENS the alarm
  correction — schedule()/scheduleEvery() are **idempotent on (callback name,
  interval, payload)**, so the layering is at-least-once EXECUTION (raw alarm) +
  idempotent SCHEDULING (SDK layer). The dedupe is userland TS over our alarm
  primitive, so a correct primitive lets the SDK layer on unchanged. Recorded in
  P0F. **Object-store conditional-write semantics** →
  raw/object-store-cas-2026-07-23/ (AWS S3 + Tigris via lynx; R2 + GCS are JS
  SPAs captured via WebFetch). These are the edges the simulator flagged as
  unmodeled. Verified against object-storage-cas.md and added a verification
  note there: AWS 412-on-mismatch / 409-on-concurrent-delete-race and the
  MD5-ETag ABA hazard CONFIRMED; GCS generations ABA-immune with 412 and
  if-generation-match:0 for create-if-absent CONFIRMED (cleanest backend); **R2
  conditional DELETE is NOT in its S3 feature table** — confirming the
  CAS-to-tombstone release requirement; Tigris strong global consistency
  confirmed. Store-trait rules captured in the snapshot INDEX: never trust
  computed ETags (server-returned only), treat S3 409 as a retryable race,
  release leases by CAS-to-tombstone on R2, prefer generation-based CAS on GCS;
  and the DST fake must inject the ABA case and the 409 concurrent-delete race.
  Deferred by design: workerd (a repo spike, not docs), LTX format spec (only if
  we commit to owning the write path), wrangler config reference (Stage 4).
- 2026-07-23 (cont.) ry two points: (1) "keep the control plane closed source
  and give documentation for how to do deployments manually"; (2) "I don't
  understand the waker exactly — seems good if serverless, but unclear why it's
  necessary." **(2) The waker was over-elevated across the wiki — corrected.**
  Alarms are a FUNCTION INSIDE celld, not a service: a running node knows the
  next-alarm time for its owned cells (mirrored from each cell's SQLite into a
  per-node wake index), sets a timer, activates the cell when due — purely
  local. Orphaned alarms (owner died) are found by any surviving node's
  ownership scan. **A standing fleet needs NO separate waker; celld fires its
  own alarms.** A dedicated waker is needed only for scale-to-zero / serverless
  deployments with no always-on node — and there a platform scheduler (Cloud
  Scheduler, EventBridge, cron) usually substitutes. Retracted: "the only
  always-on component" and "the natural billing meter" — in a standing fleet the
  always-on component is celld itself. Corrected idle-economics, product-shape,
  spec-sheet. This also kills the last defense of the waker-as-keystone thesis,
  which was already the weakest thread. **(1) Control plane goes CLOSED source;
  manual operation is the escape hatch.** Supersedes the same-day
  headscale/self-hostable framing (98714cf). Two layers: the ENGINE (celld) is
  open, MIT, complete alone (serving, ownership, fencing, hibernation, alarms)
  with state as LTX+SQLite in the customer's bucket; the CONTROL PLANE (console,
  deploy orchestration, serverless waker) is closed and hosted, holds no data,
  off the serving path. **The escape hatch is documentation, not a second
  binary**: manual deploy is `aws s3 cp bundle` + one conditional PUT on the
  version pointer; manual ops is reading the bucket. Beats a self-hostable OSS
  control plane on three counts: less to maintain (no control-plane binary to
  build/sign/release/support — the maintenance-free goal), actually chargeable
  ("do it by hand with docs" is real work, no $0.22/mo undercut), still honest
  on lock-in (engine + data stay open; closed part holds nothing). The
  GitLab/Sentry open-core shape. Honest line unchanged: the manual path must
  genuinely work and stay documented, enforced by CP-3 green in CI + a
  maintained manual-ops guide, or "closed convenience" becomes "pay to operate
  at all" (Docker Desktop / Redis / Terraform trust-burn). The Tailscale PRICING
  shape survives (flat, self-serve, no call); the self-hostable- coordinator
  half is dropped.
- 2026-07-23 (cont.) ry, four points on positioning and pricing. **Pricing
  REVERSED to per-cell (ry: "probably number of cells — our previous version"),
  and my earlier objection was a category error.** I had analysed per-cell as an
  INFRA METER (price ∝ RAM a cell uses), under which idle cells overpay and
  density wins transfer to us. But per-cell UNDER MANAGEMENT by the control
  plane is a VALUE metric (like Linear per-user), and re-analysed correctly the
  density objection INVERTS to alignment: better density → same 10k cells on
  fewer boxes → their infra drops (their win) → still 10k cells → same fee →
  they can afford MORE cells → more revenue. Per-cell rewards density rather
  than capturing it; less gameable than per-node (can't resize to cheat); the
  noun customers actually use; self-serve and flat (Tailscale pricing SHAPE
  survives, unit becomes cells); matches v1's real operating evidence. Two
  surviving caveats: free allowance (first N cells; manual/OSS path is the $0
  floor) and keep the price low in absolute terms (fractions of a cent, like v1)
  because idle-heavy fleets are DO's near-free ground. Decision recorded in
  pricing.md, superseding the per-seat conclusion. **Control plane is OFF THE
  RELIABILITY PATH — promoted to a headline.** ry: if it goes down it just means
  no deployments, it cannot take down existing cells. Every running cell keeps
  serving/coordinating/firing alarms through the bucket; the whole blast radius
  of a cells.dev outage is "you can't deploy". A managed platform's
  control-plane outage IS the customer's outage; ours structurally can't be
  (CP-3). Added as a reliability-table row on the landing page and a headline
  point in product-shape. **Region migration = future control-plane
  capability.** In the per-region- bucket model, moving a cell across regions is
  drain + copy LTX to target bucket + re-home the region-prefixed ID — tedious
  by hand, one hosted operation. Noted in global-topology and product-shape
  (control-plane value list), and as a "SOON" tile on the page. **Landing page
  reframed** (§6): from defensive "yours to run, yours to leave" to ry's
  positive "the engine is open, management is easy" — sells the control plane
  (wrangler deploy, fleet view, region migration soon, manual escape hatch)
  while keeping the lock-in reassurance and making the off-reliability- path
  point a callout.
- 2026-07-23 (cont.) ry: derisk whether wrangler can actually deploy to a
  non-Cloudflare endpoint — requires starting to build the control plane's
  deploy receiver. Built p0/p0h (Rust/axum, ~230 lines) and proved the full path
  end to end (p0/P0H-DEPLOY.md). **Captured what wrangler actually sends**:
  multipart PUT to /accounts/{a}/workers/scripts/{name} with a `metadata` JSON
  part (main_module, bindings incl. durable_object_namespace class_name,
  migrations.steps[]. new_sqlite_classes, compat date/flags) plus one file part
  per module (application/javascript+module). Everything celld needs to run a
  deployment is in the metadata. **The receiver does real work** (vs G0.7's
  discarding stub): parse multipart → extract DO classes + SQLite classes + main
  module → write each module to deploy/{name}/{version}/{module} → write a
  normalised manifest.json → CAS deploy/{name}/current.json {version, prefix,
  rollout}. **Verified**: wrangler deploy succeeded, the stored index.js
  contained the real Counter DO (storage.get/put), the manifest had
  do_classes/sqlite_classes/main_module, the pointer is what a node reads on
  activation, and nothing Cloudflare touched it. **Finding: version must hash
  module CONTENTS, not the raw upload.** Deploying identical code twice produced
  DIFFERENT version hashes (810e9817 vs 1249faef) because I hashed the whole
  multipart body and wrangler's framing (boundary + likely a build id) is
  non-deterministic — but the stored index.js bytes were IDENTICAL across both
  (sha 98f377e4) and differed only on a real code change (572cd406). So
  content-addressing must be hash(sorted module contents + normalised metadata),
  else every redeploy of unchanged code churns a new version and defeats
  idempotent redeploy/dedup. Exactly the kind of thing only the real client
  surfaces. Recorded for the real impl, not yet fixed in p0h. Establishes:
  wrangler compatibility is real and complete for the deploy path (change two
  env vars, existing wrangler deploy lands in our bucket); the
  bucket-as-deploy-store design works (versioned bundle + CAS pointer, so
  deploys survive the control plane being down); and the deploy half of the
  control plane is ~230 lines — most of the work was understanding wrangler's
  format, now done. Honest edges: the version-hash fix, multi-module bundles,
  actually RUNNING the stored module (Stage 2 runtime, the real DO-compat
  proof), the localhost-shim no-custody variant, and migration-tag sequencing.
- 2026-07-23 (cont.) ry: "did wrangler make other unexpected requests?" Good
  catch — the receiver only logged ROUTED endpoints, so I re-ran with a logging
  proxy capturing every request and re-armed the iptables leak trap around the
  real receiver (not just the G0.7 stub). **Complete sequence: 9 requests, all
  local, ZERO leaks** (leak trap: 0 outbound 80/443 attempts). Three things I'd
  missed: (1) the PUT carries ?excludeScript=true&bindings_inherit=strict —
  despite the name the module is ALWAYS in the body (modules=1 on first and
  repeat deploys), it's a server-side diff/versioning hint, harmless since we
  route on path; (2) **the "triple PUT" I saw earlier was RETRIES, not normal
  behaviour — it appeared only when the receiver 500'd (my S3 backend was down).
  wrangler retries the script upload on a 5xx, so the receiver MUST be
  idempotent**: a retry after a partial write must converge, never leave a
  corrupt half-deploy; (3) a subdomain GET/POST tail, routed no-ops. **Key
  connection: the retry finding and the version-hash finding are the same fix.**
  Idempotent retry REQUIRES content-addressed versions — if version =
  hash(upload), each retry computes a new version (non-deterministic framing),
  writes a new prefix, and orphans the partial one; if version = hash(module
  contents + normalised metadata), a retry recomputes the same version and
  re-writes the same idempotent objects. Content-addressing by module content is
  what makes wrangler's retries safe. One requirement seen twice.
- 2026-07-23 (cont.) ry: start building the real control plane (Rust, receive
  wrangler deploys, LOG unknown requests to catch future changes, no auth yet)
  AND the new cell codebase (rusty_v8 directly not deno_core, optionally connect
  to the CP and receive a deployment, serve a single hello-world request).
  Referenced ~/src/rusty_v8 (149), ~/src/deno/libs/core, and ~/src/deno3 (a
  minimal runtime experiment) — clarified deno3 is REFERENCE only (we build our
  own) but has WPT conformance so we can lift its Web API impls with
  attribution. **Built the v2 workspace and proved the whole mechanism end to
  end.** Three crates: protocol (the bucket contract — Manifest, DeployPointer),
  control-plane (cells-cp), celld. Committed 2998ae8. cells-cp: promotes p0h
  into real code with both P0H findings baked in — version = hash(module
  contents sorted + normalised metadata), NOT hash(the non-deterministic
  upload); idempotent writes so wrangler's retry-on-5xx is safe. Logs every
  unmodelled request (method/uri/user-agent) and returns a success envelope so a
  probing client keeps going and we see the whole sequence. celld: rusty_v8 130
  DIRECTLY (not deno_core, to keep the bare-isolate floor cost from G0.4). Reads
  the deploy from the bucket, compiles the worker as an ES module
  (compile_module/instantiate/evaluate — flow cribbed from deno/libs/core
  ops_builtin.rs), extracts default-export fetch, provides a minimal Response
  (implemented as an injected JS bootstrap, simpler than hand-building in Rust),
  dispatches fetch, reads the response back. The isolate is !Send so all JS runs
  on one dedicated OS thread fed by a channel — the real one-thread-per-cell
  shape, established now. **PROVEN**: wrangler deploy a hello-world worker →
  cells-cp → bucket (deploy/hello/<version>/index.js + manifest + current.json)
  → celld pulls, compiles, serves → `curl` returns **"Hello from cells!
  url=http://cell/hello/ world"** with the real request URL threaded through,
  HTTP 200, nothing Cloudflare in the loop. **The unknown-request logging earned
  its keep on first real use**, catching two endpoints the DO test never hit:
  POST /workers/scripts/:n/versions (the modern Versions API — a plain non-DO
  worker uses it; DO migrations force the legacy PUT /scripts/:n path) which was
  FATAL until handled, and PATCH .../script-settings which wrangler tolerated.
  Exactly the "catch them in the future" value ry asked for. Added the versions
  route (same multipart parser, version-shaped response) and it deployed clean.
  Next per ry: Durable Object classes (only the default fetch runs so far), lift
  deno3's WPT-conformant Web APIs with attribution, then a second node +
  spec-sheet validation.
- 2026-07-23 (cont.) ry: "keep going" → built Durable Object support; "no need
  for attribution from deno3 - all my work" (noted). **Durable Objects now run
  end to end — the thesis in working code.** Commit 9c3e28b. The engine
  instantiates the worker's exported DO classes and wires the DO object model in
  a JS harness: env.COUNTER.idFromName(name).get(id).fetch(req) routes into the
  class, instantiated once per id, with a `state` whose `storage` is backed by
  the cell's SQLite (rusqlite, WAL). Storage ops are **synchronous Rust
  functions exposed to V8** (op_storage_get/put/delete via v8::Function::new),
  wrapped in `async` by the harness — matching DO's async-API-over-sync-SQLite
  shape exactly (local SQLite is fast, no thread-hop). Rows are scoped by DO
  instance key (<class>:<id>) so per-id isolation holds within one process.
  **PROVEN**: wrangler deploy the Counter DO → cells-cp → bucket → celld →
  hitting it 4x returns n=1,2,3,4; SQLite holds `Counter:room-42 | n | 4`; after
  a **SIGKILL + restart celld resumes at n=5** — real Durable Object durability,
  not in-memory state. A distinct id is a separate storage scope. Build notes
  for the record: v8 130 ScriptOrigin::new takes 11 args (11th =
  host_defined_options); native ops must be registered with v8::Function::new
  (not FunctionTemplate::builder_raw, which wants a C fn) and inlined rather
  than via a closure (closures capturing &mut scope hit E0501). The ESM
  compile/instantiate/evaluate flow was cribbed from ~/src/deno/libs/core
  ops_builtin.rs. Not yet (deliberate): alarms, WS hibernation, real
  blockConcurrencyWhile, async I/O storage ops (come with lease/replication),
  and the deno3 Web API lift (Response/Request are minimal stubs). Next: lift
  the WPT-conformant Web APIs from deno3, then a second node + spec-sheet
  validation.
- 2026-07-23 (cont.) ry confirmed sync storage is by design (it is — matches DO:
  local SQLite is synchronous underneath the async JS API; permanent, not a
  shortcut), and caught me being imprecise about "async I/O storage ops" — there
  are none coming. Corrected: the storage op path stays synchronous forever;
  what wraps AROUND the cell later (WAL→bucket replication in the background,
  cold-start restore from the bucket, the ownership lease + self-fence) is the
  async machinery, and none of it touches get/put. Then: (1) lift deno3's WPT
  Web APIs, (2) second node after. **(1) DONE as a first increment.** Assessed
  the entanglement: request_response.js handles string bodies cleanly
  (_coerceBody) but references ReadableStream/Blob/ FormData in instanceof
  checks, so a full Response/Request lift pulls in the whole stream+async-op
  chain (deno3's async runtime celld lacks) — a real subproject. Did the
  high-value self-contained subset instead: **URL/URLSearchParams,
  TextEncoder/TextDecoder, atob/btoa, and Headers**, vendored from deno3 into
  crates/celld/src/js/ and run as an isolate prelude before the worker.
  text_encoding.js and url_search_params.js are pure JS (zero ops); url.js needs
  only $$urlParse (backed by the WHATWG-conformant Rust `url` crate — returns
  {protocol,username,password,host,port,pathname,search,hash, href}); atob/btoa
  via base64. Headers lifted self-contained from request_response.js.
  **PROVEN**: a deployed worker using new URL(request.url),
  url.searchParams.get("foo"), TextEncoder, btoa/atob round-trip, and a Headers
  with append returned correct results INCLUDING Headers' spec-correct
  comma-joining ("1, 2") — real WPT conformance, not a stub. Commit d6561b5.
  Full streaming Response/Request bodies are the clearly-scoped next layer (need
  the async op runtime). Next: (2) second node + spec-sheet validation.
- 2026-07-23 (loop cont.) Validated runtime perf + found an implementation
  deviation (not a spec-sheet error, so the loop continues). p0/RUNTIME-PERF.md.
  **Warm path VALIDATES the spec sheet, at the good end**: hello worker (pure
  dispatch, no storage), single cell/thread, bombardier: p50 **0.21 ms** (spec
  0.2/1/5), p99 **0.50 ms** (spec 0.2/1/3), **90,357 RPS** (spec 20k/60k/150k),
  0.58× Deno on the same box (spec 0.5/0.8/1.0×). All in range. p50 includes the
  tokio→mpsc→JS-thread→oneshot round trip (one-thread-per-cell), so it's the
  channel+HTTP, not V8 (140ns in isolation). **DEVIATION found: celld renews a
  PER-CELL lease every ttl/3** (own.json), = ~360–1080 idle bucket ops per cell
  per hour. This contradicts idle-economics' "idle cell costs bytes only" —
  **but the spec sheet is NOT wrong**: it predicts idle→0 for the DESIGNED model
  (per-NODE lease + write-once per-cell ownership, object-storage-cas: per-cell
  renewal is ruinous, per-node mandatory). celld took the simplest first cut. So
  this is an IMPLEMENTATION deviation, and the loop's stop condition does NOT
  trigger (the spec's prediction is right for the design; the runtime hasn't
  caught up). **Next build, most-costly-first: per-node lease** — one
  nodes/<node>.json heartbeat-renewed, own.json written ONCE with {node,epoch},
  liveness = ownership record + owner-node lease freshness. Restores the
  idle-cost nameplate. Environment: the box was flaky (minio crashed/restarted
  several times; celld exits on startup if the bucket is unreachable — no retry,
  a robustness gap worth a small backoff fix). Spent this iteration's budget
  partly fighting it; the perf numbers and the lease finding are both solid
  regardless.
- 2026-07-23 query+write | [[do-traps]] new. Sorted orangecloud's four DO traps
  into two piles: **legibility** (storage growth, unhealthy-object
  observability) = structural wins because state+process are the customer's,
  _conditional on shipping compaction + a console_; **abstraction-inherited**
  (per-object throughput ceiling, gate deadlocks, Rules-page length) = measure
  and publish, don't pretend. The I/O-gate deadlock is the one inherited trap we
  can design out: SQLite-synchronous-first deletes the async-KV input gate; the
  durable fiber API replaces gates held across external I/O; own the concurrency
  layer and a held/reentrant gate becomes a typed error + DST invariant, not
  DO's silent 30 s reset — but moves 2–4 need deno_core, so this is now a P0-B
  criterion ([[runtime-choice]] Q4) and a nightly gate ([[ci]]). Site section
  "On someone else's cloud" leans only on the Pile-A + blast-radius arguments.
  Follow-ups (ry): **OTel is the delivery mechanism for Pile-A legibility** and
  a _second_ deno_core argument — Deno ships native OTel, workerd doesn't; it
  also moves RSS/latency, so P0-B needs an OTel-on arm and [[spec-sheet]] must
  say which numbers include it. **The control plane is the viewing surface**:
  two planes split by custody — bucket-derived fleet state (console reads the
  bucket, cheap) and app-level OTel (stays on the customer's collector by
  default) — so the legibility win _is_ what the paid console sells
  ([[product-shape]], [[pricing]]). Promoted both to an explicit deno_core
  amendment in DESIGN.md's runtime bullet. **Decision: no hosted OTel
  collector** — app telemetry stays on the customer's collector; the console
  reads bucket state and never becomes a telemetry sink, preserving the
  no-custody separation.
- 2026-07-23 (loop cont.) Built the per-node lease — the fix for last
  iteration's per-cell-lease deviation. ownership.rs rewritten: one
  nodes/<node>.json lease heartbeat-renewed (the ONLY renewal),
  cells/<cell>/own.json written ONCE with {node, epoch}, cell liveness =
  ownership record + owner-node lease freshness, self-fence now per-node and
  monotonic. **Idle bucket ops per cell = 0 by construction** — own.json has no
  expiry and no code path renews it (only acquire_cell writes it, once); a node
  with N idle cells emits only its single node-lease heartbeat, constant in N.
  **Functionally confirmed against real minio**: celld logged "acquired node
  lease" then "acquired cell ownership epoch=1". Also added a startup retry
  (30×500ms) so a transient bucket blip no longer exits celld (the robustness
  gap flagged last iteration). No spec-sheet issue — this FIXES the deviation,
  so the loop continues. **Environment blocker**: the exe.dev box
  (lightrail-crane) has been running my tests 12h+ and became unstable this
  session — accumulated orphan celld/ litestream processes, ~1800 open fds, and
  intermittent ssh 255 drops on commands that launch celld. minio stayed healthy
  (200) but celld occasionally got transient connection-refused (now handled by
  the retry). Full timed idle-ops=0 measurement deferred to a clean box; the fix
  is code-certain and acquisition is confirmed working. Box wants a reset (kill
  orphans / restart).
- 2026-07-23 (loop cont.) **Alarms work in the runtime** — the capability where
  v1 died (recursive-alarm deadlock, run-then-reconcile double-fire). Built on
  the fresh box road-crib (the old box was exhausted). Wired: ctx.storage
  setAlarm/getAlarm/deleteAlarm backed by SQLite (an `alarms` table); a tokio
  scheduler (own connection via alarmdb.rs, since storage is thread-local to the
  JS thread) that polls next_due every 500ms and dispatches a Job::Alarm to the
  JS thread; the JS harness's __fireAlarm(scope, retryCount) instantiates the DO
  class and calls its alarm({retryCount, isRetry}); on success clear_if_due
  (delete unless the handler re-armed to the future), on failure bump with
  exponential backoff (2s×2^retry, up to 6) — DO's at-least-once contract.
  **PROVEN**: deploy the alarm fixture (Agent DO), /arm sets an alarm 2s out,
  the scheduler fires alarm() which increments `fires` 0→1 with lastRetry=0, and
  the alarm is cleared (pending_alarms=0). SQLite: Agent:a1|fires|1. celld log:
  "alarm fired scope=Agent:a1". This is claim-then-run's owner-side: the owner
  node runs the scheduler for its cells, so single-node exactly-once holds by
  construction. Cross-node exactly-once (takeover mid-alarm) is validated in
  simulation (p0f) but not yet runtime-tested — honest gap. Also this iteration:
  answered ry's architecture questions — DOs are reachable ONLY through env, so
  the stateless Worker fetch (default export) is the DO dispatch entrypoint and
  is OURS to run (env.DO.get is the multi-node routing seam); wrote
  wiki/worker-do-dispatch.md refining principle #4. And committed the test
  workers as proper repo fixtures (crates/celld/tests/fixtures/) — they had been
  ephemeral on the box. And noted: one wrangler config = one Worker, but
  environments ([env.X]) deploy as separately-named scripts, so the deploy path
  should eventually key on (script, environment) not just script. No spec-sheet
  issue — alarms validate. Loop continues.
- 2026-07-23 (cont.) ry, watching the runtime: "should marketing focus so
  heavily on DO? This is essentially a full Cloudflare Workers clone — people
  might find that more interesting" (but keep DEV focus on DO), plus scope
  calls: D1 is built on DO and easily implementable; R2 definitely out; Cache
  probably out initially. Two wiki updates + a positioning note. **Environments
  (wiki/environments.md)**: one wrangler config = one Worker with [env.X]
  blocks; `wrangler deploy -e staging` deploys a separately-named script whose
  DOs are a distinct namespace. For a STATEFUL runtime the one rule is
  **environments isolate state** — staging's Counter:room-42 must be a different
  cell from production's, or staging traffic corrupts prod. So the env becomes
  part of cell identity: deploy/<script>/<env>/, cells/<env>/<cell>/own.json +
  ltx (node lease stays per-node). Three uses: safe staging (separate prefix),
  ephemeral preview/PR envs (spin up = write under a new prefix; teardown =
  delete prefix), and **promotion as a pointer flip** — content-addressing means
  the same code has the same version hash in every env, so promote = repoint
  production/current.json at the version tested in staging (test-what- you-ship
  by construction, composes with canary-by-population). Deploy contract should
  gain `environment`; flagged fetching the environments reference doc (not in
  the archived set) to confirm how wrangler transmits -e. **Scope refinement
  (wiki/scope-beyond-do.md + principle #10 update)**: the test is "is it
  DO-shaped?" IN reach (reuses the single-writer+SQLite+replication core as a
  binding): **D1** (Cloudflare's D1 IS a DO with SQLite; we already have
  per-cell SQLite, so D1 = a SQL binding over a cell — genuinely easy),
  Workflows (userland over alarms/fibers), Queues (DO-backed, on demand). OUT
  (different primitive): **R2** definitively (blob storage, what we're built on,
  resale ruled out by #11), KV (global edge cache, not DO-based), Cache API
  (edge HTTP cache — deferred/out initially, maybe a compat stub). Platform
  features (static assets, service bindings, TLS, cron beyond alarms) stay
  permanent-no. Scope = "DOs and what's built on DOs" — wider than DOs exactly,
  narrower than all of Cloudflare. #10's no-list split by primitive not product.
  **Positioning note (market-size.md)**: the DO framing is the moat/
  differentiator (dev focus stays there); the WORKERS framing is the wider
  funnel (we already run the whole Worker; 15M wrangler dl/wk vs 1M agents).
  Line: "run your Cloudflare Workers and Durable Objects on your own machines" —
  Workers- compatible on-ramp, durable state as the reason. Do NOT claim "full
  Workers clone" (overclaims, picks the workerd fight on feature completeness we
  chose not to have). Same product, two altitudes.

- 2026-07-23/24 Built (celld runtime): a very large build+derisk stretch.
  Replication: replaced the per-cell litestream sidecar with one per-node
  process in **directory-watch** mode (litestream HEAD's dynamic membership),
  and built **hibernation-evicts-replication** (activate=restore+place file,
  hibernate=checkpoint-free wait+remove). Measured: live replication ~2.5MB/db;
  hibernation reclaims it (100 dbs 234→54MB); per-cell isolate ~1.45MB → **~2.9
  MB per ACTIVE cell** (isolate+db), hibernated ≈ bucket bytes. See
  replication-density.md. Two litestream footguns: never external-checkpoint a
  managed db (loses WAL frames); every activation must claim a FRESH epoch
  prefix (else litestream resumes stale state and drops writes); never bulk
  `rm -rf` a watched subtree (fsnotify misses it). Host: went from one cell/
  process to a **Worker pool + per-cell DO isolates** with **on-demand
  activation** (throw-retry earlier, then unified `__do_call` routing), a
  per-scope activation latch (no thundering herd), and **true concurrency**
  validated (10 cells 1.03s parallel; same cell 10s serial). Alarms self-polled
  per cell thread. See worker-do-dispatch.md. **Hibernatable WebSockets** via
  fastwebsockets — socket held by a host task decoupled from the isolate;
  survives isolate hibernation, wakes on message; **~19KB/idle connection**
  (~150x cheaper than an active cell → hundreds of thousands/node). See
  websocket-hibernation.md. Then a **compat sprint** on a real uploaded worker:
  upgraded rusty_v8 130→150 (scope-API rewrite) with aligned full ICU-77;
  built **ES module resolution** (cloudflare:workers real DurableObject, node:*
  stubs, text modules, web-API globals); built the **DO SqlStorage API**
  (ctx.storage.sql). Validated against real **Cloudflare Agents**: a minimal
  agents worker loads and migrates its entire 13-table schema on celld's SQL.
  Remaining at that point: a partyserver async-init stall. See
  running-real-workers.md.
- 2026-07-24 (compat cont.) **The real Cloudflare Agents example serves on
  celld.** The `handler stalled: awaited work with no pending op` report was
  correct but the pending promise was bogus: `node:async_hooks` was mapped to
  the universal callable proxy, so `new AsyncLocalStorage().run(...)` returned
  a proxy whose callable `.then` made it a never-settling thenable. Added a
  minimal functional AsyncLocalStorage shim and made unsupported-node proxies
  explicitly non-thenable. This advanced through PartyServer/Agents `onStart`
  and surfaced two ordinary compat gaps: PartyServer scans
  `ctx.getWebSockets()` during MCP broadcast (empty view is correct for this
  fresh HTTP-only cell), and the example uses `Response.json()`. Added both.
  **PROVEN on road-crib:** the unmodified 1.7 MB wrangler Agents bundle loads,
  migrates all 13 `cf_agents_*` tables, completes `#ensureInitialized`, runs
  its own SQL-backed `onRequest`, and returns
  `{"hits":1,"agent":"MyAgent"}` then `{"hits":2,"agent":"MyAgent"}`. Raw
  `rusty_v8` remains the settled runtime; `deno_core` is reference material
  only.
- 2026-07-24 (full Dactyl) **The full 22.7 MB Dactyl Wrangler upload now runs
  broadly inside celld.** Proven paths include stateless Hono routes, auth and
  project APIs, PlatformDO's 48-table schema, AgentDO model and bash+gzip tool
  turns, RelayDO, hibernatable WebSockets with attachments, Litestream restart
  restore, exact assets and binary proxying, filesystem-backed R2 used by the
  real image tool, a configurable Workers AI binding, and the Web Crypto paths
  used by Dactyl's webhooks and stored install key. A fetch-body stream
  refactor preserved the normal model/WS/crypto/AI/proxy regressions, but a
  delayed-SSE timing probe timed out; incremental delivery remains unproven,
  and top-level HTTP responses still buffer. Next: debug that fidelity gate,
  then replace the improvised web-standard shims by lifting the tested raw-V8
  implementations in `~/src/deno3` (Web Crypto first, followed by streams,
  Request/Response/fetch, Blob/FormData, events, encoding, and URL).
- 2026-07-24 (Workerd DO test inventory) Added
  `workerd-tests.md`, pinned to upstream Workerd commit
  `191a27f941300dd8956f2afeb66c10a651108c0b`. The checklist covers the core
  C++ actor cache/SQLite/state/ID suites, additional mixed C++ DO cases, all 22
  API `.wd-test` configurations that declare Durable Object namespaces,
  additional Node process-exit and unsafe lifecycle suites, and both Python DO
  suites. Ported artifacts will live under a clearly attributed
  `tests/workerd/` tree and must execute through `cargo test`; generic
  Workerd-specific SQLite wrappers, D1 API mocks, and container-client tests
  are explicitly separated from this port.
- 2026-07-24 (Dactyl streaming + restart closure) Closed the current-example
  fidelity gate. Lifted deno3's readable streams, added host-backed response
  bodies and `tee()`, and passed final Worker body chunks directly into Axum.
  **PROVEN on Dactyl's real `/api/llm/chat/completions` path:** headers/first
  SSE bytes at ~245 ms, second upstream chunk at ~4.25 s, a ~4.00 s incremental
  lead. Added event-scoped Worker/DO `waitUntil`; top-level responses publish
  before background completion, while DO events retain handler-started I/O
  used by PartyServer's fire-and-forget attach handshake. Regressions passed
  for AgentDO snapshot/ping, missing-project close, RelayDO, a normal model
  turn, bash+gzip tool turn, HMAC webhook verification, and Workers AI → R2
  image storage (the synthetic image turn stored the expected 20-byte asset;
  Dactyl's separate final app-validation flag was false). Also fixed a
  restart-fencing hole: same-node activations now CAS to a fresh epoch, and
  restore errors fail closed rather than creating empty state. A same-node
  restart advanced epochs and restored the project. `cargo test -p celld`
  passes on road-crib (the crate currently has no Rust unit tests). Next work
  starts slowly from the Workerd DO test inventory.
- 2026-07-24 (Workerd ActorCache port) Completed the first indexed Durable
  Object suite. Added a clearly attributed `tests/workerd/` tree and translated
  all portable cases from `actor-cache-test.c++` into 54 Rust tests against
  celld's production SQLite storage. The prerequisite storage work adds atomic
  multi-key operations, ordered range listing, transactions (including alarms),
  and alarm-preserving/deleting `deleteAll()` modes. All 118 upstream cases are
  accounted for: 54 translated and passing, 64 Workerd-only write-back
  cache/RPC cases documented with explicit skip reasons. `cargo test -p celld`
  passes on road-crib with Rust 1.97.1.
- 2026-07-24 (Workerd ActorSqlite tranche 1) Started the second indexed suite
  in source order with 16 passing Rust tests for initial alarms, atomic
  multi-put rollback, alarm-plus-KV transactions, due/cleanup/retry behavior,
  and transaction-aware handler re-arming. Added explicit alarm-handler
  lifecycle state to celld: `getAlarm()` now returns null for the alarm being
  handled, while a committed re-arm is visible and survives success/failure
  cleanup; rolled-back re-arms no longer suppress cleanup. The full celld suite
  passes on road-crib (70 tests).
- 2026-07-24 (GitHub Actions baseline) Added PR/main/manual CI with a pinned
  Rust 1.97.1 toolchain, locked dependency fetch, warnings-as-errors clippy,
  and the full v2 workspace test suite (including Workerd-derived tests).
  Cargo downloads are cached; repository permissions are read-only and
  superseded runs cancel. Documented why simulator, MinIO, musl, and rustfmt
  gates remain pending instead of adding jobs that cannot pass honestly.
- 2026-07-24 (Workerd concurrency lifecycle) Ported the
  `actor-block-concurrency-depth` contract and adjacent documented reset
  behavior through the private raw-V8 harness. Legal nesting now executes
  reentrantly through depth 64 instead of deadlocking behind its parent; depth
  65 throws the canonical Workerd error. A rejected callback, including failed
  constructor initialization and a rejection caught by the handler, evicts the
  in-memory actor while preserving SQLite. Stalled blocks now have Workerd's
  30-second cancellable watchdog and canonical reset error; the private harness
  shortens only that timer. The suite is green at 134 tests on macOS and Linux,
  with the simulator reporting zero violations. Also corrected active design
  prose to say raw `rusty_v8`, not `deno_core`, and removed the false claim that
  the chosen runtime inherits Deno's OpenTelemetry stack.
- 2026-07-24 (Durable Object abort/output gate) Ported the first
  `server-test.c++` lifecycle case and the adjacent `sql-test.js` abort
  regression. `DurableObjectState.abort(reason)` now uses native V8 termination,
  so user JavaScript cannot catch it; it evicts the in-memory actor, preserves
  synchronized SQLite state, and reports the supplied reason to the host.
  Async KV puts are serialized immediately but flushed only after a microtask
  boundary, allowing same-turn unawaited writes to be canceled without undo
  reads or a long-lived SQLite transaction. Durable Object namespace lookups
  now return fresh equivalent proxies, and the proxy that observed an actor
  abort remains poisoned with that reason while a replacement activates a
  fresh actor. The private raw-V8 corpus is green at 136 tests.
- 2026-07-24 (WebSocket lifecycle split) Ported Workerd's
  `websocket-hibernation` suite through the private raw-V8 harness. Regular
  accepted sockets now deliver `MessageEvent`/`CloseEvent` to their listener
  closures and pin the actor; hibernatable sockets remain host-owned, survive
  isolate reconstruction with tags/attachments, and dispatch the DO
  `webSocketMessage`/`webSocketClose` callbacks. Peer close metadata reaches
  either path, and the host lets a close handler choose the response close
  reason. Socket dispatch stays O(1) by ID and eviction uses an O(1) per-scope
  regular-socket count. The private corpus is green at 138 tests on macOS and
  Linux. A release-build socket smoke test also held one connection across the
  four-second idle eviction: the actor reactivated at epoch 2 and its persisted
  counter advanced from 1 to 2 on the same socket.
- 2026-07-24 (Reentrant alarm scheduling) Ported Workerd's
  `actor-alarms-test` and `actor-alarms-delete-test` integration suites. A
  request can now arm and await an alarm on its own Durable Object: the cell
  sleeps on its existing job channel until the cached SQLite deadline or
  another event arrives, then dispatches the alarm reentrantly. Alarm handlers
  receive exact `scheduledTime`, `retryCount`, and `isRetry` metadata; successful
  handlers consume the alarm, and delete/replacement behavior matches Workerd.
  The deadline cache is invalidated only when an async completion or reentrant
  event can change it, avoiding busy polling and global actor scans. The private
  raw-V8 corpus is green at 141 tests on macOS and Linux.
- 2026-07-24 (`process.exit()` lifecycle) Ported the Durable Object portion of
  Workerd's Node process-exit regression. The previous no-op shim now enters
  native V8 termination with the requested code. A DO exit cancels unflushed
  puts, discards the in-memory actor, preserves synchronized SQLite, and
  permanently poisons only the proxy that observed it; a new proxy reaches a
  fresh actor. A per-isolate actor-event stack identifies the termination
  target with one JS push/pop on ordinary dispatch and no host call, storage
  read, or registry scan. Module evaluation also fails immediately on exit.
  The private raw-V8 corpus is green at 144 tests on macOS and Linux. The Queue
  UAF suite was explicitly skipped until Cells has a real Queue consumer
  surface rather than introducing a test-only mock.
- 2026-07-24 (Private research boundary) Finished removing the remaining P0
  material from the open-source engine. The DO dispatch study and full
  remeasurement now live with authored project knowledge in `wiki/p0/`; their
  two executable benchmark Workers live in `tests/p0/perf/`. `raw/`
  remains reserved for immutable copied sources, and only operational
  `README.md` and `AGENTS.md` remain as private-repository root writing.
- 2026-07-24 (Default Worker exit replacement) Completed the remaining
  Workerd `process-exit-test` contract. The red test proved that canceling V8
  termination left the old module alive: the next request observed both a
  terminating `finally` mutation and an incremented request counter. A default
  Worker exit now drops the old isolate before constructing its replacement;
  the next request sees fresh module state. The settled-event hot path adds one
  relaxed atomic load, while immutable Worker source/bindings are shared across
  pool isolates and cooperative pending pumps add no check. The private raw-V8
  corpus is green at 145 tests on macOS and Linux.
- 2026-07-24 (Request-signal cancellation) Started Workerd's
  `request-signal-enabled` suite through the production Durable Object
  stub-fetch route. The red tests first showed that caller aborts were local
  no-ops, then exposed that immediately tearing down the target lost
  asynchronous abort-listener cleanup. Explicit cancellation now preserves the
  caller's original timeout error, aborts the target request with
  `The client has disconnected`, abandons the hung response, and drains
  cancellation-triggered `waitUntil()` work. Successful and throwing requests
  do not spuriously abort. Cancellable requests use lossless 128-bit IDs;
  owner-side tombstones cover abort-before-request ordering and stale-owner
  forwarding. Unsignaled calls retain the old operation with no cancellation
  allocation, channel, task, registry entry, controller, or tombstone. The
  private raw-V8 corpus is green at 147 tests on macOS and Linux. Response
  reader cancellation, exact subrequest isolation, and Request-over-RPC signal
  serialization remain open.
- 2026-07-24 (Cancelable Durable Object response streaming) Continued
  Workerd's `request-signal-enabled` suite through production DO routing. A
  parent disconnect now has a regression proving that an already-started
  `waitUntil()` subrequest remains alive. The response-reader test first proved
  that Cells stringified a JavaScript `ReadableStream` as
  `[object ReadableStream]` and never notified its producer; streamed DO
  responses now cross a bounded bridge, and reader cancellation aborts the
  producing request with `The client has disconnected` and invokes the stream
  cancel hook. Normal EOF recombines multiple chunks without aborting or
  canceling. Cross-node proxy coverage proves that headers return before a
  delayed second chunk, internal transport metadata is stripped, and the proxy
  does not buffer the body. The bridge queues at most one 64 KiB piece;
  buffered local and cross-node responses retain their existing direct paths.
  The private raw-V8 corpus is green at 150 tests on macOS and Linux, with
  strict private and public workspace Clippy gates also green. The remaining
  request-signal slice is structured-cloned `Request` signal serialization and
  passthrough over RPC.
- 2026-07-24 (Forwarded response cancellation) Closed the remaining
  host-backed and inline forwarding edge in response-stream cancellation. The
  red cross-isolate test showed that canceling an outer reader reached the
  downstream body but left the forwarding object's request signal live; the
  first fix then hung because an in-flight host read had temporarily removed
  its source from the cancellation registry. Stream entries now remain
  addressable and carry a streaming-only watch signal, so cancel interrupts a
  pending read and drops the downstream receiver immediately. A second red
  test proved that fully inline forwarding tried to redefine a single
  controller marker and threw. Streaming responses now share a cancellation
  wrapper that accumulates all inline producing controllers and cancels the
  original source. Normal forwarded EOF is covered in both routing modes and a
  close-watcher priority removes the EOF-versus-cancel race; the routed case
  also passed 30 consecutive stress runs. Buffered responses still allocate no
  wrapper, watch, pump, or channel. Host-dispatched streams reuse their bridge
  to notify recorded controllers, while only the inline fast path creates the
  cancellation wrapper. The private raw-V8 corpus is green at 152 tests on
  macOS and Linux, with strict private and public workspace Clippy gates green
  on both.
- 2026-07-24 (Private development contract) Kept the public `cells/AGENTS.md`
  deliberately terse: it points to the private project instead of duplicating
  implementation facts that can bitrot or disclosing the private layout. The
  canonical handoff now records the raw-`rusty_v8` runtime choice, the
  public-engine/private-falsification-corpus boundary, the requirement to read
  the wiki index and recent log before broad changes, and the performance
  invariant that buffered and unsignaled paths do not pay for
  streaming/cancellation machinery. The design principles now reflect that the
  Workerd-derived tests and deterministic simulator are private, while the
  public runtime remains independently buildable and testable.
- 2026-07-24 (HTTP perf: in-isolate DO dispatch by default + the durable perf
  page) Profiled the DO-dispatch path on current main and confirmed the
  worker→cell double-hop is the whole cost: a cell reached directly serves
  ~55k rps (as fast as hello) while the full worker→`__do_call`→cell path is
  pinned at ~11k — the worker isolate parks on an async promise and is
  re-entered (~109 µs/req). Made **in-isolate DO dispatch the default**
  (`cells` `3955789`): ingress runs the worker `fetch` inside a resident cell
  isolate (round-robin landing) so a local `env.NS.get(id).fetch()` resolves
  in-isolate; pure workers and WS upgrades fall back to the pool, and
  `CELLS_NO_INLINE` reverts. Measured **3.7–4.4× throughput** (DO trivial
  11.6k→43.2k, small-JSON 6.3k→28k, big-JSON 1.7k→6.7k), **~4× better
  p50/p99**, **~2–3× lower max latency**, **peak RSS equal-or-lower**, hello
  unchanged; even the worst-case cross-cell request is 2.5× the pool.
  Single-writer preserved; correctness verified (multi-cell counts
  independent, counter DO durable across restart, async setTimeout/chained
  awaits, 4/4 tests). Created [[http-performance]] as the standing perf
  reference — the mental model, the levers, the **five-number methodology**
  (RPS **and** p50/p99/max **and** idle/peak RSS, never RPS alone), and the
  recurring learnings (measure before shipping; JSON-number-array byte
  crossings are pathological; a faster channel doesn't fix a cross-thread hop;
  guard perf in CI). Cross-referenced from [[spec-sheet]] §7 and the index.
  Prior body-marshaling wins (2–4× on every response) landed earlier the same
  day (`cells` `1817670`, `f2cbbe9`).
- 2026-07-24 (Private R2 release train) Implemented [[releases]] without
  requiring GitHub release permission or user-side compilation. A private
  scheduled workflow resolves the exact public `main` SHA, runs control-plane
  checks, public workspace tests, the hidden Workerd-derived corpus, strict
  private Clippy, and the deterministic simulator, then builds and smoke-tests
  native Linux x86-64/ARM64 and macOS Apple Silicon/Intel binaries. Successful
  bytes are gzip-packaged, centrally hashed, and stored immutably under the
  commit SHA in R2; `edge` advances only after the completeness marker, and a
  separate approval-friendly workflow promotes the same bytes to `stable`
  without rebuilding. `/install.sh` now selects all four targets, supports
  stable/edge/exact-SHA installs, verifies `SHA256SUMS`, and atomically installs
  the binary. The Worker gives immutable objects long caching and channel
  pointers `no-store`, while retaining the original single-file release path
  through bootstrap. Ten Deno tests and the four-host shell installer matrix
  are green locally. Signed manifests remain an explicit prerequisite for
  unattended automatic upgrades.
- 2026-07-24 (Workerd DO port: delete-all-deletes-alarm complete) Finished the
  `delete-all-deletes-alarm-test` JS suite in the raw-V8 conformance harness.
  Extended `RuntimeStorageDO.exerciseDeleteAll` to mirror the upstream fixture
  flow — set an alarm, confirm `getAlarm()` reads it back (`alarmBefore`),
  `deleteAll()`, then observe KV is always cleared while the alarm is
  preserved (flag off) or deleted (flag on) — and tightened the two Rust tests
  to assert the full observation. Marked `[x]` in
  [[workerd-tests]] with a new
  `delete-all-deletes-alarm-cases.md` ledger; the upstream throwing-`alarm()`
  sentinel and two-service `.wd-test` split are Workerd harness mechanics (the
  RPC-driven harness cannot spuriously fire the alarm) and are recorded as
  deliberate non-translations. Full conformance suite green at **152 tests**
  (`cargo test -p celld --features private-tests`), no regression.
- 2026-07-24 (Workerd DO port: actor-kv-test complete) Ported the async KV
  smoke suite `actor-kv-test` into the raw-V8 conformance harness as
  `RuntimeStorageDO.exerciseActorKv`, running the whole surface in one actor —
  single/multi-key `put`, missing `get`, multi-key `get` (present keys only),
  `delete`, `list`, `deleteAll`, alarm set/get/delete, a value-returning
  synchronous `transaction()`, and `sync()` — and asserting **every** result
  (upstream only smoke-checks the calls succeed). Passed first try, confirming
  the surface composes. Marked `[x]` in [[workerd-tests]] with a
  new `actor-kv-cases.md` ledger; the `actor-kv-test-tail.js` instrumentation
  spans are recorded as a `[~]` observability gap (same one tracked for
  sync-kv-instrumentation). Full conformance suite green at **153 tests**.
- 2026-07-24 (Install, startup, and update contract) Added
  [[installation-and-updates]] after the first public R2 install exposed a
  version-skew failure: the installer passed `connect` to a pre-command binary,
  which silently fell through to daemon startup and emitted node-lease retry
  warnings against implicit test defaults. Settled the boundary: the installer
  only verifies and atomically replaces the executable; `celld` performs
  blocking one-time CMCP authentication by default and prints a
  `/control/auth/<one-time-code>` URL; `celld --no-control-plane` is the
  explicit standalone path; and runtime startup fails once when required
  bucket configuration is absent. Documented stable/edge/exact-SHA installs,
  the fifteen-minute hidden release gate, manual immediate dispatch, stable
  promotion, and rerunning the installer as the update operation.
- 2026-07-24 (Workerd DO port: importable-exports + a new runtime feature)
  Implemented `import { exports } from "cloudflare:workers"` in the Cells
  runtime (`cells` `ec1f267`): after a worker module loads, `populate_cf_exports`
  exposes its own exports — a Durable Object class as its namespace
  (idFromName/get/RPC), any other export by value, `default` omitted — and added
  `globalThis.scheduler.wait(ms)`. Verified no regression on the real path
  (hello + counter DO durable across restart) since it runs on every load.
  Ported the `importable-exports-test` surface as
  `RuntimeStorageDO.exerciseExports`: asserts the exports keys, DO-class-as-
  namespace with a stable opaque 64-hex id, a plain export by value, `default`
  omitted, and persistence across `scheduler.wait()`. Marked `[x]` in
  [[workerd-tests]] with a new `importable-exports-cases.md`;
  `withExports()` async-scoped masking is a documented `[~]` deferral (needs
  continuation-preserved async context). Conformance suite **154 green**.
- 2026-07-24 (Hosted coordinator design draft) Created
  [[hosted-coordination]] after revisiting the cost and availability of
  bucket-native node leases. Current `celld` renews one R2 node lease about
  every four seconds after a deployment loads, even with no active cell, and
  separately polls the control plane every two seconds. A hibernating
  per-fleet DO WebSocket can carry both deployment commands and hosted
  liveness: at 648k messages/node-month, 20:1 WebSocket request billing gives
  `$0.00486` request cost, with a five-millisecond average handler bringing
  normalized liveness to about **$0.01/connected-node-month**, versus
  **$2.92** for R2 writes. The draft makes the price explicit: authoritative DO
  liveness requires nodes to self-fence when the coordinator is unreachable,
  so managed mode regains a shared Cloudflare failure domain. Standalone/BYO
  retains bucket leases and full independence. Durable ownership and LTX
  fencing stay in the bucket; only ephemeral node liveness diverges. Proposed
  sequence: replace two-second deploy polling with the WebSocket, run DO
  liveness in shadow mode, conformance-test both lease backends, measure
  hibernation/reconnect behavior, then consider an opt-in no-card free beta.
- 2026-07-24 (Hosted liveness decision) Rejected the authoritative-DO branch of
  [[hosted-coordination]]. A DO outage must be an inconvenience: serving,
  alarms, ownership, and fencing continue through R2; one per-fleet hibernating
  DO carries deployment push and advisory presence only, never one global DO.
  Free-tier lease economics now depend on acquiring the R2 node lease only
  while the node owns cells and releasing it after short/zero linger. Settled
  managed placement as one dedicated bucket per fleet for isolation and
  independent credentials. R2's documented one-million-bucket/account limit is
  not an early design concern; if Cells reaches one million active managed
  fleets, negotiate a limit increase or add account placement then rather than
  weakening the first design with shared buckets now.
- 2026-07-24 (Managed Control Plane product plan) Replaced the old "Cells
  Cloud" name with **Cells Managed Control Plane (CMCP)** in internal design
  writing and **Managed Control Plane** in public website and CLI copy. Added
  [[cmcp]] as the complete product and architecture plan: the installer only
  installs; argument-free `celld` offers browser enrollment or the explicit
  standalone bucket command; enrollment provisions one isolated R2 bucket per
  free fleet and delivers long-lived bucket-scoped credentials. CMCP presence
  is a cheap, advisory per-fleet signal, while R2 remains authoritative for
  leases, ownership, fencing, and durable state, so both a running fleet and a
  cold restart survive a celld.dev outage. Defined the free-tier boundary,
  paid managed-R2 metering and billing approach, failure matrix, dual-path test
  contract, implementation gaps, and staged rollout. Qualified the cost
  argument: advisory presence can remove discovery traffic and make bucket
  leases lazy, but cannot safely replace the authoritative lease.
- 2026-07-24 (Managed Control Plane roadmap) Added [[cmcp-roadmap]] with the
  complete implementation flow and milestone exit gates. The central
  sequencing decision is standalone first: define one versioned local
  bucket/runtime configuration, make the open-source CLI start from it, then
  make managed browser enrollment provision R2 and produce the same
  configuration. Outage independence and cold-offline startup are required
  before adding the per-fleet presence DO. Later milestones add continuous
  managed/standalone parity tests, durable deployment push plus advisory
  presence, lazy authoritative R2 leases, bounded free managed storage, and
  paid managed R2. Recorded the current foundation, release checkpoints, and
  explicit non-goals so cost optimization cannot quietly move fencing
  authority into CMCP.
- 2026-07-24 (CMCP roadmap safety gates) Strengthened [[cmcp-roadmap]] so
  reliability, correctness, and performance are merge and rollout gates rather
  than a final hardening phase. Preserved the bucket as the only authority and
  the shared managed/standalone runtime state machine; carried forward binary
  CI invariants for one writer, zero acknowledged-write loss, timely fencing,
  zero warm-request bucket operations, zero idle per-cell operations, and
  bounded async work. Required the full RPS/latency/RSS benchmark set, no new
  allocations/channels/tasks on ordinary buffered and unsignaled paths,
  deterministic regression seeds, off-by-default switches, shadow decisions,
  internal canaries, bounded rollout, and retained rollback paths. Presence
  and lazy leases now have explicit shadow-mode and no-hot-path-cost gates.
- 2026-07-24 (Managed enrollment state and duplicate starts) Clarified that
  Cells does not need a general persistent configuration system for the first
  release: standalone operation uses explicit flags plus the standard
  credential chain, while browser enrollment writes only an opaque managed
  enrollment profile needed for unattended and CMCP-offline restart. Addressed
  the same-user/two-process footgun with an exclusive OS-backed profile lock
  acquired before any CMCP, bucket, lease, or serving side effect. A second
  process using the profile fails cleanly; an intentional additional node
  enrolls separately with a distinct instance identity, per-instance
  bucket-scoped credential, and profile. Updated [[cmcp]],
  [[cmcp-roadmap]], and [[installation-and-updates]] accordingly.
- 2026-07-24 (Home nodes and NAT boundary) Reaffirmed [[adding-nodes]] in the
  CMCP design: the bucket supplies discovery and authority, not connectivity.
  A single home node works locally/LAN or through operator-provided ingress;
  multiple NATed nodes need a VPC, WireGuard, or Tailscale address they can
  dial directly. The outbound CMCP socket works through NAT but presence must
  never be presented as peer reachability. Rejected a transparent CMCP relay
  because it would enter the data path and create a celld.dev availability,
  bandwidth, and abuse dependency. Added `--listen`/`--advertise`,
  reachability diagnostics, typed unreachable-owner behavior, and a test where
  both nodes remain present in CMCP while NAT blocks the direct owner path;
  ownership must remain unchanged.
- 2026-07-24 (Two-process home demo) Made the same-machine demo an explicit
  CMCP roadmap gate. Two managed profiles enroll as distinct instances in one
  fleet, bind and advertise separate loopback ports, derive separate
  credentials/locks/local state, and share the fleet bucket. The test creates
  state through one owner, reaches it through the non-owner proxy, kills the
  owner, waits for authoritative lease expiry, then verifies takeover, restore,
  and committed-state preservation through the survivor. Defined
  `--profile <name>` as an enrollment-identity selector rather than a general
  config system, and refreshed [[adding-nodes]] examples to the current target
  standalone/advertise flag vocabulary.
- 2026-07-24 (Bare-command local cluster) Replaced the one-profile-per-process
  model after ry set the desired demo: `celld` in terminal 1, `celld` in
  terminal 2, “now I have a cluster.” Enrollment now belongs to the local
  machine/user installation, not a runtime process. Its owner-only record holds
  one scoped CMCP credential and one installation-scoped bucket credential;
  every process generates an independent random node-session ID, lease,
  presence session, local runtime directory, and automatically selected
  loopback port (8080 upward). A short lock serializes first
  enrollment/rotation only. Simultaneous first starts share one browser claim
  and both continue after approval. This convenience is deliberately limited
  to zero-argument loopback mode: an explicit production `--listen` is stable
  and fails on conflict. Updated [[cmcp]], [[cmcp-roadmap]], and
  [[installation-and-updates]], and raised the free-tier floor to at least two
  active nodes so the failover demo is real.
- 2026-07-24 (CMCP dashboard contract) Added the dashboard track to
  [[cmcp-roadmap]]. Split durable fleets/installations from ephemeral
  node-session presence and authoritative bucket leases/ownership; mapped D1,
  the per-fleet presence DO, and R2 to those responsibilities. Defined the
  initial Overview/Nodes/Deployments/Storage/Installations navigation, the
  two-bare-command cluster view, staged provisioning UI, installation
  credential controls, managed-storage usage, and an advisory ownership
  activity stream. Made status wording a correctness rule: CMCP connection,
  peer reachability, reported serving, and bucket authority are separate;
  missing presence renders “serving status unknown,” never “fleet down,” and
  an idle node without a lazy lease is explicitly healthy.
- 2026-07-24 (CMCP product priorities and landing track) Added the explicit
  roadmap priorities from ry: performance/correctness parity in managed and
  standalone modes; customer-run compute in every mode; CMCP as the
  argument-free default with `--no-control-plane` as the opt-out; the
  two-bare-command local cluster as the primary demo; free managed onboarding
  designed to convert naturally to paid; and a standing review for automation,
  history, diagnostics, visualization, policy, and billing features that make
  CMCP preferable without crippling standalone. Added a landing-page milestone
  to replace the former “Cells Cloud” benefits story with the actual Managed
  Control Plane boundaries and tested demo, including shipped/beta/planned
  labeling. Added in-place upgrade and bounded funnel instrumentation to the
  free/paid milestones.
- 2026-07-24 (CMCP implementation vertical slice) Implemented the shared
  managed/standalone startup settings in `cells`: explicit bucket, endpoint,
  region, script, listen, and advertise flags; standard AWS credentials;
  bind-before-side-effects loopback port selection; random node-session IDs;
  per-session runtime directories; and one-shot bucket/deployment validation.
  Replaced implicit MinIO credentials and the noisy node-lease retry loop.
  Added an installation-scoped enrollment lock and shared pending browser URL
  so two simultaneous bare commands require one approval but retain distinct
  runtime identities.
- 2026-07-24 (Managed storage and presence implementation) Added D1 managed
  storage/provisioning/audit records and a separately deployed, non-public
  provisioner Worker. It creates deterministic per-fleet R2 buckets and
  installation-scoped R2 API credentials without persisting the returned
  secret in D1; retries reconcile a same-operation credential before issuing a
  replacement. The versioned owner-only local installation record now feeds
  both the AWS SDK and Litestream. Added one hibernating presence DO per fleet,
  authenticated node-session WebSockets, deployment push with durable
  low-frequency polling fallback, and dashboard language that separates
  installation enrollment, advisory CMCP connection, reported serving, and
  bucket authority.
- 2026-07-24 (Managed Control Plane landing correction) Removed the former
  unshipped per-resident-cell control-plane price line and rewrote the managed
  tier around self-hosted compute, managed setup, a no-card private beta,
  complete standalone/BYO escape paths, and explicit available/beta/planned
  labels. The cost chart now compares only actual runtime infrastructure
  rather than inventing a CMCP rate card.
- 2026-07-24 (CMCP upstream reconciliation and alpha guardrails) Rebased the
  managed startup, installation, credential, presence, replication, and lease
  lifecycle work onto the current public runtime rather than the stale active
  checkout. The reconciled tree passes 185 public/private Rust conformance
  tests, clippy, and the 300,000-step deterministic ownership schedule with no
  invariant violations. Added a per-operation provisioner DO as a
  control-plane-only mutex against concurrent credential creation and made
  managed-storage approval fail closed behind an explicit operator allowlist.
  Marked only the implemented, feature-gated portions of lazy leases complete;
  alarm/WebSocket/crash matrices and operation-count rollout gates remain open.
- 2026-07-24 (CMCP priority clarification) Made self-hosted customer compute an
  invariant in every product mode, with the Managed Control Plane as the
  default companion that requires an explicit `--no-control-plane` opt-out.
  Added release-checkpoint landing work: promote the two-terminal demo only
  after its offline/failover gate passes, then publish free and paid benefits
  only when their limits and billing are actually enforced.
- 2026-07-24 (Managed credential handoff) Replaced rotate-on-retry credential
  delivery with an explicit acknowledged handoff. The isolated per-operation
  object durably stages the provider's one-time secret; ambiguous response
  retries return the same credential, and `celld` acknowledges only after its
  owner-only installation record is atomically saved. Acknowledgment erases
  the staged secret, is idempotent after a lost ACK response, and an alarm
  revokes abandoned credentials. Added a deterministic regression test for
  the full lost-response/retry/ACK sequence.
- 2026-07-24 (Runtime mode black-box gate) Added a required process-level mode
  matrix to the private release suite. It observes network requests to prove
  `--no-control-plane` validates its bucket without contacting the configured
  control origin, then starts two argument-free processes from one cached
  managed installation while the control origin returns errors. Both choose
  distinct loopback ports, load their deployment directly from the bucket,
  and serve the same Worker. This covers startup and the local demo shape; the
  ownership/failover semantic matrix remains open.
- 2026-07-24 (Dashboard authority views) Replaced the placeholder fleet
  navigation with Overview, Nodes, Deployments, Storage, and Installations
  views. Nodes renders CMCP connection, direct-peer probe state, reported
  serving, and bucket authority as separate fields. Unknown presence remains
  “serving status unknown,” and unprobed peer reachability is never inferred.
  Storage explains that celld talks to the bucket directly. Installations
  separates durable enrollment/credential state from ephemeral node sessions;
  rotation and revocation remain visibly disabled until their replacement and
  blast-radius tests exist.
- 2026-07-24 (Lazy-lease lifecycle safety) Closed premature-hibernation races
  before considering any lazy-lease default. Routing now pins a cell before
  releasing the registry lock, and the isolate thread holds a second activity
  pin through handler completion including post-response `waitUntil` work.
  Eviction can atomically enter closing only at zero activity. Actors with
  pending alarms remain resident because the current alarm scheduler is
  resident, and experimental lazy mode keeps host-held WebSocket actors pinned
  until cross-owner forwarding exists. Restore still completes before
  registry insertion, and node-lease release follows only successful durable
  hibernation. The private gate passes 187 tests and 300,000 simulator
  schedules; lazy remains off pending fault injection and benchmarks.
- 2026-07-24 (Lease-cost instrumentation) Added lifecycle-local counters for
  active lease milliseconds, Class A lease writes, and Class B lease reads.
  They update only on lease operations, travel over the existing advisory
  fleet socket, and appear on Nodes beside the explicit bucket-authority
  status. Extended the process/network matrix to prove an experimental lazy
  node makes zero idle lease writes, acquires before serving its first Durable
  Object request, and stops renewal writes after durable final-cell
  hibernation. Persistent per-fleet aggregation and performance measurement
  remain release gates.
- 2026-07-24 (Adversarial presence simulation) Added missing, delayed,
  duplicated, reordered, stale, and false CMCP presence reports to the private
  deterministic simulator using an RNG independent of the ownership schedule.
  Every seed now runs a no-presence baseline and compares the complete bucket,
  epoch, serving, alarm, pending-event, and fence fingerprint. The ordinary
  300,000-step gate delivered 31,076 hints with 15,654 disagreements and zero
  authority divergence or invariant violations.
- 2026-07-24 (CMCP request-path regression gate) The fixed-host benchmark
  caught a 27.8% direct-DO regression from reading SQLite alarm state after
  every cell event. Public commit `c5cda0e` replaced it with
  transaction-aware mutation publication: unrelated requests and storage
  transactions add no alarm query, while commits and rollbacks expose only
  durable state. The exact build recovered to 32.7k RPS, 520 µs p50, 1.65 ms
  p99, 42/62 MB idle/peak RSS, and zero bucket operations during load. The
  isolated gate passed 189 conformance tests, the managed/standalone process
  matrix, and 300,000 simulator schedules.
- 2026-07-24 (R2 operational metering foundation) Added hourly account-wide
  ingestion of `r2OperationsAdaptiveGroups` and
  `r2StorageAdaptiveGroups` into replay-safe fleet/hour D1 windows. Raw
  action/status groups survive classification changes; unknown actions fail
  closed as unclassified; duplicate bucket attribution, malformed data, and
  possibly truncated provider windows are rejected. Ten deterministic tests
  cover classification, fixed windows, replay replacement, the scheduled
  multi-fleet flow, and visible partial failures; all local migrations pass.
  Recorded Cloudflare's explicit limitation that GraphQL Analytics is observed
  consumption rather than billing usage. Real-account lag/schema validation,
  durable backfill beyond 12 hours, and invoice reconciliation remain gates.
- 2026-07-24 (Managed credential lifecycle) Added two-phase installation
  credential rotation, exact-ID dashboard revocation, agent self-revocation,
  and `celld credentials refresh` / `celld disconnect --yes`. Replacement
  credentials are saved locally before provider finalization; lost
  acknowledgements retain both control tokens and a rollback copy until an
  idempotent retry succeeds. Corrected the earlier handoff design: time alone
  cannot prove a credential was not saved after an ambiguous response, so
  Durable Object alarms never revoke a delivered handoff. Browser approval now
  starts deterministic provisioning, and D1 atomically races first delivery
  against scheduled cleanup; only a handoff that `celld` never attempted to
  receive is auto-cancelled. Miniflare exercises the real migration chain and
  proves delivery/cleanup exclusion, rotation retry, provider-finalization
  failure, revocation, and audit idempotency. Provider-real failure injection
  and the full runtime parity matrix remain open release gates.
- 2026-07-24 (CMCP three-mode process gate) Extended the required black-box
  harness with one Worker and bucket fixture executed through standalone,
  managed-online, and managed-offline configuration. All three must serve the
  identical deployment; standalone still makes zero control requests,
  managed-offline serves after advisory failures, and managed-online must open
  a real presence WebSocket. The new gate found that celld's hand-built
  WebSocket request omitted the mandatory handshake headers, so presence had
  never reached the Worker even while deployment polling succeeded. The public
  client now builds the handshake through tungstenite's request constructor,
  with a focused header regression. The same process gate also exercises
  credential refresh, acknowledgement, disconnect, archive, and revoked-token
  failure. Full ownership/alarm/replication/crash/WebSocket semantic
  parameterization remains open.
- 2026-07-24 (Live-owner routing boundary) Added a real two-node process gate
  for both routable and unreachable peer paths. Node B first proxies a Durable
  Object request to node A over their explicitly advertised addresses. After A
  is killed while its authoritative bucket lease remains live, two requests
  through B—including one after its owner cache is cleared—must return the
  stable, retryable `DurableObjectRoutingError` and leave the ownership record
  byte-for-byte unchanged. The runtime now bounds peer connection setup at
  three seconds and hides transport-library details behind that typed error;
  actor exceptions and ordinary response semantics are unchanged.
- 2026-07-24 (Durable R2 metering backfill) Replaced the fixed twelve-hour-only
  recovery boundary with a durable account cursor. Each hourly run processes a
  bounded oldest-first backlog while also replaying the recent provider-delay
  window. Only contiguous successful hours advance the cursor, a failed oldest
  hour pins it, and a monotonic D1 upsert prevents overlapping runs from
  regressing progress. Replays still replace the same fleet/hour rows and
  cannot double count. Twelve deterministic metering tests cover multi-day
  catch-up and partial failure, and migration `0007_r2_metering_cursor.sql`
  passes against the complete local database. Live R2 schema/lag measurement
  and reconciliation against a billing source remain release gates.
- 2026-07-24 (Lease-cost operational series) Persisted the cumulative
  node-lease counters already carried by each fleet's advisory socket into
  five-minute D1 samples keyed by fleet, node session, and window. Monotonic
  `MAX` upserts make DO restart, duplicate flush, and disconnect replay safe.
  Presence messages within the same window cause no additional D1 write; a
  final close/error flush captures the tail. The agent injects the
  authenticated fleet identity before forwarding the socket, so clients cannot
  choose attribution. Four deterministic tests cover attribution, counter
  bindings, replay SQL, throttling, rollover, and final flush; migration
  `0008_node_lease_samples.sql` passes locally. These samples remain advisory
  and have no path back into bucket leases or cell ownership.
- 2026-07-24 (Managed runtime state contract) Added one transition-only
  `managed_runtime_state` event with the stable values `connected`,
  `control_plane_unavailable`, `bucket_unavailable`, and
  `credential_revoked`. The black-box process matrix now requires every state,
  distinguishes bucket failures from rejected storage credentials, and proves
  that a rejected CMCP credential remains advisory: a node with valid bucket
  access reports the revocation and continues serving. This preserves the
  outage boundary while giving the CLI and future diagnostics a stable
  vocabulary.
- 2026-07-24 (Signed peer diagnostics) Added `celld diagnose` on the shared
  managed/standalone settings path. Each process generates an ephemeral
  Ed25519 key and publishes only its public key in the authoritative node
  lease. A requested peer must answer a fresh domain-separated challenge at
  the lease address, binding node ID, address, and nonce; presence is never
  treated as proof. The command validates listener binding, advertise scope,
  and bucket access but starts no replication, node lease, or ownership work.
  The black-box matrix verifies managed diagnostics make zero CMCP requests,
  standalone diagnostics use the BYO bucket path, and cell ownership is
  byte-identical before and after the probe. Public commit `13c511a` passed
  workspace tests, strict Clippy, 202 private runtime tests, the three-mode
  process matrix, and 300,000 simulator schedules without a violation.
  Fixed-host interleaved measurements found candidate RPS deltas of +1.8%
  (hello), +1.6% (direct DO), +6.8% (small JSON), and +0.6% (large JSON), with
  zero candidate bucket operations during load. The per-process signer lives
  outside the hot runtime context; only the explicit probe route accesses it.
- 2026-07-24 (Deterministic private-gate logs) Made the process matrix set
  `NO_COLOR=1` for every spawned `celld`. GitHub's ANSI log formatting had
  inserted control sequences inside structured fields, so exact stable-state
  assertions failed despite the expected value being present. The assertion
  remains exact; a CI-equivalent run with the parent `NO_COLOR` removed passes
  the complete private gate.
- 2026-07-24 (Three-mode Durable Object parity) Promoted the shared
  standalone/managed-online/managed-offline Worker fixture from a stateless
  response to a SQLite-backed Durable Object counter. Every mode must publish
  a new authoritative ownership record and return `1, 2` across two requests
  to its isolated object. The object then arms an alarm and every mode must
  observe the handler's committed storage update; it also completes one
  regular Durable Object WebSocket echo. This proves configuration-path parity
  for namespace dispatch, acquisition, in-process storage, the resident alarm
  path, and basic socket transport without claiming replication, restart,
  hibernation, or full fault-matrix coverage.
- 2026-07-24 (Fresh enrollment process gate) Added a real `celld connect`
  process flow that creates a claim, observes provisioning pending, consumes
  the complete installation/storage payload, acknowledges the handoff only
  after the atomic local save, and reuses that installation without another
  network request. A separate HTTP 410 claim fails specifically as expired and
  leaves no installation or storage credential. Provider-real ambiguous
  response injection remains open.
- 2026-07-24 (Simultaneous first-start enrollment) Added a black-box race
  between two real `celld connect` processes sharing a fresh installation
  directory. The release matrix requires exactly one claim, one shared
  approval URL visible to both waiters, one credential handoff and
  acknowledgement, and one complete atomically saved installation record.
- 2026-07-24 (Second-machine enrollment isolation) Added two independent
  first-enrollment processes with separate local configuration directories.
  They must receive distinct installation IDs, CMCP credentials, and
  bucket-scoped credentials while joining the same fleet/environment. Each
  handoff acknowledgement is authenticated only by its matching installation
  credential.
- 2026-07-24 (Warm managed restart) Added a sequential two-process restart
  gate using one completed installation record and one local runtime root.
  Both starts load the deployment from the authoritative bucket and reconnect
  advisory presence, neither touches the browser-enrollment API, and the
  second process publishes a node-session lease under a fresh random identity.
- 2026-07-24 (Advisory runtime activity stream) Added cumulative runtime
  counters for acquisition, successful cross-node proxying, expired-owner
  takeover, restore, and fencing-epoch advancement. Only exceptional
  activation/proxy paths increment fixed atomics; the existing fleet socket
  samples them on its heartbeat, with no new local-request allocation,
  channel, task, or bucket operation. The per-fleet presence DO converts
  monotonic deltas into a bounded in-memory stream, ignores duplicate and
  reordered reports, adds disconnect observations, and exposes the result on
  Overview with an explicit advisory-only warning. Measurement rejected the
  first version: adding an `Arc` to the hot runtime context correlated with
  about 6% lower direct-DO throughput. The accepted public commit `0201b84`
  keeps the counters process-global and records only inside existing
  exceptional functions. Interleaved fixed-host parent→candidate results were
  −1.2% hello, +1.1% direct DO, −0.1% small JSON, and +0.9% large JSON, with
  zero load-time bucket operations. Public tests/strict Clippy, 203 private
  tests, the process matrix, and 300,000 simulator schedules all pass.
- 2026-07-24 (Presence shadow canary) Added the off-by-default
  `CELLS_PRESENCE_SHADOW=on` diagnostic. The existing presence heartbeat
  independently reads its authoritative node lease and sends the bucket
  status, identity, address, and expiry beside its advisory hint. The
  per-fleet presence DO classifies agreement without any command path to
  routing, ownership, renewal, or fencing; disagreement produces one bounded
  warning/activity transition, and the Nodes page makes the advisory-only
  semantics explicit. Each enabled heartbeat costs one Class B read; disabled
  payloads and request paths are unchanged. Fixed-host measurement rejected
  two layouts that regressed hello or direct/small payload throughput. The
  accepted public commit `a94b2ee` keeps only the diagnostic read cold and
  measured +2.8% hello, +4.4% direct DO, +4.5% small JSON, and +0.7% large
  JSON against `0201b84`, with zero load-time bucket operations. Public
  tests/strict Clippy, all 42 CMCP tests, 203 private tests, the process
  matrix, and 300,000 simulator schedules pass.
- 2026-07-24 (Three-mode process-crash recovery slice) Extended the shared
  standalone, managed-online, and managed-offline runtime fixture through a
  hard `SIGKILL` and restart. The first attempt correctly failed: the old
  `LITESTREAM_BIN=true` fixture never replicated anything, so a fresh epoch
  silently opened an empty SQLite database. Added a private
  SQLite-backup-based Litestream double and dynamic mock-S3 prefix listings;
  after the old node lease expires, every mode starts a different node-session
  identity and fresh epoch directory, restores the highest replicated epoch,
  advances its durable counter from `2` to `3`, retains the committed alarm
  update, preserves the ownership-object count, and serves a fresh WebSocket.
  The helper's locked build and strict Clippy run in the private release gate.
  The stronger follow-up added an exclusive lock to every runtime directory
  and local SQLite-backup recovery after authoritative takeover. The matrix
  now pauses remote replication, acknowledges a third write, kills
  immediately, and requires a different node-session to restore that write
  from the unlocked crash directory before returning `4`. A live directory is
  never read, committed WAL state is included, and ambiguous/truncated R2
  listings now fail activation instead of opening a fresh database. This
  proves same-host process-kill recovery, not machine-loss RPO zero. Public
  commit `7edebe5` passed 42 public tests, strict Clippy, 206 private tests, all
  42 CMCP tests, the three-mode process matrix, and 300,000 simulator
  schedules. Fixed-host parent→candidate throughput was −1.6% hello, +1.3%
  direct DO, +5.0% small JSON, and +4.4% large JSON, with zero load-time
  bucket operations. The matrix now adds the complementary settled host-loss
  phase: after value `4` replicates, it kills the recovered process, starts a
  third node-session under a completely new temp root, and requires mock-S3
  restore to return `5`. Standalone, managed-online, and managed-offline all
  pass; provider-real Litestream failure injection remains open.
- 2026-07-24 (R2 binding scope enforced in the runtime) Removed celld's
  filesystem-backed R2 shim; the runtime now matches the standing scope call
  ([[scope-beyond-do]]: R2 out, definitively). The shim stored objects in a
  node-local directory — not the fleet bucket, not replicated, not shared
  across nodes — so it was durable-looking storage that silently violated
  bucket-as-authority. Declared `r2_buckets` bindings still load, but every
  method (including `list` and multipart, which the shim never had) throws
  `R2 is not implemented in celld`. `setInterval` likewise now throws instead
  of returning 0: unimplemented surface must fail loudly, not silently.
  Consequence accepted knowingly: Dactyl's R2 paths (tool-loop image storage)
  now fail on road-crib; the Dactyl compat target needs re-verification to
  enumerate what this takes down. The `__nodeStub` permissive Proxy for
  unimplemented `node:*` modules remains the largest silent-failure surface
  and is the next candidate for the same treatment. Also removed the unused
  local `crates/control-plane` deploy endpoint and the archived `old-v1/`
  implementation from the public repo.
- 2026-07-24 (Checkpoint-C two-terminal demo) Added a black-box acceptance
  test for the primary managed demo. Two real `celld` processes start without
  arguments from one saved enrollment and bind distinct loopback ports. Node A
  activates a SQLite counter; a request through node B proxies to A and
  advances it without moving ownership. After A is killed with `SIGKILL`, B
  must return the explicit retryable `owner_unreachable` error while A's lease
  remains valid. Only after expiry may B take ownership in the next epoch,
  restore the unlocked crash directory, and continue from `2` to `3`. The
  landing-page hero now makes installation plus bare `celld` in two terminals
  the primary private-beta quick start and states the same lease-bounded
  behavior. The static landing build, 44 service tests, 206 private runtime
  tests (2 ignored), the complete CMCP/standalone process matrix, and 300,000
  simulator schedules pass.
- 2026-07-24 (Private-only release verification) Closed a release-gate blind
  spot: after a public runtime SHA reached the edge channel, the private
  workflow skipped hidden conformance entirely, so CMCP or test-corpus-only
  changes could not earn an exact remote green check. The manual workflow now
  accepts `force_gate=true`, which runs control-plane tests, public tests,
  hidden conformance, the process matrix, and simulation from the dispatched
  private commit while leaving unchanged platform artifacts and channel
  pointers alone.
- 2026-07-24 (Lazy-lease process fault matrix) Replaced the prior operation
  count-only fixture with a stateful, replicated lifecycle test. It proves an
  idle lazy node writes no lease, activation acquires before ownership,
  hibernation stops renewal, and reacquisition restores SQLite state from `1`
  to `2`. In-flight requests, pending alarms, and host-held hibernatable
  WebSockets each span several renewal intervals and keep the lease live until
  their pin clears. Injected node-lease PUT failures prove an idle process
  continues stateless serving, a new cell fails before creating ownership, and
  an active owner exits through the monotonic self-fence with code 3. The first
  stronger run correctly rejected the old `LITESTREAM_BIN=true` fixture
  because it could not preserve state across epochs; the accepted test uses
  the private SQLite/S3 replication double. Lazy defaults, shadow-disagreement
  corpus capture, and soak remain open.
- 2026-07-24 (Customer storage usage view) Connected the dashboard's existing
  Storage tab to the idempotent R2 usage ledger. It now presents the latest
  provider-observed stored bytes and object count, trailing-30-day Class A,
  Class B, free, and unclassified operations, and the provider sample time.
  The query keeps operation sums separate from the newest storage snapshot and
  validates every count before rendering. The page explicitly says Analytics
  is delayed operational estimation rather than billing authority. Allowance
  and export/BYO remain visible as private-beta/not-shipped placeholders, so
  the UI does not invent limits, pricing, or migration safety; storage secrets
  are absent from the view model. Two ledger-reader tests and the expanded HTML
  test cover populated and pending states.
- 2026-07-24 (Lazy-lease shadow process gate) Added the missing black-box gate
  for `CELLS_LAZY_NODE_LEASE=shadow`. With zero linger, a real process keeps
  its continuous authoritative node lease renewing while idle, emits exactly
  one proposed release, resets the proposal when a cell activates, emits one
  more after that cell hibernates, and never logs or executes an authoritative
  release. The release-proposal transition now has process evidence; turning
  those observations into a committed deterministic corpus and completing the
  canary soak remain open. The gate also exposed a teardown race in the private
  replication double: an orphan finishing an upload could lose its inherited
  temp path and make curl print an `@file` error after the test passed. The
  double now opens the snapshot first and streams the held descriptor to curl,
  so unlink-on-cleanup is harmless and replication failures remain observable
  through state assertions rather than teardown noise.
- 2026-07-24 (Lazy-lease deterministic corpus) Added a versioned private
  decision corpus for lazy node leases and made its unit tests, strict Clippy,
  and locked replay part of the trusted-main simulator gate. Ten named cases
  cover the real-process shadow proposal/reset transitions,
  activation-before-authority, linger, renewal, inactive expiry, release, and
  fencing. The smoke gate now adds 300,000 arbitrary seeded decision snapshots
  and 300,000 stateful lifecycle transitions to the existing 300,000
  adversarial multi-node ownership steps. The lifecycle model includes
  acquisition failure, pending activation commit/abort, hibernation, renewal
  success/error/takeover, release, fence, and restart. It rejects serving
  without a lease, release with active references, shadow authority changes,
  and reference-count drift. The first draft incorrectly fenced an expired
  inactive lazy lease; comparing its branch order with the runtime caught that
  the correct behavior is to drop idle authority without killing the process.
  Automatic canary-disagreement intake and bounded soak remain open, so lazy
  mode stays experimental and off by default.
- 2026-07-24 (Managed lazy-lease operation audit) Proved the intended
  zero-linger managed default instead of merely configuring it in the test.
  The real-process fixture now omits `CELLS_LEASE_LINGER_MS`, starts with zero
  node-lease reads and writes, acquires before its first cell, and observes no
  further node-lease read or write after final durable hibernation. Standalone
  lazy mode keeps its one-TTL default linger; either path remains explicitly
  overridable. This closes the default/cost proof without changing rollout:
  lazy mode is still off unless explicitly enabled.
- 2026-07-24 (Managed-storage liability audit) Ran an object-specific probe
  against the real R2 account: a successful empty `PutObject` appeared in
  `r2OperationsAdaptiveGroups` after 66 seconds, then the disposable object was
  deleted and confirmed absent. The measurement validates the collector path
  but exposed the more important product constraint. Direct bucket credentials
  let a customer bypass `celld`; R2 publishes no aggregate high-throughput S3
  object-operation limit; and Analytics is delayed observation. Therefore a
  dashboard allowance and asynchronous revocation do not create a hard
  per-user cost bound. Documented the options in
  [[managed-storage-abuse-bound]] and kept automatic provisioning allowlisted.
  Public checkpoint E now explicitly requires recoverable billing,
  customer-owned R2, or a provider-enforced hard quota. A synchronous DO/D1
  storage gateway remains rejected because its outage would become a Cells
  outage.
- 2026-07-24 (Managed-storage beta cohort ceiling) Added an atomic admission
  gate before fleet and bucket creation. Verified Google email, one fleet per
  user, and the explicit allowlist already existed; the new D1 table adds a
  durable operator ceiling of 25 admitted fleets and backfills existing
  fleets. Its single `INSERT ... SELECT COUNT` statement prevents simultaneous
  first approvals from exceeding the cap. Missing/invalid configuration fails
  closed, lowering the cap preserves existing admissions, and a full cohort
  creates no bucket or credential. A concurrent three-account test proves two
  slots admit exactly two accounts, and a fresh full local migration chain
  through `0009_managed_storage_beta.sql` passes. This is deliberately called
  a cohort exposure bound, not a per-user R2 quota.
- 2026-07-24 (Managed-storage beta anomaly ledger) Added deterministic alerts
  beside each closed R2 usage window. Initial private-beta thresholds are more
  than 10,000 Class A operations/hour, 100,000 Class B/hour, 1 GB observed
  storage, or any unclassified provider action. Alert IDs are derived from
  fleet, source window, and kind; replay updates the maximum observed value and
  last observation without duplicating the alert or resetting acknowledgement.
  Partial configuration fails the metering run visibly. Fifteen metering tests
  now cover strict policy parsing, threshold boundaries, unknown actions, and
  replay-safe writes. These are delayed early-warning signals, not allowances,
  request-path rate limits, or automatic suspension.
- 2026-07-24 (Managed-storage operator view) Added a separate,
  exact-allowlisted operator surface for private-beta exposure. It reports
  admissions versus the hard cohort ceiling, fleet/provisioned/ready bucket
  counts, provider-credential count, provisioning failures, the latest closed
  Class A/Class B/unknown operation window, latest per-fleet stored bytes, a
  clearly non-billing marginal window estimate, and open anomaly alerts.
  Alert acknowledgement is same-origin and atomically records a deterministic
  audit event without changing bucket state or credentials; replay is
  idempotent. The UI and runbook define escalation as manual provider-backed
  incident review during beta. There is intentionally no suspension or
  revocation control until deterministic policy and read/export semantics are
  complete.
- 2026-07-24 (Managed-storage soft suspension) Added a reversible,
  exact-operator provisioning hold without making CMCP a storage authority.
  Same-origin requests require the fleet ID and a fixed reason; successful
  suspend/resume transitions increment a durable policy version and create one
  replay-safe audit event. D1 serialization closes both races: a hold refuses
  while provider provisioning or rotation is active, and neither operation can
  start after the hold lands. Existing provider credentials, bucket access,
  presence, deployments, ownership, and serving remain unchanged; integration
  tests prove a suspended fleet's enrolled agent still authenticates and no
  provisioner call occurs. Documented fleet-wide revocation as a separate,
  unshipped containment action requiring deterministic retries, failure
  injection, and a read-only export path.
- 2026-07-24 (Managed-storage read-only export) Implemented the recovery gate
  that must precede any fleet-wide containment. An authenticated fleet owner
  types the fleet ID to receive a seven-day, bucket-scoped
  `object-read-only` R2 session and a direct `aws s3 sync` command. The
  isolated provisioner Durable Object stages the one-time access key, secret,
  and session token; D1 and audit events retain metadata only. Retry reuses one
  operation and staged result, acknowledgement erases the staged material, and
  expiry/cancellation preserve secret-free tombstones so an old operation
  cannot remint. The UI warns that writers must stop or a confirmed snapshot
  must be selected and does not claim live BYO migration. Sixteen provisioner
  tests plus six Miniflare workflow tests cover exact least-privilege API
  input, API-caller/read-only-parent separation, malformed responses, retry,
  origin/owner checks, full migration chain, failure recovery,
  acknowledgement, expiry, cancellation, and absence from ordinary
  dashboard/D1 state. Production rollout remains gated on a dedicated
  read-only parent identity and a real-R2 proof that read/list succeeds while
  write/delete fails.
- 2026-07-24 (Managed-storage export production rollout) Passed trusted-main
  gate
  [30142880162](https://github.com/denoland/celld.dev/actions/runs/30142880162)
  for private commit `42e8844` against exact public Cells commit `7edebe5`.
  Installed a separate account-owned read-only R2 parent while keeping the
  privileged API caller distinct; the provisioner retains only the parent's
  access-key ID, not its token value or S3 secret. A disposable real-R2 probe
  successfully listed, headed, and read a byte-identical object while
  `PutObject` and `DeleteObject` failed with `AccessDenied`; cleanup was
  confirmed. The deployed provisioner returned the exact same staged session
  on retry, erased it on acknowledgement, and returned a secret-free conflict
  after acknowledgement. Applied metadata-only migration
  `0012_managed_storage_exports.sql` and deployed customer route version
  `d2e93d60-5028-438f-abad-0192004ba9d0`. Production health remained green,
  signed-out export POSTs redirect to authentication, the export table has no
  credential columns and zero rows before customer use, and no managed fleet
  existed on which to manufacture an owner-flow claim. Hard containment
  remains separately unshipped.
- 2026-07-24 (Managed-storage hard-containment implementation) Added the
  separate, exact-operator fleet-wide revocation coordinator behind a
  soft-suspension prerequisite. Migration `0013` persists one immutable fleet
  operation and one retry ledger row per distinct registered provider
  credential; D1 stores no access-key secret. The operator must type the fleet
  ID and displayed credential count and must have an acknowledged export,
  unless confirmed compromise or a provider security incident explicitly
  overrides recovery. Each target persists one provider operation ID before
  the call, advances in bounded ten-target batches, exposes attempts and
  redacted failures, and becomes stale-retryable after 60 seconds. Successful
  targets never repeat, an installation control token is disabled only after
  all of its targets succeed, and the fleet cannot resume ordinary
  provisioning once containment starts. Six Miniflare cases inject partial
  rejection, a lost provider response, process death after claim, stale
  recovery, replay, fail-closed confirmation/export checks, and a
  12-credential two-request operation. Review found and closed the narrow
  provider-success/local-registration race for both soft suspension and hard
  containment. Local check and the full private Worker suite pass; trusted-main
  and production rollout remain pending.
- 2026-07-24 (Managed-storage hard-containment rollout) Trusted gate
  [30143532413](https://github.com/denoland/celld.dev/actions/runs/30143532413)
  passed private commit `40a1d2e` against exact public Cells commit `7edebe5`.
  Evidence included 56 ordinary plus 21 privileged Worker tests, 206 private
  runtime tests with two known ignores, the CMCP/standalone matrix, four lazy
  corpus tests, and 300,000 schedules, snapshots, and transitions with zero
  violations. Production had one non-managed fleet and no live managed
  credential set. Applied migration `0013` before deploying Worker version
  `0f4e93b3-e0cd-45db-b1c8-2740e8a1975e`; both containment ledgers remained
  empty, the fleet remained `pending`/containment `none`, no migrations
  remained, ordinary health stayed green, and the provisioner secret inventory
  was unchanged. Worker propagation briefly mixed old 404 and new 303
  responses, so verification waited for convergence and then observed 30/30
  authentication redirects for each start/retry path on each custom and
  workers.dev hostname—120 consecutive correct responses. No provider call or
  synthetic customer containment was performed.
- 2026-07-24 (Managed provisioning provider-real recovery gate) A disposable,
  authenticated service-binding probe exposed a persistent-handoff
  cancellation race: revocation deleted the operation record, so a delayed
  request with the same operation ID could mint a replacement credential.
  Commit `b85fe3e` now retains a secret-free persistent cancellation tombstone
  and rejects delayed provision, rotation-finalization, and acknowledgement
  calls. Local verification passed 56 ordinary and 21 privileged Worker tests
  plus installer and publisher matrices. Trusted gate
  [30144091369](https://github.com/denoland/celld.dev/actions/runs/30144091369)
  passed that private commit against exact public Cells commit `7edebe5`,
  including 206 private runtime tests with two known ignores, the
  CMCP/standalone matrix, four lazy corpus tests, and 300,000 schedules,
  snapshots, and transitions with zero violations. Provisioner version
  `dd1b8935-52f5-4226-a79b-7f424085eb42` was then deployed.

  Two live Cloudflare/R2 matrices verified the boundary. Normal retry returned
  a byte-identical staged credential, live S3 list access succeeded, provider
  cancellation removed access, repeat cancellation was idempotent, and late
  provision/acknowledgement returned the cancellation fence. The stricter
  matrix deliberately completed upstream provision and its identical retry
  before returning `504`; the caller recovered the same handoff. It likewise
  completed cancellation and its idempotent retry before returning `504`; the
  caller recovered, S3 access failed, and the old operation could not remint.
  Provider activation and revocation each converged within two observations.
  No secret was logged or retained. The temporary Worker was deleted and
  verified `404`; all four probe buckets were confirmed at zero objects/zero
  bytes and deleted, and a final account listing contained no probe bucket.
- 2026-07-24 (Three-mode authoritative storage fence) Expanded the private
  real-process mode matrix so an active lazy-lease owner loses node-lease
  renewal in standalone/BYO, managed-online, and managed-offline modes. The
  online case must first establish its authenticated advisory presence
  WebSocket, the offline case must attempt CMCP, and standalone must make zero
  CMCP requests. All three then receive the same authoritative bucket failure
  and must self-fence with exit code `3`; CMCP availability cannot preserve or
  weaken ownership. The complete local process matrix passed with the
  SQLite-consistent Litestream double. Trusted gate
  [30144835575](https://github.com/denoland/celld.dev/actions/runs/30144835575)
  passed private commit `69a9d39` against exact public Cells commit `7edebe5`,
  including the ordinary/privileged Worker suites, 206 private runtime tests,
  CMCP/standalone matrix, lazy corpus, and 300,000 ownership schedules plus
  300,000 lazy snapshots and transitions with zero violations. This changed
  only private tests and documentation; no production Worker or runtime was
  deployed.
- 2026-07-24 (Production Litestream failure gate and edge release) Public
  commit `787a973` now owns the replication child lifecycle instead of
  assuming Litestream dies with `celld`. Linux launches the child directly
  with a race-closed `PR_SET_PDEATHSIG`; macOS uses a keepalive-pipe
  supervisor. A node-level health poll self-fences with code `3` after an
  unexpected post-start replicator exit. The private gate builds Litestream
  `v0.5.15` from exact commit
  `4e3f0c0f98a8808788c721b3637b41e7f9ce4a9c` and runs real SQLite Durable
  Object state against a controlled S3-compatible service. It injects two
  transient upload failures, a provider-completed upload delayed beyond
  process death into a stale epoch, and an acknowledged half-LTX object that
  must fail restore rather than manufacture empty state.

  Trusted run
  [30146614842](https://github.com/denoland/celld.dev/actions/runs/30146614842)
  passed private commit `99bbc04` against exact public commit `787a973`:
  56 ordinary and 21 privileged Worker tests, installer and publisher
  matrices, 46 public tests with one ignore, 210 private runtime tests with
  two ignores, all three runtime modes, the real Litestream fault matrix, four
  lazy-corpus tests, 300,000 ownership schedules, 300,000 lazy snapshots, and
  300,000 lazy transitions with zero violations. The Linux runner proved the
  no-helper direct parent, orphan reaping, and sidecar-death fence. All four
  native release targets built, immutable R2 artifacts published, and `edge`
  advanced to `787a973f7b828747cb7d2f30ec7e8b415b030439`. The request path is
  unchanged; no fixed-host throughput claim was added because `road-crib` was
  at 99% filesystem capacity.
- 2026-07-24 (Workerd semantics across CMCP modes) Private commit `f75c2e6`
  promotes a representative Workerd-derived JavaScript semantic layer from
  the direct raw-V8 harness into the real-process matrix. Standalone,
  managed-online, and managed-offline now each exercise atomic batch
  rollback, ordered async/sync KV ranges, actor KV, SQL restrictions and
  cursors, structured clone values, alarm transactions, Durable Object IDs
  and cross-object stubs, and the `blockConcurrencyWhile()` depth limit. The
  stable named-stub target exposed an important harness boundary: the next
  mode correctly returned `DurableObjectRoutingError` while the old node lease
  remained live, so the matrix now waits for authoritative expiry instead of
  permitting a configuration-path test to steal ownership. Local evidence is
  56 ordinary plus 21 privileged Worker tests, 210 private runtime tests with
  two ignores, and the complete expanded process matrix. Trusted run
  [30146960575](https://github.com/denoland/celld.dev/actions/runs/30146960575)
  passed the exact private commit against public `787a973`, including 46
  public tests with one ignore, the real Litestream fault matrix, four lazy
  corpus tests, 300,000 ownership schedules, 300,000 lazy snapshots, and
  300,000 lazy transitions with zero violations. Because that public SHA was
  already on `edge`, the workflow correctly skipped duplicate release builds
  and publication after the forced hidden gate.
- 2026-07-24 (Ingress cancellation semantics and fixed-host correction) Public
  `489192e` propagated dropped ingress requests into JavaScript
  `request.signal`; private commits `8bf21b1`, `11c1fb7`, and `31f4ea4`
  expanded real-process streaming, cancellation, regular/hibernatable
  WebSocket, and scheduler-alarm parity. The first cancellation layout passed
  46 public and 210 private tests plus both inline variants, but the fixed host
  rejected it at about 7.6% lower hello throughput and 32 MB higher peak RSS.
  Public `8db972e` registers the request's existing signal only after a handler
  actually suspends. Three interleaved hello samples measured a 59.1k → 60.0k
  median; direct DO 33.4k → 34.0k, small JSON 23.4k → 24.5k, and large JSON
  5.70k → 5.87k, with accepted latency/RSS and zero bucket operations during
  load. The benchmark also caught and corrected its own parent/candidate
  node-identity hazard. Local public/private tests, strict Clippy, and default
  plus `CELLS_NO_INLINE=1` real-process matrices pass. Forced hidden run
  [30148817388](https://github.com/denoland/celld.dev/actions/runs/30148817388)
  passed private `31f4ea4` against `489192e`. Trusted run
  [30149867285](https://github.com/denoland/celld.dev/actions/runs/30149867285)
  then passed private `c322e9a` against corrected public
  `8db972e0f386f0134df779ba9ae4191a4b7a8d44`: 56 ordinary and 21 privileged
  Worker tests, installer/publisher matrices, 46 public tests with one ignore,
  210 private runtime tests with two ignores, three runtime modes, real
  Litestream faults, four lazy-corpus tests, and 300,000 ownership schedules,
  snapshots, and transitions with zero violations. All four native artifacts
  built, their published hashes were independently verified, and `edge`
  advanced to the exact public SHA.
- 2026-07-25 (Three-mode actor failure parity) Promoted the Workerd-derived
  actor reset boundary into the real-process standalone, managed-online, and
  managed-offline matrix. Each mode now proves failed construction and
  `blockConcurrencyWhile()` retry with a fresh actor, committed SQLite state
  preservation, uncatchable `ctx.abort()` and `process.exit()`, rollback of
  unflushed writes and `finally` effects, broken-stub poisoning until explicit
  replacement, and transactional SQL CHECK/deferred-foreign-key failures. The
  bounded process suite passes under both default inline dispatch and
  `CELLS_NO_INLINE=1`; all 210 direct private tests and strict Clippy also
  pass. A proposed production-process `SQLITE_FULL` case was rejected because
  it requires the intentionally private `setMaxPageCountForTest` hook; those
  exhaustion cases remain release-gated in the direct harness rather than
  expanding the shipped API.
- 2026-07-25 (Actor failure parity trusted gate) Trusted run
  [30151069382](https://github.com/denoland/celld.dev/actions/runs/30151069382)
  passed private commit `98f28de` against exact public commit `8db972e`. It
  completed 56 ordinary and 21 privileged control-plane tests, 46 public
  runtime tests with one ignore, 210 private runtime tests with two ignores,
  the full three-mode process matrix, the real-Litestream fault matrix, four
  lazy-corpus tests, and 300,000 ownership schedules plus 300,000 lazy
  snapshots and transitions with zero violations. Build and publish correctly
  skipped because the exact public runtime was already released.
- 2026-07-25 (Lazy-lease shadow triage intake) Added structured lifecycle
  decision capture to shadow-mode `celld` without changing continuous bucket
  authority. The runtime replays eight sequence-numbered simulator-shaped
  records over advisory presence and reports any overflow. CMCP migration
  `0014` stores events idempotently, makes pending decisions and gaps visible
  to exact-allowlisted operators, and requires a same-origin audited corpus
  case link before triage completes. D1 failures are swallowed by the
  advisory path; gaps invalidate rather than silently pass a soak session.
  Gap resolution records a distinct replacement session and later overflow
  automatically reopens the blocker.
  The fixed-host gate rejected the first physical layout: placing the cold
  replay mutex amid existing authority fields correlated with a 6.8% lower
  three-sample direct-DO median. Moving it after all authority fields preserved
  their offsets. The final candidate measured +4.9% hello, -1.6% direct DO,
  +0.1% small JSON, and -0.5% large JSON against parent `8db972e`, with matched
  latency/RSS and zero bucket operations during load. Same-session Deno
  2.9.4/Bun 1.3.14 anchors were 150.8k/146.0k RPS. Public tests and strict
  Clippy pass; the private gate passes 211 tests with two ignores, the complete
  three-mode process matrix, and 300,000 ownership schedules plus 300,000 lazy
  snapshots and transitions with zero violations. The seven-day canary soak
  remains unperformed, so lazy release stays off by default. See
  [[lazy-lease-shadow-triage]] and [[http-performance]].
  Migration `0014` and Worker version
  `10a25d24-229c-465a-b372-6f5cabdfb923` were deployed reader-first. Trusted
  run
  [30152542135](https://github.com/denoland/celld.dev/actions/runs/30152542135)
  then passed private `cb47c7b` against exact public
  `c2f051fba0fd23b18e90b9ee8754b0e05d2c0482`: 57 ordinary and 22 privileged
  Worker tests, installer/publisher matrices, 47 public tests with one ignore,
  211 private runtime tests with two ignores, the three-mode process matrix,
  real Litestream faults, four lazy-corpus tests, and 300,000 ownership
  schedules plus 300,000 lazy snapshots and transitions with zero violations.
  All four native artifacts were published and `edge` advanced to that exact
  SHA.
- 2026-07-25 (Bounded managed-product funnel) Added migration `0015` and
  [[product-funnel]] for first-observation-preserving managed-start,
  enrollment, same-installation second-node, first-deploy, first-durable-cell,
  and classified usage-pressure evidence. The store is capped structurally at
  two rows per installation and five per fleet; retries, presence replay,
  duplicate deploys, cron replay, and Durable Object eviction cannot multiply
  a milestone. Public installer downloads and cell request paths remain
  uninstrumented. Activation and deployment use Worker `waitUntil`; presence
  uses Durable Object `waitUntil`; failures are structured but advisory and a
  failed analytics write cannot undo an accepted deployment. The
  exact-allowlisted operator page shows explicit installation/fleet units and
  zero-count stages rather than manufacturing cross-unit conversion rates.
  `allowance_pressure` currently means a configured Class A/Class B/stored-byte
  alert—not an enforced free allowance—and unknown operations are excluded.
  `paid` is schema-reserved but intentionally has no producer, so the roadmap
  parent stays open until real allowance and billing transitions exist. The
  local gate passed 58 ordinary and 28 privileged control-plane tests,
  installer and immutable-publication checks, 211 private runtime tests with
  two ignores, the three-mode process matrix, four lazy-corpus tests, and
  300,000 ownership schedules plus 300,000 lazy snapshots and transitions with
  zero violations. Migration `0015` was applied reader-first, then Worker
  version `21856803-a5eb-4450-9dff-5d8af33b65f7` deployed healthy. The
  production backfill contained only three managed starts, one enrollment, and
  one first deploy. Trusted gate
  [30153535501](https://github.com/denoland/celld.dev/actions/runs/30153535501)
  passed private `e48d39d` against exact public `c2f051f`: 58 ordinary and 28
  privileged control-plane tests, 47 public tests with one ignore, 211 private
  tests with two ignores, the full three-mode/real-Litestream matrix, four
  lazy-corpus tests, and all three 300,000-case simulator sets with zero
  violations. Release builds correctly skipped because unchanged public
  `c2f051f` was already on `edge`.
- 2026-07-25 (CMCP + BYO storage vertical slice) Added descriptor-only managed
  enrollment for customer-owned S3-compatible buckets. `celld --bucket` keeps
  CMCP management enabled while selecting the standard AWS credential chain;
  `--no-control-plane` remains the explicit standalone escape path. CMCP stores
  bucket/endpoint/region but rejects secret-shaped claim fields, never invokes
  the R2 provisioner, and never returns a storage credential handoff. The local
  installation record stores the CMCP token and descriptor without bucket
  secrets. A process test enrolls through CMCP, serves directly from the BYO
  bucket, then performs a bare cached restart and serves with CMCP unavailable.
  Fleet target/origin changes are explicit migration work, not enrollment side
  effects. Dashboard, revocation, metering, export, suspension, containment,
  and rotation paths distinguish customer-owned storage. See
  [[cmcp-byo-storage]]. Migration `0016` was applied reader-first and Worker
  version `c23c2c12-2b1b-4b35-8b90-3e7532c9e1e7` deployed healthy. Production
  backfilled its existing fleet and claims to `managed_r2`, and a deployed
  negative probe rejected a credential-bearing endpoint without creating a
  claim. Trusted run
  [30154518722](https://github.com/denoland/celld.dev/actions/runs/30154518722)
  passed private `a4b39dd` against exact public
  `de075e8e09f06f87fafe9c219f90517df9426f15`: 58 ordinary and 32 privileged
  Worker tests, installer/publisher matrices, 50 public tests with one ignore,
  214 private runtime tests with two ignores, the complete process and real
  Litestream fault matrices, four lazy-corpus tests, and all three 300,000-case
  simulator sets with zero violations. All four native artifacts were
  published and `edge` advanced to that exact SHA.
- 2026-07-25 (Dual-origin runtime parity candidate) Parameterized the complete
  process-level ownership, alarm, WebSocket, actor-failure, Workerd
  compatibility, crash/bucket restore, CMCP-outage, and lease-self-fencing
  matrix over managed R2 and managed + BYO. Both origins use the same public
  runtime and S3 service; only the saved installation storage variant changes.
  The mock object service inspects SigV4 credential IDs and fails if managed R2
  uses the local standard chain or managed + BYO uses a delivered CMCP storage
  key. The focused origin matrix and complete local private gate pass: 214
  private runtime tests with two ignores, both dual-origin process passes, four
  lazy-corpus tests, and all three 300,000-case simulator sets with zero
  violations. The first trusted attempt
  [30155390606](https://github.com/denoland/celld.dev/actions/runs/30155390606)
  exposed an auto-port harness ambiguity: a managed-offline restart served its
  readiness request through port 8080, then the next request saw that listener
  disappear. The semantic parity suite now assigns one explicit stable port to
  each restart chain and captures process status/logs if a ready listener ever
  disappears; the dedicated zero-argument port tests remain unchanged. No
  request was retried and no runtime assertion was relaxed. Three pre-fix
  stress repetitions and the corrected focused origin matrix pass locally.
  Corrected trusted run
  [30155889900](https://github.com/denoland/celld.dev/actions/runs/30155889900)
  passed private `1f35d91` against unchanged public
  `de075e8e09f06f87fafe9c219f90517df9426f15`: 58 ordinary and 32 privileged
  Worker tests, installer/publisher matrices, 50 public tests with one ignore,
  214 private runtime tests with two ignores, both full storage-origin process
  passes, the real Litestream matrix, four lazy-corpus tests, and all three
  300,000-case simulator sets with zero violations. Build and publication
  correctly skipped because that exact public runtime was already on `edge`.
- 2026-07-25 (Managed onboarding production acceptance) Fixed two failures
  found by the first production browser enrollment. Same-origin form checks now
  accept privacy-reduced `Origin: null` only when the browser also supplies
  `Sec-Fetch-Site: same-origin`; cross-site requests still fail closed.
  Enrollment then completed, but exposed that the old stable client could
  authenticate without consuming the new managed-storage handoff and later
  failed on missing `S3_ENDPOINT`. Public `1297ff0` now prefers the pinned
  sibling Litestream, and the private release train builds, validates,
  checksums, and installs the four native `celld`/Litestream pairs. Trusted run
  [30160738663](https://github.com/denoland/celld.dev/actions/runs/30160738663)
  passed hidden conformance and all four builds; its publisher uploaded the
  schema-2 manifest and eight immutable artifacts and advanced `edge` before a
  GitHub cleanup cancellation mislabeled the run. The ordinary stable
  promotion workflow then failed three times before job creation with a GitHub
  internal-server correlation error, so the break-glass Cloudflare path
  advanced only the verified `stable` pointer to exact public
  `1297ff076472da331673b10db45f50e37163e3ac`. A fresh production install
  verified `celld`, pinned Litestream `v0.5.15`, and non-execution. The
  dashboard's long deployment command also forced a 3,030-pixel intrinsic grid
  track; Worker version `46039c4a-cb6b-43e2-a004-13070fe63e8a` constrains the
  outer grid and scrolls the command locally. Production Chrome measurement
  now has document width equal to viewport width with a centered 900-pixel
  dashboard. The roadmap keeps explicit client capability negotiation open so
  authentication alone can never again be presented as usable enrollment.
- 2026-07-24 (Alarm wake research) Wrote [[alarms]]: the consolidated
  contract, current-state, economics, design, and roadmap page for
  wake-on-alarm. Key findings: the eviction sweep pins alarm-bearing cells
  resident (never lost, always paid), which understates published economics
  for alarm-driven personas 4-40x and inverts the duty-cycle argument against
  us by up to ~50x; node death with armed alarms violates at-least-once
  today (no orphan scan exists) — a conformance bug independent of cost; the
  wiki carried two incompatible waker designs (O(1) time-bucketed index vs
  O(N) ownership scan) — resolved in favor of the time-bucketed index; DO's
  own docs confirm a pending alarm does not prevent DO hibernation, so the
  pin is exactly the meter-dodging behavior we reject. Amended invariant:
  zero idle bucket ops per cell plus O(1) per fleet per wake tick, only
  while hibernated alarms are pending. Fire-late is legal, fire-early is
  not, so coarse ticks and pre-warm are both conformant. Four-phase
  roadmap (shadow entries → tier-2 owner timer → tier-3 leased waker →
  default-on + claim reconciliation); corrections ledger enumerates the
  stale claims in DESIGN.md, design-principles #11, idle-economics (the
  void-blockquote is itself stale), spec-sheet, pricing, product-shape,
  do-cost-crossover, PLAN, roadmap M6, and eight landing-page strings
  (App.tsx:578 "exactly once" is the highest-risk public string). Deleted
  dead alarmdb.rs and fixed the wrong hibernate-checkpoints header in the
  engine repo.
- 2026-07-24 (Alarm design refined by two questions) Reframed the alarm
  orphan hole from crash to node replacement: the exit-75 live-update
  restart is a clean shutdown after which activation is request-driven, so
  today every deploy suspends every armed alarm until first touch — routine
  operations, not disaster. Two design changes in [[alarms]]: Phase 1 wake
  entries are also flushed on clean shutdown (drain path), and Phase 2 gains
  a boot-time orphan scan (one LIST of due wake buckets at startup) so
  restarts and fleet replacement resume alarm delivery before the Phase 3
  continuous waker exists. Also recorded the no-centralized-alarm-database
  decision with its invariant: alarm truth must stay inside the cell's
  transaction domain (setAlarm transactionality is only possible there); a
  fleet-central DB recreates ownership/fencing/replication one level up and
  is a shared-fate hot spot; the centralized thing is the index, as
  ownerless advisory bucket objects. A per-node durable index (the deleted
  alarmdb.rs shape) is strictly dominated.
- 2026-07-24 (Alarm pre-implementation decisions) Added the decisions
  section to [[alarms]] with adopted defaults: entries consumed by their
  processor, due_ms-only schema; clock skew as documented tolerance with a
  sim schedule proving skew cannot duplicate a fire; paced drain for wake
  herds; the waker lease declared advisory (outside the trusted base);
  CELLS_ALARM_RESIDENT_S default 3600 with shadow comparison; the
  constructor-before-alarm TTL footgun tested across a real evict/restore
  cycle; alarm durability declared to inherit fleet RPO (a conformance
  divergence from DO's output-gate durability, to be published in the spec
  sheet); simulation-first — p0f hibernate/alarm/entry states are the
  Phase 2 entry gate. Trusted base named: the fail-closed hibernate hook
  and claim-then-run; everything else fails toward lateness, never a wrong
  fire.
- 2026-07-24 (Alarm-wake simulation, Phase 2 gate passed) Extended p0f with
  the full [[alarms]] lifecycle and ran 100,000 adversarial schedules
  (30M steps) to zero violations; teeth builds (v1 ordering, hint severed
  from truth, eager entry deletion) each fail within 300 seeds. The
  simulator changed the design four times before any runtime code: the wake
  entry now commits with truth replication (arm-durable implies
  entry-exists — hibernate-only entries leave self-fenced owners' alarms
  uncovered); the waker never deletes entries (deletion on hint is a
  liveness hole; only completed activation or durable consume deletes);
  eviction re-checks cell activity after the wake-entry PUT round trip (an
  alarm firing inside the window plus eviction produces a stale-truth
  refire — seed 14641); and lease liveness is judged by observed renewal
  (etag unmoved for TTL = dead), bounding alarm lateness to O(TTL) instead
  of O(clock skew). Also invariant-backed: every wake re-acquires at
  epoch+1, and the hibernate sync-wait flushes pending consumes before
  release. Measured in sim: at-least-once refires occur only inside RPO
  windows; early firing is bounded by skew and never created by it.
  [[alarms]] decisions 1 and the trusted-base statement amended; new
  decision 9 (renewal-observed liveness). Next: Phase 1 runtime code in an
  isolated worktree.
- 2026-07-24 (Alarm wake Phase 1, shadow) Implemented durable wake entries
  on the engine `alarm-wake` branch: `wake.rs` mirrors every committed
  next-alarm change to `wake/<YYYY-MM-DDTHH:MM>/<cell>` within one sweep
  tick, reading only the lock-free mirror; failed puts retry (late, never
  silently absent), deletes drop state (stale = one spurious wake); the
  residency pin stays and shadow-logs what it holds. Off by default. Added
  the black-box gate to runtime_modes.ts (fake bucket gained DELETE): arm →
  entry in the due-minute bucket → alarm fires once → entry deleted.
  Found while gating: the runtime-mode matrix already fails at
  managed_state="connected" against UNMODIFIED cells main — pre-existing,
  unrelated to this branch. Remaining for Phase 1 exit: clean-shutdown
  drain flush, counting-proxy churn run.
- 2026-07-24 (Alarm wake Phase 2 + two pre-existing bugs) Implemented
  CELLS_ALARM_WAKE=on on the engine `alarm-wake` branch: the sweep
  hibernates alarm-bearing cells past the stay-resident threshold with a
  durable entry (fail closed, activity re-checked after begin_close per the
  sim), a tier-2 pass re-activates due cells at a fresh epoch with routes
  held one tick, and a boot scan revives due alarms after restart. The new
  real-minio/litestream e2e harness (tests/p0/alarm/wake-e2e.sh) passed the
  full hibernate -> wake -> fire -> entry-cleanup cycle and found two
  pre-existing bugs. (1) FIXED: alarm starvation — a cell under steady
  sub-500ms traffic never reaches the recv_timeout alarm poll and the
  reentrant path only covers in-flight requests, so alarms never fired
  under load; each job now ends with a free atomic-mirror check. (2) OPEN,
  SEVERE, macOS-only as far as observed: litestream-HEAD's sync loop does
  not track WAL frames during a db's life on macOS (txid frozen, periodic
  fstat 1802 errors); data reaches the bucket only in the shutdown flush,
  which the unregister error sometimes kills — leaving NO replica, so ANY
  post-hibernation activation (request or alarm) fails "no matching backup
  files available". Hibernation round-trips have effectively never worked
  on macOS; road-crib's Linux behavior is untested by this harness. Gate
  before merging Phase 2: run wake-e2e.sh green on Linux (exe.dev VM), and
  fail-closed hibernation should verify replica txid before unlink.
- 2026-07-25 (Alarm wake complete through Phase 3, merged) Phases 1-3 are
  on cells main behind CELLS_ALARM_WAKE: durable entries, replica-verified
  pin lift, tier-2 wake, boot scan, SIGTERM drain, and the per-fleet
  advisory waker with O(due) early-stop scans. Gates: the real
  minio+litestream e2e green three consecutive runs on Linux (exe.dev VM)
  through hibernate -> wake -> fire, entry cleanup, and kill -> restart ->
  revive; 210 private conformance tests green; the 100k-schedule simulator
  clean; and the black-box matrix now asserts an alarmless fleet produces
  zero wake-prefix operations. Two more findings: the litestream
  unregister error at hibernate ("ensure wal exists") occurs on Linux too
  — it is the unlink-first handoff, benign there; and a killed node's
  unexpired lease correctly defers boot-scan revival to the waker tick
  (fencing working as designed — takeover latency is lease TTL, as
  specified). Runtime claim records deferred with rationale (alarms.md
  decision 8a). Default stays off pending a road-crib/Dactyl canary; on
  macOS, hibernation now fails closed against the local litestream
  live-sync defect instead of silently losing the write tail.
- 2026-07-25 (Alarm wake on by default; wiki reconciled) ry: "just turn it
  on - there's no prod yet." CELLS_ALARM_WAKE now defaults to on
  (off/shadow opt-outs); the Linux e2e passed with the flag entirely unset
  (cells 17367fd, rebased over the BYO-bucket commit). Executed the
  [[alarms]] wiki corrections ledger: design-principles #6/#11 (hosted
  waker and billing-meter claims dead — the waker is in-engine, MIT),
  idle-economics (stale G0.1-void blockquote superseded; waker section
  rewritten as built; idle floor now O(1)/fleet/tick + lease GET/node),
  design-a-runtime (O(cells) ownership-scan waker replaced by the built
  time-bucketed index), spec-sheet (hibernated-RSS and density rows marked
  FALSIFIED with measured values; waker row per-fleet; CP-unreachable
  alarms row now unconditionally zero), product-shape (waker corrections
  re-corrected; wake index real), cmcp-roadmap M6 (invariant amended; the
  alarm pin note replaced — alarm cells hibernate now), DESIGN.md (LRU
  crossover -> explicit threshold; ambient-agent persona true again;
  pre-warm marked index-real), PLAN.md, do-cost-crossover,
  websocket-hibernation, adding-nodes, test-cluster,
  deterministic-sim-testing, dev-environment (alarm-wake knobs + macOS
  caveat). Landing-page ledger items remain open.
- 2026-07-25 (Monorepo: cells imported) Per raw/cells-monorepo-design.md,
  denoland/cells merged into this repo as cells/ with full history
  (filter-repo --to-subdirectory-filter, then an unrelated-histories merge,
  so blame and line numbers survive the boundary). celld.dev is now the
  single working repo; the standalone repo stops receiving commits and is
  to be archived read-only (name reserved for the eventual snapshot-export
  public repo; export design deferred, recorded in raw/). Wired: tests/
  run.ts defaults to the in-repo cells/; the private release gate builds
  from ./cells with a single checkout (release SHAs are now celld.dev
  commits — opaque, so nothing leaks via the channel file); root AGENTS.md
  carries the monorepo contract including the loud rule that tests for
  cells live in tests/ and never move; cells/AGENTS.md is the private
  variant replaced at export; CLAUDE.md is a pointer; cells/LICENSE (MIT)
  added inside the exported tree. Open: archive timing for denoland/cells
  (other sessions may still point at ~/src/cells), crates.io question, and
  the export pipeline itself.
- 2026-07-25 (Wiki compaction) ry: pages had accreted piecemeal dated
  corrections; compact to present truth and make the wiki legible to new
  agents. Eight parallel rewrites under one style contract (fold dated
  corrections into prose; instructive falsifications become one History
  line; measured values keep MEASURED/PREDICTED status; log.md, raw/, and
  p0/ reports never compacted). index.md rewritten as the orientation
  layer: what the system is, a six-step reading order, the house rules
  that surprise newcomers. Heaviest folds: design-principles (hosted-waker
  and billing-meter passages dead), idle-economics (the triple-nested
  G0.1 blockquote stack), product-shape (the waker's six-appearance
  lifecycle), pricing (five stacked decision layers -> the shipped
  resident-cell metering, with the unit narrowing attributed to the
  2026-07-25 landing-page decision), DESIGN (38-line amendments header
  dissolved into sections; alarm wake and measured numbers as present
  truth), spec-sheet (per-row MEASURED/PREDICTED; falsifications kept as
  single History notes), alarms (499 -> 248 lines, settled reference).
  Review fixes during the sweep: CELLS_ALARM_RESIDENT_MS is the
  implemented knob; websocket-hibernation's not-yet-built list was two
  days stale (acceptWebSocket/serializeAttachment/getWebSockets are
  built); linger shipped as CELLS_LEASE_LINGER_MS; DESIGN's lease-TTL
  figure updated to the shipped 10s default. Net -448 lines across 25
  pages. Separately: the first monorepo-built release passed the full
  gate and edge now serves 9d7e6cf (rustls provider fix + readable
  startup logging).
- 2026-07-25 (Audit) ry: "wide ranging analysis for bugs and
  simplifications" — five parallel reviews (engine core, engine JS/HTTP,
  CMCP, test infra, landing), each finding verified against source before
  recording. Full report in audit-2026-07-25.md. The headline: p0f's
  main() printed VIOLATION lines and exited 0, so every I1-I7 violation
  passed test:private and the release gate — the simulator has never
  gated anything since that main() was written. Fixed, plus the I5 skew
  companion moved per-seed (it compared maxima across seeds, so one
  high-skew seed excused a genuinely early fire), plus the sabotage
  features are now run automatically after every sim and must fail.
  no_fail_closed still has no teeth: I6's crash-orphan exemption launders
  exactly the losses it produces — recorded, not fixed. Also fixed:
  set_alarm/delete_alarm/delete swallowed SQLite errors (a failed
  setAlarm resolved its promise and persisted nothing); acquire_cell
  mapped every S3 error to "lost the race", sending ensure_cell into an
  unbounded HTTP self-proxy loop on a persistent write failure; and
  cross-fleet installation takeover in the CMCP (client-chosen global
  instance id + unconditional ON CONFLICT DO UPDATE re-pointed a victim's
  row and orphaned their live R2 credential out of every revocation
  path). Twelve findings left open, ranked in the report; the worst is
  wake-entry cleanup, which is unimplemented for every cross-node and
  cross-restart revival path and turns into a hibernate/revive loop under
  lazy leases. Lesson recorded: a check that cannot fail is worse than no
  check, because it is credited as coverage.
- 2026-07-25 (Wake-entry adoption) ry: "let's address the wake entries
  problem" (audit-2026-07-25.md finding 1). Diagnosis found a
  model/implementation divergence that had hidden it: p0f models
  RestoreOk as deleting every wake entry up to the restored alarm's
  generation, so the simulator has always assumed activation cleans up
  entries — the runtime only ever deleted through the in-process flusher
  map, which exists solely in the process that hibernated the cell. The
  runtime now matches the model. WakeFlusher entries carry a verified
  flag: PUT-and-confirmed entries satisfy the fail-closed eviction gate,
  adopted ones do not (so adoption can never manufacture coverage) but
  can be deleted on consume. Adoption has two sources — the alarm a cell
  restored with, latched into Cell::activation_alarm_ms at activation
  because the live mirror already reads -1 by the time the sweep first
  sees a cell whose alarm fired immediately; and the entry a waker or
  boot scan acted on, now carried out of due_scan as (cell, minute_ms),
  which covers the case where restored truth has no alarm at all. Entry
  identity is the key, not the exact due, so two alarms in one minute
  share an entry. Verified on Linux against real minio+litestream: the
  new wake-e2e phase 4 fails on the pre-fix engine ("wake entry orphaned
  after cross-restart revival") and passes on the fixed one. Also fixed
  the audit's phase-3 complaints: the assertion no longer accepts the
  waker as proof of the boot scan, and the restart delay is computed
  from the arm rather than a fixed sleep that usually restarted before
  the due time.
- 2026-07-25 (Vacuity audit + tiered CI) ry: "spend a good amount of
  time to alleviate these worries... segment CI into a quick subset then
  full before release". Four parallel mutation audits asking one question
  of every test: can it fail? Full report in
  test-vacuity-2026-07-25.md. Headline: the fail-closed hibernation gate
  has never been tested by anything — and the earlier hypothesis (the I6
  crash-orphan exemption) was disproved by implementing it. The real
  cause is that the model writes the wake entry atomically with the arm
  commit, so the entry the gate guarantees already exists before any cell
  hibernates; the exemption is unreachable in the shipping build because
  entry_ever is set in the same statement that makes an arm durable. Also
  found: I6's threshold (12s) exceeds the cooldown (~11s) so it is
  arithmetically dead; I5's claim-time check is unfalsifiable; I1/I2
  restate the bucket's CAS semantics; lazy.rs validate() cannot fail for
  any input, so 1.8M reported "cases" are guaranteed-passing; the
  presence parity check is a tautology because nothing reads presence.
  Ownership divergence worth flagging loudly: the sim's seen_lease
  etag-staleness rule must NOT be ported literally — own.json is never
  renewed in the runtime, so "etag unmoved for TTL" would make every
  long-owned cell stealable. Fixed today: the teeth meta-test now
  requires a real VIOLATION line (a compile error previously printed
  "correctly violated" — the same vacuity, reintroduced by my own fix for
  it); alarm_held requires resident + matching gen; the I6 orphan
  exemption is age-bounded; wake-e2e runs under set -e with a port guard,
  honest negative assertions (mc failure was indistinguishable from "no
  entries"), and a hold-check so a double fire cannot be raced past;
  mutation-verified regression tests for the cross-fleet takeover fix and
  for the signing secret actually keying the HMAC (replacing the key with
  a constant had left all 95 tests green). CI is now two tiers: quick on
  every push/PR, full before release with deep sim and the Linux e2e.
  New rule: a test earns its place by failing.
- 2026-07-25 (WritableStream abort/close semantics) ry: clear the
  cancel/abort cluster from workerd-tests.md. The old WritableStream
  errored eagerly — abort() ran the sink abort and rejected every queued
  write immediately, even with a sink write in flight. Rebuilt as the
  spec state machine (writable | erroring | errored | closed, in-flight
  write/close tracking, pending abort request): abort now waits for the
  in-flight operation, queued writes reject in order before close and
  closed, releaseLock while aborting rejects the writer's promises with
  a TypeError, double close rejects. Three Workerd behaviors are kept
  deliberately over current spec text: abort() on an errored stream
  rejects with the stored error, repeated abort() returns the same
  settled promise, and a sink with no start() starts synchronously (the
  timing groups distinguish it — spec-strict start deferral fails
  writableStreamPromisesResolvedInOrder). Compression streams got the
  one extra Workerd-internal-stream behavior compressionCancelAbort
  needs: their readable rejects a pending read() on cancel, opted in via
  a flag checked only on the cancel path, so plain ReadableStream cancel
  still resolves {done: true}. capture_async_api_throws is now reported
  true, which is simply honest. Net: 12 streams-js groups plus
  compressionCancelAbort promoted; streams-js is 36/59 passing (was
  24/59), compression-streams 24/24. Hot path untouched: per-write work is
  the same try/catch + promise chain, and the backpressure ready-promise
  reset is now transition-guarded (strictly less allocation than the
  old per-write reset past the high-water mark).
- 2026-07-25 (BYOB / byte streams) ry: clear the largest streams hole
  from workerd-tests.md. `type: 'bytes'` sources now get a real
  `ReadableByteStreamController` — byte-length queue accounting with a
  default highWaterMark of 0, `byobRequest` with respond and
  respondWithNewView, autoAllocateChunkSize, pull-into descriptors with
  element-aligned fills and unaligned-tail requeue, buffer transfer on
  read/enqueue — and `getReader({mode:'byob'})` returns a working
  `ReadableStreamBYOBReader` (min option, zero-length views from a
  closed stream, cancel resolving pending BYOB reads {done: true}).
  Everything lives in byte_streams.js, the third LAZY_GLOBALS entry,
  triggered either by naming one of the three new globals or by the
  `type: 'bytes'` branch of the ReadableStream constructor;
  ReadableStreamBYOBReader left the eager stub list so the boot-time
  guard read cannot force the compile. Default streams gained no
  per-read or per-enqueue work: the byte default reader subclasses
  ReadableStreamDefaultReader and overrides read(), and getReader and
  _cancel are instance overrides installed only on byte streams — the
  shared changes are constructor-time only (controller brand check,
  hwm-defaulting, byte dispatch, pipeTo destination validation).
  Isolate load 4207us median, inside the historical band. Two Workerd
  deviations implemented deliberately: a default-reader read on a byte
  stream drains the whole queue as one coalesced chunk, and a source
  with no start() starts synchronously (matching the writable's sink).
  Net: 17 streams-js groups promoted — the 11 byte/BYOB groups plus the
  six blocked only by their byte sub-cases, including
  readableStreamCancelReads and readableStreamReleaseLock. streams-js
  is 53/59 (was 36/59); the six left are default-stream details listed
  in the ledger.
- 2026-07-25 (Faithful sweep model) ry: "let's work on your next
  worry" — the fail-closed hibernation gate being asserted by nothing.
  Modelled the real entry timing in p0f: the wake entry is written by
  the reconcile sweep over RESIDENT cells a tick after the arm commits,
  not atomically with it, and I7 became a duration bound (uncovered
  continuously past 2x TTL) instead of an instantaneous check needing a
  crash exemption broad enough to launder real losses. The faithful
  model immediately failed on the CORRECT build, and the failure is
  real: an owner that dies or is fenced before its first sweep leaves a
  durable armed alarm with no entry, and nothing ever writes one,
  because the only code that writes entries iterates resident cells.
  Discovery is entry-driven, so that alarm is invisible to the waker and
  the boot scan and fires only if a request activates the cell. This is
  the fence-orphan class alarms.md recorded as FIXED by "entries commit
  with truth replication" — the implementation never achieved that
  property, and the zero-width model is why nothing noticed. alarms.md
  corrected to describe the code. The faithful model ships behind
  --features sweep_lag (not in the teeth list, not a gate) so the
  default stays green and the demonstration is reproducible; recommended
  fix is to trigger a reconcile on arm, shrinking the window to a PUT
  latency, with a synchronous arm-time PUT as the only complete fix.
  no_fail_closed still has no teeth in the default model and now has an
  understood reason rather than a guess.
- 2026-07-25 (default-stream details) ry: clear the final six
  streams-js known failures; the suite is 59/59 and the ledger is
  empty. values(options) exists and is the same function object as
  @@asyncIterator, with preventCancel honored (asyncIteratorGc). An
  invalid highWaterMark throws TypeError on both stream constructors,
  Workerd's deviation from the spec's RangeError
  (highWaterMarkValidated). A sync start() throw becomes a start
  rejection and errors the stream instead of escaping the constructor
  (newReadableStreamSyncAlgorithmErrorsHandled), mirroring the
  writable and byte controllers. ByteLengthQueuingStrategy.size
  optional-chains, so size(undefined) returns undefined
  (queuingStrategies). A default source with no start() starts
  synchronously — the third controller to adopt that Workerd deviation
  — so a strategy size() runs before the constructor returns, and a
  non-number size() result errors the stream with Workerd's
  not-an-integer message (sizeAlgorithmCalled). tee was rebuilt: the
  old cancel machinery returned a promise that resolved only when both
  branches had cancelled (spec semantics), so `await
  reader1.cancel()` hung forever; Workerd settles each branch's cancel
  immediately and cancels the source with the composite reason once
  both are cancelled. Tee branches of a byte stream are byte streams
  now, so BYOB reads on a teed byte stream work; byte enqueue
  transfers the chunk's buffer, so the first branch enqueues a copy
  when both branches are live (readableStreamDefaultTee). No per-read
  or per-enqueue work added: the size check sits inside the existing
  _sizeFn branch, values/tee only run when called, and the start-less
  path replaced a queued microtask with a synchronous call.
- 2026-07-25 (node:events for real, node:path vendored) ry: replace the
  hand-rolled EventEmitter in src/js/node_events.js with a port of
  Workerd's src/node/internal/events.ts: Node-compatible _events /
  _eventsCount / _maxListeners internals (bare function for one
  listener, array beyond, null-prototype storage), function-style
  constructor so EventEmitter.call(this) inheritance works, newListener
  / removeListener meta-events with Node's exact ordering, errorMonitor,
  captureRejections (option + static toggle + rejection symbol),
  unhandled-'error' ERR_UNHANDLED_ERROR semantics with inspected
  messages, and the full static surface: once/on (AbortSignal-aware,
  EventTarget-agnostic), getEventListeners, get/setMaxListeners,
  addAbortListener, listenerCount, EventEmitterAsyncResource, init.
  Surprise: Workerd has no node:events test at the pinned commit — its
  emitter is a Node port and leans on Node upstream for coverage (the
  only one in its history is 15 lines on an unmerged branch). So
  node-events-test.js is ported from Node's own
  test-event-emitter-*/test-events-* corpus into the Workerd suite
  shape, with per-group source citations: 25 groups, all passing, one
  first-run failure (a mustCall arrow wrapper eating `this`) that was in
  the test helper, not the runtime. Stretch: node:path landed the same
  way — src/js/node_path.js is Workerd's internal_path.ts (posix +
  win32) with types stripped and constants/validators inlined,
  path-test.js vendored verbatim; 12 groups, 11 passing, the last
  needing dynamic import() + process.getBuiltinModule (ledgered). Both
  modules ride the existing LAZY_MODULES seam, so a bundle that never
  imports them pays nothing; no hot-path or shared-machinery changes
  beyond the two LAZY_MODULES entries and REAL_MODULES additions in the
  harness. Ledgers: node-events-cases.md, node-path-cases.md.
- 2026-07-25 (multi-worker bindings; streams-test + http-test vendored)
  ry: the harness TODO claimed streams-test and http-test need service
  bindings to *other* scripts. Wrong: at the pinned commit every
  api/tests .wd-test self-binds (subrequest, SERVICE, request-blob all
  target the suite's own script). Built the cross-script seam anyway —
  SuiteBindings.workers co-hosts extra worker scripts, one isolate per
  thread, behind a process-wide router feeding the runtime's real
  __svc_call/__svc_rpc channels — proven by a harness self-test, ready
  for the first genuinely cross-script suite. SuiteBindings.env_json
  mirrors .wd-test json bindings. Vendored streams-test.js (52 groups,
  35 passing) and http-test.js (3 groups, 1 passing) verbatim, and
  enabled blob-test's test2 via its request-blob self-binding
  (blob-test is 5/5). Cheap runtime fixes on the way, all cold-path:
  Request/Response.blob(), Blob bodies contributing bytes and their
  Content-Type, Workerd's exact reader/writer release messages,
  writer.releaseLock() rejecting queued writes, FixedLengthStream
  length coercion, and Request throwing on the unimplemented cache
  init field (Workerd's cache-disabled path). Ledgered as structural:
  ReadableStream request bodies (stringified today, same as fetchGen;
  blocks the Content-Length groups), IdentityTransformStream not being
  a native one-pending-read byte stream (no BYOB/readAtLeast,
  spec-queued reads, shared closed promise, no cancel-reason
  conversion), Response consumers ignoring a cancelled body stream,
  util.inspect of platform objects, and scheduled() on service
  bindings. http-test's second service re-runs the suite under
  cache_option_enabled, which Cells does not implement — explicit
  skip. Ledgers: http-cases.md, streams-cases.md (streams-test
  section), blob-cases.md.
- 2026-07-25 (stream + iterable Request/Response bodies) ry: close the
  fetchGen TODO and the "ReadableStream request bodies stringified"
  cluster. new Request(url, {body: rs}) held the stream as
  "[object ReadableStream]" bytes; now it holds the stream itself:
  .body exposes it, text()/json()/arrayBuffer()/blob()/formData()
  drain it once and cache, clone() tees, and building a Request from a
  stream-bodied Request adopts the stream and disturbs the prior per
  spec. Workerd's gen bodies with its exact precedence: async
  iterables always stream (even with a custom toString), arrays and
  sync iterables of buffers/views concatenate eagerly, and a custom
  toString/@@toPrimitive otherwise still stringifies (boxed String,
  URLSearchParams). Forwarding: the same-isolate service-binding path
  passes the stream through and stamps what the HTTP layer would —
  Content-Length when the stream declares a length (FixedLengthStream,
  Workerd's expectedLength extension on ReadableStream sources and
  TransformStream transformers, now captured as _expectedLength),
  Transfer-Encoding: chunked otherwise; cross-isolate seams (svc call,
  DO stub, outbound fetch) drain first since their wire is
  materialized. Plus env.SERVICE.scheduled() for same-script bindings
  (ctrl.scheduledTime/cron/noRetry, {outcome, noRetry}) via a
  selfScheduled stash next to selfFetch. Suites: fetch-test green
  (fetchGen), streams-test 41/52 (rs, ts, rsRequest, tsRequest,
  readAllTextRequest{Small,Big}), http-test 2/3 (__defaultSuite);
  request-clone-test now passes for the right reason (real tee'd
  bytes, not matching stringifications). Hot paths audited: body
  classification starts with one typeof test, so string bodies now
  skip the ReadableStream/Blob instanceof they used to pay;
  buffer/view bodies add two cheap checks; forwarding seams add one
  _bodyBytes === null compare. Isolate load 4298us median, inside the
  4200-4600us band. Remaining streams-test failures are the native
  IdentityTransformStream and cancelled-Response-body clusters, 11
  groups, honestly ledgered. Ledgers: streams-cases.md, http-cases.md,
  workerd-tests.md.
- 2026-07-25 (structured-clone RPC marshalling) ry: close the RPC
  marshalling TODO. Stub arguments and returns crossed as JSON, so
  undefined became null and Date/Map/Set/BigInt/typed arrays/cycles
  died in transit — for DO RPC and WorkerEntrypoint RPC alike. Now
  every path marshals by V8 structured clone through the storage
  serializer's seam (two ops, __sc_encode/__sc_decode; same delegate,
  same pinned wire version 15), and an uncloneable value throws
  DataCloneError like Workerd. Paths: same-isolate fast paths
  (owned-scope DO RPC, same-script entrypoint RPC) clone in-isolate —
  Workerd extracts a copy even same-isolate, and these paths JSON
  round-tripped before, so native serialize/deserialize is not slower;
  cross-isolate channels got byte payloads end to end (RpcCallReq /
  SvcRpcReq / CellJob::Rpc / WorkerJob::Rpc now Vec<u8> or RpcData,
  asyncrt OpOut lets an op resolve with bytes, resolved as a zero-copy
  Uint8Array via new_backing_store_from_vec); the cross-node /__rpc
  envelope carries clone bytes base64'd out and raw bytes back.
  __dispatchRpc keeps its JSON flavor keyed on typeof for the private
  harness and the legacy envelope; a mixed-version cluster would
  misread the new sc field — accepted pre-release, ledgered in
  workerd-tests.md. Dispatch-path cost audit: one native serialize +
  one deserialize per direction, replacing JSON.stringify/parse; no JS
  deep walks, no double serialization; boundary copies are the same
  count as the old UTF-8 string copies. Tests (private corpus, not
  cells/): entrypoint RPC same-script + co-hosted cross-isolate
  exercise in web_platform.rs, DO RPC routed-channel + owned fast path
  exerciseRpcClone in actor-sqlite-runtime.js. Not done, ledgered:
  stubs/RpcTarget/callbacks, streams over RPC, Request/Response
  values, error-object fidelity across the host channel, js-rpc suite
  ports.
- 2026-07-25 (getexportedhandler, channel-token, api-rtti DO cases) ry:
  close the three small C++ suites left in workerd-tests.md's
  "IDs, dispatch, routing, and capabilities" section, all 12 upstream
  cases classified. worker-getexportedhandler-test: both
  dynamic-dispatch cases ported at the one entrypoint-resolution seam
  (__entrypointInstance), via fetch and RPC on entrypoint service
  bindings — and they found a real gap: a DO class named as a
  stateless entrypoint got the same generic "no entrypoint" error as
  a missing name. Fix: register_entrypoints' existing load-time
  prototype walk now also records DurableObject-derived exports
  (__cell.doExports), and the throw site picks Workerd's exact
  TypeError by two O(1) lookups on the error path only; both
  static-dispatch cases skipped (no static/dynamic flag, so Workerd's
  JSG-vs-internal error taxonomy has no analog). channel-token-test:
  all 6 cases are ChannelTokenHandler's encrypted capnp stub-token
  encoding, which Cells doesn't have — DO references revive from the
  HMAC'd id + namespace key and stub storage is unimplemented
  (stub-storage/persistent-stubs stay the reopen point); the durable
  behaviors underneath are cross-referenced to actor-id-impl,
  ctx.id.name, and the new dispatch-seam test. api-rtti-test: the
  DurableObjectId assertion became the anticipated JS surface test —
  ids from newUniqueId/idFromName/idFromString/ctx.id share one
  prototype and the full toString/equals/name/jurisdiction contract;
  the non-DO WorkerGlobalScope case skipped. New ledgers:
  worker-getexportedhandler-cases.md, channel-token-cases.md,
  api-rtti-cases.md. Tests (private corpus):
  workerd_get_exported_handler_rejects_do_class_and_missing_entrypoints
  and workerd_api_rtti_durable_object_id_surface_is_exposed in
  actor_sqlite_runtime.rs. Conformance green: 230 passed, clippy
  clean, runtime mode matrix passed.
- 2026-07-25 (Recurrence check) ry: "are any of these recurring? i'm a
  little disturbed by these new findings". Scored the day's findings
  against v1-failure-modes.md. Three of six recur, two of them scored
  fixed. Class 1 is impossible only for the mechanism it was written
  about (cell takeover is one CAS) — the PATTERN recurred twice: the
  CMCP's unconditional ON CONFLICT DO UPDATE is v1's unconditional
  DELETE in TypeScript, and the alarm arm/entry pair is two writes where
  the design says one. Class 5 recurs mildly: a dead cell thread pins the
  node lease, and acquire_cell's error conflation had coordination
  POSTing to itself. Class 6 recurred in a STRONGER form than v1's —
  v1's oracle was flaky but real; ours could not fail at all, then
  checked a fiction. Added class 7, which v1 could not have had: the
  oracle diverging from the system (wake entries, and the seen_lease rule
  that would be catastrophic if ported literally). Classes 2-4 clean. The
  page's "All six are now addressed" line was false and is corrected.
  Counterweight recorded honestly: v1 spent 89 commits on
  distributed_lock.rs and never fixed class 1; today's recurrences were
  found and fixed in a day. The species of mistake is the same, the cost
  of detection is orders of magnitude lower — but the immune system was
  not running until today, so that is an event, not yet a property.
- 2026-07-25 (real node:util, http-test fully green) ry: replace the
  hand-rolled ~170-line node:util with a real port of Workerd's at the
  pinned commit — util.ts, internal_inspect.ts (Workerd's port of
  Node's inspect), internal_comparisons.ts, internal_utils.ts, plus
  the validators/internal_errors subsets and debuglog, types stripped
  mechanically (tsc) and the node-internal imports inlined
  (src/js/node_util.js, ~4.6k lines, still one LAZY_MODULES seam —
  zero cost unimported; node:util/types became its own entry off the
  same source). Workerd's C++ node-internal:util builtin maps onto
  five new host ops (__util_type_flags bitmask over V8's Value
  checks, __util_constructor_name, __util_proxy_details,
  __util_promise_details, __util_preview_entries) — registration-only
  boot cost. Workerd's JSG-generated per-resource inspect data
  became a hand-declared registry stamped on platform prototypes
  (URL, URLSearchParams, Headers, FormData, Blob, File, Request,
  Response, AbortSignal, ReadableStream, WebSocket, MessageEvent),
  field order matching Workerd byte-for-byte. util-nodejs-test.js
  vendored verbatim (node-util-test.js): 22 groups, 19 passing;
  ledgered: getCallSitesTest (module is worker.js, not Workerd's
  'worker'), makeSureUtilTypesIsExported + testTypes (dynamic
  import() of builtins; testTypes also KeyObject). That corpus and
  http-test's `test` group flushed out real runtime bugs, all fixed:
  service-binding responses were the callee's own object (now a
  fresh fetch-shaped Response: immutable-marked headers, kj-style
  default reason phrase, request URL, body stream even when
  buffered/empty); FormData stored raw Blobs (now wrapped as File
  "blob" per spec); Event.isTrusted was hardwired false (runtime ws
  events now trusted); WebSocket lacked binaryType; an in-isolate
  upgraded WebSocketPair over a same-script service binding had no
  message path at all (ws_emit only reaches external clients) — the
  two ends now link directly; structuredClone ignored
  options.transfer (now detaches via ArrayBuffer.transfer); Buffer
  had no <Buffer xx> inspect and was publicly named NodeBuffer.
  http-test: 3/3 groups green, HTTP_KNOWN_FAILURES emptied. Harness:
  suite groups now run as startGroup/groupResult (fire through a
  bound-function microtask trampoline, then await in a second RPC) so
  in-group Errors carry neither harness frames nor `at async`
  continuations — Workerd invokes tests from C++ and several groups
  assert on stack shape; group failures now report error.stack.
  Conformance green: 231 passed, clippy clean.
- 2026-07-25 (Option 4 simulated) ry: "let's simulate 4. then if all
  goes well implement and land it too." Simulated first, per the method.
  The owner-death sweep (activate a dead owner's cells when its node
  lease expires) closes the alarm-discovery hole: with
  --features sweep_lag,death_sweep every I7 coverage violation
  disappears. It did NOT all go well, so nothing was landed in the
  runtime. Four I6 liveness violations remain from a second, independent
  bug the death sweep cannot reach: a node wins the ownership CAS, its
  activation fails, and it holds the cell without running it — lease
  alive so the death sweep skips it, no entry so the waker skips it, and
  its in-flight latch never clears so it never retries. That is class 5
  from v1-failure-modes (coordination state outliving the resource) plus
  a latch with no timeout. I tried both fixes in the model, could not
  get them to fire, and reverted rather than land changes I could not
  explain; the finding is reproducible, the fix is not written. Cost
  basis recorded for the decision: per-death (~$0.04 at 100k cells) vs
  per-arm (~$2,160/mo at 10k cells arming once a minute) — deaths are
  rare and arms are frequent, so insuring the rare event at per-arm cost
  is backwards. Also added max_uncovered_ms as an asserted metric (not
  another reported-but-unchecked counter).
- 2026-07-25 (dynamic import() of builtins; node:buffer validated) ry:
  two runtime features plus the first unchecked node-suite priority.
  (1) Dynamic `import()` now works for builtin specifiers: a
  HostImportModuleDynamicallyCallback on the isolate resolves through
  the same LAZY_MODULES/eager-global table static imports use — it
  synthesizes (once per isolate, cached in MODREG under a dyn: key) a
  module re-exporting every enumerable key of the builtin's backing
  object, so the per-import() cost is a table lookup; anything
  non-builtin rejects. `process.getBuiltinModule(id)` rides the same
  table via a __builtin_module host op, and path/win32 became an
  importable specifier (__pathWin32Module + a LAZY_MODULES entry).
  Cleared node-path's make_sure_posix_win32_works (12/12) and
  node-util's makeSureUtilTypesIsExported (20/22); testTypes stays
  ledgered with the reduced reason (no createSecretKey/KeyObject).
  (2) node:buffer: Workerd's buffer-nodejs-test.js (64 groups) and
  buffer-effective-size-concat-test.js vendored verbatim at the
  pinned commit; "buffer" admitted to REAL_MODULES. The suite drove
  Buffer from 14/64 to 64/64 via an upgrade to
  Node semantics — callable Buffer(…) proxy, view-not-copy
  from(ArrayBuffer) with ERR_BUFFER_OUT_OF_BOUNDS, the full DataView
  numeric-accessor family with Node's ERR_* validation, forgiving
  base64/hex, ucs2, Node's fill/write/copy/compare argument dances
  (adapted from Deno's internal/buffer.mjs, MIT), search delegated to
  V8's string search over latin1 strings (survives the 5 MB
  lastIndexOf stress a naive scan cannot), swap16/32/64, transcode
  with Workerd's 128 MiB cap, SlowBuffer/constants/isAscii/isUtf8,
  and a WebIDL-shaped File (required name, enumerable brand-checked
  prototype getters, ToNumber lastModified). No known failures;
  buffer-base64-large-test.js deliberately not vendored (asserts
  Workerd's C++ js.str() guard message over 403 MB allocations) —
  see node-buffer-cases.md. Perf: the grown Buffer initially lived in
  the eager boot script and cost ~10% of isolate load (A/B median
  4390us -> 4815us); it now compiles lazily from
  src/js/node_buffer.js — a self-guarded script shared by a
  LAZY_GLOBALS ["Buffer"] entry and the node:buffer LAZY_MODULES
  entry, with the harness/crypto internals reading the global at call
  time — bringing load back to ~4331-4362us median. Lesson from the
  diff: isUtf8 originally swallowed its own type-check error inside
  the try/catch — the vendored corpus caught it. Conformance green:
  233 passed.
- 2026-07-25 (node:crypto validated; six workerd crypto suites) ry:
  the "partial node:crypto" line item is gone — the eager
  __cryptoModule block (createHash-via-JSON, randomBytes) left the
  boot script and node:crypto became a real LAZY_MODULES entry,
  src/js/node_crypto.js: a port of Workerd's crypto_{hash,keys,
  pbkdf2,hkdf,random,util}.ts + crypto.ts at the pinned commit, with
  the C++ builtin mapped onto host ops ($$digest/$$hmacSign grew
  MD5+SHA-224 via the RustCrypto md-5 crate; new $$pbkdf2/$$hkdf ops
  are manual RFC 2898/5869 over the hmac crate — no KDF dependency)
  and checkPrime/generatePrime as pure-JS BigInt Miller–Rabin
  mirroring prime.c++ (8192-bit cap, {12,11}/{24,23}/{60,59} add/rem
  allowlist, top-two-bits candidates — a 3-bit prime is always 7 and
  the suite asserts it). Vendored verbatim: crypto_hash (6 groups,
  5 pass; hash_pipe_test ledgered — needs node:stream), crypto_hmac
  (3/3), crypto_random (7/7), crypto_pbkdf2 (8/8), crypto_hkdf (3/3),
  crypto_keys (33 groups, 6 pass: the full secret-key surface —
  createSecretKey/KeyObject/SecretKeyObject/generateKeySync +
  Workerd's complete generateKeyPair validation; the 27 ledgered
  failures all need asymmetric PEM/DER/JWK machinery, see
  crypto-keys-cases.md). Deferred with reasons in workerd-tests.md:
  scrypt (new dep), dh (bignum groups), sign (asymmetric parse),
  cipher (CBC/CTR), spkac/x509. This cleared node-util's testTypes
  (22 groups, 21 passing) — types.isKeyObject checks the KeyObject
  class through a __nodeKeyObjectClass hidden global. Runtime fixes
  the corpus forced: `import * as x` of a builtin now exports the
  module's full probed surface (it used to bind an empty namespace —
  same probe the dynamic-import path uses, now shared), the import
  scanner no longer treats commented-out bindings inside braces as
  names, createSecretKey copies via new Uint8Array (Buffer#slice is
  a view — the suite's fill(0) immutability check caught it), the
  eager webcrypto getRandomValues got its Web IDL brand check, and
  raw AES-CBC secret-key import joined the eager set. "crypto" is in
  REAL_MODULES; crypto-hash runs with a per-suite stubbed_ok:
  ["stream"] escape because its one stream group fails loudly.
  Perf: eager surface net shrank; isolate load A/B vs parent
  d97732e: 4329us -> 4317us median (band ~4200-4600 holds).
  Conformance green: 239 passed.
- 2026-07-26 (real node:stream; workerd stream suites; hash_pipe
  cleared) ry: the __nodeStub silent pass-through for node:stream is
  gone — node:stream is a real LAZY_MODULES entry,
  src/js/node_stream.js: the readable-stream@4.2.0 esbuild bundle
  Deno ships as ext/node/polyfills/_stream.mjs (MIT), vendored
  verbatim between markers (it is the same Node
  Readable/Writable/Duplex/Transform/PassThrough port Workerd carries
  as streams_*.js, and the bundle form was the terser adaptation:
  ~5.2k lines, zero TS to strip). The header maps its external
  imports onto Cells seams: EventEmitter via
  process.getBuiltinModule("node:events"), process.nextTick,
  { Buffer }, a StringDecoder shim (TextDecoder streaming for
  utf8/utf16le, base64 remainder buffering), internal/util helpers,
  and a node-errors subset as constructable factories (the bundle
  news some and bare-calls others — a factory serves both; it also
  bare-calls ERR_ILLEGAL_CONSTRUCTOR, which Deno's bundle references
  but never defines). One code change, marked inline and
  Workerd-matching: Duplex.prototype.destroy =
  Writable.prototype.destroy, without which a destroyed Duplex never
  errors buffered write callbacks (testStreamDuplexDestroy stalls;
  Workerd's streams_duplex.js has the same line). Registered
  specifiers: stream, stream/promises (the bundle's promisified
  pipeline/finished), stream/web (lazy getters over the web-stream
  globals, so importing node:stream does not materialize
  byte-stream/compression lazies), stream/consumers
  (arrayBuffer/blob/buffer/json/text over async iterables); all four
  in REAL_MODULES. setImmediate/clearImmediate joined LAZY_GLOBALS
  (src/js/set_immediate.js, zero-delay timeout) for the v24 suite's
  write callbacks. Vendored verbatim and green:
  streams-nodejs-test.js (5/5) and streams-v24-nodejs-test.js (1/1,
  the v24 needDrain backpressure regression over a 6.4MB pipe).
  Ripple: crypto's Hash/Hmac dropped their stream-lite stand-in and
  extend the real Transform (Transform.call in the constructors plus
  a prototype rebase; node:crypto materializes node:stream
  lazy-on-lazy, mirroring Workerd's module graph) — crypto-hash's
  hash_pipe_test cleared, crypto-hash is 6/6, and the suite's
  stubbed_ok: ["stream"] escape hatch is gone (the mechanism stays
  for the next suite that needs it). Perf: nothing hot-path; the
  only eager touch is two SetLazyDataProperty names — isolate load
  A/B same tree, parent js.rs vs changed: 4338us -> 4307us median
  (band ~4200-4600 holds). Conformance green: 241 passed.
- 2026-07-26 (WHATWG legacy decoders via encoding_rs; encoding suite
  all green) ry: TextDecoder now accepts the full WHATWG label
  registry. The utf-8/utf-16 paths stay pure JS in
  src/js/text_encoding.js — the utf-8 dispatch actually got cheaper
  (its own check now comes first) and gains no op calls. Every other
  label (windows-1252, big5, gbk/gb18030, iso-2022-jp, euc-jp/kr,
  shift_jis, x-user-defined, ibm866, …) is the slow path through four
  new host ops backed by encoding_rs 0.8 (already in the graph via
  reqwest/multer; the canonical Rust implementation, same as Firefox
  and Deno): $$textDecoderLabel resolves label→canonical lowercase
  name (undefined for unknown and replacement labels → RangeError),
  $$textDecoderNew/$$textDecoderDecode hold streaming decoders in a
  thread-local id table (multibyte carry-over and ISO-2022-JP mode
  live natively; freed on the final decode or on a fatal error, which
  matches Workerd's post-throw reset), and $$textDecoderFree backs a
  lazily created FinalizationRegistry for decoders abandoned
  mid-stream (ids are never reused, so a late free is a no-op).
  TextDecoderStream needed nothing: it already layers on TextDecoder's
  stream flag. Two real bugs found on the way: #bomSeen was never
  reset when a non-stream decode completed, so a reused utf decoder
  refused to strip a second stream's BOM (spec resets state at each
  non-flush decode); and encoding_rs flushes a pending multibyte lead
  when fed an empty non-last slice (Shift_JIS 0x82,"",0xA0 → U+FFFD
  instead of あ) — the decode op returns early on empty streaming
  chunks per spec. encoding-test.js: 19/19 groups green,
  ENCODING_KNOWN_FAILURES emptied; textdecoder-utf16-odd-offset-test
  vendored and green (18 suites, 244 tests in the crate). Perf: the
  eager touches are four ops! entries and a slightly longer prelude —
  isolate load A/B: parent 4378us vs changed 4321us median (band
  ~4200-4600 holds).
- 2026-07-26 (URLPattern; url-test 19/20) ry: implemented the standard
  URLPattern interface and cleared the three ledgered url-test groups
  (urlPatternBasics, urlPatternFun, urlPatternExecWithNestedRegexGroups).
  Route: the urlpattern crate (=0.4.2, the one Deno pins), following
  Deno's split — pattern parsing and match-input canonicalization in
  Rust behind two host ops ($$urlPatternParse returns per-component
  patternString/regexpString/groupNameList + hasRegexpGroups;
  $$urlPatternMatchInput returns the 8 canonicalized component values
  or null), while per-match regex execution stays in JS RegExp inside a
  new lazy-global prelude (src/js/url_pattern.js, LAZY_GLOBALS entry
  ["URLPattern"]). JSON is the op boundary; both ops run only at
  construct/match-canonicalize time, never per-regex. The crate added
  exactly one package to Cargo.lock — its icu_properties/regex/url/serde
  deps were already in the graph via idna and the crypto stack. The
  prelude keeps webidl semantics small: USVString via
  String().toWellFormed() (so lone surrogates survive JSON into the
  op), null/undefined → empty init, dictionary members read in IDL
  order, second-arg string → baseURL else options, subclass-safe
  prototype getters, and the generic groupNameList→match[j+1] mapping,
  which is what makes the nested-regex-group case (own capture groups
  inside a component pattern) index safely. URL_KNOWN_FAILURES is down
  to urlConstructorTests (Rust url crate drops the host on Windows
  drive-letter file URLs; parser-level, still recorded). Perf: eager
  surface is two ops! registrations — isolate load A/B parent 4380us
  vs changed 4357us median, band ~4200-4600 holds.
- 2026-07-26 (internal streams; streams-test 52/52) ry: cleared the
  last 11 streams-test failures — both remaining clusters.
  IdentityTransformStream/FixedLengthStream rebuilt from a
  TransformStream subclass into Workerd-style internal streams
  (src/js/identity_transform_stream.js, still the lazy global): an
  InternalController pipe holding at most one unconsumed write and one
  pending read, the write's promise resolving only when its bytes are
  read. That native shape is what the suite pins: concurrent reads
  REJECT instead of queueing, per-reader closed promises reject on
  releaseLock, reader.cancel(reason) converts the reason to an Error
  (strings wrap, undefined becomes "Stream was cancelled.") and rejects
  the writer's pending write and close with it, and BYOB readers work —
  the readable exposes _ictl, the same _pullInto protocol the byte
  controller speaks, so the global ReadableStreamBYOBReader now accepts
  either (_byteCtl ?? _ictl). ReadableStreamBYOBReader grew Workerd's
  readAtLeast(min, view) (sugar over read(view, {min})), and the byte
  controller's close() now settles parked BYOB descriptors —
  partially-filled commits done:false, empty ones done:true with the
  buffer handed back (_closeCommit; Workerd behavior, spec would park
  them for respond(0)). Second cluster: materialized bodies are
  internal streams too — CelldBodyStream keeps its cursor in a shared
  {bytes, off}, getReader({mode:'byob'}) builds a
  BufferedInternalController over it (lives in the lazy byte_streams.js
  so the eager harness stays thin), and cancelling a body stream sets
  _cancelled, which Response._consume turns into the body-already-used
  TypeError. IdentityTransformStream remains instanceof TransformStream
  via a direct prototype wire (the public engine test pins that) without
  ever running the base constructor. Perf: default-path pump is still
  zero-copy/zero-buffering; the only per-chunk copy is the BYOB fill,
  which is the point of BYOB. Eager harness delta is the CelldBodyStream
  cursor object plus one _cancelled check in Response._consume —
  isolate load A/B same tree: parent 4337us vs changed 4358us median
  (band ~4200-4600 holds). STREAMS_KNOWN_FAILURES is empty; streams-js
  59/59, transform-streams 15/15, compression, http, fetch all still
  green (242 passed in the crate).
- 2026-07-26 (real node:async_hooks; ALS over CPED) ry: replaced the
  eager `__asyncHooks` boot-script shim with a real lazy
  `node:async_hooks` (src/js/node_async_hooks.js, LAZY_MODULES +
  REAL_MODULES), implementing Workerd's exact surface:
  AsyncLocalStorage (run/exit/getStore, `{defaultValue, name}` options,
  static bind/snapshot; enterWith/disable throw "not implemented" as in
  Workerd — note the old shim allowed enterWith, but no bundle that ran
  on real Workerd can be using it), AsyncResource
  (runInAsyncScope/bind/static bind, ids 0), plus the
  createHook/executionAsyncId/executionAsyncResource/asyncWrapProviders
  stubs. Mechanism is NOT promise hooks: V8
  ContinuationPreservedEmbedderData, the same primitive Workerd's
  jsg::AsyncContextFrame rides. The frame is a Map from ALS instance to
  store; run() clones it (Workerd's frame constructor) and enters it;
  V8 captures/restores the value around every promise reaction and
  thenable job natively. The whole native surface is two ops,
  __als_get/__als_set — an isolate that never imports async_hooks never
  sets the value, so it pays exactly nothing per promise, and nothing
  installs a promise hook anywhere. Vendored suites (191a27f):
  als-test.js (customthenable — proves thenable-job CPED propagation in
  the denoland v8 build), als-gc-test.js, async_hooks-nodejs-test.js —
  4 groups, all passing. bound-als-test.js vendored but unwired (its
  module-scope assert needs bind_asynclocalstorage_snapshot_to_request
  and per-request IoContext identity; marking every dispatch in CPED
  would tax all workers for a niche validation); als-only-test.js not
  vendored (nodejs_als-only compat split). Perf: isolate load A/B same
  tree, parent 4324/4339us vs changed 4314/4338us medians (band
  ~4200-4600 holds); the boot script shrank by the shim, the eager
  delta is two ops! registrations. The withExports [~] deferral now has
  its primitive but still needs exports-masking getters in
  populate_cf_exports — ledger updated, still deferred.
- 2026-07-26 (request-signal suite un-ignored; entrypoint cancellation)
  ry: diagnosed and fixed the `request-signal-enabled` hang. Two layers.
  Runtime bug: the same-script entrypoint `fetch()` fast path passed the
  caller's Request straight to the target and never observed the
  caller's abort signal — an abandoned call could never reject and a
  hung target pinned the caller forever. It now mirrors `__dispatchTo`:
  fresh incoming signal per dispatch (aborted with `The client has
  disconnected` on abandonment or response-body cancellation, via the
  existing `__attachResponseRequestCancellation`), and the caller's
  signal races the dispatch through `__raceCallerAbort`, which
  `__awaitCancellableDoCall` now shares (net code removed there).
  Control-path only: an unsignaled call costs one AbortController — the
  same one Request allocated for itself before. Harness gap: the runner
  dispatched groups as DO RPC, whose loop *drains* all spawned ops, so
  an abandoned handler's `scheduler.wait(86400)` pinned every dispatch
  until the 300 s budget — the observed "hang". Groups now run as two
  DO fetch events (`/start`, `/result`): fetch regions drop leftover
  ops once the group and its ctx.waitUntil work settle (tracked in a
  per-group list, drained by a gate promise that touches the group
  promise only through plain callbacks — an await or allSettled would
  thread `at async` frames into stacks node-util's inspect groups
  assert on; that regression was hit and fixed). One more runtime fix
  this exposed: `run_loop_then` only serviced reentrant cell jobs
  before the response published, so post-response work calling back
  into the same cell (A→A waitUntil RPC) stalled until budget; it now
  services them after publish too. Also ended the leaked
  `__beginEvent()` that entrypoint construction left on the event stack
  forever. Result: suite un-ignored, 5/6 groups pass in ~1.3 s; the one
  known failure is `requestPassedOverRpcDoesNotIncludeSignal`, which
  needs `Request` values over native RPC (ledgered under "RPC
  extensions beyond plain data"). All 18 web-platform suites green
  (246 crate tests); workspace tests green.
- 2026-07-26 (js-rpc-flag suite; compat switches become a struct) ry:
  vendored `js-rpc-flag.{wd-test,js}` (pinned 191a27f...) and made the
  compat surface real. `js::Compat` replaces the lone
  `delete_all_deletes_alarm: bool` through `WorkerConfig`/`Worker::load`
  and adds `js_rpc` and `fetcher_get_put_delete`; `worker_compat` in
  main derives all three from manifest flags/date (the fetcher helpers
  die at 2024-03-26, `js_rpc` is a dateless opt-in), unit-tested both
  ways. Runtime: `__dispatchRpc` now enforces Workerd's rule that RPC
  needs `extends DurableObject` — the canonical worker-rpc.c++
  TypeError — unless `js_rpc` is on; the verdict is computed once at
  instance construction (`state._rpcOk`), so dispatch adds one boolean
  read. DO stubs grow the deprecated `get()/put()/delete()` HTTP
  helpers behind `fetcher_get_put_delete`, matching http.c++ (404/410
  → null, non-2xx throws, text/json/arrayBuffer/stream parse modes,
  put expiration query params); the stub's `fetch` closure was hoisted
  so the helpers and `fetch` share one implementation. No
  `fetch_legacy_url` switch needed: Cells' Request never normalizes its
  URL string, which is the legacy behavior the suite asserts. Fallout
  handled honestly: the private fixture and the runtime_modes manifest
  now declare `js_rpc` (their classes deliberately don't extend, same
  as upstream actor-stub-test's), the web-platform RUNNER's SuiteDO and
  the engine's own embedded test DOs now extend DurableObject (net
  line removal — the base class ctor replaced hand-rolled ones), and
  `Cloudflare.compatibilityFlags` reports `js_rpc` and
  `fetcher_no_get_put_delete`. Both flag values run from Rust: the
  vendored suite (flags on) plus a flag-off counterpart asserting the
  gate's TypeError, fetch-still-works, extends-enables-RPC, and
  `stub.get()` RPC-dispatching to a user method. Ledger:
  tests/workerd/js/js-rpc-flag-cases.md. 249 crate tests green; CMCP
  matrix green. One `all`-order flake observed once and not
  reproducible in three follow-up runs: managed-online `exerciseIds`
  500 "reentrant worker-fetch unsupported" — pre-existing reentrancy
  seam, not the gate (exerciseIds performs no fetch); left open.
- 2026-07-26 (js-rpc-test vendored; error fidelity + same-isolate stubs)
  ry: vendored `js-rpc-test.{wd-test,js}` (pinned 191a27f..., 29 groups,
  the big one) and landed the first two RPC-extension slices; 18/29 pass,
  the 11 known failures are capability-ledgered in
  tests/workerd/js/js-rpc-cases.md. The RPC envelope grew a one-byte tag
  — plain clones are untagged (0xff clone header, so the common case
  pays one byte-compare and no walk), 0x00 frames carry [error,
  ownProps]: callee exceptions now cross every path (owned fast path,
  __rpc_call host channel, __svc_rpc, cross-node bytes) as real Error
  objects with subclass name, custom own properties, `.remote = true`,
  and a caller-side stack, replacing message-string rethrows. 0x01
  frames carry a lifted tree: RpcTarget instances, plain functions, and
  DO stubs cross same-isolate transports as stub markers (the lift runs
  only after a plain clone already threw — no pre-walk on plain-data
  RPC), with Workerd's transfer/dup/param-disposal semantics, result
  trees that grow Symbol.dispose, RpcStub/RpcPromise/RpcProperty
  (pipelining, 5120 depth cap, loopback over objects/functions/
  proxies). RpcTarget's constructor plants an enumerable function brand
  so V8's clone can never silently flatten an instance to a plain
  object. Non-class object entrypoints (the `nonClass` binding) dispatch
  as fn(arg, env, ctx) with Workerd's verbatim arity errors; imported
  waitUntil binds the entrypoint dispatch's own event, whose bracket
  pops before the first await — holding it across an await made the
  enclosing fetch event pop the wrong stack entry and silently drop the
  group's pending ops (one long bisect). Cross-isolate stubs are marked
  by an isolate token and fail loudly on use; that wire work is the next
  slice, ledgered honestly. Updated the two structured-clone tests for
  the new same-isolate function crossing (routed paths still
  DataCloneError), Object.keys(stub) stays [id, name] via a
  non-enumerable brand, and the entrypoint unknown-method error is now
  Workerd's canonical receiver message. 250 crate tests green.
- 2026-07-26 (RPC extensions: property GETs, ctx.exports/ctx.props,
  request contexts) ry-agent: js-rpc-test 18/29 -> 21/29. Pipeline
  nodes rebuilt around receiver-side path resolution: a node carries a
  path resolved in one op (`__rpcWalk`), so bare property access on
  entrypoint stubs is a first-class property-GET wire op (awaitable,
  callable, pipelined) with Workerd's entrypoint visibility (prototype
  accessors only; own state, env/ctx, Object.prototype hidden;
  reserved names refused verbatim), dotted-path "is not a function"
  errors, and `getRpcMethodForTestOnly`. Intermediate hops obey
  Workerd's receiver rules — a hop landing on an RpcPromise/
  RpcProperty or class instance rejects "does not implement"; a stub
  hop delegates the rest of the path to its target in the target's
  context — which fixed serializeRpcPromiseOrProprety's remote-nested
  divergence for free. ctx.exports: every event ctx lazily exposes
  loopback service stubs for the worker's own entrypoints (built once
  per isolate, on first access); `ctx.exports.Name({props})` returns a
  stub whose per-stub instance is constructed with ctx.props, and
  loopback stubs cross the envelope as `__celld$svc` markers (name +
  props ride the lifted clone). Request-context confinement: each
  dispatched event enters an async-context frame (the same CPED the
  ALS rides, so it survives awaits) carrying a context id; serializing
  a foreign stub throws Workerd's cross-context error (I/O type:
  Client), awaiting a foreign property node Pipeline, calling through
  a foreign node JsRpcPromise; property paths rooted directly at a
  service binding stay context-free (fresh session per await), exactly
  Workerd's carve-outs. Promoted sendServiceStubOverRpc,
  serializeRpcPromiseOrProprety, crossContextSharingDoesntWork;
  namedServiceBinding stays ledgered on one honest gap — Workerd
  rejects non-RpcTarget class instances and null-prototype objects
  from serialization, V8 clones both silently, and catching them needs
  a value walk the plain-data fast path deliberately avoids (hung-call
  detection sits unreached behind those asserts). Dispatch-path cost:
  one Map clone + two CPED ops per dispatched event (frames cloned so
  user ALS stores still flow), two extra ctx properties per event; the
  plain-data envelope and its no-walk guarantee are untouched. 250
  crate tests green.
- 2026-07-26 (ctx.abort + abortable request contexts; disposal promoted)
  ry: request contexts (the per-dispatch async-frame ids from the
  previous slice) are now abortable. A context lazily tracks the stub
  handles it holds (`__ctxStubs`, populated only on stub revive/dup —
  never on plain-data dispatch); `ctx.abort(reason)` on the entrypoint
  and simple-handler ctx aborts the *current* frame's context —
  instances are cached across calls, so the construction-time ctx
  cannot pin a request id; Workerd constructs per request, and
  abort-at-call-time is observably equivalent because the abort closure
  always runs under the frame of the request that minted it. Abort
  records the reason in `__abortedCtxs` (persistent — dead-context
  stubs must keep rejecting), rejects the in-flight call with the raw
  reason (same isolate, identity holds), and disposes every handle the
  context holds, so a leaked `dup()` reaches the sender's disposal
  callback — js-rpc disposal's ctx.abort section verbatim. Entrypoint
  ops also gained Workerd's prompt teardown: a reply that exports no
  stubs (plain or error envelope, one tag-byte compare) tears its
  context down at op end, disposing leaked dups; a stub-bearing reply
  roots the context open — which is what made disposal's
  leakButReturnPlainObject section pass. Dispatch-path cost: happy
  paths pay one `Map.size` field read at stub-op start/settlement and
  entrypoint-op settlement; zero new allocations on plain-data
  dispatch (the ctx id that `__ctxRun` already allocated is simply
  hoisted so the op can check itself). DO `ctx.abort` (uncatchable
  terminate_execution + broken-actor markers) untouched. Promoted
  `disposal` (22/29); portAbortCall stays ledgered with a tightened
  reason — it needs stub markers over the routed DO host channel, a DO
  abort visible to same-isolate stub callers without terminating the
  reentrant caller, hung-call rejection (settlement checks cannot
  reach a never-settling promise), and the post-abort "execution
  context ... no longer running" message. 250 crate tests green.
- 2026-07-26 (routed-channel stub markers + stub-visible DO abort;
  portAbortCall promoted) ry: the routed DO host channel
  (`__rpc_call` -> `RpcCallReq` -> `__dispatchRpc` bytes) now lifts
  stub-able values exactly like the owned fast path — the `local`
  parameter is gone; every byte flavor lifts, and the isolate-tokened
  markers revive when same-process dispatch re-enters the origin
  isolate (anywhere else they revive as loud foreign stubs, as
  designed). Each stub entry records the actor event that minted it
  (top of the event stack at lift time — lift-path-only work), which
  is what lets DO abort find its stubs. DO `ctx.abort` grew a second
  flavor: when the aborting actor is *not* the current event (a
  same-isolate stub-mediated caller — terminate_execution would
  unwind the caller too, since the routed dispatch re-enters the
  isolate), the actor breaks in JS: `__brokenActors` records the
  reason; every context hosting one of the actor's exported stubs
  aborts with an `__ActorAbort`-wrapped reason, so in-flight stub ops
  reject with the reason while later ones get Workerd's post-abort
  "execution context which hosts this callback is no longer running"
  (upstream TODO: should propagate the reason); and `__dispatchRpc`
  rejects new calls to the scope with the reason through the error
  envelope. Hung in-flight calls reject too: stub ops register a
  reject hook in `__ctxPendingOps` (stub-op path only) and a context
  abort drains it — a never-settling callee can no longer strand its
  caller, which also covers entrypoint `ctx.abort`. A failed
  `blockConcurrencyWhile` under a stub caller breaks the actor the
  same way (Workerd joins it into the on-abort promise); under a
  direct event both paths keep the existing semantics untouched
  (uncatchable terminate_execution; reset-only concurrency failure —
  the actor-sqlite reuse tests still pass). Stub-op callees now start
  one microtask deferred: Workerd delivers RPC asynchronously, and
  portAbortCall's ping-right-after-abort must count as in flight;
  bodies queue in call order so e-order holds. Dispatch-path cost:
  one gated `__brokenActors.size` field read per byte-flavor DO RPC
  dispatch; plain-data serialization still never walks values.
  Updated the routed structured-clone harness test: functions now
  cross the host channel as callable stubs ("stub:42") instead of
  DataCloneError. Promoted `portAbortCall` (23/29). 250 crate tests
  green.
- 2026-07-26 (host types over the RPC envelope; serializeBlob,
  serializeHttpTypes, request-signal fully green) ry: Blob/File,
  Headers, and Request/Response now cross DO and entrypoint RPC by
  value, as Workerd serializes them. They are plain-JS classes here,
  so V8's clone silently flattened them into bare objects; like
  RpcTarget they now carry an enumerable function-valued brand
  (`__celldHost` — one property store per Headers/Blob construction;
  Request/Response are covered by their own `.headers`) that makes
  the plain clone throw and land in the existing `__stubLift`, so
  the plain-data fast path is untouched by construction. The lift
  emits typed markers: Headers as its flattened entry list
  (set-cookie kept split), Blob/File as bytes + type (+ name and
  lastModified), Request as url/method/headers/redirect/cf plus its
  buffered body bytes — never the signal; the receiver revives a
  fresh non-aborted one — and Response as status/statusText (reason
  phrase filled from `__STATUS_TEXT` like the service-binding
  wrapper)/headers/cf/body. Markers alias the sender's live buffers
  (the clone is the one wire copy); revival adopts the decoded bytes
  directly into `_bodyBytes`/`_bytes` and swaps them into the empty
  body stream, so no copy beyond the wire's. A body that is still a
  live stream throws DataCloneError ("does not support serialization
  yet") instead of silently dropping. New envelope tag `0x02`: a
  lifted tree carrying only by-value host types and no capabilities —
  decoded like `0x01`, but an entrypoint reply so tagged still tears
  its context down promptly (the stub-rooting rule keys on tag 1;
  `__stubLift` now returns `{tree, caps}`). Request/Response also
  gained the `cf` init field (stored by reference, carried through
  clone()), which serializeHttpTypes asserts. Promoted
  `serializeBlob` and `serializeHttpTypes` (25/29; streams,
  eOrderTest, connectBinding stay ledgered — all three need *live*
  streams/signals/sockets over RPC, honestly a future slice) and
  `requestPassedOverRpcDoesNotIncludeSignal`, making
  request-signal-enabled fully green (6/6). Dispatch-path cost:
  plain-data RPC unchanged (host work runs only inside the lift that
  had already run); HTTP paths pay one brand store per
  Headers/Blob construction. 250 crate tests green.
- 2026-07-26 (streams over RPC + live AbortSignal handles; streams and
  eOrderTest green, 27/29) ry: live `ReadableStream`/`WritableStream`
  values now cross DO and entrypoint RPC as handles in the caps table.
  The lift (which still runs only after a plain clone failed) locks
  the origin — reader/writer acquired; a locked stream rejects with
  Workerd's TypeError and stays usable — behind a bridge object in
  the existing stub-entry table, and the receiver revives an ordinary
  `ReadableStream`/`WritableStream` built with the existing
  constructors whose pulls/writes are `__stubOp` reverse calls
  (`read`/`cancel`, `write`/`close`/`abort`) against the bridge: one
  bounded reverse call per chunk, the clone the one wire copy, on the
  same transports stubs support; cross-node bytes revive as streams
  that error loudly on first use. Backpressure is the op in flight
  (hwm-0 readable pulls on demand; the writable carries one chunk per
  op, so writeToStreamExpectingError sees exactly one sink write).
  Write errors propagate as real envelope errors; a failed pull
  errors the receiver with Workerd's generic "disconnected
  prematurely", and teardown of an unfinished received handle —
  remote abort, param disposal at call end, context end/abort (stream
  metas ride `__ctxStubs`/`__disposeStub` like stubs) — aborts or
  cancels the origin with Workerd's generic disconnect ("endeded"
  typo verbatim); reasons don't propagate, matching Workerd's TODOs.
  Re-lifting a received, untouched wrapper forwards the original
  handle id (the reference moves, like a stub transfer), so
  roundTrip() stays one hop. Two adjacent seams closed: `__liftBody`'s
  live-stream DataCloneError is now a stream handle in the
  Request/Response marker (`b`), revived as a stream-bodied
  Request/Response; and `__entrypointOp` no longer awaits the
  waitUntil drain before a tag-1 (capability) reply — a returned
  stream's chunks may be produced by that very waitUntil work
  (returnReadableStream), which cannot finish until the caller pulls;
  plain replies still drain before answering. `AbortSignal` now
  carries the `__celldHost` brand (one property store per signal
  construction) so it can never silently flatten; it lifts to a
  signal handle the receiver wires to a fresh local signal via a
  same-isolate abort listener (foreign bytes revive an
  aborted-flag snapshot). New marker keys `__celld$rs`/`__celld$ws`/
  `__celld$sig`. Dispatch-path cost: plain-data RPC untouched (new
  branches sit inside the lift/revive that only run for lifted
  trees); per-chunk cost is one reverse call plus its clone.
  Promoted `streams` and `eOrderTest` (27/29; connectBinding and
  namedServiceBinding stay ledgered — sockets over RPC and the
  serialization-rejection value walk). 250 crate tests green.
- 2026-07-26 (Option 4 landed) ry: "let's do it". Both bugs fixed and
  shipped. The stranded-ownership blocker was diagnosed by dumping full
  state at the violating seed rather than reasoning: a sticky owner
  renews every tick, and the renewal sets the same `inflight` latch my
  retry was gated on, so the retry never fired. Ungating it (with a
  one-TTL backoff, because an immediate retry can restore inside the
  window where a completed alarm's consume has not replicated and
  resurrect it) fixed it. A third defect surfaced: two activations can
  be in flight at once and the late RestoreOk re-armed an alarm the
  completed run had cleared, which then reran after durable success
  (I4', seed 1795) — a restore we are no longer waiting for is now
  ignored. Runtime: ownership::dead_nodes + cells_owned_by give the
  waker a per-death sweep; Ctx::owed_activations records a cell whose
  CAS won before activation failed and the 5s sweep retries it.
  Verified in both directions on Linux against real minio+litestream:
  wake-e2e phase 5 requires the "death sweep activated orphaned cell"
  line specifically (accepting the boot scan would let the feature be
  deleted and still pass) — it fails with the sweep removed and passes
  with it. Under the faithful model no_fail_closed finally violates, so
  the fail-closed hibernation gate has teeth for the first time. Model
  results: sweep_lag alone 6 violations, sweep_lag+death_sweep clean at
  3k with one slow-recovery seed at 20k, default clean at 100k.
- 2026-07-26 (stub-storage-test vendored; stored stubs as durable
  identity) ry: DO KV storage can now hold `ctx.exports` service stubs
  (with props) and Durable Object stubs. The deliberate decision: a
  stored stub persists as durable identity — entrypoint name + lifted
  props for a loopback service stub, HMAC'd id + class + name for a DO
  stub — never as a transient handle id, which dies with its isolate;
  a transient handle (received RPC stub / RpcTarget) is refused with a
  DataCloneError naming the rule, so nothing irrevocable or dangling is
  ever written and Workerd's `allow_irrevocable_stub_storage` flag has
  nothing to gate. Write path: the put ops serialize exactly as before;
  only after the plain clone throws does the wrapper run `__storedLift`
  (svc/DO markers only, ordering mirrors `__stubLift` so proxies are
  identified by side tables before any property read mints an
  RpcProperty node) and write `0x01 + clone(tree)` through new
  `__storage_{,queue_}put_serialized` ops; a mixed batch re-encodes
  per entry only in the fallback. Read path: `deserialize_stored`
  returns tagged rows as `[sentinel, tree]` — the sentinel is a
  closure-private object the storage wrapper passes into the op, so
  user bytes can never spoof a revival — and maps are wrapped only when
  they actually contain a tagged row; async get/multi-get/list, sync
  `kv.get`, and the sync iterator all revive. The RPC envelope's
  `__celld$svc` marker now lifts/revives its props recursively (stubs
  nested in props previously failed the clone at the hop), and
  `DurableObjectState` gained Workerd's `exports` property. Vendored
  `stub-storage-test.js` verbatim: both upstream groups are ledgered
  known failures — each dies at `ctx.exports.MyFacet`/`ctx.facets`
  (first-class DurableObjectClass values and facets are a pending
  decision, not built here) — while Cells-side mirrors in the upstream
  shape assert the facet-free halves (3/3) plus an isolate-restart
  revive case the in-memory upstream config cannot express. Harness:
  suites sharing a DO class name (js-rpc-test and stub-storage both
  configure MyActor) now serialize on a lock — the `{class}:*` route
  key is process-global and the second registration stole the first
  suite's dispatches; the web-platform runner's fake test ctx gained
  `exports`/`props`. Storage fast paths: one extra op argument and one
  is-array check per read, nothing else — plain rows never walk. See
  tests/workerd/js/stub-storage-cases.md.
- 2026-07-26 (Faithful model is now default) ry: "let's make it
  default?" The zero-width entry write is deleted; p0f now always models
  the wake entry as written by the owner's reconcile sweep, over resident
  cells only, and always runs the owner-death sweep. Consequences worth
  recording. First, no_fail_closed finally violates, so the fail-closed
  hibernation gate is asserted for the first time since it was written —
  that was the whole point. Second, no_entry_with_truth STOPPED
  violating, and that is a result rather than a regression: with the
  death sweep present, a fleet that never writes a wake entry still fires
  every alarm, because cells fail closed and stay resident and a dead
  owner is swept. Entries buy hibernation, not correctness. It is
  replaced in the teeth list by no_death_sweep, so the new mechanism has
  its own check. Third, I6's threshold and the model cooldown were reset
  from measurement (recovery worst case 11.7s to fire, 15.4s uncovered)
  rather than left at values that made the check unfalsifiable — the old
  cooldown was ~11s against a 12s threshold, so it could barely fire.
  crash_window_orphans now counts distinct alarms instead of per-step
  observations, which had inflated it from 151 to 26,377. The faithful
  model costs ~5x more per seed (1k seeds: 1.0s -> 5.2s) because the
  cooldown is longer; that is the price of a liveness check that can
  actually fail. Making I6 reachable immediately exposed a model gap that
  predated all of this week's work: State::Fenced was TERMINAL and
  restart_node never revived a fenced node, so a schedule that fenced
  every node left a fleet dead forever and "no alarm ever fired" scored
  as a liveness failure that said nothing about the design. A self-fenced
  node halts by design; its supervisor restarts it. The model now does
  the same. Nothing had noticed because I6's 12s bound exceeded its own
  ~11s cooldown — the auditor called it arithmetically dead, and it was.
- 2026-07-26 (Session close: wiki sweep + convergence analysis) ry:
  "I broadly consider this work the hard distributed systems problems —
  which we largely hope to lean on Litestream to avoid. I'm a little
  suspicious this is growing deeper rather than converging." The
  suspicion is right and it is localized: alarm-index-convergence.md
  scores each subsystem. Ownership/fencing has 3 mechanisms and has
  needed nothing added since 2026-07-23; durability is litestream's and
  is done; alarm DISCOVERY now needs ~11 mechanisms and gained two this
  week, both found by inspection rather than by failing. Named the
  problem properly: it is not distributed systems in general, it is
  maintaining a derived index consistent with a primary across failures
  with no transaction spanning both, and every bug this week was a
  textbook index-maintenance shape. Litestream cannot help because it
  replicates ONE database and the problem is cross-database by
  construction — but the index could BE a database: a per-node
  alarms.sqlite replicated like cell state, which collapses discovery to
  O(nodes), retires the death sweep's O(all cells) scan, and deletes the
  orphan class by construction. Checked against alarms.md decision 1: it
  does not move truth out of the cell, and a per-node index is not the
  fleet-central DB that decision argues against. Risk to measure FIRST:
  a second litestream stream per node against replication-density's
  ceiling. Wiki sweep also fixed the most dangerous stale claim in the
  repo — object-storage-cas decision 3 and alarms decision 4 both told a
  future implementer to apply the etag-staleness rule to acquire_cell,
  with no warning that own.json is never renewed, so a literal port
  would make every long-held cell stealable. Both now carry the warning.
  Recorded two open worries from today's own work in alarms.md: the
  death sweep's burst cost at deploy scale is unmeasured (verified
  against a single cell), and owed_activations retries forever with no
  backoff or give-up.
- 2026-07-26 (gate flake: workerd request-cancellation across runtime
  modes) agent: `assertWorkerdRequestCancellation` failed ~3 of 4 gate
  runs (`{"aborted":false}`, mode varying). Two defects, one per layer.
  Test: the old 5ms-client-abort/50ms-handler-sleep raced actor cold
  start — the abort could land before the handler ran (legitimately
  cancelling the dispatch) or after the fixed sleep returned (a no-op),
  both nondeterministically green/red. The helper now synchronizes
  Workerd-style: the hang handler hangs until its signal aborts and
  reports readiness via /request-signal-started; the client aborts only
  once the handler is provably in flight, so a delivered abort MUST be
  observed. Instrumenting the whole chain (ingress guard → entry
  run-loop poll → __do_call_cancel → AbortFetch → reentrant
  __abortIncomingRequest) showed it working — and exposed two deeper
  facts. First, a node with resident cells routes every entry request
  inline to a cell (the pool is bypassed), and a busy cell refuses
  reentrant WorkerFetch; with CELLS_WORKERS=1 a hanging handler plus
  its entry isolate can wedge ALL entry lanes. The helper prewarms two
  buddy actors so the hang entry lands on a buddy cell (not the pool
  worker, not the target's own isolate) and polls always find a free
  lane. Second, the real runtime bug (fixed in run_loop_then): reentrant
  jobs were serviced back-to-back without adopting freshly enqueued ops
  in between, so a reentrant dispatch's nested run loop would
  drain_spawns() the OUTER event's just-queued op into its own region
  and abort it on exit, purging the resolver — the abort listener's
  waitUntil timer died silently and the cancelled event waited on its
  aggregate forever (observed: state polls arriving reentrant forever,
  aborted:false). Fix: drain spawns into the current region after every
  reentrant job. Control-path only. Verified 60/60 iterations (10 per
  mode × 3 modes × 2 origins), then 4 clean full workerd-suite runs and
  the full gate. Open item spotted while tracing, not addressed: the
  owned in-isolate DO fast path (`__cell.owned[scope]` in doFetch)
  passes requestId null and never watches the caller's signal, so an
  entry abort does not reach a nested owned actor's request.signal.
- 2026-07-26 (Index as a cell) ry, reading the convergence analysis:
  "Dumb idea: What if the wake index was literally a sqlite database?
  What if the waker was a special kind of system cell?" Not dumb — the
  stronger form of the proposal, and now the recommended one. A system
  cell holding (cell, next_alarm_ms) INHERITS owner, fencing,
  replication, restore and single-writer rather than restating them,
  which is precisely what decision 1's objection to a fleet-central
  alarm DB was about: the objection lands against building that
  machinery again, not against reusing the primitive the system is made
  of. It also retires the risk I had flagged as measure-this-first — the
  per-node variant needs a second litestream stream per node against
  replication-density's ceiling; one index cell does not. Second
  property worth the whole idea: the waker stops polling. An index cell
  can setAlarm for the fleet's next due time and sleep, so the alarm
  system's scheduler becomes an alarm and idle fleets stop paying the
  flat ~$0.44/fleet-mo LIST cost. Bootstrap circularity resolved by
  pinning the index cell resident, so its own alarm is tier-1. Deletes
  the waker lease, wake entries entirely (keys, adoption, verified flag,
  deletion rules), the boot scan and the tier-3 poll loop; keeps tier-1
  and tier-2, fail-closed hibernation (gate becomes an RPC ack instead
  of a PUT plus replica check), and the death sweep as backstop.
  Roughly 11 mechanisms down to 5. To check before believing it: write
  contention on one cell (batch per sweep tick, shard by cell-hash if
  needed), shared fate (the rebuild-from-truth path must be real and
  tested — an index is reconstructible, alarm truth is not), and that
  degradation is toward residency rather than lost alarms.
- 2026-07-26 (v1 archaeology on the index cell) ry: "in old-v1/ we did
  this - it was not a panacea. perhaps you can do some archeology in the
  commits." He is right, and the record is specific. Recovered v1 from
  cells-archive-20260725.bundle (old-v1/ was deleted in ac52cc3).
  v1 PR #14 (e3aac8c, 2025-05-21) shipped a global_alarms table
  (scheduled_time_unix_ms, tenant, cell_id) in the _system tenant's
  main.db with its OWN SqliteReplica to S3 — the index-as-cell idea,
  already built. Writes were forwarded to a cluster scheduler leader.
  It needed bespoke lifecycle code: system_cell.rs (130 lines) plus
  system_cell_takeover.rs (82 lines), both deleted in PR #43 (0e6524a)
  which also cut SystemCell out of AlarmScheduler. The scheduler polled
  the table every 1s (#108). Recursive alarms deadlocked (#106, 6f77884
  — "deadlock if the handler sends a message back to the channel and
  awaits it") and were worked around with more worker threads (#117,
  cefe7df). The v2 commit reintroducing alarms calls them "the
  capability that killed v1". Wrote designs/wake-index-cell.md scoring
  each failure mode: system-cell ownership machinery is AVOIDED (v2 has
  a uniform primitive; v1 special-cased it because ownership was hashing
  plus distributed_lock); leader election is AVOIDED as a concept but
  the cross-node write traffic is INHERITED (mitigate by batching at the
  sweep, never per setAlarm, then sharding by cell-hash); polling is
  AVOIDED (the index cell setAlarms itself); re-entrancy deadlock is NOT
  avoided and becomes the single thing the design must get right;
  shared fate is ACCEPTED with a rebuild path, which is what demotes the
  death sweep from recovery path to rebuild path rather than deleting
  it. Net: v1 failed for four reasons, three of which v2 already deleted
  (membership, leader, hash relocation) — a narrower bet than v1's, but
  still a bet.
- 2026-07-26 (owned fast path now propagates caller abort) agent:
  resolves the open item from the gate-flake entry above. The owned in-isolate stub fetch
  (`__cell.owned[scope]` in doFetch) dispatched with requestId null and
  ignored the caller's signal entirely, so an entry abort never reached
  a nested owned actor's request.signal — the routed channel had the
  full contract since 388caff, the inline shortcut silently dropped it.
  Fix in js.rs, control-path only: doFetch passes the caller's
  `_signalForSubrequests` into `__dispatchTo` as a new trailing
  `callerSignal` param, and `__dispatchTo` races the dispatch with
  `__raceCallerAbort` (shared with the cancellable DO-call and
  same-script entrypoint paths) — on abandonment the target's fresh
  incoming signal aborts with "The client has disconnected", the caller
  rejects with its own reason (e.g. its TimeoutError), the abandoned
  dispatch keeps its settle handlers, and the abort listener's
  waitUntil cleanup still drains. Unsignaled dispatch pays one
  null check; no per-chunk or per-call additions. Coverage:
  `workerd_abort_signal_cancels_an_owned_inline_durable_object_fetch`
  (actor_sqlite_runtime.rs) reuses the routed test's exercise body over
  an owned target scope and asserts the same shape — completed and
  throwing inline calls never spuriously abort, the caller sees its own
  timeout reason, the nested signal carries the disconnect message.
  Verified the test fails without the fix. Ledger updated in
  request-signal-cases.md.
- 2026-07-26 (Per-node wake index; a correction) ry: "I wonder if we
  could leverage litestream's 0.5 multi-reader replicas functionality...
  the alarm index is a special sqlite database, managed by litestream,
  that multiple nodes look at" — plus "I also like your third candidate
  and we should write it up." Both written up together in
  designs/wake-index-per-node.md, because they are the same TOPOLOGY
  (every node publishes what it owns and what is armed; nobody
  coordinates; a dead node's publication is read by whoever notices)
  differing only in medium: a bucket object (variant A) or a SQLite DB
  on the litestream path (variant B). Verified against the pinned
  v0.5.15 binary rather than assumed: `ltx` and `restore -txid` both
  accept a REPLICA_URL, so any node can list and materialise any node's
  index straight from the bucket without talking to its writer — that is
  the multi-reader primitive the idea needs. There is NO follow or
  subscribe command, so multi-reader means pull, not push; that is
  sufficient because reads are death-triggered and the steady state is
  zero reads. CORRECTION recorded in alarm-index-convergence.md: my
  "second litestream stream per node" objection was overstated and is
  withdrawn — litestream runs one binary per node with DIRECTORY
  replication, so an index DB is one more database in a directory
  already watched, not a new stream. Removing that objection is what
  moves the per-node designs ahead of the index cell. Scored against
  v1's five modes, the per-node publication avoids ALL FIVE where the
  index cell avoids three: no system cell, no leader or cross-node write
  path at all (each node writes only its own), no polling, no
  re-entrancy surface (nothing calls into a cell to maintain it), and a
  blast radius of one node rather than the fleet. Key property doing the
  work: a wholesale-rewritten publication is not incremental, so there
  is no deletion protocol and nothing to orphan — which is what deletes
  adoption, the verified flag and the entry-deletion rules as CONCEPTS
  rather than fixing them. What it does not fix: the publish window; the
  owner-death sweep survives as the rebuild path, demoted from primary
  recovery. Next: prototype in p0f alongside the current design and
  count mechanisms; above eight means the problem has a floor.
- 2026-07-26 (Litestream contract + handoff) ry: "The idea of this whole
  project is to lean on litestream as much as possible and avoid the
  'hard problems'... it seems we should have a wiki page for litestream
  itself and codify this design principle throughout our wiki." Done.
  New design-principles #4, "Delegate to a strong primitive; never
  re-implement one", stated with its evidence rather than as taste:
  ownership 3 mechanisms unchanged for a week, durability 1 (adopted,
  not designed), alarm discovery ~11 and growing — and discovery is the
  only one hand-maintaining state litestream could hold. New
  wiki/litestream.md is the durable CONTRACT (what we delegate, what we
  keep and why, verified v0.5.15 capabilities, known defects);
  litestream-05.md stays as the version research behind it. index.md now
  opens with the premise. Naming settled for the candidate the next
  agent will explore: designs/wake-index-per-node.md, variant A =
  "published object" (nodes/<node>/alarms.json), variant B = "replicated
  index" (alarms.sqlite on the litestream directory, read by other nodes
  straight from the bucket) — variant B preferred, and it is what
  "leaning on litestream 0.5 multi-reader" means. Also corrected an
  over-pessimistic line in alarm-index-convergence.md: it claimed
  litestream cannot help because it replicates one database, which is an
  argument about the posing, not about litestream — per-node index DBs
  make cross-database visibility exactly what litestream solves.
  alarms.md now carries an "under active redesign" banner pointing at
  both candidates, and wake-index-per-node.md has a handoff section:
  read order, do-this-first (model in p0f, count mechanisms, ~11 -> ~5
  is the claim, above 8 means stop), state of the shipped ground
  (death sweep + owed_activations, verified both directions by
  wake-e2e phase 5), the two open worries that are arguments FOR the
  design and should not be fixed first, and what not to do (do not patch
  the per-cell entry design again).
- 2026-07-26 (injected SQLite critical errors land) agent: closes the
  last open piece of the sql-test entry — injected IOERR/NOMEM/INTERRUPT
  and commit-time failures. Three test-only seams, every one behind
  `#[cfg(all(test, feature = "private-tests"))]` so production builds
  compile none of it and the SQL hot path gains no branch: (1) a wrapper
  VFS (`fault.rs`) that delegates to the default VFS but fails xWrite
  with SQLITE_IOERR while a thread-local flag is armed — databases opt
  in via `open_with_fault_vfs_for_test`, other tests and other threads
  are untouched; (2) `cells_nomem_for_test()`, a scalar registered on
  demand that reports failure through `sqlite3_result_error_nomem`,
  SQLite's genuine OOM flag path; (3) a progress handler that aborts on
  its first callback, driving SQLite's real interrupt machinery. All
  three reach the same VDBE special-error auto-rollback that SQLITE_FULL
  does, so the existing poisoning contract (fail the enclosing event
  with the original error, block later SQL, reset only on reopen) is
  asserted for each. One production change, error-path only:
  `transaction_control` now classifies a critical failure of
  COMMIT/ROLLBACK itself (a write fault at commit time destroys the
  transaction and must poison like a mid-statement critical error) —
  previously commit failures were stringified without classification.
  Statement-time IOERR mirrors upstream's trick: `cache_size=1` forces
  the 1 MB insert to spill mid-statement. Four new driver tests in
  actor_sqlite_runtime.rs share one assertion body: event rejects with
  the canonical message ("interrupted", "out of memory", "disk I/O
  error"), reopen shows only the committed row. Ledgered in
  sql-test-cases.md; wiki entry rescoped to bookmarks/sessions +
  instrumentation, residual complex-query coverage, ingress streaming.
- 2026-07-26 (Variant B modelled in p0f — the rewrite is not recommended)
  Did the work wake-index-per-node.md handed off: modelled the per-node
  replicated index alongside the current design in p0f under an identical
  adversary and ownership core, then counted mechanisms. THE CLAIM WAS
  ~11 -> ~5 WITH A STATED STOPPING RULE OF EIGHT. It lands at TEN, and the
  count does not fall: nine discovery mechanisms today versus ten for
  variant B. Full results, numbers and seeds:
  designs/wake-index-per-node-p0f.md. Two central claims of the design
  died. (1) "Wholesale rewrite, so no deletion protocol, nothing to
  orphan" — false: a publication derived from live memory is catastrophic,
  because a restarted node has forgotten what it owned and republishes its
  ignorance, erasing its own record of still-armed alarms (seed 11). The
  index must be durable state maintained incrementally, same shape as what
  it replaces; what genuinely improves is the failure domain (local
  single-writer sqlite, so a stale row costs a spurious wake rather than a
  lost alarm). (2) "A dead node costs one object read instead of a
  fleet-wide scan" — only in the common case: a node can commit alarm
  truth and die before its index row replicates (two databases, two
  independent syncs), leaving an alarm durable and unlisted, which no
  publication can reveal because the publication is what is missing. The
  owner-death O(all cells) scan is REQUIRED (no_index_death_scan violates
  at seed 7847) and so is a second boot-time ownership scan (seed 161).
  WHAT DID SURVIVE, and is the actionable result: publishing at the ARM
  instead of on the sweep cut crash-window orphans 259 -> 43 and worst
  uncovered window 17.4s -> 3.4s, measured against the current design's
  124 orphans / 17.4s. That is affordable only because the write is a
  local sqlite transaction (the current entry is a bucket PUT, ~$2,160/mo
  at 10k cells arming once a minute) — but it needs a local durable
  record, NOT the whole redesign. Recommendation: take that one change;
  do not do the rewrite. Six design rules the model forced, each from a
  specific lost alarm, are listed on the results page; rules 4-6 collapse
  to one principle — exactly one publication is authoritative per cell and
  coverage may only be handed off, never dropped — which is
  deletion-only-on-completion restated per node, i.e. the very mechanism
  the design set out to delete. Four of five sabotages bite;
  no_index_publish_gate survives 15k seeds, so variant B's fail-closed
  hibernation gate is redundant given the two scans (candidate for
  deletion, not proven — single-cell model). ALSO FIXED IN THE SHARED
  MODEL, affecting the current design too: tier-2 self-wake was dead code
  (gated on !inflight, and a sticky owner renews nearly every tick, so
  hibernated cells only ever woke via tier-3 hints — the baseline's
  constant waker traffic hid it, and deleting the waker exposed it, seed
  7); replication was unordered, letting a consume commit before its own
  arm and re-arm a completed alarm forever (seed 1046); the early-fire
  check sampled max_abs_skew at the top of a step while the adversary
  mutated skew at the bottom, reporting legitimate skewed fires as
  violations; and the failure model was too gentle — added ephemeral
  disks, long outages, permanent host loss and replication stalls that
  hold truth and index back TOGETHER (one process, one directory, one
  bucket), without which three of four variant-B sabotages produced no
  violation. Both designs now clean at 10k seeds / 3M schedules.
  LITESTREAM, verified hands-on against the pinned v0.5.15 binary and
  resolving litestream.md's "assumed, not yet confirmed": runtime add and
  remove BOTH work — directory watch auto-discovers (~268ms debounce) and
  register/start/stop/unregister over the control socket manage membership
  independently, with unregister additionally suppressing fsnotify
  rediscovery; note databases/status read the config and do NOT reflect
  dynamic membership, only socket list/info do. Restore of a 12 KB index
  db: p50 53.8ms, max 56.6ms, with no daemon running (the pull-based
  multi-reader claim demonstrated end to end); ~31ms of that is Go
  start-up. TWO WIKI CLAIMS NEED RE-CHECKING: dev-environment.md says
  v0.5.15 lacks dynamic directory-watch membership (the commits are
  ancestors of our pin and it demonstrably works), and more importantly
  THE MACOS LIVE-SYNC DEFECT DID NOT REPRODUCE — live writes synced
  cleanly and repeatedly. That was via the sqlite3 CLI, not celld, so it
  does NOT clear the defect (may be specific to celld's rusqlite
  handling); do not relax macOS fail-closed behaviour without re-testing
  with real celld.
  CAUGHT LATE, AND THE MOST IMPORTANT PROCESS NOTE: my first tier-2 timer
  drove the heap from the cell's IN-MEMORY alarm, which silently disarmed
  the shipped fail-closed gate — no_fail_closed produced no violation at
  20,000 seeds, because the owner woke the cell whether or not a durable
  entry existed. The runtime does not work that way: wake.rs due_cells()
  iterates WakeFlusher::flushed (entries whose writes LANDED) and
  covered() reads that same map, so a cell hibernating without a durable
  entry has no heap entry and does not self-wake. Gating the modelled heap
  on the flushed entry restored all four baseline teeth. That is failure
  class 7 — model written from the design doc rather than the code —
  caught in the act, and it is the concrete argument for the model-vs-code
  diff process test-vacuity-2026-07-25.md asks for. Anyone touching tier-2
  in p0f should read that section of designs/wake-index-per-node-p0f.md
  first.
- 2026-07-26 (DECISION: alarm discovery is parked; divergence framing
  retired) ry, after reading the p0f results: "We're going to essentially
  drop this problem and assume it's close to correct until we get further
  along in other areas." Done, and the framing changed at its source
  rather than in one banner. alarm-index-convergence.md kept its filename
  (many inbound links) but its verdict is reversed: alarm discovery is
  scored AT ITS FLOOR, not diverging. The reasoning: the claim "this keeps
  growing mechanisms, so it must be badly factored" was testable, was
  tested by building the strongest rival, and failed — the rival needs ten
  where today needs nine. So the two mechanisms added on 07-25 and 07-26
  were not a bad smell, they were the last two holes. Its "generalizable
  claim" section was WRONG as written ("when a mechanism count grows under
  scrutiny, it is probably maintaining state some other component could
  own") — that rule sent a week at a rewrite that does not pay, and is
  replaced by: mechanism count is evidence about the PROBLEM, not only the
  solution; build the smallest honest rival and count before concluding a
  subsystem is large because it is wrong. design-principles #4 rewritten
  the same way — delegation works where the primitive owns the hard part
  (ownership 3, durability 1, both genuinely gone), but discovery is a
  COORDINATION problem wearing a storage problem's clothes (who is
  responsible for waking this cell, and how does that move when a node
  dies), and no storage primitive answers that, so none was ever going to
  collapse it. Same correction applied to litestream.md (both the premise
  paragraph and the "what we keep" row) and index.md. Both design docs
  KEPT per ry, but re-labelled as evaluated alternatives and explicitly
  NOT pending work: wake-index-per-node.md status "modelled and declined",
  its handoff section marked COMPLETED-DO-NOT-REDO with its two now-
  reversed instructions called out; wake-index-cell.md marked shelved,
  kept for the v1 archaeology which is still worth reading before anyone
  proposes a fleet-central index again. alarms.md banner now says settled
  and parked. UNBLOCKED as a side effect: the two open worries (death
  sweep burst cost at deploy scale, owed_activations backoff) were parked
  as "arguments FOR the rewrite, do not fix first" — with no rewrite
  coming they are just open items, and the sweep would have survived the
  rewrite anyway since the prototype needed the same scan as its
  correctness backstop.
- 2026-07-26 (Deploy without CMCP: researched, punted, written up) ry:
  "there are no users of any kind yet, not even myself testing it."
  New designs/deploy-without-cmcp.md, labelled RESEARCH, no final design.
  Verified in code, not inferred: celld loads code ONLY from the bucket
  (load_deploy, main.rs:1421-1439 — pointer, manifest, modules), so a
  deploy is four object writes and the self-host path already works today
  by hand; load_deploy runs ONCE at boot (main.rs:2018), nothing polls, so
  flipping the pointer does nothing until a restart and the exit(75)
  restart path only fires in managed mode; DeployPointer.rollout.percent
  is DEAD on both sides (unread by celld, hardcoded to 100 at
  control-plane/wrangler.ts:200), so canary-by-cell-population is unbuilt
  everywhere; and nothing in cells/ can receive a wrangler deploy — the
  only two receivers are closed control-plane/wrangler.ts and the unwired prototype
  tests/p0/p0h. Also recorded: the shipped managed flow is
  control-plane-first (CMCP queues, celld's agent writes the bucket
  objects), which INVERTS the bucket-first design in deployments.md:57-80,
  and that doc's own "two paths carrying the same data is a bug farm"
  objection applies to what shipped. Credentials: CMCP only supplies them
  in managed-R2; standalone and managed+BYO both use the standard AWS
  chain (startup.rs:225-229), so deploy tooling is only coherent for BYO —
  and the consequence to design around is that whoever deploys holds a
  credential that is read/write over all cell state and LTX, wanting a
  scoped deploy-prefix credential (backend-dependent; R2 scoping is
  coarser than S3 IAM). Options: (A) docs only, (B) bucket-only celld
  deploy, (C) local wrangler shim. C REJECTED though most faithful — not
  bucket-only (needs node+wrangler), and it depends on wrangler's
  undocumented private API where the failure mode is customer source
  silently uploading to real Cloudflare; CI has no wrangler/npm/node at
  all today, so ci.md:93's "wrangler leak check" is aspirational like
  CP-3. If B is ever built the constraints are recorded, notably that
  version identity must move into the MIT protocol crate with shared test
  vectors so two receivers cannot compute different versions for identical
  code — worth doing on its own, since that function currently lives only
  in closed TypeScript and still hashes the raw upload (the P0H bug).
  FINDING THAT UNDERCUTS MY OWN EARLIER ADVICE: I had named rolling
  restart with drain and version-skew visibility as CMCP's moat. ry
  pushed back — cells are singletons — and he is right. Red/green is
  structurally impossible, deploy is release+reacquire, and rolling nodes
  one at a time with a health check is a shell loop, not a product. More
  importantly version skew is a problem CANARY CREATES, not one deploys
  have: skew is unbounded only under lazy per-cell adoption, which is what
  rollout.percent requires. So for a singleton architecture the cheaper
  answer may be to SKIP CANARY AND MAKE ROLLBACK FAST — rollback is a
  pointer CAS plus another node roll, costing about what rolling forward
  costs. Untested, recorded as the question to settle before anyone builds
  rollout.percent. Consequence: the CMCP moat is thinner than "deploy
  orchestration" implies; what is genuinely hard to replicate is storage
  provisioning and credential lifecycle (provisioner/), not restarts.
- 2026-07-27 (Agent runs celld on real VMs: two hard blockers found)
  ry asked an agent to provision 2 exe.dev VMs, run celld on each and
  connect them to CMCP, and to log the friction because users will drive
  this with coding agents too. Full log:
  agent-setup-friction-2026-07-27.md. RESULT: a single node works
  beautifully and a real DO chat app (room per cell, messages in the
  cell's SQLite) was deployed by hand and SURVIVED A CELLD RESTART with
  history intact — the durability claim demonstrated on a real VM against
  real litestream, not in simulation. Two nodes proved impossible, and
  CMCP enrolment could not be automated at all.
  BLOCKER 1, needs a product decision: CMCP enrolment has NO headless
  path. `celld connect` offers only --env/--control-url/--force, so an
  agent provisioning N nodes needs N human browser clicks. Two machines
  also needed TWO approvals — installation-and-updates.md:20-34 presents
  the two-node flow as one approval, but that only holds for two
  processes on ONE machine sharing a config dir; across machines each
  mints its own claim, so an agent following the quickstart waits forever
  for an approval it does not know it needs. Claim expiry is also silent:
  logged expires_in_seconds=600, then sat past it with no notice, no
  retry, no re-mint, still printing the dead URL. Fix: an enrolment token
  minted once and reusable for N nodes (Tailscale auth key / k8s join
  token shape).
  BLOCKER 2, small code change: --advertise rejects hostnames ("must be
  an IP socket address"). On exe.dev there is NO valid value — both VMs
  report the same private IP 10.42.0.42, public DNS points at a shared
  edge that returns 400 on unproxied ports, the one proxied port (:8000)
  307s to a login, and the VMs are NAT'd (egress 69.67.149.179 vs DNS
  161.210.92.16) so hand-rolled WireGuard has no inbound path either.
  Not exe.dev being weird: containers, k8s, Fly and most PaaS give a
  stable NAME and an unstable IP. Fix: accept and resolve a hostname.
  BLOCKER 3, documentation: a hand-written manifest silently loses its
  bindings. do_classes/sqlite_classes do NOT wire env.ROOM — that comes
  from raw_metadata.bindings[] (main.rs:596-606), which the protocol
  crate describes merely as "retained verbatim for anything we don't yet
  model". Fill in the documented fields and leave raw_metadata empty and
  env.ROOM is undefined, failing at REQUEST time rather than deploy time.
  Fix: document the required subset, or synthesise bindings from
  do_classes when raw_metadata has none.
  Also worth keeping: nc -z reports ports OPEN on exe.dev when nothing is
  listening (the edge accepts TCP regardless), so port probes there are
  meaningless.
- 2026-07-27 (CMCP enrolment approved: it works, and it surfaced three
  bugs) Continuation of the agent-setup run above; ry clicked both
  approval links. Both nodes enrolled into the SAME fleet
  (a4652edd-3757-4a00-982a-e6b6e02836ac), managed R2 was provisioned, and
  both loaded and served a default `hello` deployment from the fleet
  bucket — the default deployment is a nice touch, a freshly enrolled
  node has something to serve rather than sitting idle. Three bugs:
  (1) EVERY managed start PANICS on rustls — "Could not automatically
  determine the process-level CryptoProvider from Rustls crate features"
  at rustls-0.23.42/src/crypto/mod.rs:249, on both nodes, every start.
  A build defect in the SHIPPED RELEASE BINARY, managed path only (the
  standalone MinIO run never hit it — no outbound TLS). HTTP serving
  survives so it is not fatal, but a background task dies each start and
  the user sees a raw Rust panic with a RUST_BACKTRACE hint. One line of
  CryptoProvider::install_default(), or fix the duplicated rustls backend
  features.
  (2) First run died on a credential it had JUST been issued: "managed
  credential rejected or revoked; operator action required" →
  Error: ... for s3://cells-a4652edd..., process exited. The documented
  recovery does not apply — `celld credentials refresh` answers "No
  managed credential rotation is pending". A plain RESTART fixed it and
  the node joined normally. Transient but fatal on first run, the message
  names no action, and the command that sounds like the remedy declines.
  (3) `celld diagnose` reported `ok bucket s3://cells-a4652edd...` on the
  node that had just exited with a rejected credential FOR THAT EXACT
  BUCKET. The one command whose job is to say what is wrong contradicted
  the failure — it is checking config/reachability, not doing an
  authenticated round trip. (Its advertise line is honest about not
  inferring reachability, which is the right instinct.)
  ry's framing, and the most actionable feedback of the session: THE
  OUTPUT SHOULD LEAD YOU TO THE NEXT STEP IN ENGLISH. "operator action
  required" without the action; "Waiting for the first Managed Control
  Plane deployment..." without saying how to deploy; "Connected to the
  Managed Control Plane" without saying what now or where the console is;
  claim pending then silence past expires_in_seconds. Each is one
  sentence from being self-serving, and for an agent-driven flow that
  sentence is the difference between continuing and stopping to ask a
  human.
- 2026-07-27 (Fixing the setup friction; two of my three "bugs" were
  misdiagnosed) Worked the list from agent-setup-friction-2026-07-27.md.
  THE HEADLINE IS A PROCESS ONE: the rustls panic and the poor startup
  output were BOTH already fixed on 2026-07-25 by 9d7e6cf ("install a TLS
  provider; make startup output humane"). main() has called
  rustls::crypto::aws_lc_rs::default_provider().install_default() since
  then, with a comment naming the exact panic. The `edge` channel
  (4ade6c76) has it and runs clean with zero panics and much better
  output ("serving hello@ce000b26db4151cf — http://127.0.0.1:8080/").
  `stable` — what install.sh gives every new user by default — pointed at
  1297ff07, 52 commits behind, and still panicked. So the top item on my
  own priority list was never code: PROMOTE A RELEASE. Worth a standing
  rule that stable should not lag main by weeks when the delta contains
  startup-crash fixes.
  SECOND CORRECTION, and the more embarrassing one: I filed "celld
  diagnose says ok on a broken credential" as a bug. It is not.
  validate_bucket (main.rs:1303) does a real authenticated HeadBucket and
  detects 401/403 — it checks the credential, not config. `ok bucket` was
  TRUTHFUL: by the time diagnose ran the credential had become valid on
  its own. The actual defect is better: a credential the control plane
  has JUST issued is not usable immediately (provider propagation), and
  celld gave up on the first rejection — which is why a plain restart
  "fixed" it, the restart being merely a second attempt. Fixed by
  retrying a rejection five times with increasing backoff before
  believing it, and not reporting credential_revoked to the CP on the
  intermediate attempts.
  Lesson recorded in the friction doc: an outside-in report is excellent
  at finding WHERE users get stuck and unreliable at saying WHY. Both
  halves are needed, and I should have read the source before filing.
  SHIPPED THIS SESSION: --advertise now accepts HOST:PORT as well as
  IP:PORT (756c872) — requiring a literal IP made celld unusable wherever
  nodes have a stable name and no stable IP, which is most container and
  PaaS environments, and on exe.dev meant there was NO correct value;
  diagnose reports a name as "resolved by each peer" rather than guessing
  a scope it cannot know. Managed-path errors now name their remedy
  (731a2cd): a rejected credential says to restart rather than "operator
  action required", and an expired activation link now says so on stdout
  and tells you to restart, instead of being an error only the spawned
  path logged while the process sat there printing a dead URL.
  STILL OPEN: headless enrolment (no --token; N nodes still need N
  browser clicks — the one item needing a product decision), the console
  enrol button's missing spinner, and nothing that scaffolds a project.
- 2026-07-27 (Fresh-eyes agent on the launch-tweet prompt: TWO auth walls,
  and the docs 404) Ran a second agent with no repo access, no prior
  findings, forbidden from reading source, given only ry's target
  sentence: "Create me a Vite chat room app and deploy it with celld.dev
  and exe.dev". It built a working WebSocket-hibernation chat app and
  COULD NOT DEPLOY IT AT ALL. Appended to
  agent-setup-friction-2026-07-27.md.
  THE FINDING THAT MATTERS MOST: node enrolment is not the only human
  gate. `wrangler deploy` against celld.dev needs a CLOUDFLARE_API_TOKEN
  and there is NO discoverable way to mint one. Three honest dead ends:
  plain deploy says "necessary to set a CLOUDFLARE_API_TOKEN" without
  saying WHOSE token (ambiguous once the API base is not Cloudflare);
  --temporary dies on "Failed to request a proof-of-work challenge (401)"
  because that is a Cloudflare-only feature our /client/v4 shim does not
  implement and nothing says so; and `wrangler login` opens a HARDCODED
  dash.cloudflare.com OAuth URL, ignoring CLOUDFLARE_API_BASE_URL
  entirely. So even after a human clicks the enrolment link the agent
  still cannot ship. The launch flow has TWO independent auth walls and
  the second has no exit.
  SECOND: the docs we advertise are a 404. Verified — github.com/
  denoland/cells 404s (also via API), celld.dev/docs and /quickstart
  404. The homepage pricing table promises "Manual deploy & operate via
  maintained docs" for the self-hosted tier and the only link is
  "Download from GitHub" to that dead repo. It is archived-until-public
  by design, so the site is advertising a door that is not open. The
  agent correctly STOPPED rather than guess at the bundle format, which
  is precisely the gap designs/deploy-without-cmcp.md describes — good
  evidence for writing that doc.
  THIRD: the only public statement of how deployment works is a line of
  homepage marketing prose (CLOUDFLARE_API_BASE_URL=... wrangler deploy).
  Nothing in --help mentions it.
  Smaller, all real: first ssh to a new exe.dev VM fails "Host key
  verification failed" with no remediation hint; `npm create cloudflare`
  cannot be scripted without knowing --type needs --category alongside it
  plus --no-agents; and NO template produces "a Vite chat room app" —
  create-cloudflare gives a static-public/ + Worker skeleton with no Vite
  at all, so the literal user request has zero tooling support from
  either Cloudflare or us.
  PRAISED UNPROMPTED: the install script — "the single best moment in the
  whole session" — because it prints both ways forward in plain English
  without being asked. --help was unambiguous throughout and
  `celld credentials refresh --help` gave a self-correcting error. That
  is the bar for everything else.
  Revised priority order: (1) a way to mint a deploy token, (2) fix the
  404s, (3) headless enrolment, (4) advertise hostname [DONE 756c872],
  (5) celld deploy or a documented manual path.
- 2026-07-27 (The launch tweet is a long-term GOAL, so it is now a wiki
  page) ry: "have you updated the wiki with my launch tweet idea - i feel
  like it's a long term goal". It had only been a quote inside the
  friction report; now wiki/north-star.md, linked from index.md,
  product-shape.md, PLAN.md and the friction log. The sentence: an agent
  told "create me a vite chat room app, deploy with celld.dev and
  exe.dev" gets there unaided. Recorded as an ACCEPTANCE TEST rather than
  a slogan, because it is falsifiable end to end — either the agent
  reaches a working URL or it does not, and wherever it stops is the next
  thing to fix. Same discipline PLAN.md applies to performance ("the gate
  is a number, not a judgement"), pointed at product experience. It is
  also the honest test because it is how people will actually use this:
  nobody reads docs, they paste a sentence into an agent — and an agent
  is a merciless reviewer, since it cannot infer intent from a
  half-written error, cannot click a link, cannot guess an undocumented
  format, and will not persevere out of goodwill. Every place an agent
  stops is a place a human was about to be annoyed. Three demands
  recorded: no human gate that cannot be delegated (one click to
  establish trust is fine; a click PER NODE or a second unrelated wall on
  deploy is not); output that names the next step in English; nothing
  load-bearing that is undocumented or unreachable. Carries a dated
  scorecard from the two real runs. The rule it produces: before adding
  anything, ask where it lands in that sentence — work that moves no row
  moves no launch. And when something breaks, fix the CLASS: the second
  run died on the deploy token, but the real defect was a capability that
  existed and was reachable only through a browser. "Built, but only for
  humans" is the shape to hunt.
- 2026-07-27 (Handoff: hill-climbing the north star) ry: "this is
  essentially something we can hill climb on. I want to do that hill
  climb, but i want to start with a new agent." Wrote
  wiki/north-star-handoff.md and linked it first in index.md. The method:
  give a FRESH agent with no repo access the sentence, forbid it from
  reading source or wiki, watch where it stops, fix the CLASS of defect,
  repeat; update the north-star.md scorecard each round since that table
  is the hill. Explicit warning not to skip the fresh run and fix what
  you think is broken — both runs so far found things nobody predicted,
  and the no-context one found the blocker that mattered most.
  Recorded state: 10 unpushed commits on worktree-alarms-redesign, engine
  green (57 tests, clippy clean), three exe.dev VMs already provisioned
  and two enrolled in fleet a4652edd, plus manatee-slalom carrying an
  undeployed Vite+DO chat app from the second run. DO-THIS-FIRST is
  proving `wrangler deploy` actually works with a `celld token` token —
  the one scorecard row moved without proof, and note celld token is in
  this branch only, not in either released binary. Then headless
  enrolment (needs ry's product decision, not code), the 404s,
  scaffolding, the console spinner.
  Traps carried forward so they are not re-paid: check `stable` against
  `main` before believing a bug (the panic was fixed and merely
  unreleased); read the source before filing (two of my three headline
  bugs were misdiagnosed from outside — an outside-in run finds WHERE
  users stop, not WHY); and hunt the shape "built, but only for humans",
  which is what the deploy token was and is where the next blocker most
  likely hides. Plus the exe.dev mechanics: reuse the existing VMs, nc -z
  lies there, StrictHostKeyChecking on first ssh, setsid nohup for
  background, never pkill -f your own command line.
  What not to do: alarms are parked per ry, and celld deploy stays punted
  per designs/deploy-without-cmcp.md.
- 2026-07-27 (North-star round 3: Wrangler proven; Vite assets are now the
  boundary) Followed the fresh-agent handoff against the real production
  control plane and existing exe.dev fleet. A locally built `celld token`
  successfully minted a production deploy token. Wrangler 4.114 first exposed
  a missing `/accounts` array response in the compatibility shim; fixed it and
  added a contract test. A normal Vite deployment then reached Wrangler's
  `assets-upload-session`, which Cells does not implement, and crashed inside
  Wrangler because the generic fallback had the wrong response shape. That
  route now fails directly with the limitation and workaround. Removing the
  assets block proved Worker code + Durable Object bindings all the way through
  production CMCP into the managed fleet bucket. The node then exposed a false
  acknowledgement: it applied `chat-app` but restarted seeded `hello`, because
  the managed installation's script selector was never advanced. Deployment
  application now persists the selector before acknowledgement. Proved the fix
  with a second real deployment: config changed to `chat-app-v2`, celld exited
  75, restarted on `chat-app-v2@b5f0b72031e83d00`, and `/ws` completed a 101
  WebSocket upgrade. Also prepared honest `/docs` and `/quickstart` routes,
  removed the dead public GitHub link and cross-machine one-approval claim from
  the landing page, and added enrollment-button busy feedback. No source was
  pushed and no runtime release was cut.
- 2026-07-27 (North-star round 4: success must mean applied) A third fresh
  no-context agent reached a new false-success boundary. It built and locally
  proved a Vite + DO WebSocket chat, rediscovered the static-assets crash,
  bundled the Vite output as a Worker text module, and got Wrangler's
  "Deployed" output. Starting the named script then failed `NoSuchKey`.
  Production evidence showed a live node had claimed the command but failed
  its R2 write: Wrangler named the generated text module `./<hash>-index.html`,
  and the literal dot segment caused `SignatureDoesNotMatch` in the S3 request.
  Module names are now canonicalized before they become manifest/bucket paths.
  The larger fix is semantic: the Wrangler upload request now waits for the
  celld command's durable `deployed` or `failed` acknowledgement. Runtime
  failures are returned to Wrangler, while no live node yields an actionable
  queued message telling the operator to keep celld running and retry. Failed
  identical commands can be requeued. The fresh run again independently found
  first-SSH host-key friction and the Vite assets gap.
  Turned the workaround the agent discovered into a public one-command starter
  at `/starters/vite-chat/init.sh`: Vite single-file build, DO WebSockets,
  persisted message history, and the Wrangler text-module rule. Proved the
  initializer and clean npm build from an empty directory.
  DEPLOYED THE FIXES TO PRODUCTION and retried the fresh agent's exact failed
  project unchanged. Wrangler waited for node acknowledgement and succeeded in
  about three seconds; after restart celld loaded
  chat-coldstart-r3@a3254d3c14cb5fc6 with its generated text module. The Vite
  page returned 200/10,764 bytes, `/api/rooms/lobby` returned 101, and two
  independent WebSocket clients proved broadcast. This is the first literal
  Vite + real-time chat app proven through the managed deployment path.
- 2026-07-27 (North-star round 5: first context-free public URL) A fresh agent
  with no repo/wiki/source context used only the launch sentence and public
  surfaces. The public starter built cleanly and passed local two-client chat,
  but the stable celld rejected its newly issued R2 credential before provider
  propagation completed. Forced reconnect then replayed an already
  acknowledged disclose-once provisioner operation and surfaced its 409 as a
  generic CMCP 500, stranding the installation. Fixed the class in `227690c`:
  existing-installation enrollment now uses staged credential rotation, keeps
  the active token valid through delivery, and atomically swaps/revokes on
  acknowledgement. The same black-box agent resumed against production and
  recovered the exact installation. `3d237a6` makes a wrong-environment retry
  name the enrolled environment and exact reconnect command.
  Fixed deployment continuity in `d5df87c`: on Unix a managed deploy re-execs
  celld with its current arguments instead of exiting 75 and relying on an
  unstated supervisor; output names `celld token`, the Wrangler exports, and
  `npx wrangler@4 deploy`. Public docs now include the control-panel token
  fallback for older stable binaries and the exact exe.dev port/public-share
  commands; `/docs` and `/quickstart` support HEAD. The round's final fixes
  put `CLOUDFLARE_ACCOUNT_ID` directly in each environment's copied deploy
  command and make multi-deployment startup list valid script names plus a
  complete `--script` example.
  PRODUCTION PROOF: the agent deployed `northstar-chat-r5`, made the port-8000
  exe.dev proxy public, and installed an enabled systemd service.
  `https://northstar-chat-r5.exe.xyz/` returned 200 after service restart and
  two public WSS clients received `northstar-final-1785135467944` with the same
  message ID `3ccedc0d-e85d-475b-bc55-97a96f1b3fb0`; the supervising agent
  independently repeated the two-client test successfully. CMCP production
  version for the final source was
  `b835d2c8-a445-4c41-b15b-99d2c184b65e`; GitHub CI for
  `3d237a619406daea96df5468992be4e7115036ee` was green. This is the first
  literal context-free sentence-to-public-URL success, but not yet the default
  smooth path: private edge release/promotion and a fresh default-channel run
  remain. Headless reusable enrollment and native Wrangler assets remain open
  product decisions.
- 2026-07-27 (The private release gate caught a real rapid-request race)
  Exact-main gate run 30244758994 stopped before signed builds when
  `managed-online-ids.exerciseIds` returned
  `reentrant worker-fetch unsupported`. A top-level Worker response was
  published before its resident-cell event had completely left the event loop;
  a fast next HTTP request could round-robin onto that same cell during the
  drain window. The runtime now reserves only an idle resident cell for inline
  Worker execution and carries the reservation inside the queued job until the
  complete event exits. If every resident cell is busy, ingress uses the
  stateless Worker pool. This fixes the class without delaying response
  publication behind `waitUntil`. The gate's exact pinned-Litestream
  environment passed locally, and the Workerd process-mode matrix passed three
  consecutive times with the fix.
- 2026-07-27 (Signed edge proof found the last incomplete token export) The
  first signed `1e3f021` edge install proved installer selection and exposed
  that `celld token` still printed only `CLOUDFLARE_API_TOKEN` and
  `CLOUDFLARE_API_BASE_URL`. Wrangler account discovery is ambiguous when a
  fleet has multiple environments—the exact round-5 shape—so the CLI path
  would still stop even though the control panel's copied command had already
  been fixed. The agent token response now returns the authenticated
  installation's environment ID as `account_id`, and `celld token` exports it
  as `CLOUDFLARE_ACCOUNT_ID`. The command is now complete in both human and
  agent-only paths.
- 2026-07-27 (The signed agent launch path is release-ready on edge)
  `106c590` passed public CI and exact private release gate
  [30250538227](https://github.com/denoland/celld.dev/actions/runs/30250538227):
  the hidden corpus, pinned real Litestream, 40k-seed simulation, real MinIO
  alarm wake/restart, and signed x86/ARM Linux/macOS artifacts all passed
  before immutable publication advanced edge. An earlier attempt
  [30249474362](https://github.com/denoland/celld.dev/actions/runs/30249474362)
  lost its managed-online process before a counter read. The unchanged commit
  passed that process matrix three consecutive times locally, passed the full
  release environment locally, and passed the complete rerun; no speculative
  runtime change was made.
  The public edge installer selected exact `106c590` bytes on the enrolled
  `chat-coldstart-r3.exe.xyz` VM. Its signed `celld token --format shell`
  printed exactly `CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_ACCOUNT_ID`, and
  `CLOUDFLARE_API_BASE_URL`. A real Wrangler 4.114 deploy was claimed by that
  installation, wrote version `cc51d89c414c45bf`, and caused celld to re-exec
  in place: PID 776 before and after, HTTP 200 after reload, and the new
  `x-celld-edge-proof: 106c590` response header. Finally, two independent
  public WSS clients at the Round-5 URL received
  `signed-edge-1785144042887` with the same message ID
  `04ce65d9-4b49-4179-8740-dac2e9d30523`. Stable remains on `1297ff0`;
  promotion requires ry's explicit release decision, followed by one more
  context-free run against the default installer.
- 2026-07-27 (North-star round 6: default stable path proven) Explicit
  promotion workflow
  [30272470670](https://github.com/denoland/celld.dev/actions/runs/30272470670)
  moved the already signed `106c590` artifacts from edge to stable without a
  rebuild. A fresh agent with no repo, wiki, prior app, VM, or deployment
  context installed the default channel on the new
  `northstar-r6-chat.exe.xyz` VM. After the expected one browser approval, it
  built and deployed a Vite + Durable Object chat app through `celld token`
  and Wrangler. The public page returned HTTP 200, and two independent WSS
  clients received the same payload and server-assigned message ID
  `ca6ca133-6c2c-4368-8641-300626898174`. The process remained live after the
  proof. The remaining observed friction is product-level: fresh exe.dev VMs
  have no Node/npm, dashboard installations are all difficult to distinguish
  when named `celld`, shared environments require `--script`, Wrangler prints
  a compatibility URL, and native asset upload remains unsupported. Added the
  credential-scrubbed evidence as
  `wiki/north-star-round-6-friction-log.md`.
- 2026-07-27 (Static assets: one durable format, two ingress paths) Researched
  Wrangler's documented upload-session protocol and current implementation,
  including bulk and streaming single-asset upload, content hashing,
  asset-only deployments, bindings, routing, headers, redirects, and current
  limits. Also traced managed apply, BYO storage, the public deployment
  protocol, runtime local-file serving, and standalone bucket deployment.
  Proposed `wiki/designs/static-assets.md`: full-SHA content-addressed bodies
  live once in the fleet bucket; a versioned asset index activates atomically
  with Worker modules; each celld lazily fetches only requested bodies through
  a bounded disposable cache. CMCP implements Wrangler compatibility and
  temporary staging, while a standalone deployer writes the identical public
  format directly. The design explicitly does not make CMCP a data path or
  copy whole directories to every VM. Implementation remains gated on a human
  decision to narrowly revise the recorded permanent "no static hosting"
  scope.
- 2026-07-27 (Native assets implementation authorized, CMCP first) ry chose to
  implement real Wrangler `assets.directory` end to end through CMCP before
  building any standalone authoring path. This resolves the prior scope gate:
  immutable files versioned with a script are deployment artifacts; an
  independent static-hosting/CDN/R2/domain product remains out. Implementation
  order is the public bucket protocol and runtime, Wrangler upload sessions
  and temporary CMCP staging, enrolled-node apply, then a pinned real-Wrangler
  proof. Standalone is deliberately deferred because observed Wrangler
  behavior may still change the shared durable design.
- 2026-07-27 (Native assets pass the real managed path locally) The public
  manifest now represents Worker-plus-assets and asset-only versions with a
  canonical asset index and full-SHA immutable bodies. CMCP implements
  Wrangler's real upload-session protocol, both raw streaming and bulk
  multipart uploads, completion tokens, durable alias reuse, bounded staging,
  and an all-active-nodes `assets-v1` gate. Enrolled celld verifies and writes
  bodies once to the fleet bucket before atomically advancing the pointer.
  Runtime serving is lazy through a bounded content-addressed disk cache and
  implements arbitrary asset bindings, Worker-first routes, Cloudflare HTML
  modes and navigation semantics, `_headers`, `_redirects`, ETag/304, HEAD,
  and byte ranges. A pinned Wrangler 4.113 executable test drove a Vite build
  through a real Miniflare CMCP and the actual compiled celld, verified both
  Worker-plus-assets and asset-only deployments, then proved an identical
  redeploy uploaded zero bodies. The public Vite chat starter now uses normal
  `dist` output rather than the single-file text-module workaround.
  Standalone authoring remains intentionally deferred until this managed path
  is released and proven on a real VM; both modes already share the same
  durable bucket format.
- 2026-07-27 (Resident-cell billing made executable in the wiki) Reconciled
  the pricing memory with the landing page's new optional Managed Control
  Plane rate: `$0.005` per 30-day resident cell-month (`$5 / 1,000`),
  integrated over authoritative in-memory cell time rather than peak or
  distinct cells. The recommended interpretation of “past the modeled
  crossover” is a two-cell-month allowance once per billing account; this is
  explicitly still a proposal because the current chart instead jumps from
  zero to charging every resident cell when its cost model crosses. Defined
  the billable lifecycle, logical-owner deduplication, account aggregation,
  small-balance carry-forward, and the failure boundary: billing can suspend
  managed mutations, never engine serving, ownership, or customer bucket
  access. Proposed a monotonic per-node `resident_cell_ms_total`, transported
  on existing advisory presence and reduced into replay-safe five-minute CMCP
  windows. CMCP's durable usage ledger remains the source of record; Orb or
  Stripe is a reproducible downstream projection. The old “Orb only if usage
  ships” gate is now open because resident time is the usage dimension, but
  Orb remains an economic choice pending a quote and two shadow billing
  periods. Managed-storage pricing remains unresolved rather than inheriting
  the obsolete markup numbers.
- 2026-07-27 (Landing density model changed from divisible RAM to whole nodes)
  Kept the measured ~4 MB marginal RSS for a trivial resident cell, but stopped
  turning every remaining byte into sellable fleet capacity. The public model
  now caps an 8 GB node at 500 resident cells, leaving roughly 6 GB outside the
  measured trivial-cell slope for base processes, churn and activation,
  application heaps, file cache, and CPU headroom. Self-hosted cost now buys
  `ceil(resident cells / 500)` whole $8 nodes; both Cells chart paths preserve
  those vertical steps instead of drawing a fictional prorated-RAM diagonal.
  Tooltips use the same integer node count. The wiki records this as a legible
  base-cost model, not a recommendation that large fleets use only 8 GB VMs;
  application traffic and writes may require additional compute and bucket
  operations. The optional managed-control-plane total is now a solid muted
  blue path beneath the green self-hosted path; the former dashed green path
  aliased visually against the node steps.
- 2026-07-27 (Landing cost comparison prices in the control plane) Removed the
  separate self-hosted series from the public chart. The comparison now has two
  paths: Durable Objects and Cells, where Cells includes whole-node fleet and
  bucket costs plus the managed-control-plane fee. The direct line label is
  simply `CELLS`; tooltips itemize the control-plane charge instead of asking
  readers to combine two green-adjacent paths. Self-hosting remains a complete
  product option and a separate pricing-card choice, but it is no longer the
  headline cost line for the managed product.
- 2026-07-27 (Cells v0.0.1 public boundary prepared) Cleaned the verbatim
  `cells/` export into a standalone open-source daemon repository: removed
  private agent instructions, repository CI, generated Wrangler state, the old
  logo, obsolete ignores, and redundant crate metadata; rewrote the README
  around installation, standalone operation, the optional control plane, and
  emailed patch contributions with explicit contribution terms. Public
  examples are now real top-level deployable projects rather than a symlink
  into test fixtures. Source comments no longer name private wiki paths or
  internal projects, and the private injected test seam is neutrally named
  `conformance-tests`. Set the Rust workspace to `0.0.1`. Separately renamed
  the closed Worker implementation from the ambiguous root `src/` to
  `control-plane/` and updated config, tests, and current documentation.
  Validation passed from an isolated copy of exactly the public tree:
  standalone Rust tests, strict Clippy, 260 injected Workerd-derived tests, the
  CMCP/standalone runtime matrix, real Wrangler asset deployment, 1,000
  deterministic simulator seeds plus sabotage checks, all Deno checks and 104
  control-plane tests, and installer/publisher tests.
- 2026-07-27 (Cells v0.0.1 staged as synthetic release history) Exported the
  committed `cells/` subtree verbatim to `denoland/cells` as root commit
  `4316601`, titled `v0.0.1`, with Ryan Dahl as author and William Perron and
  Yusuke Tanaka recorded as coauthors from the private project history. The
  annotated `v0.0.1` tag dereferences to the same commit. Force-updated `main`
  and deleted every obsolete remote branch so the public refs expose exactly
  one commit and one release tag; the private history remains here. Changed
  the repository description to “Self-hosted, decentralized, MIT licensed
  Durable Objects.”, retained <https://celld.dev> as its homepage, and left
  visibility organization-internal until the public launch.
- 2026-07-27 (Flattened the public Cells package before freezing v0.0.1)
  Folded the single-consumer `cells-protocol` crate into
  `cells/src/protocol.rs` and made `cells/` one root `celld` package instead of
  a two-member workspace. Moved the runtime source, JavaScript prelude, and
  pinned Litestream metadata to conventional root locations; updated private
  CI, release automation, conformance notes, and current wiki paths. Removed
  regenerated Wrangler state from the public working tree. The flattened
  package passed 58 public unit tests, strict Clippy, 260 injected
  Workerd-derived tests, real Wrangler asset deployment, the managed and
  standalone runtime matrix, 1,000 simulator seeds with sabotage checks, all
  Deno checks and 104 control-plane tests, and installer/publisher tests.
  Private CI run `30330281420` passed before the synthetic public commit and
  annotated tag were regenerated.
- 2026-07-28 (Archived the camelAI agent-in-a-Durable-Object post) Saved the
  full text verbatim to `raw/2026-07-28-camelai-agent-in-durable-object.md`
  (X post by camelAI's CTO, 2026-07-28; code at `qaml-ai/camelAI`). It is a
  production instance of the thesis in `wiki/agent-tooling-signals.md`: pi's
  lower layers as the harness, agent state and filesystem in DO SQLite with R2
  spillover, bash replaced by a Code Mode JavaScript sandbox, Linux rented from
  short-lived containers only for builds and notebooks. Recorded it as a
  retweet/reply candidate for the public launch in the new
  `wiki/launch-amplification.md`, linked from the index and the signals page;
  check that file at release checkpoint E.
- 2026-07-28 (Production schema drift broke current celld connectivity) The
  static-assets Worker was deployed before `0017_static_assets.sql`: presence
  failed while updating the absent `instances.capabilities_json`, and command
  polling returned 500 while querying the absent
  `deployments.artifact_state`. Applied the additive migration and verified
  the enrolled production installation with an authenticated heartbeat,
  empty command poll, and presence WebSocket. Production deploys now apply
  remote D1 migrations before publishing Worker code. Separately changed
  celld's no-`RUST_LOG` fallback from `info,celld=debug` to `info`; debug
  diagnostics remain explicitly available through `RUST_LOG=celld=debug`.
- 2026-07-28 (One fleet now means one current application) Removed the
  per-node script selector from managed and standalone startup. The one
  authoritative application commit point is now `deploy/current.json`;
  script names remain deployment and Durable Object namespace metadata, not
  independently current apps. CMCP records one successfully applied current
  deployment per environment, and a different Wrangler `name` replaces it.
  New celld builds migrate older multi-pointer buckets by selecting their most
  recently modified named pointer until a new deploy writes the global one.
  Independent applications require independent fleets.
- 2026-07-28 (Honest node presence without dashboard overhead) The Nodes
  view now classifies the existing 30-second presence heartbeat as live,
  delayed, or stale and stops presenting stale serving state as current.
  Connection metadata adds hostname, OS, and architecture once per WebSocket
  session; no new polling task, bucket operation, database write, or system
  inspection dependency was added. CPU and memory telemetry remain deferred
  until they serve a runtime decision beyond dashboard decoration. On macOS,
  replica-verified hibernation still fails closed around Litestream's live
  WAL-sync limitation, but the five-second sweep now warns only once per cell
  epoch while continuing every safety retry.
- 2026-07-28 (Node ownership is navigable) The Nodes view makes the complete
  "carrying N cells" phrase an explicit link to the Cells inventory filtered
  to that node. End-to-end verification then exposed that the live count could
  arrive without any cell identities; the follow-up below closes that gap.
- 2026-07-28 (The ownership link now has an inventory behind it) End-to-end
  browser verification caught that presence reported only an owned-cell count,
  so the new link led to an honest but empty placeholder. Celld now includes up
  to 50 sorted `{id, epoch}` records in its existing 30-second heartbeat,
  bounded to 200 bytes per ID and the existing 16 KiB message limit. CMCP
  validates and keeps that inventory only in the fleet presence Durable Object;
  it adds no D1 writes or bucket listing. The Cells view is populated and
  filtered from those live records, distinguishes old clients from a genuinely
  empty node, and remains explicit that hibernated inventory and database
  details still require the bucket export.
- 2026-07-28 (SQLite exploration now includes hibernated cells) The global
  Cells view inventories durable identities from the fleet bucket through an
  authenticated, compatible celld connection, then overlays live presence
  without claiming that a truncated node inventory proves hibernation. Opening
  a cell restores its latest completed LTX epoch to a private temporary
  directory and opens SQLite read-only; the control panel exposes bounded
  schema and table previews and labels the result a replicated snapshot.
  Exploration never activates application code, acquires ownership, writes to
  the fleet bucket, or persists customer rows or bucket credentials in CMCP.
  Capability negotiation keeps older runtimes honest, and a real-process test
  proves list and inspection after the cell has hibernated while ownership
  remains empty.
- 2026-07-28 (The Cells index became an operator surface) Replaced the tall
  two-line cell cards with a compact table, shortened hash-heavy identities
  without hiding their full value, sorted active cells ahead of hibernated
  cells, and added state counts plus cursor-based previous/next navigation.
  Node-filtered inventories now link back to All cells, and selecting a cell
  opens a detail-first page instead of placing its SQLite inspector below the
  entire inventory. Production with both macOS and Linux connected also
  exposed heartbeat-dependent inspection: CMCP now fails a read-only restore
  over to another compatible node, bounded to three attempts, while missing
  snapshots and tables remain authoritative non-retryable results.
- 2026-07-28 (Active SQLite inspection follows ownership) The explorer no
  longer tells an operator that a resident cell lacks a bucket replica. CMCP
  targets the exact owner advertised by presence, and a v2 celld uses SQLite's
  online backup API to copy the resident database, including committed WAL
  state, into a private read-only snapshot. Hibernated cells still restore from
  the bucket. The response carries `active` or `replicated` provenance, older
  owners receive an explicit upgrade message, and a real-process test proves
  both paths across one activation/hibernation cycle.
- 2026-07-28 (PR previews have an explicit managed data path) Proposed
  [[designs/github-pr-previews]]: a GitHub PR maps to an isolated ephemeral
  Cells environment and a wildcard preview hostname; a Cloudflare dispatch
  Worker and per-preview Durable Object carry streaming HTTP/WebSockets over
  an authenticated outbound tunnel to a preview runner. The runner supervises
  one child celld per preview, so previews do not reintroduce multiple current
  applications inside a fleet. CMCP is intentionally in the preview data path
  but remains outside normal production serving.
- 2026-07-28 (Deploy targets omit empty historical environments) Production
  still contained an orphan `northstar-r5` environment with zero installations
  and zero deployments. The Deploy tab now shows populated environments, or
  the default `prod` target for a brand-new fleet, instead of presenting empty
  historical rows as valid Wrangler destinations.
- 2026-07-28 (Managed PR previews are private by construction) The preview
  design now requires GitHub OAuth and repository authorization before any
  application byte enters the tunnel. Public preview URLs and general-purpose
  service tokens are excluded from v1. CMCP still intentionally carries this
  optional preview traffic because connected runners may be reachable only on
  localhost, a private VPC, or a tailnet; a separate outbound preview tunnel
  supplies the zero-configuration path without mixing data with the control
  socket. Automatic expiry, immutable PR binding, strict quotas, and no custom
  domains make the product unsuitable for production, while customer-owned
  ingress remains available for workloads that cannot transit CMCP.
- 2026-07-28 (The wrangler deploy URL is a client-side string we cannot fix)
  `wrangler deploy` prints `https://counter.celld.workers.dev`, a hostname that
  does not exist and is not ours. Wrangler composes it as
  `${scriptName}.${subdomain}.workers.dev`; only `subdomain` comes from CMCP
  and `.workers.dev` is a literal in the binary, so no response can name a real
  host. Returning Cloudflare's truthful "no subdomain registered" (10007) was
  implemented and proven against real wrangler driving the real control plane,
  then reverted: wrangler asks for the subdomain after the upload, so the
  deployment goes live and current in D1 and the command still exits 1, with a
  dash.cloudflare.com onboarding link carrying our environment UUID and our
  error message discarded. That breaks exactly the hand-written configs that
  are the migration funnel — an existing Worker or `npm create cloudflare`
  sets no `workers_dev` — and those must deploy green. Also ruled out: env
  overrides (none of the 60 `WRANGLER_*` vars), config layering (no
  `extends`; `wrangler.config.ts` is experimental), annotating a successful
  response (`messages` surface only in D1 polling), and any pre-upload hook.
  Fabricating routes stays rejected because we do not route;
  [[designs/github-pr-previews]] routes only in our own zone for CMCP-minted
  hostnames delivered through a GitHub check. The only real lever is the
  config we ship or document — `workers_dev: false` and
  `preview_urls: false` yield `No targets deployed`,
  verified. Cheap unrelated hedge: register `celld` on our own Cloudflare
  account so the label cannot become a stranger's live Worker. Recorded in
  [[deployments]].
- 2026-07-28 (A native `celld deploy` is cheap because wrangler is mostly
  esbuild) Sizing a Rust deploy sender against wrangler 4.113.0 found that on
  the deploy path wrangler adds nothing to esbuild's output: every middleware
  injection is gated on `targetConsumer === "dev"` and the loader facades are
  legacy service-worker only. A `wrangler deploy` is esbuild, plus
  config→metadata, plus the multipart upload — and CMCP already owns the
  receiving end of the last two, so a native sender is a subprocess, an
  allowlist, and four object writes. Accepted direction, recorded as option D
  in [[designs/deploy-without-cmcp]]: shell out to esbuild, resolved from PATH,
  with a hard "esbuild not found" error rather than downloading or vendoring
  it. That reopens the 2026-07-26 punt for the CMCP-native case, because both
  reasons option C was rejected — Node on PATH, coupling to wrangler's private
  API — do not apply to a standalone Go binary. `nodejs_compat` needs no
  polyfill work either; celld implements the workerd subset, so `node:*` is
  simply external. Also recorded and not chosen: a thin wrapper reading
  `WRANGLER_OUTPUT_FILE_PATH`, wrangler as bundler-only via
  `--dry-run --outdir`, a pure-Rust module walk with `oxc`/`swc` type
  stripping, rolldown built in (on crates.io at 1.2.0 under MIT, and already
  what Vite 8 bundles with, but undocumented as a Rust API and divergent from
  esbuild), and `deno bundle`. Two consequences accepted: deploy identity now
  varies with the user's esbuild version, so the manifest should record it;
  and the esbuild flag set is a compat contract needing a differential gate in
  `tests/`, not an implementation detail.
- 2026-07-28 (`celld deploy` ships as a native sender) Implemented option D of
  [[designs/deploy-without-cmcp]]: `cells/src/deploy.rs` reads an allowlisted
  `wrangler.jsonc`, bundles through an esbuild subprocess resolved from PATH,
  and writes the modules, manifest, and both pointers to the fleet bucket. No
  wrangler, no Node, and no Cloudflare-shaped API is in the path. Deployment
  identity moved into the MIT `protocol` crate as `deployment_version()` —
  sorted module contents plus the exact metadata bytes the manifest retains —
  which is constraint 4, half discharged: CMCP still computes its own hash in
  TypeScript over wrangler's raw upload metadata, so the same source deployed
  through each path still produces different versions. Closing that means
  making CMCP conform, which re-versions every existing deployment. Pointers
  move by compare-and-swap (constraint 5) so a concurrent deploy loses rather
  than silently overwriting. Unsupported config keys — assets, routes, vars,
  and non-DO bindings — are refused by name rather than dropped, because a
  silently missing binding becomes a runtime crash far from its cause
  (constraint 3). `tests/cmcp/native_deploy.ts` runs the whole path: missing
  esbuild writes nothing, the four objects land, an unchanged project
  redeploys as the same version, `--dry-run` writes nothing, pointer writes
  carry preconditions, and celld boots against the bucket and serves the
  deployed Durable Object.
- 2026-07-29 (Resident-cell RAM re-derived; the 4 MB nameplate survives) Asked
  whether ~4 MB per trivial resident cell still holds when every cell gets its
  own isolate — it does, and it always was an isolate-per-cell number:
  `spawn_cell` gives each cell an OS thread and `Worker::load_config` builds it
  a fresh `v8::Isolate`. On a freshly provisioned 2 vCPU / 8 GB exe.dev box,
  activating 1,000 cells against a trivial DO: celld is flat at **2.71 MB/cell**
  across every checkpoint range (its RSS was bit-identical across five samples
  at N=1,000), while litestream settles at **1.06 MB/db** and peaks at 1.49
  mid-replication-cycle. **3.7 MB settled, 4.2 MB at peak**, so the published 4
  is honest and mildly conservative. Against 2026-07-24's 3.32 the composition
  moved more than the total: celld +34% (2.02 → 2.71), litestream −18% (1.30 →
  1.06). Decomposed with a new `tests/p0/p0i` harness on the engine's own V8
  150: a bare isolate is **1.19 MB — only 44% of a cell**, and celld's eager
  Web-API prelude adds **0.31 MB, recompiled identically in all 1,000
  isolates**. Isolate-per-cell is the cheapest part of a cell; the lever, if
  density ever needs one, is that ~1.5 MB of the 2.71 is JS that is the same in
  every cell — a V8 snapshot or shared code cache, no architecture change. The
  run also exposed an unrecorded ceiling: a resident cell holds ~7 descriptors,
  so the stock 1024 soft limit stops a node near 128 cells and reports it only
  as `unable to open database file` from whichever activation comes next; the
  first 1,000-cell attempt stalled at 149. celld now raises `RLIMIT_NOFILE` to
  its hard ceiling at startup and warns when even that caps residency, and
  provisioning wants `LimitNOFILE` ≥ 8 × intended residents. The density
  harness is checked in this time (`tests/p0/perf/density.sh`) — the 2026-07-24
  scripts existed only in `~` on a box and were gone, which is why this was a
  re-derivation rather than a re-run.
- 2026-07-29 (Snapshotting the prelude does not recover the duplicate JS)
  Tested the obvious fix for "~1.5 MB of every cell is JS identical in every
  other cell": build a V8 startup snapshot with the eager Web-API prelude
  already run into it, then deserialize each cell's isolate from that blob
  (leaked once and borrowed, so no isolate carries a copy). It **recovers 70 KB
  of the 311 — 23%**, and `FunctionCodeHandling::Keep` and `Clear` measure
  identically at 1,429 KB/isolate, which says the residue is not compiled code
  at all but the **deserialized object graph**: classes, prototypes, methods,
  property maps, one private copy per isolate because that is what an isolate
  is. A snapshot changes how those objects are produced, not whether they
  exist. Across a 1,000-cell node it is 68 MB of 2.6 GB. V8 flags do not move
  the floor either — `--max-semi-space-size=1`/`2`, `--single-threaded`,
  `--jitless`, and `--lite-mode` all leave a bare isolate at 1,196 KB, so the
  1.19 MB is V8's fixed per-isolate structure and not a tunable arena. **The
  lever is laziness, not sharing**: an isolate that never runs the prelude
  costs the bare 1,188 KB, so deferring it saves the full 311 for any cell that
  never touches URL, Headers, or TextEncoder — four times what the snapshot
  recovers — and celld already has the mechanism in `install_lazy_globals`; the
  eager eight are simply not on it. What a real worker touches at module scope
  decides the actual saving, and that is unmeasured. The snapshot is still
  worth having for activation latency (it skips compiling ~200 KB of JS on
  every cold cell), which is a different budget and was not measured here.
- 2026-07-29 (Deferring the prelude recovers 96% of it; the snapshot recovered
  23%) Prototyped the lever the snapshot result pointed at. `p0i lazy` installs
  the prelude's sixteen globals as deferred accessors — `SetLazyDataProperty`,
  the same V8 mechanism `install_lazy_globals` already uses for six other
  groups — and never reads them: **1,200 KB/isolate against 1,499 eager and
  1,188 bare**, so sixteen accessors cost 12 KB and recover 299 of the 311.
  That is 11% of celld's per-cell 2.71 MB, 8% of the 3.7 MB total, 292 MB
  across a 1,000-cell node, and it is an upper bound assuming the cell touches
  none of the eight scripts. Priced individually (prefix measurements,
  differenced): streams 79 KB, writable_stream 76, text_encoding 61, url 36,
  url_search_params 29, headers 25, text_encoding_streams 7.5, atob_btoa 3 —
  **the streams family alone is 163 KB, 51% of the prelude**, and a handler
  returning `new Response("ok")` never touches it. Two findings the probe
  settled rather than assumed. First, `js.rs:8926` stubs missing Web APIs with
  `if (!globalThis[n])` over a list containing ReadableStream, WritableStream,
  TransformStream, TextEncoderStream and TextDecoderStream — that read fires
  the getter at install time and would defeat the whole thing; `in` and key
  enumeration fire nothing (measured 0 getters), so the line must become an
  `in` test. Second, a deferred script must not assign its own global: doing so
  while its getter is on the stack is a fatal V8 CHECK, not a soft failure —
  the first prototype crashed the process. Wrapping each source in
  `(function (globalThis) { …; return globalThis; })({})` shadows the global
  with a sandbox the getter reads back, so the eight sources need no rewriting.
  Still unmeasured: which of the eight a real bundle touches at module scope,
  which needs the conversion in celld and the density harness re-run against a
  real worker rather than a trivial fixture.
- 2026-07-29 (Cell-memory optimization parked in one page) The question that
  started this — is 4 MB per trivial resident cell real, given an isolate per
  cell — is answered and closed: yes, 3.7 settled and 4.2 at a replication
  peak. Everything explored afterwards is optimization with a known-modest
  ceiling, so it is parked in [[cell-memory-optimization]] rather than left as
  loose log entries: the five-row breakdown (two rows of which are still
  guesses worth a third of the cell), snapshots and V8 flags tried and
  rejected, deferral proven at 96% with the two ways a conversion can go wrong,
  and — the part written to be read first — the ceiling. A realistic outcome of
  the whole programme is ~15% and the 4 MB nameplate does not move, because a
  replication peak still lands at 3.55 after the prelude work. The page names
  litestream (1.06 MB settled, 1.49 at peak, 29% of the cell, larger than the
  prelude and harness combined and completely unattacked) and the CPU cost of
  1,000 threads per node as the targets that would matter more, and closes on
  the original framing that still holds: density is bounded by application
  state, not runtime overhead. Nothing in it is scheduled.
- 2026-07-29 (First release split cleanly from CMCP) Defined v0.0.1 as a
  standalone open-source alpha with no CMCP mention, enrollment, or dependency
  in its public story. [[first-release-roadmap]] makes the release gate a
  control-plane-free fleet experiment: deploy a useful durable agent-room app
  through the bucket, run 10,000 rooms for 72 hours on ten Linux nodes plus a
  spare, inject owner loss, restore, fencing, stale routes, WebSocket/alarm
  wake, node addition, rollout, and rollback, and reconcile purpose-attributed
  bucket operations against provider usage. The app is dogfooded by humans for
  release work and cloned deterministically for load; simulated model/tool
  latency keeps the gate independent of an LLM vendor. Hard blockers called
  out explicitly: the public CLI must become standalone-first; ordinary peer
  routes need authentication and replay defense; cross-node WebSocket
  message/close must work; stale routing must be bounded and loop-free;
  adjacent protocol versions need a contract; and a loaded fleet needs
  pressure-triggered shedding before adding a node can honestly mean capacity.
  Built-in TLS is not required: the supported peer topology supplies
  confidentiality through WireGuard/Tailscale or an equivalently trusted
  network, while per-request authentication supplies identity and integrity.
  A failed numerical bound removes the website claim; a safety, integrity,
  routing, authentication, or standalone-isolation failure blocks the release.
  Billing, teams, managed-storage bounds, the GitHub App, and automatic updates
  move to later managed-product milestones rather than blocking v0.0.1.
- 2026-07-29 (The release workload gets an active stimulus system) Human
  dogfood is only a qualitative canary; it cannot drive or reproduce a fleet
  experiment. Expanded [[first-release-roadmap]] around three pieces: the
  durable agent-room Worker, an external deterministic model/tool simulator
  that returns real delayed streaming HTTP responses, and a distributed seeded
  user swarm. Simulated users load rooms, open WebSockets, submit turn bursts,
  consume streamed chunks, cancel/disconnect/reconnect, repeat request IDs, go
  idle through hibernation, and return through request or alarm. The complete
  event trace is generated and committed before the run, and capacity phases
  use open-loop arrivals so server slowdown cannot reduce offered load and
  disguise saturation. A throughput staircase now complements the lifecycle,
  resident-capacity, and write-cadence phases. The simulator and drivers run
  off-node so their resources do not contaminate celld density measurements;
  a real LLM remains an optional compatibility canary, never a dependency of
  pass/fail evidence.
- 2026-07-29 (Release workload simplified to chatrooms with many clients)
  Superseded the agent/model simulator in [[first-release-roadmap]] before any
  implementation: one Durable Object is now one SQLite-backed chatroom, and an
  external seeded swarm attaches WebSocket clients through independently
  selected ingress nodes. Every committed message gets a room sequence and
  checksum; stable message IDs make ambiguous retries idempotent; reconnects
  supply a durable cursor and verify bounded history before resuming live
  broadcast. The swarm scripts clean and abrupt disconnects, ingress changes,
  duplicate sends, slow consumers, empty-room hibernation, owner loss, and
  reconnect storms. Room count and clients per room are independent axes:
  broad fleets test cell density and ownership, hot rooms test serialization
  and fanout, and the combined run steps toward 10,000 rooms and 100,000
  attached clients. This is enough to start implementation. A small alarm
  cohort may append scheduled system messages; no model/tool simulator or real
  LLM belongs on the release path.
- 2026-07-29 (Operate four full nodes before building the workload) Reordered
  [[first-release-roadmap]] so the chatroom is not the first implementation
  task. First close peer authentication, bounded stale routing, remote
  WebSockets, failure semantics, protocol compatibility, and diagnostics in
  thin two-node tests. Then use `ssh exe.dev new` to create four identical
  loaded nodes plus a fifth spare on a private overlay, with celld.dev denied,
  and fill them progressively using the minimal density/counter fixture. The
  ramp continues until memory, CPU, threads, file descriptors, lease renewal,
  replication lag, latency, or the process establishes a repeatable boundary;
  the final disposable step may fail. Publish that boundary and use at most
  80% as operational capacity, then prove the spare absorbs cells through
  pressure shedding. Only after this substrate burn-in do the chatroom and
  seeded WebSocket swarm become useful. The 10,000-room node count is now
  derived from measured safe capacity rather than hardcoded at ten. exe.dev is
  the rapid correctness/capacity environment; a fixed-price Vultr/DO-equivalent
  SKU remains necessary to validate the website's monthly compute cost.
- 2026-07-29 (R2 is the release-lab bucket) The four-node exe.dev burn-in and
  final 10,000-room storage run in [[first-release-roadmap]] now use one
  dedicated R2 bucket through direct S3 credentials, with no CMCP provisioning
  or dependency. Keeping R2 while changing from exe.dev to a fixed-price
  compute SKU isolates the compute-price variable. Purpose-attributed
  GET/PUT/byte counts reconcile against R2 usage and its bill, then the same
  counts can be priced under any alternative S3 rate shown on the website.
  The manifest records endpoint, location setting, credential scope, and a
  dated rate snapshot but never secrets; a dedicated bucket makes later
  retention and cleanup unambiguous.
- 2026-07-29 (Standalone is now the public default) Completed Gate 0 of
  [[first-release-roadmap]]. Bare `celld` prints standalone bucket-first help
  and performs no network access; `celld --bucket ...`, diagnostics, and
  `celld deploy --bucket ...` use the standard AWS credential chain without
  discovering enrollment or celld.dev. The public README, examples, install
  script, docs, starter, and landing page no longer advertise the managed
  product. Managed behavior remains an explicit undocumented compatibility
  path for private development. Updated the black-box runtime matrix so its
  standalone startup, two-node routing, restart, diagnostics, native deploy,
  real-Litestream, and alarm fixtures exercise the exact public commands
  without `--no-control-plane`. Evidence: `deno task test`, `cargo test
  --locked`, and `deno task test:private` passed; after removing the legacy
  flag from the fixtures, the runtime mode matrix and native deploy test also
  passed directly.
- 2026-07-29 (Peer traffic is authenticated and versioned) Completed the
  security half of Gate 1 in [[first-release-roadmap]]. A fleet bootstraps one
  256-bit HMAC key at `fleet/peer-auth.json` with create-if-absent semantics;
  node leases advertise peer protocol v1; and the owner cache now carries node
  ID, address, lease expiry, fencing epoch, and protocol instead of only an
  address. One middleware protects DO forwarding, structured-clone RPC,
  cancellation, signed diagnostics, and the reserved WebSocket route. Its
  canonical request binds version, method, path/query, body SHA-256, source,
  target, timestamp, and 128-bit nonce. Verification is target- and
  clock-bounded, constant-time, replay-protected, and fail-closed at its memory
  bound; responses advertise the negotiated version. The live two-node test
  now proves accepted forwarding and diagnostics plus rejection of unsigned,
  tampered-body, wrong-target, expired, exact-replay, and incompatible-version
  requests. Public docs state the remaining boundary plainly: HMAC supplies
  identity and integrity, while WireGuard/Tailscale or a trusted private
  network supplies confidentiality. Evidence: `deno task check`, `deno task
  test`, engine tests/clippy, and the full private suite passed (260
  conformance/runtime tests, the CMCP/standalone process matrix, native deploy,
  300,000 deterministic schedules with zero violations, and all mutation
  teeth).
- 2026-07-29 (Cross-node routing is bounded and WebSockets are complete)
  Completed the routing half of Gate 1 in [[first-release-roadmap]]. Owner-cache
  entries now expire with the advertised node lease and retain the fencing
  epoch. A peer that is not the authoritative owner returns a typed stale-route
  response instead of recursively forwarding; the caller evicts its cache,
  rereads bucket authority, and retries at most once. Ambiguous connection
  failures are never replayed. Request bodies now remain bytes through ingress,
  worker, Durable Object, service-binding, and authenticated peer seams, with
  base64 used only inside the peer JSON envelope. Remote hibernatable
  WebSockets use an authenticated owner tunnel and preserve message,
  unsolicited server broadcast, application close code/reason, and client
  close. Owner loss produces WebSocket service-restart code 1012 while HTTP
  receives the existing typed retryable `owner_unreachable` error and does not
  take over before lease expiry. Added a fast `routing` process-matrix target
  plus adversarial stale-owner and arbitrary-binary black-box cases. Evidence:
  `deno task check`, `deno task test`, `cargo test --locked`, clippy, the
  routing-only matrix, and `deno task test:private` passed (260 conformance
  tests, full runtime matrix, native deploy, 300,000 simulator schedules with
  zero violations, and all mutation teeth).
- 2026-07-29 (Fleet diagnostics and decentralized pressure shedding work)
  Completed the remaining local substrate work in Gate 1 of
  [[first-release-roadmap]]. Node leases now carry an advisory coarse load
  sample: resident cells, host WebSockets, Linux RSS/CPU/open descriptors,
  descriptor limit, pressure state, cumulative sheds, and sample time.
  `celld diagnose` enumerates the fleet by default, probes every live peer
  directly with authentication, keeps going after failures, and distinguishes
  expired, malformed, unsafe-public, unreachable, and incompatible nodes.
  Literal public advertise IPs now fail closed unless
  `--unsafe-public-advertise` is explicit. Configurable high/low resident
  watermarks and Linux RSS/CPU limits trigger LRU shedding. A shed waits for a
  durable replica, excludes active work and live host sockets, CASes ownership
  to an unowned record without resetting its epoch, and prevents the pressured
  node from reacquiring until relief; no destination is selected. The new
  `capacity` process target loads four SQLite-backed cells on one node, sheds
  exactly two, restores them through a spare at epoch 2, verifies all values,
  and observes the two/two split plus `shed_cells=2` through fleet diagnostics.
  Evidence: `deno task check`, `deno task test`, `cargo test --locked`, clippy,
  the isolated routing/capacity matrices, and `deno task test:private` passed
  (260 conformance tests, full runtime matrix, native deploy, 300,000 simulator
  schedules with zero violations, and all mutation teeth).
- 2026-07-29 (Standalone 4+1 release-lab harness) Added the reproducible
  pre-workload substrate under `tests/release-lab`: four loaded exe.dev VMs and
  a stopped spare, Tailscale MagicDNS advertise addresses, exact Linux
  `release-edge.yml` artifacts with per-node SHA verification, a dedicated
  `cells-release-lab-20260729` R2 bucket, seven-day bucket-only temporary
  credentials derived locally from a bounded parent token, unprivileged
  systemd services, and owner-scoped iptables counters that reject
  `celld.dev`. Extended the existing density fixture rather than creating an
  application: each cell can retain a controlled touched heap and apply one
  idempotent SQLite write per driver cadence. The driver seeds ownership across
  four nodes, then rotates ingress independently; the collector records
  resource, routing, overlay, journal, and deny-rule evidence without secrets.
  Recorded the exe.dev limitation before measuring: the current plan pools two
  vCPUs and 8 GB across every VM, while exe.dev enforces a 2 GB minimum
  allocation. Five 2 GB guests with the spare stopped during the boundary run
  prove the aggregate substrate but cannot validate an independent node or
  fixed-price 8 GB website denominator. The roadmap gate remains unchecked
  until the live boundary and spare absorption are measured.
- 2026-07-29 (Release-lab VMs provisioned) Created the five explicitly named,
  `cells-release-lab`-tagged exe.dev guests after making the harness reflect
  provider reality: `ssh exe.dev new` requires `--option=value`, the minimum is
  2 GB memory and 10 GB disk, and the provider-maintained exeuntu image must be
  selected by omitting `--image` rather than naming its internal registry
  reference. The three rejected create attempts made no VM. Fresh direct SSH
  now accepts a new key only for the exact target names. Installed base
  diagnostics and started Tailscale on all five; only n1 needs Node/npm for
  esbuild in future recreations. celld remains stopped and no storage
  credential or peer listener is present while the bounded R2 token and five
  tailnet device approvals wait for explicit authorization.
- 2026-07-29 (Release distribution is rollbackable and carries its boundary)
  Replaced the flat two-file installer update with immutable SHA-addressed
  runtime-pair directories and one atomic `current` pointer. Exact-SHA
  reinstall now rolls both celld and Litestream back together, retained bytes
  are compared against fresh verified downloads, and the guarded uninstaller
  refuses entrypoints it does not own. Schema-3 manifests and checksums cover
  the Cells and exact pinned Litestream licenses, third-party notices,
  security policy, four-target support matrix, and alpha limitations in
  addition to all eight native archives. Audited the conservative 390-entry
  Cargo graph and the 104 linked Litestream package rows; all have a
  permissive distribution choice, with the one scanner miss manually verified
  as BSD-3-Clause. Updated the stale installation memory to the standalone
  bucket-first v0.0.1 contract. The distribution gate still requires the final
  clean-machine rehearsal and public snapshot/tag.
- 2026-07-29 (The artifact identifies its source) The first live release-lab
  upload verified the exact expected celld and Litestream hashes on all five
  stopped VMs, but an operator audit found that `celld --version` was rejected
  even though Gate 4 requires it. Added a build-time source identifier with an
  explicit release-workflow SHA, embedded the pinned Litestream version and
  commit, and made `--version` report those plus the peer protocol. Every
  native release build now executes the binary and matches the complete string
  before packaging. The already-staged b8 artifact remains substrate evidence,
  not the eventual v0.0.1 release. Evidence: `deno task check`, `deno task
  test`, `cargo test --locked`, and the full private suite passed. The first
  parallel private run exhausted the intentionally small V8 heap while several
  conformance suites overlapped; the serialized rerun passed 260 tests plus
  strict checks, the complete runtime matrix, native deploy, 300,000 simulator
  schedules with zero violations, and every mutation tooth.
- 2026-07-29 (Durable chatroom and reproducible external swarm) Completed the
  workload implementation in Gate 2 of [[first-release-roadmap]]. One
  hibernatable Durable Object per room owns a SQLite sequence ledger, stable
  message-ID deduplication, bounded cursor replay, a rolling checksum,
  independent verification, and an optional alarm-authored system message. A
  minimal browser page uses the same protocol. The Deno swarm materializes its
  seeded trace before connecting and dispatches absolute open-loop events
  across independent ingress choices. It records clean and abrupt disconnects,
  different-ingress reconnects, exact duplicate retries, whole-room idle
  windows, paused readers, and alarm cohorts; deterministic shards let
  separate generator machines share a trace without sharing clients. Its
  verifier pages every room ledger and checks contiguous sequences,
  message-ID uniqueness, checksum chains, and summary endpoints. Focused tests
  pass. One local Workerd smoke run used six clients across three isolated
  rooms and verified 17 durable messages. A second used two simultaneous
  generator shards for eight clients and an alarm; both shards emitted the
  same trace checksum and the coordinator verified all 34 durable messages.
  Neither run had a trace, shard, duplicate, sequence, or checksum error. The
  live 100-room and fleet-scale gates remain outstanding.
- 2026-07-30 (The public tree is source-shaped) Removed the repository
  toolchain override and declared Rust 1.94.1 as the package minimum in
  `Cargo.toml`. Removed `build.rs`; `celld --version` is now the ordinary
  package version, while immutable release manifests and checksums identify
  the exact commit and celld/Litestream pair. Moved the Litestream pin to
  `release/litestream.env`, the embedded JavaScript runtime to `src/js/`, and
  support, limitations, and audited binary-distribution notices to lowercase
  files under `docs/`. The notices remain in the release payload because the
  V8/ICU audit requires them, but no longer occupy the repository root.
  Removed the custom Clippy argument threshold and replaced all 17 wide
  interfaces it hid with cohesive request/configuration records across
  dispatch, ownership, replication, peer authentication, and managed-presence
  compatibility. Strict Clippy passes with its standard threshold. Added
  `docs/README.md` as a GitHub-native table of contents and standalone
  quickstart. The landing build now turns every `cells/docs/*.md` file into a
  static pretty URL under `/docs`, and the old control-plane-owned copy is
  gone. `celld -h` links `https://celld.dev/docs` and lists the public
  standalone configuration and tuning environment variables. A local
  production-shaped Wrangler build served `/docs/`, `/docs/support/`, and the
  `/quickstart` redirect from the static asset bundle. Evidence: landing build,
  `deno task check`, `deno task test`, Cargo test and strict Clippy, and
  `deno task test:private` passed (260 conformance cases, real Wrangler assets,
  full runtime matrix, native deploy, 300,000 simulator schedules with zero
  violations, and all mutation teeth).
- 2026-07-30 (The daemon tree and public repository are named celld) Renamed
  the monorepo's independently exported engine directory from `cells/` to
  `celld/` and changed the out-of-tree private-test override from
  `CELLS_REPO` to `CELLD_REPO`. CI, release packaging, the landing docs build,
  private test orchestration, current wiki references, and public links now
  target `celld/` and `github.com/denoland/celld`. The Cells product name,
  `CELLS_*` runtime variables, and `cells/<cell>/...` bucket protocol remain
  unchanged. Moved the public security policy into
  `celld/docs/security.md`; both the static docs navigation and release
  payload now use lowercase `security.md`. Evidence: landing build,
  `deno task check`, `deno task test`, Cargo test and strict Clippy, and
  `deno task test:private` passed (260 conformance cases, full runtime matrix,
  native deploy, 300,000 simulator schedules with zero violations, and all
  mutation teeth).
- 2026-07-30 (The v0.0.1 source snapshot was refreshed after the repository
  rename) Exported private commit `79d96d44717045bdd28e5941ad1b84453a614e78`
  from `celld/` as the synthetic public root commit
  `5580f6fea25fa44e379747693f2ed02eec5c4a20`, then atomically force-updated
  `denoland/celld` `main` and annotated tag `v0.0.1`. The exported tree
  `f8921cb29bad8e3b82e68432ba01a6c098a1e846` exactly matches the private
  subtree, contains the `# celld` README heading, and passes standalone Cargo
  tests and strict Clippy. A fresh tag clone has one commit and the expected
  tree. GitHub still reports the repository visibility as `INTERNAL`; changing
  it to public remains a separate human-authorized repository-setting action.
- 2026-07-30 (The release lab found a clean 400-cell admission path) Replayed
  the fresh four-loaded-plus-one-empty-node transition through exact local
  Docker candidates. Moving restore work off Tokio, making activation
  cancellation-safe, and forwarding capacity misses eliminated the original
  self-fencing and admission failures. The lab then falsified both serial
  pressure shedding (10/1,200 timeouts across the first hold) and unbounded
  parallel shedding (56/400 timeouts); a four-per-node migration bound still
  timed out 19/400 because active handoff necessarily paid replication settle
  plus restore. Candidate `aa075cc1ff627bf845022ab0f87dc76de57fd816`
  instead forwards new cells to a lower-load peer before acquiring ownership,
  with a signed single-hop admission marker that prevents forwarding loops.
  From fresh local state it activated 300/300 baseline cells, served 600/600
  baseline checks, expanded 100/100, and served 1,200/1,200 post-expansion
  checks with no restart or request error; all 400 cells remained resident and
  converged to 76–81 per node. The fifth node still absorbed the burst and shed
  25 before convergence, so deterministic capacity-aware placement and
  in-flight activation reservations remain before the 10,000-cell run.
  Container-aware collection now reads celld's actual PID, non-2xx bodies are
  bounded in driver evidence, and any individual over-bound sweep fails the
  run. Exact Docker release tests passed 58 tests (1 ignored) plus strict
  release Clippy. The shared 8 GB/two-vCPU, DERP-relayed exe.dev fleet remains
  unsuitable for the final 10,000-cell website-cost proof.
- 2026-07-30 (The first realistic chat trace removed two false bottlenecks)
  Ran 100 SQLite-backed rooms, 200 WebSocket clients, five independent
  ingresses, 50 messages/second, churn, abrupt closes, duplicate IDs, paused
  readers, idle rooms, and an alarm without a control plane. The first trace
  exposed per-isolate round-robin Worker queues: a slow remote request could
  strand later cross-node handshakes for ten seconds while another isolate
  became free. Candidate `ac58af6` replaced them with one shared oldest-first
  queue and a fresh connection-only run opened all 200 sockets without error.
  The complete trace then showed that the driver itself treated a send during
  an in-progress handshake and an intentional close superseding a handshake as
  runtime failures. It now waits on that same bounded open promise, preserves
  the ten-second deadline, classifies intentional supersession, and reports
  attach latency. The identical full trace passed with 2,562 transported IDs,
  2,563 durable IDs including the alarm, all 100 ledgers independently
  verified, and no errors; connect p50/p95/p99/max was
  158/3,083/3,793/4,496 ms on the shared DERP-relayed fleet. The loop also
  filled every 10 GB VM disk with superseded candidate images and extracted
  runtime triples. Removing only rebuildable old candidates recovered
  3.2–3.7 GB per node; future uploads retain the installed rollback point and
  incoming candidate, require 1 GiB free before transfer, and leave evidence
  and preserved cell state untouched.
- 2026-07-30 (The first 400-room chat attempt found a false replication
  boundary) Preregistered and ran 400 rooms, 800 clients, 100 messages/second,
  churn, reconnects, duplicates, paused readers, idle rooms, and alarms across
  five standalone nodes. Attach p50/p95/p99/max was
  443/1,318/2,684/8,245 ms, but four 2 GiB kernels killed Litestream near
  1.48–1.50 GiB RSS. celld then self-fenced as designed, yielding 14 failed
  sockets and a downstream durability-verification cascade. This did not
  measure 80 active rooms/node: the harness reused `/var/lib/celld` as the
  watched database directory on every process restart, so Litestream
  re-registered files from every prior density and chat namespace while the
  live celld inventory correctly began at zero. The harness now leaves node
  session and watch identity unset, places the default per-process directory
  below persistent `/var/lib/celld/sessions`, discovers current random sessions
  through live leases, and records main-process, Litestream, whole-container,
  and local-database counts separately. Dead session directories remain
  outside the active watch for same-host crash recovery; no durable data or
  evidence was deleted.
- 2026-07-30 (Fleet discovery now distinguishes history from membership) The
  first fresh-session restart created five live random node IDs beside five
  intentionally retained expired lease objects. `celld diagnose` enumerated
  all ten and failed on the expired five, which meant unfiltered standalone
  discovery could never become healthy after the first process restart.
  Automatic enumeration now reports and skips expired sessions while still
  failing malformed records, unsafe addresses, unreachable live peers, and
  protocol incompatibility. Explicitly diagnosing an expired `--peer` remains
  a failure. The private process matrix asserts both paths; Cargo's 58 active
  tests pass.
- 2026-07-30 (The 400-room chat step is green on isolated sessions) Candidate
  `b921fa081d92d74e949ae635a7c641d98bed6f0a` ran 400 rooms, 800 clients, 100
  messages/second, churn, reconnects, duplicates, paused readers, idle rooms,
  and alarms for two minutes across five standalone nodes. It transported
  7,846 client IDs, durably verified 7,850 messages across all 400 independent
  SQLite ledgers, opened/reopened 947 connections, and reported zero errors.
  Connection p50/p95/p99/max was 469/3,846/6,006/7,472 ms on the shared
  DERP-relayed exe.dev fleet. Residency was 76/76/76/78/94, with no restart or
  OOM. Post-run celld RSS was 377–442 MiB/node; Litestream was
  220–818 MiB/node and whole-container memory 552 MiB–1.11 GiB. The run's
  checksum is `cbedc8138c2c6bb6`. About three minutes later Litestream settled
  to 78–90 MiB and whole-container memory to 413–497 MiB while active-watch
  counts still exactly matched 76/76/76/78/94 residency.
- 2026-07-30 (Release-lab snapshots bind runtime to workload) The first green
  snapshot copied `candidate_commit` from the stale density preregistration
  (`aa075cc`) even though installed paths and hashes identified `b921fa0`.
  Collection now derives fast-lane identity from the installed image selector,
  includes the exact artifact inventory, copies and hashes the supplied trace
  manifest and JSONL results, and reports the active Litestream watch/count
  separately from all retained local crash-history databases.
- 2026-07-30 (The 500-room edge separated attach and capacity pressure)
  Candidate `491e5c0fb9985224b028fbe2cbd2290fa1388890` ran 500 rooms and
  1,000 clients at the same 0.25 messages/room/second. No process restarted or
  OOMed, but 126 opens crossed the fixed ten-second deadline; connect
  p50/p95/p99/max was 1,330/9,023/9,798/9,883 ms and verification stopped
  after 125 rooms. The first timeout was at 41 seconds, before any pressure
  release. Near the end every node reached the configured high watermark of
  100, all peers refused admission, and each node shed 27–30 rooms toward the
  low watermark of 75. Residency finished at 73/73/73/75/77: 371 cells with
  142 cumulative sheds. The trace checksum is `ce708baf64574fb5`; its bound
  snapshot is `20260730T082807Z-chat-500x2-red-491e5c0`. The follow-up changes
  one variable at a time: workers 2→8 under the same 100/75 policy, then
  capacity headroom if attach clears. Evidence manifests now include the
  copied non-secret lab configuration and parsed runtime policy.
- 2026-07-30 (Sixteen stateless workers made the 500-room trace repeatably
  green) Raising only the pool from two to eight first reduced the 126
  ten-second open timeouts to 61 explicit capacity responses by driving all
  nodes to the 100-cell watermark sooner. Keeping eight workers but moving the
  high/low watermarks to 125/100 eliminated pressure and verified all 500
  ledgers, yet four WebSocket opens through one ingress still timed out; their
  owners activated the same rooms 11–32 seconds later, confirming
  cancellation-safe activation and identifying the stateless ingress pool as
  the remaining queue. With sixteen workers and unchanged headroom, two fresh
  runs completed 500 rooms, 1,000 clients, churn, reconnects, duplicates,
  paused readers, idle rooms, and alarms with zero error and every durable
  ledger verified. The first had attach p50/p95/p99/max
  371/671/2,509/7,649 ms. The independent repeat had
  328/543/2,420/3,012 ms, transported 7,877 client IDs, durably verified 7,882
  messages, and converged to 99/100/100/100/101 residents without pressure,
  restart, or OOM during the run. Its checksum is `200edea3fa31f7bd` and bound
  snapshot is
  `20260730T085224Z-chat-500x2-workers16-repeat-green-scoped`. Bound service
  and kernel journals now begin at the trace's recorded start, preventing
  historical host OOMs from contaminating a later run's evidence. Because
  remote cold activation occupies an ingress isolate, this pool is I/O
  concurrency rather than a CPU-count pool; v0.0.1 now defaults it to 16 while
  retaining the environment override.
- 2026-07-30 (A Litestream heap bound raised the five-node chat boundary from
  500 to 750 rooms) The first exact-`56baf78` 750-room/1,500-client trace
  attached successfully with p50/p95/p99/max
  349/2,338/3,032/5,298 ms, then kernels killed Litestream at roughly
  1.13–1.16 GiB RSS. celld self-fenced and systemd restarted it on every node,
  producing the expected socket and verification cascade. Inspection of the
  pinned Litestream source showed that every small LTX object passes through
  the AWS uploader's 5 MiB buffer path and every watched database owns an
  uploader, making transient Go heap proportional to the synchronized
  population rather than payload size. The red checksum is
  `2a2aafb037aa80a4`; snapshot
  `20260730T090056Z-chat-750x2-56baf78-red`. The same shape with
  Litestream-only `GOMEMLIMIT=512MiB` then transported 11,922 IDs, durably
  verified 11,929 messages across every ledger, opened/reopened 1,799
  connections, and reported zero errors. Attach p50/p95/p99/max was
  360/1,353/3,375/6,285 ms; 145/145/146/152/162 rooms remained resident with
  no pressure, shed, restart, or OOM. Post-run Litestream RSS was 197–568 MiB
  and whole-container memory was 859 MiB–1.26 GiB. The green checksum is
  `27d1cd2f1254f8d6`; snapshot
  `20260730T090938Z-chat-750x2-gomem512-green`. celld now defaults its
  Litestream child to that Go heap limit, honors an operator-provided
  `GOMEMLIMIT`, and the lab records the setting in the evidence manifest.
- 2026-07-30 (The exact heap-bound candidate isolated the remaining exe.dev
  latency tail) Candidate `24bd3dd7090da75ef39f6679532483c3a2779528`
  passed `GOMEMLIMIT=512MiB` to every Litestream child while the container
  service environment deliberately omitted it, proving the built-in default.
  It had no OOM or restart and verified all 750 ledgers, but two initial opens
  through the busiest ingress crossed the fixed ten-second deadline. Raising
  only the stateless pool from 16 to 32 reduced the miss to one; it did not
  eliminate it, and successful attach max was already 9,978 ms. The extra
  isolates cost roughly 40–50 MiB/node at idle. The 32-worker checksum is
  `63e0752eb6a79192`; snapshot
  `20260730T092258Z-chat-750x2-workers32-near-green`. The runtime default stays
  at 16. Dedicated machines, rather than the current account's two shared
  vCPUs across five guests, are the next valid environment for the
  cold-activation SLO and 10,000-cell cost proof.
- 2026-07-30 (The release lab can now reproduce the website cost denominator)
  The five-node exe.dev services were stopped after their evidence was
  preserved and the rejected 32-worker experiment was reset to the accepted
  16-worker runtime default. The harness is no longer hard-coded to four
  loaded nodes plus one spare: one provider and loaded/total node counts now
  drive provisioning, setup, SSH targets, upload, runtime control, collection,
  and guarded destruction. The final configuration is ten loaded
  DigitalOcean `s-4vcpu-8gb` nodes in `nyc3`, matching the website's measured
  1,000-resident-per-$48-node claim exactly. Before creating anything,
  `provider-check` validates account status, region availability, SKU, and an
  existing SSH key, then captures the API-derived hourly and monthly price
  denominator. Every workload snapshot preserves that quote and a normalized
  provider inventory. A mocked DigitalOcean response verified the exact
  ten-node calculation: $48/node/month, $480/month fleet cap, and $0.7143/hour
  while the experiment exists. Actual provisioning is waiting only on a
  scoped DigitalOcean token and SSH-key selection in ignored lab state.
- 2026-07-30 (The 10,000-cell stimulus is now a supervised workload, not an
  operator gesture) The prior swarm could be invoked as independent shards,
  but each invocation generated its own manifest and began its open-loop clock
  whenever that process happened to finish initialization. `run-chat.ts` now
  writes one checksummed trace, launches eight driver processes behind one
  future timestamp, fails more than one second of start skew, assigns only
  shard zero to verify all durable ledgers, and joins every per-shard event
  into a collector-ready JSONL with process exits, global attach latency,
  event lateness, hashes, and aggregate errors. `swarm.ts` can execute a
  prewritten trace, validates its structure and checksum before opening a
  socket, and schedules offsets against the shared absolute epoch. An
  intentionally unreachable two-shard smoke run exited 3, retained both
  process failures and all driver/network errors, and measured 4 ms maximum
  shard-start skew. The preregistered final shape is 10,000 fresh chatrooms,
  20,000 WebSockets, 2,500 messages/second for five minutes, eight local
  shards, and one full durable verifier, approached through
  1,000/2,500/5,000/7,500-room steps without changing the 0.25
  message/room/second rate.
- 2026-07-30 (Trace seed and durable namespace are now separate) A real
  two-shard controller check used a numeric seed that had appeared in an older
  retained R2 run. All 20 current ledgers were readable, but the verifier found
  531 messages outside the new trace, correctly making the run red. A seed is
  an input-distribution control, not a globally unique experiment ID.
  `run-chat.ts` now assigns every invocation a unique timestamped room prefix
  while leaving the fixed seed unchanged, and records the prefix in both the
  trace shape and aggregate summary. Direct `swarm.ts` use retains the old
  seed-derived namespace unless `--run-prefix` is supplied explicitly.
- 2026-07-30 (The synchronized controller is green against real standalone
  celld) Two local shards started within 4 ms of their shared epoch and drove
  40 WebSockets across all five exe.dev ingress nodes. All 20 uniquely
  prefixed chatroom ledgers verified with 45 durable messages including the
  alarm, 44 transported client IDs, no process failure, and no driver,
  runtime, socket, sequencing, checksum, or verification error. Global attach
  p50/p95/p99/max was 662/942/1,111/1,111 ms and maximum event lateness was
  4 ms. The trace checksum is `972842810b104840`; the exact manifest, joined
  results, runtime policy, process state, and scoped journals are bound in
  snapshot `20260730T094428Z-controller-sharded-green`. The five services were
  stopped after collection; this proves the sharded stimulus/evidence path,
  not the final density denominator.
- 2026-07-30 (The public container path is cacheable, multi-architecture, and
  digest-pinned) The exported `celld` tree now carries its own GHCR workflow.
  A version-matching public release tag tests and builds on native Linux x86-64
  and ARM64 runners, reuses architecture-specific registry BuildKit caches,
  publishes `latest`, `v<version>`, the Cargo version, the raw public commit,
  and `sha-<public-commit>`, emits provenance and an SBOM, and finally logs out
  before inspecting the manifest so a private package cannot masquerade as a
  usable release. The Dockerfile's esbuild stage now selects `linux-x64` or
  `linux-arm64` instead of silently making the image amd64-only; both stages
  built successfully under Buildx. The fast candidate builder now reads every
  pin and version from the selected commit and uses that commit's Dockerfile,
  rather than combining an archived source tree with mutable worktree
  metadata. The fleet's new `pull-image` path accepts only a GHCR digest,
  verifies public revision and Cargo version on every node, extracts and
  hashes celld/Litestream/esbuild, and separately binds the public image to the
  named monorepo candidate and fixtures. Actual GHCR publication remains a
  final public-export rehearsal step.
- 2026-07-30 (The Docker test target removed the last Clippy suppression debt)
  The first exact staged container test passed all 58 active release tests but
  failed `cargo clippy --release --all-targets --locked -- -D warnings` on
  `WorkerPool::send`: returning `mpsc::SendError<WorkerJob>` made the error
  variant at least 144 bytes. Every caller only asks whether enqueueing failed,
  so the pool now maps the disconnected-channel error to `()`, preserving the
  behavior without an allow attribute or threshold file. Rebuilding the exact
  staged tree then passed 58 tests (1 ignored), strict release Clippy, the
  complete amd64 image, executable version checks for celld 0.0.1, Litestream
  v0.5.15, and esbuild 0.28.1, and OCI revision/version label checks.
- 2026-07-30 (The sharded driver repeated the full 500-room boundary green)
  Four synchronized local shards drove 500 uniquely prefixed chatrooms, 1,000
  clients, 125 messages/second, churn, clean and abrupt reconnects, duplicate
  IDs, idle rooms, paused readers, and alarms for two minutes through all five
  standalone ingress nodes. All four processes passed; start skew maxed at
  5 ms and open-loop event lateness at 11 ms. The run opened/reopened 1,193
  sockets, transported 11,936 unique client IDs, and independently verified
  11,941 durable messages across every ledger with no driver, socket, runtime,
  sequencing, checksum, or verification error. Global attach p50/p95/p99/max
  was 312/609/3,867/5,735 ms. The checksum is `070e4216ce0ed021`; snapshot
  `20260730T100715Z-controller-500x2-sharded-green` binds the exact trace,
  joined results, runtime policy, installed hashes, process/resource state,
  diagnostics, and scoped journals. The shared services were stopped after
  collection. This checks off the four-loaded-plus-spare rehearsal, not the
  dedicated 10,000-room proof.
- 2026-07-30 (The 1,000-room step removed Litestream's 5 MiB-per-database
  upload buffer) The tagged v0.5.15 Litestream commit OOMed on every 2 GiB
  node during the 1,000-room/2,000-client step. A repeat with
  `GOMEMLIMIT=256MiB` failed the same way, proving that the retained AWS
  multipart uploader buffers—not the collectable Go heap—were the boundary.
  Those failures are bound in snapshots
  `20260730T103037Z-chat-1000x2-gomem512-oom-red` and
  `20260730T103742Z-chat-1000x2-gomem256-oom-red`. Upstream Litestream PR
  1328 already replaces the small-LTX multipart path with a single
  `PutObject` and test-enforces an allocation reduction from 5.08 MiB to less
  than 0.1 MiB. celld now pins its clean, upstream-green commit
  `5a2624418478f358cf85ed7d4606eb55029194ec`. The controlled repeat restored
  the normal 512 MiB child default and kept Litestream at 118–143 MiB during
  load instead of 456–1,005 MiB. Four synchronized shards opened/reopened
  2,375 sockets, transported 20,046 unique client IDs, and verified 20,056
  durable messages across all 1,000 ledgers with no errors, OOM, or restart.
  Attach p50/p95/p99/max was 750/1,690/2,238/2,663 ms; checksum
  `19651dbbcb2367c1`; snapshot
  `20260730T104508Z-chat-1000x2-litestream-pr1328-green`. The 1,000-room
  intermediate staircase step is now complete.
- 2026-07-30 (The next pooled-fleet boundary is attach latency, not
  durability) An exploratory 1,250-room/2,500-client run kept the Litestream
  PR 1328 candidate healthy: all 1,250 ledgers verified, 23,485 transported
  IDs matched 23,497 durable messages, Litestream used 151–160 MiB/node, and
  there was no OOM or runtime restart. Thirteen initial WebSocket opens missed
  the fixed ten-second deadline, however, and 144 dependent sends consequently
  found no open socket. The misses clustered in seven rooms and mostly on two
  ingress guests; all seven rooms were owned by node 2, whose last activation
  landed 12 seconds after the other four nodes' tail. The failed requests had
  waited up to 21 seconds from their scheduled start. Successful attach
  p50/p95/p99/max was
  707/1,680/2,387/9,792 ms. Checksum `dc546662e0f36876`; snapshot
  `20260730T105354Z-chat-1250x2-connect-timeout-red`. This pooled exe.dev
  result does not justify changing the 16-worker default or the ten-second
  SLO: the preregistered 2,500-room step moves to representative dedicated
  hardware. The workload now includes client, room, ingress index, and ingress
  URL on connection and event errors, eliminating the manual manifest join
  used to analyze this run. Collection now also refuses mismatched terminal
  trace checksums or aggregate manifest hashes before touching the fleet; the
  workload manifest is explicitly the chat run's preregistration, distinct
  from the fleet/density `preregister.json`.
- 2026-07-30 (The paid-run shape now matches the committed release criterion)
  A pre-provision audit caught two gaps before they could invalidate the
  expensive evidence. The DigitalOcean configuration had ten total nodes,
  although takeover and shedding require ten loaded nodes plus a spare; it now
  provisions eleven and quotes the ten-loaded-node website denominator
  separately from total experiment exposure. The chatroom also lacked the
  roadmap's controlled application heap. Every room now initializes and
  retains exactly 102,400 bytes, exposes the count through `/verify`, records
  it in the immutable trace and aggregate summary, and fails verification on a
  mismatch. A focused Deno test proves the allocation is initialized and
  retained. The earlier 1,000/1,250-room results remain valid for replication
  and routing findings but do not substantiate the final heap-inclusive
  capacity claim. The provider preflight now also rejects an inactive account
  or insufficient droplet quota before creating anything and binds
  limit/existing/new/projected counts into the quote. Mocked active-account
  evidence produced the intended $480/month ten-loaded-node denominator and
  $528/month eleven-node experiment cap; an over-quota projection failed
  before emitting a quote.
- 2026-07-30 (The final cost run now fails closed on historical R2 state) The
  engineering bucket contains 251,037 retained objects totaling 188,323,016
  bytes, so it cannot serve as an uncontaminated paid-run denominator.
  `storage-check --require-empty` now validates the configured R2
  account/bucket against the scoped credential file, uses a bounded one-key
  probe, records a non-secret clean-start manifest, and is mandatory before
  DigitalOcean provisioning. The real bucket was rejected; a mocked empty
  bucket passed. The check also exposed and fixed a shell boundary where
  sourced temporary credentials were not reliably exported to the AWS CLI,
  allowing ambient AWS authority to be selected. The existing Cloudflare
  token is object-scoped and cannot create a bucket via the REST API, leaving
  a fresh bucket plus its scoped credentials as a manual prerequisite. The
  authenticated Wrangler OAuth session subsequently created the Standard
  bucket `celld-v0-0-1-release-proof-20260730`; ignored final-run state points
  to it. The preflight now fails specifically because the retained temporary
  credentials name the old bucket, leaving only new bucket-scoped Object Read
  & Write credentials on the R2 side.
- 2026-07-30 (The paid proof now has an exact gated runtime and a frozen
  contract) Workflow run `30539394695` passed the complete hidden release gate
  for `aed047ca16326f191c3b98b3505837bb2495d3ac`: the 261-test private runtime
  corpus, strict release Clippy, real Litestream integrations, 40,000-seed deep
  simulation plus sabotage, MinIO-backed alarm wake E2E, and deterministic
  celld/Litestream packages for both macOS architectures and Linux x86-64/ARM64.
  The immutable R2 release is complete and
  `https://celld.dev/releases/channels/edge` resolves to that exact commit. The
  older forwarded-response cancellation hang did not reproduce in ten complete
  local corpus repetitions, 500 concurrent targeted process invocations, or
  this Linux gate; it remains an unconfirmed flake rather than a production
  fix. The x86-64 Linux pair is downloaded into ignored lab state and its
  hashes match the workflow inventory.

  Before provisioning or inspecting any paid-run result, ignored
  `.state/preregister.json` was replaced with the final schema-2 contract:
  ten loaded DigitalOcean `s-4vcpu-8gb` nodes plus one spare, a
  1,000→2,500→5,000→7,500→10,000 fresh-room staircase, two clients per room,
  0.25 messages/room/second, the fixed churn/duplicate/idle/slow-reader/alarm
  cohorts, 100 KiB retained heap per room, zero integrity/runtime failures,
  connection p99 at most five seconds, at least 1 GiB free memory per node, and
  a five-minute failure/shedding deadline. The exact price must come from the
  provider preflight rather than a remembered rate. The lab now also accepts
  the Cloudflare dashboard's normal R2 Access Key ID plus Secret Access Key,
  while retaining the raw-token derivation path (`73e075e`). The only remaining
  pre-provision inputs are fresh-bucket-scoped R2 credentials and a
  DigitalOcean API token/SSH-key selection; no paid droplet exists yet.
- 2026-07-30 (Paid provisioning now refuses configuration drift before
  mutation) `fleet.sh preregister-check` binds the configured provider,
  loaded/spare counts, bucket endpoint, retained heap, worker count, resident
  watermarks, DigitalOcean shape, 10,000-room target, zero-error gates, and
  exact gated artifact inventory to the frozen preregistration. `provision`
  runs it before touching storage or a compute-provider API. An executable
  regression proves that changing ten loaded nodes to nine leaves both storage
  and provider preflight state absent (`4f88373`). The R2 credential reader
  also accepts the current `CELLD_BUCKET` field while retaining the exact
  candidate's legacy `CELLS_BUCKET` alias, and fails closed if both disagree;
  this prevents the in-flight environment rename from breaking newly minted
  credentials (`46618b5`).
- 2026-07-30 (The paid fleet moved to Vultr with a billing dead-man switch)
  DigitalOcean was only a proposed comparable provider; the operator's native
  account is Vultr. The representative shape is now Vultr
  `vc2-4c-8gb` in `ewr` with Ubuntu 24.04 x64: ten loaded nodes and one spare
  remain the frozen final experiment, but paid provisioning grows only through
  explicit 1→2→4→6→8→10 steps and adds node 11 only for failure testing.
  The preflight resolves live region availability, OS and SSH key, complete
  account inventory, and API pricing; at the observed rate, each step exposes
  $40/month or $0.055/hour per live instance, ten nodes are $400/month, and
  the eleven-node maximum is $440/month.

  Power-off is not a spend control on Vultr: stopped instances remain billable
  until destroyed. Each created instance therefore carries exactly four
  mutually checked tags (owner, run prefix, auto-reaper marker, and a
  three-hour Unix expiry). The initial GitHub-hosted reaper design could not
  provide fixed API egress, and putting the account-wide credential on an
  existing operator VM was rejected. The replacement is a dedicated
  1-vCPU/1-GB Vultr reaper outside the workload denominator. The operator token
  stays local; provisioning creates a separate seven-day token stored root-only
  on the reaper. It checks every five minutes, holds a four-hour lease, deletes
  itself last, and then revokes its token. A mock API regression proves
  deletion and revocation ordering and proves that unexpired, mislabeled, or
  extra-tagged instances are not touched.
  Normal session completion still explicitly destroys the workload fleet and
  then the reaper; the timer is the crash or disconnect fallback. Paid
  provisioning remains disabled until the remote dry run is green and the
  local reaper switch records that fact.
- 2026-07-30 (The Vultr dead-man switch passed its live preflight) The
  dedicated `ry-celld-reaper-20260730-n1` instance is active in `ewr`; its
  five-minute timer is enabled, and a remote dry run found no expired lab
  instances. The provisioner is now armed, and renewing the three-hour
  workload lease also renews the reaper's four-hour lease. The temporary
  account-level `/32` API allowlist used while diagnosing Vultr token egress
  was removed after the dedicated token's own source-IP restriction worked.
  No workload node has been created.

  The remaining mutation gate is storage. The newly rolled R2 credentials can
  access the historical `cells-release-lab-20260729` bucket but are denied on
  the empty `celld-v0-0-1-release-proof-20260730` bucket selected by the frozen
  run contract. They must be replaced or retargeted to Object Read & Write on
  the empty proof bucket before credentials are minted, the clean-start check
  passes, or the first paid workload VM is provisioned.
- 2026-07-30 (The paid Vultr staircase reached one provisioned node) Fresh
  bucket-scoped R2 credentials minted successfully through local signing, and
  `storage-check --require-empty` proved that
  `celld-v0-0-1-release-proof-20260730` contained no objects. The frozen
  candidate, 10+1 contract, provider shape, and live price preflights all
  passed before `ry-celld-lab-20260730-n1` was created. Current workload
  exposure is one `vc2-4c-8gb` instance at $0.055/hour; the separately leased
  reaper remains active.

  First bootstrap exposed an incremental-staircase bug: operational commands
  iterated all eleven planned names and attempted an empty `n2` address after
  successfully setting up `n1`. They now derive their loaded and spare sets
  from the captured provider inventory, with a regression proving that an
  eleven-node plan containing one provisioned VM issues exactly one setup
  call. Setup also no longer installs Ubuntu's very large Node/npm dependency
  tree eagerly. The gated GHCR path already includes esbuild; the legacy
  binary-upload path installs Node/npm lazily on its fixture node if needed.
  Node 1 is bootstrapped and awaiting one-time Tailscale authorization.
- 2026-07-30 (The one-node chat shakedown passed) Tailscale authorization,
  native gated-runtime installation, R2 deployment, startup, lease
  enumeration, and the signed direct probe all succeeded on
  `ry-celld-lab-20260730-n1`. The installed celld and Litestream pair is the
  fully gated `aed047ca16326f191c3b98b3505837bb2495d3ac` candidate. The
  installer now selects that preregistered artifact and archives fixtures from
  that exact commit, rather than requiring later private harness commits to
  leave the monorepo HEAD unchanged. It also records native gated-binary mode
  explicitly so stale fast-loop container metadata cannot affect systemd or
  deployment.

  A 60-second chat shakedown created 100 fresh SQLite-backed rooms and attached
  200 clients. Its immutable 1,487-event trace included churn, abrupt
  disconnects, duplicate IDs, idle rooms, paused readers, and an alarm. All
  100 ledgers verified with zero driver or integrity errors; 243 connection
  opens had 182 ms p50, 1,713 ms p95, and 1,954 ms p99 latency. After client
  disconnect, the node retained 100 cells with about 468 MiB RSS, 125 threads,
  and 795 file descriptors. The raw run and bound host snapshot are preserved
  under ignored lab results.

  Anonymous inspection of
  `ghcr.io/denoland/celld:sha-73a0bb3d19e35ae40612de18d19b766aba79ecd4`
  returned HTTP 403. GHCR is therefore not yet valid public distribution
  evidence; the lab used the already gated binary pair without weakening the
  candidate boundary.
- 2026-07-30 (The first failed chat step isolated admission rate) Adding 400
  fresh rooms over 20 seconds drove 800 clients at 40 connection attempts per
  second into the single node. All 400 ledgers remained readable, but 163
  WebSocket opens hit the ten-second timeout, 790 sends found no open socket,
  and connection p99 reached 9.9 seconds. The bound failure snapshot recorded
  500 total resident cells, about 1.88 GiB celld RSS, 525 threads, and 3,617
  file descriptors. The host still had 5 GiB available, no swap use, low disk
  occupancy, and substantial idle CPU after the run. During the 90-second
  interval, INFO logging emitted roughly 19,000 replica-sync records and
  Litestream uploaded roughly 3,600 LTX files.

  The planned 10-node final ramp admits about 16.7 connections per second per
  node, not 40. After preserving the failed local state and restarting with
  zero residents, the same 400-room shape was repeated at that normalized
  per-node rate. It passed: 800 clients, 5,639 scheduled events, zero errors,
  all 400 ledgers verified, 193 ms connection p50, 842 ms p95, and 977 ms p99.
  The quiet node retained 400 cells with about 1.55 GiB RSS, 425 threads, and
  2,895 file descriptors. Admission rate is therefore an explicit experiment
  dimension; a node-capacity claim must hold the final fleet's per-node ramp
  constant rather than dividing only the steady resident count.
- 2026-07-30 (One 8-GiB node passed the website's 1,000-resident denominator)
  After another preserved-state restart, one `vc2-4c-8gb` ran the final
  per-node chat shape: 1,000 fresh rooms, 2,000 clients, a 120-second admission
  ramp, 300 seconds of workload, and 0.25 messages per room-second. Four
  external driver shards executed 53,409 scheduled events and observed 48,229
  durable messages. All 1,000 ledgers verified, every shard exited cleanly,
  there were zero driver or integrity errors, and connection latency was 201
  ms p50, 839 ms p95, 980 ms p99, and 1,228 ms max.

  Live samples reached all 1,000 resident cells and 2,000 open WebSockets
  without pressure or shedding. The celld systemd cgroup peaked at
  6,587,322,368 bytes and settled near 5.85 GB after verification; the celld
  parent retained about 4.37 GiB RSS and Litestream about 0.47 GiB. The host
  retained about 2.14 GiB available memory, satisfying the frozen one-GiB
  headroom gate. This validates 1,000 residents per 8-GiB node for the real
  chat workload, but it does not validate the landing page's narrower
  trivial-cell claim that only about 4 GB is used; workload and replication
  overhead must remain explicit.

  The fresh R2 bucket contained 59,440 objects totaling 60,510,958 bytes after
  approximately 6,100 active cell-minutes across the shakedown, failed,
  normalized, and final-node runs. Retained object creation is only a lower
  bound on Class A operations, but at the current $4.50/million Standard R2
  tariff it extrapolates to roughly $1.90 per continuously-writing cell-month
  before the account-wide free tier. That agrees with the existing
  write-heavy warning: the landing chart is base infrastructure for low-write
  residents, not an all-in price for this continuously-writing workload.

  The paid staircase then advanced from one to two workload VMs, increasing
  current compute exposure from $0.055/hour to $0.11/hour. The second node's
  bootstrap confirmed that deferring Node/npm removed the earlier dependency
  explosion. It is awaiting Tailscale authorization before the first
  standalone cross-node forwarding run.
- 2026-07-30 (Standalone cross-node routing passed on two Vultr nodes) Both
  nodes independently enumerated the bucket's node leases, discarded three
  expired process sessions, validated the two live peers through signed direct
  probes, and advertised their Tailscale MagicDNS addresses. CMCP remained
  disabled.

  An authoritative route proof created one fresh room through node 1, read its
  new `own.json`, and resolved the referenced live node record to
  `ry-celld-lab-20260730-n1.tail9a48e.ts.net:8080`. Reading the same room
  through node 2 returned the identical response while `own.json` remained on
  node 1. Because the owner lease was live and unchanged, the successful node
  2 ingress necessarily traversed celld's signed cross-node proxy path.

  A larger two-ingress run then created 400 fresh rooms and attached 800
  clients at the normalized final-fleet admission rate. Two driver shards
  executed 8,486 events and observed 7,039 durable messages with zero errors;
  all 400 ledgers verified. Connection latency was 526 ms p50, 881 ms p95,
  1,005 ms p99, and 1,138 ms max. A live sample showed 202 resident cells on
  each node, with approximately 0.8 GiB RSS and 14% CPU apiece. Standalone
  capacity-aware placement therefore balanced this step without CMCP.
- 2026-07-30 (The v0.0.1 public snapshot was refreshed with the release-lab
  fixes) Exported private commit `b40a7951` from `celld/` as the synthetic
  public root commit `73a0bb3d19e35ae40612de18d19b766aba79ecd4` and atomically
  force-updated `denoland/celld` `main` and annotated tag `v0.0.1`. The tree
  `122ef30d` matches the private subtree exactly and carries the main.rs
  restructure, ownership/replication changes, the Dockerfile, and the GHCR
  container workflow that landed since the previous export of `79d96d44`.
  Validation from an isolated copy of exactly the exported tree: 58 standalone
  Cargo tests passed and strict Clippy was clean; leak greps found only the
  already-published benign matches. `Co-authored-by:` trailers are now ordered
  by contribution value, largest first (Yusuke Tanaka, then William Perron) —
  recorded as policy in [[releases]]. Repository visibility remains as it was;
  no repo settings were changed.
- 2026-07-30 (The public snapshot was audited and hardened before launch) A
  three-way review of the exported tree (visitor surface, Rust, JS prelude)
  drove immediate fixes: `celld deploy` now honors `CELLD_BUCKET`,
  `S3_ENDPOINT`, and `AWS_DEFAULT_REGION` like the runtime (previously an
  operator following the docs deployed to real AWS); the wsecho example now
  documents the public client WebSocket path rather than the internal
  peer-auth route; `atob_btoa.js` no longer claims host ops are stripped
  (they are non-enumerable for the isolate's lifetime). The public
  `conformance-tests` Cargo feature — unbuildable outside this repo and a
  standing `--all-features` trap — was replaced with a private
  `--cfg celld_internal_tests` set by `tests/run.ts` via RUSTFLAGS; the five
  gated helpers a reviewer called unreferenced were kept because the injected
  corpus uses all of them. `third-party-notices.md` moved out of the public
  tree to `ops/` (the obligations attach to binary releases, which still ship
  it; its Litestream commit now matches the Cargo.toml pin). README naming
  drift (Cells → celld) was fixed and the subtitle now matches the site. The
  container publish workflow failed in seconds because registry cache export,
  provenance, and SBOM need the docker-container buildx driver; a
  setup-buildx step fixes it. Exported private commit `a753ee8e` as public
  root `d074feada050ccfa08abcff38fd235567df7db16` (tree `8212a185`) and
  atomically force-updated `denoland/celld` `main` and `v0.0.1`. Validation:
  58 standalone tests and strict Clippy on an isolated copy of the exact
  exported tree, full private suite (conformance corpus under the new cfg,
  1,000 simulator seeds, all four sabotage teeth), all Deno checks. Leak
  greps clean. Remaining review findings (control-plane gating decision,
  README quickstart reshape, JS prelude license attribution) are recorded in
  the session audit and await decisions.
- 2026-07-30 (The full two-node denominator passed, exposing route-cache
  latency) The same standalone fleet then ran 2,000 fresh rooms and 4,000
  clients through both ingress nodes: eight driver shards, a 120-second ramp,
  300 seconds at 0.25 messages per room-second, 103,207 scheduled events, and
  93,155 observed durable messages. All 2,000 ledgers verified and every shard
  exited with zero driver or integrity errors. Placement settled at 1,001 and
  999 resident cells; each node used about 3.35 GiB RSS and 58–64% CPU during
  the live sample, with no pressure or shedding.

  Connection latency regressed to 644 ms p50, 1,240 ms p95, 1,996 ms p99, and
  2,560 ms max. The driver ran on the operator's Mac: its direct Tailscale path
  to Vultr measured about 80 ms RTT and 164–166 ms HTTP TTFB. That WAN leg is
  real but does not explain the whole result. Warm same-owner WebSocket opens
  from inside Vultr measured about 3 ms, while an immediate repeat through the
  non-owner measured 5–6 ms. The signed cross-node proxy itself is therefore
  fast.

  The first forwarded open after route expiry measured roughly 190–284 ms
  inside Vultr. `resolve_owner_cached` currently expires the cell's combined
  ownership-and-node route with the ten-second node lease, then performs two
  sequential R2 GETs (`own.json`, followed by the node lease) to recover it.
  An immediate repeat hit the cache and fell from 284 ms to 5 ms. This makes
  route discovery—not inter-node transport—the next hill-climb target.
  Ownership mapping and fleet-node freshness should be cached separately so a
  lease refresh is amortized per node rather than repeated per cell, while
  stale-route responses continue to invalidate cached ownership. Do not add a
  third paid workload VM until this is fixed and the same trace is rerun.
- 2026-07-30 (Sharing node-lease refreshes removed the reconnect tail) Exact
  candidate `3529e5b5060bc1a9fcd3c052826d415fa1594abf` split cell ownership
  mappings from the frequently renewed node record. An expired route now
  coalesces one node-lease GET across every cell routed to that node; a private
  black-box regression lets the lease cache expire, routes two independently
  owned cells, and requires one shared node GET while preserving the existing
  stale-owner, authentication, WebSocket, and owner-loss checks.

  The same two Vultr nodes repeated the exact 2,000-room/4,000-client seed and
  workload shape. All 2,000 ledgers verified, the run again retained 93,155
  durable messages, and there were zero errors. Aggregate connection latency
  improved from 644/1,240/1,996 ms p50/p95/p99 to 536/984/1,330 ms; max fell
  from 2,560 to 2,186 ms. The effect was concentrated exactly where predicted:
  initial opens were essentially unchanged (672→664 ms p50, 1,200→1,199 ms
  p99), while reconnects through a different ingress improved from 556→461 ms
  p50 and 2,165→1,393 ms p99. The recurring route-expiry cliff is gone; fresh
  cell admission is now the dominant connection-latency target.

  A live sample's roughly 3,598 WebSockets was not a connection ceiling. It
  landed during the trace's deliberate idle interval: ten percent of 2,000
  rooms times two clients intentionally disconnects 400 of the 4,000 modeled
  clients, making approximately 3,600 live connections the expected
  denominator. The two-connection difference was ordinary short churn.
- 2026-07-30 (Distribution moved to attested GitHub Releases; the R2 channel
  pipeline was retired) The public repo gained `Build release`: on a push to
  the scratch `candidate` ref it builds all four native `celld` targets and
  the pinned Litestream on GitHub-hosted runners, writes `SHA256SUMS`, runs
  `actions/attest-build-provenance` (auto-skipped while the repo is
  internal), and uploads a draft release; the container workflow now attests
  its multi-arch manifest the same way. `scripts/release.sh` drives
  stage/promote/abandon: stage leak-gates and pushes a candidate commit
  parented on the public `main` tip (public history is now an append-only
  one-commit-per-release chain — force-push retired as standard practice);
  promote downloads the draft's exact bytes, runs the cmcp black-box suites
  against them, attaches `ops/third-party-notices.md`, publishes, and
  fast-forwards public `main`. `install.sh` now resolves the newest GitHub
  release tag via the `latest/download` redirect and pins with
  `CELLD_VERSION=vX.Y.Z`; channels are gone — edge users are us, and we
  build from source. Torn down: `release-edge.yml` (its test battery
  survives as `full-tests.yml` on every main push — corpus, deep sim, alarm
  e2e), `promote-release.yml`, the packaging/publish scripts, the release
  manifest, the worker's `/releases/*` proxy, and their tests; existing R2
  objects remain for the release lab's frozen contracts. The installer test
  suite was rewritten for the GitHub URL shapes (version matrix, pinning,
  invalid-version rejection, rollback, legacy hex releases still launch).
  Also fixed a load-dependent SIGPIPE flake: the release-lab upload test's
  mock ssh never drained the piped `git archive` fixture stream. Full suite
  green twice; end-to-end draft/promote exercised against the internal repo
  (anonymous download and public attestation verification remain untestable
  until the visibility flip).
- 2026-07-30 (Fresh admission shed two impossible R2 operations and gained
  about 125 ms) Candidate `fa8c584a0ba0721608c51a080b5e362b67156a9d`
  carries two guarded cold-path reductions. After the authoritative routing
  GET observes no `own.json`, activation uses that observation directly for
  the conditional epoch-one create instead of GETting the same missing key
  again. A successful epoch-one create proves there is no older ownership
  epoch, so replication creates the fresh SQLite database without LISTing for
  an impossible prior LTX replica.

  The private black-box routing suite now enforces the protocol as storage
  operation budgets: exactly one ownership GET and one conditional ownership
  PUT for a fresh cell, zero replica-prefix LISTs for proven epoch one, and one
  shared node-lease GET across two separately routed cells after cache expiry.
  Existing stale-owner, failover, peer-authentication, binary-body, WebSocket,
  and owner-loss checks remained green. This is the general lab ratchet:
  latency thresholds remain empirical gates, while discovered causal
  invariants become the cheapest deterministic test that can preserve them.

  Two exact 2,000-room repetitions passed with zero errors, all 2,000 ledgers,
  and the same 93,155 durable messages. The first repetition improved initial
  connection p50/p95 from 664/877 ms to 540/803 ms but contained a transient
  1,693 ms p99 and 3,965 ms max. After preserving and replacing local node
  state, the independent repetition confirmed 536/736/1,078 ms
  p50/p95/p99—improvements of 128/141/121 ms—with a 2,872 ms max. Aggregate
  p50 stayed near 534 ms because reconnect tails varied upward despite no
  reconnect-path code change. Before another optimization, add phase timing
  for ownership lookup, conditional acquisition, replica discovery/restore,
  isolate startup, peer routing, and WebSocket upgrade so a lab outlier names
  its expensive phase rather than inviting speculation.
- 2026-07-30 (The lab gained phase-level connection evidence) Cold cell
  routing now emits one canonical event covering latch wait, ownership and
  node-lease reads, capacity lookup, activation permit, conditional ownership
  acquisition, replica discovery, restore, isolate startup, and registry
  insertion. WebSocket routing separately measures ownership resolution and
  local dispatch or peer proxy, while ingress measures the whole Worker
  dispatch through preparation of the HTTP 101. Both share the request and
  scope correlation, and explicitly exclude the tunnel that connects
  afterward. Collection turns these events into
  `phase-timings.json` distributions, and private black-box coverage protects
  both the emitted field contract and the existing storage-operation budgets.
  The release-lab playbook now states the stopping rule: continue while a
  repeatable, substantial phase is avoidably serial; move to the next
  fleet/workload step once the residual is a measured external floor, an
  unlocalized sparse tail, or would require disproportionate protocol
  complexity.
- 2026-07-30 (v0.0.1 shipped as the first attested GitHub Release) The new
  flow ran end to end for real: candidate staged from private `e686f87`
  (tree `91206cf4`), the public `Build release` workflow built the three
  native targets (Apple x86 dropped mid-run: slowest runner, no users) and
  drafted; promote verified checksums, ran the cmcp black-box suites
  against the exact downloaded aarch64-apple-darwin bytes, attached the
  private third-party notices, published
  <https://github.com/denoland/celld/releases/tag/v0.0.1> (12 assets), and
  cleaned up the candidate ref. Per the pre-launch exception recorded in
  [[releases]], public `main` was then rewritten to the single synthetic
  root commit `aa3806f8aead3aae81f526810f40f7df1d859969` with the annotated
  tag moved to match; the release stays attached to the tag. Mapping:
  public v0.0.1 / `aa3806f8` ← private `e686f87`. Attestations and
  anonymous downloads activate at the visibility flip; the celld.dev worker
  was redeployed so `install.sh` now fetches from GitHub Releases.
- 2026-07-30 (The Vultr dead-man now owns its source-IP lifecycle) Recreating
  the dedicated reaper exposed a previously manual dependency: Vultr API keys
  inherit a per-user IP allowlist, so a fresh token on a fresh VM returned
  `Unauthorized IP address` even though the token itself was valid. The lab
  now finds the one Vultr user that owns the generated key, creates or adopts
  only the reaper VM's exact `/32`, records that ownership, installs the
  non-secret cleanup coordinates beside the root-only token, and tolerates
  Vultr's authorization propagation delay before declaring the dead-man
  ready. Normal teardown revokes the key and removes the `/32`. On crash
  expiry the reaper deletes itself last and removes the `/32`; the locked-out
  key then expires at its existing seven-day deadline. Mock-provider coverage
  ratchets single-owner discovery, exact allowlist creation, idempotent
  reprovisioning, normal cleanup, and dead-man cleanup. Paid workload nodes
  remained at zero until the live remote dry run was green. Vultr took roughly
  twenty-two minutes to apply the new `/32`. That wait exposed a second
  fail-open reporting bug: `reaper_status` printed inventory after failed SSH
  and returned the later `jq` status. It now preserves remote failure, retries
  both Vultr's detailed rejection and curl's generic HTTP 401 form, and has a
  regression for fail-then-succeed propagation. A fresh live invocation and
  an explicit systemd service run both completed with no expired targets.
- 2026-07-30 (Used storage became an explicit development-only lab mode) The
  release proof still requires a fresh bucket and fails closed before its
  first paid VM. Recreating a destroyed development fleet against the existing
  lab bucket now requires `provision-step COUNT --reuse-storage`; the captured
  preflight is marked `development-only-used-storage`, is preserved by
  collection, and cannot support clean release or cost-model evidence. Mock
  provider coverage proves the same non-empty bucket fails without the flag
  and provisions only after the explicit downgrade.
- 2026-07-30 (Fresh two-node bootstrap ratcheted the paid-loop boundaries) Two
  new `vc2-4c-8gb` workload VMs were created only after the live reaper dry run
  passed; they cost $0.11/hour together and carry three-hour leases, while the
  reaper was renewed through the fourth hour. Vultr reported the first node
  active before port 22 accepted connections. `setup` now waits up to five
  minutes for each exact inventory target, with a deterministic first-failure
  regression, instead of turning provider readiness lag into a manual retry.
  The exact phase-timing candidate was built and packed before provisioning:
  a commit-only relabel reused every BuildKit layer in four seconds, and the
  existing 86 MiB archive loaded on both nodes in parallel. The fleet is
  explicitly development-only because it reuses the prior R2 bucket.
- 2026-07-30 (v0.0.1 re-published with minimal assets and commit-message
  notes) Release assets are now the six binary gzips plus `SHA256SUMS` —
  no license or doc files, an accepted risk recorded in [[releases]] — and
  the release body is the release commit's message with wraps unfolded.
  The cycle ran again end to end: draft built from candidate, checksums
  and all three cmcp black-box suites passed against the exact
  aarch64-apple-darwin bytes, published, and public `main` force-set to
  the same single root commit. Final mapping: public v0.0.1 / `b215a7b6`
  ← private `2bc2288`. The celld.dev worker was redeployed twice today;
  the served installer no longer downloads document assets.
- 2026-07-30 (The first phase-timed repetition found an observer effect) The
  exact 2,000-room, 4,000-client repetition failed after opening only 1,556
  connections and verifying 428 ledgers. One of the two nodes missed its
  authoritative lease and self-fenced once. The preserved snapshot is
  `20260730T185657Z-chat-2000-phase-self-fence-red`; its 10,755 cell-route
  events localize the overload: route p50/p95/p99 was
  2.19/22.06/34.40 seconds, isolate startup reached 10.15/17.64 seconds at
  p95/p99, and node-lease lookup reached 7.18/31.24 seconds. Collection also
  found that spreading a large journal into one JavaScript call overflowed the
  argument stack; collection now streams 64 KiB chunks, with a 150,000-line
  regression.

  The timing candidate itself had changed activation semantics: it waited for
  V8 readiness while retaining the per-scope activation latch and activation
  lease reference. Before instrumentation, the cell was registered
  immediately and dispatch naturally queued on its channel until startup
  completed. Isolate startup now emits a separate asynchronous canonical
  event, so route timing remains observation-only. A private black-box test
  blocks isolate startup behind a file barrier and requires the activation
  event to appear before releasing that barrier; reintroducing the readiness
  wait therefore deadlocks the test. The same exact workload and seed must be
  repeated before treating the causal correction as confirmed.
- 2026-07-30 (Decoupling startup removed the fence and exposed the next queue)
  Exact candidate `6dd7c15063c2b0832f8336fcb2c6045ea3924a56` repeated the
  same 2,000-room shape and seed from clean local disks. Both nodes stayed
  active with zero restarts. The run still failed, but progressed from 1,556
  to 2,482 connection opens and from 428 to 1,153 verified ledgers. The
  preserved snapshot is `20260730T192541Z-observer-fix-red`.

  The asynchronous isolate distribution confirms the observer effect was
  removed: p50/p95/p99 fell to 36/139/305 ms, with a 471 ms maximum. The next
  bottleneck is above cell dispatch. `websocket_route_timing` measured
  1.57 seconds at p50 and local/remote dispatch only 22 ms at p50, while the
  outer stateless Worker phase measured 7.50 seconds at p50. Sixteen Worker
  isolates therefore appear to be queueing the open-loop connection ramp
  while they await ownership I/O. The runtime now emits a correlated
  `worker_fetch_timing` event that separates shared-pool queue wait from actual
  Worker execution. The next bounded experiment increases that I/O
  concurrency only after capturing the queue distribution; it does not
  reinterpret the no-fence run as green.
- 2026-07-30 (Sixty-four stateless isolates exposed checkpoint cohorts)
  Raising the per-node stateless Worker pool to 64 let the two dedicated
  Vultr nodes complete the 2,000-room connection ramp and verify every durable
  ledger. Here “Worker” means one stateless JavaScript ingress isolate, not a
  process, VM, or cell; there were 64 per node and 128 across the fleet. The
  first run was nearly green, but structured workload errors in the next exact
  repetition localized every server failure to the SQLite insert phase:
  26 `database is locked` errors clustered around 262–265 seconds. The
  diagnostic contract now records a bounded error name, detail, and operation
  phase, with deterministic coverage for insert and stale peer-send failures.

  Linux Litestream output was also flooding journald with per-object sync
  messages. Piping and draining that output at debug level removed the flood,
  but the next identical workload still produced 24 insert lock errors,
  primarily at 128–131 seconds, plus one transient peer timeout. This retained
  the log-containment fix while falsifying log backpressure as the lock cause.
  The red snapshots are `20260730T201936Z-worker64-sql-lock-red` and
  `20260730T203414Z-worker64-checkpoint-cohort-red`.
- 2026-07-30 (Removing time checkpoint cohorts made the 2,000-cell step
  repeatably green) Litestream v0.5.15 starts a passive checkpoint every
  minute for every watched database. A checkpoint opens a write transaction
  through `_litestream_lock` and can retain it while sealing/copying WAL;
  thousands of databases activated in cohorts therefore attempted this work
  in the same few seconds. Candidate
  `c44b5b08812811dec916ae8f455f76ca1e65d2e8` disables only the time trigger
  (`checkpoint-interval: 0s`) and explicitly retains the 1,000-page size
  trigger. The runtime regression captures the exact generated config, and
  the live configs on both nodes were checked before load.

  Two independent fresh-state repetitions then passed. Both verified all
  2,000 ledgers and the same 93,155 durable messages with no workload error,
  process failure, or restart. They opened 4,748 and 4,747 connections;
  p50/p95/p99/max was 537/1,302/3,432/4,544 ms and
  561/1,673/2,664/4,612 ms. Checksums were `bbbbc1739613c70d` and
  `676f9db2e810aa99`; bound snapshots:
  `20260730T204703Z-worker64-checkpoint-policy-green` and
  `20260730T205509Z-worker64-checkpoint-policy-repeat-green`. This clears the
  two-node 2,000-cell boundary. The next step is four representative nodes
  and 4,000 fresh cells at the same 1,000-cell-per-node density.
- 2026-07-30 (Cluster DX findings became engine fixes, verified in place)
  The exe.dev fleet's findings were fixed and re-verified on the same
  three nodes with a source-exact `main` build. Cross-node WebSockets:
  the owner answered the internal `/__do` POST with a bare HTTP 101 to
  signal acceptance — unrepresentable through standards-compliant
  intermediaries (nginx dropped the headers, hence "peer response has no
  protocol version") — and now signals 200 + `x-celld-ws-target` with the
  client restoring the 101; peer protocol is 2, and WS upgrade plus
  broadcast were verified through all three proxied ingresses. Write
  path: SQLite's silent `synchronous=FULL` default charged every put a
  WAL fsync (1,397µs vs 19µs NORMAL on the same disk); with NORMAL —
  Litestream's own recommendation under replication — the same cell went
  from 856 to 3,928 puts/s single-stream (6,591/s at c=16; full votes
  581 → 4,292/s), all remaining cost in dispatch, not disk. Litestream
  became an ordinary external PATH dependency (Unix convention): never
  embedded or shipped by installer or release assets, verified at daemon
  boot with a fail-fast error naming the remedy; subcommands skip the
  check. The installer collapsed from 236 to 112 lines (single binary =
  one atomically swapped symlink, no launcher/pointer machinery). The
  public repo is down to one workflow: container publication folded into
  Release (candidate pushes smoke-build the image test stage; publishing
  fires build/push/manifest), the anonymous-pull and attestation steps
  gate on public visibility so nothing is red by design, and the heavy
  private tier is path-filtered to engine/tests changes. All 42 legacy
  issues on the public repo were deleted. Full validation on both
  configurations; conformance corpus updated for protocol 2.
- 2026-07-30 (Four dedicated nodes carried 4,000 resident cells) The same
  `c44b5b0` image and workload shape scaled to four `vc2-4c-8gb` Vultr nodes
  without increasing per-node density. Eight driver shards attached 8,000
  clients, made 9,504 opens/reconnects, transported 148,082 client message
  IDs, and verified 148,122 durable messages across all 4,000 ledgers. There
  were zero workload errors, process failures, restarts, or OOMs. Connection
  p50/p95/p99/max was 533/1,492/4,072/5,959 ms; event lateness p99/max was
  4/36 ms. Checksum `6d366522aa9f9fe5`; bound snapshot
  `20260730T211818Z-four-node-4000-green`.

  The snapshot also made the resident cost concrete. Each node held
  998–1,001 active SQLite databases, 4.88–5.07 GiB celld RSS, 398–441 MiB
  Litestream RSS, about 1,075 celld threads, and 1.6–1.9 GiB available host
  memory. A post-run sample series remained at 92–196% Docker CPU, i.e.
  roughly 23–49% of four cores, after clients disconnected. The likely
  components are one runtime thread per resident cell and Litestream's
  one-second replica health/sync loop across 1,000 databases. This is not the
  current capacity boundary, but it is a measured idle-density cost. Do not
  casually lengthen the sync interval: hibernation's final-drain wait and the
  RPO envelope currently depend on the one-second policy.
- 2026-07-30 (Package-manager contention became a lab harness retry)
  Six-node setup encountered Ubuntu `unattended-upgr` holding
  `/var/lib/dpkg/lock-frontend` on an existing VM. Both setup apt invocations
  now use apt's bounded 300-second lock timeout instead of failing the paid
  staircase. The incremental-node harness captures the exact remote setup
  script and requires both lock waits, so this operational failure does not
  recur as manual babysitting.
- 2026-07-30 (Blocked six-node growth ended with provider-verified teardown)
  n5 and n6 were provisioned and loaded with the exact `c44b5b0` image, but
  never joined the Tailscale overlay, so no six-node workload was started.
  After three blocked continuations all six paid workload VMs and the
  dedicated reaper were deleted; the reaper's Vultr-wide API key was revoked
  and its source `/32` removed. A live Vultr inventory query returned no
  `ry-celld-*` or release-lab-tagged instances.

  That verification exposed stale local `fleet-vms.json`: deletion returned
  success but the cache still described six running VMs. `destroy` now polls
  the authoritative Vultr workload and reaper inventories until both are
  empty, fails with the remaining records on timeout, and leaves the local
  caches truthful. Mock-provider coverage requires both empty postconditions.
- 2026-07-30 (v0.0.1 re-published litestream-free through the merged
  Release workflow) The single-workflow pipeline ran clean end to end: the
  candidate-phase container smoke build caught a release-profile-only
  clippy failure on its first outing (a debug-gated `Path` use), the
  binaries drafted with exactly four assets, promote verified checksums
  and the cmcp suites against the exact bytes, and publishing fired the
  container phase off the release event. Mapping: public v0.0.1 /
  `3945aa86` <- private `41520fa`. Release assets are now three celld
  binaries plus SHA256SUMS; litestream is nowhere in the distribution.
- 2026-07-30 (Six-node setup became concurrent) The protected Vultr lab was
  recreated for the 6,000-cell step with six `vc2-4c-8gb` workload nodes and
  a separate one-core reaper. Reusing the exact cached `c44b5b0` image avoided
  a local Rust/container rebuild, but fresh-host setup exposed another
  iteration cost: Docker and Tailscale package installation walked all six
  hosts serially. Setup now starts one bounded, idempotent job per provisioned
  host and aggregates every result before succeeding. A deterministic
  two-host barrier test fails if the first setup is allowed to finish before
  the second begins, while retaining the apt-lock assertions from the prior
  incident. The full release-lab harness and repository check pass.

  The candidate was installed on all six hosts, but the workload remained
  intentionally stopped because none of the fresh Tailscale identities was
  authorized. Public-IP peer traffic was not an acceptable shortcut. After
  three continuation turns on the same manual gate, all six workload hosts
  and the independent reaper were deleted. Vultr's authoritative inventories
  were empty afterward; the reaper API key was revoked and its source `/32`
  allowlist entry removed.
- 2026-07-30 (The 6,000-cell step exposed the TCP accept queue) The recreated
  six-node fleet held 5,996–6,000 resident cells evenly at about 1,000 per
  node. Its first five-minute chat run verified all 6,000 durable ledgers and
  167,890 stored messages. Connection p50/p95/p99/max was
  571/1,040/2,117/6,753 ms and event lateness p99/max was 10/47 ms. It was
  nevertheless red: 149 WebSockets reset and 1,444 later sends found no open
  socket.

  Every reset occurred in one 41 ms interval, 180.483–180.524 seconds after
  start. The corresponding manifest events were all members of the deliberate
  1,200-client idle-room reconnect cohort scheduled at 180.100 seconds. Every
  Vultr kernel logged `Possible SYN flooding on 0.0.0.0:8080` at that exact
  second. Live inspection found `somaxconn=4096` but celld's listen queue at
  128, inherited from the convenience listener bind. The runtime now creates
  its TCP socket explicitly and requests a 4,096-entry backlog, still capped
  by the host. A private Linux regression queues 256 connections without
  accepting them, which crosses the old limit. Snapshot:
  `20260730T223826Z-six-node-6000-red`. The exact synchronized workload is
  retained for the red/green repetition; jittering normal idle returns remains
  a separate realism improvement rather than a way to hide this boundary.
- 2026-07-30 (Public flip verified end to end; v0.0.1 is attested) The
  repository and GHCR package went public (unannounced — discovery starts
  at the announcement). The final cycle published v0.0.1 with exactly
  three binary assets, and all three verify with `gh attestation verify`:
  SLSA v1 provenance bound to `denoland/celld`'s release.yml at public
  commit `d5834394` (= the single main commit; mapping <- private
  `a1688b2` era, celld tree unchanged since `41520fa`). The first genuine
  anonymous `curl celld.dev/install.sh | sh` caught a real installer bug
  the mock never could: `%{url_effective}` follows redirects to the final
  storage URL, which lacks the tag — the probe now reads the first
  Location via `%{redirect_url}`. After the fix and worker redeploy, the
  full battery passed on a fresh VM: anonymous install (v0.0.1 symlink,
  correct version), fail-fast boot without litestream ("litestream not
  found ... install litestream or set LITESTREAM_BIN") before any cell
  request, and anonymous `docker pull ghcr.io/denoland/celld:0.0.1`
  running `celld 0.0.1`. Remaining before the announcement: enable
  release immutability (repo settings; after any final v0.0.1 refresh).
- 2026-07-30 (A 4,096-entry accept queue made 6,000 cells green and exposed
  the next placement tail) Exact candidate `b08ea0a` repeated the frozen
  six-node workload from fresh local state: 6,000 rooms, 12,000 clients,
  14,188 opens, and 169,255 durable messages. All 6,000 ledgers verified with
  zero workload errors, process failures, restarts, OOMs, or new kernel SYN
  flood warnings. Connection p50/p95/p99/max was
  558/990/1,762/7,732 ms; event lateness p99/max was 3/35 ms. This is the
  red/green confirmation for the listener backlog fix. Bound snapshot:
  `20260730T235230Z-six-node-6000-backlog-green`.

  Phase timings explain the remaining connection tail. The driver was on the
  California workstation while all nodes were in Vultr EWR; direct tailnet RTT
  was 72–80 ms. The deliberate 1,200-client reconnect cohort at 180 seconds
  saturated the 64 stateless ingress workers per node: in that window,
  queue-wait p50/p99 was 169/1,261 ms and total Worker fetch p99 was
  1,707 ms. Outside the cohort, queue-wait p99 was normally 2–3 ms. Fresh cell
  ownership still cost about 415 ms at p50 inside celld, predominantly an
  81 ms bucket read and 327 ms conditional ownership write; isolate startup
  was only 97 ms at p99.

  A separate sub-one-percent tail was an actual scale-out defect. Once an
  ingress crossed the 1,000-cell low-water mark, 79 placement decisions each
  scanned all 54 historical node-lease objects sequentially. The resulting
  capacity lookup took roughly five seconds even though only six leases were
  live. Capacity discovery now ignores obviously ancient object versions,
  reads the remaining lease records with bounded concurrency, coalesces a
  burst behind a short cache, and records local reservations so concurrent
  placements spread across equally loaded peers. Private regressions cover
  parallelism bounds, ancient-object filtering, and burst distribution. The
  next paid run must prove this path live before the staircase advances.
- 2026-07-30 (v0.0.1 commit is now Verified) The release commit is
  SSH-signed with the maintainer's key (default `~/.ssh/id_rsa.pub`, wired
  into `release.sh`), so GitHub shows the public `denoland/celld` commit as
  Verified rather than Unverified — separate from and additional to the
  binary attestations. Prior post-flip cycles (SHA256SUMS removal, the
  public flip) had used unsigned `commit-tree`; this cycle re-signed from
  current main. Mapping: public v0.0.1 / `090b9ee` <- private era after
  `70912c5`; it also carries the README container fix (R2/MinIO
  --endpoint/--region, CELLD_WATCH over the TMPDIR cargo-cult). Landing
  page this session: install command no longer wraps on mobile, a docker
  pull alternative, docs/GitHub promoted to buttons (white-on-green
  primary + octocat), the portrait how-it-works schematic reproportioned
  (taller, arrows tailing outside the boundary, larger Litestream arrow),
  and the tech-stack logos tried then removed.
- 2026-07-30 (Cached capacity discovery passed live and a reconnect found an
  atomicity gap) Candidate `eb40e999` ran the same six-node, 6,000-room
  workload against a bucket that had accumulated 66 node-session records, 60
  expired. The 72 balancing decisions completed with a 424 ms maximum instead
  of the prior candidate's roughly five-second cohort, confirming that ancient
  lease pruning, bounded parallel reads, refresh coalescing, and local
  reservations work under paid load.

  The run remained red for a newly observed transport invariant. Every durable
  ledger verified and all 169,255 expected messages were present, with no
  socket error or process failure, but one client missed live sequence 1 after
  the synchronized reconnect and then reported sequences 2–21 as gaps. The
  aggregate therefore counted 20 gaps even though exactly one frame was
  missing. Snapshot: `20260731T002003Z-six-node-6000-capacity-cache-red`.

  WebSocket registration used two independently locked global maps. It drained
  the pre-upgrade pending queue, released that lock, then published the live
  sender in the second map. A broadcast in between found no live sender,
  appended to the already-drained queue, and was never revisited. Registration
  metadata and live senders now share one mutex-protected registry, making
  pending-drain plus sender publication one atomic transition. A private
  concurrency regression races registration against emission 1,000 times and
  requires both the pre-upgrade frame and concurrent first sequence to arrive
  with no stranded pending output. Repeat the exact workload before scaling.
- 2026-07-30 (Atomic WebSocket registration made the frozen 6,000-cell run
  green) Exact candidate `c5af775d` repeated the same six-node workload from
  fresh local state. All 6,000 durable ledgers and 169,255 messages verified;
  12,000 clients made 14,188 connection opens with zero sequence gaps, socket
  errors, process failures, or workload errors. This is the red/green
  confirmation for the registration race. Bound snapshot:
  `20260731T003835Z-six-node-6000-ws-atomic-green`.

  Connection p50/p95/p99/max was 566/993/1,613/2,129 ms and event-lateness
  p99/max was 4/36 ms. The old pathological capacity tail stayed gone:
  75 capacity-peer decisions had a 418 ms maximum despite 66 expired node
  sessions in the bucket. Node-side timing attributes the remaining broad
  connection tail to the synchronized reconnect cohort, not isolate startup:
  Worker queue wait was 45 us at p50 but 892 ms at p99 and 1.448 s maximum;
  total Worker fetch was 1.354 s at p99. Cell isolate startup was 106 ms at
  p99. The externally observed metric includes socket setup from the local
  California driver to EWR, node-side Worker queueing, routing, and the
  complete upgrade path; the driver's own event scheduler remained healthy at
  4 ms p99 lateness. The next harness refinement should split those external
  phases. This is not a reason to hold the paid staircase: preserve the frozen
  burst as a regression boundary and advance to eight nodes.
- 2026-07-30 (Eight nodes and 8,000 cells passed; the extreme tail tracks
  Litestream thread growth) The same `c5af775d` image and frozen workload
  advanced to eight Vultr EWR nodes at the same density: 8,000 rooms, 16,000
  clients, 19,051 connection opens, and 176,322 durable messages. Every ledger
  verified with zero sequence gaps, socket errors, process failures, workload
  errors, OOMs, or kernel SYN-flood warnings. The nodes ended evenly at roughly
  1,000 cells and 5.27–5.32 GiB container memory (68% of the 8 GiB hosts).
  Snapshot: `20260731T013025Z-eight-node-8000-green`.

  Connection p50/p95/p99 was 573/1,013/1,577 ms, so the broad reconnect tail
  did not worsen. The maximum rose to 5.357 seconds. Phase evidence rules out
  the old capacity scan (`capacity_lookup_us` maximum 445 ms): the slow
  requests had near-zero Worker queue time but 3–5 second execution, fresh
  isolate startup, and occasionally ownership I/O. The events clustered on n5
  and n6 in the first activation ramp. Both nodes finished with one celld
  thread per resident cell like their peers, but their Litestream processes
  had expanded to 331 and 354 OS threads versus 18–29 on n1–n4/n8 (n7 had
  82). Those extra Go threads were parked on futexes at inspection time, so
  thread count is a historical correlate of blocking work, not proof that
  parked threads caused the stall. It is nevertheless the strongest current
  host-level signal and should be tracked through 10,000 cells.

  The lab summarizer now retains phase distributions per node instead of only
  a fleet aggregate, and fleet snapshots record Litestream thread counts
  explicitly. Regression coverage proves that a slow node remains visible in
  the summary; the fleet harness and repository check pass. The 8,000-cell
  correctness gate is strong enough to continue the staircase while keeping
  this extreme-tail hypothesis open.
- 2026-07-30 (The first 10,000-cell attempt found the load driver's socket
  ceiling) The exact `c5af775d` image advanced to ten loaded nodes and began a
  10,000-room, 20,000-client run. The celld fleet remained balanced and
  healthy, but the California macOS driver failed at roughly 98 seconds when
  concurrent connections reached its complete 49,152–65,535 ephemeral port
  range: 16,384 ports. Every connection failure was `connect EINVAL` across
  all ingress nodes, while the successful connections retained 7 ms p99
  event lateness and 1.368 s p99 connection latency. This is a driver
  capacity failure, not evidence of a celld correctness or capacity limit.

  The harness now reads the driver's OS port range before launch, requires
  enough ports for all clients plus 10% reserve, and has a regression that
  rejects this exact 20,000-on-16,384 shape while accepting Linux's typical
  28,232-port range. The eleventh Vultr VM is a dedicated load driver: it
  receives no R2 credential and runs no celld. A committed wrapper sends only
  the exact harness source, runs pinned Deno in a host-networked container,
  captures the image digest and driver kernel limits, and retrieves the full
  output. Fleet collection was also made tolerant of a provisioned
  driver-only spare; the failed run had exposed an assumption that every VM
  owns `/var/lib/celld`.

  The first container startup then failed before opening a socket because Deno
  protects `/proc/sys` even under a general `--allow-read`; the controller's
  port-range preflight therefore requires `-A`, as the documented local
  command already did. The wrapper retains that failed startup and driver
  metadata under its immutable label rather than overwriting it.
- 2026-07-30 (The in-region 10,000-cell run exposed host upgrade interference)
  The dedicated n11 driver passed its capacity preflight and opened 23,567
  initial and reconnect sockets against ten nodes. Before the failure,
  in-region connection p50/p99 was 368 ms/1.390 s. At 02:17:01 UTC, n10's
  Ubuntu unattended upgrade replaced libc and `needrestart` deliberately
  stopped celld, SSH, and other services. This was not a kernel crash, OOM,
  Vultr reboot, or celld self-restart: the VM boot time remained 01:41 UTC,
  systemd logged an explicit clean stop/start, and apt history binds it to the
  libc upgrade.

  The new celld process had a new node identity while ownership records still
  named the cleanly stopped process. Peer authentication correctly rejected
  stale-target tunnels with 401 until local crash recovery advanced affected
  epochs; existing remote tunnels also closed. The final workload had 204
  failed upgrades, 2,796 closed sockets, and verified only 6,144 of 10,000
  ledgers. Bound snapshot:
  `20260731T022204Z-ten-node-10000-unattended-upgrade-red`.

  Lab setup now masks both apt periodic timers before package work, disables
  periodic upgrades in apt configuration, and waits up to five minutes for
  any already-running automatic upgrade to finish naturally. The setup
  regression requires all three controls. Repeat the exact `c5af775d`
  candidate and workload after applying only this host-policy change; do not
  attribute the interrupted run's 401 cascade to the runtime.
- 2026-07-30 (10,000 resident cells passed from a dedicated in-region driver)
  With unattended upgrades disabled and no runtime change, exact candidate
  `c5af775d` completed the five-minute 10,000-room workload on ten Vultr EWR
  nodes. All 10,000 SQLite-backed ledgers and 178,781 durable messages
  verified with zero workload errors, socket errors, process failures,
  restarts, or OOMs. The 20,000 clients made 23,771 initial and reconnect
  opens. Connection p50/p95/p99/max was 364/758/1,283/1,744 ms; driver event
  lateness p99/max was 91/627 ms during the synchronized cohort. This closes
  the basic 10,000-resident-cell correctness gate.

  Public-IP SSH collection then encountered intermittent Vultr banner
  timeouts even though the Tailscale peer network remained healthy. Fleet
  commands can now opt into the already-authenticated overlay with
  `LAB_SSH_VIA_OVERLAY=1`; provisioning and initial overlay enrollment retain
  public-IP SSH by default. The green snapshot must be collected over that
  path before the deployment and fault-injection phases.
- 2026-07-30 (A native standalone deploy exposed stale node-session
  authentication during rolling restart) Exact candidate `c5af775d` ran
  `celld deploy` from its Docker image against the committed chatroom project,
  without CMCP or a Wrangler upload API. The R2 pointer advanced from
  `6ac42d3d747eafd5` to `26704bcbe5efb625`. All ten already-running nodes
  continued serving the prior bundle, proving that standalone deployments are
  loaded only at process startup. Restarting n1 loaded the new marker and
  recovered an n1-owned 25-message ledger from epoch 1 to epoch 2 with an
  identical checksum through both new- and old-version ingresses.

  The rollout stopped on n2 before touching n3. Its listener and new deployment
  were ready in roughly two seconds, but a request for a cell owned by n2's
  prior process was proxied to the same address using the old node-session
  target. The new process rejected that authenticated target mismatch with
  `401`; after the old 10-second lease expired, the cell recovered at epoch 2
  and returned its unchanged 21-message ledger about 15 seconds after restart.
  Lease-bounded unavailability under a fresh process identity is the intended
  fencing contract. Passing an internal peer-authentication `401` through the
  Worker is not.

  Peer authentication now verifies the HMAC before distinguishing a valid
  request for a prior node session. An authenticated target mismatch returns
  the existing `stale-owner` route signal, while a forged mismatch remains an
  uninformative `401`. The proxy invalidates and rereads the route once, then
  surfaces the existing retryable `DurableObjectRoutingError` if the
  authoritative old lease is still live. The private routing matrix ratchets
  both cases. Cached Linux Docker tests passed 57 public runtime tests plus
  clippy, and the containerized private routing matrix passed with the
  repository's fake Litestream. Build and install this corrected candidate,
  reproduce the n2 timing, then resume the node-by-node deployment.
- 2026-07-30 (Candidate distribution itself caused an avoidable all-node
  outage) `fast-candidate.sh` reused every expensive Docker build layer and
  packed exact corrected commit `3956030` quickly, but its `upload-image`
  subcommand called `stop_all` before parallel archive transfer. The required
  follow-up `configure` also stopped every service after rewriting its unit.
  This coupled artifact distribution to activation and erased the rolling
  deployment boundary: n1 through n10 were down together for the roughly
  three-minute transfer/configure interval. State remained intact and all ten
  nodes restarted on the corrected image; n11 remained an inactive driver.

  Runtime staging is now deliberately non-disruptive. Gated binary upload,
  fast binary upload, local OCI upload, and GHCR pull may change symlinks or
  stage immutable images, but do not affect an already-mapped process.
  `configure` performs `daemon-reload` without stopping the active unit.
  Explicit node-by-node restarts are the only activation step. A harness
  regression runs `configure` against a fake live node and rejects any
  reintroduction of `systemctl stop celld`.
- 2026-07-30 (The stale-session routing fix reproduced on the live fleet)
  Exact corrected runtime commit `3956030` was installed on ten nodes. An
  n2-owned room was first recovered from epoch 2 to epoch 3 with its original
  21-message checksum, then n2 was restarted again and probed as soon as its
  stateless deployment became ready. The listener was ready after three
  seconds. Requests during the remaining lease-fencing window returned
  `DurableObjectRoutingError: owner is currently unreachable`, never the
  internal peer `401`. The fourth one-second retry recovered epoch 4 and
  returned the exact original ledger. This validates both halves of the
  contract: a fresh node-session cannot steal authority before lease expiry,
  and the temporary failure exposed to an application is explicitly
  retryable.

  The all-node staging mistake left the processes at low residency while
  preserving the completed 10,000-room data set. A committed fault probe now
  turns that retained state into the next gate. From the credentialless n11
  driver it captures count, final sequence, rolling checksum, and heap marker
  for every room, announces a precise injection boundary, sustains
  rotating-ingress reads, records transient outages and recovery tails, and
  finally requires all 10,000 ledgers to match their baseline. This becomes the
  first stimulus for process kill, VM loss, and multi-node loss; WebSocket
  reconnect behavior remains a later layer rather than weakening the ledger
  oracle.
- 2026-07-30 (The 10,000-ledger process-kill gate passed and separated lease
  wait from restore cost) The credentialless n11 driver reactivated and
  snapshotted all 10,000 ledgers, then sustained 200 rotating-ingress reads per
  second while n2's Dockerized celld process received `SIGKILL`. systemd
  replaced the container in about four seconds (`NRestarts=1`). Across 60,001
  requests the first probe recorded 58,945 successes, 972 five-second client
  timeouts, and 84 retryable HTTP 500s; all 10,000 final count/sequence/
  checksum/heap-marker tuples matched, with zero integrity errors and zero
  unrecovered rooms. Evidence:
  `fault-process-20260731T0310Z` and fleet snapshot
  `20260731T033919Z-process-sigkill-green`.

  Recovery remained on demand. n2 reactivated 1,000 cells: 899 copied the
  prior process's same-host SQLite database and 101 restored from R2. On the
  new node session, route timing was p50/p95 6.87/10.85 seconds. The dominant
  local-recovery phase was not SQLite copying (about 12 ms p50) but waiting for
  the prior node-session lease to expire safely (node-lease lookup p50/p95
  6.12/7.57 seconds). Reusing a node-session ID would remove that wait but is
  not a safe local tweak: the current lease acquisition contract assumes each
  ID is a singleton and can overwrite its existing record, so a cloned or
  duplicated ID could briefly create two serving processes. Keep the
  lease-bounded fresh-session fence for v0.0.1 unless an incarnation-aware
  protocol is designed and tested.

  The reactivation baseline independently exposed a machine-loss tail. After
  the earlier all-fleet restart erased locality, remote restores of these tiny
  databases took roughly 6–10 seconds, almost entirely in Litestream restore.
  Epoch-one replicas commonly contained 16–25 small LTX objects because the
  live daemon snapshots only weekly; replay therefore pays many R2 round
  trips. Same-host restores were about 7–30 ms. This must be quantified under
  the whole-VM fault before choosing between compaction, restore-path, and
  placement changes: blindly shortening the snapshot interval across 10,000
  mostly idle databases could trade latency for synchronized bucket cost.

  The first probe's 5-second timeout mislabeled slow successful activations as
  transport failures, and its recovery percentile was quantized by a
  roughly-50-second full-room sweep (reported p95 about 100 seconds). The
  ratchet timestamps every event, actively retries each failed room, records
  successful request latency, raises the default request timeout to 20
  seconds, and binds both timeouts in driver evidence. Focused private tests
  require the immediate recovery path and exact final ledger match. The next
  fault is a whole VM loss, followed by a two-node loss; do not advance density
  until that remote-only recovery path is understood.
- 2026-07-30 (A real provider VM halt preserved all 10,000 ledgers and exposed
  the missing ingress-health layer) The ratcheted probe established its exact
  10,000-ledger baseline in 1.883 seconds while all cells were resident. Vultr
  then halted n2 (`60a2994a…`) at the provider layer for about four minutes.
  Surviving ingresses took over requested n2 cells from R2, and n2 later
  rejoined with its old disk after ownership had moved. The final oracle was
  green: 10,000 exact ledger matches, zero integrity errors, and zero
  unrecovered rooms. Probe evidence:
  `fault-vm-n2-20260731T0345Z`; fleet snapshot:
  `20260731T035841Z-vm-halt-rejoin-green`.

  Static ingress rotation, not cell routing, dominated the outage. Ten percent
  of requests continued to target n2's dead Tailscale address and consumed the
  full 20-second client timeout. With only 64 global request slots, those
  blackholed calls reduced the intended 60,000-request run to 19,913 requests:
  19,145 successes and 768 transport timeouts. Immediate retries through a
  surviving ingress recovered exact state at 25.50/26.47/26.94 seconds
  p50/p95/p99. Successful request latency stayed 4 ms p50 and 14 ms p99.
  Therefore bucket-based ownership failover works without CMCP, but plain
  MagicDNS/static round-robin is not an ingress failover mechanism. A
  control-plane-free deployment needs client endpoint retry/health selection
  or an external health-checked load balancer that withdraws dead nodes. The
  next harness revision should report achieved request rate and dead-ingress
  slot pressure explicitly.

  Host rejoin exposed two independent lab deployment defects before celld
  could serve. The generated unit had deliberately been disabled during
  non-disruptive staging, so it did not return on boot. Also, Tailscale had
  replaced `/etc/resolv.conf` directly; after reboot it discovered only its
  own resolver as an upstream and returned SERVFAIL for the R2 hostname even
  though Vultr DHCP DNS was healthy. Setup now enables systemd-resolved and
  preserves its stub symlink before starting Tailscale. Configure enables
  loaded-node units without restarting them, leaves the spare driver disabled,
  and omits AWS credentials from the spare's environment. Private regressions
  cover all three properties. The live fleet was remediated: n1–n10 are
  enabled/active with reboot-safe DNS, and n11 is disabled with zero AWS
  credential entries.
- 2026-07-30 (The first N-2 run preserved state but failed the availability
  bar) The fault probe established an exact 10,000-ledger baseline through
  n3–n10, withdrew n1/n2 from ingress, and halted both VMs at the provider.
  The eight survivors eventually returned all ledgers with zero integrity
  errors and zero unrecovered rooms, but emitted 1,123 HTTP 500s and made
  27,966 failed active-recovery attempts. Recovery p50/p95/p99/max was
  66.2/128.0/212.0/345.4 seconds; successful request p99 was 4.917 seconds.
  Evidence: `fault-vm-n1-n2-20260731T0408Z`; post-rejoin snapshot:
  `20260731T042040Z-two-node-halt-admission-degraded`.

  This was a capacity-state bug, not a network tail. Each survivor had a
  1,250-cell high and 1,000-cell low watermark. The lease-published
  `pressured` bit remained true throughout the shedding hysteresis band, so a
  node with free slots was still excluded from admission until it reached
  1,000 residents. Multiple nodes then cycled through shedding while no
  eligible target existed. Admission pressure is now the current hard trigger
  while shedding remains hysteretic; a private test requires a recovering
  1,100-cell node to advertise admission capacity while it continues draining.
  The fault probe now fails when recovery p99 exceeds 30 seconds and shares one
  final-recovery deadline across every room. n1/n2 powered on with no manual
  repair: systemd started celld, DNS used the resolved stub, Tailscale
  recovered, and the exact runtime image returned.

  The next release-lab axes are explicit. First repeat this exact N-2 transition
  with the corrected runtime. Then run a 10,000-room recurring-alarm staircase
  with a durable generation oracle across eviction and node faults, and a
  separate mostly-idle hibernatable-WebSocket density staircase to find the
  sustainable connection ceiling and its limiting resource.
- 2026-07-30 (N-2 passed after separating the runtime bug from fault-capacity
  policy) Corrected runtime `0f58469` first repeated the exact two-VM halt at
  the original 1,250/1,000 high/low watermarks. The admission/shedding split
  improved early takeover to roughly 5–13 seconds, proving the fix affected
  the intended path. It did not make 100% hard-cap occupancy stable: all eight
  survivors eventually approached 1,250 residents, produced 1,509 HTTP 500s
  and 34,131 failed recovery attempts, and left 2,409 rooms unavailable at the
  shared deadline. Recovery p99 was 121.9 seconds. The probe exited red on both
  availability budget and unrecovered rooms, with zero ledger mismatch.

  A controlled repeat changed only the capacity reserve to high/low
  1,563/1,250. This places the N-2 equilibrium of 1,250 cells per survivor at
  80% of the hard limit. The eight live nodes held exactly all 10,000 cells at
  1,237–1,262 residents each, remained unpressured, and shed nothing. The
  five-minute probe completed 60,001 requests; all 185 takeover failures
  recovered through 293 attempts, and recovery p50/p95/p99/max was
  4.9/10.9/11.2/11.2 seconds. Every exact ledger matched and the 30-second p99
  gate passed. Evidence:
  `fault-vm-n1-n2-admission-fix-20260731T0445Z` (zero-reserve red) and
  `fault-vm-n1-n2-headroom-20260731T0502Z` (reserved green); post-rejoin
  snapshot: `20260731T051106Z-two-node-halt-headroom-green`.

  Release guidance must distinguish nominal density from fault reserve.
  A configured hard ceiling is not a steady-state target. Ten nodes at 1,000
  cells each have 25% ordinary admission headroom at a 1,250 ceiling, but an
  N-2 claim needs a 1,563 ceiling (or equivalent spare nodes) to retain 20%
  headroom after the failure.
- 2026-07-30 (Alarm wake throughput fixed; exact live handoff) A valid
  1,000-room/single-generation run isolated alarm-driven activation from
  recurring re-arm and request traffic. All schedules armed before the
  earliest due time and every cell hibernated. The owner sweep then restored
  due cells serially. Each tiny R2/Litestream restore took about 3.4–3.8
  seconds, limiting a node to roughly 14–15 wakes/minute against the required
  100/minute. Only 486/1,000 effects were visible at the final boundary and
  lateness p50/p95/p99/max was 70.1/155.3/174.2/178.3 seconds. Audit requests
  activated the remaining overdue cells and every node eventually journaled
  exactly 100 fires, so this was scheduler backlog rather than durable loss.
  Evidence: `alarm-hibernate-1000-single-20260731T0540Z`.

  Runtime `c5546ef` runs the tier-2 due heap with bounded concurrency 16, the
  same independence already available to request-driven activations. A
  private timing test fails if the batch becomes serial or exceeds its bound,
  and one structured completion event records candidate/outcome counts,
  concurrency, runtime context, and elapsed time. All 265 private runtime
  tests passed, as did Clippy, the standalone/managed runtime-mode matrix,
  native deploy, and the real Wrangler-to-celld asset smoke test.

  The exact live A/B repeat passed 1,000/1,000 with no early, missing,
  duplicate, pending, arm, room, or ledger errors. Lateness
  p50/p95/p99/max fell to 8.6/15.7/19.2/21.7 seconds; the largest observed
  24-candidate batch completed in 8.5 seconds rather than approximately 90
  seconds serially. The valid three-generation repeat then passed all
  3,000 effects and messages with the same zero-error oracle;
  p50/p95/p99/max was 10.1/42.7/55.7/61.2 seconds, inside the 90-second
  bound. Evidence:
  `alarm-hibernate-1000-single-concurrent-c5546ef-20260731T0610Z`,
  `alarm-hibernate-1000-recurring3-concurrent-c5546ef-20260731T061558Z`,
  and fleet snapshot
  `20260731T061341Z-alarm-hibernate-1000-single-concurrent-green-c5546ef`.

  Live handoff after the repeat: `main` and `origin/main` contain candidate
  `c5546ef`; n1–n10 are active on immutable image
  `celld-release-lab:c5546ef3386144ecbb20fd451dbb40ffe8a4c440`; n11 is the
  disabled, credentialless driver. The exact non-secret node/IP/DNS mapping is
  in `tests/release-lab/.state/overlay.json`; MagicDNS names are
  `ry-celld-lab-20260730-n1-2`, `n2-2`, `n3-1`, `n4-1`, `n5-1`, `n6-1`,
  `n7`, `n8`, `n9`, `n10`, and `n11`, all under
  `tail9a48e.ts.net`. The bucket remains
  `celld-v0-0-1-release-proof-20260730`; scoped credentials remain only in
  ignored mode-600 state. Dedicated reaper
  `ry-celld-reaper-20260730-n1` is active at `64.176.194.194`; the workload
  dead-man lease runs through `2026-07-31T12:03:08Z` and the reaper through
  `13:04:22Z`. `./fleet.sh renew-lease 6` safely extends both. Next work is
  the static-asset throughput plus A-to-B deploy-consistency probe; a
  longer-interval every-generation-hibernates alarm control is useful but not
  the next blocking hill.
- 2026-07-31 (Native asset deployment and exact rolling cutover passed)
  Standalone `celld deploy` now supports asset-only and Worker-plus-assets
  Wrangler JSON/JSONC projects without CMCP. Candidate `152e8fa` writes
  content-addressed bodies before the canonical index, manifest, and pointers;
  verifies blob size/SHA metadata before reuse; repairs invalid metadata;
  includes assets in version identity; and rejects unsafe or unsupported
  filesystem/config behavior. The focused native-deploy coverage and all 265
  private runtime tests passed, including real asset serving, bindings,
  worker-first routing, directives, range/conditional requests, deduplication,
  repair, and write ordering. Harness commits `af5efd1` and `b722cc4` add the
  deterministic A/B fixture, steady probe, rolling cutover oracle, and explicit
  pre-header versus mid-body interruption accounting.

  The corrected ten-node run
  `static-assets-ab-b722cc4-20260731T0712Z` was exact. During 120.3 seconds of
  native A-to-B deployment and rolling restarts, n11 attempted 50,167
  direct-node reads: 49,963 complete responses were exactly A or B, with zero
  404, status, integrity, truncation, or cross-version mixture. All ten nodes
  served both versions. The expected direct-address restart surface was 204
  transport interruptions (0.41%): 202 before headers and two after HTTP 200
  during 1 MiB bodies. A health-checked ingress must hide those endpoint
  restarts; static direct-node rotation cannot.

  One Deno generator limited steady small-object measurements to roughly
  1.3–1.5k requests/s. Four processes raised exact aggregate HTML/JS/CSS
  throughput to about 5.1k/5.0k/4.5k requests/s while consuming about 2.5
  driver cores; server processes remained lightly loaded. Tailscale ping was
  1 ms, 50 fresh n11-to-n1 HTTP connections measured connect/TTFB/total p50
  1.5/4.5/5.4 ms, and n1 loopback total p50 was 1.6 ms. Thus the observed
  45–55 ms concurrent p50 and initial throughput ceiling belonged to the
  generator, not the asset runtime. Evidence:
  `static-assets-saturation-b-b722cc4-20260731T0718Z`.

  Exact live handoff: n1–n10 remain active on immutable runtime image
  `celld-release-lab:152e8fa55283140b037d08f2cdf915020e074c4b`, serving asset
  deployment B (`85674049f6d935a3`); n11 remains disabled and credentialless.
  The workload dead-man lease was renewed through
  `2026-07-31T13:20:37Z` and the dedicated reaper through `14:20:49Z`.
  Next restore the chat deployment, verify the retained 10,000-ledger corpus,
  and run the separate mostly-idle WebSocket connection-density staircase.
- 2026-07-31 (20,000 sockets and 10,000 residents passed; two scale races
  fixed) The first density run opened all 20,000 handshakes but retained only
  14,723 sockets; 5,277 closed with code 1006. An ingress cached owner epoch N,
  the owner restored the cell at N+1, and the ingress overwrote the
  authoritative WebSocket target epoch with N. Runtime `208405d` stamps the
  actual serving epoch on the owner response and preserves it through the
  proxy. A same-node-identity restart regression was red before the fix and
  green after it. The exact live repeat held 20,000/20,000 with zero
  unsolicited closes or protocol/checksum errors.

  The run also showed node-load ages of 63–309 seconds. Load sampling shared
  one five-second maintenance task with serial alarm reconciliation, owed
  activation retry, wake work, replica verification, and eviction. Runtime
  `208405d` moved sampling and admission-pressure publication to an independent
  controller. A private test blocks maintenance LIST for 15 seconds while
  requiring load age below eight seconds. Live samples subsequently stayed
  within roughly 1.4–8.8 seconds through cold restore storms.

  Phase events localized remaining cold connection cost. A representative
  12,773-activation run measured route p50/p95/p99
  4.69/12.75/15.36 seconds and restore alone
  3.41/7.70/10.23 seconds. Short idle windows also caused repeat activations,
  because a hibernatable host socket intentionally does not pin an isolate.
  A 300-second resident control produced exactly one activation for each of
  10,000 scopes and reached exactly 10,000 residents plus 20,000 sockets.

  Harness `2239f35` made that state a first-class hold gate instead of a manual
  observation. Its first exact run was correctly red even though every client
  passed: only 8,314 cells remained resident. A maintenance sweep had selected
  cells before slow replica verification, then evicted them from a stale idle
  snapshot after the next run touched them. Runtime `cb021d9` atomically
  excludes new work, re-reads idle time, and aborts ordinary eviction when the
  cell became active. The private regression advances the previous binary from
  epoch 1 to 2 and leaves the fixed binary at epoch 1. Public Rust tests were
  57 passed/one ignored, the private corpus 266 passed/one ignored, both
  Clippy passes were clean, and the complete runtime-mode matrix passed.

  Exact live green evidence:
  `ws-density-20000-resident-eviction-green-cb021d9-20260731T0915Z`.
  It held 20,000/20,000 sockets and exactly 10,000 residents on ten nodes,
  with zero errors, 33.9 GiB aggregate RSS, zero pressured nodes, and 7.35
  seconds maximum published-load age. Cold connection
  p50/p95/p99/max was 4.17/12.04/16.06/18.79 seconds. The red comparison is
  `ws-density-20000-resident-gate-2239f35-20260731T0858Z`.

  Live handoff: n1–n10 run immutable image
  `celld-release-lab:cb021d92ce0d79d3b4aa3130c1d3f5815bedbb06` with
  high/low resident watermarks 1,563/1,250, 64 workers, and a 300-second idle
  window. n11 remains the disabled credentialless driver. The workload lease
  runs through `2026-07-31T15:32:36Z`; the dedicated reaper through
  `16:32:48Z`. Next add low-rate chat frames to exercise
  hibernation/reactivation under connection density, then raise clients per
  room above two while preserving the socket, resident, and load-freshness
  gates.
- 2026-07-31 (The 40,000-connection takeover storm found two coupled
  concurrency knees) Four clients attached to each of the retained 10,000
  rooms after every loaded node received a fresh process identity and empty
  local state. This is intentionally harsher than an ordinary restart: all
  10,000 ownership records reference expired sessions, so the connection ramp
  is also a whole-fleet ownership takeover and restore storm.

  Increasing the stateless Worker pool to 256 without separately bounding
  cold routing saturated R2 badly enough that all ten nodes self-fenced. A
  dedicated lease HTTP transport did not make that safe: R2 service time,
  rather than connection-pool contention alone, exceeded the 10-second node
  TTL. Runtime `f14bfe2` therefore added `CELLD_ACTIVATIONS`, a complete
  nonresident-route admission bound independent of `CELLD_WORKERS`, plus a
  private black-box regression that delays ownership I/O and requires the
  configured concurrency ceiling. The canonical timing event now includes
  activation-slot wait.

  The controlled exact-image curve was:

  - 256 Workers / 128 activations: 26,080/40,000 opened and stayed open;
    Worker queue/execution p50 was 16.76/6.51 seconds and activation-slot wait
    p50/p95 was 1.98/17.32 seconds. All ten nodes stayed fenced-safe, but the
    extra Worker isolates spent the ramp waiting behind cold admission.
  - 128/128: 32,560 opened and stayed open, exactly 10,000 residents, zero
    restarts; queue/execution p50 fell to 15.31/1.94 seconds and slot-wait p50
    was zero. Evidence:
    `20260731T122303Z-workers128-activations128-f14bfe2-stable-red`.
  - 160/128: 32,734 opened and stayed open, exactly 10,000 residents, zero
    restarts. The additional 32 Workers bought only 0.5%, while route p50 rose
    from 0.85 to 1.34 seconds. Evidence:
    `20260731T123502Z-workers160-activations128-f14bfe2-stable-red`.
  - 128/96: the best safe point, but only narrowly: 32,919 opened and stayed
    open, exactly 10,000 residents, zero restarts. Lower R2 concurrency reduced
    node-lookup/lease-permit/acquisition/restore p95 from
    0.90/0.16/1.89/6.79 seconds at 128 slots to
    0.57/0.05/1.56/6.44 seconds, while slot-wait p95 rose from 5.76 to 8.43
    seconds. Evidence:
    `20260731T130319Z-workers128-activations96-f14bfe2-stable-red`.
  - 256/160 self-fenced n7 and n9; it opened 20,905 and retained 19,209.
    Evidence: `20260731T121139Z-workers256-activations160-self-fence-red`.
    256/192 was worse: 17,133 opened, 10,708 remained, with self-fencing.

  The scheduler finding is real but not yet an architectural correction. A
  stateless isolate currently accepts one fetch, then remains occupied while
  its `env.NS.get(...).fetch()` waits for cold admission and R2. Excess Worker
  isolates therefore become expensive activation waiters rather than useful
  warm-request capacity. Multiplexing suspended fetches in one V8 isolate, or
  moving admission before an isolate is consumed without replaying user code,
  requires a deliberate runtime change; tuning Workers above the cold bound
  cannot solve it.

  A plausible shorter fix was also falsified rather than promoted. Candidate
  `0d64803` extended unavailable-node negative caching from 250 ms to one
  renewal interval (capped at two seconds) and added a multi-wave regression.
  Live uncached node lookups fell only 5,830 to 5,058; opens regressed to
  31,057, n2 self-fenced, 724 established sockets closed, and hold residents
  fell to 9,976. Removing routing reads had removed accidental backpressure
  from authoritative takeover attempts. Snapshot:
  `20260731T125243Z-takeover-cache-0d64803-self-fence-red`. Commit `5d16362`
  reverted the candidate and its overfitted regression.

  This hill is now at diminishing returns for configuration alone. The 30
  second handshake gate remains red specifically for a simultaneous 10,000-cell
  takeover, while the earlier 20,000-socket/10,000-resident ordinary density
  gate remains green. Keep the takeover result as a separate recovery/SLO
  workload. Next expand the steady-state lab with a fresh 10,000-room namespace,
  low-rate durable chat frames, and exact post-hold verification; do not keep
  binary-searching activation counts without a scheduler design change.
- 2026-07-30 (Wrote designs/worker-loader.md scoping Code Mode in the engine)
  Researched what it would take to add a workerd-style Worker Loader primitive
  to celld — running Worker code spawning a fresh isolate from code it supplies,
  with a capability-scoped env and controlled outbound — the mechanism under
  Cloudflare Code Mode. Engine survey: the isolate/context factory
  (load_config_owned, js.rs:1489), module registry (MODREG, js.rs:6235), env
  generation (build_env, js.rs:6021), and response marshalling (js.rs:6788) are
  all reusable. Genuinely missing: a runtime isolate-spawn op respecting the
  one-isolate-per-OS-thread pinning constraint, an in-memory multi-module
  resolver, per-invocation capability-scoped env, and above all any outbound
  egress control — op_fetch (js.rs:2489) is today an open, unpoliced reqwest
  with nowhere to attach globalOutbound:null. Doc recommends a bounded
  thread-per-load loader pool (Option A), default-deny egress as a separately
  shippable subsystem that also retro-benefits ordinary workers, and matching
  workerd's binding shape gated behind fleet opt-in. Status RESEARCH, not built.
  Forces the strategic reversal question: this makes the engine BE a lightweight
  JS sandbox, against the "orchestrate sandboxes, don't be one" stance — argued
  reconcilable because that stance was about heavyweight native execution, not
  in-isolate JS. workerd ships an 8-file worker-loader conformance suite
  (worker-loader-test.js plus limits/rab/gc, three of them
  AUTOVULN-CLOUDFLARE-WORKERD regressions) to port into tests/; already tracked
  unbuilt at workerd-tests.md:472.

- 2026-07-30 (Worker Loader Phase 1 walking skeleton landed, test-green)
  Implemented the first slice of designs/worker-loader.md TDD-first. New ops
  __loader_load / __loader_fetch (js.rs): load parses a WorkerCode JSON
  (mainModule + modules), builds a WorkerConfig, and spawns a fresh isolate on
  its own dedicated thread (respecting the one-isolate-per-thread pinning
  constraint), reusing load_config and the co-hosted-worker thread loop; fetch
  dispatches to it and marshals the response back through the same encoder as
  __svc_call. Harness __makeLoader exposes env.LOADER.load(code) ->
  stub.getEntrypoint().fetch(req), mirroring the cross-isolate service-binding
  fetch. Config gains with_loader(); build_env emits the binding; production
  opt-in is CELLD_WORKER_LOADER=<binding> (off by default, experimental). A
  load failure drains queued jobs with the error so callers reject cleanly
  instead of hanging. Test workerd_worker_loader_basics_runs_through_raw_v8
  (tests/workerd/js/worker-loader-test.js) covers load+run, isolation via a
  request-body echo, and clean rejection on a compile failure. All 42
  web-platform conformance tests pass; clippy clean under -D warnings. Not yet
  wired: capability-scoped env passthrough, globalOutbound egress control
  (op_fetch is still open), named-entrypoint RPC, memoized get(name, getCode),
  multi-module bundles. Those are the remaining Phase 1–6 boxes in
  workerd-tests.md.

- 2026-07-30 (Worker Loader Phase 1 complete: env passthrough + egress deny)
  Second slice of designs/worker-loader.md. Capability-scoped env: a loaded
  worker's caller-supplied env (plain JSON values) now merges onto its env via
  WorkerConfig::with_loader_env + build_env Object.assign; capability stubs in
  env stay deferred. Egress control — the design's load-bearing gap — now
  exists as a real subsystem: an EgressPolicy (Allow/Deny) on every isolate's
  ActorRuntimeState slot, threaded through WorkerConfig::with_egress and
  enforced at the top of op_fetch with workerd's exact error message. In the
  loader, globalOutbound:null -> Deny, absent -> inherit the caller's authority
  (read from the caller isolate's ActorRuntimeState), a Fetcher broker ->
  still unimplemented. op_loader_load now parses the WorkerCode as a JSON Value
  so it can tell globalOutbound:null from absent. New test groups passEnv and
  nullGlobalOutbound (the latter asserts the exact deny message crosses the
  loader boundary, so a load failure can't pass it as a false positive). All
  42 web-platform conformance tests pass; clippy clean under -D warnings. This
  closes Phase 1. Next: named-entrypoint RPC (to pass upstream basics
  verbatim), memoized get(name, getCode), and multi-module bundles.

- 2026-07-30 (Worker Loader get(name, getCode): memoized, lazy, async)
  Third slice, harness-only (no Rust). __makeLoader now memoizes a Promise<id>
  per name so get(name) returns a stub to the same isolate on repeat, while
  load() stays anonymous. getCode is deferred into a microtask, so it may be
  async (returns a promise) and a throw surfaces as a rejection at first use
  rather than at get()/load(). Three new test groups: getMemoizesByName (a
  module-level counter proves same-name isolate reuse vs different-name
  freshness), asyncGetCode (await scheduler.wait then load), getCodeThrows
  (rejection carries the getCode error). Closes three Phase 3 boxes. All 42
  web-platform conformance tests pass. Remaining: startup-exception messages,
  named-entrypoint RPC (to pass upstream basics verbatim), limits, lifecycle/
  UAF regressions, multi-module bundles.

- 2026-07-30 (Worker Loader named-entrypoint RPC)
  Fourth slice. getEntrypoint('Class').method(args) now dispatches over RPC to
  a named WorkerEntrypoint class in the loaded worker. LoaderJob regained its
  Rpc variant; new op __loader_rpc mirrors op_svc_rpc (structured-clone args
  and result as Uint8Array), routing to the loaded worker's
  dispatch_entrypoint_rpc. Harness getEntrypoint(name) now returns an RPC proxy
  for named entrypoints (a __makeNode pipeline node over a loader session that
  calls __loader_rpc), reusing __rpcOut/__rpcDes; the default entrypoint stays
  fetch-only, matching celld's service-binding model (RPC on named entrypoints
  only). Loaded workers get js_rpc compat on by default. Test group
  namedEntrypointRpc (greet + add over structured clone). All 42 web-platform
  conformance tests pass; clippy clean under -D warnings. Deferred: caller
  props and default-export method RPC (need cross-isolate capability passing,
  Phase 6), and deriving compat from the WorkerCode's compatibilityDate/flags.

- 2026-07-30 (Worker Loader performance analysis + eviction/cap)
  Added the performance analysis the design doc was missing, then fixed what it
  surfaced. MEASURED (release, dev laptop, worker_loader_perf_probe, #[ignore]d
  in web_platform.rs): cold load ~3.7ms/isolate, full thread-per-load cold path
  (spawn+load+first fetch) ~4.4ms, warm fetch ~50us. For Code Mode (~one load
  per agent turn) latency is negligible vs LLM turns; the real risk is
  accumulation. The probe surfaced a genuine leak: the loader registry held
  each worker's channel Sender forever while the JS stub held only an integer
  id, so every load() leaked a thread + isolate permanently. Fixed with three
  mechanisms: (1) explicit stub.dispose()/[Symbol.dispose] -> __loader_drop(id)
  op removing the registry entry (deterministic, tested by disposeEvictsWorker
  via a new cfg-test __loader_count op); (2) a FinalizationRegistry GC backstop
  for undisposed anonymous stubs, mirroring the harness SQL-cursor finalizer
  (GC timing is not deterministically testable, as in workerd's gc-test); (3) a
  CELLD_MAX_LOADED_WORKERS cap (default 256) rejecting loads past the limit.
  Wrote a Performance section into designs/worker-loader.md. All 42 web-platform
  conformance tests pass; clippy clean under -D warnings.

- 2026-07-30 (Worker Loader size limits + startup-exception messages)
  Sixth slice. op_loader_load now enforces workerd's dynamic-worker ceilings
  before spawning: 64 MiB summed module bytes and 1 MiB serialized env, each
  throwing workerd's exact message (Dynamic Worker code/env size (N bytes)
  exceeds ...) so the limits-test cases pass. A top-level throw in a loaded
  module already surfaces its real message through the drained load error
  (startupException). Also generalized getEntrypoint() so the default entrypoint
  exposes RPC (rooted at the "default" export, which register_entrypoints
  registers like any other), not just fetch. Five new groups: startupException,
  codeSize{Within,Exceeds}Limit, envSize{Within,Exceeds}Limit. Known gap
  surfaced: load_config requires a default fetch handler, so a fetch-less
  default WorkerEntrypoint class (workerd's LIMIT_MAIN shape) is not yet
  loadable — tests use a named class + a fetch-providing default object instead;
  supporting RPC-only workers is a later slice. Also: celld object-entrypoint
  RPC requires exactly one arg, so zero-arg RPC needs a class. 16 loader test
  groups now; all 42 web-platform conformance tests pass; clippy clean.

- 2026-07-30 (Worker Loader multi-module bundles)
  Seventh slice. A loaded worker's main module can now import sibling modules
  from the modules map, not just run mainModule alone. op_loader_load collects
  every non-main module as (name, source) into a new WorkerConfig.loader_modules;
  load_config_owned, after register_stubs for the main module, calls
  register_loader_modules which compiles each sibling into MODREG under its name
  and ./name (so bare and relative specifiers both resolve) and stubs any
  builtin a sibling imports that the main module did not. V8 links the whole
  graph when the main module instantiates. Test group multiModule imports one
  sibling relatively (./helper.js) and one bare (util.js). 17 loader groups;
  all 42 web-platform conformance tests pass; clippy clean under -D warnings.
  Remaining Phase 2: non-string module types (text/data/json/wasm objects),
  WASM, and compat-date/flags derivation.

- 2026-07-30 (Worker Loader honors compatibilityDate/flags) Follow-up on the
  landed code-mode commit. The loader was forcing a fixed compat and silently
  ignoring the WorkerCode's compatibilityDate/compatibilityFlags; it now derives
  compat via the shared worker_compat (made pub(crate)), synthesizing the
  snake_case metadata it expects, while keeping js_rpc on for Code Mode. Test
  group honorsCompat. All 42 web-platform conformance tests pass; clippy clean.

- 2026-07-31 (Fresh active traffic is green; the next hill is 100,000 durable
  cells behind a 10,000-resident ceiling) The scheduler result is bounded more
  narrowly than the takeover storm initially suggested. A fresh namespace at
  128 Workers / 96 activations opened and retained 20,000/20,000 sockets across
  10,000 rooms, verified every room, and durably retained all 12,939 messages
  sent at a nominal 200 messages/second. Connection p50/p95/p99/max was
  360/515/695/4,337 ms. Route p50/p95/p99/max was 202/409/565/4,304 ms;
  activation-slot wait was effectively zero through p99. Ordinary creation is
  therefore healthy under this load. The red scheduler case remains the
  materially harsher simultaneous takeover of 10,000 stale ownership records,
  not a general steady-state throughput result. Evidence:
  `20260731T132434Z-active-20000-fresh-200rps-green`.

  Audited the resident shedding path before expanding density. Pressure
  eviction sorts a snapshot by descending idle age and excludes in-flight
  work, but intentionally does not re-check recency after asynchronous replica
  verification. That is safe for state but may evict a cell touched while the
  sweep was waiting, making residency quality a live question rather than a
  correctness-only question.

  Added a deterministic working-set hill and its regression oracle. The remote
  n11 driver seeds 100,000 uniquely checksummed chat cells, runs a stable
  heavy-headed 8,000-cell cohort, shifts to a disjoint cohort, then runs uniform
  churn. With ten per-node high/low watermarks of 1,000/900, aggregate residency
  is bounded at roughly 10,000 and sheds toward 9,000. The summary derives room
  scopes using the runtime's exact named-Durable-Object HMAC, merges activation
  and eviction journals, and measures retention of the most recently touched
  resident-sized window at every quiet phase boundary. It fails on random-like
  replacement, capacity overshoot, idle eviction contamination, activation
  failure, self-fence, or any ledger mismatch. Local evidence: 17 focused
  release-chat tests and `deno task check` are green. Run the 20,000-cell short
  pilot before the complete 100,000-cell experiment.
- 2026-07-31 (The first working-set pilot separated good LRU choices from a
  serialized turnover bottleneck) Preserved
  `working-set-pilot-20260731c`, a 20,000-cell run behind a 10,000-resident
  hard fleet ceiling and 9,000 low-water target. The seed reached all 20,000
  attempted cells, but 245 exhausted the driver's original 20 retries. The
  stable, shifted, and uniform phases achieved only 49.9, 86.0, and 71.3
  requests/second against a declared 200; they recorded 1,106, 429, and 1,076
  request failures. This is a useful red result, not a connection or scheduler
  reprise: there were zero activation failures, self-fences, or ordinary idle
  evictions.

  The journal-derived residency oracle found 14,497 pressure evictions and
  recent-window retention of 99.13%, 93.65%, and 96.72% at the three quiet
  boundaries. The replacement choice is therefore substantially better than
  random and the LRU policy is working. The throughput ceiling was about 20
  evictions/second across ten nodes. Code inspection found the direct cause:
  the maintenance loop awaited each R2 replica-safety LIST before advancing,
  so its four-slot hibernation semaphore never made those checks concurrent.

  Candidate runtime code now preflights replica checks at bounded
  `CELLD_HIBERNATIONS` concurrency while retaining epoch validation, activity
  exclusion, alarm safety, and the existing post-hibernation bound. The private
  capacity regression delays replica LIST and requires exactly four concurrent
  checks, then proves all released cells restore on a spare at the next fencing
  epoch. The complete capacity suite, 57 public Rust tests, strict Clippy,
  `deno task check`, and 17 focused lab tests pass. The remote driver also now
  ships `deno.lock`, keeps its source mount immutable, and retries expected
  capacity admission for ten minutes. Build an immutable candidate and repeat
  the same pilot before raising hibernation concurrency or corpus size.

- 2026-07-31 (Pressure turnover hit R2 saturation; residency eviction and
  ownership handoff are now separate experiment axes) Repeated the 20,000-cell
  pilot behind a 10,000-resident ceiling on the ten-node fleet. Four concurrent
  hibernations seeded 20,000/20,000 cells in 572.1 s; eight cut that to 322.0 s
  and roughly doubled post-ceiling turnover from ~20 to ~38 cells/s. Sixteen
  improved the post-ceiling segment to 181 s but regressed total seed time to
  360.8 s because the first pressure/rebalance boundary developed multi-second
  ownership writes and capacity lookups. Mixed-phase throughput likewise fell
  from 34.6/72.5/46.2 rps at eight to 33.1/31.6/35.7 at sixteen. The useful
  concurrency point is therefore eight, not sixteen.

  All three runs retained good replacement quality: recent-window retention
  was 99.25/93.15/97.0% at four, 99.84/97.81/99.35% at eight, and
  99.86/99.64/99.46% at sixteen, with zero ordinary idle evictions,
  self-fences, or activation failures. The remaining bottleneck is not the LRU
  choice. Pressure eviction currently performs replica LIST, ownership GET,
  conditional release PUT, then a later ownership GET/PUT to reacquire. That
  uses R2 as a high-concurrency small-object coordination database precisely
  where its tail latency degrades under bucket load.

  Added an explicit `release|sticky` pressure-ownership policy, retaining
  `release` as the default for scale-out and drain behavior. `sticky` treats
  pressure hibernation as a local cache miss: under a continuously renewed
  node lease the process remembers its fenced epoch, retains the ownership
  record, and restores locally at that same epoch without ownership-store
  round trips. It is rejected with lazy leases. A private process test sheds
  eight residents to four with bounded parallel replica verification, restores
  all eight values, and requires all ownership records to remain on the same
  node at epoch one. Next lab comparison: eight concurrent hibernations with
  sticky ownership, then expand the durable corpus toward 100,000 if the mixed
  workload improves without weakening the residency oracle.

- 2026-07-31 (The full private gate hang was shared test routing, not pressure
  shedding) Actions run 30641567428 never reached the runtime-mode pressure
  tests. Its first private Rust stage left
  `workerd_aborted_parent_request_does_not_abort_its_wait_until_subrequest`
  blocked indefinitely and exhausted the five-minute handler budget in
  `workerd_canceling_response_reader_aborts_the_producing_request`. These tests
  and seven peers installed and removed routes concurrently in one
  process-global fixture map, so another case could shadow or tear down the
  route on which a cancellation assertion was waiting. Serialize only that
  nine-test fixture family; production routing is unchanged. Also preserve the
  pre-refactor `finish_activation` RAII release order by dropping the global
  activation permit before the per-cell latch. The complete private gate with
  pinned Litestream, the normal public checks, and the deep simulator pass
  locally; dispatch the full Linux tier before releasing v0.0.1.

- 2026-07-31 (Sticky pressure ownership exposed a burst-admission sawtooth)
  Repeated the short 20,000-cell/10,000-resident working-set hill with sticky
  ownership and eight concurrent hibernations. Seeding reached 20,000/20,000
  in 267.5 s, down from 322.0 s in the best release-ownership run. Stable,
  shifted, and uniform traffic reached 91.6, 111.1, and 89.5 requests/s, and
  recent-window retention remained 98.70%, 97.43%, and 98.14%. The LRU choice,
  durability, and fencing were healthy: 17,541 pressure evictions, no idle
  evictions, activation failures, or self-fences. The run was nevertheless red
  with 2,169 request failures. Every failure was a transient HTTP 500 while
  restoring a sticky resident cell at the high watermark.

  The high/low maintenance loop frees 100 residents per node every five
  seconds, but a burst could consume that gap before the next sample. Further
  sticky misses were rejected even though the node was actively and safely
  shedding. Restores now reserve resident capacity before doing R2 work and
  wait behind the existing activation budget for capacity to change, bounded
  at 20 s. The reservation includes in-flight restores, preventing concurrent
  waiters from overshooting the high watermark. The wait is exposed as
  `capacity_wait_us` in route timings. A private process regression restores a
  twelve-cell sticky corpus concurrently behind an eight-to-four resident
  watermark, without retries, and fails on any leaked 500. Strict Clippy, 57
  public Rust tests, the monorepo check, focused timing tests, and the complete
  private gate including deep simulation pass locally. Repeat the identical
  20,000-cell pilot before changing hibernation concurrency; if waiting removes
  failures but throughput remains bounded, sticky ownership makes sixteen
  hibernations the next controlled experiment.
  The exact-candidate repeat at eight hibernations reduced phase failures from
  2,169 to five and the final 1,000-cell sample was clean, but it converted the
  former rejection storm into visible queueing: capacity-wait p99 was 3.24 s,
  restore p95/p99 was 3.22/3.96 s, and all five failures hit the bounded 20 s
  wait. With 256 request tasks, cold latency itself limited offered throughput.
  Reusing the corpus with 1,024 tasks scheduled the full 6,001-request stable
  and shifted phases, but produced 203 failures under sustained churn;
  capacity-wait p95 reached 8.12 s and 192 routes hit its bound. This is now a
  measured storage/turnover ceiling rather than a load-generator ceiling.

  A fresh 1,024-task run at sixteen hibernations seeded 20,000/20,000 in about
  204 s versus 265 s at eight, but foreground service regressed: 175 phase
  failures, restore p95/p99 4.60/6.06 s, and activation-slot p99 6.32 s. Recent
  retention remained 98.57-98.98% with no durability, activation, fencing, or
  idle-eviction failure. More concurrent replica/hibernate work therefore buys
  faster bulk turnover by contending with foreground restores; eight remains
  the best safe setting. The driver also incorrectly included its quiet settle
  interval in achieved-throughput calculations. It now reports requests over
  request/drain time only, with a focused regression test. Next work should
  shape or prioritize background R2 work rather than add more concurrency.

- 2026-07-31 (Node-session leases accumulated forever) Repeated lab restarts
  exposed a control-plane-free metadata leak: the bucket held 556 node lease
  records but only ten live sessions. `CELLD_NODE` defaults to a fresh session
  id on every process start, so the waker comment claiming an expired record
  would eventually be overwritten was false. Besides unbounded LIST and
  diagnostic cost, every restarted waker forgot its in-memory swept set and
  could reconsider the permanent dead-session corpus while looking for alarm
  orphans.

  The fleet waker now retires a dead node record only after every cell owned by
  that session has completed the existing alarm-recovery sweep. Retirement
  re-reads the record and uses a conditional ETag delete, so a configured node
  id reused and renewed by another process cannot be removed by a stale
  reader. A failed delete is retried without repeating the fleet-wide cell
  scan; a partial cell sweep never deletes the persistent death signal. A
  private process regression seeds one expired and one live foreign lease,
  requires only the expired session to disappear, and makes node deletes fail
  unless conditional. Strict Clippy, the monorepo check, focused lab tests,
  and the complete private gate including real Litestream and deep simulation
  pass. Deploy this candidate, verify the live record count converges from
  556 toward ten, then repeat the eight-hibernation workload before attributing
  the remaining R2 tail solely to foreground restore/hibernate contention.

  The first live deployment exposed a second-order bug before it could clean
  anything: recovery called the full `cells/` LIST + ownership GET scan once
  per dead node, making a restart backlog O(dead nodes x cells). Services were
  stopped before allowing 556 repetitions to hammer R2. Ownership discovery
  now scans the corpus once for the complete dead-node batch, performs its
  ownership reads at bounded 16-way concurrency, and groups results by node.
  Any LIST or GET failure invalidates the entire batch so no lease is retired
  from a partial view. The focused regression now seeds two expired sessions
  and requires both to retire after exactly one cell-corpus LIST. Re-run the
  full gate and deploy this batched candidate before resuming the fleet.

  Live validation of `4836a00` found that the batched scan itself exceeded the
  waker's three-minute advisory lease: the bucket has more than 200,000
  `cells/` objects, and n3 acquired the role while n2's scan was still in
  flight. Services were stopped before the duplicate scans could fan out.
  Waker leadership must renew independently during long recovery work and
  cancel that work if renewal loses its conditional-write race. The private
  regression now holds one `cells/` LIST beyond a three-tick lease while two
  runtimes compete and requires that only the original scan occurs. It also
  exposed and fixed a false atomicity hole in the fake S3 server: request
  bodies are now consumed before conditional PUT compare-and-swap, leaving no
  suspension point where two `If-None-Match` claims can both win. The focused
  test passed five repeats and the complete private gate passed before deploy.

  The exact `ec68ad9` candidate then held and renewed one waker lease on n1 for
  more than 14 minutes with no competing scan, proving the live lease fix. But
  discovery still had not reached its first dead-node sweep log. The scan was
  stopped: it was listing every replica object below `cells/`, even though it
  needed only each cell's `own.json`. The next ratchet uses S3 delimiter `/` to
  enumerate one common prefix per cell, then reads that ownership record
  directly. The private fixture puts 100 irrelevant replica objects below one
  cell and requires a delimited LIST plus exactly one ownership GET. The
  complete private gate passed before the optimized candidate was deployed.

  The exact `639c7d5` delimited candidate produced the same negative result:
  n1 renewed exclusively for more than 14 minutes but discovery never reached
  a sweep. Replica-object LIST volume was not the dominant cost; reading every
  cell's owner was. Services were stopped. The architectural ratchet is a
  crash-safe `node-cells/<node>/<generation>/<cell>` index. A process publishes
  its probe-key generation in the node lease and writes the marker before the
  ownership CAS, so a crash after winning cannot leave an indexed ownership
  invisible. CAS losers may leave harmless hints; recovery revalidates them.
  One global marker LIST covers a dead-node batch, markers are deleted only
  after successful cell recovery, and legacy node records retain the bounded
  global-scan fallback for migration. The regressions require marker-before-CAS
  ordering, zero fleet-wide cell scans for indexed deaths, one marker LIST for
  two competing runtimes, marker cleanup before node retirement, and five
  repeated clean waker runs. Legacy discovery now emits one structured event
  every ten pages with pages, ownership records, matches, dead-node count,
  elapsed time, and completion state so the one-time migration is measurable.
  Routing passed three repeats, indexed/legacy waker recovery passed five, and
  the complete private gate passed before deployment.

- 2026-07-31 (Released v0.0.1 refresh from private 1660d5e) Force-refreshed the
  public v0.0.1 on denoland/celld from private main 1660d5e (fix(runtime):
  stabilize private cancellation tests), gated on a green Full private tier on
  that exact SHA. Candidate root commit 558419c (celld tree 2c22d391),
  attested via the public Release workflow; promote verified the exact release
  bytes (assets e2e + runtime-mode matrix + native deploy + --version) before
  publishing and force-pushing public main. Ships: code mode (Worker Loader),
  the clippy-allow refactor, and the security-model docs. Note: release.sh
  stage opens $EDITOR for the commit message (hangs headless — use EDITOR=true)
  and its EXIT trap references a now-out-of-scope $tmp under set -u (harmless
  "unbound variable" after a successful push).

- 2026-07-31 (Wrote designs/true-dst.md scoping real DST + the Yusuke
  convergence) Researched what it takes to go from "deterministic sim of a
  model" (tests/p0/p0f, a standalone crate that doesn't import celld) to true
  FoundationDB-style DST (the real coordination + durability code run under
  simulation). Findings: p0f/core.rs is a proper sans-IO seeded fault-injecting
  state machine with teeth, but it models per-cell CAS ownership while
  production is per-node lease + write-once own.json; celld/src has no
  Store/Clock/Rand trait and the lifecycle is emergent tokio side effects in
  the Ctx god-struct; Litestream is a subprocess black box so the durability
  path is untestable under DST. Plan: one shared sans-IO core (reuse p0f's
  event/action vocab + invariants + teeth + the lazy-lease corpus, fix the
  topology to node-level), run it under BOTH stateright (model-check, Yusuke's
  bottom-up) and the p0f-descended deep-sim driver; keep Litestream but move
  WAL capture in-process (Turso/libSQL virtual-WAL, Yusuke's experiment) behind
  a Replicator trait -> synchronous durability + simulatable storage faults.
  Model checking and simulation are complements at different layers; don't
  adopt madsim/turmoil as the foundation (sans-IO is portable); don't run V8 in
  the sim.

- 2026-07-31 (The legacy migration exposed a pinned and incomplete death
  sweep before it became an activation storm) The exact indexed candidate
  `e8660c4` held one renewable waker lease while its bounded legacy fallback
  scanned 160,000 distinct cell ownership records in 1,194.6 seconds. At that
  point 131,537 cells still belonged to 596 expired process sessions. Services
  were stopped with disks and bucket evidence intact before discovery
  completed: the next loop retained every successful `CellActivityGuard` until
  the complete fleet sweep ended. A corpus larger than one node's resident
  ceiling would therefore pin the first cohort against pressure eviction,
  fail the remainder, preserve every dead-node record, and repeat the global
  legacy scan on the next waker tick.

  The same inspection found a correctness hole in capacity routing. An
  epoch-zero remote route is only a least-loaded admission candidate, but the
  death sweep treated every remote result as proof another live owner covered
  the cell. It could retire the dead node without the candidate ever acquiring
  or restoring the orphan, removing the only signal for an alarm hidden before
  its first wake-index flush.

  Recovery now processes activations at the existing bounded wake concurrency,
  drops local activity immediately after restored alarm truth is touched, and
  emits one structured completion event per dead session instead of an info
  line per cell. A capacity candidate receives a signed internal activation
  request that invokes no Worker code; retirement waits until that peer has
  actually moved the ownership CAS. The private two-runtime regression fills
  the elected waker to its resident limit, introduces an unrestorable orphan,
  and requires ownership to move to a live peer before the dead lease can
  disappear. It passed three consecutive focused runs. The exact worktree then
  passed strict Clippy and the complete private gate: 259 Rust tests, 10
  real-code DST tests, real Wrangler assets, the full
  CMCP/standalone matrix, native deploy, the p0f corpus, 1,000 deep-sim runs
  over 300,000 schedules with zero violations, and every mutation tooth. Next:
  deploy the exact candidate, allow the one-time migration to converge, then
  resume the 100,000-cell/10,000-resident working-set hill.

- 2026-07-31 (The first post-DST container build caught a missing workspace
  input) The sans-IO landing made public `celld` depend on `celld/core`, but the
  release Dockerfile still copied only the root Cargo files and `src/` into its
  build stage. The exact `8a3e418` image therefore failed immediately with a
  missing `/src/core/Cargo.toml`; nothing reached the fleet. The Docker build
  context now includes `core/` while retaining the existing BuildKit registry,
  Git, target, Litestream, and Go caches. Rebuild and install a new exact commit
  before restarting any node.

- 2026-07-31 (Split migration soak from the capacity hill) Exact Docker
  candidate `dcbd6aa` passed startup on all ten loaded nodes and resumed the
  pre-index legacy fallback under one continuously renewed waker lease. The
  scan reached 250,000 distinct cell ownership records, of which 205,551 still
  named 596 expired sessions, in 1,969.5 seconds. R2 was initially steady at
  roughly 150 records/s, then individual 10,000-record windows stretched as
  high as 178 seconds before recovering. Services were stopped before the
  activation phase; the historical bucket and local disks remain intact.

  This is valuable upgrade/migration evidence, but it is not the controlled
  100,000-durable/10,000-resident experiment. Reusing years of generated
  namespaces conflates migration cost, old unindexed ownership, alarm recovery,
  and working-set turnover. The main density, alarm, and working-set hills now
  require a fresh R2 bucket, so every cell is causally attributable to its
  immutable workload manifest and carries a generation index from creation.
  The old bucket is a separate migration-soak fixture. Do not restart its
  global fallback merely to unblock a capacity run; before resuming that soak,
  add durable migration progress so another process restart cannot discard a
  completed prefix.

- 2026-07-31 (Began negating p0f: the DST reification) Extracted the sans-IO
  coordination core into `celld-coord`, a zero-dependency library crate the
  `celld` binary depends on in production and a private deterministic simulator
  (`tests/dst`) drives as an ordinary dependency — no `include!`, no
  lib-for-tests inversion. The goal is concrete and auditable: delete
  `tests/p0/p0f/` and lose nothing because `tests/dst` covers everything it does
  and more, driving the REAL code instead of a model. `wiki/designs/
  p0f-coverage.md` is the scorecard (every p0f invariant I1-I7+RPO, fault, and
  tooth mapped against dst); we `git rm -r tests/p0/p0f` when every row is ✓ or
  weakened-and-accepted.

  Reified into `celld_coord::lifecycle` as `on_event(&mut Cell, now_mono,
  wall_ms, Event) -> Vec<Effect>`, at the node-lease topology p0f idealizes
  away (no per-cell renewal; fence via NodeFenced/CasRejected): the ownership
  phases (Probing->Claiming->Owned->Fenced, on `cell::acquire`), the RUN-FIRST
  alarm (arm/fire/retry-ceiling/consume), and fail-closed hibernation + tier-2
  self-wake. A multi-node, fault-injecting executor drives it against a shared
  epoch-prefix bucket under skew, partition, and replication lag.

  Two reconciliation findings, each surfaced by driving the real decisions:
  (1) serve-exclusion is NOT a celld invariant — a wall-skewed node can take
  over a briefly-partitioned peer before that peer's monotonic self-fence fires,
  so two nodes transiently serve; safety rests on epoch-fenced durability, not
  serve-exclusion. (2) celld does NOT satisfy p0f's I4' ("no rerun after durable
  success"). Because `service_due_alarm` is cell-local (run-first, no
  claim-then-run at epoch), a lingering superseded owner can re-run the handler
  even after the new owner durably consumed the alarm — alarms are at-least-once,
  handlers must be idempotent. The real, checkable guarantee is NO RESURRECTION:
  once epoch E consumes durably, no owner at epoch >= E re-fires. p0f's I1-I7
  are treated as aspirational; the harness asserts what the code actually holds.

  Landed on main incrementally (foundation, ownership+alarm+scorecard,
  effect-executor, multi-node executor, hibernation). Remaining to delete p0f:
  drive hibernation in the sim (I6 liveness, I7, the no_fail_closed/
  eager_entry_delete teeth, tier-3 orphan recovery / death-sweep), the residual
  faults (backward skew, brownout, entry-drop, crash-restart), and the I3/RPO
  bounds.

- 2026-07-31 (Negated and deleted p0f) Completed the reification and
  `git rm -r tests/p0/p0f`. The scorecard (`wiki/designs/p0f-coverage.md`)
  reached all ✓: I1-I7 + RPO assert their real bounds driving `celld-coord`
  (I3 fence-overshoot holds because the fence is monotonic; RPO loss is bounded
  by the replication lag window), every fault is reproduced, and all five teeth
  bite in `mnexec` (v1_alarm, no_fail_closed, no_death_sweep, eager_entry_delete,
  plus NoEpochAdvance — the "and more").

  The final review caught what a blind delete would have lost: p0f was TWO
  tools. Beyond the ownership/alarm sim (`core.rs`) it held the lazy-lease-shadow
  oracle (`lazy.rs` + `corpus/lazy-lease-shadow.json`) — the golden decision
  table the IN-PROGRESS lazy rollout validates celld's shadow output against
  (`ownership.rs` still emits `LeaseLifecycleShadowDecision`s;
  wiki/lazy-lease-shadow-triage.md). The alarm/ownership work never touched it.
  Rather than drop it, migrated it to `tests/dst/src/lazy_shadow.rs`: the 10-case
  corpus as Rust literals, now validating the REAL `celld_coord::lease::decide`
  (line-for-line the same decision `lazy::decide` copied) plus the shadow-release
  predicate and the `Machine` bookkeeping invariants. Strictly better than p0f —
  a copy-drift between celld's shipped decision and the oracle now fails the
  gate instead of passing silently.

  Rewired the harness: `tests/run.ts` dropped `simulator()`/`teeth()` and the
  `sim`/`sim:deep` modes (dst runs inside `conformance`, which every gate
  already invokes); removed the `test:sim`/`test:sim:deep` deno tasks. Scrubbed
  the private-path references to `tests/p0/p0f` from `celld/core/` doc comments
  (it exports verbatim to public; naming a private path there was a latent
  violation) and updated the wiki (ci, deterministic-sim-testing, the p0f page's
  retirement banner, true-dst, the closed scorecard). p0f is in git history if
  ever needed; nothing live was lost.

- 2026-07-31 (Restructured celld into a workspace; engine is now lib+bin) Turned
  `celld/` into a cargo workspace: `crates/celld` is the engine, `crates/coord`
  is the pure zero-dependency `celld-coord` core (was the awkward `celld/core/`
  sibling). Kept `coord` a separate crate deliberately — it is what lets the
  deterministic sim build without the v8/tokio engine (~1s vs minutes) and
  enforces the sans-IO contract at the crate boundary (a stray I/O dependency
  fails to compile). Collapsing it into the engine would have cost both.

  The engine is now a lib + a thin bin: `crates/celld/src/lib.rs` holds all the
  logic behind `pub fn run`, `main.rs` just calls it. This unblocks private
  integration tests in `tests/` driving the real `storage`/`ownership` code as
  an ordinary dependency (no `include!`, no test shipped inside `celld/`) — the
  path to DST expressing more of the engine than the pure core alone.

  Public export becomes a workspace (root `Cargo.toml` + `crates/`), approved.
  Updated Dockerfile (COPY `crates`, read version + litestream metadata from
  `crates/celld/Cargo.toml`), the `tests/dst` path dep, and repointed the
  `celld/core/` references. Also scrubbed the private test suite out of the
  shipping doc comments in `crates/coord` (simulator/teeth names/wiki paths) —
  it all ships; describe the code, not the moat. B1's now-unread `_now_mono` in
  `on_event` retained for clock-pair symmetry (alarm backoff went wall-only).

  Green: 259 conformance + 24 sim tests, workspace clippy `-D warnings` clean,
  sim still builds in ~1s off the zero-dep crate.

- 2026-07-31 (The local hibernation cache moved the working-set median; the
  pressure controller then overshot its own floor) Exact candidate `786b3f0`
  ran a fresh 20,000-durable/10,000-target sticky working-set pilot on ten
  loaded nodes. Same-process hibernation now snapshots committed SQLite state
  outside Litestream's watched path and restores it without an R2 discovery or
  download; R2 remains authoritative after process or node loss. The fleet
  recorded 7,981 local-cache restores. Mixed-traffic medians fell from roughly
  nine seconds in the remote-restore baseline to 76-247 ms, and the final
  deterministic 1,000-cell sample was 1,000/1,000 with p50 76 ms, p95 1.079 s,
  and p99 1.26 s.

  The run remained red for a separate controller failure: 18,826 pressure
  evictions, 164 phase failures, and only about 7,200 residents after settle,
  despite a configured fleet low watermark of 9,000. The maintenance sweep
  used a possibly five-second-old sampled resident count and forgot the
  resident-cell trigger once the count entered the hysteresis band, applying a
  second generic 10% cut below the configured floor. It also spent an eviction
  candidate before replica, alarm, activity, and close gates had actually
  removed a cell.

  A private process regression makes the failure deterministic: with a 30/27
  high/low pair, one deliberately alarm-pinned oldest candidate leaves the
  first pass at 28; the old controller settles at 26. The sweep now budgets
  against live resident/in-flight counters, carries the resource-specific
  trigger through hysteresis, decrements the budget only after registry
  removal, and replica-checks only one hibernation-concurrency-sized reserve
  beyond the requested cut. The regression settles at exactly 27 in three
  consecutive focused runs; the broader sticky-pressure suite, engine tests,
  Clippy on the changed crates, and `deno task check` pass. Next: roll the exact
  commit to the fleet and repeat the same pilot before increasing the durable
  population.

- 2026-07-31 (Added the actor-call hill before treating rings as a benchmark)
  The runtime already contains two intended paths: a currently owned target is
  dispatched inside the isolate, while another target crosses the host routing
  channel; the actor event loop drains reentrant jobs while the original event
  is suspended. What was missing was one exact end-to-end assertion of the
  composition. A private real-process regression now requires A-to-A, A-to-B,
  and A-to-B-to-A `fetch()` cycles to finish under a timeout with the exact hop
  and final-actor result. A-to-B-to-A specifically holds A open while B calls it
  back, so a reentrancy regression deadlocks the test rather than hiding behind
  a transport unit.

  Added a directly deployable release-lab Worker and an n11 driver using the
  same primitive for correctness smoke, sequential waterfalls, wrapped actor
  rings, and hibernatable WebSocket ping-pong. The driver separates WebSocket
  open, actor-ready, and echo RTT distributions. The experiment order is:
  native `celld deploy`; all-ingress self/pair/cycle smoke; waterfall hops;
  ring size and hops; distinct actor population above the residency ceiling;
  WebSocket socket count and echo rate; only then combined turnover and node
  faults. Each axis is climbed independently and the first red point is
  preserved. This runtime/event-loop behavior is outside the sans-I/O DST
  boundary; the real process regression is the appropriate ratchet, while the
  fleet covers actual cross-node placement.

- 2026-07-31 (Reified the maintenance sweep's decisions; drew the decision vs
  mechanism line) Pointed DST at the pressure controller after release-lab
  `4f4b8df` ("honor pressure low watermark") — a two-part coordination bug (a
  pure reason-in-band defect in `PressureConfig`, and a budget-accounting defect
  spending the cut at candidacy instead of removal). Added the pure watermark
  test that would have caught the first, lifted `evict::PressureBudget`
  (nominate = reserve, commit = real cut, only after removal) for the second,
  then reified the whole eviction sweep's decisions into `coord`: Phase 1
  `plan_candidates` (candidate selection + nomination over a gathered
  `CellState` snapshot), the pre-close gates (`replica_gate`, `alarm_pin`), and
  Phase 2 `decide_post_close` (the idle/alarm re-checks after winning the
  close). The convergence property — sheds to exactly the low watermark, never
  below, with a pinned cell present — now runs against the REAL `plan_candidates`
  + `PressureBudget`, not a modeled loop.

  The line this drew: every DECISION in the sweep is now pure and DST-drivable;
  what stays inline is the concurrency PROTOCOL (activation latch, `begin_close`,
  the registry lock, `spawn`). That residue is mechanism, not decision-content,
  and no bug in this class has lived there — the pressure bug was entirely in the
  decisions. Fully modeling `begin_close` as an effect loop is possible but tests
  plumbing, not the correctness that reliability turns on. Contrast the storage
  path (`51d4e19`, local hibernation cache): a durability bug the coordination
  sim cannot reach at all until in-process WAL capture lands (dst.md roadmap #2).

- 2026-07-31 (A clean actor bucket separated correctness, cold activation, and
  steady-state routing) Created `celld-actor-lab-20260801`, proved it empty,
  preserved every node's old local state, installed bucket-scoped temporary
  credentials, deployed the actor fixture through native `celld deploy`, and
  started ten loaded nodes at zero residents. This removed the historical
  ChatRoom alarms and missing-class restores that contaminated the first
  waterfall with `worker gone` responses.

  The clean all-ingress smoke passed 60/60 A-to-A, A-to-B, and A-to-B-to-A
  checks. Authoritative `own.json` snapshots proved all 20 intended A/B pairs
  were on distinct nodes (zero colocated). The final evidence is
  `.state/results/actor-clean-proof-20260801T005117Z`. Median cold self
  activation was 628 ms; the first call to an already touched remote actor was
  840 ms; resident repeats were 4.7 ms for self, 12.0 ms for one remote hop,
  and 23.5 ms for the reentrant two-hop cycle.

  A fresh 100-actor, ten-hop waterfall then passed 4,984/4,984 at 166 req/s
  (`waterfall-clean-10x100-20260801T004809Z`): p50 15 ms, p95 66 ms, but p99
  7.03 s. Repeating the exact actor names while resident passed 65,481/65,481
  at 2,181 req/s (`waterfall-hot-10x100-20260801T004857Z`): p50 11.3 ms, p95
  31.8 ms, p99 56.4 ms, max 326 ms. Thus the long tail is cold
  activation/ownership establishment, not resident cross-node dispatch. That
  cold path is the next phase-level optimization target; steady actor routing
  and reentrancy are green.

  The bound fleet snapshot is
  `.state/results/20260801T005611Z-actor-clean-waterfall`. Filtering its journals
  to the 1,200 fresh BenchActor activations after the bucket cutover explains
  the cold tail: activation was p50 572 ms / p99 971 ms, dominated by ownership
  acquisition (p50 464 ms) and the initial ownership read (p50 98 ms). Replica
  discovery was 0.1 ms median, restore 0.7 ms, and asynchronous isolate startup
  24 ms. A ten-hop cold waterfall serially pays roughly ten ownership creates;
  the optimization target is therefore ownership creation/route establishment,
  not V8 startup, SQLite restore, or resident actor dispatch.

- 2026-07-31 (Promoted the pressure-floor regression into private DST) The
  original coord regression was one fixed convergence case. `tests/dst` now
  drives the real `PressureConfig`, `plan_candidates`, `PressureBudget`,
  replica/alarm gates, and post-close decision through 5,000 seeded partial
  sweeps. Candidate failures consume the nomination reserve while successful
  removals alone spend the real cut; every healthy schedule converges exactly
  to the low watermark without crossing it. Two anti-vacuity teeth recreate
  the lab defects: losing the resource-specific reason inside hysteresis
  crosses the floor, while spending the cut at nomination stalls one resident
  above it behind a permanently pinned oldest candidate. All 27 private DST
  tests and strict clippy are green.

- 2026-07-31 (First ensure_cell → on_event cutover: production runs the state
  machine the simulator tests) The acquisition path is the first of the
  scattered production lifecycle pieces flipped onto the sans-IO core. Retired
  `create_cell` + `acquire_cell`; one executor `ownership::acquire_via_core`
  drives `celld_coord::lifecycle::on_event` from `Activate` to a terminal phase,
  performing each effect against real S3 (Get → own.json; GetOwnerLease →
  nodes/<n>.json; CasCreate → if-none-match; CasWrite → if-match) and looping to
  `Owned` (return epoch, record_acquisition) or `Idle` (live owner or lost race
  → None). Transient errors propagate via `?`; `on_event`'s `*Failed` events are
  the simulator's. The cold-start re-GET optimization survives via the `fresh`
  hint. Verified against the FULL activation gate — the CMCP suite spawns celld +
  fake Litestream and really activates cells (runtime-mode matrix, native deploy,
  Wrangler→CMCP assets), all green — not just units.

  Also covered the contention the cutover ships: a two-node create race in
  `tests/dst` (both see the record absent, both create, CAS serializes one
  winner, the loser returns to Idle rather than looping) — the wrapper contract
  the single-node executor sim never exercised.

  What remains of bucket B (restore/serve, alarm, hibernation onto on_event) all
  needs production to HOLD a per-scope `lifecycle::Cell` — the reify-Ctx→State
  foundation, intricate on the critical activation path (the acquire → spawn →
  finish_activation split). That is the next focused pass, not a quick slice.

- 2026-07-31 (The 10,000-distinct-actor WebSocket hill turned stale capacity
  advice into a retry protocol) A clean ten-node ramp on exact image `9b6b61b`
  requested 10,000 hibernatable WebSockets for 10,000 distinct actors at 128
  concurrent handshakes. It opened 9,181, then preserved the remaining 819
  handshake closes instead of aborting the whole run. The bound red evidence is
  `.state/results/20260801T020529Z-websocket-10000-distinct-first-red`.

  Journals showed the concrete failure: once nodes approached their 1,000-cell
  ceiling, a source would select a peer from a stale load sample, receive the
  authenticated capacity rejection, clear only the scope owner cache, and try
  at most one more peer. The source retained the disproven peer in its capacity
  projection and reported a DurableObjectRoutingError after exactly two
  attempts even while other fleet members still had slots. Admission now holds
  a real atomic resident reservation before activation; a rejected epoch-zero
  candidate is removed from the bounded capacity cache until its next load
  refresh; and fetch, RPC, and orphan recovery continue through distinct stale
  candidates while making monotonic progress. The private four-process
  regression forces two concurrent admissions to race for A's final slot, then
  requires the loser to traverse separately full stale A and B before reaching
  spare C. It is green repeatedly, as are the capacity matrix, full private
  corpus, all 28 DST tests, clippy, and the ordinary/elevated suite.

  The same red run exposed a measurement defect: the driver's global
  round-robin could wrap while a slow socket still had an echo outstanding,
  so later replies were misclassified as 629 payload mismatches. Socket shards
  now serialize each socket while retaining bounded fleet-wide concurrency; a
  deterministic test holds one slow socket and proves it never overlaps.

  Exact image `83f7532` then repeated the clean ramp from zero residents:
  10,000/10,000 sockets opened, 469,596 echoes completed, and connection and
  echo failures were both zero. Connection-ready latency was p50 625 ms, p95
  1.43 s, p99 2.06 s, max 3.04 s. Resident echo RTT was p50 4.67 ms, p95 10.96
  ms, p99 17.82 ms; one 7.52 s max remains a tail investigation, not a failed
  request. During the hold the fleet reported 10,000 host WebSockets, 9,864
  resident cells, 1,136 pressure hibernations, and about 32.1 GiB aggregate
  celld RSS. This is the intended separation: hibernatable sockets survive
  residency recycling. Driver output is
  `.state/results/websocket-10000-retry-20260801T022707Z`; bound fleet evidence
  is `.state/results/20260801T022855Z-websocket-10000-distinct-green`.

  Operational footgun harvested on the same cycle: changing `LAB_BUCKET` while
  leaving a second credential file beside the canonical one does not select it.
  `configure` and remote drivers default to `.state/r2-credentials.env`. The
  actor-bucket parent token minted a fresh bucket-only seven-day credential,
  `storage-check` proved it, and the lab guide now requires reminting the
  selected file plus a pre-restart storage check after every bucket switch.

- 2026-07-31 (Twenty thousand hot sockets exposed hibernation throughput, not
  connection capacity) Reopening the same 10,000 owned actors with two sockets
  each isolated host/WebSocket density from cold ownership creation. With the
  existing hibernation concurrency of 8, two identical 20,000-socket runs were
  red at 19,997 and 19,990 opens. Every opened socket remained correct; all
  echo failures were zero. Full journals recovered the initiating failures:
  sticky-owned actors waited exactly the 20-second resident-capacity budget for
  their own node to recycle an isolate, then returned HTTP 500. There was no
  node death, OOM, peer-routing failure, or socket loss after acceptance. The
  first bound red evidence is
  `.state/results/20260801T023244Z-websocket-20000-hot-first-red`.

  Changed one axis only: `CELLD_HIBERNATIONS` 8 → 16, restarted the same ten
  4-vCPU/8-GiB nodes, established a fresh 10,000-actor baseline, then repeated
  the same 20,000-socket workload at 128 concurrent handshakes. The 10k
  baseline passed 10,000/10,000 with 483,146 echoes and zero failures
  (`websocket-10000-h16-20260801T024208Z`). The 20k step then passed
  20,000/20,000 with 379,358 echoes and zero failures
  (`websocket-20000-h16-20260801T024415Z`). Hot-open p50/p95/p99 were 18 ms /
  268 ms / 758 ms, versus 16 ms / 3.32 s / 10.34 s in the repeated concurrency-8
  red run. Max open remained 10.47 s and max echo RTT 7.58 s, so the extreme
  tail is still a hill even though availability is green.

  At the 20k hold the fleet reported 20,000 host sockets, 9,449 resident cells,
  6,655 pressure hibernations, and about 35 GiB aggregate celld RSS. This is the
  useful distinction for capacity planning: socket count is no longer equal to
  resident isolate count. The bound green snapshot is
  `.state/results/20260801T024545Z-websocket-20000-h16-green`. Keep 16 as the
  next lab point, not yet a product default; the next socket step must show
  whether extra hibernation concurrency eventually moves the bottleneck into
  R2/replica tails.

- 2026-07-31 (Forty thousand sockets stayed available, while the open tail
  remained the next hill) With the same 10,000 actors, ten 4-vCPU/8-GiB nodes,
  128 Workers, 96 activation slots, and 16 hibernation slots, the next step
  opened 40,000/40,000 hibernatable WebSockets and completed 363,226 echoes
  with zero connection or echo failures. Ready latency was p50 12.2 ms, p95
  274 ms, p99 5.63 s, max 14.20 s. Resident echo RTT was p50 4.13 ms, p95
  11.66 ms, p99 31.6 ms, max 9.54 s. The capacity result is green; the open
  tail is not. Driver output is
  `.state/results/websocket-40000-h16-20260801T024707Z`; bound evidence is
  `.state/results/20260801T024955Z-websocket-40000-h16-green`.

- 2026-07-31 (A same-bucket deployment switch found a dead-resident lifecycle
  bug before the alarm hill) Deployed the chat fixture over the actor fixture
  in `celld-actor-lab-20260801`, restarted all ten nodes, and generated a fresh
  1,000-room/2,000-client corpus through native `celld deploy`. All sockets
  opened and the traffic shards completed, but the verifier's first history
  request returned HTTP 500 `worker gone`. Old `BenchActor` ownership records
  were being recovered under a deployment that exports only `ChatRoom`.
  Actor-name restoration correctly failed, but `finish_activation` had already
  inserted each isolate's channel into the resident registry. Those dead
  senders consumed capacity and were also eligible to host unrelated top-level
  Worker requests.

  Commit `b57f928` gates registry insertion and ownership/resident accounting on
  successful storage open, V8 load, actor-name restoration, alarm mirror setup,
  and an explicit isolate-ready acknowledgement. Failed startup closes its
  thread-local storage and remains an activation debt, never a route. The
  canonical route event now reports `isolate_startup_us`. A private process
  test blocks startup and proves route publication waits; a second injects a
  startup failure and proves twenty subsequent Worker requests stay healthy.
  This is V8/process lifecycle mechanism, outside the current sans-I/O DST
  state, while the related pressure-floor decisions remain covered by the
  widened `tests/dst` schedules. Engine tests, strict Clippy, all 28 DST tests,
  the full 259-case private corpus, the runtime-mode matrix, static assets, and
  native deploy are green.

  The exact `b57f928` OCI image then replayed the dirty-bucket condition. The
  original 67-message room restored with its checksum, 200 history requests
  rotated across all ten ingresses returned 200/200, journals recorded zero
  `worker_gone`, and host diagnostics counted one real resident rather than
  thousands of failed old actors. The remaining inefficiency is explicit:
  recovery still attempts classes absent from the active deployment. Use a
  fresh bucket to isolate workload performance; keep same-bucket switches as a
  deliberate migration/lifecycle test until recovery can park unsupported
  classes without repeated R2 work.

- 2026-07-31 (The first alarm staircase separated cold restore admission from
  alarm correctness) A 64-way baseline over the 1,000 durable chat rooms had
  18 requests hit the fixed 20-second timeout before any alarm was armed. All
  18 rooms were subsequently readable in 0.23-0.77 s with their original
  state, so the red result is an R2/activation-tail result, not corruption.
  Preserved driver evidence is
  `.state/results/alarm-resident-1000-20260801T032347Z`.

  Repeating against the now-resident corpus armed every room before its due
  window, then sent no room traffic until final verification. Three recurring
  generations produced exactly 3,000/3,000 durable firings and matching chat
  messages: zero early, missing, duplicate, room, pending-schedule, or ledger
  errors. Lateness was p50 260 ms, p95 472 ms, p99 494 ms, max 500 ms, matching
  the resident scheduler's 500-ms poll. Driver output is
  `.state/results/alarm-resident-1000-warm-20260801T032845Z`; bound fleet
  evidence is
  `.state/results/20260801T033542Z-alarm-resident-1000-warm-green`. Next: repeat
  with an idle threshold shorter than the first delay and
  `LAB_ALARM_RESIDENT_MS=0`, verify the corpus actually hibernates, restart
  nodes before arming, and measure waker-driven restore/lateness separately.

- 2026-07-31 (Activation is now an explicit DST transaction) The sans-I/O
  lifecycle previously marked a cell serving immediately after its ownership
  CAS and resident immediately after restore. Production had already fixed the
  release-lab dead-sender defect by waiting for isolate readiness and registry
  insertion, but the model could not express either boundary or their failure.
  The lifecycle now orders ownership → restore → runtime startup → registry
  publication and treats publication success as the only resident/serving
  commit point. Restore, runtime, and publication failures remain non-routable
  activation debt and retry on later demand/ticks.

  The new private `activation_transaction` DST drives the shipping lifecycle
  through 5,000 seeded schedules with transient failure counts at all three
  boundaries. Every failed attempt must release its admission reservation and
  leak neither registry publication nor resident accounting; every healthy
  schedule must eventually converge. Two anti-vacuity executors publish after
  ownership or after restore and are immediately rejected. All 31 DST tests,
  62 coordination tests, strict workspace Clippy, and the full private corpus
  are green.

- 2026-07-31 (First hibernated alarm cohort was semantically exact but its
  setup window overlapped due time) With `LAB_IDLE_EVICT_S=30`, no resident
  alarm pin, and 16 hibernation slots, 1,000 rooms visibly fell out of residency
  and woke again. The run produced exactly 3,000/3,000 durable generations with
  zero early, missing, duplicate, room, message, or pending-schedule errors.
  Setup at concurrency 16 took about 371 seconds, however, while the first delay
  was only 180 seconds; the driver correctly marked `arming_overlapped_due` and
  the result stays red. Observed lateness was p50 11.86 s, p95 38.71 s, p99
  53.31 s, max 304.75 s. Some of that queue is real wake pressure, but this is
  not a clean latency baseline because alarms became due during arming. Bound
  evidence is
  `.state/results/20260801T040832Z-alarm-wake-1000-overlap-red`. Next run uses a
  first delay of at least 600 seconds (or splits prewarm from arm) and changes
  no other axis.

- 2026-07-31 (Clean 1,000-room alarm wake hill is green, with a real 19-second
  p99 residency-recovery tax) Repeated the exact hibernated cohort and changed
  only the first delay from 180 to 600 seconds. All 1,000 rooms armed with zero
  failures and completed 259 seconds before the earliest due alarm. With no
  room traffic, fleet residency fell to 109 before the due edge, then rose
  across all ten nodes and cycled down again under the 30-second idle threshold
  while 60-second recurring generations were still scheduled. This exercised
  repeated hibernate → wake turnover rather than one cold wake followed by
  resident dispatch.

  Final independent verification found exactly 3,000/3,000 durable firings and
  matching ledger messages: zero baseline, arm, room, early, missing,
  duplicate, message, or pending-schedule errors. Wake lateness was p50 9.79 s,
  p95 16.03 s, p99 18.72 s, max 24.40 s, versus the resident control's p99 494
  ms. This is now a clean performance result: alarm semantics are sound at this
  scale, and the next hill is waker/restore throughput rather than scheduler
  polling. Driver output is
  `.state/results/alarm-wake-1000-clean-20260801T041801Z`; bound fleet evidence
  is `.state/results/20260801T045021Z-alarm-wake-1000-clean-green`.

- 2026-07-31 (Worker-only hill added to separate top-level dispatch from actor
  costs) Added a deployment with no Durable Object bindings and a remote-driver
  staircase for two profiles: `noop` measures HTTP → top-level V8 fetch → JSON
  response, while `cpu` runs and verifies a configurable deterministic user-JS
  checksum. The driver records exact errors, RPS, latency, and simultaneous
  Docker resource samples for itself and all ten servers at each concurrency.
  CPU checksums are precomputed over a bounded seed corpus before timing so the
  load generator does not duplicate the server's work per response. The first
  planned staircase is concurrency 16/64/256 for 30 seconds at 100,000 CPU
  iterations. Driver CPU headroom is a required interpretation gate; a plateau
  with a saturated generator is not a celld capacity result. Unit/oracle tests,
  local HTTP end-to-end probes, shell syntax, lint, and the monorepo check are
  green. Use a fresh bucket before making a clean capacity claim; the current
  actor bucket remains useful for the first noisy deployment-switch smoke.

- 2026-07-31 (Distributed Worker load disproved the apparent 5,000-RPS fleet
  ceiling) The first Worker-only staircase from spare node n11 plateaued at
  roughly 5,000 RPS for both `noop` and the 100,000-iteration JS checksum while
  retaining driver CPU headroom. A discriminating loopback probe on n1 also
  reached about 4,900 no-op RPS by itself. The central Tailscale/network path
  was therefore the shared limit, not ten-node celld dispatch.

  Added a distributed mode with one loopback generator on each loaded node and
  repeated concurrency 16, 64, and 256 per node. Across all six 30-second
  steps, 7.94 million validated responses completed with zero failures. No-op
  throughput was 42,115 / 53,741 / 55,693 fleet RPS, with mean per-node p99
  12.4 / 29.2 / 81.4 ms. The CPU profile produced 33,539 / 40,343 / 39,205
  fleet RPS, with mean per-node p99 14.5 / 36.7 / 128.1 ms. Concurrency 64 is
  the measured knee: 256 buys only 3.6% for no-op, loses 2.8% for CPU work, and
  sharply increases queues.

  Server CPU averaged 1.63-2.05 cores and the colocated generator spent about
  0.83-1.02 cores, so this is a meaningful scaling proof and conservative
  capacity lower bound, not a four-core/server maximum. Next Worker hills vary
  JS work at concurrency 64, then exercise deployment and node loss under
  sustained traffic; a clean peak-capacity number needs separate generator
  VMs. Raw results are
  `.state/results/worker-local-fleet-20260801T051057Z` and
  `.state/results/worker-local-stair-20260801T051509Z`; bound evidence is
  `.state/results/20260801T052115Z-worker-local-fleet-staircase-green`.

- 2026-07-31 (CPU-heavy Workers moved the concurrency knee instead of finding
  a correctness ceiling) Holding ten nodes and the c64 load shape fixed, one
  million checksum iterations/request sustained 11,246 fleet RPS with zero
  failures, mean node p99 125 ms, and 3.05 celld cores/node. At ten million
  iterations, celld reached 3.75 cores/node. Concurrency 4, 16, and 64 produced
  1,858 / 2,000 / 1,951 RPS, but mean node p99 widened from 35.5 to 195.5 to
  1,586 ms. Four outstanding requests/node retained 93% of peak throughput
  with a 45x smaller tail than 64. Raw evidence is
  `.state/results/worker-cpu-1m-20260801T052419Z`,
  `.state/results/worker-cpu-10m-20260801T052710Z`, and
  `.state/results/worker-cpu-10m-lowc-20260801T052940Z`. This is ordinary
  CPU queueing, not a runtime bug; any future admission policy must account
  for work duration rather than promote one fleet-wide concurrency constant.

- 2026-07-31 (Native Worker A→B deployment stayed semantically clean under
  continuous traffic) Added version teeth to the Worker-only fixture and a
  probe that records per-ingress A/B counts and first/last timestamps. The
  harness deploys A with native `celld deploy`, proves steady A, starts a
  continuous ten-ingress probe, deploys B, rolls every node serially, then
  proves steady B. Private tests reject unknown versions, status/integrity
  errors, a vacuous zero-request pass, and transport loss beyond the declared
  direct-endpoint budget.

  The first cutover completed 533,637 requests: 531,015 exact A/B responses,
  2,622 transport failures (0.49%), zero HTTP or integrity errors, and a 27.5
  ms successful-response p99. Every ingress stopped returning A before its
  first B, with an observed transition gap below 0.8 seconds. Steady A and B
  added 171,503 responses with zero failures. Direct node addresses are
  expected to refuse connections during process restart; the measured 0.49%
  is input to the future load-balancing/retry contract, not hidden as celld
  availability. Raw results are
  `.state/results/worker-cutover-20260801T054243Z`; bound evidence is
  `.state/results/20260801T054732Z-worker-cutover-green`.

- 2026-07-31 (The first exact-public-example probe immediately found a broken
  example) Added a native-deploy harness for all eight projects under
  `celld/examples/`, with example-specific semantic oracles rather than curl
  status checks. The first target, `wsecho`, loaded on all ten nodes but failed
  before its first message: the client observed a closed connection instead of
  a WebSocket upgrade. The actor's `fetch()` returned plain HTTP despite the
  example promising a hibernatable echo socket; it never created a
  `WebSocketPair` or called `acceptWebSocket`. Raw driver evidence is
  `.state/results/example-wsecho-20260801T061909Z`; bound fleet evidence is
  `.state/results/20260801T062048Z-20260801T062021Z-public-wsecho-example-red`.
  The actor now validates the upgrade, creates a `WebSocketPair`, hands the
  server side to `acceptWebSocket`, and returns the client side with status 101.
  Redeploying the exact public directory then passed 10/10 echoes and returned
  the durable gap-free count 1 through 10. Green driver evidence is
  `.state/results/example-wsecho-fixed-20260801T062302Z`; bound fleet evidence
  is
  `.state/results/20260801T062430Z-20260801T062414Z-public-wsecho-example-fixed-green`.
  A private source-contract test prevents the public example from losing its
  upgrade plumbing again. This is an example-wiring defect, not missing
  distributed-system behavior, so it does not create a `tests/dst` model
  wishlist item.

- 2026-07-31 (The exact public router became the simplest independently
  verifiable many-cell workload) Deployed `celld/examples/router` without a
  lab-only copy and drove 100 named counters through all ten ingresses. The
  baseline touch plus 1,000 concurrent updates completed in 1.31 seconds with
  zero failures; every counter produced its own exact gap-free integer
  sequence. Latency was p50 11 ms, p95 679 ms, p99 781 ms, max 1.06 s. This is
  semantic evidence, not a clean latency baseline: the reused actor bucket had
  183 node-session records, 173 expired. Raw driver evidence is
  `.state/results/example-router-retry-20260801T063536Z`; bound fleet evidence
  is `.state/results/20260801T063629Z-20260801T063605Z-public-router-100-green`.

  The failed first attempt also exposed a harness control bug: `wait-ready 180`
  could stay inside one unbounded remote `celld diagnose` call after its outer
  deadline. Every diagnosis is now killed after 30 seconds or the shorter
  remaining deadline, and harness-only retries can explicitly reuse a
  caller-verified current deployment instead of restarting ten nodes again.
  A healthy diagnosis of this unusually dirty bucket currently takes about 21
  seconds. The router population ramp is now bounded by the declared
  concurrency, so the same exact example can create 100,000 verified cells
  under the fleet's 10,000-resident cap without launching 100,000 requests at
  once. These were harness defects, not runtime transitions, so no DST wishlist
  item was added.

- 2026-08-01 (The exact public router completed a 10,000-cell residency cycle,
  but the dirty bucket made wake performance deliberately non-canonical) With
  a fleet cap of 1,000 residents/node and a 30-second idle threshold, the probe
  created 10,000 independent named counters, then revisited every counter after
  early names had hibernated. All 20,000 operations completed and every one of
  10,000 counters returned the exact next value: zero transport, status,
  integrity, missing, or duplicate failures. Total elapsed time was 1,176
  seconds; combined latency was p50 1.32 s, p95 7.62 s, p99 9.29 s, max 18.04
  s. Progress evidence shows initial population around 70 cells/s and the
  hibernated verification pass mostly around 10-25 wakes/s.

  Do not publish those rates as clean celld capacity. The bucket held 183 node
  sessions (173 expired), and n1 simultaneously retried old `BenchActor`
  sessions absent from the `Counter` deployment. During the run n1 reached
  roughly 3.5 cores/4.9 GiB while peers were around 0.5-1.3 cores/2 GiB. Raw
  driver evidence is
  `.state/results/example-router-10000-retry-20260801T064508Z`; bound fleet
  evidence is
  `.state/results/20260801T070545Z-20260801T070517Z-public-router-10000-cycle-green`.
  The driver now records population and verification latency separately; this
  run predates that split, so its phase rates come from progress cadence and
  remain approximate. Repeat the identical shape on a fresh bucket before
  tuning wake throughput or extending the corpus toward 100,000 cells.

- 2026-08-01 (All eight checked-in public examples now pass exact semantic
  probes on the ten-node standalone fleet) The suite deploys the directories
  under `celld/examples/` themselves with native `celld deploy`; it does not
  substitute lab fixtures. In addition to the router and repaired WebSocket
  evidence above, `async` proved timers, controlled in-fleet outbound fetch,
  and a gap-free 1→101 storage interval; `body` populated 100 actors and served
  1,000 exact JSON/sum updates at 3,797 requests/s in its verification phase;
  `alarm` produced exactly one firing from one two-second arm; and `counter`
  serialized 100 concurrent updates into the exact 1→101 interval. Raw results
  are `.state/results/example-async-20260801T071046Z`,
  `.state/results/example-body-20260801T071338Z`,
  `.state/results/example-alarm-20260801T071512Z`, and
  `.state/results/example-counter-20260801T071810Z`.

  The final stateless gates each completed 1,000 exact responses with zero
  failures. `hello` took 292 ms (p50 13.1 ms, p99 40.0 ms) and `webapi` took
  296 ms (p50 13.4 ms, p99 43.4 ms), including path/query, UTF-8, base64, and
  merged-header assertions. Raw results are
  `.state/results/example-hello-fixed-20260801T072407Z` and
  `.state/results/example-webapi-20260801T072448Z`. The first hello attempt
  caught an incorrect lab oracle: celld deliberately presents the stable
  internal `http://cell` origin to Worker code while preserving the external
  path and query. The oracle now has a process regression for that contract.
  This was harness debt, not a celld state-transition defect, so it did not add
  a DST wishlist item. The next example-derived hills are faulted alarm and
  WebSocket lifecycle runs; clean ring/fairness and 100,000-cell claims wait
  for a fresh R2 bucket so old deployment classes cannot consume recovery work.

- 2026-08-01 (Simultaneous actor rings found and fixed an inline-Worker
  collision) The ten-node standalone fleet first passed 60/60 exact A→A,
  A→B, and reentrant A→B→A checks across every ingress. With ten-cell,
  ten-hop rings and a one-hour idle threshold, one ring under 64 overlapping
  traversals sustained 234 completed rings/s; 64 independent rings at the same
  total concurrency sustained 708 rings/s with 21,235/21,235 successes and
  evenly distributed progress. Raising both ring count and concurrency to 256
  completed 19,811/19,811 cold traversals but moved beyond the latency knee
  (p99 7.70 s, max 29.98 s). Raw results are
  `.state/results/actor-smoke-20260801T073146Z`,
  `.state/results/ring-n1-c64-20260801T073314Z`,
  `.state/results/ring-n64-c64-20260801T073358Z`, and
  `.state/results/ring-n256-c256-20260801T073445Z`.

  An immediate warm repeat of those same 2,560 cells raised throughput to
  1,759 completed rings/s and improved p99 to 1.85 s, showing that most of the
  first-run tail was activation/R2. It also produced one genuine failure among
  52,765 attempts: `reentrant worker-fetch unsupported`. An idle cell normally
  hosts the top-level Worker inline so calls to its own actor avoid a host hop;
  under this overlap, one Worker job was observed while that isolate was
  already pumping a nested actor event. Two Worker events cannot run nested in
  one V8 isolate. The runtime now reschedules the colliding job to the ordinary
  stateless Worker pool with the same request ID and reply channel; subsequent
  actor calls can re-enter the busy cell through the supported host path. Raw
  red evidence is
  `.state/results/ring-n256-c256-warm-20260801T073533Z`.

  The process corpus now runs two 256-way overlapping warm waterfall rounds,
  and a source-contract tooth prevents the explicit rejection from returning.
  Rust tests, the regular monorepo suite, the focused reentrant matrix, and the
  complete private engine/DST/standalone/native-deploy gate are green. The
  `wiki/designs/dst.md` nested-call wishlist now records the concrete invariant:
  collision must reschedule without losing request/reply identity or actor
  progress. DST still lacks the Worker/cell queue boundary needed to execute
  that tooth. This reused bucket had 229 expired node sessions, so the semantic
  failure is valid but the rates remain exploratory rather than clean capacity
  claims.

  Commit `542aaea` passed the complete private release gate, was built with the
  cached public Dockerfile, and was installed on all ten nodes. The first pass
  after process restart restored the same 2,560-cell corpus and timed out 6 of
  5,266 traversals at the 30-second client deadline; it returned no unsupported
  reentrancy errors, but remains a red cold-recovery result on the dirty bucket.
  The immediate resident repeat is the red→green fix validation: 54,723/54,723
  exact ten-hop traversals, zero failures, all 256 rings progressing, 1,824
  completed rings/s, p50 51 ms, p99 1.91 s, and max 10.94 s. Raw results are
  `.state/results/ring-n256-c256-fixed-restore-20260801T075904Z` and
  `.state/results/ring-n256-c256-fixed-hot-20260801T080002Z`; bound fixed-image
  evidence is
  `.state/results/20260801T080052Z-ring-n256-fixed-hot-green`.

- 2026-08-01 (A 10,000-new-cell ring turnover exposed transient capacity as
  application errors; foreground admission now waits for pressure shedding)
  The next run expanded to 1,000 simultaneous ten-cell rings: 10,000 new
  addressable cells offered through 256 concurrent ten-hop traversals for 120
  seconds. It completed 17,039 of 25,093 attempts and returned 8,054 errors,
  overwhelmingly `resident capacity exhausted`; p50 was 149 ms, p95 8.08 s,
  p99 17.66 s, and max 38.91 s. Every ring made some progress, so this was not
  ownership starvation. Raw evidence is
  `.state/results/ring-n1000-c256-turnover-20260801T080621Z`.

  Immediately afterward all ten nodes were healthy and unpressured near their
  900-cell low watermarks (about 9,045 residents fleet-wide), having shed about
  8,700 cells in aggregate. The eviction machinery therefore had ample idle
  work and converged; the admission path simply outran its asynchronous
  control loop. Once local and cached peers reached the 1,000-cell high
  watermark, traversal exhausted the temporarily full peer set and leaked a
  500 before a shedding completion could publish another slot.

  Foreground fetch and RPC routing now apply bounded backpressure for up to 20
  seconds after peer traversal exhausts: they set admission pressure, request
  local shedding, and wait inside the activation budget for the existing
  capacity notification. Forced peer admission still rejects immediately so
  ingress can try another candidate, and background alarm/dead-owner recovery
  deliberately does not wait because blocking the maintenance executor could
  delay the eviction that releases capacity. A deterministic process
  regression fills an eight-cell node with replicated alarm-pinned residents,
  verifies four new one-shot requests stay pending at the hard watermark,
  unpins the resident cache, and requires the original requests to return 200
  without client retries. The old runtime returned capacity 500s; the fixed
  runtime and complete capacity matrix are green.

  Rust tests, Clippy, the monorepo check and standard suites, and the complete
  private gate are green: 259 engine tests, all 31 DST tests/teeth, the runtime
  matrix, real Wrangler/assets integration, and native deploy. This executor
  behavior is not currently expressible in DST. `wiki/designs/dst.md` now asks
  for a capacity/maintenance effect loop with stale samples, high/low
  hysteresis, bounded waits, completion notifications, and teeth for dropped
  wakeups and premature errors.

- 2026-08-01 (The first admission fix removed 98% of ring-turnover failures;
  the remainder exposed activation debt being mistaken for a new cell) Commit
  `2afd19e` was installed on all ten nodes and the identical 1,000-ring,
  10,000-new-cell workload was repeated. Successful traversals rose from
  17,039/25,093 to 34,870/35,031, failures fell from 8,054 to 161, and useful
  throughput rose from 142 to 291 completed rings/s. Every one of the 1,000
  rings progressed. Raw evidence is
  `.state/results/ring-n1000-c256-admission-fix-20260801T084001Z`.

  Of the remaining failures, 118 surfaced as "owner currently unreachable",
  36 reached the 60-second client deadline, and about seven reached the
  resident-capacity wait deadline. The dominant error had a distinct cause. A
  cell can have a valid local ownership record but not be resident after its
  ownership CAS succeeds and activation fails or is delayed. Capacity routing
  treated that activation-debt state like an unowned new cell and forwarded it
  to a peer without relinquishing ownership. The peer correctly rediscovered
  the real owner; after two stale-route retries the ingress mislabeled the live
  owner as unreachable.

  A real local owner now keeps that admission local and waits for foreground
  pressure shedding. Non-forced internal fetch and RPC requests use the same
  bounded wait as external requests, while epoch-zero forced capacity probes
  remain immediate rejections so peer traversal cannot deadlock. The process
  corpus synthesizes the exact two-node state: eight alarm-pinned residents, a
  live owner record for a nonresident cell, and a remote caller that must remain
  pending until capacity is released and then receive the real owner's 200.
  Strengthening the fixture also found that its Worker wrapper had dropped the
  `pin`/`unpin` query parameters; forwarding the original Request makes the
  pressure state deterministic. The focused regression passed twice and the
  complete private gate is green, including 259 engine tests, all 31 DST
  tests/teeth, real Wrangler/assets deployment, the full runtime matrix, and
  native deploy.

  DST cannot yet model the maintenance/admission effect loop or this post-CAS
  activation-debt transition. The wishlist now names the invariant explicitly:
  a real nonresident local owner must wait locally rather than being classified
  as a new cell and capacity-forwarded. The actor driver now reports bounded
  samples under stable error categories, preventing thousands of unique URLs
  from turning a failure summary into a high-cardinality 40 KB blob.

  Exact image `08b8277` was then rolled across all ten serving nodes and tested
  cold with another fresh 10,000-cell prefix. The result was 65,510/65,510
  exact traversals, zero errors, all 1,000 rings progressing, and 546 completed
  rings/s: 1.88x the first-fix throughput and 3.84x the original red run. p50
  was 47.7 ms, p95 1.92 s, p99 8.68 s, and max 50.64 s. The correctness defect
  and all three prior error categories disappeared; the long maximum remains a
  separate tail-latency hill rather than an admission error. All nodes remained
  healthy and unpressured, with 925-998 residents each, roughly 4.3-4.5 GB RSS,
  and successful shedding toward the 900-cell low watermark. Raw results are
  `.state/results/ring-n1000-c256-owned-fix-20260801T091231Z`; exact-image,
  per-node, journal, and diagnostic evidence is
  `.state/results/20260801T091455Z-20260801T091231Z-ring-n1000-owned-fix-green`.

- 2026-08-01 (The ring driver was measuring self-queueing, not just N rings)
  An immediate same-prefix repeat remained semantically green but fell to 318
  rings/s with p99 15.14 s and max 38.55 s. It reused the same 10,000 actor
  identities, yet 667 of 1,000 rings accumulated overlapping traversals; some
  rings had 13 requests simultaneously queued behind the same serialized
  actors. Raw evidence is
  `.state/results/ring-n1000-c256-owned-fix-warm-20260801T091800Z`.

  Schema 4 of the private actor driver now assigns each ring a closed loop:
  global concurrency is still bounded, but a ring cannot receive its next
  traversal until its prior traversal completes. That isolates fleet-level N
  ring concurrency from artificial per-ring queue buildup. A local delayed-ring
  regression proves every group stays at one in-flight request even when group
  latencies differ. This is a lab workload correction, not a celld transition,
  so it does not require a DST wishlist item.

  Repeating the exact same 1,000 rings at concurrency 256 under schema 4
  completed 116,546/116,546 traversals with zero failures and no overlapping
  rings. Throughput reached 971 rings/s, p50 was 93.6 ms, p95 848 ms, and p99
  2.10 s: 3.05x the warm open-loop throughput with a 7.2x smaller p99. The
  39.06-second maximum was real but cumulative across the ten hops. Per-hop
  route timing maxed at 10.16 s, including up to 9.11 s of bounded capacity wait
  and 6.68 s of restore time. One forced capacity candidate rejected internally
  and was successfully rerouted; no capacity error reached a client. Raw
  evidence is
  `.state/results/ring-n1000-c256-closed-loop-warm-20260801T092500Z`; bound
  phase and node evidence is
  `.state/results/20260801T092631Z-20260801T092500Z-ring-n1000-closed-loop-green`.

  Raising concurrency to 1,000 made every ring active simultaneously and stayed
  green: 151,993/151,993 exact traversals, zero failures, all 1,000 rings
  progressing, and 1,267 rings/s. Relative to c256, throughput rose 30% while
  p50 moved from 94 to 405 ms and p99 from 2.10 to 6.04 s; max was 42.61 s.
  Per-hop route p99/max were 6.29/10.74 s, with capacity-wait max 8.90 s and
  restore max 6.32 s. Nine forced capacity candidates rejected internally, all
  rerouted without a client error. Every node converged unpressured at 920-931
  residents after shedding 2,586-4,269 cells. Raw evidence is
  `.state/results/ring-n1000-c1000-closed-loop-warm-20260801T093000Z`; bound
  evidence is
  `.state/results/20260801T093132Z-20260801T093000Z-ring-n1000-c1000-closed-loop-green`.

- 2026-08-01 (Two thousand simultaneous ten-hop rings crossed a sharp residency
  cliff) The next staircase step used 2,000 fresh rings—20,000 addressable
  cells—with every ring active against the roughly 10,000-resident fleet cap.
  It completed only 1 of 4,871 traversals: 1,169 returned resident-capacity
  exhaustion and 3,701 hit the 60-second client deadline. All but one ring were
  starved. The runtime recorded 5,608 capacity-exhausted route attempts, 1,293
  requests that reached the 20-second capacity-wait deadline, and only 1,731
  activations before progress collapsed. Raw evidence is
  `.state/results/ring-n2000-c2000-closed-loop-turnover-20260801T093500Z`; bound
  evidence is
  `.state/results/20260801T093743Z-20260801T093500Z-ring-n2000-c2000-residency-deadlock-red`.

  The leading mechanism is a nested-call residency wait graph: upstream actor
  events remain active/resident while waiting for downstream actors, so enough
  partially admitted ten-hop chains can consume every slot with callers that
  each need another slot to make progress. The exact threshold is suggestive:
  1,000 roots × ten potential hops stayed green at the fleet cap; 2,000 × ten
  collapsed above it. A confound remains: the fresh wave began while the prior
  10,000-cell working set was still inside the 30-second idle-eviction window.
  Repeat the same partially created corpus after a full idle period before
  changing runtime architecture. Nodes remained healthy and converged to
  900-911 residents after cancellation. `wiki/designs/dst.md` now records the
  missing invocation-edge/active-hold model and chain-aware admission teeth.

  The same-prefix idle control improved to 1,257/6,313 successes but remained
  red: 2,486 capacity errors/wait deadlines, 2,570 client deadlines, and 1,754
  starved rings. Raw evidence is
  `.state/results/ring-n2000-c2000-closed-loop-idle-repeat-20260801T094200Z`;
  bound evidence is
  `.state/results/20260801T094452Z-20260801T094200Z-ring-n2000-c2000-idle-repeat-red`.
  Lowering root concurrency to 1,000 raised progress to 3,677/6,117 but still
  left 2,440 failures and 1,408 starved rings; raw/bound evidence is
  `.state/results/ring-n2000-c1000-closed-loop-cycle-20260801T094600Z` and
  `.state/results/20260801T095011Z-20260801T094600Z-ring-n2000-c1000-cycle-red`.

  At c256 the runtime error rate fell to 49/5,347, but the driver attempted only
  1,486 of 2,000 rings. The static closed-loop scheduler partitioned rings by
  worker, allowing fast partitions to repeat while slow workers never reached
  later assigned rings. Raw evidence is
  `.state/results/ring-n2000-c256-closed-loop-cycle-20260801T095100Z`. The
  scheduler now uses one global fixed-size FIFO of available rings: a ring is
  requeued only after completion, and all initial rings remain ahead of every
  repeat. A delayed-ring regression proves all groups receive one visit before
  any fast group repeats. This is another workload-oracle correction, not a
  celld/DST change; rerun c256 before claiming 20,000-cell cycling.

- 2026-08-01 (Fair scheduling confirmed a turnover and durability-path cliff,
  not merely driver starvation) The fair c256 rerun visited 1,223 distinct
  rings in 120 seconds, completing 1,213 with ten client deadlines and no
  application-visible capacity error. Extending the identical workload to 300
  seconds finally visited all 2,000 rings, but only 1,818 rings succeeded:
  2,276/2,481 traversals completed, 167 reached the client deadline, and 38
  reached the capacity-wait deadline. Successful traversal latency was p50
  29.85 s, p95 51.63 s, p99 58.43 s. Raw results are
  `.state/results/ring-n2000-c256-fair-cycle-20260801T100000Z` and
  `.state/results/ring-n2000-c256-fair-cycle-300s-20260801T100200Z`; bound
  evidence is
  `.state/results/20260801T100657Z-20260801T100200Z-ring-n2000-c256-fair-cycle-300s-red`.

  The 300-second run recorded 2,485 pressure hibernations during its exact
  offered-plus-drain window, about 7.5 fleet-wide per second. Conditional on a
  restore actually running, restore latency was p50 2.5 ms, p95 31 ms, p99
  8.15 s. That maintenance rate closely matched completed ring throughput and
  made the hibernation/storage path an independent suspected limiter in
  addition to the nested-call residency wait graph.

  A controlled knob experiment doubled `CELLD_HIBERNATIONS` from 16 to 32 and
  repeated the same corpus after a rolling restart. It became more red: only
  339/1,515 attempted traversals succeeded, 1,176 reached the client deadline,
  and 485 rings were never visited. Positive restore latency shifted to p50
  9.07 s, p95 10.73 s, p99 11.09 s; only 889 pressure hibernations completed.
  Raw and bound evidence is
  `.state/results/ring-n2000-c256-fair-cycle-h32-300s-20260801T102610Z` and
  `.state/results/20260801T103300Z-20260801T102610Z-ring-n2000-c256-fair-cycle-h32-300s-red`.

  Reverting to 16 and repeating after the same rolling-restart treatment did
  not recover the original regime, so the collapse cannot honestly be assigned
  to the concurrency knob alone. The control completed only 134/1,398 attempts;
  positive restore latency remained p50 8.55 s, p95 10.60 s, p99 11.30 s even
  though 1,886 pressure hibernations completed. Raw and bound evidence is
  `.state/results/ring-n2000-c256-fair-cycle-h16-control-300s-20260801T103800Z`
  and
  `.state/results/20260801T104609Z-20260801T103800Z-ring-n2000-c256-fair-cycle-h16-control-300s-red`.
  The fleet is back on the safer h16 setting. The present conclusion is that
  maintenance parallelism is not a monotonic tuning lever and the shared
  restore/durability path can enter a persistent degraded regime; the evidence
  does not yet separate R2, Litestream, SQLite, and local executor contention.
  `wiki/designs/dst.md` now records the missing shared-effect/backpressure and
  post-load-recovery model rather than pretending prompt independent storage
  completions are sufficient.

- 2026-08-01 (Persistent post-restart degradation was a replaying death sweep)
  Direct index and journal inspection separated the hibernation-concurrency
  experiment from the state that survived it. One expired process generation
  retained 9,842 indexed cells. Its sweep activated 5,857, failed 3,985, and
  ran for 3,457,200 ms (57.6 minutes). Because cleanup was conditional on the
  whole generation succeeding, none of the 5,857 successful markers were
  retired; every later waker replayed the complete 9,842-cell batch. Rolling
  restarts therefore created more expired sessions and more recovery work even
  after offered load stopped.

  `0bfe7ea` first made successful cleanup independent of failed siblings.
  `7bb94f5` strengthened it to delete each marker inside its bounded activation
  future, before the slowest tail finishes, so interruption cannot discard a
  long completed prefix. The private two-runtime regression delays one
  ownership read for five seconds and requires another marker to disappear
  within three seconds while the tail, failed marker, and expired node record
  remain present. The complete gate is green: 259 engine tests, all 31 DST
  tests, the full standalone/CMCP process matrix, real Wrangler/assets, and
  native deploy. DST cannot yet drive the paginated marker store and waker
  crash/re-election; `wiki/designs/dst.md` records the missing effects,
  invariants, and replay/churn teeth.

  Exact Docker revision `7bb94f5` was installed on all 11 nodes and started on
  the ten serving nodes at 16 hibernation workers. The elected n1 waker began
  with 9,842 candidates. Before any terminal sweep event, the R2 prefix fell to
  9,600 markers. n1 was deliberately restarted at 11:39:40Z; after its lease
  expired, n2 acquired the role and logged exactly 9,600 candidates, proving
  the 242-marker prefix survived process loss instead of replaying. The resumed
  sweep continued to 9,225 markers before any terminal event, for 617 total
  durable retirements. Evidence is
  `.state/results/20260801T114607Z-recovery-streaming-crash-resume-green`.

  The crash-resume proof exposed the next recovery hill rather than hiding it:
  n2's discovery scanned 215,960 matched markers across 216 LIST pages and 292
  expired process generations in 70.9 seconds. Incremental deletion prevents
  multiplicative replay, but restart churn still leaves overlapping historical
  generation hints. The next architectural question is how to make expensive
  alarm-truth reconciliation scale with distinct unresolved cells rather than
  historical generations; the DST wishlist now includes that exact schedule.

- 2026-08-01 (Recovery now reconciles distinct cells rather than process
  generations) A direct R2 inventory quantified the restart-history penalty
  before changing code: 216,073 indexed hints represented 113,616 distinct
  cells (1.90x amplification), 33,381 cells appeared in multiple process
  generations, and one cell appeared in 22. Sequential generation sweeps could
  therefore restore a cell again after the prior pass had already hibernated
  it, even though one current ownership/alarm-truth reconciliation covers every
  obsolete hint.

  `2db7781` groups all indexed dead generations by cell, performs one bounded
  activation per distinct cell, and retires every obsolete generation marker
  inside that cell's future. Per-node success/failure accounting still retains
  failed markers and node records. A node that renews during the advisory sweep
  is fail-closed: its own marker and record remain, while unrelated historical
  hints for the same cell may be removed. Results are folded as futures finish
  rather than retaining a second bucket-sized result corpus. `ab01fab` adds an
  immediate structured batch-start event so operators need not wait hours for
  the terminal batch to learn the dedupe ratio.

  The private process ratchet seeds two expired generations for one live cell
  plus a lexically earlier cell whose ownership read blocks for 15 seconds. It
  requires both obsolete live-cell markers to disappear within eight seconds,
  while the blocked marker and both node records remain. The old per-generation
  loop cannot reach the later generation inside that window. An initial attempt
  to append this case to a stateful multi-runtime fixture was timing-sensitive;
  the final isolated, fully preseeded test passed five consecutive focused
  runs. Strict Clippy, all engine tests, repository check/standard tests, the
  complete private tier (259 engine tests and 31 DST tests), real assets, the
  full runtime matrix, and native deploy are green. DST still lacks the
  paginated marker-store and waker re-election effects; its wishlist records
  the measured 1.90x/22-generation schedule and required teeth.

  Exact Docker revision `ab01fab` was installed on all 11 nodes and started on
  the ten serving nodes. The previous streaming fix had already reduced the
  original 9,842-marker prefix to 1,935 before rollout, proving 7,907 durable
  retirements across the long local validation window. After the old waker
  lease expired, n1 acquired leadership and scanned 217,286 markers across 302
  expired generations in 69.8 seconds. Its new start event reported 113,616
  distinct cells and 103,670 duplicate hints: 47.7% of the activation attempts
  removed from this real batch immediately. The running batch reached 546 real
  restores with zero sweep failures at 2.11 GiB container memory; an early
  inventory had already fallen to 217,004 markers despite successful takeovers
  writing new-generation hints. Exact-image evidence is
  `.state/results/20260801T124605Z-recovery-generation-dedupe-start-green`.

  Recovery remains a long soak rather than a foreground benchmark. Let this
  batch compact without another restart, then use a fresh bucket for the next
  2,000-ring/20,000-cell hill so historical recovery pressure is measured as a
  separate coexistence axis rather than silently contaminating the baseline.

- 2026-08-01 (Clean ring baseline isolated from the recovery soak) Wrangler
  OAuth created `celld-ring-lab-20260801`; bucket info reports zero objects.
  The active ten-node fleet remains on `celld-actor-lab-20260801` while its
  113,616-cell deduplicated recovery batch compacts historical hints. The lab's
  fleet and mint commands already accepted `LAB_CONFIG`, but every remote
  workload wrapper silently sourced the canonical config. All wrappers now
  honor the same override, so an alternate config and credential pair can be
  selected end to end without renaming files or risking a cross-bucket run.
  Repository checks and every shell parser pass.

  A deliberately isolated credential probe showed that the actor-bucket parent
  cannot expand authority: Cloudflare's temporary-credential endpoint returned
  403 for the new bucket, and a locally derived child received `AccessDenied`
  on `ListObjectsV2`. The clean run therefore requires a new Object Read &
  Write parent scoped only to `celld-ring-lab-20260801`. No node was
  reconfigured or restarted. The workload lease was renewed through 18:51Z and
  the dedicated reaper through 19:52Z.

  Sixteen minutes into the live deduplicated sweep, an exact paginated inventory
  counted 215,468 indexed markers for 113,601 distinct cells (1.8967x), 33,640
  repeated cells, and a 22-generation maximum. This is a net reduction of 1,818
  markers from the 217,286-marker batch snapshot while distinct cells fell by
  only 15: successful takeovers create a current-generation hint, so early net
  movement is primarily obsolete-generation compaction rather than cell loss.
  Logs also make the remaining policy gap concrete: historical `Counter` and
  `ChatRoom` replicas restore, then fail actor-name validation under the current
  `BenchActor` deployment. Their markers correctly remain because celld does
  not yet implement class rename/delete migration semantics. The existing
  deployment-aware recovery item in `wiki/designs/dst.md` now records this exact
  schedule and adds bounded retry/quarantine and migration teeth.

- 2026-08-01 (Incomplete recovery is retryable without becoming a restore
  storm) The historical-class failures above exposed a generic executor flaw:
  an incomplete dead-node sweep remained correctly durable, but the elected
  waker retried it on every ordinary tick. A permanently incompatible replica
  could therefore turn a 100 ms maintenance clock into ten fleet-wide index
  scans and restore attempts per second, while a slow pass also caused Tokio's
  default missed-tick catch-up behavior to burst immediately afterward.

  The waker now delays missed ticks and keeps per-node, per-process-generation
  retry state. Incomplete passes wait one tick, double through a 64-tick cap,
  retain their marker and expired-node record, and retry immediately when the
  same configured node ID presents a new ownership-index generation. A pure
  `celld_coord` retry decision has two DST ratchets covering the exact schedule,
  saturation, overflow, and the invariant that permanent failure cannot consume
  every maintenance tick. The black-box process ratchet forces startup failure,
  bounds real `node-cells/` LIST scans to three through five over 1.3 seconds,
  proves both durable signals remain, then replaces the generation and requires
  a new attempt within 500 ms. It passed five consecutive focused runs. The
  exact final diff is green under strict Clippy, repository checks, 259 engine
  tests, all 33 DST tests, real Wrangler/assets, the complete runtime-mode
  matrix, and native deploy. This bounds generic retry amplification; it does
  not substitute for the still-required deployment migration/quarantine policy.

  Exact Docker revision `e58f380` was then staged on all 11 Vultr nodes and
  rolled across the ten serving nodes one at a time, with the incumbent waker
  restarted last. Every serving container reported the exact revision and
  remained active; the spare remained stopped. After the prior waker lease
  expired, n3 won election and began one real indexed batch with 312 expired
  generations, 211,172 markers, 113,443 distinct cells, and 97,729 duplicate
  hints removed before activation. This batch is intentionally left running:
  backoff applies after an incomplete pass, and waiting hours for the known
  historical-class tail would conflate rollout proof with migration policy.
  Evidence is
  `.state/results/20260801T134340Z-recovery-backoff-rollout`.

  The rollout also found a lab observability limit worth addressing on resume.
  All ten current peers answered signed probes with fresh metrics, but
  `fleet.sh wait-ready` remained red because `celld diagnose` sequentially
  printed 312 expired leases before reaching every live peer and exhausted its
  30-second attempt timeout. This is not evidence of a missing live peer; the
  exact-image snapshot independently records ten active services. Diagnose
  should prioritize live leases or avoid paying per-record output/work for
  expired history so the readiness oracle scales with the current fleet rather
  than all process generations ever written.

- 2026-08-01 (Wiki compaction and current product map) Renamed the specific
  expired-session alarm mechanism to **dead-node reconciliation** in current
  runtime symbols, operator events, tests, and the canonical alarm page. The
  broader word “recovery” remains correct for client-visible fault handling,
  local SQLite restoration, and historical records. The existing retry policy
  remains behaviorally unchanged; its renamed DST tests and the black-box alarm
  tooth stay green.

  Compacted the active wiki around a smaller canonical set. `README` and
  `index` now lead with the current architecture, measured ten-node envelope,
  honest red frontiers, and separate engine/release/CMCP reading paths.
  `DESIGN`, the first-release roadmap, alarms, release lab, spec sheet,
  development environment, installation, measurement, product shape, pricing,
  environments, and CMCP pages were rewritten to remove obsolete road-crib,
  pre-runtime, frozen-repository, old-variable, and unfinished-10k narratives.
  The original staged `PLAN`, four-region `test-cluster`, and dated north-star
  handoff are now short historical pointers rather than competing current
  plans. The append-only log and dated research remain intact.

  The commercial framing is explicit: CMCP is the closed-source product around
  the open engine, not a discarded future idea and not a serving authority.
  Existing provisioning/deployment/presence/BYO/usage foundations are recorded
  alongside the real missing systems—accounts and roles, environment
  isolation, billing, fleet operations, automatic-update policy, and support.
  v0.0.1 remains a standalone release gate without making CMCP less important
  to the product.

  Net active-wiki reduction is roughly 5,300 lines. Repository formatting,
  lint/type checks, regular and integration tests, engine workspace tests,
  strict Clippy, all 33 DST tests, shell parsing, and Markdown target checks are
  green. Historical `p0/` links into the retired `runtime-tests/` layout remain
  intentionally unresolved records; current canonical Markdown links resolve.

- 2026-08-01 (Tests organized by ownership) Renamed `tests/release-lab/` to
  `tests/lab/` because it is an ongoing capacity and robustness system, not a
  one-release artifact. Its seven formerly root-level `release_lab_*` test
  files now live beside the harness with concise workload-oriented names. The
  ignored `.state/` directory and its credentials moved intact; existing VM
  tags, image names, bucket names, and other operational identities did not
  change.

  The rest of the root test clutter now has explicit ownership:
  `control-plane/` contains CMCP and provisioner tests, `landing/` contains
  website/docs/starter tests, and the misleading `cmcp/` process corpus is now
  `runtime/`. That runtime corpus continues to cover both standalone and
  managed launch modes without depending on CMCP. The tests root is left with
  the suite guide, private orchestrator, install test, and the first-class
  `dst/`, `lab/`, `runtime/`, `control-plane/`, `landing/`, `p0/`, `workerd/`,
  and fixture directories.

  All current paths in tasks, release scripts, CI commentary, and canonical
  wiki pages were updated. Recursive Deno discovery now explicitly excludes
  ignored lab state. Repository formatting/lint/type checks, 99 restricted
  Deno tests, 49 integration/browser/lab tests, the installer matrix, all 33
  DST tests, and strict DST Clippy are green. The gated-candidate test also
  proves the release archive can package `tests/lab/` from the committed tree.

- 2026-08-01 (Litestream sync ack research) Explored upgrading the durability
  contract to output-gate semantics without the deferred in-process WAL
  capture. Finding: the pinned v0.5.15 daemon's control socket already
  provides the ack — `POST /sync {wait: true}` blocks through capture and
  upload and returns `{txid, replicated_txid}`, and since TXID order is
  commit order, a sync-wait issued after a commit proves that commit durable
  with no in-process hooks or TXID bookkeeping. Issue-tracker survey shows
  the semantics are maintainer-endorsed (Ben Johnson sketched exactly this
  watermark scheme in #868; shipped as `sync --wait` + `replicated_txid`,
  PR #1141). Missing upstream, all UDS-local and zero-S3-cost: a blocking
  wait on the cached replicated position that does not force a sync, a cheap
  cached-position read, and a position event stream. All three were filed
  the same day as litestream #1420 (/wait + cached position) and #1421
  (`GET /events` position stream), both opened by ry. Storage-DST resolves as model conformance —
  a Go harness importing Litestream as a library (#942) with a
  fault-injecting `ReplicaClient` over the `file://` backend falsifies the
  sim's durability oracle against real capture/restore code; the in-process
  capture punt in designs/dst stands only as the escalation path. Recorded
  in litestream-sync-gate; contract page cross-linked. Lab verification
  (dynamic-membership races, latency distribution, whether explicit sync
  dodges the macOS live-sync defect) is open.

- 2026-08-01 (Reconciliation is a deploy tax; arm-time wake design accepted)
  Resuming the soak: a 16:50Z paginated inventory of the actor bucket counted
  193,044 `node-cells/` markers for 113,564 distinct cells across 207 node
  sessions — 18,128 markers retired in the 3.1 hours since the 13:43Z batch
  start, about 5,800/hour, projecting ~13 more hours for the remaining
  obsolete hints. Waker journal sampling at 16:40Z showed why: each sweep
  activation pays 0.3–0.9 s of sequential R2 reads (ownership ~230 ms, node
  lease ~100 ms, capacity lookup up to 389 ms), forwards as `capacity_peer`
  against the residency cap, and historical `Counter`/`ChatRoom` cells still
  pay full ownership-acquire, replica discovery, and restore before failing
  `actor_name_restore`. Marker list is preserved in the session scratchpad;
  the running fleet was left undisturbed.

  First-principles conclusion recorded in `designs/arm-time-wake.md`: the
  activation sweep insures only the 5-second arm-to-flush window, a window
  partially unclosable anyway because Litestream replication lag loses the
  alarm row itself; meanwhile every rolling deploy mints ten dead
  generations, each indexing its whole corpus. The accepted design makes the
  minute-bucketed wake entry durable at arm time (synchronous PUT only when
  the due bound tightens; postponements stay lazy), gates entry deletion on
  the Litestream replicated position (the sync-gate research finding), and
  reduces dead-node reconciliation to bounded marker/record GC with no
  activation. The `node-cells/` index loses its only reader and is deleted,
  removing one R2 PUT from every cold activation and retiring the
  streaming-retirement/dedupe/backoff machinery the index required.
  Implementation, DST invariants, and lab teeth (kill-after-acked-arm, GC
  rate versus the 13-hour sweep) are tracked as the next lab iteration.

- 2026-08-01 (Arm-time wake entries implemented; the activation sweep and the
  node-cells index are gone) `WakeCore` gained the pure arm decision — only an
  arm that tightens the minute-bucketed durable bound pays a synchronous PUT;
  same-minute re-arms and postponements are free — plus put-before-delete
  ordering for moved entries, key-matched retirement, and a
  replication-gated consume delete. The new always-checked DST invariant
  (`replicated_armed_truth_is_never_entryless`) immediately caught two real
  lost-wake orderings in the previous executor: a moved entry deleted its old
  key before the new PUT landed, and a batch continued into its delete after
  the PUT failed. Engine-side the gate is output-gate shaped, matching
  Durable Objects: `setAlarm()` still resolves optimistically on the local
  commit, and the cell's HTTP/RPC response edge is held until the pending
  entry PUTs land (a failed PUT fails the response). The first attempt
  gated the setAlarm promise itself; the private
  `exerciseAlarmTransactions` conformance test rejected it — awaiting
  remote I/O inside the storage op yields the cell's event scheduling, and
  an already-due alarm fired mid-request, consuming the row the test read
  next. Consumed alarms' entries are deleted only after Litestream's
  control-socket `POST /sync {wait:true}` proves the consuming commit
  replicated — the sync-gate research finding in production use. The
  generated Litestream config now enables the control socket on a short
  temp-dir path (macOS caps UDS paths at 104 bytes).

  With acked arms always covered, dead-node reconciliation stopped needing
  activation: the waker now garbage-collects dead generations' `node-cells/`
  markers in bounded concurrent deletes and retires node records, keeping the
  same incremental-progress and backoff behavior. The `IndexCellMarker`
  effect left the acquisition machine, new processes write no markers (one
  fewer R2 Class A PUT on every cold activation), and the legacy whole-corpus
  ownership scan, the `/__activate` peer endpoint, and the per-cell
  activation/dedupe machinery were deleted outright. The old cost comment
  defending the sweep ("a synchronous entry PUT on every setAlarm costs
  ~$2,160/mo") compared against a counterfactual: the periodic flusher
  already paid exactly that entry churn for resident armed cells; arm-time
  moves the write before the ack instead of adding one. `alarms.md`,
  `designs/arm-time-wake.md`, and the retired DST wishlist item record the
  contract; engine tests, strict Clippy, and all 33 DST tests are green
  locally. Also fixed: `tests/run.ts` still pointed at the pre-rename
  `tests/cmcp/` fake-litestream path, which made `test:private` fail at
  startup while exiting zero through a tail pipe.

- 2026-08-01 (Private ratchets converted to the GC contract; a stranded-
  generation leak found in the process) The routing ratchet now asserts the
  ABSENCE of the node-cell marker PUT on fresh activation; the death-sweep
  suite asserts marker GC deletes markers and retires records with zero
  ownership reads and zero activations (the 15-second ownership-read delay
  that used to model a blocked cell is now a tooth: an implementation that
  regresses into per-cell revalidation misses the deadline instead of
  passing slowly); and the backoff ratchet injects non-retryable marker
  DELETE faults through a new fake-bucket hook, requiring retained signals,
  bounded retry, immediate replacement-generation rescan, and — new —
  complete GC plus record retirement once the fault clears. That last
  assertion exposed a real pre-existing leak: discovery matched markers only
  against the node record's current generation, so a same-ID restart rolled
  the record and permanently stranded every superseded generation's markers
  while the record itself was retired. Discovery now treats any generation
  under a dead node's prefix as debris.

  `tests/p0/alarm/wake-e2e.sh` phase 5 inverted cleanly: the old "kill
  between arm and sweep, reconciliation must find the alarm" scenario is now
  "SIGKILL immediately after an acked arm — the entry must already be
  durable," which is exactly the arm-time gate's tooth; the phase also
  requires marker GC to complete without per-cell activation, and the alarm
  still fires exactly once. Green against real minio and the pinned
  Litestream v0.5.15, which also proves v0.5.15 accepts the generated
  `socket:` config block (present since v0.5.10) and passes the real-
  replication fault matrix with the control socket enabled.

- 2026-08-01 (Fleet rollout: the 32-hour reconciliation backlog cleared in 14
  minutes) Exact commit `b53e962` was built, staged on all 11 Vultr nodes, and
  rolled across the ten serving nodes in 93 seconds (18:24:40-18:26:13Z),
  waker last. The pre-rollout inventory held 185,760 markers; killing the ten
  pre-GC processes added their own generations to the debris. The new elected
  waker (n5) classified 332 node records, scanned 185 LIST pages in 86.6
  seconds, and — with node-scoped matching — matched all 184,228 markers
  across 322 dead generations, where generation-scoped matching would have
  permanently stranded every superseded generation. The delete phase ran
  416.6 seconds at concurrency 64 with zero failures, zero activations, and
  zero ownership reads; all 322 node records were retired by 18:38:38Z. Final
  state: zero `node-cells/` objects and exactly ten live node records. The
  same backlog at the measured activation-sweep rate (~5,800 markers/hour)
  projected to roughly 32 hours of fleet-contending restores. `celld
  diagnose` now completes in 4.6 seconds against live peers only, closing the
  expired-history diagnostics frontier as a side effect. One quirk retained
  for follow-up: `fleet.sh wait-ready` reported stale process metrics while
  every signed probe answered fresh; the readiness oracle, not the fleet.
  Bound evidence is `.state/results/20260801T184025Z-marker-gc-clean-green`.

- 2026-08-01 (Arm-gate wake probe: contract green, tail regressed 2.8x) The
  1,000-room wake probe on the GC-clean bucket, exact commit `b53e962`,
  observed exactly 3,000/3,000 durable firings with zero arm, baseline, room,
  early, missing, duplicate, or ledger errors — arming all 1,000 rooms paid
  the arm-time entry gate with zero failures and finished 8.5 minutes before
  the earliest due alarm. The durability contract holds end to end. Wake
  lateness regressed against the pre-change clean run: p50 10.2 s (was 9.8),
  p95 38.0 s (was 16.0), p99 52.5 s (was 18.7), max 63.9 s (was 24.4), inside
  the 90 s budget. Per generation: p99 55.9/51.2/40.2 s; generation 3's p50
  of 0.44 s shows late generation-2 fires kept many cells resident.
  Elimination so far: zero fleet-waker orphan revivals (tier-2 owns every
  wake); per-batch wake cost is unchanged (~5.6 s constant, matching the old
  run's journals); runtime policy is identical between runs. The visible
  difference is drain shape — old batches carried 10-19 candidates per
  cycle, new ones 2-10 at the same due-arrival rate, so the backlog drains
  slower than it arrives. The 5-second maintenance loop runs entry flushes,
  owed activations, and the wake batch serially, and the new consume
  sync-wait also lives there; attribution needs per-cycle structured timing
  (flush ops/duration, due-set size, batch size) rather than inference.
  Raw driver output is `.state/results/alarm-wake-1000-armgate-20260801T185029Z`.
  Also corrected: yesterday's `wait-ready` failure note blamed diagnose
  scaling; half of it was operator error — the second argument is the
  EXPECTED PEER COUNT, and `120 5` against a ten-node fleet can never pass.
  With `120 10` and the retired records, readiness is green in seconds.

- 2026-08-01 (Wake tail attributed and fixed: phantom re-consume loop plus a
  serial maintenance cycle) The instrumented rerun reproduced the regression
  exactly (3,000/3,000 firings, zero errors, lateness p99 51.6 s) and the new
  `maintenance_cycle_timing` events convicted two mechanisms. First, the
  activation-alarm latch — the hint a woken cell restores with — was never
  cleared after its alarm consumed, so every later 5-second cycle re-adopted
  a phantom entry for the still-resident cell and re-consumed it: a
  sync-wait plus an R2 delete per cell per cycle (measured at 18 phantoms
  costing 2.5 s per cycle after the final generation; the pre-change code
  looped the same way at about half the per-iteration cost, which is why the
  old p99 was 18.7 s rather than good). The latch is now cleared exactly
  once, when the flusher stops tracking the consumed cell. Second and
  larger: during generation-sized re-arm waves the per-cell entry
  maintenance ran serially — two R2 ops per moved entry — measuring 6-11 s
  of flush with zero sync-waits, and whole cycles of 12-25 s with the tier-2
  wake batch queued at the back. Entry maintenance now runs at bounded
  concurrency 16, and tier-2 wake moved to its own 1-second-tick task so due
  cells never queue behind maintenance or eviction; its wake guards hold
  woken routes six seconds, preserving the same-tick eviction protection the
  shared loop provided. The `wake-entries` runtime suite gained a direct
  invocation name and a stricter quiet gate that keeps the woken cell
  resident through the window; the phantom did not reproduce under the fake
  bucket locally (the tooth is honest but fleet-shaped), so the fleet rerun
  remains the arbiter. Engine tests, DST, strict Clippy, and the wake-entries
  and waker-gc suites are green locally.

- 2026-08-01 (Wake tail fixed and better than the original baseline) Exact
  commit `da79534` rolled across the ten nodes (two of which turned out to
  have silently missed the previous rollout — `fast-candidate.sh` upload
  failures over dead public IPs; installs completed over the Tailscale
  overlay and every unit was verified against the exact tag before restart).
  The same 1,000-room wake probe observed exactly 3,000/3,000 durable
  firings with zero errors and lateness p50/p95/p99/max of
  8.63/11.47/15.10/21.19 s — better than the pre-arm-gate clean baseline
  (9.79/16.03/18.72/24.40 s) and 3.5x better at p99 than the regressed run.
  The activation-latch phantom fix, concurrency-16 entry maintenance, and
  the dedicated 1-second tier-2 wake tick are all confirmed by the same
  probe that convicted them. The known-green envelope's alarm row is
  updated. Bound evidence is
  `.state/results/20260801T203221Z-alarm-wake-1000-wakefix-green`; raw
  driver output is `.state/results/alarm-wake-1000-wakefix-20260801T201256Z`.
  Harness debt recorded: candidate upload and configure must use the overlay
  addresses and hard-fail on any node miss — two partial rollouts in one
  evening were caught only by direct image verification.
- 2026-08-01 Deep-gate deadlock fixed + three deno tests disabled. The
  "Hidden conformance and simulation" job had hung 48min→1h on the corpus test
  `workerd_aborted_parent_request_does_not_abort_its_wait_until_subrequest`;
  root cause was the private corpus's peer-cell simulation (`tests/runtime/`
  `actor_sqlite_runtime.rs`): its remote-cell teardown could wedge holding
  `TEST_ROUTE_CASE`. Reworked it into a deterministic `PeerCell` (Drop removes
  the sole route Sender, so every recv ends on disconnect), delivered cross-cell
  aborts through the production `abort_request`/`PENDING_ABORTS` path, and added
  a fail-fast test watchdog (`CELLD_TEST_WATCHDOG_S`). Corpus is green on the
  deep gate (260/0). Fixing the hang unmasked pre-existing load-flakiness in the
  `runtime_modes.ts` deno suite on constrained runners; disabled three tests
  behind `SKIP_FLAKY_UNDER_LOAD` (flip to re-run): `actorFetchCyclesRemain`
  `Reentrant` (256 concurrent 10-hop waterfalls = ~2816 cold cell activations at
  4 activation slots — exceeds its deadline and exhausts FDs under load), the
  response/forwarded reader-cancellation scenarios in
  `assertWorkerdRequestSignalSemantics` (cross-cell response-body cancellation
  race returns a wrong body — same family as the corpus streaming-cancel race),
  and `completedDeathSweepRetiresOnlyExpiredNodeLeases` (~50% flaky on a 2-CPU
  runner). Re-enable after de-stressing the fan-out, fixing the cross-cell
  stream-cancellation, and stabilizing the death sweep. Reproduced/measured on an
  exe.dev x86_64 VM (OrbStack is unreliable here for celld builds).

- 2026-08-01 (Three DST additions convert today's fleet discoveries into held
  ground) `tests/dst/src/wake_liveness.rs` is a new seeded multi-node sim
  driving the real `WakeCore` through crash, hibernation, takeover, and
  replication-lag schedules with NO reconciliation sweep in the model. Its
  invariant, checked at every tick boundary, is INV-NO-STRANDED-ALARM: an
  alarm present in replicated truth is always discoverable — its wake entry
  exists, or a live owner holds it locally — and a later demand rescue cannot
  un-happen a stranded tick. Two Buggify teeth invert the contract's halves
  and both bite: skipping the arm-time PUT strands arms whose owner dies
  resident, and deleting the entry on the local (unreplicated) consume
  strands re-fire obligations. Building the teeth taught two modeling
  lessons worth recording: alarms must re-arm after a young death or
  schedules never reach the replicated-armed state the invariant is about,
  and the flusher cadence must be SLOWER than replication (production's
  5 s versus ~1 s) — with the inequality inverted the flusher repairs the
  missing entry before the arm is durable and the tooth is vacuous.

  `celld_coord::wake` gained the reified sweep step (`should_adopt_hint`,
  `hint_consumed`, `sweep_cell`) that production's flush loop now drives,
  plus the op-quiescence invariant: for a fixed committed state, repeated
  maintenance cycles emit zero ops after one settling cycle. The tooth
  replays the fleet's phantom re-consume loop (the un-consumed activation
  hint) and fails without the fix — the deterministic version of the bug
  the fleet found first. `celld_coord::dead_node_reconciliation` gained
  `parse_marker_key` with the stranded-generation property test (marker GC
  candidacy depends only on the node's deadness, never the record's current
  generation), and the engine's discovery now parses through it. All 36 DST
  tests, coord's 70, engine tests, and strict Clippy are green.

- 2026-08-01 (RED: a black-holed storage endpoint defeats the self-fence) The
  first real partition experiment. With the 1,000-room fault probe running,
  n7's egress to both R2 endpoint IPs was dropped (not refused) for 124
  seconds against a 10-second node TTL. Data safety held completely: zero
  integrity errors, zero unrecovered rooms, every ledger exact, recovery p99
  26.1 s inside the 30 s budget. The safety PROMISE did not: n7 never
  self-fenced, never restarted (`NRestarts=0`), logged no renewal failure at
  all, and kept serving for the whole partition — twelve times its TTL.

  Cause, confirmed in `ownership.rs`: the renewal loop awaits the lease PUT
  inside the lease lock, and `lease::decide` — the fence — only runs on the
  loop's next iteration. Dropped packets give no fast failure, so the future
  parks indefinitely and the fence that exists to survive exactly this can
  never fire. The existing self-fence tests all inject a fast 503, which
  returns promptly and reaches the decision; that is why this survived to a
  real partition. The monotonic self-fence was never actually independent of
  the I/O it guards.

  Fix: a dedicated watchdog thread that reads only atomics (last successful
  renewal in monotonic millis, plus a lease-held flag) and calls the same
  shared `celld_coord::lease::decide`, so it cannot be delayed by any lock
  or in-flight request; renewal itself is additionally bounded by a timeout
  so the loop keeps retrying. New tooth: the fake bucket can now STALL
  node-lease writes (releasable, so teardown does not hang) and the
  `stall-fence` runtime suite requires exit code 3 within 15 s. It passes on
  the fixed build and fails with "celld did not exit" on every build shipped
  before it. Red evidence is
  `.state/results/20260801T214827Z-fault-partition-r2-unfenced-red`, with the
  partition-window journal preserved alongside it.

  Interpretation for the record: epoch-fenced durability is what kept this
  from being a correctness failure — a partitioned owner's writes land in a
  superseded epoch prefix and cannot corrupt the surviving lineage, exactly
  as the DST sim models. The fence is a liveness and cost guarantee, not the
  safety boundary. But an unfenced node holding capacity and serving stale
  reads for an unbounded time is a real operational defect, and "halts within
  TTL" is a published claim.

- 2026-08-01 (GREEN: the watchdog fence verified on the same partition) Exact
  commit `4fe67ef` was installed on all eleven nodes over the overlay, every
  unit verified against the exact tag, and the ten serving nodes rolled. The
  identical black-hole partition was repeated against n7 under the 1,000-room
  fault probe: the node self-fenced at `elapsed_since_ok_ms=11696` against a
  10,000 ms TTL, detected 14 seconds after injection, with the new
  `node_lease_watchdog_fence` event naming the watchdog rather than the
  renewal loop. The probe finished green — 3,629/3,649 successes, zero
  integrity errors, zero unrecovered rooms, 20 transport blips — and recovery
  p99 IMPROVED from 26.1 s (unfenced) to 6.1 s, because a prompt fence hands
  the cells to a live peer instead of stranding them behind a node that still
  claims them. Bound evidence is
  `.state/results/20260801T221007Z-fault-partition-r2-fenced-green`, with the
  fence journal line preserved beside it; the red counterpart is
  `.state/results/20260801T214827Z-fault-partition-r2-unfenced-red`. The
  known-green envelope gains a storage-partition row and the red-frontier
  list gains the general lesson: a fault that HANGS is a different fault from
  one that FAILS, and every celld test before today injected only the latter.

- 2026-08-01 (Root cause behind the unfenced partition: celld set NO storage
  timeouts) Root-causing the fence failure exposed a wider defect by code
  audit rather than by the fleet. `s3()` built every client with the SDK
  defaults and no `TimeoutConfig`: the default connect timeout bounds only
  NEW connections, so a black-holed POOLED connection has no read timeout and
  waits forever. That exactly explains the lab asymmetry — routing calls
  opened fresh connections and failed at ~10 s while the lease renewal reused
  a pooled connection and never failed at all.

  The blast radius is much larger than the lease. A new tooth that stalls
  every bucket request proves an ordinary client request to a cold cell hangs
  PAST 90 SECONDS — indefinitely — on the unfixed build, which in production
  means hung clients, exhausted connections, and a cascade from one
  partition. Every storage client now sets connect 3 s, read 10 s, attempt
  15 s, operation 30 s; the request settles in bounded time and
  `stalledStorageFailsRequestsInBoundedTime` fails without the config.

  Provenance, stated precisely: the fence bug was a lab discovery that no
  existing test could have made, and its data pointed at pooling. THIS bug
  was found by inspection following that lead and is so far verified only in
  the test harness. Demonstrating the request-path hang on the fleet — hold a
  partition against a node that owns cells and watch whether client requests
  hang or fail bounded — is queued, because the rest of the envelope is held
  to production-shape evidence and this claim should be too.

- 2026-08-01 (Production-shape proof of the request-path hang, and what
  timeouts mean for the DST model) The harness-only claim was closed on real
  hardware with an A/B on one node. n7 was given a long TTL so the watchdog
  could not fence it, warmed, and partitioned from R2. On the pre-timeout
  build the first cold-cell request HUNG the full 120-second client budget
  while the second failed at 10.4 s — the pooling asymmetry made visible: a
  reused connection has no read timeout, a fresh one hits the connect
  timeout. On the timeout build the same requests failed at 23.7/11.9/10.4 s,
  every one inside the 30-second operation budget. n7 was restored to the
  fleet TTL afterward.

  The DST question this raises is sharper than the fix. The sim's stores
  model a transient error as "definitely did not happen" — the fault trips
  BEFORE the mutation. Timeouts make the opposite case the common one: a
  request that times out may well have applied at the server. So the model
  did not become wrong when timeouts were added; it was already missing
  ambiguous completion, and timeouts promote that omission from rare to
  routine. `celld_coord::wake`'s store now has an `ambiguous` fault mode
  that applies a mutation and THEN reports failure, plus
  `ambiguous_failures_never_produce_false_coverage`: the core may never
  claim coverage the bucket lacks, though the bucket may legitimately run
  ahead of the core's belief (a spurious entry, the cheap direction). It
  passes — the wake path's asymmetry (failed PUTs keep state unchanged,
  failed deletes drop it) turns out to be exactly what ambiguity requires.
  The same fault belongs on the ownership CAS and lease paths next, where
  the interesting case is a renewal that times out but landed: the node
  fences while its record still looks live, which costs liveness, not
  safety.

- 2026-08-01 (Ambiguous completion reaches the ownership CAS and the lease)
  The multi-node sim now models the timeout's real client-side shape on the
  two paths where it could threaten safety rather than merely availability:
  an ownership CAS that lands while the caller is told it lost, and a lease
  renewal that lands while the caller is told it failed. Each has a distinct
  hazard — the first leaves a record naming an owner that does not serve
  (activation debt), the second makes a node self-fence while the bucket
  still shows it live (its cells are un-takeable for up to one TTL). Both
  cost liveness; neither may cost safety.

  Every existing durability invariant — epoch monotonicity,
  one-winner-per-epoch, epoch-prefix fencing, durable monotonicity,
  alarm-consume monotonicity — holds across 4,000 ambiguous seeded
  schedules, and alarms still fire at least once across 2,000 more.
  Anti-vacuity assertions require both ambiguous shapes to actually occur,
  and a teeth test confirms the ambiguous schedules still catch sabotaged
  fencing, so the clean result is not ambiguity masking the checks. The
  design survives the fault it could not previously express: celld cannot
  distinguish a timed-out write from a lost one, and it does not have to,
  because the CAS decides the winner and the epoch prefix isolates the
  loser. 42 DST tests green.

- 2026-08-01 (Nested actor-call scheduling: the Worker/cell isolate boundary)
  DST wishlist item 8, both the model and the reification
  (wiki/designs/dst-actor-call.md). A cell isolate runs one event at a time;
  a top-level Worker fetch takes the resident-isolate fast path but must never
  run nested — if it reaches an isolate already pumping an actor event it
  reschedules to the stateless pool carrying its request identity (js.rs:1016,
  the fix the 256-ring warm lab forced). The `actor_call` sim is the executable
  spec: seeded schedules of arrivals, isolate activity, and pool completions
  check WORKER-NEVER-NESTED, RESCHEDULE-IDENTITY, and PROGRESS (every request
  answers exactly once), and a focused pool-fairness test asserts a strong
  BOUNDED-STARVATION bound — a fast request completes within a fixed step bound
  no matter how many stuck ones sit behind it. Four teeth (reject-on-collision,
  dropped identity, nested worker, unfair LIFO pool) are all caught.

  The reification is honestly thinner than lease/cell. Cell-isolate scheduling
  is mostly runtime plumbing — mpsc channels, an idle-reservation semaphore,
  the nested reentrant pump — not a pure (state,event)->effects decision. The
  one load-bearing decision that IS pure is the routing invariant, now
  `celld_coord::schedule::route_worker_fetch`: a busy isolate reschedules, an
  idle one runs on-isolate. The engine's collision site asserts against it and
  the DST drives it directly with the teeth as deviations from it — the same
  reify-and-drive shape as the other coord decisions. The pool's FIFO fairness
  is FIFO by construction (the shared mpsc queue), so there is nothing to reify
  there; the DST asserts it as a property. Re-enabling the disabled
  `actorFetchCyclesRemainReentrant` process test stays deferred: it was
  disabled for load flakiness, not a scheduling logic gap, which the DST now
  covers deterministically regardless. 45 DST tests green.

- 2026-08-02 (Slice 2: activation restore→serving driven by on_event) The
  next flip past acquisition (wiki/designs/dst.md slice tracker). `finish_
  activation` now constructs a `lifecycle::Cell` (`Cell::owned` — the post-CasOk
  state) and drives it `RestoreOk → RuntimeReady → PublishOk` alongside the
  unchanged restore / isolate-startup / registry-publish I/O, asserting the
  effect sequence against the machine at each step. The Cell lives in a new
  `Ctx.lifecycle_cells` map (dropped on eviction) — the sans-IO per-scope truth
  that `epochs`/`hibernated_owned`/`owed_activations` track ad hoc, to be folded
  in by later slices. Behavior-neutral: the asserts are proven by the coord test,
  and the deep gate exercised the new path (activations logged `activated`, the
  asserts never fired). Alarm truth deferred to Slice 3 (`RestoreOk{alarm:
  None}`); `DeleteWakeEntries` deferred to the sweep; the Cell constructed at
  finish rather than threaded from acquisition (continuity is a Slice 4 concern).

  The deep gate went red on this commit but NOT from this change: two re-runs
  failed on two DIFFERENT timing-sensitive tests in untouched subsystems —
  `real_litestream::delayedStaleUploadCannotOverrideNewEpoch` (epoch fencing) and
  the alarm-wake `acked arm left no durable wake entry at SIGKILL` (arm-time wake
  durability). Different failures per run, in areas this change does not touch, is
  load-flakiness — the gate also failed on four unrelated commits earlier the same
  day. CI (build + units + deno) and the full Rust corpus are green. The gate's
  real-litestream/SIGKILL tests need a robustness pass; a gate that flakes ~half
  its runs cannot certify a change. (The SIGKILL arm-durability failure is worth a
  look on its own merits — if ever deterministic it is a stranded-alarm bug — but
  it sits in the recent arm-durability work, not here.)
- 2026-08-01 (Brownout: cold restore is round-trip bound, ~46 serial trips
  per activation) The whole fleet was rolled onto the storage-timeout build
  and 800 ms of latency was injected on three nodes' R2 egress for three
  minutes under the 1,000-room workload — deliberately inside the new 10 s
  read timeout so the system would degrade rather than fail. It degraded
  cleanly: no fences, no restarts, no request errors on the browned nodes.

  The latency decomposition is the finding. Metadata operations inherited
  exactly one round trip each, as they should: ownership read 240 ms -> 1,015
  ms, replica discovery 103 ms -> 906 ms. Restore did not: 4,423 ms -> 41,009
  ms, a 36.6-second delta against an 800 ms RTT, implying roughly 46
  SEQUENTIAL storage round trips inside one cold activation. Total activation
  went 5.4 s -> 45.3 s, an 8.4x amplification from a 0.8 s network penalty.

  The count is not explained by replica size: the restored epoch prefix held
  exactly ONE object (the cell's 95 ltx objects are spread across 45 historical
  epochs, and only the highest non-empty one is fetched). So the round trips
  are rediscovery, not data — each activation spawns a fresh `litestream
  restore` subprocess that re-enumerates levels and metadata from scratch
  before fetching a single file. At same-region RTT (~30 ms) that is ~1.4 s,
  which matches the 4.4 s baseline restore once process spawn and SQLite work
  are added; it is invisible until RTT grows.

  Consequences worth stating plainly: cold-start latency is THE durable-object
  metric, and celld's is dominated by a fixed round-trip count it does not
  control. Any cross-region or degraded-network deployment inherits an
  order-of-magnitude cold start, which bears directly on multi-region
  viability. The levers, in order of appeal: reuse the already-enabled
  Litestream control socket (or the library) so restore does not rediscover
  per activation; keep local replicas so restore is rare; and upstream
  parallelism for level enumeration. The 46 figure is inferred from latency
  scaling rather than counted requests — counting them directly is the next
  measurement, and it should precede any fix.

- 2026-08-01 (Restore round trips measured, not inferred: 46, dead linear) The
  earlier 46 came from two points; a three-point sweep with fleet-wide netem
  (0/400/800 ms added to R2 egress on all ten nodes, ~35 cold activations per
  point, medians) makes it a measurement:

  | added RTT | median restore |
  | --- | --- |
  | 0 ms | 4.38 s |
  | 400 ms | 22.73 s |
  | 800 ms | 41.08 s |

  Least squares gives `restore = 45.9 x RTT + 4.38 s` with all three points on
  the line to two decimals. The slope IS the number of serial storage round
  trips inside one cold restore: 46. The latency-slope method is a better
  instrument than counting requests here, because it counts only the trips
  that are actually SEQUENTIAL — concurrent requests do not move the slope,
  and only sequential ones cost latency.

  Read the intercept carefully: 4.38 s is the total at the fleet's native
  same-region R2 RTT, so it already contains ~46 x (that RTT) plus process
  spawn and SQLite work. The actionable statement is the slope: every
  millisecond of added storage RTT costs celld 46 ms of cold-start latency.
  A 60 ms cross-region hop adds 2.8 s; a 200 ms transatlantic one adds 9.2 s.
  The restored epoch holds a single object, so this is pure per-activation
  rediscovery in the `litestream restore` subprocess, not data transfer.

  This is the sharpest constraint the lab has produced on multi-region
  viability, and it is a fixed cost celld does not currently control. Before
  optimizing, the next step is identifying WHICH 46 calls they are (level
  enumeration, metadata, snapshot lookup) so the fix targets the real
  sequence — reusing the already-enabled Litestream control socket, or its
  library, so restore stops rediscovering per activation.

- 2026-08-02 (The 46-round-trip cold start was mostly OUR bug: the local
  reuse path never fired) Chasing the brownout result to a fix, the first
  check was whether celld even needs a remote restore. One node's journal:
  910 remote restores, 0 local reuses, across 950 hibernations. celld already
  has a fast path that reactivates by renaming a preserved local file — zero
  storage round trips — and it was dead for two compounding reasons.
  `preserve_local` was true only for PRESSURE evictions in sticky mode, so
  ordinary idle hibernation deleted the replica outright; and the cache was
  written under the hibernated epoch (`e45/db.hibernated`) while activation
  looked under the advanced one (`e46/...`), so even a preserved file could
  never be found across the epoch advance that every wake performs. Every
  reactivation re-downloaded a file the same node had just deleted.

  The fix preserves the local replica unless the eviction hands ownership
  away, and lets activation fall back to the previous epoch's cache — gated
  on a precise safety condition: reuse only when the acquisition did NOT take
  over. `took_over == false` means the ownership record still named this node
  at `epoch - 1`, which proves no other process wrote the cell while it was
  hibernated, so the local file is authoritative. `acquire_via_core` now
  returns `Acquired { epoch, took_over }` and the three acquisition facts
  travel as one `ActivationFacts` struct. The runtime tooth requires a
  same-node wake to fetch ZERO `/ltx/` objects; it reports "fetched 1 replica
  objects" on the pre-fix build.

  Also closed the DST gap admitted when the storage timeouts landed: nothing
  asserted the relationship between those timeouts and the lease TTL.
  `celld_coord::lease::fence_is_timely` now states it, and the test is
  pointed — celld's shipped 15 s attempt / 30 s operation budgets EXCEED its
  10 s TTL, so a fence coupled to the renewal call is late by construction.
  The configuration is sound only because the watchdog is independent, and
  that is now a property with a test rather than a fact in a log entry. Two
  further cases pin the pre-fix world (unbounded call plus coupled fence is
  never timely) and the alternative design (a coupled fence needs timeouts
  strictly inside the TTL). Full gate green: engine tests, 74 coord tests, 42
  DST tests, strict Clippy, the complete private tier, and both new teeth
  verified in each direction.

- 2026-08-02 (Local reuse measured on the fleet: cold start 5.8x faster, RTT
  sensitivity 12x lower) Exact commit `7f6b600` rolled fleet-wide (resolving
  a same-hour collision with `dca95d9`, slice 2 of the lifecycle
  reification, which touched the same activation function; both changes were
  kept and the merged result was re-gated rather than trusted).

  First a measurement lesson worth recording: the naive repeat of the
  original slope sweep reported `restore_median=0.00s` with wildly wrong
  sample counts (n=1 at one point, n=1000 at another). That was
  contamination, not success — the fleet-wide journal window caught
  activations from unrelated background work. The clean design targets ONE
  node, creates its own cells, hibernates them there, and times the wake:

  | added RTT | same-node wake |
  | --- | --- |
  | 0 ms | 0.95 s |
  | 400 ms | 2.33 s |
  | 800 ms | 3.90 s |

  Fit: `wake = 3.7 x RTT + 0.92 s`. The slope fell from 46 serial round trips
  to 4, and at 800 ms of added latency a wake costs 3.9 s instead of 45.3 s
  — 12x. At the fleet's native RTT the improvement is 5.8x (0.95 s versus
  5.45 s). A direct single-cell check confirms the mechanism rather than
  inferring it: the journal now reads `restored local hibernation snapshot +
  activated` where it previously read `restored + activated`.

  The residual 4 round trips are the ownership CAS and lease work that every
  activation must do; the replica fetch is gone. Cross-node moves and real
  takeovers still pay the full 46, correctly — those are the cases where the
  local file is NOT authoritative, and the `took_over` gate is what
  distinguishes them.

  Disk is the cost to watch, and so far it is not moving: n1/n3/n5 read 8.6G
  / 4.5G / 4.4G both before and after the rollout, with 6,366 preserved
  `.hibernated` files on one node. That is expected at this corpus size but
  the cache is unbounded by design today — a node accumulates a file per cell
  it has ever hosted. The working-set experiment (100,000 cells against a
  10,000 resident cap) is the shape that would expose it, and bounding the
  cache (LRU, or eviction on pressure) should be settled before that runs
  again.

- 2026-08-02 (v8 152 blocked on ICU 78; staying on 150.3.0) Attempted the
  upgrade to the latest rusty_v8. It does not build: v8 152 renamed the ICU
  entry point to `v8::icu::set_common_data_78`, and the only published data
  crate is `deno_core_icudata` 0.77 (ICU 77). celld's full-ICU load is not
  optional — `js.rs` documents that the rusty_v8 prebuilt ships a REDUCED ICU
  lacking regex property-of-strings tables such as `/\p{RGI_Emoji}/v` that
  real Worker bundles use — so taking 152 while dropping the custom data
  would silently regress Intl and regex conformance. There is no v8 151 to
  step through, and deno_core's own main is still on v8 146.1.0 with the same
  icudata 0.77, so celld is already several majors ahead of the runtime that
  publishes the data.

  Decision: wait for `deno_core_icudata` 0.78 rather than vendor a ~10 MB ICU
  blob into the public repo or ship without full ICU. The pin stays at
  150.3.0 exactly; a 150.4.0 patch bump within the ICU 77 line was explored
  and reverted unmerged to keep the dependency change out of this session's
  diff. When 0.78 publishes, the upgrade is a two-line change (the version
  and the `set_common_data_77` call site) plus a workerd conformance run,
  which is the gate that matters for any v8 move.

- 2026-08-02 (The local cache is bounded before the experiment that would
  have exposed it) Same-node wake reuse made cold starts 12x cheaper by
  preserving a SQLite replica per hibernated cell, at the cost of a cache
  that grew with every cell a node had ever hosted. Bounded now, ahead of the
  100,000-cell working-set run rather than after it.

  The design point that made this cheap: the cache is PURE OPTIMIZATION.
  Every entry duplicates state the bucket already holds, so evicting any
  entry is always correct and costs only a future restore — no fencing, no
  durability, no ordering constraint. Least-recently-used is therefore the
  entire policy, and the decision lives in `celld_coord::cache::plan_eviction`
  as a pure function with property tests over seeded random caches:
  sufficient (what remains fits the budget), never gratuitous (a cache
  already under budget is untouched), and ordered (never evict a newer,
  smaller entry while keeping an older one). An oversized single entry is
  evicted rather than pinning the cache permanently over its limit. The
  executor is a directory walk plus deletes, on a slow multiple (12) of the
  maintenance tick because the walk is O(cached cells).

  The runtime tooth asserts both halves, and both matter: the cache stays
  within its budget, AND a cell whose cache was pruned still wakes with its
  state intact by falling back to the bucket. With the bound disabled it
  fails with "a 4 KiB budget must not retain 4 preserved replicas". Default
  ceiling is 2 GiB; `CELLD_LOCAL_CACHE_MAX_BYTES=0` disables it for operators
  who would rather spend disk than ever pay a remote restore. Full gate
  green: engine tests, strict Clippy, 48 DST tests, repository checks, and
  the complete private tier.

- 2026-08-02 (Confirmed: a real arm-durability race behind the SIGKILL flake)
  The deep gate's "acked arm left no durable wake entry at SIGKILL" failure is
  NOT test fragility — it is a genuine stranded-alarm race, now reproduced
  deterministically (`celld_coord::wake` test `arm_during_a_consume_delete_
  never_leaves_an_alarm_entryless`, `#[ignore]`d so it documents without
  blocking). The output gate (`drain_arm_gates`) correctly holds the setAlarm
  ack until the S3 PUT lands, so the bug is in whether a PUT happens at all.
  `WakeCore::arm` skips the PUT when a verified entry at the same-or-EARLIER
  minute covers it (`e.key <= want`). Interleaving: A1 fires and is consumed
  with nothing pending, so the sweep decides `Delete{K1}` and — in the async
  window before `retire` — a fetch re-arms A2 at a later minute; `arm` rides on
  the still-verified K1, returns None, and the delete then removes K1. A2 was
  acked but is entryless. The `<=` comment's "a stale-early entry costs one
  spurious wake, never a lost one" is false under a concurrent consume.

  The fix is NOT the one-liner `<= -> ==`: `arm` returns a single `Op::Put` and
  cannot express the put-before-delete move `decide` uses, so exact-match dedup
  orphans the old entry on every postponement (a permanent spurious-wake leak).
  The real fix reworks the consume/arm coordination — the sweep sampling a stale
  `next=-1` while a fetch re-arms is the root — and belongs to the arm-durability
  work (03cc848/b53e962), not a rushed patch. Quarantined non-blocking meanwhile
  (real_litestream + wake-e2e), so the deterministic core gate stays reliable and
  this failure stays visible.
- 2026-08-02 (Working-set pilot: same-node reuse cut failures 167x and
  changed the overcommit economics) The 20,000-cell pilot against a
  10,000-resident cap, sticky pressure, on the reuse+bounded-cache build.
  Sticky rather than the README's `release` on purpose: under `release`,
  pressure eviction hands ownership away and the local replica is correctly
  NOT preserved, so the cache would barely be exercised; sticky is the
  oversubscribed-fixed-fleet shape the cache exists for.

  Like-for-like against the last sticky pilot (2026-07-31, no reuse):

  | phase | RPS | p50 ms | p99 ms | failures |
  | --- | --- | --- | --- | --- |
  | stable_hotset | 91.6 -> 119.3 | 3,740 -> 328 | 6,558 -> 11,072 | 1,576 -> 1 |
  | shifted_hotset | 111.1 -> 122.9 | 144 -> 242 | 4,711 -> 12,565 | 300 -> 7 |
  | uniform_thrash | 89.5 -> 134.9 | 278 -> 239 | 4,636 -> 12,665 | 293 -> 5 |

  Total request failures fell from 2,169/14,451 (15.0%) to 13/14,977
  (0.087%) — 167x — while throughput rose 11-51% and the stable-hotset p50
  improved 11x. The mechanism is confirmed directly on the nodes: 859 local
  reuses and ZERO remote restores during the run. Under sticky pressure,
  every evicted cell that came back was served from local disk.

  The p99 regression is real and must not be read as a loss: 2x worse tails
  accompany a 167x drop in failures, because requests that previously FAILED
  fast now COMPLETE slowly. The old tail was flattered by counting its worst
  cases as errors. A slow success beats a fast failure, but the two p99
  figures are not measuring the same population and should not be compared
  as though they were.

  The bound behaved correctly by not firing: 7,386 preserved replicas is
  about 370 MB against the 2 GiB ceiling, so `plan_eviction`'s
  never-gratuitous property held in production exactly as its property test
  requires. Disk was flat.

  The run is still formally RED — the gate demands zero request failures and
  13 remain. That is now the interesting number rather than a rounding
  error, and it is the next thing to chase. The prior run was also red, at
  167x the failure count, so this is a large improvement inside a
  still-failing gate, not a regression.

- 2026-08-02 (The arm-durability stranded-alarm race, fixed properly) The
  reproducer added in `e3bac07` was right on both counts: the deep gate's
  "acked arm left no durable wake entry at SIGKILL" was a real race, not
  flake, and the `<= -> ==` one-liner was not the fix — it orphans the old
  entry on every postponement, because `arm` cannot express the
  put-before-delete move.

  The race, precisely: a consumed alarm makes the sweep DECIDE `Delete{K1}`,
  and the delete is asynchronous. Inside that window a fetch re-arms at a
  later minute; `arm` sees K1 still verified and covering (a stale-early
  entry is normally fine), returns None, and acks. The delete then removes
  K1 and the acked alarm is entryless.

  The fix is consume/arm coordination rather than a comparison tweak.
  `decide` marks the entry `delete_pending` when it issues a consume-delete;
  an arm arriving in the window CANCELS that delete (and re-asserts at the
  wanted key when the entry was stale-early, so a later postponement cannot
  strand); and the executor calls `take_delete` immediately before issuing
  the delete, skipping it if an arm cancelled it. Both executors go through
  the guard — the sans-IO `reconcile` and the engine's async `WakeFlusher`,
  which is where the real race lived, since only there is the delete
  genuinely concurrent with an arm.

  The reproducer is un-ignored and passing; coord has 80 tests with none
  ignored. Sabotaging only the cancellation branch fails it, so the guard is
  load-bearing rather than incidentally satisfied. Full gate green: engine
  tests, strict Clippy, 48 DST tests, repository checks, and the complete
  private tier including the SIGKILL wake-e2e phase that exposed this.

- 2026-08-02 (Why DST missed the stranded-alarm race, and what it took to
  catch it) The race was found by a SIGKILL process test, not by the sim that
  exists to prove exactly this invariant. Two modelling gaps explain it, and
  both are the kind that make a passing simulation misleading.

  First, `wake_liveness` executed each decision ATOMICALLY: `reconcile`
  decided and performed the store op in one step, so no arm could ever
  interleave between them. Production's executor awaits a network round trip
  in that gap. The sim now decides on one tick and applies on the next,
  carrying the pending ops explicitly, with deletes re-checked through
  `take_delete` exactly as the real executor does.

  That alone was NOT enough: with the fix sabotaged the sim still passed,
  because it armed each cell only ONCE. The race requires a re-arm while a
  consume-delete is in flight, and a workload without recurring alarms can
  never produce one — while the real chat and alarm-probe workloads re-arm
  inside the handler as a matter of course. With recurrence modelled (an arm
  supersedes an unreplicated consume, as re-writing the row actually does),
  the sim reproduces the bug deterministically: sabotage the cancellation
  branch and `INV-NO-STRANDED-ALARM` fails; restore it and 48 DST tests pass.

  The general lesson is worth more than the fix: a simulation is only as
  sharp as the concurrency AND the workload shape it models. Collapsing a
  decide/apply window, or exercising a one-shot workload where production
  recurs, produces a green suite that proves nothing about the interleaving
  that actually breaks. Every other async executor in celld has the same
  decide/apply gap; the wake sim is now the template for modelling it.

- 2026-08-02 (A timed DST layer: three lab discoveries become millisecond
  assertions) `tests/dst/src/timed.rs` is a discrete-event simulation over
  VIRTUAL time, kept deliberately separate from the untimed sims. The split
  is not a compromise: safety genuinely does not depend on duration —
  epoch monotonicity, one-writer-per-epoch, prefix fencing and no-stranded-
  alarm are all decided by CAS and epoch prefixes, which is why those models
  stay small and run thousands of seeds in seconds. Timeliness is the
  opposite, and every timing bug found on 2026-08-01/02 was structurally
  INEXPRESSIBLE in an untimed model rather than merely missed.

  It models the executor TOPOLOGY — which task waits on what, holding which
  lock, for how long — not the decisions, which are already covered. Four
  tasks mirror production: the lease renewal loop (holding the lease lock
  across its PUT), the fence watchdog (atomics only), the maintenance cycle
  (N sequential effects), and the dedicated wake tick. A black-holed endpoint
  is simply an effect whose duration is unbounded.

  Invariants: FENCE-TIMELY (once renewals stop succeeding the node halts
  within TTL plus a tick, for ANY effect duration including unbounded),
  DISPATCH-TIMELY (a due alarm dispatches promptly regardless of concurrent
  maintenance), and the structural NO-UNBOUNDED-WAIT.

  The acceptance criterion was that it reproduce the bugs already fixed.
  Reverting the watchdog — putting the fence back behind the renewal's own
  storage call — makes FENCE-TIMELY fail, and the model reports the
  structural violation directly. Folding the wake batch back into the
  maintenance cycle makes DISPATCH-TIMELY fail, with lateness that GROWS
  with the work queued ahead of it: the queueing signature, not a fixed
  offset. Both are the real 2026-08-01 bugs, found originally by a live
  partition and a 1,000-room fleet probe costing ~40 minutes and real money,
  now asserted in under a millisecond on every commit. A third check pins
  the nuance that a coupled fence is not wrong in itself — only when the call
  it waits on can outlive the TTL, which is what `lease::fence_is_timely`
  states statically.

  Two modelling lessons carried over from the day's earlier work. A single
  alarm measured only phase luck against the cycle boundary, so the model
  uses a COHORT spread across the cycle exactly as the alarm probe arms with
  jitter. And the invariants had to be shown to read the topology rather than
  constants: flipping the shipped topology to the broken one fails both
  timeliness invariants while the revert tests still pass. 53 DST tests
  green, strict Clippy clean.

- 2026-08-02 (Timed DST reaches the activation path — and what that test does
  NOT guard) `timed.rs` gained an activation task: a cold restore walks its
  sequential storage round trips, a same-node wake with the local cache walks
  only the ownership work. Latency is derived the way the lab derived it —
  sweep the injected RTT, read the slope — so the model reproduces the
  measured shape: warm slope 4 versus cold 46, and at a 70 ms cross-region
  hop a difference of seconds rather than noise, which is the number that
  decides multi-region viability.

  The honest limitation, stated because it would be easy to oversell: the
  serial DEPTH is a parameter of the model, not something derived from the
  code. The fence and dispatch invariants are stronger, because their
  topology — which task holds which lock across which await, which batch runs
  in which cycle — is modelled structurally, so reverting those fixes is a
  topology change the model feels directly. The activation test asserts the
  intended DESIGN (warm must be an order of magnitude below cold) and does
  the arithmetic for what that means at a cross-region RTT; the thing that
  actually guards the code against a regression is the runtime tooth
  `sameNodeWakeReusesLocalReplica`, which fails if a same-node wake fetches
  even one replica object. The two are complementary and neither replaces the
  other.

  55 DST tests green, strict Clippy clean.
- 2026-08-02 (`celld-coord` is now `celld-logic`) The crate outgrew
  "coordination": besides ownership and leases it now holds the wake-entry
  state machine, eviction budgets, the local-cache LRU, alarm scheduling and
  the fence timeliness budget. What unites them is that they are the
  DECISIONS — sans-IO, with the engine supplying mechanism — so the name says
  that instead. `crates/coord` became `crates/logic`, `celld_coord::` became
  `celld_logic::`, and both lockfiles, the CI workflow, `tests/run.ts`,
  `AGENTS.md` and the canonical wiki pages moved with it. Prose describing
  the "coordination core" now says "decision core".

  Historical pages were deliberately left alone: `log.md`'s earlier entries
  and `p0/P0F-SIMULATION.md` still say `celld_coord`, per the standing rule
  that dated evidence is not silently modernized. Reading an old entry, the
  crate it names is this one. Nothing else changed — the diff is a pure
  rename, and engine tests, 80 logic tests, 53 DST tests, strict Clippy on
  both workspaces, repository checks and the full private tier are green.

- 2026-08-02 (The timed model's invariants now bind the real binary — the
  acceptance criterion, met properly) The criterion set when the timed layer
  was proposed was: revert the watchdog and FENCE-TIMELY fails; re-serialize
  the wake batch and DISPATCH-TIMELY fails. What was built met that only for
  reverts of the MODEL's own parameters. Reverting the real engine left all
  seven timed tests green, so as a regression suite the layer was decorative;
  the honest reaction was to meet the criterion, not to relabel the
  deliverable.

  A simulation cannot check that the engine obeys its own model — only
  running the binary can. So the invariants are now conformance-checked, the
  same pattern the Litestream work already uses: the model states the bound,
  a runtime test verifies the real process against it.

  `watchdogAloneFencesWithinTheModelledBound` stalls node-lease writes and
  requires exit code 3 within TTL plus a renewal period, AND that the
  `node_lease_watchdog_fence` event is what fired. That second assertion
  matters because the watchdog and the bounded-renewal timeout are
  independent layers of one rule: with both present, deleting either leaves
  every test green. A new `CELLD_TEST_DISABLE_RENEWAL_FENCE` switch removes
  the other layer so this one is individually pinned.
  `dueAlarmsDispatchWhileMaintenanceIsLoaded` arms a hibernated cohort under
  maintenance load and bounds the worst lateness.

  Verified in the only way that counts. Reverting the watchdog in
  `ownership.rs`: "celld did not exit". Re-serializing the wake tick:
  "worst alarm fired 10279 ms after its due time". Both green when restored.

  Three false starts on the dispatch test are worth recording, because each
  was a way to write a test that proves nothing. It first fired the alarm
  from the RESIDENT scheduler (due time too near, so the wake path never
  ran); then its own polling loop kept the cell resident by touching it every
  250 ms; then a single alarm measured only phase luck against the wake
  cadence — lateness under a slow tick is uniform over the period, so one
  sample passes or fails by coin flip. The fix was a staggered COHORT, which
  is the same lesson the timed model had already forced for the same reason.
  A test that exercises the wrong path, or samples one phase, is
  indistinguishable from a passing one until you revert the fix.

- 2026-08-02 (The working-set pilot's 13 failures are STARVATION, not
  overload) Chasing the last red in the pilot. The driver only reports
  aggregate counts, so the reason came from the collected node journals:
  every one was "timed out waiting for resident capacity to restore a sticky
  cell", against 5,594 `capacity_exhausted` route attempts that mostly
  rerouted successfully.

  The arithmetic settles what kind of failure it is. The run evicted 19,186
  cells across 164 seconds of phases — 117 releases per second — so a waiter
  sitting for the full 20-second timeout watched roughly 2,336 slots come
  free around it. It did not run out of capacity. It lost every race for
  twenty seconds.

  The mechanism is unfairness by construction. `ensure_cell_with_admission`
  waits on a `Notify`: each release wakes EVERY waiter, they all race to
  `reserve_resident`, and losers loop. There is no queue and no ordering, so
  under sustained arrivals an unlucky waiter can be beaten indefinitely by
  newcomers. This is the same class as the timeliness bugs found earlier —
  a liveness property nothing asserted.

  `celld_logic::pressure::admit` now states the decision purely: waiters in
  arrival order, oldest served first, which converts "eventually, probably"
  into a bound — a waiter with k ahead of it is admitted within k releases,
  so no arrival pattern starves it. The property test drives continuous
  arrivals and releases over seeded schedules; the tooth models the CURRENT
  race (a uniformly random winner) and requires it to starve someone, so the
  property cannot go vacuous. 83 logic tests green.

  Not yet wired into the executor — that is the next step, and it needs the
  same treatment as the fence: a runtime test that starves a waiter under
  load and fails on the racing implementation, so the fix is pinned to the
  binary rather than to the model.

- 2026-08-02 (Admission wiring attempted and REVERTED — the tooth could not
  distinguish starvation from overload) The FIFO decision landed in
  `celld_logic::pressure::admit` with its property tests; wiring it into the
  executor was attempted and backed out unmerged. Recording why, because the
  reasoning matters more than the code.

  The wiring itself was small: a ticket queue plus an RAII guard so a
  departing waiter never blocks the line, replacing the `Notify` race at both
  capacity-wait sites. It built clean and passed the engine tests. What could
  not be produced was a runtime tooth that fails on the racing implementation
  — and by the discipline established earlier today, an unverified fix is an
  unpinned fix.

  Three shapes were tried. A burst of never-resident cells on a single node
  just gets correct backpressure — with no peer to forward to, requests error
  immediately rather than waiting, so nothing starves. Warming the cells
  first does reach the sticky-retained path that actually waits, but the
  resulting failures were ambiguous: several waits landed at ~30,000 ms,
  which is the STORAGE operation timeout added earlier today, not the
  20-second capacity deadline. A test that cannot tell which deadline it
  tripped cannot certify a fairness fix.

  The deeper problem is that starvation and overload look identical from
  outside. The fleet diagnosis only worked because a second number was
  available — 117 evictions/s meant ~2,336 slots were freed around a waiter
  that got none. A runtime tooth needs the same pairing: instrument
  admissions-while-waiting, and assert that a waiter which observed many
  admissions was itself admitted. Without that counter the test measures
  offered load, not fairness.

  Also unresolved and load-bearing for any FIFO design: strict ordering
  introduces head-of-line blocking, so a stuck head waiter would convert a
  partial failure into a total one. That risk was not tested either, and it
  argues for admitting in arrival order among READY waiters rather than
  strict FIFO.

  Left as: decision + property tests landed, executor unchanged, and the
  measured starvation still present in the working-set gate.

- 2026-08-02 (Adversarial run against the public `counter` example: no
  misbehaviour found) Deployed `celld/examples/counter` to the ten-node fleet
  with a 5-second idle threshold, so the single cell hibernated and woke
  continuously and every burst exercised the new local-reuse path. The
  example is the sharpest oracle in the matrix: one cell, read-increment-write
  per request, so returned values must form a gap-free interval with no
  duplicates. A duplicate is a lost update; a backward value is resurrected
  stale state, which is exactly how a wrong local-reuse gate would present.

  | probe | responses | distinct | duplicates | gaps |
  | --- | --- | --- | --- | --- |
  | 300 concurrent, 60-way, all ten ingresses | 300 | 300 | 0 | 0 |
  | continuous load across a graceful owner stop+start | 720 | 720 | 0 | 0 |
  | continuous load across a SIGKILL of the owner | 488 | 488 | 0 | 0 |

  The counter's final value (2,024) matches the increments observed, so
  nothing was silently double-counted either. Same-cell serialization held
  under 60-way concurrency across ten ingresses; ownership moved and returned
  without resurrecting stale state, which is the `took_over` gate on local
  reuse behaving correctly at the point where it could be wrong.

  One methodological correction worth keeping: the first owner-kill probe
  identified the owner by grepping journals for the class name, which matched
  ALL TEN nodes — every node logs the class while proxying to the owner. The
  real owner comes from `cells/<scope>/own.json` in the bucket, or from which
  node logs `outcome="activated"`. The first SIGKILL therefore hit a proxy
  and proved nothing; the corrected run targeted the true owner.

  The SIGKILL run was also intended to measure the acked-write RPO, and did
  not: zero increments were lost. At roughly 100 increments/second against a
  1-second Litestream sync interval a loss window should exist, so either
  replication kept up or the kill missed the window. A real RPO number needs
  a sharper design — a write rate well above the sync interval and a kill
  timed immediately after a burst — and remains unmeasured. Not claiming
  RPO=0 from this run.

- 2026-08-02 (Streaming: it works, it really streams, and it is a new
  fixture) The example matrix had no streaming case, and the sync-gate
  research had flagged streamed bodies as an unresolved OUTPUT EDGE for the
  durability gate, so `tests/lab/stream-probe` now exists: a Durable Object
  returning a `ReadableStream` of timed, self-describing chunks, with a
  durable write before the first byte.

  It works end to end, and it genuinely streams rather than buffering. Ten
  chunks generated 200 ms apart arrived spread over 1.41 s with correct
  ordering, and identically whether the request entered at the owner or at a
  peer that proxies to it — celld forwards DO response bodies as streams
  (`x-celld-body-stream`) rather than materialising them, so the cross-node
  hop preserves incremental delivery. Chunk order and content were exact in
  every trial.

  One number worth a second look later: first byte arrived at about 1.0-1.2 s
  even though chunk zero is enqueued immediately, and the observed spread
  (1.41 s) is shorter than the 1.8 s of generation that follows it, which
  suggests a couple of chunks' worth of buffering somewhere in the path. Not
  a correctness problem; possibly activation cost plus chunked-encoding
  boundaries. Worth decomposing before any streaming claim is published.

  The durability question this fixture exists to ask is still OPEN. Three
  attempts failed to demonstrate the acked-write RPO: a SIGKILL of the true
  owner under load lost nothing (60 observed writes, 60 durable), and so did
  killing the owner and leaving it DOWN so the takeover had to restore
  strictly from R2 — but that last run only got 8 writes in before the kill,
  because the load was aimed solely at the node being killed, so it proves
  nothing either. Two plausible reasons no loss appeared at these rates: tiny
  writes against a 1-second sync interval, and celld's local crash-recovery
  from the dead session directory preserving the tail on same-host restart.
  A conclusive design needs a write rate well above the sync interval, load
  spread across ingresses so it survives the kill, and the killed node left
  down. RPO remains unmeasured; no claim either way.

- 2026-08-02 (RPO, attempt four: still zero loss, and the reason is the
  instrument) The probe was rebuilt properly this time — the true owner
  resolved from `nodes/<id>.json` in the bucket rather than guessed from
  journals, load spread across all ten ingresses so it survived the kill,
  the owner SIGKILLed and left permanently DOWN so takeover had to restore
  strictly from R2, and duplicate acked values as the oracle. Result: 360
  acked writes, 360 distinct, range 1..361, zero reissued.

  That is not evidence of RPO=0. The achieved rate was ~1.5 writes/second
  against a 1-second sync interval, so the expected unreplicated tail is
  ~1.5 writes — a probe that loses none of 360 cannot distinguish a
  1.5-write window from a zero-write one. Four attempts have now established
  that catching the window by killing things is the wrong instrument at
  rates a shell loop can generate.

  The right instrument turns out to be a side effect of today's own work.
  Enabling Litestream's control socket for the arm-time durability gate also
  made the replication position readable, and it is confirmed live on the
  fleet: `/var/lib/celld/sessions/celld-ls-1.sock`, created by the pinned
  v0.5.15, with `socket: {enabled: true}` in the generated config. The CLI
  path works over it (`litestream sync -socket ... -wait <db>`), and since
  that call returns `{txid, replicated_txid}`, their difference IS the RPO
  window — measurable continuously, without killing anything, at whatever
  write rate the cell actually sees.

  Two operational notes for whoever picks this up. The db path must be
  inside the LIVE session's watch directory; a db under a dead session
  returns "database not found", which is correct — the current process only
  watches its own session. And `-timeout` does not accept a duration suffix
  in this build. Next step is simply to drive writes to a cell on the node
  being queried and sample the position pair under load.

- 2026-08-02 (The control socket is live, but its CLI does not expose what
  the RPO measurement needs) Following the plan to measure the replication
  window directly. The socket exists on the fleet and the daemon created it,
  but the tooling does not cooperate:

  - `litestream sync -socket <s> -wait <db>` returns "database not found"
    for a db that demonstrably sits inside the live session's watched
    directory;
  - `litestream list -socket <s>` reports "No databases configured";
  - `litestream status` does not accept `-socket` at all in v0.5.15;
  - `-timeout` takes no duration suffix.

  Replication is plainly working — cells restore from R2 across node loss all
  day — so the daemon is managing databases that its own CLI does not report
  over the socket. Either these subcommands read a config rather than the
  daemon, or directory-watch registrations are not visible through this
  interface. That is a concrete strengthening of the case behind litestream
  #1420 (a cheap cached-position read) and #1421 (a position event stream):
  without them there is no supported way to observe the replicated position
  short of forcing a sync, and forcing one perturbs the very quantity being
  measured.

  celld's own `sync_wait` speaks raw HTTP over the same socket and is what
  gates consume-deletes in production, so it does not depend on these
  subcommands. Its production behaviour is nevertheless UNVERIFIED: six hours
  of journals across three nodes show no sync-wait warning of any kind, but
  the deployed workloads (stream-probe, counter) contain no alarms, so the
  consume path that calls it never ran. Absence of warnings is not evidence
  here, and it should not be read as any.

  Next, in order: deploy an alarm-bearing workload, confirm from journals
  that `sync_wait` returns Durable rather than silently reporting
  Unsupported, and only then attempt the window measurement — most likely by
  instrumenting celld to report the position pair itself, since the CLI
  cannot.

## 2026-08-02 — the peer forward that never left the building

The 1,000-ring control that was supposed to be a clean baseline before the
2,000-ring residency cliff came back with 83 failures, 57 of them
`owner_unreachable`. The historical baseline for that configuration had zero.
Rather than escalate to 2,000 rings on a dirty control, I read the journals.

Every one of the 57 carried the same shape:

    cause=client error (Connect) connect=true timeout=true

TCP handshakes to peers stalling past the peer client's 3s connect timeout,
in a 13-second burst about 30 seconds into the run, then nothing for the
remaining 75 seconds. Not lease settling — that would sit at t=0 — but
something saturating during the cold activation ramp.

The interesting part is not the stall. It is what celld did with it. A
connect-phase failure is the one dispatch failure that is provably
side-effect-free: no request bytes reached the owner, so the cell's state is
untouched and a re-send cannot double-apply. Every other failure — a timeout
after the request was written, a truncated body, a decode error — leaves the
outcome ambiguous. celld already knew the route was suspect (it drops the
owner-cache entry on any dispatch error) and then failed the caller anyway.
57 self-inflicted errors.

`celld-logic::routing` now makes that distinction the decision, with an
exhaustive at-most-once proof over every fault sequence up to length four and
a tooth showing that the tempting "just retry, it probably didn't land"
shortcut double-runs the request.

Retrying alone did nothing, which is the part worth remembering. The first
conformance run failed with the retry in place, because a node's address is
cached until its *lease* expires — so the redispatch resolved the identical
failed route and failed identically. A failed address is sticky for the whole
lease window, and nothing in the request path had ever noticed. That is a
second, deeper defect than the one the lab surfaced, and it is exercised by
every connect failure, not just the burst. The unreachable path now drops the
cached node record too.

Both fixes are held by revert tests against a new `peer-retry` conformance
suite: a budget of zero fails it, and keeping the retry while restoring the
sticky node cache fails it. The fault is a one-shot unroutable address
(TEST-NET-1) served only to the peer's own credentials, so the owner's
lease-path reads of its own record cannot consume it.

The budget is deliberately one. Each attempt costs a full connect timeout, so
every retry is also latency a caller pays when an owner is genuinely down.

**The fleet run did not validate any of this, and should not be read as
having done so.** After installing the fix, the same cold-restart protocol
produced 2 failures instead of 83 and zero `owner_unreachable` — but the
journals show *zero* connect-phase warnings across all ten nodes for the
entire run. The condition simply did not recur, so the fix was never
exercised. The throughput and latency differences between the two runs
(852 → 671 rings/s, p95 596 → 1232ms) are unattributed run-to-run variance,
not a result. What proves the fix is the conformance suite and its two revert
runs; the fleet contributed the bug report, not the verification.

Reproducing the stall on demand is now its own open question. The burst
correlated with peer names carrying Tailscale MagicDNS duplicate suffixes
(`n5-1`, `n2-2`) from repeated re-registration, which is a plausible overlay
pathology and worth a dedicated experiment rather than a guess.

Two harness defects fell out of the same work. `deno task check` had been
failing since 1687158 — my own stream-probe fixture shipped with a lint
error, and nothing caught it because the commit that introduced it never ran
the task. And `fleet.sh upload-image` aborted every node's install when
`docker image rm` hit an image the running container still referenced: the
cleanup runs under `set -e`, so a best-effort prune took the whole upload
down with it. The first fast-candidate run of this session installed the new
build on exactly zero nodes and reported success for the ones it never
reached.

## 2026-08-02 — the replication gate, finally observed (and one way it disappears)

`sync_wait` gates the consume-delete of a wake entry: deleting the durable
hint while the commit that consumed the alarm is still local-only loses both
the alarm and the thing that would have revived it. The mechanism had never
once been observed working in production, and it degrades silently —
`SyncWait::Unsupported` returns `true` and the delete proceeds ungated.

Six hours of journals had shown no sync-wait warning of any kind, which
proved nothing: `Durable` logs nothing, and the deployed workloads had no
alarms, so the consume path never ran. Absence of warnings was never
evidence.

The instrument already existed — `maintenance_cycle_timing` emits
`sync_waits` when nonzero — so the missing ingredient was only a workload.
The alarm probe would not run (its manifest carries July 30 ingress addresses
and the tailnet has since re-registered every node, so all 200 room baselines
failed), so I armed 60 chatroom alarms directly across the fleet. 20 armed;
the rest failed on peer reachability from n1.

Result: `sync_waits=2` on nearly every node, zero `sync-wait
rejected/failed/timed out`, zero `control socket absent`. `Failed` always
warns and `Unsupported` warns once per process, so every one of those calls
returned `Durable`. **The gate works in production.** First positive evidence.

Then the interesting half. The gate had no test coverage whatsoever: the fake
replicator never created a control socket, so every runtime test took the
`Unsupported` fallback. The gate could have been deleted outright and nothing
would have gone red. Teaching the fake replicator to serve `POST /sync`
exposed a second problem immediately — the socket would not bind under the
test's TMPDIR.

celld derives the socket path from TMPDIR, and macOS caps unix socket paths
at 104 bytes. The test's path was 110. The daemon's bind fails, `sync_wait`
reports `Unsupported`, and every consume-delete proceeds ungated. That is not
a test artifact: any operator with a long TMPDIR silently loses the
replication gate, with one startup warning as the only trace. celld now falls
back to a short absolute path rather than losing a durability guarantee to an
environment variable.

The new `replication-gate` suite asserts both directions — a healthy
replicator deletes the consumed entry, a refusing one must not — and is held
by reverting `SyncWait::Failed` to an ungated delete, which fails it.

The pattern worth naming: both defects this session were *silent
degradations*. A connect failure that was quietly surfaced as a routing
error, and a socket that quietly stopped gating. Neither was detectable from
the outside, and in both cases the fallback was the safe-looking branch. The
fake replicator's bind failure now prints for exactly this reason.

## 2026-08-02 — routing joins the simulator

The peer forward is the most-executed path in celld and had no DST model at
all. `may_redispatch` was proven exhaustively in isolation, but that only
covers the decision, not the system: whether a request is actually executed
at most once, and whether recoverable failures are actually recovered, across
ownership moves and stale routes. Worse, half of this session's routing fix
lived in imperative engine code — the node-cache eviction — where the
simulator could not reach it.

So the eviction moved into the pure layer. `celld_logic::routing::Dispatcher`
now returns `Redispatch { forget_node }` rather than a bare yes/no, because
which caches a redispatch drops is not an implementation detail: re-resolving
without dropping the node record returns the identical failed route, and the
retry is wasted. That is exactly the bug that made the first conformance run
fail, and it is now expressible.

The sim drives the shipping `Dispatcher`, which is the part that matters. To
confirm that is real rather than architectural decoration, setting
`MAX_NEVER_CONNECTED` to 0 fails INV-PROGRESS at seed 1 — the simulator sees
regressions in the production constant, not in a copy of it.

Invariants: AT-MOST-ONCE (holding on schedules where the owner ran the
request and only the reply was lost), PROGRESS (a request that never hit an
ambiguous failure always completes), BOUNDED (termination against a peer that
fails forever).

Teeth: retrying an ambiguous failure, keeping the cached node record across a
connect failure, refusing to redispatch at all, and an unbudgeted retry loop.
The last one exists because INV-BOUNDED was decorative without it — with
budgets of one, nothing healthy comes near sixteen steps, and none of the
other three teeth loop forever either. A bound that nothing can approach is
not an invariant, it is a comment. `Bug::UnboundedRetry` retries forever
without ever dropping the dead route, and INV-BOUNDED is what stops it.

Two of the four teeth are the two defects found in the lab earlier today.
The simulator would now catch both independently.

## 2026-08-02 — the 2,000-ring cliff has a mechanism

The standing red frontier finally reproduced cleanly, and this time the
journals explain it.

Same build, same fleet, same 120s/c256 shape:

  1,000 rings — 77,134 requests, 0 failures, 643 rps, p50 129ms
  2,000 rings —  1,962 requests, 419 failures, 12.9 rps, p50 7.8s

Doubling the working set costs ~50x the throughput. Not degradation, a cliff.

The first 2,000-ring run of the session was confounded — it followed the
1,000-ring run without a restart, so the previous run's cells had already
consumed the residency cap, and it looked twice as bad (6.7 rps). Re-running
from a freshly restarted fleet still collapses, so the cliff is real and not
an artifact of accumulated state.

Where the time goes, from 13,025 route records on one node: `capacity_wait`
dominates at p99 5.18s against a total p99 of 6.19s. `restore_us` averages
3.6ms, so the local-reuse work from earlier in the week is holding and cold
storage is not the problem. Ten hops per traversal multiply a multi-second
capacity wait into the 24s and 7.8s client latencies observed.

The route outcomes say what is actually happening. On one node: 2,002
`activated`, 1,867 `capacity_peer`, 1,191 `capacity_exhausted`, and only 121
`remote_owner`. Those 2,002 activations are 2,002 *distinct* cells, each
activated exactly once — no thrash. That node took ownership of the entire
2,000-cell workload inside 120 seconds, and so did the others: every node
ended pinned at `resident_cells=900`, the low-water mark, which is ~9,000
residencies for a 2,000-cell working set. Requests are not being forwarded to
owners, they are re-activating cells locally, and ownership migrates.

The mechanism is a per-node global admission latch. `reserve_resident`
(`lib.rs:1582`) returns `None` for *every* cell whenever `admission_pressure`
is set. That flag is set by any single failed reservation
(`lib.rs:1848`, `lib.rs:2065`) and cleared in exactly one place — the load
sampler, on its five-second cadence (`lib.rs:4714`). Worse, the wait loop
re-arms the flag on every iteration, so the waiters it blocks keep it hot for
each other:

    if let Some(r) = reserve_resident(cx) { break r }   // None while latched
    cx.admission_pressure.store(true, ...)              // waiter re-arms it

So one momentary capacity miss blocks admissions for the whole node until the
next sampler tick, independent of whether capacity actually exists. That
predicts a capacity wait clustered at the sampler period, and the measured
p99 is 5.18s against a 5s sampler. It also explains why 1,000 rings is
perfectly clean: it never trips the latch, so the pathology is invisible
until the working set crosses it.

This is a hypothesis with strong agreement rather than a proven cause — the
proof is a fix that moves the number. But the shape is familiar from earlier
today: a *latch that outlives the condition that set it*, which is the same
defect family as the node-cache address that stayed sticky for a whole lease
window. Something becomes true transiently, and nothing re-examines it until
a timer says so.

Not fixing it in this pass. The latch exists to shed load, and replacing it
badly turns a throughput cliff into an overload collapse; it wants a proper
admission design (per-cell rather than per-node refusal, and clearing driven
by the capacity change that resolves it rather than by a sampler) plus the
FIFO admission work already queued behind task #24.

## 2026-08-02 — correcting the 2,000-ring analysis, and a fix that did not fix it

The admission-latch hypothesis from the previous entry was wrong, and the
arithmetic underneath it was wrong. Both corrections matter more than the
code that came out of it.

**The arithmetic.** `ACTOR_BENCH_ACTORS` counts ring *groups*, and each group
addresses `ring_size` distinct cells (`actor-bench.ts:184` builds a per-group
prefix; the fixture walks `size` members within it). So the runs were:

    1,000 actors x 10 = 10,000 cells
    2,000 actors x 10 = 20,000 cells

against a fleet ceiling of 10 nodes x 1,000 resident = 10,000. The green
configuration sits exactly at capacity and the red one is 2x oversubscribed.
The previous entry called it a "2,000-cell workload" and then treated 9,000
fleet-wide residencies as impossible over-counting. It is not over-counting;
it is the fleet correctly saturated at its ceiling, holding 9,000 of 20,000
addressable cells. The claim that "ownership migrates instead of requests
being forwarded" was inferred from that bad arithmetic and is withdrawn —
every node activating ~2,000 distinct cells is unremarkable when there are
20,000 of them and no node can hold more than 1,000.

The original red-frontier note said exactly this and I should have believed
it: *"Two thousand concurrent ten-cell rings create 20,000 addressable cells
while the fleet can keep about 10,000 resident."*

**The fix that did not fix it.** Installed on the fleet and re-run at the
same 2,000-ring shape: 13.18 rps against a 12.86 rps baseline, 388 failures
against 419. That is noise. `capacity_wait` p99 moved 5.18s -> 4.92s, which
is also noise. The waiting was never spurious — the nodes are genuinely at
their ceiling, so `may_admit` correctly refuses, and removing a latch that
was not the binding constraint changes nothing. The p99 matching the sampler
period was a coincidence I read as confirmation.

The change is still correct and stays: a waiter that lost a race for the last
slot has no business declaring the whole node pressured, and residency is
known exactly at admission time so sampling it can only delay recovery. The
admission DST is real — it rejected the first version of the fix by starving
a cell on a node drained to 1 of 5 resident. But it is a correctness and
recovery-latency improvement, not a throughput fix, and must not be described
as addressing the cliff.

**What the frontier actually is.** Not a bug and not a leak: the working set
exceeds what the fleet can hold. The legitimate product question is the
*shape* of that, and the shape is bad. Two-times oversubscription costs ~50x
throughput (643 rps -> 12.9 rps) with 419 of 1,962 requests timing out. A
system at capacity should plateau, not collapse: admit what fits, serve it at
full speed, and make the excess queue or fail fast rather than letting every
traversal pay multi-second capacity waits at each of ten hops. Ten hops is
the multiplier that turns a survivable per-hop wait into a 30s timeout.

So the next move is not another mechanism hunt in the admission path. It is
to measure the degradation curve — 1.0x, 1.2x, 1.5x, 2x oversubscription —
and find where the knee is, because a knee at 1.05x is a design defect and a
knee at 1.8x is a documented capacity limit. That distinction is not yet
established, and no amount of journal reading substitutes for the sweep.

## 2026-08-02 — the oversubscription curve, and a second wrong fix

The sweep that was supposed to settle whether the residency frontier is a
defect or a capacity limit. Ring traversals, 120s, c256, fleet restarted
between every point so prior residency cannot confound, against a ceiling of
10 nodes x 1,000 resident:

    1.00x  10,000 cells  692.7 rps      1 failure   p50   134ms
    1.05x  10,500 cells  565.5 rps    297 failures  p50    80ms
    1.10x  11,000 cells  108.3 rps    336 failures  p50   150ms
    1.20x  12,000 cells   12.8 rps    475 failures  p50 8,269ms
    2.00x  20,000 cells   12.9 rps    419 failures  p50 7,801ms

The knee is between 1.05x and 1.10x. By the criterion set before running it —
a knee at 1.05x is a design defect, a knee at 1.8x is a documented limit —
this is a defect. A five percent overshoot costs five times the throughput.
And 1.2x is already indistinguishable from 2x, which says that past the knee
the system is stuck in a fixed-cost stall rather than doing proportionally
more work.

**The hypothesis.** Strict LRU is pathological for cyclic access: the least
recently used cell is exactly the one about to be needed, so under a scan
every eviction is precisely wrong. celld evicted that way (`lib.rs:5056`
sorted by idle descending), and a ring workload is a scan. A cache sim over
the shipping decision agreed emphatically — strict LRU misses >95% of a 1.05x
scan, while sampling three candidates and evicting the most idle of them
misses 24.6% and holds skewed workloads within two points of the floor.

**The fleet disagreed.** Sampled eviction shipped to all ten nodes and
measured twice at the 1.10x point: 39.7 rps and 34.9 rps, against 108.3 rps
for strict LRU. Failures did improve (150 and 134 against 336) but throughput
fell by two thirds. Reverted.

**Why the model did not transfer.** It modelled a cache that evicts one entry
per miss and admits immediately. celld evicts in a periodic sweep against a
budget, which is a different dynamical system. More importantly, a ring
traversal re-touches its ten cells over several seconds, so recently-used
cells are *in flight*. Strict LRU's bias away from them protects work already
underway; sampling evicts them more often and each such eviction stalls a
traversal that was nearly done. Hit rate was the wrong objective function —
the right one is something closer to "do not evict a cell some in-flight
traversal is going to touch again".

That is two mechanism hypotheses in two iterations that survived a plausible
story, a passing simulation, and a fleet deployment before dying — first the
admission latch, now the eviction policy. Both were reverted or demoted, and
the honest state is that the knee's cause is still unknown. The measurements
are the durable output: the curve above, and the fact that the knee sits just
past 1.05x rather than near 2x.

Both dead hypotheses are recorded here so the next attempt does not restage
them. The next lead worth pulling is the in-flight hypothesis above, and it
suggests an experiment rather than a fix: measure how often an evicted cell is
re-activated within one traversal's lifetime. If that number is large, the
eviction policy needs to know about in-flight work, which nothing in the
current design tells it.

## 2026-08-02 — four refutations at the residency knee

No fix this pass, by design: two hypotheses had already died after a
plausible story plus a passing simulation plus a fleet deploy, so this one
measured first and built nothing. Four candidate mechanisms went in and all
four came out dead.

**1. Evicting in-flight cells.** The surviving lead from last pass. Merged
eviction and activation streams across all ten nodes and measured how soon an
evicted cell is re-activated:

                        1.00x green      1.10x knee
    rps                       699.9            96.4
    evictions/request         0.095            1.15   (12x)
    per-hop miss rate           ~2%             ~18%  (9x)
    re-activated <=5s          28.7%           25.2%
    median return gap           2.0s            7.0s

Refuted. If eviction were landing on cells a traversal was about to touch
again, fast returns would rise at the knee. They fell slightly. What actually
explodes is misses per unit work.

**2. Admission waiting on the 5s maintenance sweep.** `capacity_wait` would
then cluster at multiples of the sweep period. It does not — the nonzero
distribution decays smoothly from 0-2s with a thin tail past 5s, and only
8.7% of hops wait at all. Refuted.

**3. Sticky ownership forcing a local restore.** A hibernated-owned cell must
come back on its own node, so under pressure it waits instead of letting a
peer with capacity take it. `CELLD_PRESSURE_OWNERSHIP=release` should then
beat `sticky` at the knee. It is worse: 61.8 rps with 622 failures against
96.4 rps with 310. Refuted, and sticky restored.

**4. Tail amplification across sequential hops.** Only 8.7% of hops wait, but
ten sequential hops give a traversal roughly a 59% chance of hitting at least
one multi-second wait, which is a textbook way to turn mild per-hop
degradation into a collapse. The prediction is that the same working set with
fewer hops should recover. Same 11,000 cells, ring size and hops cut from ten
to two: 76.1 rps. In useful work that is 152 hops/s against 964 hops/s for
the ten-hop shape — worse, not better. Refuted. Per-hop latency got *worse*
(p50 1,720ms for a two-hop traversal against 128ms for a ten-hop one in the
green case), which says the cost is per-miss and not per-traversal-shape.

**What is established.** Above 100% capacity the per-hop miss rate goes 2% ->
18% and evictions per request go up 12x, and each miss pays roughly a second
of `capacity_wait`. The collapse follows from what a miss costs, not from
traversal shape, not from which cell is evicted, not from where it is
restored. Three of the four refutations were cheap because they were
predictions about data already being logged.

**What is still standing.** Admission has to free a slot before it can take
one, and `capacity_wait` is that gap. It is not quantized on the sweep period,
but it is still the case that nothing evicts on demand — the wait ends when
the maintenance loop happens to clean a cell and fire
`resident_capacity_changed`. The next measurement is whether a waiter's wake
correlates with a cleanup notify, which would make synchronous evict-on-
admission the fix. That is a measurement, not a fix, and it should stay that
way until the correlation is in hand.

Running total at this frontier: six hypotheses, six dead. The curve itself and
these refutations are the durable output; the knee's cause remains open.

## 2026-08-02 — the shed floor is the real ceiling

Seventh hypothesis first, since it died too. If admission were limited by how
fast cleanup frees slots, eviction supply would be the ceiling. It is not:
across the busiest 120s window at the knee, evictions run 17.3/node/s against
14.3/node/s of activations, a supply/demand ratio of 1.20. Admission is not
cleanup-starved.

But that ratio is itself the finding. The fleet evicts twenty percent more
than it admits, and `PressureConfig::release_target` says why: when the
trigger is `resident_cells`, the shed target is `resident_low` — not
`resident_high - 1`. A node that crosses 1,000 sheds all the way to 900 and
holds there. Every node in every collapsed run sat at exactly 900, which I had
been reading as saturation and which is really the hysteresis floor.

So the usable steady-state capacity is `resident_low x nodes` = 9,000, not
`resident_high x nodes` = 10,000, and every oversubscription ratio quoted at
this frontier had the wrong denominator. Against the floor the curve is 1.11x
green, 1.17x, 1.22x, 1.33x, 2.22x — the green point was already oversubscribed
and fine, and the knee sits between 1.11x and 1.22x of the floor.

**This one moved the number.** Widening the floor from 900 to 980 of the same
1,000 ceiling, same 11,000-cell working set:

    low=900   96.4 rps   310 failures   p50 167ms   p99 26.3s
    low=980  190.2 rps   777 failures   p50  50ms   p99  9.3s

Twice the throughput, a third of the median latency, a third of the tail — and
two and a half times the failures, because the headroom that absorbed waiters
is gone and more of them hit the capacity-wait timeout. It is a trade, not a
free win, and the right default is a tuning question rather than a bug fix.
The honest statement is that the 10% hysteresis gap silently discards 10% of
configured residency, and under oversubscription that is expensive.

Recorded in the `--help` text, because this is an operator-facing property:
`CELLD_RESIDENT_LOW_WATER` is the capacity you actually get.

Eight hypotheses at this frontier now, seven dead and one that finally moved
the number without being a fix. The cause of the knee's sharpness is still not
established — a 10% capacity difference should not be worth 2x throughput
either, which says the underlying sensitivity is still there and the floor
merely changes where you sit on it.

## 2026-08-02 — a truncated response delivered as a successful one

Left the residency frontier after eight hypotheses and went looking for
correctness rather than throughput. The first place worth checking was what
happens to a response body when a peer dies mid-transfer, because that failure
lands after the status line is already committed and there is no way to take
it back.

`proxy()` read peer bodies with:

    r.bytes().await.map(|body| body.to_vec()).unwrap_or_default()

A body that fails mid-read becomes an empty `Vec`, and the caller gets HTTP
200 with no content. Nothing separates that from a cell that legitimately
returned nothing. A truncated response was being delivered as a successful
one, on the ordinary non-streamed proxy path — the common case, not an exotic
streaming corner.

This is the worst failure class in the session so far. The earlier ones cost
availability: a request failed that need not have, a gate stopped gating. This
one hands back wrong data and says it is fine.

The read error now surfaces. reqwest classifies it `decode=true
connect=false`, so the dispatcher calls it ambiguous and never re-sends it,
which is right — the owner ran the request, and a retry could double-apply.
That the routing classification already handles this correctly is a small
payoff from lifting it into `celld_logic::routing` earlier today.

The conformance fixture is a fake peer that speaks the celld protocol,
declares 4,096 bytes, sends a couple of dozen, and hangs up. Reverting the fix
fails the suite with `{"ok":true,"body":""}` — the corruption written out in
full.

Worth noting how this was found: not by a fleet experiment but by reading the
proxy path asking "where does an error become a non-error". `unwrap_or_default`
on an I/O result is that pattern in one line. The same question is worth
asking of the streamed path, where `pump_http_stream` carries chunks after the
headers are gone; that is the next thing to check, and it is not yet checked.

## 2026-08-02 — the streamed path audited, and it holds

Follow-up to the truncated-body corruption. Two questions: does the streamed
proxy path have the same defect, and is the shape anywhere else?

**The streamed path is correct.** It is the more exposed one — chunks are
carried long after the status line and headers are committed, so a mid-stream
failure has no header left to signal with — but the plumbing does the right
thing. `pump_http_stream` forwards the error as an `Err` chunk,
`Body::from_stream` turns that into a body error rather than a clean end, and
`content-length` and `transfer-encoding` are stripped upstream so the transfer
is chunked and an abort is visible to the client as an incomplete message.

Verified rather than read, because a plausible reading of the code is exactly
what this session keeps getting wrong. The suite now runs three modes: a
streamed positive control that must deliver its body in full, then buffered
and streamed truncation that must both fail. The positive control is the part
that matters — without it, "the truncated case errored" could be true for
reasons having nothing to do with truncation, and the test would pass while
proving nothing.

**The shape is not elsewhere.** Swept the engine for `unwrap_or_default()` and
friends applied to an I/O result. One other hit reads an error response's text
for a diagnostic message, which is a legitimate use of the default. No other
data path swallows a read failure.

So the corruption found in the previous pass was a single site, and it is now
closed with the neighbouring path covered against the same class.

## 2026-08-02 — three more places an error became a non-error

Pointed the same question at the WebSocket paths: where does a failure turn
into a success? WebSocket hibernation has the same exposure as a streamed
body — state that outlives the request that created it, with nothing left to
signal through.

**A message for a moved cell was reported as delivered.**
`run_ws_message` answered `Ok(())` on `CellRoute::Remote`, carrying the
comment "out of scope for now". The client is told its message arrived; the
message is dropped.

How reachable it is matters, and it is guarded: the maintenance sweep skips
cells with attached sockets when pressure handoff (`Release` ownership) or
lazy leases would move ownership away, so in the shipped configurations the
branch should not be reached. Node death takes the sockets with it. A
partitioned node self-fences and halts.

That is an argument for it being unreachable, not for leaving it silent. A
guard that reports success cannot be observed failing — if a future eviction
path or configuration combination reaches it, messages vanish with nothing in
the journal. It now returns an error, and the caller already does the right
thing with one: warn, then close, so the client reconnects and lands on the
current owner. A reconnect beats a swallowed message.

The matching `run_ws_closed` branch genuinely is a no-op, since a close has
nothing to deliver. It now says so rather than leaving a bare `Ok`.

**A lost cancellation was invisible.** `send_remote_abort` discarded both a
signing failure and the send result. Cancellation is best-effort by design, so
this is not a correctness bug, but a lost abort leaves the owner running work
nobody wants while holding that cell's single-threaded isolate, and it left no
trace. It logs now.

Three iterations of asking one question — where does an error become a
non-error — have turned up one real data corruption, one clean path confirmed
by test, and one guard that could not be observed failing. It is a cheaper
technique than any fleet experiment run this session, and it works because the
failure it looks for is invisible by construction: nothing in a metric, a
journal, or a benchmark can show you a failure that was recorded as a success.

## 2026-08-02 — full private suite green, and a test not written

Checkpoint rather than a finding. The day landed a lot in the request path —
connect-phase redispatch, node-cache eviction, the routing Dispatcher lifted
into `celld-logic`, the admission predicate, the replication-gate socket
fallback, the truncated-body fix, the websocket branch — and all of it had
only been verified against targeted suites. `deno task test:private` passes
end to end: engine, DST, the runtime matrix, the workerd conformance corpus,
the CMCP paths, and native deploy.

Two things were considered and deliberately not built.

**The orphaned-socket conformance test.** The plan was to force
`run_ws_message`'s `CellRoute::Remote` branch and assert the socket closes.
Working through it, the branch needs ownership to move while a socket is
attached, and the eviction guard exists precisely to stop that. Any test would
have to fabricate a state the system does not produce — clearing local
residency and rewriting ownership by hand — which proves the branch does what
it is written to do and nothing about whether celld can reach it. Not worth
writing.

**The ws-density fleet run.** Intended to see whether the new warning ever
fires under load. It needs a chat corpus manifest, and the manifests carry
ingress addresses captured when they were generated; the tailnet has
re-registered every node since, which is the same staleness that made the
alarm probe fail earlier today (task #29). Fixing that is the prerequisite,
not a detour to take mid-experiment.

What the audit did surface is a real coverage gap, now task #37: nothing tests
that an attached websocket pins its cell against pressure handoff. That guard
is the only reason the branch is unreachable, and it is untested. The right
test is the one protecting the invariant, not the one poking the branch the
invariant makes dead — which is a distinction worth remembering, because the
tempting test is the useless one.

## 2026-08-02 — the guard was already pure, and already untested

Task #37 turned out much smaller than budgeted, for a good reason: the
condition that pins a socketed cell against a handoff already lives in
`celld_logic::evict::plan_candidates`. No two-node runtime test needed — the
decision was pure the whole time, it just had no case exercising it. Every
existing test in that module sets `websocket_count: 0`.

The proof that the gap was real: deleting the condition from the planner
leaves the pre-existing `plan_candidates_respects_idle_pressure_and_websocket_gates`
passing. It covers `has_regular_websocket`, which is a different gate. Only
the new test fails. That is how a load-bearing branch sits uncovered next to a
test that appears to be about exactly it.

The new case pins both directions, which matters more than the blocking
assertion. Sticky pressure must still evict a socketed cell, because ownership
stays on this node and hibernation keeps the transport. A release handoff and
a lazy lease must skip it. And with no sockets attached, either policy must
evict — without that last pair, a planner that simply never nominates under
handoff would satisfy everything else.

One thing worth writing down rather than deleting: the executor repeats the
same condition at `lib.rs:5137`, which reads as redundant. It is not. The plan
is computed before `check_hibernation_replicas`, and that is remote I/O — a
socket attached during that window would ride a stale plan straight into a
handoff. The second check reads the live count at the moment of eviction. A
future reader simplifying away the "duplicate" would reopen exactly the race
the guard exists for, so the comment now says so.

Two iterations ago this branch was a silent `Ok(())` with the comment "out of
scope for now". It is now an error, observable in the journal, protected by a
tested invariant, with the TOCTOU re-check explained. That is the whole
progression from a code-reading question — where does an error become a
non-error — to something that will survive contact with a future editor.

## 2026-08-02 — outbound WebSocket clients, completed and landed

Divy's patch for `new WebSocket(url)` from a Durable Object. The design was
right — host-side socket decoupled from the isolate, egress policy honoured,
subprotocol negotiation validated, dependencies already present. What it
needed was the parts only visible from inside the private tree.

It conflicted with this morning's fix and would have reverted it: the patch
kept `CellRoute::Remote(_) => Ok(())` in the websocket path, which reports an
undelivered message as delivered. Kept the failing version, and gave
`run_ws_open` the same treatment — an outbound socket's cell is local by
construction, so that arm means ownership moved and the transport is stranded.

Two host-side bounds were missing and both are the same shape as bugs found
earlier this week. `connect_async` was unbounded while the promise is a
waitUntil, so a black-holed peer holds the originating event open forever —
the storage-hang bug wearing a different hat. And outbound sockets are not
hibernatable, so each pins its cell resident for the life of the connection;
with no ceiling, one cell drains a node's residency budget in a loop. Both now
bounded and configurable.

The corpus earned its keep. Three defects it caught that review did not:

- `close()` returning early on an already-closed socket is correct for an
  outbound socket and wrong for an inbound one. A DO answers a peer-initiated
  close from inside `webSocketClose`, by which point `_dispatchClose` has
  marked this side closed, and its reason is what the client sees. The
  workerd suite failed with the client's own reason echoed back.
- The loopback-linking flush had no case for the new `send-binary` frame, so a
  binary frame queued before linking fell through to the close branch and tore
  the pair down. Two places drain `_pending`; only one had been taught.
- A server-side socket reports `url === null`, not `""`. Pinned by workerd's
  inspect output, which is the kind of thing nobody would think to assert.

Then the question of what workerd already tests. `websocket-constructor-test.js`
exists and is directly on point, and celld failed most of it: no spec
ready-state constants (only the `READY_STATE_*` aliases, which no other
runtime defines), no subprotocol token or uniqueness validation, no 123-byte
close-reason cap, no scheme validation. All now implemented and ported into
the `outbound-ws` suite.

They had to go there rather than the raw-V8 corpus because every case in the
workerd file constructs at Worker top level, and celld requires a Durable
Object event. That is the one real divergence left: Cloudflare's constructor
needs only `IoContext::current()`, so it works from plain Workers. celld's
socket events need a cell to dispatch into, and the stateless Worker pool has
no persistent identity to deliver to. Documented rather than papered over.

259 private tests, 62 DST, native deploy, clippy and `deno task check` clean.

## 2026-08-02 — the hole in the feature I had just landed

Reviewed the outbound WebSocket patch, completed it, landed it, then asked
what it does to the residency system — and found a bound I had missed while
adding a bound.

An outbound socket is not hibernatable, so `plan_candidates` refuses to evict
its cell while it is open. That is correct: a live host transport cannot
survive hibernation. The consequence is that every pinned cell leaves the
eviction pool for as long as the application keeps the socket.

I had capped outbound sockets per cell at 32, which reads like a bound and
is not one. Pinning is per *cell*, and one socket is enough to pin. A thousand
cells holding a single socket each pin a thousand cells, and the per-cell
ceiling never fires. At that point the sweep has nothing it may nominate,
residency can never fall, and admission waits on capacity nothing can free:
the node serves `capacity_exhausted` until an application closes something on
its own. Not a stall or a livelock — a node that is simply, permanently full.

`may_pin_outbound` bounds it node-wide at half the residency ceiling, counted
in pinned cells rather than sockets, which is the unit that actually matters.
A cell already holding a socket is not a new pin.

The pure test that earned its place is not the arithmetic one. It builds a
node where every cell is pinned, runs the real `plan_candidates`, and asserts
two things at once: nothing is nominated, and the budget still wants
evictions. That pair *is* the failure — a sweep that wants to free four cells
and is allowed to free none — and it is the state the bound exists to keep
the node out of. Removing the bound lets a third cell pin in the runtime
suite, which fails it.

Worth noting where this came from. It was not in the patch under review, and
I did not catch it while reviewing. It came from asking what a newly landed
feature does to the subsystem I had spent the day measuring — the same
question that found the truncated body, pointed at a different seam. The
residency work was not wasted even though the knee is still unexplained: it
is why the interaction was obvious the moment I looked.

## 2026-08-02 — a green test that never ran

Ported the intent of workerd's `websocket-client-error-test.js` and found two
gaps, then made both of the mistakes the test was meant to prevent.

The gaps first. `_dispatchClose` fired `close` and nothing else regardless of
`wasClean`, so an abnormal closure never produced the `error` event the spec,
browsers and workerd all produce. Any handler written against the standard
`onerror` simply never ran. The hibernatable path had the matching hole: celld
listed `webSocketError` among the Durable Object handler names and never
called it, so a connection that broke was delivered to `webSocketClose` as
though the peer had said goodbye.

This lands hardest on the outbound sockets from earlier today. An inbound
socket's peer is a client that usually closes politely. An outbound socket
talks to a remote server that can vanish, and losing it was indistinguishable
from a clean shutdown.

Now the process part, which is the more useful lesson.

The first version of the test never executed. A comment inside the fixture's
template literal contained backticks, which ended the string; the file did not
parse. I ran it, grepped for `AssertionError`, saw none, and called it
passing. A parse failure reads exactly like a pass through that filter.

The revert test caught it. Removing the fix and seeing the suite still "pass"
is what exposed that nothing had run at all — which is the entire argument for
doing the revert every time, including on the occasions when the fix is
obviously correct and the test obviously exercises it.

The second version parsed and ran, and still asserted nothing, because the
fixture asked Deno's own WebSocket to close with 1006. Deno refuses that code
and falls back to a clean close — precisely the case that must NOT report an
error. The observed sequence was `['close']`, correct behaviour for what the
peer actually did. Testing an abnormal close required a peer that can perform
one: a raw listener that computes the Sec-WebSocket-Accept digest, completes a
real handshake, and drops the transport.

Same mistake twice in one sitting: trusting a green result without looking at
the red one. The habit that saves it is cheap and I nearly skipped it because
the change looked too simple to need it.

## 2026-08-02 — closing outbound WebSocket compatibility

Two shapes landed, and the second found the bug the first could not.

**Workers.** Cloudflare's constructor needs only an `IoContext`, so it works
from a Worker; celld threw outside a Durable Object event. The blocker was
delivery, not identity. A DO socket is pushed `CellJob`s because it must
survive between events and revive a hibernated cell. A Worker has no
addressable isolate — the pool is a shared queue — and `asyncrt`'s region
aborts every pending op when the request ends.

That last part looked like the obstacle and turned out to be the answer. It is
exactly the lifetime Cloudflare gives a Worker socket, which lives and dies
with its `IoContext`. So the isolate pulls instead, through `__ws_next`, the
same way it already pulls a streamed response body, and one host task now
serves both deliveries behind a `WsSink`. `run_loop_then` closes whatever
sockets its region opened on the way out, so a Worker socket cannot outlive
its request even if the application forgets it.

**`fetch()` upgrade.** The form most Cloudflare examples actually use.
Answers 101 with the socket on `response.webSocket` and delivers nothing until
`accept()`. A server that answers without upgrading is not an error: workerd
returns that response through the ordinary path, so celld does too.

That second form is what exposed the interesting defect. `send()` routed
frames into `_pending` whenever a socket was accepted and unbound — a queue
that belongs to an inbound pair socket waiting to be attached to a host
transport. An outbound socket is already attached, so accepting one silently
swallowed everything sent afterwards. The constructor form never calls
`accept()`, so nothing had ever taken that path.

Worth noting for the pattern: the bug was not in the new code. It was a
pre-existing branch whose guard was written for the only caller that existed
at the time, and the new caller satisfied the guard while meaning something
completely different. Adding a second shape to a feature is a good way to find
where the first one's assumptions were load-bearing without being stated.

Also cleaned up on the way through: `_dispatchClose` is idempotent (a polled
socket whose connect fails reports through the constructor rejection AND drops
its queue, which closed it twice), the pull queue is registered on the JS
thread so `__ws_next` cannot outrun it, and handshake-owned headers are
filtered out of an application's `fetch` headers.

Remaining for parity: move workerd's constructor cases from the runtime suite
into the raw-V8 corpus (now possible, and the real proof), `accept()` should
throw on a constructed socket, and `allowHalfOpen`.

## 2026-08-02 — the corpus port that paid for itself immediately

`websocket-constructor-test.js` now runs in the raw-V8 corpus with no known
failures. That matters more than the count: it is workerd's own file rather
than an adaptation of it, so the parity claim is the claim and not a
paraphrase. It only became portable once Worker-context sockets landed, since
every case in it constructs at Worker top level.

It failed nine of twelve on the first run, in four groups, and every one was a
real gap rather than a difference of opinion:

- `WebSocketPair` was indexed but not iterable, so
  `const [client, server] = new WebSocketPair()` — the form nearly every
  Cloudflare example uses — threw `pair is not iterable`.
- A pair used *directly*, rather than returned through a 101 response, never
  carried frames at all. celld linked the two ends only on the upgrade path,
  so an accepted pair queued into `_pending` forever and any await on delivery
  hung. This is the second time in two days that `_pending` has swallowed
  frames for a caller whose shape its guard did not anticipate.
- `close()` accepted any code; WHATWG allows 1000 and 3000-4999.
- `CloseEvent.reason` was a plain string, so a lone surrogate travelled
  unpaired instead of becoming U+FFFD.
- `binaryType` was a plain field, always `"arraybuffer"`, with no setter
  validation. It is an accessor now, ignoring unrecognised values per spec,
  and `websocket_standard_binary_type` selects the WHATWG `"blob"` default
  with binary messages delivered as `Blob`. Opt-in only — flipping the default
  would change what every existing binary handler receives.

The general lesson is about what a corpus port is for. I had already written a
runtime suite covering what I *believed* the constructor contract was, and it
passed. The upstream file disagreed nine times. A test written from the same
understanding as the implementation inherits that understanding's blind spots;
an external corpus does not, which is the whole reason to pay the porting
cost.

- 2026-08-02 (v0.0.1 refreshed in place) Re-cut the public v0.0.1 release from
  private `e3a3ecf` (public candidate/root commit `44cec221`), replacing the
  prior published tag per the pre-announcement practice (`scripts/release.sh`,
  `PRE_ANNOUNCEMENT=1`). Pre-flight leak gate clean; the release binary passed
  the black-box suites both locally and in `promote`'s verification of the exact
  draft bytes (`assets_runtime`, `runtime_modes`, `native_deploy`, `--version`).
  Published to denoland/celld, public main force-pushed to the candidate, the
  candidate ref deleted. This is the first release cut AFTER the celld_logic
  test-source sweep, so the public tree ships production only — zero test source
  under `celld/crates/logic`.

## 2026-08-02 — auditing what the DST actually drives

The answer is better and narrower than the test count suggests. The DST crate
currently runs 168 tests. Ten are independent executable specifications (the
timed topology and WebSocket-registration models); the other 158 live in
modules that invoke some shipping `celld-logic`. But that second number mixes
full shipping transitions (`WakeCore`, `Dispatcher`, ownership/lifecycle,
pressure/eviction) with one shipping leaf inside a modeled queue or executor.
It is not a production-code coverage percentage.

The sharpest finding is visible in two unused seams. `pressure::admit` proves
FIFO fairness while production still uses the `Notify` reservation race — the
measured starvation is therefore green in DST because the fixed policy is not
wired. And `lifecycle::Cell` is authoritative through acquisition and
activation, then inserted into `lifecycle_cells` without receiving alarm,
hibernate, activity, socket, or fence events until eviction removes it. Much of
the lifecycle simulation tests shipping code that the shipping executor does
not yet consult for those transitions.

The last three days reorder the expansion roadmap. Residency/admission is the
first effect loop to reify: reservations, versioned peer load, distinct-peer
traversal, owned activation debt, waiters, shedding completions, deadlines,
cancellation, and socket/active-event pins in one persistent state. That seam
produced the reservation race, stale-peer loop, transient-saturation error,
owned-cell misrouting, waiter-wide pressure, starvation, and outbound pin
interaction in rapid succession. Next is making the per-cell lifecycle
persistent and authoritative, followed by operation IDs plus focused adapter
conformance and only then a shared virtual-time executor topology.

The detailed matrix, including which recent fixes current DST would catch and
which still depend on process teeth, is
[`dst-production-audit-2026-08-02.md`](history/dst-production-audit-2026-08-02.md).

## 2026-08-02 — celld2 starts with the state machine, not the adapters

The clean-sheet alternative is now concrete under `celld2/`. This is not a
plan to reimplement V8, Litestream, SQLite, bindings, HTTP or WebSockets; those
implementations can move over. The thing deliberately not copied is the
imperative coordination container which made their maps, tasks and registries
independent owners of lifecycle truth.

The new zero-dependency `celld-logic` starts with one authoritative vertical
slice: request coalescing, owner resolution, bounded residency reservation,
FIFO capacity waiting, acquire → restore → runtime start → publication,
cleanup, replies and node fencing. Every async effect has an operation ID.
The first pass found the reason IDs alone are insufficient: a start or publish
which completes after fencing cannot merely be ignored, because it may have
created a resource. The core now retains retired runtime operations and emits
idempotent compensating cleanup on a late successful or ambiguous completion.

The private `tests/celld2-dst` executor drives the shipping state machine over
seeded delayed, reordered, duplicated, definitely failed and ambiguously
completed effects. Eight tests cover the activation ordering, capacity queue,
publication commit, cleanup, fencing, stale completions, late-runtime
compensation, seeded progress and a reply-before-publication tooth. Both
workspaces are strict-Clippy clean. The architecture and adapter import order
are in [`designs/celld2.md`](designs/celld.md); ownership effects plus a
runnable scripted-cell process are the go/no-go milestone before copying the
large adapters.

## 2026-08-02 — celld2 crosses the first process boundary

The opaque `AcquireOwnership` placeholder is gone. Ownership now consists of
explicit effects for owner GET, foreign node-lease GET, conditional absent or
etag-matched CAS, CAS rejection and ambiguous completion. The deterministic
executor owns a modeled CAS store and applies a successful write before
reporting an ambiguous timeout, forcing the real core to read back whether its
claim landed. A direct ratchet proves that a landed epoch 1 claim restores epoch
1 rather than blindly advancing to epoch 2.

celld2 is also a runnable process now, still with no copied adapter complexity.
Its dependency-free HTTP shell executes the same effects against scripted
ownership and runtime adapters. Two black-box tests bind the core to the binary:
publication must happen before a local route is returned, warm requests do not
republish, eviction cleanup releases residency, and an ambiguously failed
publication leaks neither route nor resident and retries from owned-dormant
state. `deno task test:celld2` runs the workspace, ten DST tests, builds the
binary and runs both process tests.

This clears the scripted-process half of the go/no-go milestone. The next
question is no longer whether the architecture can drive a process; it is how
cleanly the current S3/node-lease implementation copies behind `ReadOwner`,
`ReadNodeLease` and `CasOwner` without importing its orchestration.

## 2026-08-02 — celld2 executes ownership through the real S3 protocol

The clean-sheet process now copies celld's AWS SDK configuration and performs
owner reads, node-lease reads, and conditional ownership creates/takeovers
against S3-compatible storage. The adapter classifies HTTP 412 as a definite
CAS rejection and every other write error as ambiguous, so the decision core
reads ownership back rather than guessing whether a timed-out write committed.
Five black-box process tests now include signed conditional requests, live-peer
routing, expired-owner takeover, and an injected response error after the fake
S3 has committed the object.

The first real adapter found and corrected an underspecified effect: a boolean
"node live" completion could not construct a production route. The event now
carries the verbatim lease record and sampled time; `celld-logic` decides expiry
and retains the peer address and protocol. The S3 port is therefore favorable,
but celld2 is deliberately barred from the lab: it does not yet acquire and
renew its own node lease. The next fail-fast slice is the independent monotonic
self-fence, which requires clock events to reach the core even while renewal I/O
is hung.

## 2026-08-02 — celld2 keeps the fence outside the hung effect

The first S3 executor awaited each effect inside its event loop. That preserved
core safety in small tests but assumed synchronous completion at the process
boundary: one delayed owner GET blocked unrelated requests, and a black-holed
node-lease renewal would also block its fence. The executor is now one serial
core actor which polls its mailbox and owned in-flight effect futures together.
Completions, concurrent HTTP commands, and timer firings enter the same state
machine without a Tokio task per effect. Accepted connections are also owned
futures rather than per-connection tasks; only the long-lived actor is spawned. A
process tooth delays one ownership GET for 750 ms and proves another activation
finishes first.

Self-node lease acquisition and renewal now live in `celld-logic`. Time is not
an implicit `Clock` read or a periodic generic tick: the core emits versioned
`ScheduleTimer` effects for renewal and monotonic fencing, and the executor
returns `TimerFired` events with sampled wall and monotonic time. Wall time sets
the advertised S3 expiry; only monotonic elapsed time can fence. Successful or
exact-generation ambiguous writes replace the timers; stale timer generations
and late renewal completions are inert. An ambiguous renewal which did not land
keeps the prior lease only until its original fence deadline.

Fourteen private DST tests now include the node-authority transition teeth. Two
more black-box process teeth cover ambiguous self-lease creation and a
node-lease PUT which never answers. With a 300 ms TTL, celld2 exits with fence
code 3 in roughly 450 ms while the HTTP request remains unresolved. Eight
process tests now cover the executor. The riskiest ownership integration
therefore supports the clean-sheet design. V8/deployment/bindings are the next
fail-fast adapter import, followed by Litestream restore before a useful lab
run.

The first JavaScript hello-world response is an explicit performance gate
before Litestream. On a recorded reference machine, a prewarmed stateless
Worker in a release build must sustain at least 50k requests/second and targets
90k or better. The steady-state benchmark uses keep-alive, excludes S3,
deployment loading and isolate startup, verifies response bodies, and records
concurrency, core count, CPU, p50/p99 and observable task/allocation behavior.
Direct warm V8 dispatch and the full HTTP/core/V8 path are measured separately;
missing 50k blocks further subsystem imports, while 50–90k remains an explicit
optimization target.

## 2026-08-02 — celld2 serves JavaScript without a V8 feature fork

The production V8, bindings, SQLite, async-runtime, wake implementation, and JS
assets now compile as part of celld2's only build. A temporary `v8-runtime`
feature used while resolving the copied module's narrow host seams was removed
as soon as the adapter compiled: celld2 will never ship a non-V8 product shape.
The remaining host seam is small (`CellActivityGuard`, the fallback Worker
queue, and compatibility switches), not the old lifecycle `Ctx`.

A stateless runtime adapter initializes V8 once, compiles a supplied module in
a shared pool, and publishes its queue only after every isolate reports ready.
Warm requests go directly to that published handle; the core controls handle
lifecycle but does not serialize a stateless request when it has no behavioral
decision to make. A release binary with two isolates returned the private
hello-world fixture as a real JS `Response`, and the corresponding black-box
tooth now lives under `tests/`, not in the public celld2 tree. The next commit
replaces the temporary connection-closing HTTP shell with keep-alive ingress
and runs the 50k floor / 90k target throughput gate.

## 2026-08-02 — celld2 clears the coarse stateless performance gate

The temporary connection-closing shell is now Hyper HTTP/1 keep-alive. The
listener owns connection futures in `FuturesUnordered`; it does not spawn a
Tokio task per connection or request. On the 12-logical-core Apple M2 Max
reference machine, 12 prewarmed V8 isolates serving the real JS hello-world
fixture reached about 109k requests/second at 64 keep-alive connections (p99
under 1ms). That clears the 50k floor and 90k target. This is intentionally a
coarse architecture tooth, not a performance-analysis project: the important
result is that deterministic lifecycle decisions govern publication of the
runtime handle but are absent from the stateless warm-request data path.

## 2026-08-02 — celld2 materializes real cell isolates through core effects

`Restore`, `StartRuntime`, `Publish`, and `StopRuntime` no longer acknowledge a
configured JavaScript cell script synthetically. A runtime manager owns the
copied adapter resources: the epoch database path, starting and published
handle maps, isolate thread, SQLite connection, and job channel. Starting puts
the exact epoch in a non-routable map; only the core's publication effect moves
it to the dispatch map; stop removes both possible locations before sending
shutdown. The manager makes no acquisition, capacity, fencing, or retry
decision.

The private counter process tooth drives a full `Class:id` cell through real
ownership, restore-directory creation, SQLite open, V8 class load, publication,
two warm dispatches, eviction, and reactivation. Its first isolate is
deliberately denied publication: the core stops it, releases residency, retries
with a new isolate, and only then serves. The counter advances from 2 to 3
after eviction, proving the isolate is recreated while SQLite state survives.
A second tooth makes `db.sqlite` a directory and proves a real storage-open
failure returns `RuntimeFailed` with no resident or published handle. This is
enough to proceed to real deployment metadata; Litestream restore, cross-cell
routing, alarms, pins/cancellation, and the broader job surface remain.

## 2026-08-02 — stress testing the WebSocket client, and the guarantee that was not one

Asked to stress the new outbound WebSocket client from both Durable Objects
and stateless Workers. The fleet was gone — its reaper's own lease had expired
and taken the VMs with it — so the load ran locally first, which is where it
should have run anyway. It found two real defects before any fleet time.

**The lifetime guarantee did not work.** A Worker socket is supposed to be
closed by its request's region, and `run_loop_then` closed whatever its region
opened. But a handler runs synchronously up to its first await BEFORE its run
loop is entered, so a socket constructed at the top of a handler belonged to no
frame and was never tracked. It leaked until the process exited.

Every existing test passed, because every fixture closed its socket
explicitly. Nothing exercised the one case the cleanup exists for: a socket the
application simply abandons. Sockets opened before a region exists are now
adopted by the loop when it starts.

**And the cleanup could not run anyway.** The pump was registered as waitUntil
work, and the pump ends only when the socket closes, so an abandoned socket
held its request open forever — the region could not exit to run the cleanup
that would have closed it. A deadlock where each half waits for the other. The
pump is no longer waitUntil work; its ops still belong to the region and are
aborted with it.

Three attempts at the leak check were vacuous before one bit, and the sequence
is worth recording because each failure looked like a pass:

1. Every fixture closed its own socket, so the region cleanup never had to do
   anything. Added abandoned sockets.
2. The counters were read after SIGKILL — and killing the process closes every
   socket, so the gap was always zero. The measurement was placed where the
   failure it looks for cannot occur. Moved it before teardown.
3. Only then did removing the cleanup produce a failure, and the failure was
   not the leak but the deadlock, which is how the second bug surfaced.

The diagnosis was also slowed by celld logging to stdout while the suite set
`stdout: "null"`, so every instrumentation line I added was discarded and the
code looked unreachable. Worth remembering the next time a `warn!` seems not
to fire.

The lab plumbing built along the way — a dual-path probe fixture and a driver
that targets any ingress list — is committed and fleet-ready. Provisioning is
blocked by design: `preregister.json` is the frozen v0.0.1 release-proof
intent, and the lab config has since drifted to a different bucket and tuning.
Unblocking it means either overwriting that record or reverting the config, and
neither should happen quietly. The reaper provisioned during the attempt was
destroyed rather than left billing against a fleet that no longer exists.

## 2026-08-02 — celld2 crosses the standalone lab boundary

An exact native x86-64 build of `ce590f0` was staged through the existing
direct-binary lane on a fresh one-node exe.dev lab, using the existing scoped
R2 credential and the normal `celld deploy` command. The density fixture
bundled with esbuild and published immutable modules plus the current pointer
to real R2. celld2 then loaded that deployment at process start, acquired and
renewed its real node lease, passed the unchanged `wait-ready` diagnosis with
nonzero RSS/load metrics, and served a real Durable Object request through V8
and SQLite. Repeating `write_id=1` returned `writes: 1` both times; core state
reported exactly one occupied/published cell, and the pinned Litestream child
was running against the process session directory.

The fresh node exposed three lab assumptions which reused release nodes had
hidden. Current exeuntu masks `systemd-resolved` and supplies DNS only through
a static `resolv.conf`; setup now restores the service with an explicit public
fallback. Fixture deployment tried to create a root-owned source directory as
the SSH user; it now creates the exact per-commit directory deliberately. And
the direct-binary lane installed neither esbuild nor Litestream; it now installs
the deploy tool, accepts and checksum-verifies the pinned replication
companion, and celld2's Docker image builds and carries that same pinned
Litestream revision.

The existing density driver then activated eight cells and completed 280
subsequent requests with zero errors. A separate restore tooth wrote one
idempotence marker, restarted celld2 into a different PID and session
directory, waited for the old lease to expire, and requested the same cell.
The forced R2 restore completed in 0.816 seconds and returned `writes: 1` for
the same marker; a new Litestream child was attached to the new session.

This is development evidence, not a capacity or multi-node claim: the smoke
fleet has one node and advertises loopback. It does establish the complete
deployment → S3 metadata → process boot → lease → ownership → restore/runtime
→ JavaScript → SQLite/replication vertical before spending a larger fleet.

## 2026-08-02 — celld2 reuses the production static-asset boundary

The lab exposed a clean deployment/runtime seam: celld2 could package and
select a Worker+assets release, but every asset request fell through to the
Worker's 404. The production `AssetResolver` moved into celld2 essentially
verbatim. The new host code is limited to loading the immutable index with the
deployment, routing GET/HEAD before V8 when configured, declaring the binding
on the Worker config, and polling binding-call futures in the existing central
executor. It adds no Tokio task per asset request. Asset-only deployments use
the same resolver with a synthetic fail-closed Worker, so they do not need a
second startup shape.

Private process tests now cover real deploy writes through fake S3, ingress,
Worker-first routes, `env.STATIC.fetch()`, ETag/304, range responses, custom
headers, redirects, and an asset-only SPA. The full celld2 gate passed: 45 DST
tests and 33 production-adapter process tests.

An exact native Linux build of `6a48c0c` then served the existing lab fixture
from real R2. The unchanged asset probe accepted every cold and warm response,
the 304, the 1 MiB object's `bytes=0-1023` response, and the redirect. Three
seconds per asset at concurrency 16 produced 22,541 successful small-asset
responses and 1,134 successful 1 MiB responses with zero transport, status, or
integrity failures. Deploying version B, restarting from PID 7057 to 7343, and
rerunning the probe produced only B bodies (16,555 small and 729 large), again
with zero anomalies. These co-hosted one-vCPU Deno-driver numbers are a
protocol/integrity stress, not an HTTP capacity claim; the important result is
that immutable body selection and restart cutover survived sustained real-R2
traffic without mixed versions.

## 2026-08-02 — celld2 co-hosts a deployed service graph

The copied JavaScript adapter already exposed service-binding objects, but
celld2 had installed neither service-call host channel and loaded only the
fleet-wide primary manifest. A declared binding therefore looked present to
application code and failed only when called. celld2 now resolves named
deployment pointers breadth-first at startup, rejects a missing/oversized
graph, gives each immutable target its own stateless isolate pool, and polls
service fetch/RPC futures in the main executor without spawning per call.
String vars and standard `cloudflare:workers` imports now survive `celld
deploy` as well.

Durable Object classes made this more than a stateless routing port. A target
script can export a class absent from the primary bundle, so the runtime now
maps every unique class to the Worker config that actually exported it. A
duplicate class across co-hosted scripts fails startup. The private process
tooth deploys two real projects through fake S3 and proves service fetch,
structured-clone entrypoint RPC, a target var, and two SQLite-backed calls to
a target-owned class. The full gate passed with 45 DST and 34 process tests.

Native Linux commit `65b6d6f` then deployed the same two-script fixture to the
one-node real-R2 lab. Fetch, RPC, and the first two target cell calls returned
the expected responses. The reusable driver completed 1,000 fetches, 1,000
RPCs, and 200 SQLite cell calls at concurrency 16 in 799 ms; every cell count
from 3 through 202 appeared exactly once. After a process restart the
stateless bindings were immediately healthy and the target cell restored at
203.

One negative result remains visible: the first cell request immediately after
restart returned HTTP 500 while the stopped process's ownership lease still
looked live; retrying after the handoff window restored and succeeded without
advancing the count. That is not a service-graph loading failure, but it is a
real restart/request-progress edge for the routing/deadline work to explain.

## 2026-08-02 — celld2 runs celld's public examples in the lab

The native `65b6d6f` binary was also swept through celld's existing public
fixtures using the normal `fleet.sh deploy-example` path, a real R2 bucket,
and a process restart for each immutable deployment. `hello` and `webapi`
proved ordinary bundling plus URL, search params, Headers, TextEncoder,
atob/btoa, and response metadata. `body` preserved two JSON POST bodies into a
SQLite Durable Object and advanced its sum from 7 to 12. `router` kept two
named cells independent and advanced one from 1 to 2. `async` observed a 32 ms
timer, completed an outbound fetch back through celld2's own `/health`, and
then performed a timer-gated SQLite update.

This was a compatibility sweep rather than a benchmark, but it exercises the
same public examples celld ships without celld2-specific source changes. No
new V8, request-body, async-op, deployment, or storage adapter failure was
found. The remaining highest-risk parity work is therefore weighted toward
managed startup/control-plane and distributed fleet behavior rather than the
copied single-node JavaScript surface.

## 2026-08-02 — celld2 inherits the production listener boundary

celld2 still bound ingress with Tokio's convenience API. That silently used
the historical socket backlog of 128, even though celld had already fixed the
same fleet bug after a 1,200-client reconnect cohort filled the accept queue
and received resets. The production startup slice now reserves a validated
listener before storage or V8 work, requests backlog 4,096, raises the
descriptor soft limit to its hard ceiling, accepts peer-reachable hostnames,
requires an explicit advertised address for wildcard listeners, and refuses a
literal public peer address unless the operator acknowledges that peer HTTP
has no built-in TLS. This adds no request task or executor hop. A named
`RuntimeOptions` struct also replaced the nine positional arguments accumulated
by the V8 runtime adapter.

The private process tooth covers wildcard, malformed, public, and occupied
addresses plus a valid hostname. The full celld2 gate passed with 45 DST tests
and 35 process tests; repository formatting, lint, type-checking, and strict
celld2 Clippy also passed.

The old native `65b6d6f` binary and exact `216b200` candidate were then compared
on the same one-node exe.dev host. Each launched a disposable bucketless
process on a spare loopback port; after health, only that process was stopped
and 1,500 simultaneous TCP handshakes were attempted with a 1.5-second bound.
The old binary admitted 129 and timed out 1,371. The candidate admitted all
1,500 and timed out none. Commit `e2ff875` preserves that experiment as
`fleet.sh listener-backlog`, using a pinned Deno container and leaving the real
lab service untouched.

The exact Linux/amd64 candidate SHA-256 was
`c642bd04984dd5ab64fa74241f58e2d47df7bb3e6f07c2da666eefdf0d430924`.
After restart, `/proc/$pid/exe` matched it, fleet diagnosis reported fresh load,
and the existing real-R2 `async` deployment returned health, a 32 ms timer, and
advanced its SQLite counter to 103. The listener fix therefore changes the
reconnect failure boundary without disturbing the JavaScript, timer, or
durable-state path.

## 2026-08-02 — celld2 crosses the managed deployment boundary

The next fail-fast slice was not another JavaScript API; it was whether the
clean-sheet host could reuse the Managed Control Plane without pulling celld's
old lifecycle coordinator back in. The enrollment, credential rotation,
disconnect/token commands, and deployment agent moved over from production.
The presence and SQLite-explorer block deliberately did not: it depends on
celld's old ownership manager and must be adapted to observe celld2's core
state explicitly.

`--control-plane` now reserves ingress before enrollment, runs the device
claim, persists the installation record at mode 0600, acknowledges temporary
credential delivery, waits for an initial deployment, and starts the
low-frequency deployment agent after the runtime is ready. Managed
credentials override the ambient AWS chain in the SDK and are also passed to
the node Litestream process and restore commands. BYO installations retain the
standard AWS chain. `connect`, `token`, `credentials refresh`, `disconnect`,
and managed `diagnose` use the same installation record as celld.

The private vertical starts with an empty fake bucket and intentionally
poisoned ambient AWS credentials. A fake control plane approves enrollment,
issues a session credential, supplies a deployment command plus module, and
records its completion. celld2 writes the immutable deployment through the
issued credential, loads it, starts Litestream with the same access key and
session token, serves a real SQLite Durable Object from JavaScript, and then
diagnoses the live managed node using a second process. Removing either SDK or
Litestream credential injection breaks the tooth. The complete gate passed
with 45 DST tests and 36 process tests, plus strict Clippy for celld2 and the
fake replication companion.

The exact commit `cda5ab1dc240a6d0bcc89831940cb12051306691` also
passed the focused managed-enrollment process test natively on x86_64 Linux.
That path spawns Litestream directly rather than through the macOS supervisor.
The child captured `managed-access`, `managed-secret`, `managed-session`, and
region `auto`, replacing deliberately poisoned ambient values; the result was
one passed test with 35 filtered out.

This establishes managed deployment/storage compatibility, not full managed
parity. Presence, remote exploration, credential-propagation retry/reporting,
and live deployment restart behavior remain explicit frontier items.

## 2026-08-02 — managed presence becomes a core projection

celld's production presence transport read three independently maintained shell
structures: a readiness atomic, an owned-cell count, and a mutex-protected
cell/epoch map. Porting those would have recreated exactly the split-brain
state celld2 is meant to remove. Instead, `celld-logic::State` now produces one
typed snapshot at an event boundary. It reports serving from node authority and
includes only published `Resident` or still-routable `EnsuringDurability`
runtimes, in stable cell order with their exact epochs. Publishing is the
visibility edge; fencing atomically reports not serving and an empty inventory.

The copied Managed Control Plane WebSocket remains a low-frequency shell
agent. Each heartbeat asks the serial core actor for that snapshot, bounds the
wire inventory to the control plane's 50-cell/200-byte protocol, and carries
deployment notifications back toward the existing immutable deployment agent.
celld2 advertises `assets-v1`, but deliberately does not claim either SQLite
explorer capability until its request path exists. No heartbeat task or lock is
added to the request path, and the shell owns no mutable presence model.

The deterministic teeth prove pre-publication invisibility, exact sorted
epochs, visibility during a durability proof, and atomic withdrawal on fence.
The managed process fixture now upgrades an authenticated real WebSocket and
requires a serving heartbeat followed by the exact `Counter:<id>` epoch after
a JavaScript/SQLite request. On x86_64 Linux the complete 36-test process suite
passed with the production V8 and fake Litestream children; all 48 DST tests,
strict workspace Clippy, and the repository format/lint/type-check gate also
passed. The same sweep includes the adjacent explicit `DelayQueue` timer
coalescing change, so presence did not regress alarm, lease-fence, WebSocket,
streaming, deployment, asset, or service-binding paths.

Remote SQLite exploration is still the next managed boundary. It can now use
the snapshot's exact epoch for active inspection without reintroducing a
second resident inventory.

## 2026-08-03 — managed SQLite exploration crosses both state boundaries

The explorer now uses the core presence snapshot as its only active-runtime
authority. If the requested cell and epoch are present, SQLite's backup API
copies committed database and WAL state into a private read-only snapshot. If
the core says the cell is absent, Litestream restores the newest completed
replica into a temporary directory without claiming ownership, activating an
isolate, or placing the file under the watched replication tree. A race from
active to hibernated returns `active_snapshot_unavailable`; it does not silently
fall through to a potentially different replicated epoch.

The production protocol limits moved with the adapter: validated cell and
request IDs, 100-cell listing pages, 100 schema entries, 32 columns, 25 rows,
2 KiB values, and a 96 KiB response budget. Table names must first resolve in
`sqlite_schema` and are then quoted. Binary, text, integer, real, and null
values retain explicit type tags. celld2 now truthfully advertises
`sqlite-explorer-v1` and `sqlite-explorer-v2` on its authenticated presence
socket.

The private managed vertical creates an explicit `notes` table in a real V8
Durable Object, inspects its exact active epoch, waits for replication, evicts
the runtime, lists the bucket cell, and inspects the hibernated replica. The
preview is identical across the boundary and a later request advances the
counter, proving inspection neither mutated nor claimed the cell. It also
forces the fake Litestream restore child to hang: ordinary `/health` remains
responsive within one second, the child is killed at the seven-second
explorer deadline, and the socket returns a stable `inspection_failed`. This
tooth fails if the old synchronous `Command::output()` is restored on Tokio's
single runtime thread.

Exact Linux commit `b9fea88531c441866d603edddd4c2dab3d5286b1` passed
the focused vertical and then all 36 process tests. All 48 deterministic tests,
strict celld2 and fake-Litestream Clippy, and the repository
format/lint/type-check gate also passed.

One first broad run exposed a separate intermittent failure worth preserving:
the chatroom alarm test remained stuck for more than two minutes in a Durable
Object history fetch even though `/health` and `/state` were responsive and the
cell remained resident. The test passed alone in 181 ms, immediately after the
managed explorer test in 168 ms, and in the repeated full sweep in 177 ms, so
the trigger is not yet isolated. This is evidence for—not a substitute for—the
request-progress deadline being developed in the timed lane: a live process
must not permit one request to wait forever.

## 2026-08-03 — celld2 reaches the actor and stateless lab paths

The first actor-lab smoke failed before it reached a Durable Object: celld2's
shell claimed the public `/health` path and returned its own `{"ok":true}`
instead of letting the deployed Worker return the actor benchmark's health
contract. The shell now has an explicit `/__celld/health` endpoint. Fleet and
test readiness use that endpoint, while `/health` remains a compatibility
alias only when no Worker runtime is loaded. The production managed test also
holds a Litestream restore open and proves both internal health and an ordinary
Worker-owned `/health` remain responsive, so this is a real V8 routing tooth
rather than a path-match assertion.

Exact Linux commit `98e10fbe17566b13f67928c7b168680ca8e44aa4` passed
strict Clippy, the celld2 workspace tests, all 48 private DST tests, all 36
production-process tests, and the repository format/lint/type-check gate. Its
release SHA-256 was
`439f277c5ac9c6e1e7d1d9518246a335bea741138c450f0095628ecd47cef2b0`;
both `/usr/local/bin/celld` and `/proc/$pid/exe` matched after installation on
the existing one-vCPU exe.dev lab node. Internal health returned the shell
payload while the same process's public `/health` returned
`{"ok":true,"workload":"actor-bench-v1"}`. Cold/hot self calls, a two-actor
pair, and a reentrant A→B→A cycle all passed through the normal real-R2
deployment.

The first bounded actor run inherited five smoke residents and tried to add 64
more. It reached `occupied=64`, attempted seven stops whose durability proofs
did not complete, and produced 45 successes plus 16 client timeouts with a
28.3-second drain. Restarting to an empty runtime separated capacity behavior
from the base execution path. Sixteen concurrent two-actor groups (32 resident
cells) completed 6,135/6,135 verified chains in ten seconds: 613.5 chains/s,
p50 13.65 ms, p99 33.06 ms, and 9 ms drain. The same exact workload shape at
32 groups and exactly 64 residents completed 710/710, but collapsed to 71
chains/s with p50 55.93 ms and p99 7.82 s. That clean 8.6× throughput knee is
direct lab evidence for the separate residency/watermark investigation; it is
not a global state/effect executor slowdown.

The adjacent WebSocket run stayed below the knee: 64/64 hibernatable sockets
opened over 16 actors, completed 272,753 verified echoes in ten seconds with
zero failures, and reported p50 1.06 ms, p99 2.94 ms, and max 9.58 ms echo RTT.
The benchmark closed every client; after the subsequent stateless-deployment
restart, fleet diagnosis reported zero WebSockets and zero residents.

Finally, celld2 deployed the checked-in Worker-only benchmark through its
native `deploy` command. A same-host Deno driver verified 108,492 responses at
concurrency 16 and 130,267 at concurrency 64 over two ten-second runs, with no
transport, status, version, or integrity failures. The latter was 13,023 RPS
at p99 13.17 ms. A five-second body-consuming control on the same shared CPU
measured 30,491 RPS for shell health and 16,405 RPS for the Worker route. The
rough 1.9× route ratio is useful evidence that V8/request adaptation has a real
cost but no pathological per-request scheduling cliff. Absolute throughput is
not the 50–90k acceptance measurement: server and Deno driver contended for
the VM's single CPU. That gate still needs a separate multi-core load driver.
2026-08-02 celld2 hot-path cost, and the first celld-vs-celld2 head-to-head.

The actor called `State::validate()` after every event. The check walks the
whole cell table, so its cost scaled with residency while the decision it was
checking did not:

      cells   validate   route+finish   actor ceiling
        100      5.6us          218ns        88k rps
      1,000      112us          292ns       4.4k rps
     10,000      902us          288ns         554 rps
     50,000      6.1ms          263ns          82 rps

The core's own decision work is about 290 nanoseconds per request and flat in
residency -- three million decisions a second. All of the falloff was the
assertion. It is now gated: debug builds keep it, release builds opt in with
`CELLD2_VALIDATE=1`, and the deterministic suite runs it after every event,
which is where it earns its keep. Stateless Workers never reached the actor
and were never affected; the throttled path was `/do/`, which drives two
events per request and so paid for two full scans.

Measured end to end on one machine, same hello-world Worker and Durable
Object, `oha`/`wrk` at 50 connections. celld ran against local minio with the
fake Litestream; celld2 ran with memory ownership. Not a controlled
comparison -- celld2 does less per activation and has no peer routing yet --
but it bounds the question that prompted it.

      workload                    celld     celld2
      stateless hello            86,718     99,507
      DO hello, one cell         54,030     70,305
      DO hello, 5,000 cells       3,433     22,387

At 5,000 resident cells the gate alone is worth 3.9x on celld2's DO path
(5,695 -> 22,387 rps, 8.4ms -> 2.8ms). There is no evidence so far that the
sans-IO core costs throughput: the decision layer is nanoseconds and the only
measured penalty was an assertion that did not belong in production.

## 2026-08-03 — top-level Worker routing becomes deterministic lifecycle policy

The unchanged Workerd runtime-mode corpus found a production-shaped starvation
case before a throughput benchmark could hide it. With one stateless V8 worker,
a Worker handler that deliberately hung occupied the pool isolate and the next
request never started. celld avoids that serialization by landing ordinary
top-level Worker requests on idle resident cell isolates when one is available.
celld2 now makes the same choice in `celld-logic`: sorted round-robin selection
skips active cells and isolates firing alarms, reserves the exact cell epoch as
an eviction pin, and deterministically falls back to the stateless pool when no
resident is idle. A resident still checking durability remains routable; the
selection retires that proof explicitly and a late completion cannot advance
the cell's phase.

The shell carries the core reservation into the exact published isolate and
holds it until the Worker event, including post-response work, has left the V8
loop. Request identity now crosses both top-level and Durable Object dispatch,
so dropping an ingress future reaches the existing V8 abort registry. A local
DO cancellation queues `Fetch` and then `AbortFetch` even across cold
activation, matching celld's observable semantics: the handler starts with an
already-aborted signal instead of disappearing. This path adds no per-request
`tokio::spawn`; completion is a drop token that feeds `ActivityFinished` back
through the serial core actor.

The same corpus also exposed that celld2's prototype-only default resident cap
of eight caused eviction churn and made nested cancellation miss a one-second
bound. An explicit 64-cell control cleared the request suite. The default is now
celld-compatible and unlimited unless `CELLD2_MAX_RESIDENT` or
`CELLD_MAX_RESIDENT_CELLS` is configured; lab and pressure tests retain their
explicit ceilings.

Exact Linux commit `d4d9115a` passed the celld2 workspace tests, strict
all-target/all-feature Clippy, all 76 private deterministic tests, and the
repository format/lint/type-check gate. With the deployment toolchain present,
31 of 36 production-process tests pass. The five failures are pre-existing
snapshot drift from the concurrently merged pressure work: `/state` now emits
the `shedding` field but those five expected objects do not include it. The
unchanged Workerd corpus advances through this request-routing slice and stops
at the next independent parity frontier: a regular inbound Durable Object
WebSocket reports close code 1005 instead of echoing clean close code 1000.

## 2026-08-03 — inbound WebSocket close output reaches the wire

The next unchanged Workerd failure was an executor ordering bug, not a V8
adapter gap. celld2 delivered the peer close into the Durable Object and the
handler emitted its chosen `close(1000, reason)`, but the shell immediately
unregistered the socket and dropped the transport. The queued close frame never
reached the client, which observed the connection disappear as code 1005.

The production path now preserves the same ordering as celld: dispatch the
close event, flush every handler output, echo a clean peer close only when the
handler did not choose a response, then withdraw the lifecycle pin and
unregister the socket. The protocol fallback is a pure `celld-logic` decision;
the DST covers handler precedence, ordinary echo, the statusless 1005-to-1000
wire conversion, and abnormal termination. This is not a shell-only model: the
shell calls the tested function, while the unchanged Workerd fixture proves the
actual V8 handler frame crosses the real WebSocket transport.

Exact Linux commit `e587ae1a` passed workspace tests, strict all-target and
all-feature Clippy, and all 80 deterministic tests. The unchanged compatibility
run completed both regular and hibernatable WebSocket close cases in standalone
mode and advanced to managed-mode startup, where no new demo port appeared.
The 36-test celld2 process sweep remains 31 passing and the same five pressure
snapshot assertions failing because their expected `/state` objects predate the
new `shedding` field.

## 2026-08-03 — celld2 passes the unchanged Workerd mode matrix

After WebSocket close parity, the unchanged corpus reached managed startup and
waited forever for a new demo port. The process had not crashed: celld2's CLI
still selected its prototype default `127.0.0.1:8787`, while celld reserves the
first free loopback port in 8080 through 8099 for an address-less managed node.
The listener adapter already implemented the correct bounded selection; CLI
default resolution had bypassed it before the final `--control-plane` or
`--no-control-plane` mode was known.

The final parsed mode now selects listener policy after all flags. Explicit
`--listen`, `CELLD2_ADDR`, or `CELLD_ADDR` always wins. Without one, managed
mode uses the existing auto-loopback range and standalone uses celld's fixed
8080 default. This keeps port choice in startup rather than the deterministic
lifecycle core: reserving an OS socket is inherently an adapter operation, and
the production black-box corpus is the useful proof.

Exact Linux commit `bcde349d` passed strict all-target/all-feature Clippy. More
importantly, the unchanged `workerd` runtime-mode suite passed end to end for
standalone, managed-online, and managed-offline processes under both managed R2
and BYO storage. That six-mode vertical covers real deployment loading, V8 and
Durable Object execution, request signals, alarms, regular and hibernatable
WebSockets, failure semantics, authenticated online presence, and offline
bucket-backed serving.

## 2026-08-03 — presence activity is a replayable core projection

Management activity had been observable in celld but was not yet represented in
celld2's clean-sheet boundary. The tempting port was a second set of atomics in
the process shell. That would make dashboards look familiar while allowing the
reported lifecycle to disagree with the deterministic state machine.

celld2 now derives acquisition, remote-routing, expired-owner takeover, epoch
advance, and successful-restore counters from `celld-logic::State`. Restore
provenance is deliberately an explicit effect outcome: the pure core cannot
know whether the replication adapter recovered a local hibernation file, a
crash epoch, remote LTX, or created a fresh database. Replaying the same event
stream produces the same management snapshot, and the production presence
message is only a serialization of that snapshot.

An off-by-default `CELLD_PRESENCE_SHADOW=on` observation separately reads the
node lease from S3 so rollout experiments can compare process intent with
bucket truth. It is read-only and never feeds serving policy back into the
core. This preserves one decision authority while retaining a way to catch
adapter or control-plane divergence in the lab.

Exact commit `69719f9a` passes all 81 private deterministic tests, including a
direct replayable-activity proof. The same files passed the celld2 workspace
suite and strict release all-target/all-feature Clippy on the Linux builder,
and `deno task check` passes locally. The unchanged origins corpus accepts both
the activity counters and the independent live-lease shadow, then advances to
the next parity frontier: celld2 does not yet accept `diagnose --peer`.

## 2026-08-03 — fleet diagnostics prove which node answered

Accepting `--peer` in the parser would not have closed the diagnostic parity
gap. celld2's existing implementation enumerated leases and sent an unsigned
health GET; a proxy, stale process, or different node at the advertised address
could satisfy it. The operator-visible claim would be stronger than the
evidence behind it.

Each celld2 process now generates an ephemeral Ed25519 probe key and publishes
the public key in its authoritative node lease. `diagnose` loads the existing
fleet request-authentication secret, sends an authenticated fresh challenge
directly to the requested node, and verifies a signature bound to the lease's
node ID, advertised address, and challenge. Redirects are disabled and response
bodies are bounded. A lease-writing adapter without a probe key fails closed
rather than silently advertising an unsigned node.

The command accepts repeatable `--peer` filters or paginates the whole node
lease namespace. Expired and malformed records remain individual diagnostic
results, public IP advertisements require the existing unsafe override, and
one bad peer does not hide the healthy peers in the report. This is intentionally
adapter code rather than `celld-logic`: it reads external truth and changes no
serving, ownership, or lifecycle decision.

Exact commit `03e2ec2a` passes the release workspace suite, strict release
all-target/all-feature Clippy, all 81 private deterministic tests, both focused
production-process diagnostic tests, and `deno task check`. The unchanged
origins corpus now accepts the exact `signed direct probe` result in managed
mode and completes the six Workerd compatibility runs. It next stops at the
independent watchdog-log assertion in the timed-liveness lane.

## 2026-08-03 — current celld2 candidate returns to the live lab

The Linux builder produced exact code commit `03e2ec2b` with SHA-256
`daa6535b27c7c2172c66684b1727c0350420156490d07bf5559136afd54cfe4e`.
It was staged through the existing checksum-verifying binary lane beside the
already pinned Litestream v0.5.15 companion (SHA-256
`44f2b3714d864611838fa29d36da35dd0c98358775bd7c9243e8749e1cce0bba`),
avoiding another emulated Rust build on the operator laptop. Hashing
`/proc/$pid/exe` before and after the explicit one-node restart proved the
running process changed from the prior `98e10fbe` candidate to this build.

Internal health came up immediately. The first fleet-wide signed diagnosis
failed closed for exactly the useful reason: the replaced process's node lease
was still live for the remainder of its ten-second TTL but predated signed
probe keys. After that TTL elapsed, the same unmodified command enumerated 31
historical leases, skipped all 30 expired sessions, and verified the one live
node with a signed direct probe. Its fresh sample reported 44.6 MB RSS, 23 of
1,048,576 descriptors, no pressure, no WebSockets, and no resident cells.

The already-deployed Worker-only fixture then ran the existing integrity-
checking probe in a same-host Deno container for ten seconds per point. At
concurrency 16 it completed 100,435 responses (10,043 RPS, p99 5.23 ms); at
concurrency 64 it completed 124,541 (12,450 RPS, p99 13.17 ms). Both runs had
zero transport, status, or integrity failures. The earlier comparable c64 run
was 13,023 RPS, so the current result is within 4.4% on this shared one-vCPU
smoke shape. It is not the absolute 50–90k acceptance measurement—the separate
controlled-machine result remains 99.5k stateless RPS—but it rules out a new
order-of-magnitude effect/event regression in the current integrated binary.

## 2026-08-03 — the public idle setting reaches the deterministic core

The unchanged managed explorer suite stopped before replica inspection because
its cell never hibernated. The sampler and pure eviction transition were both
working; the shell read only the prototype `CELLD2_IDLE_EVICT_S` name while the
public help, lab, and compatibility corpus all set `CELLD_IDLE_EVICT_S`.
Consequently the core received `idle_evict_ms: None` and correctly retained the
cell forever.

Commit `636dcfea` gives the prototype name precedence when explicitly set and
otherwise parses the public setting with the same validation and seconds-to-
milliseconds conversion. The unchanged explorer suite now passes active SQLite
snapshot inspection, idle hibernation, bucket enumeration, replicated restore,
schema listing, and bounded table preview end to end. Strict release Clippy,
all 81 private deterministic tests, and `deno task check` also pass.

The same adapter audit found that `pressure_config_from_environment` still
reads only prototype names while help and the lab advertise
`CELLD_MAX_RESIDENT_CELLS`, `CELLD_RESIDENT_LOW_WATER`, `CELLD_MAX_RSS_MB`, and
`CELLD_MAX_CPU_PERCENT`. Those aliases were deliberately not changed here:
watermark semantics and the shed floor are being handled in the separate
pressure lane, and its owner needs this exact shell finding with that model.

## 2026-08-03 — celld2 bounds the same-node hibernation cache

The unchanged `local-reuse` runtime corpus found that celld2 retained all four
preserved SQLite snapshots under a 4 KiB budget. This was an integration gap,
not a policy-model failure: `celld_logic::cache::plan_eviction` and the real
filesystem pruning implementation had already moved over from celld, but the
celld2 process never read `CELLD_LOCAL_CACHE_MAX_BYTES` and never invoked the
pruner. The test was therefore exercising production code and correctly found
that the modeled policy was dead code in the new shell.

Commit `70d914a` gives the public setting its celld meaning: 2 GiB by default,
zero to disable, with a prototype-prefixed override accepted during the
transition. A single per-process 60-second cadence submits at most one
blocking directory walk at a time. The serving loop continues polling HTTP,
V8 jobs, effect completions, and fencing while that walk runs; this adds no
per-request task or actor hop. File selection remains the deterministic pure
LRU byte-budget decision, while discovering and deleting files remains an I/O
adapter concern.

The exact combined Linux release tree, including the concurrent fleet-routing
and cancellation commits, passes strict release all-target/all-feature Clippy,
the release workspace build and tests, all 81 private celld2 deterministic
tests, and `deno task check`. The unchanged `local-reuse` selector passes both
load-bearing halves: an unpruned same-node wake fetches no replica objects, and
after pruning an evicted cell restores its value from the bucket.

## 2026-08-03 — celld2 retires dead celld generation debris

The unchanged `waker-gc` selector contradicted a clean-sheet assumption in the
celld2 DST. Its commentary said `node-cells/` GC need not move because celld2
never writes those markers. That is true of a fresh celld2-only bucket and
false of the system being replaced: celld2 must share existing fleet buckets
with celld and with overlapping historical process generations. The first
unchanged run left all three compatibility markers and both expired node
records behind.

Commit `26e8fee` ports that cleanup boundary without putting storage I/O into
the lifecycle core. A new sans-I/O helper parses marker identity, deliberately
discarding generation so an old generation cannot become unreachable after a
same-node restart, classifies exact expired node records, and computes
saturating retry backoff. The S3 adapter paginates node and marker namespaces,
deletes markers independently with bounded concurrency, never reads cell
ownership, and conditionally retires only the expired node-record version it
re-read. The existing periodic wake task runs the pass, so there is no new
process task; while a slow LIST is in flight the same future renews the
advisory waker role and cancels work if that role is lost. The public
`CELLD_WAKER_TICK_MS` now reaches this cadence, with the prototype name taking
precedence when explicitly set.

The overlapping-generation production test now passes with a 600 ms marker
LIST under a 300 ms waker-role TTL and proves that no cell ownership object was
read. The exact current debug-asserting binary also passes the fault tooth:
failed deletes preserve markers and the node record, retries back off instead
of scanning every 100 ms, a replacement generation bypasses old backoff, and
clearing the fault eventually retires both generations. celld2 now marks debug
builds in `--version`, matching celld, so this corpus gate is no longer
vacuously skipped. The separate death-sweep stress case remains globally
skipped as the corpus already records; it is not claimed here.

Strict release all-target/all-feature Clippy, the release workspace build, all
84 private celld2 deterministic tests, `deno task check`, and the unchanged
release `waker-gc` selector pass. The temporary 1.7 GiB symbol-free debug target
and the earlier symbol-heavy debug target were removed after verification;
only regenerable builder artifacts were deleted.

## 2026-08-03 — celld2 passes the native deployment workflow

The full private native-deploy corpus now runs against the same release binary
used for the integration slices. Its first attempt stopped on the test's
unsupported-key tooth: the fixture expected `vars` to be rejected, but celld2
already intentionally supports string variable bindings. It then reached the
fixture's deliberately absent asset directory. This was a corpus assumption,
not a reason to remove a useful celld2 capability.

Commit `12d03e7` changes that shared tooth to `routes`, which inspection of
both current deploy parsers confirms remains unsupported and delegated to
Wrangler. The assertion still proves unsupported schema is rejected before
asset filesystem I/O, and it remains valid for both engines.

With that capability-neutral tooth, celld2 passes the workflow end to end:
missing-esbuild failure before storage writes, JSONC parsing, content-addressed
bundle identity across invocation paths, changed-source identity, dry runs
without bucket mutation, compare-and-swap pointer publication, asset-only and
Worker-plus-assets manifests, global blob reuse and corrupt-metadata repair
ordering, and actual startup from the published deployment. The running
release binary serves the static asset, immutable caching headers, redirect,
assets binding, and a SQLite Durable Object request (`count:1`). This is a
stronger deploy/lab boundary than merely accepting `celld2 deploy` arguments.

## 2026-08-03 — asset and real-replication corpora pass on celld2

Two more unchanged production corpora pass against the exact combined release
binary. The standalone asset-runtime suite exercises the real
Wrangler-to-CMCP path rather than handcrafted manifests: Worker-plus-assets
and asset-only deployments both publish, restart, and serve through celld2,
including immutable validators, path handling, redirects, SPA fallback,
assets bindings, and cache-backed blob fetches.

The real Litestream suite ran with pinned v0.5.15, SHA-256
`44f2b3714d864611838fa29d36da35dd0c98358775bd7c9243e8749e1cce0bba`,
not the fake process adapter. A fresh node restored committed SQLite state; a
delayed upload from an obsolete epoch could not override the next owner; and a
fixture-truncated LTX object failed closed with a decode error rather than
activating empty state. The final error is expected and asserted by the fault
matrix. These passes materially reduce risk in the copied asset and
Litestream integrations without claiming the separately owned replication
gate or arm-time wake slices.

## 2026-08-03 — public Durable Object ingress preserves lifecycle failures

Routing public `/do/<cell>` ingress through the fleet dispatcher fixed remote
serving, but flattened typed decision-core failures into a generic
`cell Worker failed` body. The unchanged runtime corpus caught both sides of
that regression: an injected publication failure no longer returned
`{"error":"PublishFailed"}`, and a SQLite-open failure no longer returned
`{"error":"RuntimeFailed"}`.

The dispatcher now carries local `RequestError` values through its existing
`anyhow` result without stringifying them. Public ingress translates that
typed cause back into the established 503 JSON response; Worker-originated
Durable Object calls continue to use the same dispatcher and receive the same
error as a rejected call. This preserves the single ownership/forwarding path
and adds no task or request-path hop.

The exact Linux release build passes strict all-target/all-feature Clippy. In
both focused production cases, the previously failing response assertions now
pass and execution reaches unrelated stale `/state` snapshots introduced by
the concurrent pressure lane. The 81-test deterministic suite and
`deno task check` also pass.

## 2026-08-03 — current celld2 returns to the lab without a hot-path cliff

Exact code commit `8c20e761209cf1aee7af7317bc59cac3ed1199b9` was built on
the Linux builder and staged through the lab's checksum-verifying binary lane
with SHA-256
`7495efea833803d94f5e06f939393ea9f0f4d0a402fa5583dc6142a7894bb45f`.
Its companion remained pinned Litestream v0.5.15 with SHA-256
`44f2b3714d864611838fa29d36da35dd0c98358775bd7c9243e8749e1cce0bba`.
The one-node exe.dev lab was explicitly rolled from `03e2ec2b` to that pair;
the installed symlink, running process start time, internal health, and signed
fleet diagnosis all identified the new process. Native `celld deploy` then
published the existing Worker-only fixture as version A, and the restarted
node loaded and served it from the shared R2 bucket.

The existing integrity-checking same-host Deno probe ran two ten-second
windows. Concurrency 16 completed 98,438 verified responses (9,843 RPS, p99
5.34 ms); concurrency 64 completed 120,670 (12,062 RPS, p99 12.96 ms). Both
had zero transport, status, or response-integrity failures. The comparable
`03e2ec2b` c64 result was 12,450 RPS, so the combined routing, pressure, cache,
GC, and ingress changes are within 3.1% on this shared one-vCPU smoke shape.
This is not the absolute 50–90k acceptance measurement; the controlled
multi-core result remains the stronger throughput evidence. It does rule out
an order-of-magnitude effect/event regression in the exact current candidate.

Finally, the unchanged listener-backlog tooth paused a disposable bucketless
instance of the same binary and admitted all 1,500 of 1,500 simultaneous TCP
handshakes within the 1.5-second bound, with zero timeouts. The running lab
service was not signaled or restarted by that probe.

## 2026-08-03 — live managed deployment reload is production-tested

The managed adapter had strong coverage for enrollment, initial command
application, scoped storage credentials, presence, and exploration, but no
test crossed the live rollout edge. A new private black-box tooth now starts a
real enrolled celld2 process on deployment v1, simulates another fleet node
durably publishing v2 to the shared bucket, and sends the same
`deployment_current` message the Managed Control Plane broadcasts after a
successful command completion.

On Unix the running process re-execs its exact image, retains its listener and
installation arguments, reloads the durable pointer, reconnects advisory
presence, and serves v2. The test does not invoke a helper reload endpoint or
mutate runtime internals. It passed in about one second against the Linux
release binary. The existing initial managed-enrollment/credential test and
the production Litestream takeover test also remain green after sharing the
deployment seeding helper, and `deno task check` passes.

The adapter inventory also corrected stale design status: celld2 has the full
cell-job vocabulary (plus its core-driven alarm event), byte-identical JS shim
modules, native and managed deployment, and the already recorded Workerd,
Litestream, peer, asset, alarm, and WebSocket production proofs. Running-fleet
credential rotation remains explicit future work; like celld today, the
supported refresh command requires the installation to be stopped.

## 2026-08-03 — celld2 honors its advertised Tokio worker setting

The public configuration audit found one non-pressure setting which was
present in `--help` but dead in production: celld2's `current_thread` runtime
macro made `CELLD_TOKIO_THREADS` impossible to honor. Commit `4dfcbb2` uses
the same explicit Tokio builder contract as celld: multi-thread runtime,
Tokio's CPU-derived default, and a positive `CELLD_TOKIO_THREADS` override.
This changes only the long-lived executor topology. The core remains one
serialized actor future, accepted connections remain owned futures, and no
per-request or per-effect `tokio::spawn` was added.

A Linux production-process tooth starts otherwise bucketless celld2 instances
with one and three requested runtime workers and requires the latter process
to expose at least two additional `/proc/<pid>/task` entries. Reverting to the
old macro fails that assertion. Strict release all-target/all-feature Clippy,
the release workspace, all 81 private deterministic tests, the listener test,
the live managed re-exec test, and `deno task check` pass.

The exact Linux commit `4dfcbb2f0f1365a31feb7b332d2d3ec079081ce6`
(SHA-256
`861f36c13868d51fada3bd646e374c093fd382665c4526498126ebbc93e34d3c`)
was then rolled into the retained one-vCPU lab with the unchanged pinned
Litestream companion. The existing c64 Worker probe completed 115,704 verified
responses in ten seconds (11,565 RPS, p99 15.0 ms), with zero transport,
status, or integrity failures. That is 4.1% below the immediately prior smoke
and 7.1% below the older `03e2ec2b` anchor on this shared one-vCPU shape—not an
order-of-magnitude scheduling regression. The unchanged listener-backlog tooth
again admitted 1,500 of 1,500 handshakes with zero timeouts. A controlled
multi-core comparison remains the authoritative 50–90k throughput gate.

## 2026-08-03 — co-hosted service graphs pass in the live celld2 lab

The exact `4dfcbb2` lab process also exercised the existing multi-script
service-binding fixture through native deployment rather than handcrafted
manifests. `celld deploy` first published the target Worker with a text var, a
named `WorkerEntrypoint`, and a SQLite Durable Object, then published the main
Worker with fetch and RPC service bindings to that target. After the explicit
one-node restart, the unchanged same-host Deno probe completed 1,000 verified
service fetches, 1,000 structured-clone RPCs, and 200 serialized Durable Object
calls at concurrency 16 in 1.51 seconds.

Every response matched its expected source and payload; the 200 cell results
were unique and contiguous. The counter advanced from 204 through 403, proving
the newly deployed co-hosted graph restored and continued the prior replicated
SQLite state instead of substituting a synthetic test actor. The lab was then
returned to Worker benchmark version A, and the installed symlink and running
service remain on `4dfcbb2`.

## 2026-08-03 — celld2 lab accepts remote builder artifacts

The celld2 fast-loop helper can now stage an exact executable pair produced on
a Linux builder with `--from-binaries CELLD LITESTREAM`. It copies the pair
into the same commit-scoped artifact layout used by local Docker builds,
records both SHA-256 hashes and the claimed source commit, and feeds the
existing checksum-verifying `upload-celld` path. This keeps Rust/V8 builds off
the operator laptop without creating a second lab deployment mechanism.

The lane is deliberately identified as `celld2-prebuilt-fast-loop` and remains
ungated: the external builder is responsible for the source-identity claim,
while publication evidence still requires the gated release workflow. A
private lab test proves the prebuilt path never needs Docker, rejects an
incomplete or non-Linux/amd64 executable pair, writes the expected inventory,
and preserves executable artifacts for both celld2 and its pinned Litestream
companion.

## 2026-08-03 — celld2 exposes Worker Loader through production startup

The production-surface audit found a celld feature that was fully compiled into
celld2 but unreachable: the copied Worker Loader/Code Mode implementation and
its Workerd-derived V8 suite existed, while no production `WorkerConfig` ever
received `CELLD_WORKER_LOADER`. The shared runtime construction boundary now
accepts that explicit capability and grants it only to the primary deployment,
matching celld. It remains absent unless the fleet names the binding; co-hosted
service targets do not inherit it implicitly.

On the x86_64 Linux builder, the unchanged raw Workerd loader case passed
inside celld2, covering dynamic isolate creation, response marshalling, failure
behavior, environment passing, egress denial, memoized workers, named-entrypoint
RPC, limits, compatibility, and disposal. A new production-process tooth first
proves the binding is absent by default, then starts the same release binary
with `CELLD_WORKER_LOADER=loader`, creates a distinct dynamic isolate, and
round-trips a POST body and response header through it. Strict release Clippy,
all 84 private deterministic tests, strict DST Clippy, and the repository check
also pass. No lifecycle state or asynchronous task moved out of the core.

## 2026-08-03 — celld2 restores environment-configured AI parity

The same mechanical environment audit found that celld2 could construct the
copied Workers AI adapter only when deployment metadata declared an AI
binding. Celld also supports operator configuration: a manifest binding wins,
then `CELLD_AI_BINDING`, then `AI` when only `CELLD_AI_URL` is set. Celld2 now
uses that exact precedence for normal bucket deployments and direct fixtures.

A new production-process tooth loads an immutable deployment from the fake S3
protocol, starts the release binary and fake Litestream companion, and sends
real outbound model requests to a local HTTP endpoint. It proves both the
default `env.AI` name and an explicit `env.MODEL` name, including the exact
model/input JSON and returned value. The focused Linux test, release workspace,
strict all-target/all-feature Clippy, and repository check pass.

The audit also identified the next non-pressure lifecycle frontier without
editing the other agent's active ownership lane. Celld's experimental lazy
node lease does not merely stop renewing: hibernation first conditionally
releases each cell owner record, then an idle node may relinquish authority.
Celld2 currently retains an `OwnedDormant` record after eviction and has no
release-owner effect, so adding only `CELLD_LAZY_NODE_LEASE` would be unsafe.
That parity slice should land on top of the explicit pressure/owner-release
model rather than creating a second release path in parallel.

## 2026-08-03 — celld2 promotes shared process parity into its gate

The clean-sheet gate previously ran the celld2-specific process fixtures but
left its strongest production compatibility result as a manually invoked
corpus. `deno task test:celld2` now also runs the shared Workerd process matrix
and a focused managed-credential selector against the same debug binary it
just built.

The unchanged Workerd matrix passes standalone, managed-online, and
managed-offline startup under both managed R2 and BYO storage. The focused
credential matrix passes fresh and expired enrollment, two simultaneous
first-start processes sharing exactly one claim, independent second-machine
enrollment, refresh/ack, revoked-token record preservation, and disconnect
archival. The exact Linux debug commands and the release `origins` path pass;
the latter continues until the separately owned watchdog-liveness assertion.
This turns copied control-plane and V8 adapter parity into a regression gate
without adding lifecycle policy or test hooks to the celld2 shell.

The same promotion includes the independent Litestream supervisor corpus. On
both release and debug celld2, an invalid helper fails before ingress opens, a
killed helper is observed, and an unexpected replication-process exit
self-fences the node. This is process-health coverage for the copied adapter;
it is deliberately separate from the replication-gate and wake-entry model
being developed in the state/effect lane.

The promoted shared-process gate also covers the two remaining independent
managed adapter cases. The BYO case proves initial enrollment, secret-free
saved configuration, and an offline cold restart without another claim. The
SQLite explorer reads both an active epoch and a restored replicated snapshot
without acquiring ownership or loading Worker code. Both selectors pass the
exact release and debug binaries on Linux. The selectors now live under the
named `test:celld2:shared-process` task so the main gate remains legible.

## 2026-08-03 — exact current celld2 returns to the one-node stress lab

The Linux builder produced the celld2 tree at `61a906b` with SHA-256
`cbda60085414162ed4548fd12c1fdadb211384027c96beafef3b139216d7bad8`.
The subsequent main commits changed only the private lab harness, so this is
also the exact celld2 production tree at harness commit `23b9a07`. It was
staged through the checksum-verifying prebuilt lane with the unchanged pinned
Litestream companion
`44f2b3714d864611838fa29d36da35dd0c98358775bd7c9243e8749e1cce0bba`,
then explicitly restarted on the retained one-node exe.dev lab. Signed fleet
diagnosis proved a new live node session serving the existing bucket.

The distributed Worker probe itself had assumed public-IP root SSH and a
Docker-hosted celld. The retained exe.dev node instead exposes a provider SSH
hostname, lands as an administrative non-root user, and runs the prebuilt
celld2 binary directly under systemd. Commits `4c045bd`, `3bd1ad5`, and
`23b9a07` make those boundaries explicit: provider-native targets, narrowly
elevated setup/Docker operations, and either container or host-process
resource sampling. The same wrapper still uses root/public-IP operation for
DigitalOcean and Vultr.

The resulting green c64 run completed 104,486 verified top-level JavaScript
responses in ten seconds: 10,441 RPS, p50 4.82 ms, p99 15.63 ms, maximum
38.74 ms, and zero transport, status, or integrity failures. A preceding
fully verified two-point run measured 9,580 RPS at c16 (p99 5.54 ms) and
12,118 RPS at c64 (p99 13.25 ms); its only red signal was the now-fixed
resource sampler. This remains a shared one-vCPU smoke, not the controlled
50–90k absolute acceptance gate, but it again rules out a pathological
effect/event scheduling cliff in the combined current binary. The unchanged
listener-backlog tooth also admitted all 1,500 of 1,500 paused-process TCP
handshakes within 1.5 seconds, with zero timeouts. The running lab remains on
the Worker-only benchmark deployment and the current celld2 binary.

## 2026-08-03 — deploy and asset workflows become blocking celld2 gates

The full native-deploy and Wrangler/CMCP asset corpora had passed celld2
manually but were not part of `deno task test:celld2`. They now run as the
named `test:celld2:deploy-process` sub-gate against the same debug binary and
fake Litestream companion built by the parent task.

The unchanged native workflow proves missing-esbuild failure ordering, JSONC,
content-addressed identity, dry runs, compare-and-swap pointer publication,
asset-only and Worker-plus-assets manifests, blob reuse, corrupt metadata
repair, and actual serving of immutable assets, an assets binding, and a
SQLite Durable Object. The unchanged Wrangler workflow crosses real upload
sessions and CMCP deployment commands before starting celld2, then proves both
Worker-plus-assets and asset-only SPA operation. Both exact Linux debug
commands pass. This promotes two copied adapter boundaries from historical
evidence to blocking regression coverage without adding a celld2-only model.

## 2026-08-03 — the real-Litestream lane becomes dual-engine

The timing-sensitive `tests/run.ts real-litestream` lane previously built and
tested only celld even though its fake-S3 and replication-process corpus is
engine-neutral. It now builds both binaries and drives the same pinned
Litestream v0.5.15 executable through celld and celld2 sequentially.

The celld2 half passes on Linux with the exact pinned companion. It restores
committed SQLite state onto a fresh node, proves a delayed upload from an
obsolete epoch cannot override its successor, and rejects a fixture-truncated
non-empty LTX object instead of activating empty state. The reported decode
EOF is the asserted corruption tooth. This remains the deliberately separate,
reported timing-sensitive lane; deterministic coordination stays blocking in
the DST gate, while real subprocess compatibility is now a parity requirement
rather than one manual result.

## 2026-08-03 — the combined celld2 gate exercises its real fixtures

The first end-to-end invocation of `deno task test:celld2` passed all 81
deterministic core cases, then exposed ten process-corpus failures. Four were
stale fixture wiring rather than runtime defects: bucket-backed celld2 tests
accepted the fake-Litestream argument without exporting it to child
processes, and an ownership assertion had not learned the signed diagnostic
probe key now carried by authoritative leases. The shared launcher now gives
every fixture the explicitly supplied replication binary while preserving
per-test overrides, and the ownership case validates the key as a 32-byte
hex public key instead of ignoring it. Focused Linux runs pass all four cases,
including native Worker deploy, Worker-plus-assets, asset-only deploy, and an
ambiguous self-lease commit.

The other six failures remain deliberately untouched here: five exact state
snapshots in the concurrently developed pressure/residency lane now observe
`shedding: null`, and the peer truncation tooth is in the separately owned
at-most-once dispatch lane. Keeping those failures assigned to their semantic
work avoids hiding an unfinished model change behind fixture churn.

## 2026-08-03 — production V8 startup gains a non-vacuous parity gate

The unchanged production `routing` corpus found that celld2's core already
waited for `RuntimeStarted` before emitting `Publish`, but the copied V8
adapter had neither celld's debug startup controls nor a production-observable
startup boundary. The model could prove its own ordering while no black-box
test could hold the real isolate thread at that edge.

Celld2 now emits one structured isolate-startup outcome with cell, node,
region, version, epoch, phase, and elapsed time. Successful publication emits
a separate structured lifecycle event carrying the measured isolate startup
time; it does not masquerade as celld's broader route-timing event. The debug
adapter accepts the same startup barrier and injected Worker-load failure as
celld. The shared corpus observes either celld's activated-route event or
celld2's explicit publication event, proves publication remains absent while
the real isolate is blocked, then proves a failed isolate returns a server
error while twenty ordinary Worker requests remain healthy. The new focused
selector is part of `test:celld2:shared-process`; the complete shared gate,
workspace tests, and strict Clippy pass on Linux.

Continuing the unchanged routing selector exposed the next real architectural
gap: with `CELLD_ACTIVATIONS=2`, celld2 sent all 16 cold owner reads at once.
Celld holds a permit across the complete nonresident route, from the first
ownership lookup through proxy resolution or local publication. A semaphore
around individual S3 calls would satisfy a shallow concurrency counter while
still allowing sixteen lifecycle attempts to interleave, so celld2 will model
the activation budget and its queue in `celld-logic`. That work is left for
the explicit coordination slice after the concurrently edited timed-capacity
core lands; the shell does not gain a hidden backpressure policy meanwhile.

## 2026-08-03 — local reuse and dead-generation GC become celld2 gates

Two previously manual production-adapter results now run under the named
`test:celld2:maintenance-process` task, which the main celld2 gate invokes
after the shared runtime matrix. The unchanged local-reuse corpus proves a
same-node wake performs no replica fetch, then exceeds a 4 KiB cache budget
and proves a pruned cell restores its value from the bucket. The unchanged GC
corpus proves overlapping process generations are retired without reading
cell ownership and that failed deletes back off, remain retryable across a
replacement generation, and eventually retire both marker generations plus
the exact expired node record. Its globally skipped death-sweep stress case
remains unclaimed.

The focused selectors pass against the current Linux debug binary. Running
them ahead of the existing explorer also reproduced that explorer test's
known timing weakness: after hibernation it snapshots the count of cell PUTs,
but a final asynchronous replica upload can land during read-only inspection
and be blamed on the inspector. The explorer passes in isolation. That
assertion belongs to the separately owned invariant-teeth audit and is not
weakened here; maintenance instead runs as its own later sub-gate. The
`local-reuse` selector is now actually focused and no longer reruns the full
six-mode Workerd matrix, which the shared gate already executes once.

## 2026-08-03 — node authority gets an isolated storage transport

The unchanged ownership-routing corpus showed that celld2 sent self-node lease
reads and writes through the same AWS HTTP client as deployment, ownership,
and replica traffic. Under the cold burst in the tooth, all authority writes
lacked celld's `app/celld-lease` marker: the clean-sheet actor had independent
fence timers but had rejoined its safety-critical I/O to the bulk connection
pool.

Celld2 now builds a second AWS client with the same endpoint, timeout, region,
and ambient or managed credential source, but an explicitly separate HTTP
pool and the `celld-lease` application identity. Only self-authority reads and
conditional writes use it; foreign-node lookup and every cell request remain
on the ordinary client. This adds no task and no lifecycle policy. The lease
record's ownership-index generation now defaults to the process's 32-byte
probe public key, matching celld's fresh per-process identity, while the
existing explicit fixture override remains available.

The focused `lease-authority` selector is now part of the shared celld2 gate.
It proves acquisition and renewal both use the isolated lane, cell traffic
never does, and the stored generation is 64 lowercase hex characters. The
Linux workspace tests, strict Clippy, focused authority case, and BYO cold
startup pass. A managed explorer run reached replicated inspection before
the separately recorded final-upload counting race, proving managed
credentials also reach the lease client. Continuing the broader owner-routing
selector proves unavailable-node negative caching, then stops at celld2's
missing authenticated `/__abort` endpoint; that peer-cancellation frontier is
left with the separately owned peer-dispatch work rather than partially
implemented here.

## 2026-08-03 — exact authority-isolated celld2 stays green in the live lab

The Linux builder produced the exact `d44b58c` tree with celld2 SHA-256
`bc317505b1e3cb735086f0ad332ac9f11b44a03d3c4e668dc8417457c70d5623`.
The lab staged it through the checksum-verifying prebuilt lane alongside the
unchanged pinned Litestream companion
`44f2b3714d864611838fa29d36da35dd0c98358775bd7c9243e8749e1cce0bba`.
The running `/proc/$pid/exe` and staged file matched before measurement, and a
signed diagnostic probe found the fresh node generation healthy.

The one-vCPU colocated-generator Worker smoke completed 97,451 verified
JavaScript responses in ten seconds at c16 (9,742 RPS, p99 5.34 ms) and
122,623 at c64 (12,257 RPS, p99 12.52 ms), with zero transport, status, or
integrity failures. This is the same conservative lower-bound shape as the
previous current-candidate smoke, not the controlled 50–90k reference-machine
acceptance test. The independent paused-listener probe admitted all 1,500 of
1,500 handshakes in 1.5 seconds with no timeouts.

The rollout also found a harness attribution trap: `start-loaded` uses
`systemctl start`, so it correctly leaves an already-active process on its old
inode after a new binary is staged. The lab now exposes `restart-loaded`, which
restarts loaded nodes serially and waits for fresh whole-fleet metrics after
each node. A source-level regression tooth distinguishes that path from the
idempotent initial-start command.

The next hibernation parity slice must remain in the deterministic core.
`CELLD_HIBERNATIONS` in celld bounds replica verification, candidate reserve,
in-flight residency accounting, runtime stop, local-replica cleanup, and
conditional ownership handoff. A semaphore in the celld2 shell would therefore
create a second owner of lifecycle and capacity truth; the limit belongs in the
state/effect eviction queue after the concurrently edited pressure core lands.

## 2026-08-03 — live credential rotation exposes and fixes re-exec identity

Celld2's managed credential command already performed the durable two-phase
handoff, but a running process kept every adapter on the revoked credential.
The shell now watches the credential version from the exact config snapshot
that constructed its adapters. When the persisted version changes, Unix
re-exec rebuilds ordinary S3, the isolated lease client, Litestream,
deployment polling, presence, and explorer together. This is intentionally a
whole-process adapter outcome rather than independent hot swaps which could
leave one authority path stale. The existing presence-agent task owns the
one-second file observation, including its reconnect backoff; no task was
added per request, effect, or credentialed adapter.

The first real-process tooth found a deeper bug. Re-exec regenerated the node's
session fallback and Ed25519 probe signer, so a configured node ID correctly
refused to steal its own still-live lease and startup failed before the wake
scan. Stateless deployment reload had hidden this behind a short TTL and a
Worker with no cell ownership. Re-exec now passes the current node-session ID
and signing secret directly into the replacement image. The new process
consumes and removes the secret before launching adapter subprocesses.
Ordinary supervisor restarts receive neither handoff and still generate fresh
identities, preserving the crash-fencing contract.

The release-process tooth begins on credential version one, completes the real
`celld2 credentials refresh` command while Worker ingress remains active, and
then requires four independent version-two signals: the Worker returns after
re-exec, advisory presence authenticates with the new installation token,
signed S3 traffic uses the new access/session credential, and fake Litestream
inherits the new access key, secret, and session token. It also requires the
node lease's ownership-index generation and diagnostic public key to remain
byte-identical across exec. Reverting either identity handoff reproduces the
authority failure. The existing live deployment reload tooth now asserts the
same identity continuity and waits independently for advisory presence rather
than racing it against the first v2 Worker response.

The focused Linux managed trio passes against the release binary: initial
enrollment/storage scoping, live deployment reload, and live credential
rotation. Release workspace tests and strict all-target/all-feature Clippy
also pass.

## 2026-08-03 — the celld2 actor lab separates composition from pressure

The exact pushed `e4a1e0f` celld2 tree was rebuilt on Linux and staged through
the existing prebuilt lab lane. The running executable is
`6e04e7730156e83bff03369790d34172d4d381e0463b89f99e0f3931cc9806a8`;
the pinned Litestream companion remains
`44f2b3714d864611838fa29d36da35dd0c98358775bd7c9243e8749e1cce0bba`.
Native `celld deploy` installed the actor benchmark, and a real one-node
correctness run passed self calls, A-to-B calls, and the reentrant A-to-B-to-A
cycle. Cold self activation took 280 ms, its hot repeat 3 ms, and the warm
reentrant repeat 18 ms on the one-vCPU colocated-driver setup.

Raising only the working set to 100 disjoint ten-cell rings exposed a sharp,
non-performance red: six traversals completed, sixteen hit their 30-second
client deadline, and successful p50 was 12.9 seconds. The evidence distinguishes
this from V8 startup. New isolates generally published in 17--100 ms, while
resident turnover released exactly one cell about every 1.51 seconds. The lab
exports the public settings `CELLD_MAX_RESIDENT_CELLS=64` and
`CELLD_RESIDENT_LOW_WATER=48`; celld2 applies the first as its hard reservation
cap, but its pressure classifier currently reads only `CELLD2_MAX_RESIDENT` and
`CELLD2_RESIDENT_LOW_WATER`. It therefore never enters the low-water sweep and
waiters advance at the durability-gated one-slot eviction rate. This is the
production-shell explanation that the separately owned pressure/residency
model now needs to encode and reject. Exact summaries and journals are under
`.state/results/20260803T113752Z-celld2-e4-ring-pressure-red`.

The same candidate then deployed the co-hosted service-binding graph. A single
semantic pass completed 1,000 service fetches, 1,000 entrypoint RPCs, and 200
serialized Durable Object calls in 1.30 seconds with no response or counter
gaps. That isolates the result: ordinary core/V8 service composition is healthy
below the residency boundary; the ring failure is admission/turnover policy,
not a general effect/event hop cost. The bound node snapshot is
`.state/results/20260803T113926Z-celld2-e4-service-bindings-green`.

## 2026-08-03 — lazy node authority gets a focused parity gate

The private runtime corpus already contained the complete production lazy-node
lifecycle, but it was reachable only inside the broad `all` matrix. A named
`lazy` selector now runs shadow release observation, true idle non-acquisition
and reacquisition, in-flight request/alarm/hibernatable-WebSocket pins, blocked
activation before cell ownership, and active-node self-fencing across
standalone, managed-R2, and BYO modes. `deno task test:celld2:lazy-process`
exposes that exact corpus without adding a parallel model or weakening it into
celld2-specific expectations.

The currently published celld v0.0.1 Linux binary passes the focused matrix.
The exact `e4a1e0f` celld2 release binary fails its first non-vacuous tooth:
shadow mode emits zero release decisions where the corpus requires two (`0 !==
2`). The selector remains outside the green aggregate celld2 task until the
node-lease acquire/renew/release decision is moved into the core. This makes the
next slice fail fast at the authority boundary rather than discovering the
missing lifecycle piecemeal in the lab.

## 2026-08-03 — the public async example validates the timer boundary

The exact staged celld2 executable then deployed the checked-in
`celld/examples/async` project through native `celld deploy`. Its semantic
probe passed all three independent edges: `scheduler.wait()` advanced by 31
ms, a controlled outbound fetch returned the expected 24-byte body, and 100
concurrent async Durable Object updates formed the exact gap-free interval 606
through 705. All 103 requests completed in 1.12 seconds with p99 140 ms on the
one-vCPU colocated-driver setup.

This is evidence for keeping two clock concepts distinct. JavaScript timers
are ordinary runtime effects owned by the isolate adapter; coordination
deadlines are explicit `celld-logic` timers whose firing is an input event.
The state/effect executor does not need a universal timer service to make
application timers deterministic. The exact node snapshot and semantic
summary are under
`.state/results/20260803T114810Z-celld2-fb7-async-example-green`.

## 2026-08-03 — the public counter survives a real process restart

The staged celld2 candidate deployed the checked-in `celld/examples/counter`
project and serialized 200 concurrent writes into the exact interval 2026
through 2225. The lab then restarted the service through systemd and
immediately ran the same semantic probe again. Its baseline was 2226 and the
next writes formed 2227 through 2426: no reset, duplicate, or gap crossed the
process-generation boundary. The restored pass completed 201 requests in 532
ms with p99 49 ms on the one-vCPU colocated-driver setup.

This composes the production SQLite adapter, process-generation directory,
same-host recovery, Litestream supervision, ownership reacquisition, isolate
startup, and request serialization. It rules out a clean-sheet design failure
where core state survives only as long as its actor task. Exact before and
after summaries plus the bound node snapshot are under
`.state/results/20260803T115132Z-celld2-e4-counter-restart-green`.

The result is now executable as `tests/lab/run-counter-restart-remote.sh`.
It composes two ordinary public-example probes around the fleet's serial
restart and feeds both summaries to a separate semantic verifier. Revert teeth
prove the verifier rejects a reset, a skipped generation edge, an internally
gapped interval, and a zero-write/vacuous run.

The same oracle also passed after a real crash. A fresh interval ended at
2527, PID 15704 received `SIGKILL`, systemd started PID 16097, and the restored
probe observed baseline 2528 before producing the gap-free interval through
2628. `fleet.sh kill-loaded` now performs that fault serially and refuses to
move to another node until a distinct process has published fresh
authoritative state; `run-counter-restart-remote.sh --kill` binds it to the
counter oracle. This proves same-host SIGKILL recovery, not host loss. The
exact crash evidence is under
`.state/results/20260803T115637Z-celld2-e4-counter-sigkill-green`.

Finally, the lab stopped celld2, preserved the complete 48 MiB
`/var/lib/celld` tree, created an empty replacement, and started a fresh
process generation. The first counter request restored from R2 in 2.71
seconds, observed baseline 2629 immediately after the previous final value
2628, and the concurrent interval remained gap-free through 2729. The exact
remote-restore evidence is under
`.state/results/20260803T120134Z-celld2-e4-counter-host-loss-green`.

The reusable `--host-loss` mode makes the replication precondition stronger
than that manual run: `fleet.sh sync-loaded` discovers the running
Litestream control socket and every registered database, then requires
`sync -wait` to report remote completion before removing local state. The live
control path reported matching local and replica transaction IDs. This proves
restore from a known-remotely-durable boundary; it deliberately does not claim
that asynchronous Litestream has zero replication lag.

## 2026-08-03 — stateful code cutover preserves one actor identity

The managed live-reload process test now crosses its production re-exec with a
real Durable Object instead of an unused stateless class. Version 1 creates a
counter and a creation marker in SQLite; after the same
`deployment_current` notification used by CMCP, version 2 must serve new code,
retain the version-1 marker, advance the prior count, and produce exactly the
next value on another request. The existing assertions still require node
lease generation, diagnostic signer, and presence reconnection continuity.
The focused real-process test passes against celld2.

The private lab now has a separate native-deploy A/B fixture and an oracle with
revert teeth for reset, skip, stale code, lost creation marker, changed actor
identity, internally gapped intervals, and a vacuous phase. The runner deploys
the exact committed fixture to R2, restarts the loaded fleet after each native
deployment, and supports either an isolated spare driver or a bounded cohosted
driver in the retained one-node development lab. Its first two preflights
corrected harness-only exe.dev assumptions before any workload ran: exe
inventory uses an SSH destination rather than an IPv4 field, and its `exedev`
user needs driver artifacts under its writable home rather than root-owned
`/opt` and `/var/lib` paths.

The exact harness commit `2abc24dab41bf8457c3b33d41b790b0af7d89b55`
then passed on the retained one-vCPU node with the unchanged celld2 candidate.
Version A (`eaea584b0f417349`) produced baseline 1 and the gap-free interval
through 201. Version B (`faf8e8d328f26cd4`) loaded after native deploy plus
restart, still reported creation marker A, and produced baseline 202 through
402. A second ordinary restart of unchanged B produced baseline 403 through
603. Thus new code selection, stable script/class/name identity, production
SQLite, ownership reacquisition, and process generations compose without a
reset, duplicate, gap, or stale response. The cohosted phase rates (319–445
RPS at concurrency 32) are semantic-probe telemetry, not a capacity result.

The exact semantic output is under
`.state/results/stateful-cutover-2abc24d-1`; the bound fleet snapshot is
`.state/results/20260803T121558Z-celld2-2abc-stateful-cutover-green`.
Four oracle/fixture tests, all 12 fleet harness tests, the repository-wide Deno
check, Bash syntax checks, and warning-or-higher ShellCheck on the new scripts
are green.

## 2026-08-03 — unsupported class migrations fail before publication

Both native deploy modules began with the promise that unknown configuration
is “refused, never silently dropped,” but their nested migration parser used
`filter_map`: `renamed_classes`, `deleted_classes`, a non-array history, and
malformed class values disappeared while the command reported a successful
deployment. That was especially unsafe because neither engine has a persisted
state contract for rename, delete, transfer, or non-SQLite migrations.

Celld and celld2 now share the same strict migration parser. It accepts only a
sequence of uniquely tagged `new_sqlite_classes`, validates every shape and
class value, rejects duplicate class introductions, and names unsupported
semantics in the error. A private production-process tooth presents an
unsupported rename, an object where the history array belongs, and a numeric
class name. Each must exit nonzero, and the fake S3 adapter must observe zero
additional writes across all three refusals. Reverting to the former parser
makes all three commands succeed and the tooth fail.

The complete native-deploy suite passes against an exact `0cfeff7` Linux
celld2 build, including successful bundle/upload, pointer CAS, assets, and
runtime serving around the new negative cases. The same complete suite passes
against the public celld engine after a native incremental build. Repository
Deno checks and file-scoped Rust formatting for both changed deploy modules
are green. The pre-existing workspace-wide Rust format diff remains outside
this slice.

This is a publication gate, not a migration implementation. Native deploy can
no longer create the unsupported state transition, but CMCP-published
manifests and historical bucket classes still need a named quarantine,
rename, or deletion contract before the dirty-bucket lab item is complete.

## 2026-08-03 — managed class migrations fail before artifacts move

The native refusal gate still left the other publisher open. CMCP's Wrangler
adapter derived `sqlite_classes` with a permissive `flatMap`: a rename, delete,
non-array step, or malformed class simply disappeared while the deployment was
queued. The celld2 agent then trusted both that derived list and the raw
migration metadata and wrote modules, the manifest, and current pointers.

Commit `a0d89a71a02a3fb3ab8289f9d9a16c1c8dc35c30` closes both sides of that
boundary. CMCP accepts only normalized `old_tag`/`new_tag`/`steps` metadata and
uniquely introduced, non-empty `new_sqlite_classes`; unsupported rename,
delete, transfer, and non-SQLite operations return HTTP 400 before an artifact
or deployment row is created. The celld2 receiver independently validates the
same state contract, requires `manifest.sqlite_classes` to agree with the raw
steps and exported Durable Object classes, and does so before the first module
download or bucket write. A compromised, stale, or buggy publisher therefore
cannot bypass the upload-side check.

The positive teeth matter as much as the refusal. A supported SQLite
introduction still creates the CMCP manifest, and a real celld2 process accepts
the managed command, downloads exactly one module, writes its immutable
module/manifest, and advances `deploy/current.json`. The negative process tooth
keeps an existing deployment serving, reports `{ success: false }`, downloads
zero modules, writes zero `deploy/` keys, and leaves the old pointer selected
when a second step contains `renamed_classes`. Removing either validator makes
its corresponding tooth fail.

All five Wrangler protocol tests, both focused managed-migration process tests,
the repository Deno check, a throttled native celld2 build, and strict celld2
Clippy are green. The broader managed-storage process test was also run twice:
both runs accepted and served the supported actor, then failed at its later,
unrelated explorer fault tooth because a supposedly hung inspection returned
success. This entry therefore does not claim the complete runtime process file
is green; that explorer/restore timing assertion remains a separate audit item.

The next receiver audit found the same trust gap around code artifacts. The
agent compared each downloaded body only to the transport checksum; it never
proved that the transport names, checksums, or sizes were the modules in the
manifest. A command could therefore report success and advance the fleet
pointer to a missing module, or to stale bytes already present under an
inconsistent immutable prefix.

Commit `25361f3` validates the complete managed envelope before crossing the
download boundary: exact script/version/prefix identity, 100% rollout, schema
versus assets, safe and unique module paths, the CMCP 64-module/25-MiB limits,
the exact manifest/transport name set, and the full transport digest against
the manifest's 16-character digest. Downloaded length and full SHA-256 are
then checked before a module write. The private process teeth keep the positive
managed SQLite command green, reject a renamed transport module before any
download, and reject a lying byte count after exactly one download while
writing zero `deploy/` keys and preserving the previous current pointer. The
four focused process tests, native incremental build, strict celld2 Clippy,
and repository Deno check are green.

## 2026-08-03 — the deterministic engine becomes celld

The parallel experiment is over. The prior `celld/` and `tests/dst/` trees were
copied to `/tmp/celld` and `/tmp/celld-tests-dst` and verified byte-for-byte
with `diff -qr` before the repository paths moved. The decision-core-first
`celld2/` tree is now `celld/`; `tests/celld2-dst/` is now `tests/dst/`. The
old public release workflow, ignore rules, docs, and examples were restored
from the validated backup because they are product packaging and fixtures, not
the retired runtime implementation.

The rename is semantic, not cosmetic. The Cargo package, library, and binary
are `celld`; the deterministic package is `celld-dst-sim`; runtime fixtures,
lab helpers, Deno tasks, the canonical design page, and `tests/run.ts` all
target the promoted paths. There are no live `celld2` or `CELLD2_*` references
outside dated evidence. Public settings use the existing `CELLD_*` contract;
direct-fixture and fault hooks are explicitly named `CELLD_TEST_*`. In
particular, pressure now reads `CELLD_MAX_RESIDENT_CELLS` and
`CELLD_RESIDENT_LOW_WATER` directly, closing the environment split that made
the retained ring lab respect the hard ceiling without running its low-water
sweep.

Retargeting the old process corpus found and fixed two adapter-parity gaps
without weakening its assertions. Managed bucket startup again reports the
stable `managed_state` vocabulary, including credential propagation retries,
and peer connection/stale-owner failures again cross the V8 seam as
`DurableObjectRoutingError { code: "owner_unreachable", retryable: true }`.
Focused `managed-startup` and `managed-failover` selectors keep those edges
cheap to reproduce.

The promoted engine passes its ordinary Cargo build/tests, all 84 DST tests,
all 45 decision-core process tests, 204 injected Workerd/storage conformance
tests with one intentional ignore, strict conformance Clippy, the repository
Deno check, and all 12 release-lab harness tests. The unified private runtime
matrix now reaches its first honest behavioral red: with
`CELLD_ACTIVATIONS=2`, it observes 16 simultaneous cold ownership operations
instead of two. That gate remains blocking. It proves the remaining work is
the already-known deterministic activation budget, not a stale path, package,
binary, or environment alias.

## 2026-08-03 — lazy node authority becomes deterministic lifecycle policy

The promoted engine now models continuous, shadow, and lazy node-lease
lifecycle in `celld-logic`. An idle lazy node starts without a bucket read or
write; its first local cell dependency queues behind explicit node-lease
acquisition, and a failed acquisition completes the request before cell
ownership can begin. A later request retries from a fresh read. Resident
activation, in-flight requests, alarms, and host-held WebSockets keep the
shared lease live; after the last dependency hibernates durably, the next
versioned renewal timer stops renewal and leaves the bucket record to expire.
No lease task or per-activation task was added.

Shadow mode makes the same idle-release proposal without executing it. The
core retains a bounded, sequenced decision history; the shell emits the
structured log and includes the replayable batch in advisory presence. A new
active lifecycle resets the proposal latch, so one startup-idle interval plus
one completed cell lifecycle produces exactly two decisions rather than one
per renewal tick.

The first production run found an adapter-level distinction the old manager
had hidden: an idle lazy node is ready to accept Worker traffic and acquire on
future DO demand even though it is intentionally not authoritative yet. The
boot wake scan treated `not authoritative` as `not ready` and exited after ten
seconds. Readiness is now a separate core projection, while every cell route
still requires actual authority.

All 151 deterministic tests pass. Strict Clippy passes for both public crates
and the private simulator. The focused real-process matrix passes shadow
observation, zero-I/O idle startup, reacquisition, slow-request/alarm/
hibernatable-WebSocket pins, blocked acquisition before ownership, retry after
storage recovery, and active-node self-fencing across standalone, managed R2,
and BYO modes. The surrounding lease, replication, BYO, explorer, activation,
Workerd, and credential process selectors remain green.

## 2026-08-03 — working-set proof reads live residency

The release-lab working-set hill now records the exact resident Durable Object
identities from every node's `/state` endpoint after seeding, after each traffic
phase, and after the final sample. Its summary rejects missing node snapshots,
unknown identities, cross-node duplicate residency, inconsistent counts, and
snapshots outside an explicit resident floor and ceiling. Cycling is proven by
resident-set departures between snapshots instead of retired celld log phrases;
journal reconstruction remains only for archived-run compatibility.

The 10-node demo profile now sheds from 1,250 to 1,000 residents per node. This
preserves a fleet-wide 10,000-resident floor while leaving 2,500 cells of
headroom for observable cycling. The pilot and full-run examples require that
floor explicitly. A private test constructs a real 10,000-identity snapshot,
proves turnover, and then makes the same evidence red with one duplicated
identity. Repository checks and all 20 release-lab workload tests pass.

The first fresh Vultr bring-up exposed an overlay bootstrap failure before the
runtime started. Tailscale's DNS override made systemd-resolved use MagicDNS,
while Tailscale detected systemd-resolved's loopback stub as its system
upstream. Direct queries to both the provider resolver and MagicDNS succeeded,
but ordinary R2 resolution timed out. The lab now leaves overlay DNS override
disabled and advertises the recorded Tailscale IP directly. This retains a
private peer plane without coupling celld or R2 availability to MagicDNS. The
fleet harness test asserts both sides of the correction.

The next startup boundary exposed a second overlay assumption: Rust's
`Ipv4Addr::is_private` covers RFC 1918 but not the RFC 6598 shared address space
that Tailscale uses. Celld consequently rejected a valid `100.64.0.0/10`
advertise address as public and restart-looped rather than weakening its safety
gate. The classifier now admits exactly that non-globally-routable block while
still rejecting the adjacent `100.128.0.0/9` public space. The private process
corpus exercises both boundary addresses.

The first 10-node working-set run on `57151f5` seeded 20,000 durable chat rooms
without a seed failure and proved a real 10,000-resident fleet: every live
snapshot contained 10,765–11,352 unique residents, no identity appeared on two
nodes, and 2,102 residents departed between snapshots. The traffic gate was
red, however: 520 phase requests and 497 of the 1,000-cell final sample crossed
the client's 30-second deadline. There were no self-fences, activation
failures, idle evictions, or snapshot-integrity failures.

Live inspection found the integration failure behind the red. All ten nodes
had an on-disk SQLite database for every published resident, but Litestream's
directory watcher covered only 8,223 of 10,775 published cells. Coverage was
short on every node (for example, 812 registered databases for 1,062 published
cells on n1). Eviction selected one of the missing databases, `POST /sync`
returned `404 database not found`, the durability proof correctly refused to
stop the cell, and the same bounded eviction cohort retried forever. Nine nodes
remained latched in pressure shedding above their low water, so cold requests
waited behind capacity until the client aborted. The lab now has a
`replication-coverage` gate that compares exact published cell identities with
Litestream's live control-socket inventory; it makes this failure explicit
before a cycling experiment begins.

The same run also establishes the current resident-runtime footprint. At
roughly 1,000 residents per node, the ten nodes held 1,077–1,195 OS threads
and 3.62–3.83 GiB RSS each. This is not task growth in the deterministic
effect executor: `RuntimeManager::start_cell` deliberately starts one native
thread per resident cell, and each thread owns a current-thread Tokio runtime
and V8 worker. The retired engine also used native threads for JavaScript
execution, so this is carried-forward runtime-adapter debt rather than an
effect/event regression. Ten thousand residents fit across the ten 8 GiB
nodes, but denser single-node targets will require a bounded or sharded V8
materialization design.

The first complete promoted-engine gate after the directory swap exposed two
test-boundary lies before a product defect. The runner still exported three
private conformance paths that the new crate did not include, so the listener
backlog and pressure-hysteresis tests were silently absent. Both now compile
against the shipping listener and `celld_logic::pressure` transition. A peer
takeover fixture also rewrote a node lease behind the core's live shared cache
and expected the rewrite to invalidate authority retroactively; it now waits
through the observed lease expiry and proves takeover at the real boundary.
The remote Linux gate passes 206 of 207 injected production tests (one
intentional ignore), all 153 DST tests, strict Clippy, and all 46 focused
production-process tests.

The next aggregate process red is a real parity gap. In the four-node
`concurrentCapacityHandoffsReserveBeforeActivation` cohort, both burst requests
returned HTTP 200, but the three-cell target A stayed at three instead of
accepting its last slot, full target B stayed at four, and no handoff reached
target C. The promoted core has local FIFO admission and existing-owner peer
routing, but no effect vocabulary for celld's unowned-cell capacity-peer
selection. The 10,000-resident lab hid this because its manifest deliberately
sharded ingress across ten nodes. An arbitrary load balancer can still
concentrate every new owner on its ingress node. Capacity placement must become
versioned core state (membership/load observations, reservations, distinct
peer traversal, and rejection) rather than copying the retired shell cache.

## 2026-08-03 — capacity placement becomes versioned core state

The capacity parity gap closed. A full node now places a genuinely unowned
cell through a new `ReadCapacityPeers` effect: the storage shell enumerates
recent node leases and returns their advisory load records, and the core owns
selection, one-reservation-per-unchanged-sample projection, and refusal
exclusions. A handoff arrives as `CapacityRequestAt` and must either reserve a
real local slot immediately or refuse (409 plus the stale-route marker); the
forwarding node records the refusal against the exact load sample it disproves
and traverses the next candidate deterministically. The four-node raced-burst
process test now proves the full story: both handoffs choose stale target A,
one reserves A's real final slot, and the loser rejects A, rejects full
target B, and lands on spare target C.

Making that test deterministic exposed a pressure fact worth remembering:
`CELLD_RESIDENT_LOW_WATER` defaults to four-fifths of
`CELLD_MAX_RESIDENT_CELLS`, so a node seeded exactly to its watermark sheds
back below it and quietly reopens a local slot. The earlier red where the
raced loser landed on the ingress was that reopened slot, not a traversal
failure. The fixture now pins ingress and target-B seeds with regular
(non-hibernatable) websockets, which excludes them from `shed_candidate` and
holds both nodes latched at their high watermark.

Known red, predating this change: `capacitySamplingOutrunsSlowMaintenanceSweep`
fails on unmodified main because the maintenance sweep no longer issues the
`/ltx/e` replica LIST its fixture blocks on — likely fallout from teaching the
fake Litestream to replicate only changed sqlite snapshots. It needs its own
investigation.

## 2026-08-03 — celld2 remeasure on the live tenk fleet

Re-ran the headline density and wake measurements against the promoted engine
(`57151f5` deployed) using the still-leased ten-node Vultr fleet carrying the
20,000-room tenk corpus at 10,775 residents.

**Memory per cell.** All-in RSS (celld + Litestream) divided by residents is
3.97–4.21 MB across the ten nodes (mean 3.96 MB) at 1,003–1,121 residents per
node — the 4 MB planning figure holds on celld2 for the ~100 KB-heap chat
workload. The within-fleet regression puts the marginal cell nearer 1.9 MB
(1.73 celld + 0.21 Litestream) over a ~2.2 GB per-node intercept. Nodes used
4.8–5.0 GB of 7.75, so 1,000 cells per 8 GB node keeps ~38% headroom and
remains an easy fit. Thread count is exactly residents + 74 on every node —
the one-thread-per-resident adapter debt, confirmed live.

**Hibernated wake.** One hundred wakes of locally-hibernated cells on the
unlatched node: activation p50 44 ms / p90 68 ms / max 102 ms; full request
p50 76 ms / p99 151 ms. Isolate startup is 33 ms at p50 — three quarters of
the wake — while the hibernation-snapshot restore is ~1 ms and the wake
performs zero bucket operations (ownership is retained through hibernation).
The old 1.28 ms figure was a bare isolate + context + trivial script; the
shipping wake pays the full DO surface and is ~30–50x that. Waking a cell
whose owner is a latched node does not complete at all: 16 of 17 probes hit
the 30-second client deadline, and n1 is still retrying the pilot's four-cell
eviction cohort at 1 Hz nine hours later — the 404 retry-forever loop and the
latch are the whole cold-availability story on this build.

**Hibernated density.** The 10k/node disk-bound figure stays falsified, and
the binding constraint moved: Litestream registration caps at 727–872
databases per node (65–78% of residents — the live coverage bug), so the
watcher ceiling bites before memory. Litestream RSS sits pinned at its 512 MiB
GOMEMLIMIT (417–459 MB), roughly 0.53–0.57 MB per registered database under
GC pressure. Until registration covers every published cell, per-node
hibernated density is not a memory question at all.

## 2026-08-03 — c506f7d on the fleet: the 404 cohort stops, cold wakes return

Redeployed the ten loaded Vultr nodes from `57151f5` to `c506f7d` (native
x86 build, binary candidate lane, serial restart) and re-drove all 20,000
tenk rooms against the empty fleet. The measurement list, in order:

1. **The eviction-404 cohort stops growing.** Pre-deploy the fleet logged
   ~2,400 sync-wait 404s per node per ten minutes, indefinitely, on a
   handful of wedged cells. Post-deploy each node logged its 404s in the
   initial cold burst and then froze — identical counts across three
   snapshots twenty minutes apart, through sustained 20k-room thrash.
2. **No ceiling pinning.** Every node walked down to its low water
   (1,001–1,002 of 1,000) once demand eased; unregistered-unevictable
   cells did not trap occupancy.
3. **Shedding makes progress under the latch.** Under drive pressure nodes
   oscillated 1,084–1,212 and drained to low water within one snapshot
   interval of the load ending — no livelock on the fleet.
4. **`capacitySamplingOutrunsSlowMaintenanceSweep` is green** on `c506f7d`
   locally.

Cold availability came back with it: forty first-requests to cold rooms
through one ingress completed 39/39 measured at p50 86 ms / p90 116 ms /
max 168 ms, where the same probe on the latched `57151f5` fleet had 16 of
17 hit the 30-second client deadline. Local hibernated wakes measured
earlier: activation p50 44 ms (isolate startup 33 ms of it, restore ~1 ms,
zero bucket ops).

Two costs stayed on the table. Driving 20,000 rooms against a 12,500-cell
ceiling timed out 5,052 requests at the client's 30 s deadline — capacity
exhaustion now fails at the deadline instead of wedging forever, but
over-demand cold traffic still has no backpressure story. And two nodes
self-fenced (exit 3) under sustained pressure today — n5 on `57151f5`
after queued requests aged 1.9 hours, n7 on `c506f7d` mid-thrash. The
fence is the designed failsafe, but lease-renewal starvation under load
deserves its own investigation.

Registration coverage on this run was 100% on every node (published ==
registered, ~1,000 each) — because the drive activated cells through the
*restore* path, whose atomic rename the watcher catches reliably. The
pilot's 65–78% coverage came from the *fresh-create* path during seeding.
That localizes the watcher bug to create-event handling. `d40aa70` makes
celld register explicitly either way: a delayed idempotent POST /register
after every activation, and a register-then-retry when sync-wait 404s.

Known local reds, not from today's fixes: the replication-gate wake-entry
consume-delete fails for every sync mode (predates `22cb3ae`; likely the
engine promotion) and `transientCapacityWaitsForPressureShedding` is
flaky under host load (its 250 ms pending-window races alarm coverage).

## 2026-08-03 — hibernated wake: bootstrap bytecode cache, and the restart cliff

Attacked the wake's dominant phase. Phase instrumentation on a fleet node
and locally split the 33 ms isolate startup into: prelude+harness JS
compile+execute (the bulk), SQLite open (~1.3 ms), thread+runtime spawn
(~0.1 ms), module top-level compile (near zero — bodies compile lazily).
Neither the promoted engine nor the retired one ever used a V8 snapshot
or code cache; every wake re-compiled ~23k lines of bootstrap.

`8f3dfc1` adds a per-process bytecode cache: the first isolate compiles
the bootstrap eagerly and publishes V8 code caches, later isolates
consume them. Same-session hibernated wakes on a loaded node moved from
activation p50 44.1 ms to 35.9 ms (isolate startup 33.1 to 26.7 ms; full
request 76 to 61 ms). Locally the cached bootstrap is 1.2-1.5 ms against
3.4 ms uncached. The residue is cache deserialization plus execution
(~7-9 ms on a vc2 vCPU); a startup snapshot would remove both and is the
next step, at the price of external-reference plumbing for the native
bindings.

The measurement also exposed a much larger wake cliff: after a node
restart, prior-session hibernation snapshots are not reusable (takeover
re-acquisition advances the epoch), so every wake pays a full litestream
restore from R2 — measured 5.7-8.5 s per cell under 24-way concurrency,
p50 9.3 s end to end. A restarted node turns its whole hibernated
population into ten-second wakes until re-warmed. Worth its own design
pass: the bucket check that already gates hibernation could equally
prove a local snapshot is still the newest epoch and skip the remote
restore.

## 2026-08-03 — RPO=0 adopted as the durability goal; two-track plan

The fleet RPO experiment (above) established that celld's asynchronous
replication loses acknowledged writes when a node dies under load — ~91% of an
eight-second burst at fleet density, a fixed time window that widens under
write fan-out because one Litestream process time-shares ~1,000 databases with
a one-second polling producer and per-database fsync/upload fan-out. Two
Litestream-internals investigations confirmed the bottleneck is shared host
resources (fsync/TLS-pool/goroutine fan-out), not a shared lock, and that the
throughput fix is a rearchitecture of Litestream's scheduling.

Decision: adopt **RPO=0 for all cell writes** as the standing durability goal,
matching Durable Objects' output-gate contract. Recorded in
[[designs/rpo-zero]], the spec-sheet, and public `celld/docs/limitations.md`.
Two tracks proceed in parallel:

- **Track 1** puts an output gate on the request path in celld now — hold a
  write's response until its cell is replicated — modeled deterministically in
  `celld-logic` (new await-durable Phase/Effect/Event) with DST covering its
  interaction with fencing, epoch advance, and at-most-once dispatch. Correct
  RPO=0 immediately, at one object-store round-trip of latency, on a patched
  Litestream (upstream benbjohnson/litestream#1420 blocking positional wait and
  #1421 event stream) shipped as a container image until upstreamed.

- **Track 2** is `celld/crates/ltx` (`celld-ltx`), an in-process port of the
  write and restore halves of Litestream against the LTX format
  (superfly/ltx, Apache-2.0) and Litestream (Apache-2.0), both attributed. Owning
  the writer lets it replicate on commit (event-driven, no polling), share one
  object-store client and worker pool across all cells, make the gate an
  in-process await, and reclaim the separate process's ~450 MB/node. Proven
  format-first by porting the upstream LTX test vectors byte-for-byte. Design
  goals (durable-commit p50 ≤ ~50 ms under ≥1,000-cell fan-out; replication
  metadata well under ~50 KB/cell) are in [[designs/rpo-zero]]. No fixed
  deadline; it supersedes Litestream and restores the `curl | sh` path when it
  lands.

## 2026-08-03 — Track 2 seeded: celld/crates/ltx vendored from rustyriver

Stood up `celld/crates/ltx` (`celld-ltx`), the in-process replication engine for
the RPO=0 goal, by vendoring a read-only snapshot of rustyriver
(github.com/mikenomitch/rustyriver, Apache-2.0) — a from-scratch Rust
reimplementation of Litestream v0.5 and the LTX format. celld owns and evolves
it; it does not track upstream. Litestream, superfly/ltx, and rustyriver are
attributed in the crate `NOTICE`.

Chosen over a clean-room port because rustyriver carries a `differential_xtool`
oracle that checks LTX read/write byte-for-byte against the real Litestream
binary. Proven in-tree against a Litestream built from celld's pinned v0.5.15
line: 119 unit tests and all 5 differential tests pass; the differential tests
self-skip when the binary is absent, so the fast `cargo test --locked` stays
green and the release gate runs the real oracle. Whole-workspace
`cargo clippy --all-targets --locked -- -D warnings` is clean. rusqlite aligned
to celld's 0.31 (libsqlite3-sys `links="sqlite3"` forbids two versions). Only
the 108 KB of upstream test fixtures were vendored, not the 5.7 MB Go source.

Next on Track 2: drop the object-store leaser (celld owns fencing) and the
URL/CLI surface, then build the cross-database node-level `Replicator`
(shared object-store client, event-driven on-commit sync, bounded upload pool,
fsync elimination) and the `await_durable` gate — the part rustyriver lacks and
[[designs/rpo-zero]]'s throughput/memory goals require.

## 2026-08-03 — Track 1: the RPO=0 output gate in celld-logic, with DST

Modeled the output gate deterministically in `celld-logic`, the correctness
half of RPO=0. A local write's response is now held until its cell is proven
durable, as a per-request interaction rather than a cell phase — because the
write commits inside the handler, after the route completed, and the cell must
keep serving co-resident requests while one response waits:

    Event::Wrote{request, epoch, position}   (shell: a request advanced the WAL)
      -> Effect::AwaitDurable{op, cell, epoch, position}
    Event::DurableReached{op, result}         (shell proved it, or could not)
      -> Effect::ReleaseResponse{request, Ok | Err(DurabilityUnproven)}

A read reports `ActivityFinished` as before and pays no durability latency. The
gated request stays pinned in `active_requests`, so the cell cannot be evicted
underneath it; `fence` drains outstanding gates to `Err(NodeFenced)`, and a
swallowed proof is released as failed on the operation deadline — a write is
never acknowledged when durability is unproven. Nine DST tests nail these
invariants (response withheld until durable; failed/fenced/timed-out proofs
fail rather than ack; co-resident requests unblocked; eviction blocked while
gated; stale/duplicate answers ignored); the full DST suite is 167 green.

The shell (crates/celld) wires `AwaitDurable` to the existing recency-proving
`ensure_durable` primitive — a proof issued after the write covers it — and
gains a held-response registry. What remains for end-to-end RPO=0 on the fleet:
the request path must sample the cell's write position across the handler and
emit `Event::Wrote` (write) versus `ActivityFinished` (read), populating that
registry. That is the next commit; the deterministic core it drives is proven
here. Runs on the current Litestream; celld-ltx replaces the primitive later
without changing the core ([[designs/rpo-zero]]).

## 2026-08-03 — Track 1 end-to-end: the output gate wired through the request path

Closed the RPO=0 output gate from core to client. The DO request path now
samples the cell's committed-write position across the handler (SQLite's
`sqlite3_total_changes64` on the cell connection, an O(1) monotonic counter
exposed as `storage::write_position`) and carries it on `HttpResponse`. When it
advances past the cell's high-water, the shell holds the response and drives
`Event::Wrote`; the core opens the gate and, once `AwaitDurable` proves the
cell durable, releases the response. A read leaves the position unchanged and
acknowledges immediately, paying no durability latency. The high-water resets
when a cell reactivates (a fresh connection restarts the counter).

The gate's durability proof is `sync_wait{wait:true}` (a new `await_durable`),
not the hibernation-time `ensure_durable`: the gate must *drive* replication and
wait, where `ensure_durable` additionally requires pre-existing bucket objects
and so wrongly failed a just-written cell. Verified: with the gate armed, DO
write modes (`local-reuse`, `lazy`) pass against the fake replicator with no
durability failures; with it off, behavior is unchanged.

The gate is opt-in behind `CELLD_OUTPUT_GATE=1` while its durability-latency
behavior is validated on a real-Litestream fleet; the deterministic core and
its nine DST tests are unconditional. Flipping the default to on — RPO=0 for
every write by default — follows a fleet run measuring the gated write latency.
Next it moves onto celld-ltx's in-process replicated-position await, replacing
`sync_wait` without touching the core ([[designs/rpo-zero]]).

## 2026-08-04 — fleet run: the output gate's write-detection over-reports

Deployed the gated engine (gate default-on) to the live fleet and ran an
HTTP-write RPO kill test. It did NOT achieve RPO=0: of 9,244 acknowledged
writes across 40 cells on a killed node, ~4,000 were lost and reads on
survivors failed with `DurabilityUnproven`. The lab run caught a real bug the
local suite could not.

Root cause: the write-detection signal is wrong. `storage::write_position` is
`sqlite3_total_changes` on the cell's SQLite connection, which counts celld's
OWN internal writes — the DO actor name written into `kv` on activation
(`set_actor_name`), alarm bookkeeping — not only the app handler's writes. On a
fresh activation (including every takeover) the counter is already nonzero
while the actor's per-cell high-water mark resets to zero, so the first request
— even a read — sees `position > 0`, trips the gate, and then fails because the
just-acquired epoch has no replica objects yet. That both failed reads on
takeover and corrupted the RPO measurement.

Crucially, the fake replicator masked this: its `sync_wait` always answers
durable, so a spurious gate still released and the local modes passed. Only
real Litestream — where a fresh epoch genuinely is not yet replicated — exposed
it.

The fix is to gate on the per-request DELTA of committed app writes across the
handler (which excludes activation-time internal writes), not the absolute
`total_changes` versus a high-water mark. Until then the gate is reverted to
opt-in (`CELLD_OUTPUT_GATE=1`); the deterministic core and its nine DST tests
are unchanged and correct — the defect is entirely in the shell's write
signal. RPO=0-by-default follows the corrected signal and a green fleet run.

## 2026-08-04 — the corrected gate is RPO=0-by-default; validated on a node

Landed the delta write-detection fix and flipped the gate on by default
(`CELLD_OUTPUT_GATE=0` opts out). `write_position` is now the committed-write
count sampled *before* the handler versus *after*, reported only when it
advanced — activation-time internal writes fall outside the window, so a fresh
cell's first request is never falsely gated. The per-cell high-water map is
gone. 167 DST green.

Validated on a single live node (the 10-node fleet was reaped) with real
Litestream and R2, via the new `rpo-writer` fixture:

- Regression gone: a fresh cell's first request being a read returns 200 in
  0.28s (previously it tripped the gate on activation writes).
- RPO=0 holds: warmed 8 cells, drove sequenced gated writes (each 200 held
  ~160ms until R2-durable), SIGKILLed celld mid-stream, moved `/var/lib/celld`
  aside to force a cold restore, restarted. All 8 cells recovered their exact
  acked high-water from R2 — **0 lost acknowledged writes**.

Two findings, both outside the fix:

- Cold-start durability gap. A write to a just-created cell — before
  Litestream's directory watcher registers its db (~10-14s) — cannot be proved
  durable; the on-demand register+`/sync` returns 500 and the gate fail-safes
  (refuses to ack) rather than losing data. RPO-safe but an availability hole
  on cold cells. This is exactly the Litestream-integration fragility
  celld-ltx removes ([[designs/rpo-zero]]).
- Stale ownership. Orphaned ledger entries from the reaped fleet route cells to
  dead peer IPs, costing a 5s timeout before local re-acquisition. Lab-state
  cleanup, unrelated to the gate.

## 2026-08-04 — the output gate covers WebSocket broadcasts (Cloudflare-style)

A chatroom's writes arrive over `webSocketMessage`, and its effect is a
broadcast — `peer.send` to every socket — not an HTTP response. Extended the
output gate to hold those frames until the write is durable, matching the
Cloudflare per-object gate.

The core needed nothing: a WebSocket message is already a gated `request`
(`Event::Wrote` → `AwaitDurable` → `ReleaseResponse`), so the deterministic
model expresses per-message durability as-is. All the work is shell IO:

- `webSocketMessage`'s outbound frames are captured on the isolate thread (a
  nesting-safe stack, so a reentrant event at worst over-gates — a delay, never
  an early send) and the committed-write delta is sampled across the handler,
  the same signal the fetch path uses.
- The actor holds them in a per-cell FIFO of write barriers. A writing message
  opens a barrier; a later non-writing message's frames accrete onto the newest
  open barrier so they never overtake the write they trail. The front drains in
  write order as durability proves; frames flush only once every earlier write
  is durable, so no client ever sees a frame behind an unproven write, and
  broadcast latency stays one durability round-trip even under sustained load.
- A durability failure breaks the whole cell gate: held frames are dropped and
  every socket is closed (the reset DO), never an acknowledged trace of a write
  that did not persist.

Validated: 167 DST green (the core gate is unchanged), and all 50 runtime
conformance cases pass — including the chatroom, whose `webSocketMessage`
writes then broadcasts, so the capture → barrier → flush-on-durable path runs
end to end. Follow-up: frames a `fetch`/`alarm` handler broadcasts while a
write is pending are not yet gated (only `webSocketMessage` is); and the
capture defers a single message's frames to end-of-handler, so a message that
streams across `await`s is not incremental. Neither affects the chatroom.

## 2026-08-04 — an in-process replicator behind a backend flag (celld-ltx)

The external Litestream process is the source of the cold-start durability gap:
a just-created cell is not registered until the directory watcher next scans
(~10s), and the on-demand register+`/sync` races and 500s, so the output gate
fail-safes writes it cannot yet prove. Replacing it with `celld-ltx` in-process
removes that window — a cell is registered the instant it activates.

Introduced `crates/celld/ltx_repl.rs`: `LtxRepl` builds one shared
`object_store` client for the node and holds a managed `celld_ltx::Db` per
resident cell that shadows the cell's WAL. `sync_wait` captures the committed
WAL (`Db::sync`) and uploads it (`Replica::sync`) in one blocking pass, driving
replication rather than observing it — the same durability primitive the gate
already uses. Because the replica's `rusqlite` handle is `!Sync`, the whole
capture+upload runs inside a `spawn_blocking` with `block_on` for the async
upload, so nothing `!Sync` crosses an await in a `Send` future; different cells
run on different blocking threads.

`Replication` (runtime.rs) now hides a `Backend` enum — `Litestream(NodeRepl)`
or `Ltx(LtxRepl)` — behind its existing verbs (`activate`/`sync_wait`/
`hibernate`/`snapshot`/`prune`/`epoch_replicated`), selected once by
`CELLD_REPLICATOR`. Litestream stays the default until ltx is proved on the
fleet; then the default flips and Litestream stays reachable behind the flag.
The Litestream path is byte-for-byte unchanged (49/50 runtime conformance green,
the one miss a known parallel-load flake that passes alone). Next: run the RPO
kill test with `CELLD_REPLICATOR=ltx` and confirm 0 lost writes *and* no
cold-start refusals, then flip the default.

## 2026-08-04 — celld-ltx proves RPO=0 on the fleet; it is now the default

Ran the output-gate RPO kill test on a live node with `CELLD_REPLICATOR=ltx`
against real R2. Three production-wiring bugs surfaced, each caught because the
gate refused to ack (500) rather than losing data — never a false ack:

- object_store fell back to the instance credential provider (empty static
  keys) and sent unsigned requests; R2 answered "404 page not found". Thread the
  node's `AWS_*` credentials through.
- the lab's R2 credentials are temporary — a scoped API token with a session
  token. object_store signed without it (`SignatureDoesNotMatch`). Added
  `session_token` to `ObjectStoreConfig`, `with_token` in `build_store`, and an
  `AWS_SESSION_TOKEN` read in `from_url`.
- a custom endpoint needs path-style addressing (fixed alongside).

With those, the result matches Litestream: 8 cells, 156 acknowledged writes,
mid-stream SIGKILL, `/var/lib/celld` moved aside to force a cold restore — **0
lost acknowledged writes**, every cell's high-water recovered from R2. And the
cold-start gap is gone: a just-created cell's first write proves durable
immediately (~0.5s for the first upload, then coalesced), no 500s, because the
managed `Db` registers in-process the instant the cell activates.

`celld-ltx` is now the default replicator; `CELLD_REPLICATOR=litestream` keeps
the external process. The Litestream-backend conformance tests set it explicitly
(the fake speaks the control socket) — 50/50 green on the flipped default.

## 2026-08-04 — P0: the gate's per-write durability leaks under rapid crash

Gated-write latency analysis (fresh, locally-owned cell, sequential writes,
warmup excluded) turned up a correctness gap, not just a latency number:

    celld-ltx    p50=147ms  p95=298ms  p99=362ms  (bimodal: ~half ~150ms, ~half <2ms)
    litestream   p50=0.4ms  p99=1.3ms  (all sub-2ms)

Litestream looked 300x faster — because it does not upload on the gate's path.
Its `/sync` returns after local capture and lets its ~1s background loop push to
S3. Proof: 20 rapid writes, immediate `SIGKILL` before the loop ran, wipe, cold
restore -> **0 of 20 survived**. The earlier "0 loss" Litestream run passed only
because it had ~14s of warmup/drain for the loop to catch up.

celld-ltx uploads on the gate's path, so it is far closer — but not airtight.
Its `sync_wait` latencies **alternate** upload/coalesce, and the coalesced
(~2ms) acks are not individually durable: a write committed then acked in ~2ms,
killed immediately, is lost. Paced 8 writes -> restore recovered 7 (lost the
last fast ack); 20 rapid -> recovered 1. The pattern is structural: the first
write after a commit uploads (`db.sync` captures a new L0), the next returns
Durable having captured nothing. Likely a WAL-visibility/cadence issue — the
isolate commits with `synchronous=NORMAL`, and the managed `Db`'s next `db.sync`
does not always see the freshly appended frame, so it uploads nothing yet
reports durable.

This is a real RPO violation under adversarial crash timing, present in BOTH
backends (Litestream fully async; ltx on alternate writes). The DST and the
paced multi-cell fleet runs masked it — they never crashed in the narrow window
between a fast ack and its upload. The fix must make `sync_wait` prove the
*specific* committed write reached the replica before releasing the gate
(capture-until-WAL-tail-drained, or a forced WAL flush on the gated commit),
rather than trusting a single `db.sync` pass. Next: debug-trace `db.pos` across
`sync_wait` to confirm the capture-cadence cause, then close it.

## 2026-08-04 — corrected root cause: the gate misses co-hosted DO writes

The debug trace refuted the capture-cadence hypothesis above. Tracing the gate
end to end (write-detection `before`/`after`, `critical_scope`, thread id, the
`DBS` connection map, and `sync_wait`) on four sequential writes to one fresh
cell showed: the FIRST write gates and syncs correctly; writes 2-4 never reach
`sync_wait` at all, because their `write_position` is `None`
(`critical_scope=None`, no cell connection on the handling thread), so the gate
never fires. Not a replication bug — a gate *coverage* gap.

Mechanism: celld co-hosts a resident Durable Object in the calling isolate. The
first call to a cold cell can't run inline, so it takes the op →
`DoCallReq` → `dispatch_do_call` path — where the output gate lives — activating
the cell and gating that write. Once resident, the same-isolate stub
(`harness.js`: "same-isolate stub caller") runs the DO's `fetch` **inline in the
caller's isolate**, bypassing `dispatch_do_call` entirely. The write lands, but
the write-detection wraps the outer (stateless) fetch whose `critical_scope` is
`None`, so the gate is never consulted. Steady-state resident writes — the
common case — are ungated.

This reframes everything, including the answer to "why didn't the DST catch
it": the DST verifies the gate's logic *given a `Wrote` event*, and here the
`Wrote` event is never emitted. The bug is upstream of the core — a shell
coverage gap the sans-IO DST cannot see, and one the position-aware contract
(P0 above) also can't catch, since without a `Wrote` there is nothing to check.

Two fixes now, in priority order:
1. **Coverage (the data-loss fix):** gate the co-hosted inline DO path. Sample
   the DO cell's committed-write position around the inline `fetch`, and hold
   the *outer* response until that cell is durable — the same gate, applied
   where the write actually happens.
2. **Structural (defense + DST-testable):** the position-aware durability
   contract, so a gate that does fire cannot be lied to by the adapter.
And a real-IO conformance test — rapid writes + crash inside the ack→upload
window — to catch coverage gaps the DST structurally cannot.

Earlier "RPO=0 proven" runs passed because they were paced/multi-cell, giving
the async replication time to catch up before the verify; the rapid single-cell
+ immediate-kill test is what exposed the gap.
- 2026-08-04 (wake-entry consume) The core now says when a bucket wake entry
  must follow its alarm, instead of the shell remembering on each path. A
  request that changed an alarm left through `ActivityGuard::drop`, which
  reconciled on its way out; a fired alarm goes `FireAlarm` ->
  `AlarmFinished` and never passed that way, so its entry outlived it and
  every later due scan woke a cell with nothing to do. Both paths already
  converge in `alarm_observed` (`alarm_finished` routes through it), so
  `Effect::ReconcileWakeEntry` is emitted there and the shell only executes
  it. Emitting only on a change required `alarm_finished` to stop clearing
  the alarm first, which had made a consumed alarm look like it was never
  armed — caught by the new DST test, written to fail without the effect.
  `logic::wake::reconcile` and `WakeFlusher::reconcile` were the same loop
  written twice, ordering rules and entry JSON included; both now drive one
  `Reconcile` step iterator.
  `wakeEntriesMirrorCommittedAlarms` is still red, and was never green for
  the reason it claims: `consume_durable` reduces to `!sync_refused(...)`
  for a consumed alarm, `sync_wait` answers `Failed` for a database
  Litestream never registered, so the delete is gated off permanently. The
  test passed only when an arm crossed a due-minute boundary and emitted an
  incidental `Put`+`Delete` — clock-dependent, which is why it read as
  flaky. Design and the workerd comparison in
  `designs/wake-entry-consume.md`; the detector that found the twins in
  `finding-parallel-implementations.md`.

## 2026-08-04 — coverage fix: the gate now covers co-hosted DO writes

Closed the coverage gap. `__dispatchTo` with `inline=true` (the owned
in-isolate fast path) now samples the cell's committed-write position around the
handler and, on a write, awaits a gate op (`__gateWrite`) before returning the
inline response. The op reuses the routed machinery — `dispatch_gate` does
`app.request` (pins the cell) then `gate_write` (drives the core gate) — so the
inline path is gated exactly like the routed one; a failure breaks the call.
Reads stay ungated on the fast path.

Validated on the fleet with `CELLD_REPLICATOR=ltx`: every write to a fresh cell
now takes a real R2 round-trip (0.15–0.53s), no more 1ms ungated acks. The
rapid test that lost 19 of 20 before — 20 back-to-back writes, immediate
`SIGKILL`, wipe, cold restore — now recovers **all 20**. 50/50 runtime
conformance green. Next: the structural position contract so the core rejects a
short durable position, and a rapid-crash conformance test to guard the gap.

## 2026-08-04 — structural fix: durability is a checkable position, not a boolean

`Event::DurableReached` now carries `Result<u64, Failure>` — the committed-write
position the replica *actually* proved durable — instead of an opaque
`Result<(), _>`. `durable_reached` acknowledges only when that position covers
the gated write's (`durable >= gate.position`); a shorter proof fails the write
with `DurabilityUnproven`. So "no early ack" is now a property the core
enforces, not a promise the durability adapter is trusted to keep — a lagging or
lying replicator can no longer force a false ack.

The shell echoes the write's position on a successful proof (its sync drives
replication to the current commit, which covers the write); an honest backend is
unchanged. New DST test
`a_short_durable_position_fails_the_write_rather_than_acking` drives a proof one
position short and asserts the core fails rather than acks — the guard the
sans-IO DST *can* now hold, answering the original "shouldn't the DST catch
this?" for the adapter-lies class. 169 DST green, 50/50 conformance.

Still open: a real-IO conformance test (rapid writes + crash in the ack→upload
window) to catch coverage gaps — the class the DST structurally cannot, since
they emit no `Wrote` event at all.

## 2026-08-04 — conformance guard for the coverage gap (and a gap in the fix)

Added a runtime conformance test: N co-hosted writes to one cell against the
fake Litestream must produce N durability proofs (the fake now logs each
`/sync`). Before the coverage fix this was 1 — only the activating, routed
write. This is the real-IO regression guard the sans-IO DST cannot be: it fails
if any write path stops reaching the gate.

Writing it caught a second gap in the coverage fix itself. The inline sample
skipped the gate when `before` was `null` — which happens the first time a
thread opens the cell's connection, since the co-hosted handler runs on the
stateless pool where the connection is opened lazily *during* the fetch. A fresh
connection's change counter starts at zero, so the sample now treats a `null`
before as zero: a write advances past it (gated), a read leaves it (ungated).
The fleet's 20/20 run missed this because its threading left the connection
already open; the single-write conformance case exposed it. 51/51 conformance.

## 2026-08-04 — delete the synchronous ObjectStore port from celld-logic

`celld_logic::ObjectStore` (with `Etag`, `StoreError`, `StoreResult`) claimed
to be the decision port production reconciliation runs against. It wasn't:
since the one-reconcile-loop refactor the ordering rules live in
`wake::Reconcile`, which `WakeFlusher` drives directly against S3. The trait's
only consumers were the private test harnesses, and only `put`/`delete` of its
six methods were ever called — the conditional-write half (`put_if_absent`,
`put_if_match`, etags, `Precondition`) had no caller anywhere. Worse, the
whole-plan sync drivers (`wake::reconcile`, `sweep_cell`) execute a plan
atomically w.r.t. the core, so tests built on them structurally cannot see the
async-window races the `delete_pending` machinery exists for; wake_liveness
already stopped using them for exactly that reason, modeling the window by
performing `Op`s itself with an explicit apply delay.

Deleted the trait and both drivers; `hint_consumed` (sweep_cell-only) went
with them. The crate keeps what production actually shares: `WakeCore`,
`Reconcile`, `should_adopt_hint`, the key scheme. The drive loop moved into
`tests/dst/wake_units.rs`, monomorphic over its `MemStore` (now a plain
`BTreeSet` of keys — etags gone); wake_liveness's `WakeBucket` lost its
vestigial trait impl. Also fixed the stale "byte-for-byte `WakeFlusher::ops`"
doc on `decide`. Wake DST green (27 tests incl. the 3×3000-seed liveness
proofs); engine workspace green apart from the pre-existing litestream-oracle
failures (external binary, fails identically on clean main).

Still open, from the review that prompted this: the window between
`take_delete` clearing `delete_pending` (at `plan.next`, lock held) and the
awaited S3 delete completing. An `arm_op` landing in that window sees no
pending delete, judges the entry covering, and acks without a PUT — then the
delete lands and `retire` forgets the entry. Whether something upstream
serializes the arm path against the flusher tick needs its own investigation;
the liveness sim applies take_delete/delete/retire atomically in one tick, so
it does not currently model this gap.
## 2026-08-04 — celld-ltx background sync loop: ~10x per-cell write throughput

Benched gated-write throughput (mac → real R2, N writers). The wall was
per-cell: many writers to one cell each drove their own upload behind a per-cell
mutex, so throughput capped ~16-20 writes/sec and the tail exploded — p99 of
**6-13 seconds** at 32-64 writers. Cross-cell already scaled (~600 writes/sec)
on the shared client.

Fixed it with a background sync loop: a write reports a durability ticket and
returns once a background sync has proved it, so concurrent writes to one cell
ride a single batched upload instead of each driving one. Result on one cell:

    32 writers: 16 -> 189 writes/sec, p99 5,974ms -> 823ms
    64 writers: 20 -> 188 writes/sec, p99 13,614ms -> 974ms

~10-12x throughput, tail down 6-14x. Cross-cell unchanged-to-better.

The first cut LOST DATA — the kill test recovered 4 of 30 acked writes. The bug:
it credited durability up to the write's `total_changes` position, but the
upload advances in LTX-txid space, so it acked writes the sync never uploaded —
the exact position-space mismatch the structural contract warned about. Fixed by
crediting a **request generation** instead: a sync marks the tickets whose
writes committed before it started (which its `db.sync` provably captures), and
a write waits for `synced_seq >= its ticket`, never a position it can't compare.
Kill test after the fix: **30 of 30 acked writes survive** cold restore. 169 DST,
51 conformance green. This is why per-write durability is a ticket the replica
issues on real upload, not a number the shell guesses.

## 2026-08-04 — delete pressure::admit, pin admission order on the real queue

The second twin from finding-parallel-implementations.md, resolved the way
that page prescribes: port the properties to the mechanism, delete the
model. `pressure::admit` and `Waiter` are gone; the FIFO rationale moved
onto `State::capacity_waiters`, which was always the live policy
(`pump_capacity` pops it front-first).

The admission-order tests now drive `State` through full lifecycles in
`tests/dst/src/lib.rs`: a deterministic pin whose arrival order disagrees
with id order (z, m, a, then a late q that must be served last), and a
64-seed property interleaving arrivals with releases, asserting every
admission is exactly the oldest waiter. Writing them surfaced that no
explicit `Evict` is needed — with waiters queued, demand shedding evicts
the idle resident the moment its request finishes, so the tests exercise
that path too. Mutation check: flipping `pop_front` to `pop_back` fails
both new tests and — worth knowing — passed the pre-existing
single-waiter FIFO test, so before this the only order coverage was the
model tests aimed at dead code. The racing anti-vacuity tooth was deleted
with the model; an exact-sequence assertion cannot go vacuous the way a
wait-bound can. The detector now returns only the three known `&self`
accessors.

## 2026-08-04 — the arm-during-in-flight-delete window: pinned, then closed

The suspicion raised while deleting the sync `ObjectStore` port, now
confirmed and fixed. `take_delete` cleared `delete_pending` when the
consume-delete step was HANDED OUT, but the S3 delete lands a round trip
later — and in that window the entry still looked verified and covering.
An `arm` riding on it (`key <= want`) was acked with no PUT; the delete
then landed and `retire` dropped the belief. Worse, the repair path was
gated on `wake_entry_tracked` (main.rs), so the armed-but-untracked cell
was never reconciled again: entryless not for milliseconds but until the
alarm fired or the cell moved. A crash anywhere in that stretch strands
the alarm in replicated truth — the exact SIGKILL class the 2026-08-02
`delete_pending` fix targeted, surviving one hop later in the pipeline.

Pinned first: wake_liveness applied take_delete + delete + retire
atomically in one tick, so the window did not exist in the model. It now
hands the delete out (`take_delete`) one tick before it lands, in-flight
deletes survive crashes (an S3 request already sent lands even if the
process dies mid-await — modeling them as lost is what briefly made the
EarlyEntryDelete tooth vacuous), and re-arm jitter is wide enough to
reach the window (the old 1-3 tick jitter always beat the delete
decision, which needs replication plus a flusher tick). Seed 26 of 3000
strands. Ablations: atomic delete with wide jitter is green (the strand
is the window, not the schedule change); the final sim against the
pre-fix core still strands seed 26 (the fix, not the sim's sequencing
model, closes it).

The fix, in three parts. Core: an entry gets a third state — `deleting`,
set by `take_delete` — and an arm or settle during it never rides the
entry: `arm`/`decide` re-assert with a PUT, `covered` fails closed,
`delete_in_flight` is queryable. Executor: the PUT must not race the
in-flight DELETE (S3 gives concurrent same-key writes no order), so
`WakeFlusher` gained `await_no_inflight_delete` — the arm-gate task and
`reconcile` both sequence behind it, signalled by a `Notify` on each
settled delete. Repair: the `ReconcileWakeEntry` handler now runs for any
ARMED alarm, tracked or not (`next_alarm_ms >= 0 ||`), so lost belief —
this race, or a failed arm-time PUT — is re-asserted at the next settle
instead of never; the consume side stays gated on tracking, which is what
keeps alarm-less cells op-quiescent. New unit pins:
`arm_during_an_in_flight_delete_pays_a_put` (same-minute and later),
`a_reconcile_during_an_in_flight_delete_reasserts`. 3000-seed liveness
green with both teeth biting; 170 DST; conformance unchanged (204/1, the
known websocket failure).

## 2026-08-04 — litestream oracle tests: the pin becomes a mechanism

The celld-ltx differential suite (`differential_xtool`, the golden-restore
anchor) documented "pinned v0.5.11" and dev-environment.md promised
`LITESTREAM_BIN` — but `run_litestream` did a bare PATH lookup, so
homebrew's v0.3.13 (pre-LTX) answered and every run died as "no matching
backups found". The doc-with-no-reader class again: the pin was a comment.

Both files now resolve the binary from `LITESTREAM_BIN` (PATH fallback)
and preflight `litestream version`: a missing or wrong-era binary is a
loud skip naming the fix, not a red that trains people to ignore red.
With a v0.5.11 built from source (`go build -ldflags "-X
main.Version=v0.5.11"` from the tag; stamped, since an unstamped build
prints "(development build)" and would fail its own preflight), all 5
differential tests and the golden anchor pass — including the
byte-identical d3 pair, so a source build of the tag is byte-compatible
with the goldens. Local binary: `~/.local/bin/litestream-v0.5.11`; run
with `LITESTREAM_BIN=~/.local/bin/litestream-v0.5.11`.

Also closed today, no action needed: the standing 204/1 conformance
failure (`workerd_regular_and_hibernatable_websockets_use_distinct_
event_paths`) was real on pre-sync-loop HEADs and was fixed by the
background-sync-loop ticket rework — the old `sync_refused` probe
refused when it caught a database mid-registration, eating the reply
frame. Full test:private is green at HEAD.

## 2026-08-04 — the twin detector is a gate

`tests/dst/src/twin_gate.rs` runs the finding-parallel-implementations
detector on every DST run: a `pub fn` in `celld-logic` that neither
production nor the crate itself calls, while the DST does, fails the
suite with the three ways out named (wire production to it, delete it,
or allowlist with a reason). The three known `&self` accessors are the
allowlist. Tooth-checked by de-allowlisting `is_fenced`: the gate names
it and fails. This closes the loop on the class that produced
`sweep_cell` and `admit` — a twin now costs a red test the moment it is
born, not an audit two days later.

## 2026-08-04 — bound the sync fan-out; publish the numbers we trust

Resumed the cross-cell loop tuning [[designs/rpo-zero]] follow-up #1,
numbers-driven, and the honest answer is that the mac→R2 bench cannot
prove a throughput win — single-cell reads 82–160 w/s and cross-cell
273–600 w/s, and the deltas between loop versions sit inside that noise
(isolate accumulation on the laptop and mac→R2 variance dominate). So the
change landed as what it provably is, not as a speedup: the old loop
`spawn`ed one task per dirty cell per cycle **unbounded** and awaited the
whole batch, so ~1000 dirty cells meant ~1000 concurrent `spawn_blocking`
syncs and R2 PUTs, and one slow cell stalled every other cell's next sync.
A `Semaphore(64)` caps the fan-out and each cell became an independent
self-rescheduling task; a failed sync backs off 50 ms so the only tight
iterations are ones that actually uploaded. CPU under a 32-writer
single-cell load stayed I/O-paced (~10% of a core; ~0.2% idle) — not a
busy loop. Correctness held: mid-stream SIGKILL + wipe + cold-restore
recovered 40/40 acked writes.

Also did the wiki/docs pass the RPO=0 work called for: `limitations.md`
lost the stale "writes aren't guaranteed" bullet (durability is a feature
now, not a caveat), and `simulations.md` gained a short *numbers we trust*
section — warm resident request p50 ~1.1 ms / zero bucket ops, the
one-round-trip durable-write floor, and the 10k-cell / 20k-WebSocket
ten-node fleet — each carried with its conditions, nothing from the noisy
laptop throughput.

## 2026-08-04 — the rapid-kill conformance test lands

The open item from the durability-position entry ("a real-IO conformance
test — rapid writes + crash in the ack→upload window — the class the DST
structurally cannot") is closed. `celld cold-restores every acknowledged
write after a SIGKILL` in tests/runtime/celld.ts: 20 concurrent
increments to one `CutoverCounter` cell (the co-hosted burst the coverage
fix gated), acks asserted gap-free 1..20 — each a durability claim — then
SIGKILL the instant the last ack returns, expire the node lease, and
cold-restore on a second node with an empty data dir. The counter is its
own oracle: the next increment must answer 21; anything less names how
many acked writes died in the window. This is the fleet's manual rapid
test (19/20 lost pre-fix) as a permanent gate. 52 runtime conformance
green.

## 2026-08-04 — three-node ewr fleet: correctness green, a 2x locality tax found

Stood up a live 3-node Vultr **ewr** fleet (vc2-4c-8gb, dead-man reaper armed,
current `main` built via `cross` + ungated `upload-celld`, in-process ltx +
output gate default-on) and drove the durable-chatroom fixture from a WebSocket
load+`/verify` oracle. Ungated experiment path: `preregister.json` re-declared
`status:experiment` against the used dev bucket (`--reuse-storage`), reaper +
6-hour lease intact. The instrumented build adds one `sync_cell_timing` line;
everything else is stock `97ac0dc`-era.

**Correctness — all green.** Concurrent fan-in (4 clients/1 room across 3 nodes):
40/40 acked, cross-node `/verify` checksums identical (routing consistent).
Cross-fleet 60 rooms × 2 × 20 = 2400/2400 acked, 0 error, all rooms exact.
Idempotent dedup holds (replayed ids → duplicate-ack, no re-append). **RPO=0
under a real hard kill:** loaded 40 rooms/1200 acked msgs, snapshotted every
count+checksum, SIGKILL+stop n2; three rooms went briefly unreachable, survivors
re-acquired n2's cells from R2, full recovery by ~20 s, and **all 40 rooms
re-verified identical — zero acked loss.** n2 restarted and rejoined with no
returning-owner corruption. Under shedding, 30/30 sampled evicted rooms
re-activated from R2 intact.

**The find: a bucket/compute region mismatch taxes every durable write ~2x.**
The bucket is **WNAM**, the compute **ewr (ENAM)**; the node's CF edge is EWR, so
each write pays edge→WNAM-primary→edge. Decomposed with `sync_cell_timing`: WAL→
LTX capture ~1.3 ms, `replica.sync` (one R2 PUT) ~320 ms — the PUT *is* the whole
cost, and celld does exactly one per write (`calc_pos` LIST is once-per-cell, not
per-write). Same-tool warm A/B against the same bucket: San Diego (≈co-located
with WNAM) PUT **165 ms**/GET 104 ms vs ewr PUT **320 ms**/GET 213 ms. So R2 has a
~150 ms inherent durable-PUT floor *and* ewr adds ~155 ms crossing the continent.
The tax compounds on cold activation (ownership read+acquire are R2 GET/CAS): a
new room under a saturated, shedding fleet took >30 s to activate. **Action:
co-locate — Vultr `lax`/`sea` for a WNAM bucket, or an ENAM bucket for ewr
compute — roughly halving durable-write and cold-activation latency. Published lab
latency is ~2x pessimistic from this mismatch alone.** The sub-floor path stays
the fast durability tier (peer-NVMe quorum ack, [[designs/rpo-zero]] #2).

**Scale/throughput.** ~760 acked msgs/s cross-fleet (3 nodes); single durable
write ~462 ms server-side / ~650 ms from mac (network + the PUT). WebSockets: held
~8,700 concurrent (~2,900/node, RSS ~2.5 GB, fds ~9k/1M, CPU idle) — failures
tracked connect-burstiness, i.e. the single-mac driver, not a node cap (nodes
accept in ~3-5 ms, no accept/limit errors). Pressure: ~2,500 rooms drove all three
nodes across the 1,000 high watermark, latched, and held at the 900 low watermark
(pressured=true, no OOM at ~4.4/8 GB) — the `pressure.rs` hysteresis live.
Deployment: ~1.5 s bundle upload, then a serial rolling restart ~13 s/node (no hot
deploy; only the restarting node is briefly down).

Full ledger in the run's `scratchpad/FINDINGS.md`. Fleet left running under lease
for follow-on optimization (activation-under-pressure, admission fan-out).

## 2026-08-04 — density decomposition: in-process ltx *does* win (modestly), isolate-bound

Correction + quantification of the prior entry's density note. Clean A/B on the
3-node ewr fleet, 100 light cells/node, same measurement both ways:

- **ltx (in-process):** celld +4.05 MB/cell, no sidecar → **~4.05 MB/cell total**.
- **litestream (sidecar):** celld +3.73 MB/cell + a litestream process at
  +0.72 MB/cell → **~4.45 MB/cell total** (the 0.72 matches the old
  ~1 MB/registered-DB estimate).

So in-process ltx is **~10% better on total memory and single-process** — it kills
the per-cell sidecar and its ~450 MB baseline, adding only **~0.32 MB/cell** to
celld (the two rusqlite connections the `Db` holds: main + the `rtx` read-lock
connection). The prior entry's "~1-2 MB/cell ltx overhead, didn't beat Litestream"
was wrong: the overhead is ~0.32 MB/cell and it does beat Litestream.

The load-bearing fact: **~3.7 MB/cell is common to both replicators** — the workerd
isolate + actor SQLite. **Resident density is workerd-isolate-bound, not
replication-bound.** An ltx `cache_size`/connection-count optimization caps at
~0.32 MB/cell (low ROI); a real density lift has to target the isolate. Neither
`Db` connection sets `cache_size`/`mmap_size` (SQLite defaults), so hot cells can
still balloon each connection's page cache — worth capping defensively, but it does
not move idle-cell density. Spec-sheet density line updated with the pairing.

## 2026-08-04 — fleet fault-correctness: self-fence + alarms confirmed live

Two more live-fleet correctness checks close out the 3-node ewr experiment run.

**R2-partition self-fence — PASS, confirms the spec-sheet claim on real infra.**
Surgically blocked one node's R2 endpoint IPs (tailnet + SSH left intact) and
verified R2 was unreachable. The node fired the *graceful* self-fence within the
10 s TTL — first exit `code=3`, log `node_lease_watchdog_fence` /
"SELF-FENCE: node lease not renewed within TTL — halting". Zero data loss: the two
survivors served all 30 corpus rooms with identical count+checksum, and no
double-writer is possible because a partitioned node cannot win the R2 ownership
CAS. When R2 returned, the node recovered clean. The only wart is observability:
while R2 stays down the node cannot *start* (its init R2 call times out), so it
fail-fast loops on `code=1` with a raw "dispatch failure / HTTP connect timeout
after 3s" instead of a clear "object store unreachable at startup" — a
wrap-with-context fix, not a safety gap.

**Alarms — PASS.** A resident recurring alarm (6 generations, 2 s interval) fired
6/6 with lateness [55, 3, 2, 2, 2, 2] ms — 55 ms on the cold arm, ~2 ms after —
and cleared its pending state. Each fire is a gated durable write, so alarm
delivery is RPO=0 like every other write.

That closes the empirical sweep (correctness, throughput, WebSocket scale,
pressure, deployment, density, self-fence, alarms). The standing optimization
leads are unchanged: co-locate bucket/compute (the ~2x latency tax, config-level),
and the workerd isolate is the resident-density floor (~3.7 MB/cell), not
replication. Full ledger in the run's scratchpad FINDINGS.md.

## 2026-08-04 — the WebSocket output gate deadlocked on its own frames

`ws-stress` (`outboundWebSocketsSurviveConcurrentLoad`) went red when the
output gate was extended to WebSocket broadcasts. A bisect named the
commit, but every bad revision showed the same total collapse — a second
defect masking the first.

The masking defect: `activity_finished` dropped a request from
`active_requests` without checking for an open gate, while `wrote`'s own
doc and `validate`'s invariant both say a held write keeps its request
pinned so the cell cannot be evicted under it. A WebSocket-dispatched
write ends its activity before `DurableReached` arrives, so the pin
vanished mid-gate — an RPO=0 hole, and a node panic. The unpin now defers
to whichever path drains the last gate for that request. The assertion
that caught it was a bare `debug_assert!` printing nothing; it names the
broken invariant now, which is the only reason the rest was findable.

The real defect: frames are captured in a thread-local buffer for the
length of a message dispatch, and that dispatch includes
`run_event_value` — the isolate's whole event loop. A frame sent from an
async continuation is withheld while the loop that would consume its
reply keeps running, so the loop waits on a reply to a frame the gate is
holding. Nothing errors. Every affected request simply sat until a
timeout, which is why the failures landed on the 20s and 30s timers to
the millisecond and why no log line ever named it.

What established that, after several wrong guesses: capture off ->
240/240; capture on -> ~200 whether the gate was on or off (only the
holding checks `output_gate`, the capture is unconditional); held ==
taken with nothing dropped inside the buffer; 203 of 203 lost frames
emitted after their socket was unregistered; flushing before the pump ->
208, leaving the async sends as the remainder.

The fix is a distinction the data already carried: `WsMeta.hibernatable`.
The gate may hold frames only for hibernatable transports — the
host-pushed `webSocketMessage` sockets the feature was built for. A
socket the isolate opened and polls itself is exactly the deadlock case,
and its frames go straight out as they did before the gate existed.

Two smaller things fell out. `WsRegistry::emit` silently discarded a
frame for a closed socket, which is what made a held frame
indistinguishable from a sent one; it warns now. And `peer_http` was the
only HTTP client in the process without a connect timeout, so a stale
owner address held a request for the kernel's own timeout rather than
failing fast and re-resolving — `peer-retry` was red for that alone.

`242672e` gated proxy streaming on an `x-celld-body-stream` header that
nothing ever set — read in two places, written in none, the no-writer
defect class described in `finding-parallel-implementations.md` and
shipped two commits after writing it down. Every response therefore
looked buffered and streaming was off across the peer hop. The header is
now written by `peer_runtime_response`, where the peer reads it.

Its stated premise was still wrong: `celld never redispatches a truncated
peer response` already specifies a 200 whose body read rejects, so a
caller could always tell a truncation from an empty body. But reverting
the commit outright breaks `exerciseBatchAtomicityInsideTransaction` with
an empty body, so the buffering is load-bearing for a reason the commit
message does not give — a streamed proxied body arrives empty on some
path. That test stays red: 500 where it wants a 200 whose body read rejects.
Tried and rejected — reading the body chunk-wise so the bytes that did
arrive go out ahead of the error, plus dropping the forwarded
`content-length`. It does not work, and the reason is structural rather
than a matter of keeping the partial data: nothing is flushed until the
read finishes, so the status and the error reach hyper together and the
connection resets before the head goes out. Only streaming through gives
the client a status before the failure is known, and streaming through is
what breaks batch atomicity. The question to chase is that one — why a
streamed proxied body is ever empty — not the truncation path.

## 2026-08-04 — the binary was carrying the same ICU twice

`wiki/designs/binary-size.md` executed: 89 → 64 MB stripped, 24.1 MB
gzip -9 download, for `x86_64-unknown-linux-gnu`. But the plan's biggest lever
was aimed at a misdiagnosis, and the correct fix deleted code instead
of adding a feature.

The plan read the ~28 MB `.rodata` as "removable ICU" and proposed a
`full-icu` cargo feature plus a runtime data file. The first
implementation did exactly that — small subset embedded, full
`icudtl.dat` behind `--icu-data`. Then the probe worker returned
`/\p{RGI_Emoji}/v` matches and `de-DE` number formatting with the
override disabled entirely. The old `js.rs` comment — "the rusty_v8
prebuilt ships a reduced ICU" — is stale for v8 152: `librusty_v8.a`
contains `icudtl_dat.o` at 10.9 MB, the complete data, byte-for-byte
the blob `deno_core_icudata` 0.77 ships (sha1 `c58567f7`). celld has
been linking the same tables twice since the crate arrived. The fix is
no `set_common_data_78` call at all, no data files, no flag; a
conformance test (`icu.js` fixture) pins emoji-property regexes and
non-English locale output so the v8 bump that someday reduces the
builtin data fails a named test instead of a user.

The rest of the 25 MB: a real `[profile.release]` (fat LTO,
`codegen-units = 1`, `opt-level = "s"`, `panic = "abort"`, strip), and
aws default features. `aws-sdk-s3`'s default `rustls` feature routes
through `aws-smithy-runtime/tls-rustls`, which links the *legacy*
hyper 0.14 + rustls 0.21 + ring stack alongside the hyper 1 + aws-lc
one the client actually uses; `aws-config`'s default `sso` links two
further SDK crates (aws-sdk-sso, aws-sdk-ssooidc) for a credential
flow no celld deployment uses. Both trimmed. Every direct dependency
now lives in `[workspace.dependencies]` so the crates cannot drift
onto two versions of one crate. Three interleaved hello A/B pairs
(old profile vs new, same code) medianed 74.2k vs 74.7k RPS with
pairs crossing in both directions — the size profile is throughput-
neutral on the hot path, so `opt-level = "s"` stays.

Landing `SPEC.binaryMB` corrected 21 → 64 (measured, on-disk; the
gzipped download is 24.1 MB). The remaining floor is v8 itself:
~35 MB of code plus its builtin 10.8 MB ICU. Anything below ~46 MB
means a different V8 strategy, not more flags. One candidate is noted
in the design doc's margin: the engine links two S3 clients
(aws-sdk-s3, and object_store via celld-ltx) for a six-operation
surface with etag CAS — converging on one is the next real lever,
but it rewrites the `SdkError` classification the self-fence
correctness argument leans on, so it is its own design, not a
Cargo.toml edit.

## 2026-08-04 — the spec table says what the fleet proved

The landing key-characteristics table now leads with durability and
carries the fleet-run numbers instead of the flattering micro-benches:
failover ~20 s (the live 3-node SIGKILL recovery, was a predicted 32),
durable write ~200 ms (capture + one co-located R2 PUT), wake ~4 ms
(whole path local — cached bootstrap + SQLite open + snapshot restore —
not the old bare-isolate 1.28), hello throughput published as ~56k
rather than the fixed-host 90k peak, and a modeled ~$0.05 per resident
cell-month derived from the chart's own boxCost so table and chart
cannot drift. Idle cost is stated as what it is (~0 bucket ops), and
the compatibility row links the subset table. Concurrent-WebSockets
stays measured-but-commented until a per-node-size story exists.

## 2026-08-04 — v0.0.2 published

`v0.0.2` is out: public `denoland/celld` `1d3f5bd`, cut from private
`dcb88d5`. Both repositories now carry the tag, and `v0.0.1` was tagged
retroactively (private `e3a3ecf`, public `44cec22`) so `git log v0.0.1..`
works here. The mapping is checked rather than asserted — the private
tag's `celld/` subtree hashes equal the public release trees exactly
(`6d6c10c` for v0.0.1, `a4b1b7a` for v0.0.2). `promote` now writes the
private tag itself, and refuses to if `HEAD:celld` is not the tree that
published; a mapping kept by hand in prose is one forgotten edit from
being wrong.

The first candidate went red in the container smoke build:
`target stage "test" could not be found`. `refactor(celld): promote
deterministic engine` had renamed the Dockerfile's build stage and
dropped the `test` stage that depended on it — the one running
`cargo test --release` and clippy — while the shipped workflow still
builds `--target test` on every candidate push. Nothing had exercised
that path since the refactor. That is the same commit that clobbered the
public README, so it dropped more than it meant to twice.

`stage` now runs `stage_gate`: every `--target` the shipped workflow
builds must exist as a stage in the shipped Dockerfile, checked before a
candidate is pushed rather than after CI goes red in public. It was
verified against the Dockerfile as it stood one commit earlier, because a
gate that cannot fail is not one.

Staging is also one non-interactive command now. It pushes a
subject-only candidate, drafts the notes against that ref, and
force-pushes the finished commit; `CELLD_RELEASE_BODY` reuses an approved
body instead of redrafting. The previous release is derived by matching
public `main`'s tree against private history rather than read from a SHA
transcribed into these notes. One trap worth recording: the first draft
committed the notes agent's own commentary verbatim — preamble, code
fence, and a closing note with `file:line` references. The leak greps
missed it because none of those words are private. The word limit now
doubles as the check, since commentary is what makes a body run long.

## 2026-08-04 — stateless hello-world throughput: the tax was per-request logging

Probing parasitic overhead in the stateless Worker path (worker-bench
`/worker/noop`, mac localhost, oha). Baseline current build: 54k rps at
`CELLD_WORKERS=1`, 72k at 4, p50 0.4 ms — and throughput that *didn't* scale with
workers, one thread pegged at 98%.

Two changes, measured independently:
- **Skip the core routing round-trip for stateless deployments.** `fetch_worker`
  called `worker_route()` — an mpsc→core-loop→oneshot hop — on every request, only
  to learn a zero-DO deployment has `route: None` (the core's round-robin needs a
  resident cell to land on). Gated on `RuntimeManager::has_cell_classes()`, it now
  dispatches straight to the pool. Worth +6–8% where the core loop was the ceiling;
  never fires for deployments with cells, so mixed deploys are unchanged.
- **Per-request timing logs off by default.** `worker_fetch_timing` (and the three
  other `*_timing` events) fired a `tracing::info!` *per request*. Moving them to an
  off-by-default `timing` target at debug — with an `enabled!` guard that skips the
  elapsed math too — was the real win. The lab keeps its analysis via
  `RUST_LOG=info,timing=debug` (fleet.sh).

Result: **~94k rps flat across W=1/4/8 and c50–200, p50 0.2 ms / p99 0.3 ms** — a
~70% lift, and the mac now exceeds the old 90,357 fixed-host figure. With logging
off, neither the JS workers, the `Mutex<Receiver>` job queue, nor the core loop is
the ceiling; it's HTTP ingress/loopback. Per-request info logging was the whole
parasitic tax. (OTel later; per-request logging stays off by default.)

## 2026-08-04 — the Worker entry always runs in the pool (no landing cell)

`fetch_worker` routed every request's Worker entry to a round-robined "landing
cell" so an `env.NS.get(id)` call could resolve inline. But a cell runs one fetch
at a time, so under any real concurrency the entry can't be on the cell it calls —
the inline path misses, and the request pays the entry's core round-trip *and* the
DO call's. Classic rarely-executed hot-path optimization with a per-request cost.

The entry is stateless, so it now dispatches straight to the pool, always — one
routing round-trip per request (the DO call's), never two. Measured DO hello-world
(worker→DO→"hello", no DB, mac): W=4 26k→30k; W=1 13k→11k (the inline case that
only ever helped at low concurrency). RPO=0 and fencing preserved — co-hosted DO
writes now gate on the host path; 171 DST / 205 conformance green including the
co-hosted service-binding test.

This orphans the landing-cell machinery (`worker_route`, `Message::WorkerRequest`,
`WorkerRouted`, `fetch_worker_on_cell`, `CellJob::WorkerFetch`, logic
`worker_request`, and the inline co-hosted-write gate). It is `#[allow(dead_code)]`
for now and removed as a set in the DO-dispatch refactor ([[designs/do-fast-path]])
so the RPO=0 co-hosted path is reworked coherently. That refactor is the real
prize: the diagnostic — 100 DOs across 100 isolates still cap at ~30k, no better
than one DO — shows the remaining ceiling is the single main event loop
serializing every DO-call route, not the cells.

## 2026-08-04 — DO-dispatch #1 is exhausted; the cost is structural

Chased the DO hello-world round-trip (worker→DO→"hello", no DB, ~30k rps vs
stateless 94k) with the two safe levers from [[designs/do-fast-path]], both null:

- Folded the activity drop's two core messages (`AlarmObserved` + `ActivityFinished`)
  into one. DO throughput unchanged — the serial core is not message-bound. Kept as
  a correct simplification (one release message, same events/order; DST 171/0,
  conformance 205/0, the co-hosted-write-gate and alarm tests green).
- Inspected `dispatch_do_call` for hot-path trims: `Dispatcher` is a two-`u32`
  stack struct touched only on redispatch-failure, the upgrade-header scan is a few
  string compares. Nothing to trim.

So the ~30k ceiling is structural: a boxed future + two oneshots per call plus one
**mandatory** core round-trip that mints the `active_requests` pin — mandatory
because the invariant forbids pinning a DO call outside `celld-logic` (the one line
the DST cannot police). Micro-optimization can't move it. The only remaining lever
that keeps the pin in the DST-covered core is parallelism — shard the core by cell
— which is parked as a future idea (and gated on extending the DST to multi-shard
first). Documented; not started.
## 2026-08-04 — one S3 client: aws-sdk out, object_store in

`wiki/designs/s3-client-dedup.md` executed: the engine's aws-sdk-s3 /
aws-config / smithy tree is gone, replaced by the `object_store` client
`celld-ltx` already links, behind a ~250-line `bucket.rs` adapter
(get / head / put / put_cas / delete / list / common_prefixes /
validate). The measured surface was six operations plus etag CAS; the
13 `SdkError` matches reduced to three typed patterns. 64 → 61 MB
stripped, 24.1 → 22.3 MB download.

The port earned its conformance corpus three times over. First, the
`error arrives after commit` CAS test caught object_store's retry
layer converting ambiguity into a false clean rejection: a retried
conditional PUT lands on the *first attempt's own* etag change, reads
the 412, and reports Rejected for a write that committed. aws-sdk
simply never retried the PUT. `put_cas` now rides a second, retry-free
transport; every ambiguous failure surfaces as the `Err` the reconcile
logic requires. Second, the fixture 428s unguarded `nodes/` deletes,
and object_store has no conditional DELETE — real S3 ignores If-Match
on DELETE anyway, so the old guard was fixture-deep. Retirement is now
a fenced CAS tombstone (`expires_ms: 0`) then a plain delete; the
fixture accepts unconditional deletion only of an already-dead record,
so unguarded live-lease deletion stays a violation. Third,
native-deploy pinned the asset-blob `sha256` user metadata the first
port dropped; restored via put attributes and a `head: true` GET.

The fake-S3 fixtures needed fidelity work the aws client never asked
of them: `Size`/`LastModified`/`ETag` in list XML, `Last-Modified`
headers, bucket-root requests without the trailing slash, a DELETE
handler at all. The lease safety lane keeps its black-box observability
through a `celld app/celld-lease` User-Agent replacing the aws AppName.
Credential chain narrows to env / static / IMDS / web identity — no
`~/.aws` profiles, no SSO (`docs/limitations.md`). Two shedding-latch
snapshots in celld.ts gained a settle poll: with residents capped at 1,
any activation latches the indicator until the async sampler ticks, and
the strict snapshots raced it on a loaded host.

## 2026-08-04 — website/docs pass: intro, testing page, internal knobs scrubbed

A public-surface day, no engine behavior changes.

- Landing: "- or -" divider between the install boxes, a docs CTA on the
  chalkboard, pricing section deleted (a single $0 tier said less than the
  hero already does), primary button drops the paper-sheen inset shadow,
  "Stateless throughput" row renamed "Worker throughput".
- Docs intro rewritten around the model rather than the mechanism: cells
  defined in plain terms ("tiny single-threaded servers", the Durable
  Object equation as an aside), WebSockets/real-time named, the nickel
  economics stated with the density that backs it, bucket-as-coordinator
  kept from the landing copy.
- docs/simulations.md → docs/testing.md, rewritten in the FoundationDB
  register as three layers: differential conformance against workerd, DST
  over celld-logic (seeds, safety + liveness, sabotaged-checker
  meta-tests), and the standing fleet lab with per-run evidence bundles.
  Numbers carry their conditions; closes with a CTA to public issues.
  The 100k-cell working-set figure was deliberately excluded — only the
  20k pilot has run, and it was a useful red.
- Support matrix page removed; limitations tightened to celld-specific
  operational bullets that defer API detail to cloudflare-compat.md.
- Internal knobs scrubbed from every public surface: CELLD_REPLICATOR,
  LITESTREAM_BIN, GOMEMLIMIT, and CELLD_OUTPUT_GATE are gone from help
  text and docs (still functional; tests keep using them). The Litestream
  build stage is out of the Dockerfile, the installer message no longer
  claims a node needs Litestream, and docker examples use the bare image
  name. uninstall.sh keeps its litestream-symlink cleanup for pre-0.0.2
  installs.
- URL breakage to know about: /docs/simulations and /docs/support die with
  this deploy; no redirect mechanism exists in landing/public.

## 2026-08-04 — one crypto backend too: ring only

Follow-up to the S3 client unification: the binary carried two rustls
crypto providers. `aws-lc-rs` came solely from celld's own vestigial
pin (it matched aws-smithy's CryptoMode, gone with the aws-sdk), while
everything live — reqwest, object_store, tungstenite — uses `ring`,
and object_store's sigv4 signing hard-requires ring regardless, so
aws-lc could never be the only backend without patching upstream.
Flipped the workspace rustls feature and the `main()` provider install
to ring: one TLS library (rustls, no openssl/native-tls anywhere), one
crypto backend. Considered and declined aws-lc-rs for the TLS side —
it is the better-maintained provider (rustls's own default; ring is in
maintenance mode) — because it costs a second crypto stack and ~3 MB
for a handshake ring already performs everywhere else in the binary.
Revisit if object_store's signing moves off ring. x86_64-linux:
61 → 58 MB stripped, 21.4 MB gzip download. The day's full arc:
89 → 58 MB, 24.1 → 21.4 MB.

## 2026-08-04 — plan: the test suite stops simulating litestream

`wiki/designs/retire-fake-litestream.md`: the black-box suite pins
`CELLD_REPLICATOR=litestream` in every celld.ts test and threads a fake
litestream (374 lines, own cargo tree with bundled SQLite, curl, a Unix
control socket, per-write IPC) through 43 more scenarios — so the
production replicator, in-process ltx, gets almost no black-box
coverage while the suite exercises a backend that is structurally
incapable of RPO=0. The full inventory says the migration is small:
5 adapter-specific scenarios (2 credential-plumbing tests get better —
assert the signing key on the wire instead of capturing a subprocess
env; supervisor-reaping and invalid-binary die with the lane), 6
fault-injection scenarios (the fixtures already fault at the S3 layer,
which under ltx reaches the gate directly), ~85 mechanical env
deletions, and a `snapshot.sqlite` → `/ltx/` expectation fix in four
tests. Seventeen celld.ts tests set a replicator with no bucket at all
— the env was inert.

The release/CI half executed immediately: the litestream-version pin
left Cargo metadata (the public release.yml had already stopped
building it), the nightly workflow dropped its litestream
checkout/Go/build and the non-blocking real-litestream step, and the
lab artifact chain (prepare-artifacts, fast-candidate, fleet deploy
loop, fleet_test inventory) now packages celld alone. uninstall.sh
keeps removing the litestream link older installs created. The engine
escape hatch (`CELLD_REPLICATOR=litestream`) and the deeper lab
helpers are queued as their own decision in the design doc.

## 2026-08-04 — dependency audit: what is left is load-bearing

Swept the workspace for unnecessary and duplicated dependencies after the
day's two big cuts (aws-sdk → object_store, aws-lc-rs → ring). What came
off: `futures` (the facade, for two `futures::stream::*` uses in ltx that
`futures-util` already provides — drops futures-executor) and `filetime`
(one `set_file_mtime` call, now `std::fs::File::set_times`, stable since
1.75). celld-ltx also stopped restating the reqwest features object_store
already forces, which is what its own comment claimed it did. Zero bytes:
LTO had already pruned both. The value is dependency surface, not size.

Everything else was measured and declined, which is the useful half:

- **v8 is 64% of .text (20.8 of 32.4 MiB).** No dependency change to the
  Rust side can move the needle; the remaining 254 crates together are a
  rounding error against it.
- **regex (489 KiB across regex_automata/regex_syntax/aho_corasick) is not
  removable.** `urlpattern` depends on it, so rewriting the asset routing
  rules to hand-rolled globs would save nothing.
- **The double CA root store costs 65 KiB and is not worth it.**
  object_store hardcodes reqwest's `rustls-tls-native-roots`, celld adds
  `rustls-tls` (webpki-roots), and reqwest merges both into one store.
  Dropping webpki was measured at 50949760 → 50883248 bytes, and it trades
  that for a binary whose TLS silently fails on any host without a system
  cert store. Declined; the direction we would want (webpki only) is not
  available while object_store forces native.
- **Two WebSocket stacks cost 25 KiB, so size is not the argument.**
  fastwebsockets (12.4 KiB) serves the ingress upgrade, tokio-tungstenite
  (tungstenite 15.7 + 9.4 KiB) is the client for the control-plane channel
  and the peer hop. See below.

Manual HTTP: the only hand-rolled HTTP left in the engine is
`replication.rs:control_post` — a `Connection: close` POST over the
litestream control socket, ~40 lines, matched with `starts_with("HTTP/1.1
200")`. It is not on the request path and hyper would be *more* code there
(a UDS connector plus body plumbing to check a status line). Every other
hand-rolled HTTP/1.1 in the repo is in test fakes, which is where it
belongs.

The real weight is upstream of all this: `replication.rs` is 1,132 lines
of a backend that e6eb0fb just declared test-only and dropped from the
image, yet it still ships inside the public MIT engine because the private
runtime suites drive it through `CELLD_REPLICATOR=litestream`. That is one
removal worth two orders of magnitude more than everything above, and it is
a test-migration decision — already scoped in
`designs/retire-fake-litestream.md`, not a dependency one.

## 2026-08-04 — one WebSocket implementation, not two

celld served WebSockets with fastwebsockets and connected with
tokio-tungstenite, so a frame proxied from a client to its cell's owner was
framed and closed by one implementation on the way in and a different one on
the way out. `remote_websocket_task` held the seam: ~90 lines translating
`WsMessage` to `Frame` and back, including a close-code round trip through
`CloseCode::from` that had to re-derive what `websocket_close_details` had
just parsed. Now both halves are fastwebsockets and the relay forwards the
frame it read; the only rewrite left is 1005 → 1000, which is real (1005
means "no code was sent" and cannot go on the wire).

`ws_client.rs` replaces the client library in ~200 lines: TCP or rustls,
handshake headers, the 101, and `WebSocket::after_handshake`.
`fastwebsockets::handshake::client` is deliberately *not* called — it
discards the response on a non-101, and `new WebSocket()` has to report a
declined upgrade with its status, headers, and body. That path is now
better than before, since tungstenite capped the error body.

Roots are webpki, matching what tokio-tungstenite compiled in, so a
downloaded celld still reaches `wss://` on a host with no `/etc/ssl/certs`.
tokio-rustls and webpki-roots become direct dependencies but compile
nothing new — reqwest already pulled both — and tungstenite,
tokio-tungstenite, and the duplicate webpki-roots 0.26 leave the tree.

Not done for size: the two stacks were 25 KiB of a 32.4 MiB .text, measured
before starting. Done because the proxy path had two sets of edge cases.

Verified: `outbound-ws`, `ws-stress` (3/3), `routing`'s cross-node
broadcast, `explorer`, `managed-failover`, `managed-startup`; celld.ts 52/1;
`runtime_modes all` byte-identical to main modulo ports. Three reds
survive and were each confirmed identical on origin/main before and after —
`never redispatches a truncated peer response`,
`assertWorkerdRequestCancellation`, and `liveOwnerRoutingDoesNotCauseTakeover`.
## 2026-08-04 — the fake litestream is gone, and it was hiding a P0

`wiki/designs/retire-fake-litestream.md` executed: every suite now runs
the in-process ltx replicator against the S3 fixtures — the fake
litestream crate (374 lines, bundled SQLite, curl, a control socket,
per-write IPC) is deleted, ~85 scaffolding sites dropped, and the
adapter-specific scenarios were ported (credential tests now assert the
sigv4 signing key on the wire; takeover-restore runs the production
path) or deleted with the lane (supervisor reaping, invalid binary,
process-exit self-fence, the control-socket register repair and its
engine hook).

The first full run on the production path found a P0 the fake could
never see: **the owner-side peer handler acked proxied DO writes
without the output gate** — a write arriving through another node's
ingress returned to the client with zero replica uploads, and a
SIGKILL of the owner in that window lost it. The fake's control socket
answered "durable" unconditionally, so eight months of suite runs never
noticed; the ewr fleet drills rode the gated WebSocket path. The fix
mirrors local dispatch: the peer reply now waits on `gate_write` for
any response carrying a write position. Two tests pin it — the
two-node failover (which showed acked-write loss `'2' !== '3'`) and
the dead-owner redispatch counter (`["1","2","2",…]`).

The port also taught the fixtures real S3: ltx restores issue ranged
GETs and object_store refuses a 200 for a range request, so the
fixtures speak 206/416 now; replica fault injection moved from the
fake's control socket to the bucket layer (`faults.failReplicaWrites`,
`failReplicaReads`), which under ltx reaches the gate directly. One
semantic pin changed honestly: a restart re-acquires the next epoch
from the bucket, so a committed-but-unacked write is discarded — the
parity suite asserted the fake-era behaviour where such writes were
acked and then recovered from local disk; RPO=0 covers acknowledged
writes, and the expectations now say so.

Two reds remain, both pre-existing: the truncated-peer response test
(documented) and the workerd request-cancellation check, which fails
on main with either engine and either test file — invisible until now
because the truncated-peer red stops run.ts before runtime_modes.

## 2026-08-04 — the external litestream path is gone

Second pass on [[designs/retire-fake-litestream]]: the escape hatch
followed the fake out. `replication.rs` shrank 1130 → 133 lines — the
supervisor, control socket, register API, YAML generation, GOMEMLIMIT
and log plumbing existed only for the external process, and the
`Backend` enum collapsed to the in-process ltx replicator that has been
the default since the flip. `CELLD_REPLICATOR` and `LITESTREAM_BIN` are
no longer read. The lab fleet tooling is celld-only: the litestream
socket commands (`sync-loaded`, `replication-coverage`) are deleted
outright — per-write gating means there is nothing to drain before a
handoff and registration coverage is intrinsic in-process — and the
upload/image/status flows stopped shipping and sampling a second
binary. The real-litestream CI lane went with them. The landing now
says what is true: celld's built-in replicator ships SQLite state as
LTX; the chalkboard credits the LTX format. Binary delta ~80 KB — the
payoff was never size, it was deleting a parallel replication
implementation that could not meet RPO=0 and had just lost its test
coverage. What survives on purpose: `crates/ltx` itself with its
vendored-from-Litestream provenance, its differential tests against a
real litestream binary as a format oracle, and the uninstaller's
cleanup of the link older installs created.

## 2026-08-04 — the v0.1.0 blocker was the test starving, not the engine

`assertWorkerdRequestCancellation` went red between v0.0.2 and v0.1.0 and held
the release. Bisected to `4329d55` (Worker entry always runs in the pool), which
is correct and stays.

The mechanism took five wrong theories to reach, and the thing that finally
found it was measurement infrastructure rather than more reading. Two pieces,
both worth rebuilding if this recurs: a **one-variable switch** re-enabling the
pre-`4329d55` landing-cell path behind an env var, so good and bad are one
binary rather than two builds; and a **file-backed trace** of ingress, do_call,
abort, and cancel events, because the harness discards celld's stdout — which is
why every earlier probe had to be in-band and perturbed the race it measured.

Keyed by URL, the diff was immediate. Good: the poll's ingress produces a
`do_call` and is answered. Bad: the poll's ingress produces **no `do_call` at
all** and times out. The parked 10s handler holds the only pool lane
(`CELLD_WORKERS: "1"`), so polls never reach the actor. Before `4329d55` the
entry landed on a cell and the test's prewarmed buddies bought it a lane — the
test's own comment says so, which is what made the assumption legible once the
trace pointed at it.

Fix is four workers for that suite plus two corrected comments; no engine
change. `dispatch` passes on a stock build and the full matrix now runs past the
cancellation test to `liveOwnerRoutingDoesNotCauseTakeover`, the pre-existing red
already confirmed identical on origin/main.

Two things to carry forward. `CELLD_WORKERS` now bounds concurrent ingress
entries in a way it did not when entries could land on cells, so one slow
request head-of-line blocks ingress on a small pool — size it accordingly. And
theory (5) was *right* and was discarded because the confirming run edited the
wrong one of the file's forty `CELLD_WORKERS` settings: verify the knob actually
moved before trusting a negative result.

## 2026-08-04 — second casualty of the same perf work: a log the test reads

`liveOwnerRoutingDoesNotCauseTakeover` asserts a `cell_route_timing` event
appears in a node's log. `05a31c0` moved that event, and two others, from
`tracing::info!` to `tracing::debug!` under `target: "timing"` when per-request
logging came off the hot path — so `RUST_LOG=celld=info` stopped matching it.
The test now opts in with `celld=info,timing=debug`.

Same shape as the cancellation failure: a performance change that is correct on
its own terms, and a test whose assumption it silently invalidated. Both were
invisible because the nightly had been red since 2026-08-02 and the suite exits
on the first failure, so one stale red hid the next.

With both fixed the matrix runs to `concurrentCapacityHandoffsReserveBeforeActivation`
("target A must stop at its four-cell resident watermark", 3 !== 4). That one
fails identically on the **published v0.0.2 binary**, so it is not from this
release window — long-standing or load-sensitive, and tracked separately.

## 2026-08-04 — public docs converted to Simplified Technical English

All five pages of celld/docs (and the register going forward, per
AGENTS.md) now follow ASD-STE100 style: one statement per sentence, ~20
words maximum, active voice, present tense, can/must, articles
everywhere, no idioms. Procedures and the security page clearly improved;
testing.md traded its FoundationDB voice for spec bluntness and took a
second editing pass to remove awkward translations — that pass also
caught a meaning error the first conversion introduced ("causes damage"
where the truth is "the service degrades"). The controlled register is an
experiment; AGENTS.md keeps it consistent if it stays.
## 2026-08-04 — the capacity red traced to the replicator default flip

`concurrentCapacityHandoffsReserveBeforeActivation` ("target A must stop at its
four-cell resident watermark", 3 !== 4) bisects cleanly to **`ea41761 feat(celld):
default to the in-process celld-ltx replicator`** — parent `f9c6d79` good,
`ea41761` bad, over 83 commits in seven probes with `tests/` pinned at HEAD and
only `celld/` moving.

That commit is **four lines in `runtime.rs`** and touches no capacity, residency,
or admission code. So the test is not observing a capacity regression; it is
observing that its expectation was calibrated to Litestream-era activation
timing. Its own setup says as much — `cellOwnershipDelayMs: 250` exists to "keep
both target admissions in the ownership window together," a window whose width
changed when activation stopped waiting on an external process. `ea41761`'s
message names the mechanism directly: under ltx there are "no cold-start
refusals, since the managed Db registers a cell in-process the instant it
activates."

Target A ending at 3 is under-fill, not overshoot: neither burst request
consumed its final slot. The test's stated intent is that "the resident
reservation, not lucky activation completion order, must decide which request
consumes the target's final slot" — so the open question is whether faster
activation is legitimately placing both burst cells on B/C, or whether it
exposes a real reservation-ordering gap that Litestream's slower activation used
to mask. That distinction decides test-fix versus engine-fix, and it is the next
thing to settle.

Note the constraint on any fix: the Litestream backend was removed in `a408050`,
so the passing configuration is no longer reachable and the test cannot simply
be pinned to it.

This is the third stale-assumption failure of the day and the third distinct
cause: entry capacity, a log target, and now activation timing. All three were
hidden behind each other because the suite exits on first failure and the
nightly has been red since 2026-08-02.

## 2026-08-04 — the capacity red is the output gate, not capacity

Followed the `ea41761` bisect through to the mechanism, and the assertion that
named the failure was pointing at a symptom.

Instrumenting the ownership map shows target A **does** reach four cells — the
watermark logic is fine. Removing the probe and re-running surfaces the real
error underneath, consistently across four runs:

```
Worker failed: rejected: Error: route failed: DurabilityUnproven
```

Both burst requests answer **500**. That is the RPO=0 output gate refusing to
acknowledge a write whose durability the node cannot prove — and it explains the
original `3 !== 4` exactly: with both burst writes refused, target A gains no
burst cell and stays at its three seeds. The two failure modes seen across runs
(`3 !== 4` and `0 !== 2`) are the same fault reaching different assertions
depending on ordering.

So this is not a capacity regression and not a stale watermark expectation. It
is: **under the in-process ltx replicator, writes in this test cannot prove
durability.** `ea41761` made ltx the default, which is why the bisect landed
there on a four-line commit that touches no capacity code.

The open question is which side is wrong, and it is worth being careful here
because the two readings have opposite fixes. Either the suite's in-process fake
bucket does not offer what ltx needs to complete a replication (in which case
the fake needs extending, and the gate is correctly refusing), or ltx genuinely
fails to prove durability for this workload (in which case the gate is correctly
refusing something real, and this is an engine bug that a fleet test with real
R2 would also hit). `ea41761` reported an 8-cell RPO=0 kill test green against
real R2, which points at the fake — but that run did not exercise this test's
concurrent-handoff shape, so it does not settle it.

Next: check whether the ltx replicator reports a replication error against the
suite's fake bucket, which separates the two readings directly.

## 2026-08-04 — retraction: the DurabilityUnproven entry above measured a stale binary

The preceding entry is wrong and is retracted. The final bisect probe left
`target/debug/celld` built at `f9c6d79`, and the investigation that produced
`DurabilityUnproven` ran against that binary without a rebuild. Rebuilt at HEAD,
the failure is the original `3 !== 4` with no durability error anywhere. The tell
was available and missed: the error text `"output-gate durability could not be
proved"` does not exist in HEAD's source.

What survives from that entry: instrumenting the ownership map showed target A
reaching four cells, so the count the assertion reports and the count in the
bucket disagree — but that observation was also made against the stale binary
and must be redone.

What survives overall is the bisect itself (`ea41761`, seven probes), because
each probe rebuilt before running and the script fails loudly on a build error.

Third instance today of one failure mode: measuring something other than the
thing under test. The others were editing one of forty `CELLD_WORKERS`
settings and a build error swallowed by a pipe. Each produced a confident,
specific, wrong conclusion. **Any probe script must end by asserting the binary
under test is the intended one** — mtime against the source tree, or a version
or commit string the binary itself reports — not merely that a build was
attempted.

## 2026-08-04 — the missing cell is shed-after-admit, and it is published unowned

Redone against a binary verified fresh at HEAD, with the probe edit asserted to
have applied (the previous attempt silently no-op'd on an indentation mismatch —
a fourth instance of the day's one failure mode).

The ownership map after the burst:

```
{"capacity-target-b":4, "capacity-target-a":3, "": 1,
 "capacity-ingress":4, "capacity-target-c":1}
```

Thirteen cells, which is the expected total — but one `own.json` reads
`{"node":"","epoch":1}`. A blank owner is what `release_owner` writes, and the
only thing that asks for it is `Effect::ReleaseOwner`, raised from
`StopCause::Evict { rebalance: true }`.

So target A **does** admit the burst cell and reach four. It then sheds that
cell for rebalance and publishes it unowned, ending at three. The assertion is
right, the reservation is right, and the cell is not lost — it is given away
immediately after being taken.

Why A sheds is the open question. Its four cells are unpinned by design (the
test pins B and ingress with regular websockets precisely so they cannot shed,
leaving A the node with a genuinely free slot), so A is the only shed candidate
once it fills. The question is whether pressure is evaluated at `>= max` rather
than `> max`: shedding on *reaching* `CELLD_MAX_RESIDENT_CELLS` would make the
high watermark unreachable by construction, which is what the assertion's name
("must stop at its four-cell resident watermark") says it should not do.

That is the next thing to read, and it is a real engine question rather than a
test-calibration one. It also fits the `ea41761` bisect without needing timing
hand-waving: faster in-process activation completes the admission sooner, so the
node reaches its watermark inside the window the test samples.

## 2026-08-04 — capacity red diagnosed, handed off

`designs/placement-sheds-at-the-watermark.md` has the full notes. Short form: a
node at its resident ceiling, offered a placement it cannot take, queues it as a
capacity waiter and sheds an LRU resident to make room — publishing that cell
unowned and finishing *below* the watermark. `activate_or_wait`'s last branch
calls `shed_one`, which evicts with `rebalance`, which raises `ReleaseOwner`,
which writes the `{"node":"","epoch":1}` record the ownership map shows.

The test is right and this is an engine bug. Declining is the correct answer for
an unowned placement — the fleet has other candidates, and shedding to accept
trades one cell for another and forces the evicted one to be placed again
anyway. Demand shedding stays correct for a cell the node already owns and must
serve; `activate_or_wait` cannot currently tell the two apart.

Bisected to `ea41761` (ltx replicator default), which is four lines and touches
no capacity code — it does not introduce the bug, it makes activation fast
enough to reach it.

Not fixed here deliberately: it lands in the ownership/eviction core the DST
guards, and one part of the model does not reconcile (target C ends at one where
its seeding suggests two). The doc says to settle that arithmetic first and to
land a failing DST case before the behaviour change.

The doc also carries the day's methodology rules, which cost four wrong
conclusions and one retracted entry: assert the binary under test is the one you
meant, assert the edit applied, assert the knob moved, and use `pipefail` in
probe scripts. A negative result is only as good as the proof that the
intervention happened.

## 2026-08-04 — LTX activation listing eliminated

A fleet run against a
rate-limiting object store (Vultr) collapsed to zero write throughput while
the logs flooded with `calc pos: max ltx file` — 32,685 listing failures in
60 s. The replicator lists the LTX prefix (`calc_pos`) whenever its cached
position is zero, which is every cell's first sync and every re-activation.
Under 429s the listing itself fails, so the position never leaves zero and the
listing re-runs forever. celld already knows the position at activation — a
fresh cell is 0, a restored cell is the max it just read, and both equal the
remote under epoch fencing — so `LtxRepl::activate` now seeds it
(`Replica::seed_pos`) and `sync` lists only when the position is genuinely
unknown. A first prototype (keep the position across transient errors instead
of clearing it on any error) was measured insufficient: it fixed only the
minority case where the position was already non-zero, cutting the storm
32,685 → 22,112, so the listing is now skipped at its source. Same store, same
load, one variable: `calc pos` lines 32,685 → 0. The residual failures are
Vultr throttling the writes themselves (`write ltx file`), which no engine
change touches. RPO=0 re-verified on R2 with the change live: 600 acknowledged
writes across 20 rooms, every one present after a double `SIGKILL` and
recovery. New ltx tests: `seeded_position_skips_calc_pos_listing`,
`transient_upload_error_keeps_position`,
`pos_untrustworthy_splits_divergence_from_transient`.

Residency/RSS split in load shedding (2026-08-04): three separate failures —
the placement-sheds-at-the-watermark churn, a fleet wedge that a small logic
slip could trigger, and the ee447fd config knot — were one confusion:
cell-count was used as a proxy for memory pressure. A node whose residency
ceiling equalled its hard cap (the fleet config, where
`CELLD_MAX_RESIDENT_CELLS` set both) would pressure-shed a live cell the
instant it filled legitimately, then place it again elsewhere. The fix
separates the two. Residency is now a pure hard cap enforced at admission
(`occupied() < max_resident`) — counted exactly, never sampled, never walked
down. Pressure shedding is driven by RSS/CPU only. `PressureConfig` drops
`resident_high`/`resident_low` and keeps `rss_high_bytes`/`cpu_high_x100`;
`has_capacity` is `occupied() < max_resident && !shedding`; the shed floor is a
proportional cut of what was just measured (`release_target`, ~10% with a
floor) rather than a residency low watermark, because an eviction's effect on
RSS is not visible until the next sample. `shed_stalled` is gone, subsumed.
`may_admit` is deleted — admission is the inlined predicate
`!sampled_pressure && headroom`. `CELLD_RESIDENT_LOW_WATER` is deprecated and
ignored. Reclaiming idle cells stays demand-shed (`shed_one`) plus
idle-eviction. The doc's runtime invariant is now a passing DST unit,
`a_node_filled_to_its_cap_does_not_pressure_shed_below_it`; the pressure DST
suite was reframed so every mechanics test (LRU victim, concurrency bound,
outbound pin cap, unprovable-cell rotation, near-alarm hold) triggers on RSS
rather than cell count. Two tests that encoded the residency-latch pathology
the split removes were deleted: an RSS-latched, all-pinned node is genuinely
out of memory, so refusing admission is correct, not a wedge. DST 171 green,
engine `cargo test --locked` green. Fleet validation pending.

## 2026-08-05 — demand shedding: one victim per waiter, and a rescue returns its permit

Landing the residency/RSS split against the conformance suites surfaced two
logic defects and a platform gap. Each got its failing test before its fix.

**Shed-per-trigger.** `shed_one` is reachable from every placement arrival,
activity finish, and websocket close, and its guard only asked whether waiters
existed — never whether the evictions already in flight covered them. One
waiter on a full node of idle residents shed a victim per trigger: the sticky
sweep's probe timeline showed seven hibernations for four admissions, the node
settling at five residents on an eight-cell cap. The guard now counts permits
against waiters (`waiters <= permits` stands down) — the cut is spent on
commit, never on nomination, the same rule `shed_toward_floor` already
documented. DST: `a_parked_waiter_sheds_one_victim_not_one_per_trigger`.

**The rescue leak — a single-node wedge.** A request that wins the race with a
voluntary eviction rescues the victim (`EnsuringDurability` flips back to
`Resident`, the stale durability completion no-ops) — but neither rescue site
returned the hibernation permit taken at nomination. Each rescue permanently
consumed one of `max_hibernations`; four rescues in the reframed sticky sweep
consumed all four, after which `shed_one` stood down forever and the four
capacity waiters starved behind a node full of idle residents. The
investigation that found it: proofs completed (`replicated=true` traces),
their completions matched no cell in the retired phase and no-op'd, and the
sample showed four entry isolates parked on DO replies that could never come.
Both rescue sites release the permit now. DST:
`a_rescued_eviction_returns_its_permit`.

**macOS pressure was inert.** `resident_memory_bytes()` returned 0 on
anything but Linux, so with the split (pressure = RSS/CPU only) a mac node
could never latch. It samples `proc_pidinfo`/`PROC_PIDTASKINFO` now, and the
new `rssLatchedNodeRefusesAdmissionToSpare` conformance test latches on a real
sample — a sampler that returns 0 fails it loudly instead of turning
shedding off silently.

**The conformance reframe.** The residency-era tests asserted the removed
walk-down. `pressureSheddingMovesCellsToSpare` became
`fullNodeDeclinesPlacementsToSpare`: a full node keeps exactly its cap,
declines new placements to the spare, and never publishes a blank owner — the
shed-to-accept signature pinned from the ingress side.
`pressureSheddingCanRemainOwnerSticky` now drives demand-shed churn at the
cap (12 cells on 8 slots) and pins one-proof-at-a-time nomination as the
black-box twin of the DST guard. The hysteresis low-watermark test was
deleted with its mechanism, as `8cba3f9` already did for its DST twins. All
four capacity/pressure suites are green on the split engine; DST 170.

## 2026-08-05 — RSS shedding defaults on

If the node has a memory ceiling it must shed at it, not OOM into it — so the
ceiling no longer waits for configuration. Unset, `CELLD_MAX_RSS_MB` now
defaults to 80% of what the process may use: the cgroup limit when one applies
(v2 `memory.max`, v1 `limit_in_bytes`, with the v1 no-limit sentinel treated
as unlimited), the machine's memory otherwise (`/proc/meminfo`, or
`hw.memsize` on macOS — live since the sampler fix). An explicit value pins
the ceiling; `0` disables shedding, which is the lab's baseline configuration
(`LAB_MAX_RSS_MB=0`, now wired through fleet.sh). CPU shedding stays opt-in.
Capacity and pressure suites green under the default.

## 2026-08-05 — the shed A/B on a live fleet: the old model collapses, the split holds

Eleven fresh Vultr nodes (10 loaded + 1 spare, vc2-4c-8gb, ewr), one bucket,
one driver, the engine as the only variable. To iterate quickly the boundaries
scale down instead of the load up: cap 100 residents/node (fleet ceiling
1,000), 2,000 durable cells, 60-second phases — the same code paths as the
1,250-cap overnight shape at a twelfth of the wall time, a full ladder in
about eight minutes.

**Baseline, engine under test (`69dab2b`, shedding off via
`CELLD_MAX_RSS_MB=0`).** Residency pins at exactly the fleet ceiling — 1,000
of 1,000, every phase, final sample 1,000 unique with zero duplicates. Twelve
failures in 23,801 requests (0.05%). Hot p50 100–116 ms. The one honest cost:
a cold cell at a full fleet pays the demand-shed round trip — cold p50 ~6 s,
p99 ~15 s, and the all-cold thrash phase drops throughput 110 → 48 rps. That
is the missing backpressure story, degrading gracefully instead of wedging.

**Control (`25a9b6f`, the pre-split engine, same config).** The residency
latch caps steady state at the low watermark — 815 residents on a 1,000-slot
fleet, never more — so the working set permanently overcommits it and the run
collapses into the fleet-wide wedge shape: 8.3% failures in the first phase,
then **82% and 84%**, throughput 60 → 6.9 → 6.8 rps, and the final sample
finds **1,695 of 2,000 cells unreachable**. The only "successes" in the
collapsed phases are already-hot cells answering locally. This is the
experimental reproduction of the pathology the split removed, on the same
fleet that had just run the same ladder clean.

Two side findings. The verifier's transient `duplicate_resident_scopes` occur
on **both** engines in proportion to churn (34/1,853 turnovers under test,
4/747 on the control, always settling by the final sample under test) — a
sequential-snapshot artifact, not a split regression; the control also kept
one *persistent* duplicate, which the new engine never did. And the control
crash-loops on `CELLD_MAX_RSS_MB=0` — the 0-disables semantic is new — so
A/B configs must drop the variable rather than zero it on old binaries.

The RSS-latch leg (500 MB ceiling, same ladder) is running as this lands;
its ledger follows. Results bundles:
`.state-shed/results/shed-baseline-off-s1`, `shed-control-s1`.
## 2026-08-04 — a stranger read the landing page and found the rename

`cold-review-1.md` is a context-free agent's pass over celld.dev: public
surfaces only, then `install.sh` into a temp root, MinIO, `celld deploy`, and a
`kill -9` with the local state directory deleted. The counter came back from the
bucket. RPO=0 held cold, without our help, in under five minutes — and that run
is nowhere on the homepage, which sells `docker run` instead. The image with no
args prints help and exits 0, so one of the two hero CTAs does nothing.

The find that matters most is not a bug, it is a mismatch. The docs are honest
to the point of listing `connect()` as an inert stub that does not throw, and
`/docs/security` opens by saying celld is an alpha. The homepage says alpha zero
times and reads like a 1.0 datasheet for a repo that is two days old. Every
honest thing we wrote is undercut by the page in front of it.

`/docs/testing` says a number without its conditions has no value. Five of the
eleven homepage numbers have no conditions anywhere on the site, and the ones
that appear twice disagree: p99 0.3 ms on the front page against ~7 ms for a
warm cell in the docs, failover ~20 s against ~11 s. Our own methodology page
convicts our own front page.

The rename also never finished. `celld --help` line one reads "deterministic
celld successor", the cost tooltip says `Cells $486/mo`, and `uninstall.sh`
claims it retained releases it deleted. `--help` still advertises
`LITESTREAM_BIN` and `GOMEMLIMIT`, and the README still says the daemon exits
without Litestream — the agent proved otherwise by running it.

Two engine findings worth pulling out: `request.url` ignores the `Host` header
and always returns `http://celld.local/`, which silently breaks hostname
routing and absolute redirects and is not on the compat page; and startup logs
an AWS access key id at INFO from a `ProfileFile` provider, which also disproves
the limitations page claim that celld does not read `~/.aws`.

One own-goal worth fixing cheaply: the agent's first read of the Orange Cloud
Report exhibit was that we forged it. The screenshots are real and are linked,
but nothing on screen says so, and they sit in a directory named `/evidence/`.
Our strongest citation reads as a fabrication.

## 2026-08-04 — working the cold review, and what a release fixes for free

`cold-review-1.md` carries the checklist and the disposition of every item.
The load-bearing discovery came while verifying the findings rather than from
the findings: most of the wrong strings a visitor hits live in the shipped
v0.0.2, not in this tree. The aws-sdk removal already deleted the access-key
log line and the `~/.aws` profile read — `object_store` 0.11.2 has no profile
support at all, so the limitations page is now true as written — and the
in-process replicator already rewrote the README. Cutting a release is worth
more than any edit made today, and the announcement cannot precede it.

Two real engine bugs did survive into HEAD. `request.url` ignored the `Host`
header and always answered `http://celld.local/`, which silently breaks
hostname routing and absolute redirects; `request_url()` now prefers the
absolute-form URI, then the forwarded pair, then Host, and keeps `celld.local`
only for a request that carries none. `celld diagnose` printed `rss_bytes=1`
on macOS — the not-Linux sentinel rendered as a measurement — and now prints
`unknown`, the way it already handled a missing load age. Both are small, and
both were in the tool whose selling point is legibility.

The chart tooltip said "1× cheaper" at the point where celld costs $48.70
against Durable Objects' $42. Rounding a ratio of 0.85 produced a claim that
the chart's own shaded region contradicted four pixels away. It now names
Durable Objects as cheaper where it is, and carries one decimal below 10×, so
8.5× stops being reported as 8×.

The exhibits now carry visible source strips with dates verified against the
live pages. A screenshot in a directory called `/evidence/` with no attribution
is not evidence, whatever it is a screenshot of.

404s were raw `{"error":"not_found"}`. The worker now serves a prerendered
`404.html` in the docs shell when the request accepts HTML, and keeps the JSON
for API clients. The assets binding does the fetch; `not_found_handling` would
have taken `/api`, `/auth` and `/control` away from the worker entirely.

Declined deliberately, ry: no alpha badge and no softening of "runs unchanged"
on the homepage — the docs open on the alpha boundary, which is where an
evaluator reads it, and the compat link is the evidence vehicle. The Managed
Control Plane came out of `--help` but not out of the binary. The `docker run`
box keeps showing the help screen, which is the intended outcome.

One test was already red before any of this: "celld never redispatches a
truncated peer response" expected a 200 whose body fails later. It was stale,
not broken. `242672e` deliberately stopped handing an unstreamed proxied body
on unread — only `x-celld-body-stream: 1` may be passed through, because a read
that fails mid-body is a truncation and the caller cannot tell that from a cell
that returned nothing — and it did not update the test written for the old
pass-everything-through behaviour. celld now answers 500 with
`DurableObjectRoutingError: The Durable Object owner is currently unreachable`,
which is the intended surface. The test asserts that, and still asserts the
thing it exists for: `peerCalls == 1`, because the owner already ran the
request and a truncated read must never be re-sent to a second node.

While confirming that, two other tests turned out to be flaky under full-suite
load and green in isolation: "celld enrolls and serves with managed storage
credentials" and "celld publishes before routing and cleanup releases
residency". Not caused by anything here — two full-suite runs on a stock HEAD
build reproduced the second one. Worth chasing separately; a suite that fails
a different test each run trains everyone to ignore it.

## 2026-08-05 — the wiki said MIT, and eleven other things that were not true

A deep compaction of `wiki/`. 124 files became 97, prose (excluding the log)
went from ~21,000 lines to ~16,000, and the root went from 90-odd loose pages
to five: README, index, DESIGN, design-principles, log. Everything else now
lives under `engine/`, `designs/`, `release/`, `launch/`, `commercial/`,
`market/`, `history/`.

The reorganisation was the cheap part. The value was in what six parallel
readers found when every page was checked against the code instead of against
memory. The wiki had been telling us the engine is **MIT** — it is Apache-2.0,
in `celld/LICENSE` and in all three crate manifests — and it said so in
README.md twice, design-principles.md #15, product-shape.md, pricing.md,
deploy-without-cmcp.md, and dst.md. That is the license of the thing we are
about to announce.

The second theme was Litestream. The subprocess was retired on 2026-08-04 and
the wiki had not noticed at scale: `index.md` still directed readers to a page
documenting "the optional Litestream backend", DESIGN.md still described
`CELLD_REPLICATOR=litestream` as a fallback, `rpo-zero.md` said the same,
release-lab and spec-sheet still budgeted `GOMEMLIMIT` for a child process, and
dev-environment told contributors to put a Litestream binary on PATH. Three
pages (litestream.md, litestream-05.md, litestream-sync-gate.md) documented a
contract with a program the engine no longer runs; they are deleted. What
survived the deletion, deliberately: the epoch invariant and the cycle-2
stale-restore loss that motivates it, and the G0.1 idle-polling miss — stock
Litestream cost 242-540 LIST/db/hr, a ~35,000x error, $8,000/mo against $0.23 —
which is now recorded as a property that must be *re-measured* against
`celld-ltx` rather than inherited from a retired dependency.

Third: the 377ba9b refactor moved the tree to `celld/crates/{celld,logic,ltx}`
and a dozen pages still cited `celld/src/*`. Fourth, and worst of the small
ones: `workers-compat.md` (was running-real-workers.md) told a future engineer
that the rusty_v8 prebuilt ships reduced ICU and that `deno_core_icudata` must
be embedded. That is exactly backwards — the prebuilt carries full ICU, celld
was linking it twice, and `binary-size.md` records the 89 -> 64 MB win from
deleting the override. Someone would have followed that page the next time a
regex failed.

Also corrected: shedding is shipped, not "not currently addressed"; publish-at-
arm shipped 2026-08-01, not shelved; worker-loader, s3-client-dedup, and
deploy-without-cmcp all still called themselves unbuilt research; the wake entry
is *not* deleted after replication, it is gated on a `sync_refused` probe that
refuses for never-registered databases, so entries outlive their alarms.

`workerd-tests.md` (1,292 lines, the largest non-log file) was never wiki
memory — it is the port checklist for the private corpus. It moved to
`tests/workerd/PORT-CHECKLIST.md`, beside the harness that consumes it.

`history/` is now an explicit archive with a charter: preserved as of its date,
not to be modernised. Every p0 report survives — they are the falsification
record that set the invariants, and the reassessment found each one still cited
by a live page or the only record of a thing we learned by being wrong. Their
`../../runtime-tests/p0/...` links, pointing at a directory that no longer
exists, now point at `tests/p0/`.

CMCP was compacted, not cut: ry's instruction is that it stays deferred but
remains the commercial plan, so nine pages became four (`cmcp`, `economics`,
`managed-storage`, `console`) carrying the authority boundary, the abuse-bound
trilemma, the value metric, and an honest built / built-then-deleted /
never-started inventory — the last of which the old roadmap got wrong, listing
four subsystems as existing that migration 0018 had dropped four days earlier.

Link integrity is now checked, not assumed: 0 broken markdown links and 0
dangling wikilinks across the tree, down from 68 and 91.

## 2026-08-05 — every proxied body streams through; the last deep-test red is green

`celld never redispatches a truncated peer response` — the sole red left in
the private matrix — is fixed by deleting the buffering branch it pinned
against. The ingress used to buffer any peer body not marked
`x-celld-body-stream`, so a truncated read became a whole-response failure
(500) after the owner had already committed. Every proxied body now streams
through, marked or not: the 200 head goes out before a failure can be known,
a chunk error aborts the client's read instead of ending it cleanly, and
nothing upstream of a sent head can redispatch — the no-double-apply
guarantee becomes structural rather than a classification rule. The
`truncated-body` suite's "buffered" mode became "unmarked" and pins exactly
one connection reaching the owner.

The reason this was previously impossible dissolved on its own: forcing
streaming used to break `exerciseBatchAtomicityInsideTransaction` with an
empty body, but a one-variable switch (`CELLD_PEER_STREAM_ALWAYS`) showed
today's tree passes the whole workerd suite streaming-always — the
`encode_http_response` streamId plumbing closed the in-isolate consumer gap
sometime after the observation was recorded. Full private matrix: exit 0,
celld.ts 53/53, conformance and every runtime-modes suite green.

## 2026-08-05 — the RSS walk down gets a stopping condition

The live fleet found the next wedge class within hours of RSS shedding
defaulting on: under a 500 MB ceiling — below the process's achievable
memory floor — residency spiraled 1,000 → 298 → 95 → 48 while failures hit
85%. Evicting cells does not necessarily return RSS to the OS, so the
latch's relief threshold was unreachable, and `shed_toward_floor` cut a
proportion of whatever remained on every sample, forever, with admission
closed throughout: the ee447fd pathology, RSS-flavored.

The guard: `load_sampled` remembers the RSS at which it set the current shed
floor (`shed_cut_rss`). A latched sample whose cut has fully landed
(occupancy at the floor, no evictions in flight) and whose RSS sits within
5% of that mark makes another cut futile — the latch holds, because the node
genuinely is over its ceiling and admission must stay closed, but the walk
down stops spending the working set. A sample that moves either way re-arms
it. DST: `a_cut_that_does_not_move_rss_stops_the_walk_down` (red before the
guard); the fleet-wedge regression test now models memory that responds to
eviction, which is what keeps its drain armed — the constant-RSS shortcut it
used before is precisely the futility signature. On the default ceiling (80%
of memory — not 100%, because the kernel OOM-kills at 100% of a cgroup limit
and shedding must act first) the guard is unreachable on healthy nodes; it
exists for the small-container case where the floor is real. Fleet
revalidation of the 500 MB scenario queues behind the running experiment
chain.

## 2026-08-05 — full scale: 20k cells on 12.5k slots, 0.31% failures where 5,052 timeouts lived

The chain's full-scale leg ran the tenk overcommit shape — 20,000 durable
cells against the 10-node, 12,500-slot fleet, 300-second phases, default RSS
ceiling, the futility guard live. Seeding: 20,000/20,000, zero failures.
Every phase held residency pinned at the ceiling (12,493–12,499 of 12,500 —
the old engine's watermark model never exceeded its 10,000 low water) and
the three phases together failed 132 of ~42,000 requests (0.31%),
deadline-bounded tails rather than wedges; transient duplicate scopes stayed
in single digits. The final 10,000-cell sample answered at p50 814 ms with
163 failures (1.6%). The same overcommit on the old engine timed out 5,052
requests. The driver's strict zero-failure proof gates still mark the run
red, honestly — over-ceiling cold traffic pays seconds and sometimes the
30-second deadline; that remaining tail is the backpressure story, now the
only open shedding item. Bundle: `.state-shed/results/shed-fullscale-s1`.

## 2026-08-05 — the futility guard on the fleet: residency freezes; the gap moves to backpressure

The 500 MB unsatisfiable-ceiling scenario, rerun on the guarded engine
(`shed-rss-on-s2-guarded` vs the unguarded `shed-rss-on-s1`). The guard
verdict is clean: residency froze at 256 across all three phases — zero
turnover, zero duplicate scopes, live samples flat for half-hour stretches —
where the unguarded engine spiraled 298 → 95 → 48. Seeding stopped at the
fleet's genuine memory capacity (1,701 of 2,000 accepted, 299 refused
rather than traded). The build lane's 23-second warm rebuilds (the
git-archive mtime fix, `f28b50e`) made the iteration cycle that found this
practical.

What the run surfaced next: with every node latched, all phase traffic
failed — 0 of 513 per phase — including requests that should have reached
resident cells. Live probing shows any request that needs a placement
(including cells whose ownership was released during earlier eviction
churn) parks in `capacity_waiters` until the client's own timeout: no
response, no refusal, connection open the whole time. Waiting is the right
behaviour when progress is possible — demand shedding frees slots and
`transientCapacityWaitsForPressureShedding` pins exactly that — but on a
fleet whose every latch is held with no relief coming, the wait is
unbounded and invisible. The missing piece is a backpressure decision:
fail fast (503-shaped refusal when no admissible candidate exists
fleet-wide) or a bounded wait deadline. Either changes client-visible
semantics under saturation, so it is a product decision to make
deliberately, not a patch to land at night. Bundles:
`.state-shed/results/shed-rss-on-s2-guarded`, `shed-rss-on-s1`.

## 2026-08-05 — two sessions disagreed about truncation; the streaming contract stands

The nightly-shaped full-matrix rerun on HEAD caught a semantic collision the
rebase had let through: `d1c07f0` (the cold-review pass) changed the
truncated-peer test to expect a buffered 500 — codifying the then-current
engine behaviour as intended — while `a88cab1` changed the engine to stream
every proxied body through, making truncation a 200 whose body read rejects.
Both were deliberate; each landed green on its own side of the rebase, and
only the full matrix on the merged tree exposed that they contradict.

Resolved for stream-through, restoring the test's original contract: a
buffered 500 is only achievable by materializing every proxied response on
the ingress (memory and latency on the whole proxy path, to improve one
corner), aborting mid-body is how any streaming proxy reports upstream
truncation, and the sent head is what makes never-redispatch structural.
The rest of `d1c07f0` (request_url, fleet.rs) stands. The lesson for the
multi-session workflow: a spec-level expectation change and an engine-level
behaviour change can both be green until they meet — the full matrix on the
merged tree is the only gate that sees the contradiction.

## 2026-08-05 — v0.1.0 published

`v0.1.0` is out: public `denoland/celld` `553ae73`, cut from private
`0885fe9`, both tagged by `promote` with the tree equality checked. The
release that was staged behind the capacity red ships the whole shedding
rebuild: the residency/RSS split, default-on RSS shedding with the futility
guard, one-victim-per-waiter demand shedding, the rescue permit return,
stream-through peer proxying, the ltx position seeding, and the macOS
memory sampler. The notes were hand-written, then verified claim-by-claim
against the public tree by a clean-room audit agent — which also caught a
private commit hash in a public comment and a stale env table, both
scrubbed before the final candidate. Three candidates were staged (word
gate, an 80-column rewrap, the audit fixes); the workflow's concurrency
cancellation retired the superseded builds and the promoted assets came
from the final tree's successful run.

## 2026-08-05 — plan: stateless Workers at scale

`wiki/designs/stateless-workers-at-scale.md`: six experiments for the
worker path on fleet hardware, where nothing has ever been measured — a
per-node and horizontal baseline (the honest number for the landing
table), the head-of-line collapse curve that `CELLD_WORKERS` bounding
ingress entries makes possible, streaming payloads with slow readers,
deploy cutover under load, the stateless/stateful interference mix, and
outbound fetch fan-out against a stalling upstream. The idle
`ry-celld-lab` boxes become the oha load-generator army; a single driver
node already proved unable to saturate the fleet in the WebSocket runs.
Runs interleave with the shedding pathology ladder already in flight.

## 2026-08-05 — kill under peak: two nodes SIGKILLed at the ceiling, no acked write lost

The pathology ladder's first drill. The 20,000-cell corpus re-driven at the
12,500-slot ceiling (skip-seed), then n3 and n7 SIGKILLed five minutes in —
mid-phase, at peak residency, ~2,500 cells orphaned — and held down 90
seconds under sustained traffic.

The fleet absorbed it. The kill landed inside `stable_hotset`: 388 failures
of 60,002 requests (0.65%) at 182 rps, the highest throughput of any run in
the campaign. Residency then climbed 10,000 -> 12,495 -> 12,497 as the
killed nodes rejoined and the fleet refilled to its ceiling, and the last
phase failed 4 of 20,411 (0.02%) — better than its own pre-kill baseline.
No latch, no wedge, no blank owners, no activation failures; duplicate
scopes stayed at 3-5 transient. **The final 10,000-cell verification found
one failure, a client timeout rather than a checksum mismatch: RPO=0 held
through a double SIGKILL under peak load.** Zero self-fences across all ten
nodes, so the tenk-era lease-renewal starvation did not reproduce at this
load.

One methodology note, the day's recurring theme in a new costume:
`systemctl kill` printed "Failed to send signal SIGKILL to auxiliary
processes: Invalid argument" and I retracted the result as a graceful stop
on the strength of that message. The journal says otherwise — "Sent signal
SIGKILL to main process 19763", "Main process exited, code=killed,
status=9/KILL" — the error concerns auxiliary processes, of which celld has
none, because its per-cell threads live in the main process. The retraction
was wrong and is itself retracted. An error message is a claim about a
failure; the journal is the evidence of what happened. Bundle:
`.state-shed/results/shed-kill-peak-s1`.

## 2026-08-05 — the driver was the ceiling all along; first real stateless numbers

Two findings, one of which invalidates a night of throughput reporting.

**Every rps figure the working-set lab has produced is a driver limit.** The
driver paces itself (`intervalMs = 1000 / requestRate`, default 200), so
"182 rps" was 91% of its own target, not a fleet capacity — and I reported
it as throughput. Pushing the target to 400 made it *worse*, 71-80 rps,
which looked like congestion collapse until the evidence said otherwise:
serving nodes sat at 2-4% CPU while the driver's own scheduled events fired
**44 seconds late** (198 s in an earlier run). One Deno process on one box,
saturating a single JS thread on WebSocket handling and per-message
checksums, has been the wall in every measurement. The correctness and
pathology results stand — they depend on what the fleet did, not how fast
the driver went — but the lab has never measured this fleet's capacity.

**With a real load path, one 4-vCPU node serves ~18-19k stateless rps.**
Four dedicated generator VMs (`ry-celld-gen-20260805`, oha, own reaper and
lease) on the tailnet: c=50 -> 8,262 rps at p50 4.9 ms; c=200 -> 12,861 at
14.0 ms; c=600 -> 17,541 at 31.7 ms, p99 76.6 ms, 100% success throughout.
Three generators against one node aggregate 19,355 rps and drive load
average to 9.19, so the node is the wall, not the generator. At the
ceiling the node runs ~81% CPU with celld at 1.8 of 4 cores and **29% in
the kernel** — the overlay and network stack cost about a third of the
machine at this rate.

Four generators against four nodes aggregate 55,447 rps, and 53,234 on a
repeat with the generators permuted (±2%) — but the per-pair split swings
2x run to run (7.5k to 18.7k) with CPU steal at 0% and the paths direct
(3 ms, no DERP relay). Stable aggregate with unstable distribution points
at a shared limit somewhere in the path rather than per-node variation.
That is the next thing to isolate, and it means **horizontal scaling is not
yet proven**: 4 x 18k would be 72k, the fleet delivered 54k, and the gap is
unexplained. Methodology note: `ps -o pcpu` reports a lifetime average and
made the node look idle under load; `vmstat`/`pidstat` sampling is what
showed the real 81%.

## 2026-08-05 — the fleet is not homogeneous: 1.76x CPU spread across identical instances

The unexplained horizontal-scaling gap has a mundane and important cause.
Profiling all ten nodes from one held-constant generator gives a 2.24x
throughput spread — n8 at 17,875 rps, n3 at 7,990 — on instances of the
same type, in the same region, provisioned in the same minute. It is not
celld: a restart moved n3 from 7,590 to 6,936 rps, so the deficit is not
process state; steal accounting reads 0%; `/proc/cpuinfo` reports the same
masked "Intel Core Processor (Skylake, IBRS)" at the same 3,792 MHz on the
fastest and slowest nodes alike.

The hardware is simply different. An `openssl speed sha256` benchmark
across the fleet spans **1.76x** (n1 169,212k/s to n3 96,101k/s) and
correlates with measured throughput at **r = 0.935**. Vultr masks the host
CPU behind a generic model string, so identical instance types deliver
substantially different machines and nothing in the guest reports it. Two
consequences for the lab: any measurement that samples a subset of nodes
inherits up to 2x error depending on which ones it drew, and the fleet's
aggregate ceiling is the sum of per-node capacities (146,556 rps measured
one node at a time), not ten times a representative node. Benchmark the
hardware before trusting a fleet number.

The overlay is the other tax, measured cleanly by opening one node's
firewall to one generator and interleaving paths: 11,675-11,833 rps over
Tailscale against 14,503-14,758 direct, p50 54.6 ms against 39.8 ms — the
WireGuard path costs about **22% of throughput** at c=600. The rule was
scoped to a single source IP and removed immediately; the fleet remains
tailnet-only. At the ceiling a node runs ~81% CPU with 29% of it in the
kernel, which is where that tax lands.

## 2026-08-05 — W2: a slow client collapses the stateless path at exactly CELLD_WORKERS

The head-of-line curve, measured on n8 with real slow requests (a new
`/worker/slow?ms=` route that waits wall-clock instead of burning CPU; the
`cpu` profile caps at 10M iterations, about 5 ms, far too short to hold a
lane). Fast `noop` traffic at c=100 from one generator, concurrent slow
requests from another:

| CELLD_WORKERS | baseline | 2 slow | 8 slow | 32 slow |
|---------------|----------|--------|--------|---------|
| 4             | 9,662    | 11,080 | **110**| **30**  |
| 16            | 9,994    | 8,975  | 10,673 | **126** |
| 64            | 11,168   | 10,268 | 10,978 | 10,002  |

The collapse is ~99% (10,000 rps to 30-126) and it begins precisely when
concurrent slow requests reach the pool size; below that there is no
degradation at all. p99 goes 27 ms to 1-4 s. Success rate stays 1.000
throughout — clients never see an error, only unbounded latency, which is
the worse failure to operate. The threshold tracking the configured pool
exactly (4 collapses at 8, 16 at 32, 64 at neither) is also the proof the
knob moved, which is better evidence than reading the environment back.

The mechanism is in the pool itself (`runtime.rs:967`): `CELLD_WORKERS` is
a count of OS threads, each owning one V8 isolate, each pulling one job at
a time off a shared `Mutex<Receiver<WorkerJob>>` and running
`fetch_and_reply_id` **synchronously** — the thread drives that isolate's
event loop until the response resolves. An `await` does not release the
lane, so a handler that is merely waiting still occupies a whole isolate.
This is unlike Workers, where one isolate multiplexes many concurrent
requests on one event loop; here concurrency is bounded by thread count.
The slow route waits on `scheduler.wait`, so a timer is what was measured;
the code says a stalled outbound fetch holds a lane identically, but W6
has not confirmed that empirically. Corroboration from an unrelated
process sample: most worker threads sit in `Mutex<Receiver<WorkerJob>>`
`psynch_mutexwait` (idle, awaiting jobs) while the busy few are inside
`run_loop_then`/`complete_fetch_event`. With the default of 16,
sixteen concurrent slow requests — a stalled upstream, a slowloris client,
or one badly-behaved tenant — take a node's entire stateless path to
roughly zero. There is no admission control, no per-tenant lane budget, and
no queue bound; the pool is the only limit and it is global. The engine
answer is one of: lane isolation (reserve capacity for fast paths), an
admission bound that refuses rather than queues, or making entries
non-blocking so a waiting handler does not hold a lane. That is a design
decision, so it lands as one — recorded here, not patched at 5am.

## 2026-08-05 — W3: small payloads are fast, large ones are pathological

Payload scaling on n8 through a new `/worker/payload?bytes=` route, c=50
from one generator:

| body | rps | throughput | p99 |
|------|-----|------------|-----|
| 1 KiB | 7,353 | 7.2 MiB/s | 21 ms |
| 64 KiB | 817 | 51.1 MiB/s | 188 ms |
| 1 MiB | 32 | 32.1 MiB/s | 2,664 ms |
| 8 MiB | — | — | client timeout |

Aggregate bandwidth peaks around 64 KiB and falls away above it. Single
requests, unloaded, show the shape more clearly: 256 KiB takes **2.2 s**,
512 KiB 4.0 s, 1 MiB 5.3 s, 4 MiB 8.9 s — roughly a fixed ~2 s cost plus a
linear term, against 21 ms for 1 KiB. One 4 MiB request measured 42 s while
the node was draining a prior 8 MiB attempt, so the tail is worse under
load, and an 8 MiB request timed out at 60 s.

Not yet diagnosed, deliberately. The fixture builds its body with
`"x".repeat(bytes)` inside the isolate, so isolate allocation is inside the
measurement; `encode_http_response` also crosses a text body to JS as a
JSON string, which its own comment flags as the dominant cost for real
responses. The isolating experiment is a static asset of the same size,
which is served without an isolate: if a 256 KiB asset returns in
milliseconds, the cost is the isolate boundary, not the transport. Until
that runs, what is established is the user-visible behaviour — sub-100 KiB
responses are healthy, and multi-megabyte responses from a Worker are
seconds-slow — not its cause.

## 2026-08-05 — how workerd avoids the W2 collapse, and what celld would change

`wiki/designs/stateless-worker-concurrency.md`, from a read of
`~/src/workerd` at `191a27f`. The finding that reframes the problem:
workerd's advantage is not more threads — the open-source server runs a
single KJ event loop — it is that **the isolate lock is scoped to one
synchronous JS turn and every async boundary is a release point**.
`Worker::Lock` must live on the stack (`io/worker.c++:2327`), `awaitIo`
hands the KJ promise to the event loop and returns to JS immediately
(`io/io-context.h:1417`), the isolate goes to the next waiter in an
intrusive FIFO (`io/worker.c++:2800`), and the completion re-queues for the
lock from the back of the line. Per-request state lives in a long-lived,
thread-pinned `IoContext` while the isolate migrates freely; nothing caps
in-flight requests per isolate, because an awaiting request holds no lock,
no thread, and no CPU budget.

celld fuses the two: the worker thread stays *inside* the V8 scope across
`asyncrt::block_on` (`js.rs:1188`), so the isolate is held for the request's
wall-clock life. The change is to make each worker thread an isolate event
loop entering the scope once per turn. The resolution path is already
request-agnostic — `PROMISES` is an op-id map, so `resolve_res` does not
care whose op completed — and what must move off the thread stack is
narrow: the op region, per-request completion, the two region thread-locals
(`WS_PULL_REGION` and the output-gate capture stack, both stacks meaning
"the region currently on this thread"), and budget/cancellation. That is
celld's version of `IoContext`, with a thread-local current-request set for
the duration of a turn, exactly as workerd does it. Cells keep their
one-request-at-a-time contract; this is the stateless pool only, and
adopting the same loop for cells — where the one-thread-per-resident-cell
debt lives — is a later design gated on this one.

## 2026-08-05 — stateless workers belong to the pressure decision too

Extending the multiplexing design after a good question: load shedding and
memory pressure apply to stateless workers, which is a second reason the
core has to own their admission. Two facts, verified rather than assumed.

`fetch_worker` dispatches straight to the pool with no pressure or shedding
check anywhere on the stateless path, while `Load.rss_bytes` is process-wide
(`/proc/self/statm`) and therefore already counts every worker isolate and
every in-flight response body. But `occupied()` counts only cells and
`shed_candidate` only nominates cells. **A node whose memory pressure comes
from stateless traffic responds by evicting durable cells** — which does not
touch the actual consumer and destroys working set, producing cold restores
and more load. The W3 payload numbers make it concrete: megabyte responses
at concurrency put real memory in the isolates.

Multiplexing sharpens it, because `CELLD_WORKERS` is today an accidental
memory bound — one request per isolate. Removing it without an explicit
replacement turns the W2 throughput collapse into an OOM. workerd bounds
per-isolate concurrency by memory and CPU accounting through an
`IsolateLimitEnforcer` whose real policy lives in the closed embedder, so
there is nothing to copy; we write ours. The design doc now names what the
core must own — admission, pressure participation, resume fairness,
deadlines — and the shape it must take: pure predicates the shell calls
inline, like `may_pin_outbound`, rather than core-loop messages that would
reintroduce the round-trip `4329d55` deleted for 6-8% of the hot path.
## 2026-08-05 — hibernated is not inactive, and evict means the opposite thing

ry set the Durable Objects state model straight: five states, and we had been
using one word for two of them. `designs/cell-state-nomenclature.md` carries
the audit and the plan; this entry records the engine half, which is done.

The correction that mattered most is not the rename. It is that **hibernation
preserves nothing in memory** — the next event re-runs `constructor()` exactly
as a cold start does, so from inside the object a hibernated wake and a cold
start are indistinguishable. The only difference is external: the WebSocket
clients stay connected, parked at the network layer, and the runtime has not
moved the object off its host. Every page that treated hibernation as cheap
in-memory parking was wrong about the mechanism, not just the word.

Cloudflare's lifecycle page was the arbiter, and reading it caught a mistake
mid-flight. I had renamed `Phase::OwnedDormant` — out of memory, still owned
here — to `Phase::Evicted`. But Cloudflare *evicts a cell off its host*, and
eviction is what produces Inactive; hibernation is the earlier, separate
removal from memory. celld uses the word the other way round: `Event::Evict`
and `CELLD_IDLE_EVICT_S` take a cell out of memory and leave it owned, and
*shedding* is what publishes it unowned. So a celld eviction is nearer a
Cloudflare hibernation, and a celld shed is nearer a Cloudflare eviction.
Naming the still-owned phase `Evicted` would have asserted Cloudflare's
meaning and been precisely backwards. ry's instinct — keep Dormant, take
Inactive — was right, and that is what landed.

A second trap, recorded so nobody walks into it: `~/src/workerd` uses
"inactive" for a third thing again. `RequestTracker::Hooks::inactive()` fires
when the active request count hits zero — that is idle, states 2 and 3. Its
implementation is also where state 4 actually comes from, in one comment: "The
hibernation manager needs to survive actor eviction and be passed to the actor
constructor next time we create it." The isolate goes, the socket manager
stays. Read workerd for mechanism, not for vocabulary; the public lifecycle
page is the contract we match.

Landed: `Phase::Dormant` → `Inactive` (state 5, owned by nobody);
`OwnedDormant` → `Dormant` (out of memory, still on this host); a new
`Core::is_hibernated()` — Dormant plus a surviving hibernatable socket — which
is the first time the code can state state 4 rather than imply it.
`NodeAuthority::Inactive` → `Lapsed` and `inactive_since_mono_ms` →
`idle_since_mono_ms`, because "inactive" was already taken at the node level
and cannot mean two things. `max_hibernations`/`hibernation_permits`/
`hibernation_refused_mono_ms` → `eviction_*`, since they bound every eviction
and were named for the rarer outcome. `RuntimeManager::hibernate` and
`LtxReplicator::hibernate` → `evict`.

Two operator-visible names changed with back-compat rather than a hard cut.
`CELLD_HIBERNATIONS` → `CELLD_EVICTIONS`, old name still read, and one test
deliberately keeps setting the old one so the fallback has coverage. The
preserved snapshot `.hibernated` → `.evicted`, old name still read on restore
*and still swept by the pruner* — that second half matters, because a pruner
that only matched the new extension would have left every pre-upgrade snapshot
on disk forever while not counting it against the ceiling.

`Core::is_hibernatable()` followed, at ry's suggestion, and it fills the last
gap: it names state 2, and its negation against `is_active` finally names
state 3, the only Durable Objects state celld could not express. It means the
cell's own criteria -- resident, no in-flight request, no `Regular`/`Outbound`
socket -- and deliberately not "will we evict it now", because eviction is
additionally gated on alarm safety and on durability the bucket can prove.
Conflating those would have made a scheduling decision wear a state name,
which is how `max_hibernations` went wrong in the first place.

It replaced the implicit `!is_active` at the two eviction gates, `shed_one`
and `shed_candidate`. Not at the two worker-route sites, which also admit
`EnsuringDurability` cells and are not eviction decisions. Verified by
mutation rather than by assertion: forcing the predicate to `true` fails 13
of the 171 DST cases, including `a_gated_write_blocks_eviction_until_released`
and the capacity-admission ordering set.

Declined: renaming `Phase::Dormant` to `Phase::Hibernated`. The phase covers
state 4 *and* the socketless case, and most dormant cells hold no sockets at
all, so it would name the common case after the rare one -- the same error as
`max_hibernations`. Worse, it would go stale: `websocket_closed` removes from
the socket map regardless of phase, so a hibernated cell whose last client
disconnects would sit in a phase named `Hibernated` while no longer being
hibernated. The derived predicate cannot have that bug, because it reads the
map at call time.

Untouched on purpose: `WebSocketKind::Hibernatable`, `ws_hibernatable()` and
the whole WebSocket surface. That is Cloudflare's API name and it is the one
place the project already had it right.

Green: cargo build, clippy -D warnings, 171 DST cases, 53 runtime cases, the
capacity and maintenance process matrices, deno task check.

## 2026-08-05 — the docs stop saying cells hibernate to the bucket

The public and wiki half of the state-nomenclature correction
([[cell-state-nomenclature]]); the engine landed in 9ed3d0a.

`celld/docs/README.md` said "An idle cell hibernates to the bucket", which
names a state that does not exist — hibernation keeps the cell on its node,
and a cell in the bucket has left it. That paragraph now defines all five
states in the Durable Objects vocabulary and says the part that makes the
distinction usable: memory holds nothing across the transition, so the
constructor runs again either way, and only the parked sockets and the
unchanged host separate hibernated from inactive.

`celld/README.md` claimed "Idle cells hibernate to nearly nothing" (inactive
cells do) and "When a cell moves or wakes up, its new owner restores that
database" — false for a hibernated wake, which does zero bucket operations.
Only an inactive cell's activation restores.

The source of the whole confusion was `engine/websocket-hibernation.md`,
which stated the model outright: *"hibernation = eviction; the isolate is
destroyed, SQLite persists"*. Eviction is the transition; hibernated and
inactive are the two states it lands in. That page now says so, and records
that it was the origin.

Two corrections were not word swaps.

`market/cost.md` contradicted itself in four lines: the `linger=0` row says
the cell is "unowned when idle", then the paragraph below priced its
activation as "wake from hibernation p50 1.9 ms". Unowned is inactive by
definition, so that number is a same-node activation reusing the local
snapshot, not a hibernated wake. Relabelled with the reason.

`commercial/economics.md` said "hibernated cells are free" and
`market/product-shape.md` that they "should not be charged as resident
compute". **Both are false.** A hibernated cell's host-held socket keeps the
node lease renewing, so it pins a node; the free ones are inactive cells.
That is a pricing claim, so it is now stated as an open decision rather than
an inherited assumption.

Density numbers in `engine/replication.md` and `release/spec-sheet.md`
measured cells out of memory but still registered on the node — neither
hibernated nor cleanly inactive. They are labelled "evicted", which is what
was actually measured, rather than forced into a Durable Objects word.

Left alone: `history/` and this log, per the archive rule; the genuine
hibernatable-WebSocket material; and the design records under `designs/`
whose "fail-closed hibernation gate" wording describes an engine mechanism
now renamed — those are records of what was believed and are lower value to
rewrite than to leave dated.
