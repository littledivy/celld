# GCS support: gs:// buckets over the generation-CAS dialect

**Status: SHIPPED, validated live (2026-08-10).** Follow-up to [[s3-client-dedup]],
which left the engine on one `object_store` client bound to the S3
dialect. A `gs://NAME[/PREFIX]` bucket spec now selects
`object_store::gcp` alongside the existing S3 path; `Bucket`
(`celld/crates/celld/bucket.rs`) stays the single adapter and callers
are unchanged.

## The dialect problem

The distinction is the request dialect, not the endpoint. GCS accepts
S3-style requests (HMAC interop keys, `If-Match` headers) on
`storage.googleapis.com`, but does not apply `If-Match` to a PUT — so
celld's CAS, which speaks `If-None-Match: *` / `If-Match` on PUT,
cannot fence there no matter where the S3 client points. The same
Cloud Storage XML API honors `x-goog-if-generation-match` with OAuth
credentials (Google documents the generation precondition for the XML
API). So GCS support cannot be "point the S3 client at another
endpoint"; it must be a second dialect: generation preconditions plus
OAuth/ADC.

`object_store` 0.11 already implements it: its GCS client speaks the
XML API, `PutMode::Create` sends `x-goog-if-generation-match: 0`,
`PutMode::Update` requires `UpdateVersion.version` (the generation;
etags are ignored on writes), and GET/HEAD/PUT results carry the
generation via `x-goog-generation`. A create over an existing object
comes back `AlreadyExists`, a stale update `Precondition` — the exact
two variants `put_cas` already maps to the clean rejection `Ok(None)`.

## Shape of the change

- The CAS token is now backend-defined and opaque: the etag on S3, the
  generation on GCS. Every call site already treated it as an opaque
  `String` obtained from `get`/`head` and handed back to `put_cas`, so
  no caller changed. List results never feed CAS (they carry no
  generation).
- Every invariant from [[s3-client-dedup]] carries over unchanged, in
  particular the retry-free second transport for `put_cas`: a retried
  conditional write can land on its own first attempt's generation
  change and misreport "may have committed" as a clean rejection, the
  same on GCS as on S3.
- The replica lane (`ltx_repl`) was already generic behind
  `Arc<dyn ObjectStore>`; only its store construction matches on the
  typed `StorageBackend` (`bucket::gcs_replica_store` for gs://). The
  litestream-ported S3 config path is untouched.
- A response without its dialect's CAS token (no `ETag`, no
  `x-goog-generation`) is an error, never an empty token — the adapter
  encodes the invariant the dependency leaves optional.
- Credentials: Google Application Default Credentials or the `GOOGLE_*`
  service-account env, resolved by `object_store`'s chain (explicit key
  → ADC file, including `authorized_user` → metadata server). S3 static
  credentials or an S3 endpoint combined with `gs://` is a startup
  error, not a reinterpretation. Precisely: HMAC keys per se could
  authenticate generation-preconditioned XML requests (Google documents
  HMAC as an XML API auth method), but no celld client sends that
  combination — the S3 client fences with If-Match, which GCS ignores
  on PUT, and the GCS client authenticates with OAuth only.
- The managed control plane (CMCP) stays S3-only; `--control-plane`
  with `gs://` refuses at startup. A gs:// fleet is self-managed.

## Validation

The lab bucket is `gs://celld-lab-dev` (project `celld-lab`,
us-central1, uniform bucket-level access; service account
`celld-dev@celld-lab.iam.gserviceaccount.com` holds `objectAdmin` on
it). All validated live on 2026-08-10:

- The env-gated contract test passed the four-step CAS matrix —
  create / reject-create / update / reject-stale:

      CELLD_CAS_LIVE=1 CELLD_CAS_BUCKET=gs://celld-lab-dev \
        cargo test -p celld put_cas_contract -- --nocapture

- End-to-end smoke on `gs://celld-lab-dev/smoke` (prefix handling
  included): `celld deploy` of a SQLite counter DO (the deploy pointer
  is itself a CAS create), a node serving increments 1→3, then a kill,
  a wiped `CELLD_WATCH`, and a cold restart that restored the counter
  from the GCS replica alone (`restored remote replica … from=1 to=2`)
  and kept counting — takeover CAS, epoch seal, LTX restore, and the
  RPO=0 write gate, all against real GCS.
- The full private conformance corpus stayed green, pinning the S3
  path unchanged.
- A full node on GCE (2026-08-10): a cargo-zigbuild cross-build
  (x86_64, glibc 2.31 floor, `lab` profile) ran on an `e2-standard-2`
  Debian 12 VM in `us-central1-a` with the `celld-dev` service account
  attached, so the node authenticated through the **metadata server** —
  the third credential mode exercised after user ADC and an SA key.
  Deploy came from a laptop ADC client to `gs://celld-lab-dev/gcpvm`;
  the node served increments 1→3, and a `systemctl stop`, a wiped
  `CELLD_WATCH`, and a cold restart restored the counter from the
  replica (`from=1 to=2 cap=3`) and kept counting. One observation: the
  restarted node answered `owner unreachable` for ~40 s while the prior
  session's ownership record (same `127.0.0.1:8080` advertise) aged
  out, then took over at epoch 2 — expected single-node restart
  behavior, worth remembering when a demo restarts a lone node.

Deterministic coverage lives in the private corpus
(`tests/p0/runtime/bucket_backend.rs`, included through the
`CELLD_CONFORMANCE_BUCKET_TESTS` slot): spec parsing and backend
selection, the gs://-with-S3-options rejections, and the token dialect
(etag vs generation extraction, missing-token refusal, `UpdateVersion`
construction). The live test stays for what only a real provider can
answer — object_store's HTTP error mapping.

Open follow-ups: a deterministic GCS end-to-end fixture (needs an
emulator that honors generation preconditions); GCS per-object update
rate limits (~1/s sustained) shaping lease cadence under load is
unmeasured.
