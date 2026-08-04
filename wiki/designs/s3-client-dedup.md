# One S3 client: drop aws-sdk-s3 for the object_store the tree already links

**Status: IN PROGRESS (2026-08-04).** Follow-up to [[binary-size]] "next
lever". The engine links two complete S3 clients: `aws-sdk-s3` (+ aws-config,
aws-runtime, smithy — `crates/celld`) and `object_store` (via `celld-ltx`,
proven against R2 in the live fleets). Converge on `object_store`.

## Measured surface to port

Every aws-sdk call in `crates/celld` (grep of request builders): `put_object`
(10, with `if_match`×3 / `if_none_match`×2), `get_object` (7),
`list_objects_v2` (7, prefix + continuation + one max_keys), `head_object`
(3), `delete_object` (3), `head_bucket` (2). No multipart, presign, or copy.

Error classification is 13 `SdkError` matches in 4 files, three patterns:
- **412 → CAS rejected** (ownership_store ×3, dead_node_gc, peer_auth):
  becomes `Error::Precondition` (If-Match) / `Error::AlreadyExists`
  (If-None-Match). Match both — S3 answers 412 for create races, R2 too, and
  object_store maps by mode.
- **NoSuchKey → None** (ownership_store, dead_node_gc, peer_auth):
  `Error::NotFound`.
- **401/403 on head_bucket → credential revoked** (fleet): no head_bucket in
  object_store; validate with a limit-1 list and classify by status in the
  error chain.
Everything else stays the ambiguous "may have committed" context — the
classification the self-fence leans on distinguishes *rejected* (412, safe)
from *unknown* (everything non-2xx-non-412), and that boundary survives the
port unchanged.

## Shape

One adapter module (`crates/celld/bucket.rs`): `Bucket { store: AmazonS3,
bucket: String }` with `get / get_stream / head / put / put_cas(CasGuard) /
delete / list(prefix) / validate`. Built by today's `fleet::s3_client*`
signatures from env or explicit managed credentials, endpoint, region;
`S3ConditionalPut::ETagMatch` enables CAS (R2 supports it). Call sites change
mechanically; `(Client, bucket)` pairs become one `Bucket`.

Timeouts move to `ClientOptions`: connect 3 s, per-request 15 s, retry budget
30 s — mirroring the aws TimeoutConfig the wiki marks a correctness condition
for the node self-fence (fewer knobs: the read-timeout/attempt distinction
collapses into the per-request bound).

## What narrows (accepted)

- Credential chain: env / explicit static / IMDS / web identity — **no
  `~/.aws` profiles, no SSO** (SSO was already cut in [[binary-size]]).
  Document in `limitations.md`.
- `aws_config::AppName` (lease client tagging) has no equivalent; drop.

## Why not a third-party "minimal client"

celld already compiles object_store for ltx replication; any new client adds
a dependency instead of deleting one. rusty-s3 & co. would still need this
same porting work plus their own trust story.

## Found while porting

- **Asset-blob `sha256` metadata survives.** The first port dropped the
  user-metadata write/verify on content-addressed blobs (object_store's
  `head` cannot see it); the native-deploy suite pinned it. Restored via
  `Attribute::Metadata` on put and `GetOptions { head: true }` on verify.
- **Node-record deletes.** The corpus fixture 428s unguarded `nodes/`
  DELETEs. object_store has no conditional DELETE (real S3 ignores If-Match
  on DELETE anyway), so retirement is a fenced CAS tombstone
  (`expires_ms: 0`) followed by a plain delete; the fixture now permits an
  unconditional delete only of an already-dead record, which keeps
  "unguarded deletion of a live lease" a protocol violation.

- **Conditional puts must not retry.** object_store's retry layer re-sends a
  CAS put after an ambiguous 5xx; if the first attempt committed, the retry
  hits the attempt's own etag change, gets a clean 412, and the client
  reports Rejected — converting "may have committed" into a false clean
  rejection. aws-sdk did not retry the PUT, which is what the
  `celld reconciles an S3 CAS whose error arrives after commit` conformance
  test was pinning. `Bucket` therefore holds a second, retry-free transport
  used only by `put_cas`; ambiguous failures surface as `Err` for the
  reconcile logic.
- **Fixture fidelity gaps** the aws client tolerated: object_store requires
  `Size`/`LastModified`/`ETag` in list XML, `Last-Modified` on GET/HEAD, and
  addresses the bucket root without a trailing slash; the fake-S3 fixtures
  in tests/runtime matched `/bucket/` only, and celld.ts had no DELETE
  handler at all. All fixed in the fixtures — real S3/R2 always behaved
  this way.

## Gates

The standard three (`deno task check`, `cargo test --locked`,
`deno task test:private`) — the private suite's fake-S3 fixtures and the
managed-credential-rotation test are the real referees (object_store signs
sigv4 and paginates the same wire protocol; the fixtures answer it or the
suite says why not). Binary size re-measured after; expect several MB from
dropping the aws-sdk tree post-LTO.
