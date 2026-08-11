# One S3 client: aws-sdk-s3 dropped for object_store

**Status: SHIPPED in `46e3ae9` (2026-08-04).** Follow-up to [[binary-size]]
"next lever". The engine linked two complete S3 clients: `aws-sdk-s3`
(+ aws-config, aws-runtime, smithy) and `object_store` (via `celld-ltx`,
proven against R2 in the live fleets). Converged on `object_store`; the
adapter is `celld/crates/celld/bucket.rs` (`Bucket`: get / head / put /
put_cas / delete / list / validate, CAS via `S3ConditionalPut::ETagMatch`).

Surface ported: put/get/list-v2/head/delete object and head_bucket; no
multipart, presign, or copy. Error classification kept its load-bearing
boundary: **412 = rejected (safe)**, everything non-2xx-non-412 = the
ambiguous "may have committed" the self-fence reconciles. head_bucket has no
object_store equivalent; credential validation is a limit-1 list classified
by status.

## Invariants that must survive any future client change

- **Conditional puts must NOT be retried.** object_store's retry layer
  re-sends a CAS put after an ambiguous 5xx; if the first attempt committed,
  the retry hits the attempt's own etag change, gets a clean 412, and reports
  Rejected — converting "may have committed" into a false clean rejection.
  aws-sdk did not retry the PUT, which the `celld reconciles an S3 CAS whose
  error arrives after commit` conformance test pins. `Bucket` therefore holds
  a second, retry-free transport used only by `put_cas`; ambiguous failures
  surface as `Err` for the reconcile logic.
- **Node retirement is a fenced CAS tombstone (`expires_ms: 0`) followed by a
  plain delete.** object_store has no conditional DELETE (real S3 ignores
  If-Match on DELETE anyway); the corpus fixture permits an unconditional
  delete only of an already-dead record, keeping "unguarded deletion of a
  live lease" a protocol violation.
- **Credential chain deliberately narrowed**: env / explicit static / IMDS /
  web identity — **no `~/.aws` profiles, no SSO** (SSO was already cut in
  [[binary-size]]). Documented in `limitations.md`. `aws_config::AppName`
  tagging had no equivalent and was dropped.

## Other findings from the port

- Asset-blob `sha256` user metadata survives via `Attribute::Metadata` on put
  and `GetOptions { head: true }` on verify — the first port dropped it and
  the native-deploy suite caught it.
- Fixture fidelity gaps the aws client tolerated: object_store requires
  `Size`/`LastModified`/`ETag` in list XML, `Last-Modified` on GET/HEAD, and
  bucket-root addressing without a trailing slash; celld.ts had no DELETE
  handler at all. All fixed in the fixtures — real S3/R2 always behaved this
  way.
- Timeouts moved to `ClientOptions`: connect 3 s, per-request 15 s, and retry
  budget 30 s. The monotonic node self-fence preserves safety when these
  budgets exceed the lease, but liveness does not survive that mismatch. On
  2026-08-11, one R2 500 consumed 4.071 seconds of a 10-second lease renewal.
  The ambiguous-write read-back did not complete in the remaining 2.581
  seconds, so the process correctly fenced and triggered a long cold-recovery
  tail. The isolated lease client needs an I/O and reconciliation budget that
  fits inside its remaining proven authority; see
  [[fleet-cold-activation-r2-storm]].

Why not a third-party "minimal client": celld already compiles object_store
for ltx replication; any new client adds a dependency instead of deleting
one, and would need the same porting work plus its own trust story.
