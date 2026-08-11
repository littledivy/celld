# celld launch feedback — HN + X

Sources, collected 2026-08-10:

- **HN**:
  [Celld: Self-hosted, distributed Durable Objects](https://news.ycombinator.com/item?id=49185430) —
  282 points, 55 comments (2026-08-05 → 08-08)
- **X**: [@rough__sea announcement](https://x.com/rough__sea/status/2085001943693549887) — 2,786
  likes, 118 replies, 74 quote tweets (fetched via twitterapi.io)

Raw exports: `2026-08-05-hn-celld-launch-thread.md`, `2026-08-05-x-celld-launch-replies.md`, `2026-08-05-x-celld-launch-quotes.md` (this directory).

Overall sentiment is strongly positive on both channels — "finally, Durable Objects outside
Cloudflare" is the dominant reaction, and Cloudflare's own Kenton Varda showed up on HN to say "I
love that there are multiple implementations now." The substantive critical feedback clusters into
the themes below, ordered roughly by how much they matter.

## 1. Correctness challenges (most serious items)

- **Unconditional segment PUTs vs. the CAS ownership claim.**
  [somerandom1 (HN)](https://news.ycombinator.com/item?id=49205618) cites Kleppmann's fencing-token
  post and says: "the README states 'Object-storage compare-and-swap ensures that exactly one node
  owns a cell at a time,' but I'm skeptical this actually holds at the point where data is written
  to storage — …the actual segment writes looked like plain, unconditional PUTs with no epoch
  check." This is the single most concrete technical challenge in either thread and deserves a
  direct answer (or a fix).
- **Lease expiry with a request in flight.**
  [@rusabuilds](https://x.com/rusabuilds/status/2086062135734681913): "a durable object is only
  durable if exactly one writer holds it, so the whole design lives in what happens when a lease
  expires while a request is still in flight."
- **Write ordering during failover.**
  [@sebuzdugan](https://x.com/sebuzdugan/status/2085176563599814862): "durable writes do not
  guarantee write ordering during failover, which is the harder contract."
- **Which S3s are safe?** [srvraw (HN)](https://news.ycombinator.com/item?id=49195889) asks whether
  strong consistency / conditional writes are required (jitl answers: yes, conditional writes).
  [jiveturkey (HN)](https://news.ycombinator.com/item?id=49191816) asks whether correctness is
  inherited from a "black box" S3 and if MinIO is as safe. Worth a compatibility/requirements
  section in the README.
- **"S3 _is_ the control plane."** [q3k (HN)](https://news.ycombinator.com/item?id=49189018) pushes
  back on "no control plane or consensus" — you've pushed it down the stack. jitl's defense (S3 is
  far easier to buy and more reliable than etcd/zookeeper) landed well; adopting that framing in the
  docs would defuse the objection.

## 2. Performance and consistency questions (unanswered)

- [@Jeffrey47296149](https://x.com/Jeffrey47296149/status/2085909794502926591): what are the
  implications of ~90ms durable write latency and ~20s failover, and how do those two numbers trade
  off against Cloudflare DO?
- [@ewhauser](https://x.com/ewhauser/status/2085026984183431217): is the price of no coordinator
  higher per-request latency, since S3 isn't fast?
- [@lilienblum](https://x.com/lilienblum/status/2085202057427083611) and
  [@_mql](https://x.com/_mql/status/2085358241802764488): does celld keep DO's strong consistency?
  read/write consistency worries.
- [meowtimemania (HN)](https://news.ycombinator.com/item?id=49198860): wants benchmarks vs.
  Cloudflare DO.
- [@ethanniser](https://x.com/ethanniser/status/2086273325773271420) (127 likes, the most-engaged
  critical quote tweet): celld gives up DO's near-user state placement in favor of one centralized
  bucket — he's balanced about it (CF doesn't let you control or move placement anyway), but "geo"
  is the acknowledged loss vs. Cloudflare, echoed by
  [zuzululu on HN](https://news.ycombinator.com/item?id=49189020).
- [@Mrityu_n_jay1](https://x.com/Mrityu_n_jay1/status/2085031376429134158): DO hibernation with live
  WebSockets costs zero on Cloudflare, but celld still pays memory to keep connections alive.

## 3. Cost-story pushback

The "order of magnitude cheaper" claim drew friendly fire:

- [@TysonTrautmann](https://x.com/TysonTrautmann/status/2085200205994152323): comparing a managed
  service to a self-hosted framework isn't an accurate TCO picture.
- [@irbull](https://x.com/irbull/status/2085089320248000593): the log-scale cost graph undersells
  the difference — "at first glance I thought you scaled the same as Durable Objects."
- [@angerman](https://x.com/angerman/status/2085149163889754443): the math rests on a
  $50/8GB-node/mo assumption.
- HN's weego/jitl subthread ([49195635](https://news.ycombinator.com/item?id=49195635)):
  multi-region EKS ($8,600/yr in jitl's napkin math) vs. $60/yr DO — cheapness depends entirely on
  scale.
- [@dwinity_eco](https://x.com/dwinity_eco/status/2085041366006923429): "reimplementing the API is
  the easy half. the data is the part with gravity."
- Counterpoint several people made for you:
  [@alanslkwong](https://x.com/alanslkwong/status/2085019786640347422) — "the reason to want this is
  rarely cost… those records cannot leave the machine";
  [@pandemicsyn](https://x.com/pandemicsyn/status/2085035758591558102) — the real value is the
  enterprise/on-prem/air-gapped path that Workers/DO can't serve today.

## 4. Feature requests and adoption blockers

- **Local dev without S3** — [hhthrowaway1230 (HN)](https://news.ycombinator.com/item?id=49189324):
  "would be great if I could run locally from the start without configuring an s3."
- **Missing SQL layer blocked a real adopter** —
  [@_prisis_](https://x.com/_prisis_/status/2085872902209986878) tried to implement and hit it: "it
  does miss the sql layer :D, so i will wait a bit." (They'd earlier said they want celld to free
  their project from Cloudflare-only hosting.)
- **No scheduled handlers** — [@devcriston](https://x.com/devcriston/status/2085613286763168146)
  built `cellcron` to fill the gap.
- **Pluggable storage** — [@smolyakoff](https://x.com/smolyakoff/status/2085074541378736632)
  (Postgres backend?); [@xuanwo](https://x.com/xuanwo/status/2085014369822536060) offers to
  contribute Apache OpenDAL support.
- **DO facets + dynamic worker loader** — [@jonas](https://x.com/jonas/status/2085028218529062952)
  (Ryan confirmed: code mode yes, facets no).
- **Raise the 128MB memory ceiling** —
  [@nickmolnar](https://x.com/nickmolnar/status/2085206517624836190),
  [@longtilwrong](https://x.com/longtilwrong/status/2085171915896029576).
- **Multi-app / per-PR environments on a shared node** —
  [@__dominikvit](https://x.com/__dominikvit/status/2085374578793054236).
- **Relationship to Deno** — [@WilcoKr](https://x.com/WilcoKr/status/2085069676007100826) (why
  doesn't this run on Deno?), [@Shyim97](https://x.com/Shyim97/status/2085019032286060743) (will
  this land in Deno / Deno Deploy? what's the broader idea?). Unanswered.

## 5. "What is this for?" — positioning gap

A visible minority on both channels couldn't place the product:
[rtpg (HN)](https://news.ycombinator.com/item?id=49193647) ("could someone explain how one would use
these to do… a thing?"), [@stillpointlab](https://x.com/stillpointlab/status/2085559746237743353)
("does this replace a distributed db? or redis-like?"), plus
[@LifeLineLogics](https://x.com/LifeLineLogics/status/2085438108170879001),
[@han4wluc](https://x.com/han4wluc/status/2085169355793539191), and
[7bit (HN)](https://news.ycombinator.com/item?id=49194840) asking how it compares to
Temporal/Restate/Azure Durable Functions. crabmusket's HN answer (durable _objects_ vs. durable
_execution_ — "entities" vs. "processes") is a ready-made docs page. "vs. Rivet actors" came up
three separate times ([@alire8za](https://x.com/alire8za/status/2085020925263786231),
[@hexmint](https://x.com/hexmint/status/2085303132851257798),
[semicognitive on HN](https://news.ycombinator.com/item?id=49189497)). A comparison / use-cases page
is the cheapest high-leverage fix in this whole document.

- Docs style note: [@emofranceschini](https://x.com/emofranceschini/status/2085092936933318844) —
  "I'm still not ready for the docs-for-ai-not-for-humans :(".

## 6. Ecosystem momentum (the good news)

Within ~4 days people had shipped on it:

- [@samgoodwin89](https://x.com/samgoodwin89/status/2085480206320697750) (323 likes): Alchemy added
  celld support — "It looks exactly the same as Cloudflare LOL", deploying to AWS, expanding to all
  clouds.
- [@dylayed](https://x.com/dylayed/status/2085440633989460229) (70 likes): celld running on GCP with
  GCS + Cloud Run.
- [@farhanhelmycode](https://x.com/farhanhelmycode/status/2085742226110357927) (388 likes, the
  most-liked quote tweet): realtime multi-agent collaboration platform, fully local, on celld +
  RustFS.
- [@undefined_void](https://x.com/undefined_void/status/2085018298513772728): agent-ported a project
  to celld and orchestrates from Minecraft via mineflayer.
- [@devcriston](https://x.com/devcriston/status/2085613286763168146): cellcron.
- [@sidpalas](https://x.com/sidpalas/status/2085013430109458829): wants to try deploying the open
  inspect control plane outside CF.
- Cloudflare's [kentonv on HN](https://news.ycombinator.com/item?id=49190321): "You beat us to it!…
  honestly I love that there are multiple implementations now," pointing at workerd PR #6780
  (NFS-based DO support) and conceding "celld is definitely ahead of us here."
  [@nilslice](https://x.com/nilslice/status/2085785416834470263): the DO API "is being implemented
  as if it were a standard."
- The "agents" framing recurs unprompted:
  [@mikesoylu](https://x.com/mikesoylu/status/2086373955128963477) ("huge for agents"),
  [@lispmeister](https://x.com/lispmeister/status/2085321477763567910) ("grid compute for agents"),
  [@DrejToolwell](https://x.com/DrejToolwell/status/2085021043060801538) ("the final piece for
  stateful sandboxes opensource infra").

## 7. Side conversations worth knowing about

- The **"Pull requests are disabled" policy** became its own HN subthread
  ([49191058](https://news.ycombinator.com/item?id=49191058)) — mostly sympathetic ("AI made writing
  code easy; reviewing is the hard part"), some snark about mailing lists returning and whether the
  code/website were AI-written. It's shaping perception of the project's dev model.
- Timing vs. **Cloudflare OS** launched the same day — several people read celld as a deliberate
  counter-move ([jauntywundrkind](https://news.ycombinator.com/item?id=49187234),
  [@agneymenon](https://x.com/agneymenon/status/2085013098193359066) "causing slight disruption to
  Cloudflare agents week").
- Ryan's own replies with traction: "I told myself I would never write another JS runtime 😅" (195
  likes); the design story — CAS + litestream, giving in and cloning Cloudflare's API exactly,
  single-tenancy as the scoping decision (65 likes); DST + "Fable and Sol helped enormously" (280
  likes).

## Suggested follow-ups, in priority order

1. Answer [somerandom1's fencing/epoch-check claim](https://news.ycombinator.com/item?id=49205618)
   publicly — it's specific, it cites code behavior, and it's the one comment that ends "using
   Cloudflare's Durable Objects is probably the right call instead."
2. Document S3 backend requirements (conditional writes / consistency) and which implementations
   qualify (MinIO? R2? GCS — already proven by a user).
3. Publish latency/failover numbers and a benchmark vs. CF DO; answer the lease-expiry and
   failover-ordering questions in the same doc.
4. Write a "what would I build with this / celld vs. DO vs. Rivet vs. Temporal" page.
5. Quick wins from requests: S3-free local dev mode, scheduled handlers (or bless cellcron), note on
   raising the 128MB limit.
