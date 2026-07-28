# Versioned static assets in managed and standalone deployments

> **Status: ACCEPTED; CMCP IMPLEMENTED AND PROVEN LOCALLY, 2026-07-27.**
> ry explicitly chose to implement real Wrangler `assets.directory` through
> CMCP first and defer standalone authoring until the observed protocol is
> proven end to end. This narrowly revises the former permanent "no static
> hosting" decision as recorded in [design-principles](../design-principles.md)
> and [scope-beyond-do](../scope-beyond-do.md).

## Decision in one paragraph

Treat files declared by Wrangler's `assets.directory` as immutable,
content-addressed **deployment artifacts**. Store one asset index beside each
versioned script manifest and store each unique body once in a reserved blob
prefix in the fleet bucket. A celld loads the small index at boot and fetches
asset bodies from that bucket on demand through a bounded, disposable local
cache. CMCP implements Wrangler's upload-session protocol and temporarily
stages new bodies before an enrolled node verifies and writes them to the fleet
bucket. A standalone bucket deployer writes the same objects directly. CMCP
does not serve assets, and neither path copies the entire asset set to every
celld.

## Implementation status

The shared public format, runtime serving path, and CMCP receiver now exist.
A pinned real Wrangler 4.113 deployment has passed this entire local path:

```text
Vite dist directory
  -> Wrangler upload session (raw and bulk transports)
  -> CMCP staging and completion token
  -> enrolled celld claim and SHA-256 verification
  -> fleet S3 bucket
  -> actual celld restart
  -> HTTP assets, Worker routes, and configured asset binding
```

The executable proof covers Worker-plus-assets and asset-only deployments,
zero-body reuse on a second identical deploy, lazy bucket reads, bounded disk
cache, SPA navigation, Worker fallback, arbitrary binding names,
`run_worker_first`, `_headers`, `_redirects`, GET, HEAD, ETag/304, byte ranges,
and capability rejection when any active node is too old. CMCP accepts at most
20,000 files, 25 MiB per file, and 1 GiB in aggregate for this first release.

The standalone **runtime** consumes exactly the same bucket objects; there is
no managed-only artifact format. The standalone **authoring path** remains
deliberately unimplemented. Wrangler's real protocol has now fixed the shared
shape, but release and production proof of the CMCP path come before deciding
whether direct bucket authoring belongs in `celld` or a companion tool.

This is narrower than "static hosting." It makes an ordinary Worker deployment
complete—code, Durable Object classes, and its co-deployed public files—without
adding a general object-store binding, global CDN, custom-domain product, build
system, or multi-tenant compute platform.

## Why now

The north-star task is intentionally ordinary:

> Build me a real-time chat app using Vite; deploy it using celld.dev on
> exe.dev.

Vite produces a directory of browser assets. Current celld accepts the Worker
modules in Wrangler's final multipart upload but rejects Wrangler's preceding
asset upload:

```text
Historically, Wrangler stopped here because its assets upload protocol was not
implemented.
```

The round-6 proof therefore needed a celld-specific public scaffold and a
manual way to make its page available. It did not prove that a context-free
agent can take a normal Vite project and deploy it unchanged. Native
`assets.directory` is the remaining protocol gap.

There are two deployment paths:

1. **Managed / CMCP.** Wrangler sends artifacts to CMCP. An enrolled celld
   claims the deployment, downloads verified artifacts, and writes them to the
   fleet bucket.
2. **Standalone / no CMCP.** The runtime reads deployment objects directly
   from an operator-owned bucket. Today an operator or CI system must author
   those objects itself and restart celld after changing the pointer.

Assets cannot become a CMCP-only durable format without breaking the
BYO-bucket product spine. They also should not create two deployment
identities or serving behaviors.

## Prior behavior and compatibility constraints

The public protocol currently has:

```text
deploy/<script>/current.json
deploy/<script>/<version>/manifest.json
deploy/<script>/<version>/<module>
```

`current.json` names a version prefix. At boot, celld reads the pointer,
manifest, main module, and every additional module into memory. Managed apply
downloads each module from CMCP, verifies its SHA-256, writes it to the fleet
bucket, writes the manifest, and writes the pointer last.

The `Manifest` in `cells/src/protocol.rs` has no asset set. Its
`main_module` is required, so it also cannot represent Wrangler's asset-only
deployment.

### Local files are a development escape hatch

`CELLS_ASSETS_DIR` currently makes celld read an asset directly from a local
directory. It is useful for development, but:

- the directory is node-local and unversioned;
- activation is not atomic with the Worker version;
- every VM needs an out-of-band copy;
- rollback cannot recover the corresponding directory;
- bodies are outside the fleet's durability domain; and
- `env.ASSETS` is tied to that variable rather than a deployment binding.

It should remain a deliberate local-development override, not become the
production implementation.

### Wrangler dry-run is not a standalone artifact format

As documented in
[deploy-without-cmcp](deploy-without-cmcp.md), standalone celld reads only the
bucket. It does not receive `wrangler deploy`.

We tested current Wrangler with:

```sh
wrangler deploy --dry-run --outdir <directory>
```

Wrangler read the asset directory but emitted only the bundled Worker, source
map, and README. It did not emit the asset bodies, normalized asset manifest,
or final deployment metadata. A standalone deployer cannot consume dry-run
output as a complete stable interface.

## Wrangler and Cloudflare protocol research

The protocol to accept is documented by Cloudflare and implemented by current
Wrangler:

1. Wrangler walks `assets.directory` and creates a path manifest. Each entry
   contains a Wrangler asset hash and byte size.
2. It posts that manifest to
   `.../workers/scripts/<script>/assets-upload-session`.
3. The server returns an upload token and buckets containing only the hashes
   it still needs.
4. Wrangler uploads the missing bodies.
5. The final upload response returns a completion token.
6. Wrangler puts that completion token and routing config in the final Worker
   multipart metadata as `assets.jwt`.

Current Wrangler supports two body transports:

- the documented bulk multipart endpoint, with base64-encoded parts and
  bounded batches; and
- a raw single-asset endpoint when a claim in the upload token advertises that
  capability.

The raw endpoint is preferable because it permits streaming and avoids base64
expansion. The documented bulk endpoint should still work for compatibility.

Important details:

- Wrangler's current asset hash is the first 32 hexadecimal characters of a
  BLAKE3 hash over the base64 contents plus file extension. It is an upload
  session alias, not a sufficient internal integrity address.
- `_headers` and `_redirects` are removed from the public file manifest and
  sent as routing configuration.
- An asset binding may have any configured name; `ASSETS` is conventional.
- `run_worker_first` may be a boolean or a route list with negative patterns.
- An asset-only deployment has no Worker main module.
- HTML canonicalization and not-found behavior belong to the deployment.

Cloudflare currently allows 20,000 files on its free plan, 100,000 on paid
plans, and 25 MiB per file. Those are compatibility references, not limits
celld should promise before measuring its own behavior.

Primary references:

- [Direct Uploads](https://developers.cloudflare.com/workers/static-assets/direct-upload/)
- [Static Assets](https://developers.cloudflare.com/workers/static-assets/)
- [Asset binding](https://developers.cloudflare.com/workers/static-assets/binding/)
- [HTML handling](https://developers.cloudflare.com/workers/static-assets/routing/advanced/html-handling/)
- [Static-site generation routing](https://developers.cloudflare.com/workers/static-assets/routing/static-site-generation/)
- [`_headers`](https://developers.cloudflare.com/workers/static-assets/headers/)
- [`_redirects`](https://developers.cloudflare.com/workers/static-assets/redirects/)
- [Workers limits](https://developers.cloudflare.com/workers/platform/limits/)
- [Wrangler asset upload source](https://github.com/cloudflare/workers-sdk/blob/main/packages/deploy-helpers/src/deploy/helpers/assets.ts)
- [Wrangler asset hashing source](https://github.com/cloudflare/workers-sdk/blob/main/packages/deploy-helpers/src/deploy/helpers/hash.ts)
- [Wrangler upload-form source](https://github.com/cloudflare/workers-sdk/blob/main/packages/deploy-helpers/src/deploy/helpers/create-worker-upload-form.ts)

## Scope boundary

This design originally conflicted with two recorded permanent decisions: "no
static hosting" in [design-principles](../design-principles.md), and static
assets as a Workers-platform feature in
[scope-beyond-do](../scope-beyond-do.md). ry resolved it on 2026-07-27 by
choosing the narrow deployment-artifact interpretation below.

The proposed revision is:

> A versioned script deployment may include immutable public files needed by
> that script. Those files are deployment artifacts, use the deployment's
> existing fleet bucket and URL, and have no independent storage or hosting
> lifecycle.

In scope:

- Worker-plus-assets and asset-only Wrangler deployments;
- asset-first and Worker-first routing;
- the configured asset fetch binding;
- versioned rollback of code and assets together;
- identical durable objects and behavior in managed and standalone modes; and
- enough Cloudflare-compatible routing for an ordinary Vite application.

Still out:

- R2/KV-compatible application bindings or a general file manager;
- arbitrary asset origins, a global CDN, or a public bucket API;
- custom domains, TLS, DNS, and multi-site tenancy;
- a build system, package manager, image pipeline, or CI service; and
- CMCP proxying or serving customer data.

If that distinction is not acceptable, the product should keep rejecting
`assets.directory` and make agents deploy the page elsewhere. It should not
accept a normal configuration while silently changing its meaning.

## Invariants

1. **One durable format.** CMCP and standalone deployment produce the same
   protocol objects and version ID for the same input.
2. **The fleet bucket is authoritative.** A running celld needs no CMCP access
   to serve an applied deployment.
3. **Atomic activation.** A pointer selects Worker modules, asset index,
   routing config, and bodies as one version.
4. **No eager fleet-wide copies.** Bodies are uploaded once and fetched by a
   node only when requested.
5. **Bounded memory and disk.** A large asset directory is never held in
   memory, sent in one command, or fully materialized on every VM.
6. **Content integrity.** Transport and bucket reads use a full SHA-256 over
   the exact body bytes.
7. **Retry safety.** Upload, apply, publication, rollback, and cleanup are
   idempotent.
8. **Loud incompatibility.** Unsupported routing, old runtimes, invalid paths,
   missing bodies, and corruption fail explicitly.
9. **No-assets deployments retain the current fast path.**

## Durable object layout

Reserve a blob prefix outside every script version:

```text
deploy/<script>/current.json
deploy/<script>/<version>/manifest.json
deploy/<script>/<version>/assets.json
deploy/<script>/<version>/<module>

deploy-blobs/assets/sha256/<first-two-hex>/<full-sha256>
```

Asset bodies are individual immutable objects, not an archive. This permits
lazy reads, streaming and ranges, cross-version deduplication, bounded caching,
and rollback without re-uploading a previous bundle.

Full SHA-256 is the internal address. The shorter Wrangler hash remains only a
session key. Equal body bytes with different extensions can share a blob while
retaining different content types and routes.

On backends that support `If-None-Match: *`, blob creation should be
conditional. On portable S3-compatible backends without it, overwriting a
content-addressed key with the same verified bytes is idempotent. A read that
does not match the key is corruption and fails closed.

## Public protocol changes

The durable schema belongs in `cells/src/protocol.rs`, not closed CMCP code.
The precise Rust types can be settled during implementation, but the wire
shape should express:

```json
{
  "schema_version": 2,
  "script_name": "chat",
  "main_module": "index.js",
  "do_classes": ["ChatRoom"],
  "sqlite_classes": ["ChatRoom"],
  "modules": [],
  "assets": {
    "index": "assets.json",
    "sha256": "<sha256 of canonical assets.json>",
    "file_count": 37,
    "total_bytes": 812345
  },
  "required_features": ["assets-v1"]
}
```

`main_module` becomes optional for asset-only deployments. An absent `assets`
preserves current behavior. A new runtime treats an absent schema version as
legacy.

`assets.json` is a canonical, path-sorted index:

```json
{
  "schema_version": 1,
  "entries": {
    "/assets/app-B7Q3.js": {
      "sha256": "<64 lowercase hex>",
      "bytes": 187223,
      "content_type": "text/javascript; charset=utf-8"
    },
    "/index.html": {
      "sha256": "<64 lowercase hex>",
      "bytes": 492,
      "content_type": "text/html; charset=utf-8"
    }
  },
  "config": {
    "binding": "ASSETS",
    "html_handling": "auto-trailing-slash",
    "not_found_handling": "single-page-application",
    "run_worker_first": false,
    "headers": null,
    "redirects": null,
    "compatibility_date": "2026-07-27",
    "compatibility_flags": []
  }
}
```

`run_worker_first` also accepts a canonical ordered list. `headers` and
`redirects` contain normalized text received from Wrangler. The public Rust
runtime owns authoritative parsing; managed apply runs that validation before
changing the pointer. CMCP can reject obvious size or syntax violations
earlier but must not invent a second routing interpretation.

The version ID must move into the public protocol and hash:

- sorted normalized module names and contents;
- normalized Worker deployment metadata; and
- the canonical asset index, including routing configuration.

It must not hash raw multipart framing, upload tokens, temporary artifact keys,
timestamps, or arrival order. CMCP strips transient `assets.jwt` before
retaining metadata; otherwise unchanged input gets a new version whenever its
completion token changes.

Shared version vectors belong in the private `tests/` corpus. Tests do not move
under `cells/`.

## Managed / CMCP path

### Create a session

CMCP implements Wrangler's
`POST /accounts/:account/workers/scripts/:script/assets-upload-session`.
Before accepting bodies it:

- authenticates the normal deployment token;
- resolves account, environment, fleet, and script;
- canonicalizes every URL path and rejects normalized duplicates;
- validates hashes, sizes, file count, and total declared bytes;
- limits the request body and open sessions; and
- stores the exact manifest under a random short-lived session ID.

The returned upload token should be a standard three-part HMAC JWT, not the
existing two-part internal signed payload. Wrangler accepts an opaque token
for bulk upload, but decodes the JWT payload to discover single-asset support.

The token lives for roughly one hour and is scoped to one fleet, script,
manifest digest, session, exact set of hashes and sizes, total-byte ceiling,
and the upload endpoints. It is not a fleet deployment credential.

### Reuse known bodies

CMCP keeps an alias registry:

```text
(fleet, wrangler_hash, bytes) -> full_sha256, durable_state
```

Only aliases acknowledged in that fleet's bucket are omitted from the missing
buckets. A temporary CMCP artifact is not durable proof.

If a customer deletes or corrupts a BYO object, apply fails, invalidates the
alias, and a retry requests the body again. Worker fallback must not hide a
broken active deployment.

### Receive missing bodies

Advertise Wrangler's raw single-asset mode with conservative concurrency. For
each upload:

- authorize the hash against the session;
- stream it to CMCP's temporary artifact bucket;
- compute full SHA-256 while streaming;
- enforce declared and actual byte limits;
- record content type separately from body identity; and
- make retries idempotent.

Cloudflare Workers supports streaming R2 writes and
`DigestStream("SHA-256")`, so a 25 MiB file need not be buffered in memory.

Also implement the documented bulk multipart endpoint. It has base64 and
multipart overhead, so bound every bucket and process parts with small
concurrency. Never accept the whole directory as one unbounded form.

When all entries are reused or uploaded, CMCP returns a short-lived completion
JWT binding the path-to-SHA map and routing-manifest digest to that fleet,
script, and session.

### Final Worker upload and apply

The existing script endpoint validates the completion JWT and asset config
before queueing a deployment. It accepts Worker-plus-assets and asset-only
deployments. It rejects an expired, incomplete, cross-fleet, cross-script, or
manifest-mismatched token.

The queued command references a compact asset index; it does not contain tens
of thousands of file records. The claiming celld:

1. validates the public protocol and required features;
2. downloads new staged bodies with bounded concurrency;
3. verifies byte length and full SHA-256;
4. writes them under `deploy-blobs/assets/sha256/...`;
5. writes modules and canonical `assets.json`;
6. writes and verifies `manifest.json`;
7. writes `current.json` last; and
8. acknowledges only after every durable write succeeds.

Existing blobs need not be downloaded from CMCP again. The previous pointer
remains live on failure. Retries converge on the same version.

Pointer publication needs the same compare-and-swap discipline proposed for
standalone deployment. That race is not asset-specific, but adding another
artifact family should not deepen it.

After acknowledgement, CMCP marks new aliases reusable and expires temporary
artifacts after a retention window. Staging is transport, not custody.

### Managed storage

Assets count against the fleet's managed bucket allowance. CMCP needs quotas
for open sessions, staged unapplied bytes, upload rate, files and bytes per
deployment, and retention.

The control plane does not retain a separate permanent copy. For managed R2,
the enrolled node already has its issued bucket credential. For BYO storage,
CMCP still never receives the customer's credential; the enrolled node makes
the durable write.

## Standalone / non-CMCP path

Standalone mode has no upload session, JWT, CMCP staging, deployment queue, or
agent download. The deploy machine already has bucket credentials, so it
writes the public protocol directly.

A future narrow, open, bucket-only command could be:

```sh
celld deploy \
  --script chat \
  --modules ./dist-worker \
  --assets ./dist/client \
  --asset-binding ASSETS \
  --not-found-handling single-page-application
```

This revises the tooling punt in
[deploy-without-cmcp](deploy-without-cmcp.md) only if standalone use justifies
it. The durable protocol can ship first; CI can author the same objects before
the convenience command exists.

The command:

1. walks the directory with documented exclusions and strict symlink rules;
2. streams each file through SHA-256;
3. idempotently writes missing blobs;
4. builds the same canonical `assets.json`;
5. derives the same version ID as CMCP;
6. writes modules, index, and manifest;
7. changes `current.json` last with compare-and-swap; and
8. prints the exact restart required by today's standalone runtime.

It is not a build system. It does not run npm, shell out to Wrangler, infer a
framework, or parse the entire Wrangler configuration language. Asset config
uses a small explicit allowlist; unknown behavior is an error.

A fake local Cloudflare API remains rejected. It would duplicate the private
receiver, require Node, depend on Wrangler internals, and risk leaking source
to Cloudflare if an endpoint escaped the configured base URL.

Pointer polling and `exit(75)` in standalone mode are a useful separate
improvement. Until then, the command must say that the version is durable but
inactive until each celld restarts.

Keep `CELLS_ASSETS_DIR` for development. If a versioned deployment also has
assets, refuse to start with that variable unless an explicit development
override is set. Silently shadowing deployed files makes rollback untrustworthy.

## Runtime serving

At activation, celld loads the pointer, Worker modules, and the small asset
index and parsed routing rules. It does **not** read bodies. A 20,000-file site
increases index memory, not boot-time bucket reads or local file copies.

An `AssetResolver` owns:

- the immutable index and routing config;
- the fleet-bucket client;
- a bounded local disk cache keyed by full SHA-256; and
- single-flight state so concurrent cold requests fetch one body.

The cache is optional and disposable. It lives outside Litestream directories,
has a configurable byte ceiling, evicts least-recently-used bodies, and repairs
misses from the bucket. Scripts on one node can share cache entries by digest.

In a five-node fleet:

- the applier writes each new body once to the shared fleet bucket;
- none of the five nodes downloads the site during deployment;
- the first request for an asset on one node fetches that body;
- later requests on that node use its cache; and
- another node fetches it only if traffic reaches that node.

Hot files may occupy cache space on several nodes. That duplication is bounded
and demand-driven, unlike copying every file to every celld.

### Routing

For non-WebSocket `GET` or `HEAD`:

1. If `run_worker_first` selects the path, run the Worker.
2. Otherwise apply asset redirects and HTML canonicalization.
3. Resolve an exact file or configured HTML variant.
4. Apply SPA or 404-page not-found behavior.
5. If no asset response was selected and a Worker exists, run it.
6. Otherwise return 404.

The exact matrix comes from Cloudflare's documented behavior, including
negative Worker-first patterns and redirect/header ordering.
Compatibility-date behavior is explicit, not silently changed on upgrade.

A missing or corrupt referenced blob returns 5xx and a diagnostic event. It
does not fall through to the Worker.

Initial response behavior:

- content type from the index;
- ETag from the full digest, `If-None-Match`, and 304;
- correct bodyless `HEAD`;
- `Cache-Control: public, max-age=0, must-revalidate` by default, adjusted for
  request semantics such as `Authorization`;
- validated `_headers`; and
- byte ranges either implemented or rejected explicitly.

There is no cross-node or global CDN-cache promise.

### Binding

If Wrangler declares an asset binding, inject it under that name:

```js
const response = await env.ASSETS.fetch(request);
```

It calls the same resolver asynchronously, without an HTTP ingress loop or
recursive Worker execution. Co-hosted scripts carry their own asset sets.

The current synchronous local-filesystem `__asset_get` bridge cannot serve
this path. Bucket reads are asynchronous and may stream, so the runtime needs
an async bridge with bounded body handling or a streaming channel.

## Limits and backpressure

Do not promise Cloudflare's 100,000-file limit initially. Recommended beta
ceilings:

- 20,000 paths;
- 25 MiB per body;
- total bytes bounded in line with the managed fleet's storage allowance;
- small upload/apply concurrency; and
- configurable cache bytes independent of deployment size.

The aggregate ceiling and default cache size require measurement. A possible
1 GiB deployment ceiling resembles today's managed storage scale but should
not become a contract without testing version retention, database state, and
temporary staging together.

Manifests, token claims, D1 rows, and agent commands need separate limits. A
20,000-entry map belongs in artifact storage and the fleet bucket, referenced
by digest—not copied into each command row or JWT.

## Atomicity, rollback, and garbage collection

Publication order:

```text
immutable asset bodies
immutable modules
immutable assets.json
immutable manifest.json
current.json  # only mutable commit point
```

Readers see the previous pointer or the complete new version. Early body
uploads are unreachable until a pointer selects a referencing manifest.
Rollback changes the pointer to a retained version and restarts or reloads
nodes; bodies do not move.

Deletion is conservative:

1. Expired CMCP sessions and staged bodies have a TTL.
2. Durable blobs are not deleted in the first release. A leak is safer than
   deleting a retained rollback dependency.
3. Later GC is mark-and-sweep over retained manifests with a grace period,
   tombstone/dry-run phase, and observability.

Normal deployment never synchronously deletes the previous version or updates
a fragile reference count.

## Mixed runtime versions

An old celld might deserialize a new manifest while ignoring `assets`, then run
the Worker without its files. Asset deployments therefore require:

- `required_features: ["assets-v1"]` in the manifest;
- capability reporting by every node eligible to serve the environment;
- CMCP activation only when the environment supports the requirement;
- agent rejection before any pointer write; and
- runtime release before CMCP advertises upload support.

Checking only the applying node is insufficient in a multi-node environment.
Standalone docs likewise require an assets-capable binary on every node before
publication.

## Security

Path handling rejects traversal after percent decoding, backslashes, NUL,
invalid encodings, duplicates after normalization, reserved paths, and
symlinks escaping the directory. Match Wrangler's `_worker.js` safeguard.
Assets are public when reachable; warn against publishing source, credentials,
or unwanted source maps.

Content type, custom headers, and redirects are untrusted metadata. Reject
CR/LF, invalid names, hop-by-hop headers, unsafe destinations, and excessive
rules or bytes.

Upload and completion JWTs are short-lived, narrowly scoped, and distinct from
the deploy token. Logs and durable metadata never contain bearer tokens.

A standalone deploy credential wants access only to:

```text
deploy/<script>/
deploy-blobs/assets/
```

R2 and S3 policy granularity must be verified before docs promise that exact
scope.

## Observability

The canonical asset-request event includes fleet, environment, script,
version, request and resolved paths, routing decision, digest, bytes, cache
outcome, bucket latency, response status, and total latency. Errors include
expected digest and bucket key but never tokens or body contents.

Deployment events include declared, reused, uploaded, and applied file/byte
counts; dedup ratio; staging age; verification failures; pointer outcome; and
cleanup state. This shows whether the feature adds unacceptable cold latency,
bucket operations, disk pressure, or CMCP custody.

## Test and proof plan

Substantive engine tests stay in the private `tests/` corpus.

### Protocol and receiver

- Golden version vectors shared by CMCP and public Rust.
- Pinned real Wrangler uploads Worker-plus-assets and asset-only deployments
  through raw and bulk transports.
- An outbound leak trap proves tests never reach Cloudflare.
- Retry, expiration, duplicate, missing, cross-fleet/script, collision, and
  token-redaction cases.
- Large-file streaming and memory ceilings.
- `_headers`, `_redirects`, `.assetsignore`, and `_worker.js` safety.

### Managed and standalone

- Managed R2 and BYO bucket paths.
- All-new, all-reused, and partially changed Vite builds.
- CMCP unavailable after apply while the page continues to work.
- Failure leaves the previous pointer active; reload and rollback work.
- Multiple nodes prove no bodies are read at boot and only requested bodies
  enter each cache.
- Standalone and CMCP input produce the same protocol bytes and version.
- Standalone makes no CMCP requests, detects concurrent pointer writes, prints
  the restart, and rejects mixed runtime capabilities.

### Runtime

- Exact paths, HTML modes, SPA and 404-page fallback.
- Worker-first boolean, positive/negative routes, and Worker fallback.
- Arbitrary binding names and binding `fetch`.
- Redirect/header precedence; GET, HEAD, ETag/304, ranges, and content types.
- Missing/corrupt bodies, asset-only deployments, and co-hosted scripts.
- 20,000-path startup, large cold bodies, eviction, and single-flight.
- A no-assets benchmark proving the existing Worker path does not regress.

The north-star proof is a fresh agent given only the original sentence. It
creates a stock Vite app with a Worker/DO API, keeps normal
`assets.directory`, installs stable celld on a fresh exe.dev VM, deploys
through Wrangler, and verifies the page plus two-client real-time behavior. No
celld-specific starter or manual asset copy is allowed.

## Delivery sequence

1. **Decide scope.** **Done 2026-07-27:** co-deployed immutable assets are part
   of deployment; general static hosting remains out.
2. **Public protocol and runtime.** **Done locally:** add version identity, asset index, lazy
   bucket resolver, routing, binding, cache, and private conformance tests.
3. **CMCP protocol.** **Done locally:** add sessions, raw and bulk upload, completion JWT,
   staging, alias reuse, feature gates, and enrolled-node apply.
4. **Release in dependency order.** Runtime, then CMCP receiver, then agent
   docs; prove on edge before stable.
5. **Remove workarounds.** Replace the single-file starter with ordinary Vite
   output only after the executable Wrangler-to-celld proof passes.
6. **Standalone authoring.** After the managed proof is released, test direct
   bucket authoring against the frozen public format and decide whether it
   belongs in `celld` or a companion tool.
7. **North-star proof.** With no repository context, deploy stock Vite plus a
   Worker API to a fresh exe.dev VM through the default channel.
8. **Retire historical workarounds.** After that proof, remove or
   demote the special scaffold and unsupported-protocol warning.
9. **Raise limits and add GC from evidence.**

`_headers`, `_redirects`, route-list Worker-first behavior, and the chosen HTML
fallback must be correct before advertising full `assets.directory` support.
An experimental release may reject them loudly, but must not ignore them.

## Rejected alternatives

- **Assets as Worker modules:** they are eagerly loaded everywhere and conflate
  executable and public-file identity.
- **One archive per version:** defeats lazy reads, ranges, and cross-version
  chunk reuse.
- **Copy the directory to every celld:** fleet size multiplies deploy time and
  storage; offline nodes impede activation.
- **Serve from CMCP:** makes CMCP a customer data path and breaks standalone
  and BYO independence.
- **Use Wrangler's hash as the durable key:** it is truncated,
  extension-sensitive, and owned by a moving client implementation.
- **Use `CELLS_ASSETS_DIR` in production:** node-local files cannot activate or
  roll back atomically.
- **Build a standalone Wrangler shim:** it duplicates a private moving API,
  requires Node, and risks an accidental upload to Cloudflare.

## Remaining decisions

- Whether production evidence supports raising the initial 1 GiB deployment
  and 512 MiB per-node cache bounds.
- Whether standalone authoring belongs in `celld` or a companion binary.
- Retention before durable mark-and-sweep becomes necessary.

These do not reopen the architecture: one public index, full-SHA immutable
blobs, pointer activation, lazy per-node caching, temporary CMCP staging, and
the same durable format for standalone.
