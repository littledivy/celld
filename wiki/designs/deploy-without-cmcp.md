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
>
> 2026-07-28: the punt is **reopened and option D is built**. `celld deploy`
> (`celld/src/deploy.rs`) bundles with an esbuild subprocess and writes the
> four objects; `tests/runtime/native_deploy.ts` proves a real project through
> real esbuild to a real celld serving the result. Both reasons option C was
> rejected (Node dependency, coupling to wrangler's private API) are gone.
> The bucket sink shipped; a CMCP sink has not. The raw wrangler endpoint
> remains the compatibility contract and is unchanged.

## The question

`celld/` is MIT and claimed to be "complete on its own"
([product-shape](../product-shape.md)). If you self-host it with no
managed control plane, how do you deploy code?

## What exists today (verified in the code)

**The engine only ever loads code from the bucket.** `load_deploy()`
(`celld/src/main.rs:1421-1439`) does three reads:

1. `deploy/current.json` → `DeployPointer`
2. `<prefix>/manifest.json` → `Manifest`
3. `<prefix>/<main_module>`, plus every other module listed

No control plane is on that path. The contract is defined in MIT Rust in
`celld/src/protocol.rs`, whose header says it outright:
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
- **Nothing in `celld/` can receive a `wrangler deploy`.** The only two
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

**D. `celld deploy`, native sender with an esbuild subprocess.**
Accepted direction 2026-07-28. Not C: nothing shells out to wrangler and
no Cloudflare-shaped API is involved. celld runs esbuild directly, reads
the allowlisted config keys itself, and writes the four objects (option B's
sink) or posts to CMCP. Both of C's rejection reasons are gone — esbuild
is a standalone Go binary, so there is no Node dependency, and there is no
private API to couple to.

The sizing that made this cheap, measured against wrangler 4.113.0:
**on the deploy path wrangler adds nothing to esbuild's output.** Every
middleware injection (`ensure-req-body-drained`, `scheduled`,
`miniflare3-json-error`, `patch-console-prefix`) is gated on
`targetConsumer === "dev"`; the loader facades apply only to legacy
service-worker format. So `wrangler deploy` is esbuild plus config→metadata
plus the multipart upload — and we already own the receiving end of the
last two. What is left for a native sender is a subprocess, an allowlist,
and four object writes.

`nodejs_compat` needs no polyfill work. Wrangler injects unenv, a JS
package we could not call anyway; celld implements the workerd subset
itself ([workerd-tests](../workerd-tests.md)), so the correct setting is
`--external node:*` and let the runtime provide them.

### Alternatives considered on the way to D (2026-07-28)

All were explored against wrangler 4.113.0 before D was chosen. None is
wrong; each loses on a specific point.

- **D1. Thin wrapper: merge config, shell to `wrangler deploy`.** Write a
  config beside the user's with `workers_dev: false` injected, run wrangler
  against it, and print our own summary. Output need not be scraped:
  `WRANGLER_OUTPUT_FILE_PATH` makes wrangler emit structured JSONL
  (`{type: "deploy", version_id, targets, worker_name, …}`). Cheapest
  possible, and zero new server surface. **Loses:** this is option C with
  better plumbing — still Node on PATH, still coupled to wrangler's private
  API, still a wrapper around a tool that thinks it is talking to
  Cloudflare.
- **D2. Wrangler as bundler only.** `wrangler deploy --dry-run --outdir`
  (confirmed present: "Compile a project and run checks without actually
  uploading the Worker") bundles and stops; celld does the upload over its
  own wire. Keeps wrangler's real value, drops the private-API coupling.
  **Loses:** still Node, and it is unverified whether `--outdir` emits the
  binding/migration metadata or only the bundle — if not, we are parsing
  `wrangler.jsonc` ourselves anyway, which is D with extra steps.
- **D3. Pure Rust, no bundler at all.** Walk relative imports into a module
  list (celld already loads multi-module manifests) and strip TS types with
  `oxc_transformer` or `swc`; refuse bare specifiers with "bundle first".
  Viable because the starter's `worker.ts` imports nothing — for it,
  "bundling" is type stripping. **Loses:** puts a JS/TS parser in the MIT
  engine, which today has none, and refuses npm outright.
- **D4. Rolldown built in.** `rolldown` 1.2.0 is on crates.io under MIT
  with the full crate family, and Vite 8.1.1 depends on `rolldown ~1.1.3`
  and not esbuild — so the vite-chat starter's client bundle already goes
  through it. Keeps celld a single static binary, which is the product's
  own pitch, and collapses bundler identity into `Cargo.lock`. **Loses:**
  ~16k total downloads and no docs.rs, so the Rust API is published but
  effectively undocumented and we would absorb churn; and rolldown is not
  esbuild, so equivalence with wrangler must be *proven* rather than
  obtained by matching flags. The strongest revisit candidate if the
  subprocess dependency becomes painful.
- **D5. `deno bundle`.** esbuild underneath, with the flags we need
  (`--platform browser`, `--format esm`, `--external`, `--conditions`,
  `--packages`). **Loses:** ~150 MB binary vs ~10 MB, plus Deno-flavored
  resolution defaults. Wins only if a sender ever wants jsr or `deno.json`
  semantics.

Two consequences to accept with D:

1. **esbuild is resolved from PATH and missing esbuild is a hard error.**
   Decided 2026-07-28: no download, no cache, no vendoring — print
   "esbuild not found" and stop. The cost is that deploy identity then
   varies with whichever esbuild the user has, so the same source can hash
   to two versions on two machines and cells will see a redeploy. Record
   the esbuild version in the manifest so that is diagnosable rather than
   mysterious.
2. **The esbuild flags are a compat contract, not an implementation
   detail.** `format`, `platform`, `conditions`, `external`, `define`,
   `alias`, `target`, and `defineNavigatorUserAgent` decide whether the
   same source behaves identically through `wrangler deploy` and
   `celld deploy`. That belongs in a differential gate in `tests/`.

Constraints 2–6 below apply to D unchanged. Constraint 1 (bucket-only)
does not: D is explicitly allowed to target CMCP, and the wrangler
endpoint stays exactly as it is for everyone migrating an existing Worker
([deployments](../deployments.md), "The deploy URL wrangler prints is not
ours to fix").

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
