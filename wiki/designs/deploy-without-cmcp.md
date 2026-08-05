# Deploying without the control plane

> **Status: DECIDED AND BUILT (option D).** First punted 2026-07-26
> ("there are no users of any kind yet"); reopened 2026-07-28 and built.
> `celld deploy` (`celld/crates/celld/deploy.rs`) bundles with an esbuild
> subprocess and writes the four bucket objects;
> `tests/runtime/native_deploy.ts` proves a real project through real
> esbuild to a real celld serving the result. The bucket sink shipped; a
> CMCP sink has not. The raw wrangler endpoint remains the compatibility
> contract, unchanged. Asset authoring rode the same command later
> ([static-assets](static-assets.md)).

## The question

`celld/` is Apache-2.0 and claimed to be "complete on its own"
([product-shape](../market/product-shape.md)). Self-hosted with no managed
control plane, how do you deploy code?

## The ground truth

The engine only ever loads code from the bucket: `load_deploy()` reads
`deploy/current.json` → `DeployPointer`, `<prefix>/manifest.json` →
`Manifest`, then every listed module. No control plane is on that path; the
contract is defined in open Rust in `celld/crates/celld/protocol.rs`
("These objects are the interface; nothing else is exchanged"). So **a
deploy is four object writes**: modules, manifest, and a conditional PUT on
the fleet-wide pointer. `load_deploy` runs at boot — nothing polls the
pointer, so flipping it does nothing until nodes restart (the `exit(75)`
restart-on-deploy path fires only in managed mode).

Credentials: standalone and managed-BYO operators have bucket credentials
by construction; managed-R2 users have none on the deploying machine and
never should, so self-host deploy tooling is only coherent for the BYO
modes. A scoped deploy credential wants only `PutObject` on
`deploy/<script>/<version>/*`, GET + conditional PUT on
`deploy/current.json`, and `ListObjectsV2` on `deploy/` — nothing on
`cells/`, `nodes/`, or the LTX prefixes. Backend-dependent (S3 IAM does
prefix conditions cleanly; R2 token scoping is coarser); verify per backend
before documenting as a guarantee.

## The D decision

**`celld deploy`: a native sender with an esbuild subprocess.** Not a local
wrangler shim (the rejected option C): nothing shells out to wrangler and
no Cloudflare-shaped API is involved. C's two fatal flaws — a Node/wrangler
dependency, and coupling to wrangler's undocumented private API whose worst
failure mode is customer source *silently* uploading to real Cloudflare —
do not exist for D. The sizing that made D cheap, measured against wrangler
4.113.0: on the deploy path wrangler adds nothing to esbuild's output
(every middleware injection is gated on `targetConsumer === "dev"`), so
`wrangler deploy` is esbuild + config→metadata + multipart upload, and we
own the receiving end of the last two. `nodejs_compat` needs no polyfill
work: `--external node:*` and let the runtime provide the workerd subset it
already implements.

Two consequences accepted with D:

1. **esbuild is resolved from PATH; missing esbuild is a hard error.** No
   download, no vendoring. Deploy identity then varies with the user's
   esbuild, so the esbuild version is recorded in the manifest to make
   cross-machine version skew diagnosable rather than mysterious.
2. **The esbuild flags are a compat contract**, not an implementation
   detail: `format`, `platform`, `conditions`, `external`, `define`,
   `alias`, `target` decide whether the same source behaves identically
   through `wrangler deploy` and `celld deploy`. That belongs in a
   differential gate in `tests/`.

Alternatives that lost on the way to D: a thin wrangler wrapper (still Node
+ private API), wrangler as bundler only via `--dry-run --outdir`
(unverified metadata emission — tested 2026-07-27, it emits only the
bundle, source map, and README), pure-Rust type-stripping (a JS/TS parser
in the engine; refuses npm), rolldown built-in (undocumented Rust API,
equivalence with esbuild must be proven — strongest revisit candidate if
the subprocess hurts), and `deno bundle` (~150 MB dependency).

## The six constraints

1. **Bucket-only.** The command talks to the bucket and nothing else, and
   needs only bucket credentials. (D is additionally allowed to target CMCP
   as a sink; the wrangler endpoint stays as-is for migrations.)
2. **Not a `wrangler deploy` replacement, and CMCP stays stronger.**
3. **Allowlist and fail loudly.** Parse only config keys it genuinely
   understands and *error* on anything else — "unsupported; deploy through
   CMCP", never a quietly wrong manifest. Refusing is compat-safe; guessing
   produces confusing activation failures.
4. **Version identity lives in the open `protocol` code with shared test
   vectors, and CMCP conforms to it.** Hash sorted module contents +
   normalized metadata, never the raw upload (the P0H bug). Two receivers
   computing their own hashes means identical code deploys as two versions.
5. **Idempotent, and conditional on the pointer.** Same input → same
   version → same objects; If-Match so concurrent deploys produce a loser,
   not a lost write.
6. **Say what happens next.** Flipping the pointer changes nothing until
   nodes restart; the command must print exactly that or the feature reads
   as broken.

## Singleton operations: skip canary, make rollback fast

A cell is a singleton, so red/green is structurally impossible and rolling
restart with drain is a `for` loop with a health check, not a product.
Version skew is a problem *canary creates*, not one deploys have: "flip the
pointer, roll the nodes" bounds skew to minutes, while per-cell lazy
adoption (`--drain`, percent rollouts — `DeployPointer.rollout.percent` is
dead code today) is what makes skew unbounded. Rollback is a pointer CAS
plus another node roll, costing about what rolling forward costs. So
**"deploy everything, watch, revert quickly" likely dominates "canary 1%
and carry the skew machinery"** — untested, but it is the question to
settle before anyone builds `rollout.percent`.

Honest consequence: the CMCP moat is **thinner** than "deploy
orchestration" implies. What is genuinely hard to replicate is storage
provisioning and credential lifecycle (`provisioner/`), not rolling
restarts.

## Open questions

- Should standalone mode poll the pointer and `exit(75)` on change, reusing
  the managed supervisor contract? Removes an asymmetry; costs one small
  idle GET per node per interval (flat in cell count).
- The managed flow is control-plane-first (wrangler → CMCP queue → agent
  writes the bucket), the inverse of the bucket-first design argued in
  [deployments](../engine/deployments.md) — two paths carrying the same
  data. Worth reconciling one day; does not change the self-host answer.
