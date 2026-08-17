# Object storage as coordination layer: CAS, leases, economics

**Summary.** "The bucket is the only coordinator" ([[design-principles]] #1) is
technically sound and production-proven (delta-rs, Litestream 0.5.8 leases,
SlateDB, Turbopuffer), with three hard constraints learned from prior art: (1)
portable true-CAS exists only on AWS S3 (incl. Express), GCS, Azure, Tigris, and
R2-with- workarounds — NOT on MinIO-community (archived Apr 2026!), B2, Hetzner,
DO Spaces; (2) leases need monotonic fencing epochs AND conditional data-path
writes, because S3 won't check your token for you; (3) naive per-cell lease
renewal is ruinously expensive at scale — the design must use per-node leases.

## CAS support matrix (as of 2026-07)

Verified against authoritative docs 2026-07-23
(`raw/object-store-cas-2026-07-23/`): the AWS 412/409 behavior, the
MD5-ETag ABA hazard, GCS generation semantics, R2's missing conditional
DELETE, and Tigris's strong global consistency below are all confirmed,
not just doc-claimed.

Full CAS (If-None-Match create + If-Match overwrite + cond. DELETE): **AWS S3,
S3 Express One Zone, GCS (generation preconditions — cleanest, ABA-immune),
Azure Blob.** **Tigris**: CAS writes yes (strong global consistency;
Antithesis-tested 2026), cond. DELETE undocumented. **R2**: CAS PUT yes;
conditional DELETE not documented ⇒ lease release must be
CAS-overwrite-to-tombstone, not DELETE; also hard limit 1 write/s per key (429
above). **Out**: MinIO community (exact-ETag only, wildcard rejected as
intended, repo archived read-only 2026-04-25), Backblaze B2 (501), Hetzner, DO
Spaces. [1]

Gotchas: AWS ETag is MD5 only for simple objects ⇒ ABA hazard (same content =
same ETag) — GCS generations and Azure ETags are immune; always use
server-returned ETags, never computed. S3 If-Match returns 412 on mismatch, 409
on concurrent-delete race (retry); requires GetObject perm + SigV4. Multi-object
operations are never atomic — commit through exactly ONE object per decision.
[1][2]

## Prior art and the fencing lesson

- delta-rs: put-if-absent default on S3 since Jan 2025, killed the DynamoDB
  lock. Iceberg-on-pure-S3 stalled partly because third-party "S3-compatible"
  stores implement conditionals wrong and fail late — conformance-test, don't
  trust docs. [3]
- **Litestream leases (v0.5.8, Feb 2026, verified from s3/leaser.go)**: single
  `lock.json`, TTL 30s, body {generation, expires_at, owner}, acquire via
  If-None-Match:* or If-Match takeover-CAS on stale object, generation
  increments on takeover (fencing counter), renew via If-Match (412 ⇒ you were
  fenced), release via conditional DELETE. **No clock-skew compensation** (raw
  time comparison); no built-in renewal loop yet (PR pending). Failover bounded
  by TTL. Dead code in practice: not wired into the `replicate` daemon as of
  v0.5.15 — prior art only, never a fencing layer. [4]
- **SlateDB's lesson**: manifest CAS and data writes are separate objects, so
  fencing must extend into the data path (writer epoch stamped on WAL SSTs +
  "fencing SST" writes; zombie halts on losing a slot CAS). For Cells: every
  LTX/data write must itself be conditional — the lease alone protects nothing
  S3 doesn't check. [5]
- Turbopuffer: S3 as only persistent state; leader election and job dispatch via
  S3 CAS, no Raft/ZK; ~1 write/s/namespace commit cadence. WarpStream is the
  counterexample: high-frequency sequencing needed a real metadata service.
  Cells' lease/commit cadence is low-frequency ⇒ on the right side of this line.
  [6]

## Lease economics (the per-node imperative)

10,000 cells × 1 conditional PUT/30s = 864M PUT/mo (~333/s): S3 Standard
**$4,320/mo**; R2 ~$3,884; Tigris $4,320; S3 Express
~$1,000 (post Apr-2025 cuts, but single-AZ). Per-CELL leases are out. [7]

Design consequence (inference): **one lease object per NODE**
(heartbeat-renewed, e.g. 30s TTL ⇒ ~$0.43/mo/node on S3 Standard) + **one
ownership record per cell** written ONCE via CAS on acquisition/transfer,
pointing at the owner node's lease. Cell liveness = ownership record + owner's
lease freshness. Handoff = CAS the ownership record (epoch++). Cost scales with
nodes + activations, not cells × time. Fencing epoch from the ownership record
is stamped into the cell's LTX stream so the data path self-fences (SlateDB
pattern; litestream's own lease is unwired dead code — there is no second
layer).

Hosted coordination does not change this: a hibernating DO WebSocket may
carry deployment commands and advisory presence, but does not replace the
per-node bucket lease — a DO outage must not interrupt serving or fencing.
The lazy lease lifecycle that hosted economics once leaned on was deleted
on 2026-08-17 (cleanup 51343846): fleet maintenance ticks broke its
zero-idle-I/O promise, so the engine keeps exactly one lifecycle —
continuous. Free-tier economics need a different lever when the hosted
product resumes.

Latency reality: S3 Standard ~20-30ms p50 small PUT/GET (fine for activation
path, irrelevant steady-state); Express single-digit-ms claims are marketing but
it is materially faster and 4.4x cheaper for write-heavy small objects; R2 lacks
credible small-op numbers. [7]

## Consequences for v2 (inference)

1. Support matrix is a PRODUCT statement: "works on S3, GCS, Azure, Tigris,
   R2" + a conformance test suite shipped as a subcommand (`celld check-bucket`)
   — turning the Iceberg-list pain into a feature. MinIO-community's death
   removes the default local-dev story → bundle a tiny in-process S3-compatible
   test server, or document Tigris/localstack.
2. Egress economics select the BYOB defaults: restore/page traffic from a
   customer's AWS S3 to non-AWS compute bills the customer $0.09/GB egress. The
   zero-egress CAS-capable stores are R2 and Tigris → recommend those for BYOB
   with remote compute; same-region AWS S3 only when compute is co-located.
   (Feeds the DESIGN.md COGS bounds.)
3. Clock skew: bound it (skew budget in TTL) and rely on fencing epochs for
   correctness, never on wall-clock alone. **Lease liveness is judged by
   observed renewal, not claimed expiry**: an etag unmoved for a full TTL
   on the observer's monotonic clock means the owner is dead — a recorded
   design rule from the alarm-wake simulation ([[alarms]] decision 9),
   applying to `acquire_cell` and the waker. Otherwise a fast-clocked
   owner's death defers takeover by its skew.

   **Do not port this literally — it would be catastrophic.** The rule is
   sim-proven against a model where the owner renews a per-CELL record.
   The runtime writes `cells/<cell>/own.json` **once and never renews
   it**, so that etag is unmoved for the entire lifetime of ownership:
   applying "unmoved for a TTL means dead" would make every cell owned
   longer than a TTL instantly stealable. The pending hardening is a
   different mechanism against the per-NODE lease, not a port
   ([[test-vacuity-2026-07-25]]).
4. All coordination writes go through one CAS-KV trait ⇒ the DST fake
   ([[deterministic-sim-testing]]) simulates exactly this interface incl.
   412/409 races, stale reads off, ABA ETags, torn leases.

## Sources

- [1]
  https://docs.aws.amazon.com/AmazonS3/latest/userguide/conditional-writes.html
  ; https://docs.cloud.google.com/storage/docs/request-preconditions ;
  https://learn.microsoft.com/en-us/rest/api/storageservices/specifying-conditional-headers-for-blob-service-operations
  ; https://www.tigrisdata.com/docs/objects/conditionals/ ;
  https://developers.cloudflare.com/r2/api/s3/api/ ;
  https://developers.cloudflare.com/r2/platform/limits/ ;
  https://github.com/minio/minio/issues/20346 ;
  https://www.backblaze.com/apidocs/s3-put-object
- [2] https://docs.aws.amazon.com/AmazonS3/latest/API/API_PutObject.html ;
  https://cloud.google.com/storage/docs/hashes-etags
- [3] https://github.com/delta-io/delta-rs/pull/3091 ;
  https://www.mail-archive.com/dev@iceberg.apache.org/msg08538.html
- [4] https://github.com/benbjohnson/litestream/pull/1073 ;
  https://quanttype.net/posts/2025-02-25-leader-election-with-s3-and-if-match.html
  ; https://www.morling.dev/blog/leader-election-with-s3-conditional-writes/
- [5] https://slatedb.io/rfcs/0001-manifest/
- [6] https://turbopuffer.com/docs/architecture ;
  https://docs.warpstream.com/warpstream/overview/architecture
- [7] https://aws.amazon.com/s3/pricing/ ;
  https://aws.amazon.com/blogs/aws/up-to-85-price-reductions-for-amazon-s3-express-one-zone/
  ; https://developers.cloudflare.com/r2/pricing/ ;
  https://www.tigrisdata.com/pricing/ ;
  https://www.tigrisdata.com/blog/benchmark-small-objects/

(All fetched 2026-07-16 via research agent.)
