# Deploying without the control plane

> **Status: RESEARCH. No final design, and deliberately not built yet.**
> Written up so the next person does not re-derive it. The decision taken
> 2026-07-26 was to **punt the tooling and ship documentation instead** —
> see "Why this is punted". Nothing here is committed to.
>
> 2026-07-27 follow-up: the proposed
> [static-assets design](static-assets.md) applies the same bucket-only
> constraint to a versioned asset set. It does not change this document's
> status or silently approve a standalone deploy command.

## The question

`cells/` is MIT and claimed to be "complete on its own"
([product-shape](../product-shape.md)). If you self-host it with no
managed control plane, how do you deploy code?

## What exists today (verified in the code)

**The engine only ever loads code from the bucket.** `load_deploy()`
(`cells/src/main.rs:1421-1439`) does three reads:

1. `deploy/current.json` → `DeployPointer`
2. `<prefix>/manifest.json` → `Manifest`
3. `<prefix>/<main_module>`, plus every other module listed

No control plane is on that path. The contract is defined in MIT Rust in
`cells/src/protocol.rs`, whose header says it outright:
*"These objects are the interface; nothing else is exchanged."*

So **a deploy is four object writes**: the modules under
`deploy/<script>/<version>/`, a `manifest.json` beside them, and a
conditional PUT on the fleet-wide `deploy/current.json`.

Three facts that shape everything below:

- **`load_deploy` runs once, at boot** (`main.rs:2018`, and once per
  co-hosted service target at `main.rs:2220`). Nothing polls the pointer.
  Flipping it does nothing until the node restarts. The `exit(75)`
  restart-on-deploy path exists but only fires in managed mode
  (`control_plane.rs:802`).
- **`DeployPointer.rollout.percent` is dead.** Nothing in celld reads it,
  and `control-plane/wrangler.ts:200` hardcodes it to 100. Canary by cell
  population is unbuilt on both sides.
- **Nothing in `cells/` can receive a `wrangler deploy`.** The only two
  implementations are the closed `control-plane/wrangler.ts` and the unwired
  research prototype at `tests/p0/p0h`, which still has the P0H bug of
  hashing the raw upload rather than module contents.

The managed flow, for contrast, is control-plane-first: wrangler uploads
to CMCP (D1 queue + R2 artifacts), and celld's agent polls, downloads,
and writes the objects into the customer's bucket
(`control_plane.rs:920-1044`). That is the inverse of the bucket-first
design argued in [deployments](../deployments.md):57-80, and the doc's own
objection — two paths carrying the same data — applies to what shipped.
Worth reconciling one day; it does not change the self-host answer.

## Credentials

Three modes ([cmcp-byo-storage](../cmcp-byo-storage.md)):

| mode | bucket owner | credential |
| ---- | ------------ | ---------- |
| standalone (`--no-control-plane --bucket`) | you | standard AWS chain |
| managed + BYO (`--bucket`, CP on) | you | standard AWS chain |
| managed R2 (bare `celld`) | Cells | issued by CMCP, stored locally |

Selection is at `startup.rs:225-229`. **Self-host deploy tooling is only
coherent for the two BYO modes**, and there the credentials exist by
construction: you cannot run a node without them. Managed-R2 users have
no bucket credential on their deploying machine and never should.

The consequence to design around: **whoever deploys needs bucket write
access**, and the fleet bucket credential is read/write over all cell
state and LTX. A scoped deploy credential wants only:

- `PutObject` on `deploy/<script>/<version>/*`
- `GetObject` + conditional `PutObject` on `deploy/current.json`
- `ListObjectsV2` on `deploy/`

Nothing on `cells/`, `nodes/`, or the LTX prefixes. Note this is
backend-dependent — S3 IAM does prefix conditions cleanly, R2 token
scoping is coarser — so it should be verified per backend before being
documented as a guarantee.

## Options considered

**A. Documentation only.** Write down the four object shapes; users drive
them with `aws s3 cp` / `mc` from CI. Zero code, zero compat surface.
This is already how the project develops day to day
([dev-environment](../dev-environment.md):53-54 — *"celld doesn't need it
— the bucket is the deploy channel"*).

**B. `celld deploy`, bucket-only.** A subcommand that talks to nothing
but the bucket and needs nothing but bucket credentials. Reads an
already-built module directory, reads `wrangler.jsonc` for the derived
fields, writes the four objects.

**C. `celld deploy` as a local wrangler shim.** Bind a loopback listener,
point `CF_API_BASE_URL` at it, shell out to `wrangler deploy`, receive the
real multipart upload. This is the no-custody default recommended in
[deployments](../deployments.md):51-55 and proven end to end by
`tests/p0/p0h`.

**C is rejected** despite being the most faithful. It needs Node and
wrangler on PATH, so it is not bucket-only; and it makes us depend on
wrangler's *undocumented private API* — nine endpoints, multipart framing,
query params — which Cloudflare changes freely. The failure mode is the
worst kind: if a wrangler release stops honouring `CF_API_BASE_URL` on one
code path, customer source uploads to real Cloudflare **silently**, which
is exactly the wrangler-legacy bug class cited in
[deployments](../deployments.md):269-271 and exactly the property we
claim. Supporting it means a permanent leak-trap gate per wrangler
version — and CI today has no wrangler, no npm and no node at all, so the
"wrangler leak check" listed in [ci](../ci.md):93 is aspirational.

## If B is ever built, these are the constraints

1. **Bucket-only.** It talks to the bucket and nothing else, and needs
   only bucket credentials. This is the defining constraint; it is what
   rules out C.
2. **Not a `wrangler deploy` replacement, and CMCP stays stronger.**
   `celld deploy` is the narrow path for simple cases.
3. **Allowlist and fail loudly.** Parse only the keys it genuinely
   understands (`main`, `durable_objects.bindings`,
   `migrations[].new_sqlite_classes`) and *error* on anything else rather
   than silently dropping it — `assets.not_found_handling` and friends
   should produce "unsupported; deploy through CMCP", never a quietly
   wrong manifest. Refusing is compat-safe; guessing is what produces
   confusing activation failures. CMCP will not cover all of
   `wrangler.toml` either; the difference is where the line sits.
4. **Version identity must move into the MIT `protocol` crate**, with
   shared test vectors, and CMCP must conform to it. Two receivers each
   computing their own version hash means identical code deploys as two
   different versions depending on the path used — the "two sources of
   truth" bug farm, reintroduced at the receiver. Hash **sorted module
   contents + normalised metadata**, never the raw upload (P0H).
5. **Idempotent, and conditional on the pointer.** Same input → same
   version → same objects → same pointer value. If-Match so concurrent
   deploys produce a loser, not a lost write.
6. **Say what happens next.** Flipping the pointer changes nothing until
   nodes restart, so the command must print exactly that, or the feature
   reads as broken.

Worth doing independently of the tool: constraint 4 is small, is a
prerequisite for any future receiver, and today the function defining
deploy identity lives only in closed TypeScript.

## Why this is punted (2026-07-26)

ry: *"there are no users of any kind yet, not even myself testing it."*

Nothing is blocked on it, and it serves nobody who exists. Against that it
costs a second receiver to keep byte-identical with CMCP, an allowlist to
maintain against wrangler's config surface, and — for option C — a Node
and wrangler dependency in CI plus a permanent leak gate. The cheap 90% is
option A, which discharges the [product-shape](../product-shape.md)
commitment to a documented manual path and takes an hour.

## Does the operations layer actually exist for singletons?

Raised by ry and it deserves recording, because it undercuts an argument
made earlier in this same discussion.

**Rolling restart with drain is close to a non-feature here.** A cell is a
singleton, so red/green is structurally impossible and deploy is
release + reacquire ([deployments](../deployments.md):95-119). Restarting
nodes one at a time, waiting for health in between, is a `for` loop with a
health check — a shell script, not a product.

**Version skew is a problem canary creates, not one deploys have.** If a
deploy is "flip the pointer, roll the nodes", skew is bounded by how long
the sweep takes — minutes. Unbounded skew only appears if you adopt
versions *lazily* per cell (`--drain`, or percent rollouts), which is
precisely what canary-by-cell-population requires. So version-skew
visibility largely solves a problem that the canary design introduces.

That suggests a cheaper answer for a singleton architecture: **skip canary,
make rollback fast.** Rollback here is a pointer CAS plus another node
roll, and cells re-activate from the bucket, so rolling back costs about
what rolling forward costs. "Deploy everything, watch, revert quickly" may
dominate "canary 1% and carry the skew machinery" — and it is a great deal
less to build. Untested claim; recorded as the question to settle before
anyone builds `rollout.percent`.

Consequence worth being honest about: the CMCP moat is **thinner** than
"deploy orchestration" implies. What is genuinely hard to replicate is
storage provisioning and credential lifecycle (`provisioner/`), not
rolling restarts.

## Open questions

- `wrangler deploy --dry-run --outdir` was tested on 2026-07-27 with the
  repository's current Wrangler. It read the configured asset directory but
  emitted only the Worker bundle, source map, and README—not the asset bodies,
  manifest, or normalized final deployment metadata. Option B cannot use
  dry-run output as a complete stable interface today.
- Should standalone mode poll the pointer and `exit(75)` on change,
  reusing the supervisor contract that already exists for managed mode?
  It removes an asymmetry rather than adding a feature, and costs one
  small GET per node per interval — flat in cell count, so it does not
  touch the idle-economics invariant. Deliberate new idle bucket op
  though.
- ~~Is per-node single-`--script` a constraint worth lifting?~~ A fleet
  now has one current application and startup has no selector. A fleet
  currently serves one primary script plus co-hosted service-binding
  targets (`main.rs:2187-2216`); the stateless tier scales within a node
  via `CELLS_WORKERS` and across nodes by adding nodes behind a load
  balancer.
