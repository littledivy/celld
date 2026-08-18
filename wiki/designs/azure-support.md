# Azure support: az:// containers on the etag-CAS dialect

**Status: IMPLEMENTED, validated: NOT YET — live checklist below.**
Third backend after [[s3-client-dedup]] and [[gcs-support]]. An
`az://NAME[/PREFIX]` bucket spec now selects `object_store::azure`
alongside the S3 and GCS paths; `Bucket`
(`celld/crates/celld/bucket.rs`) stays the single adapter and callers
are unchanged. Closes the implementation half of denoland/celld#139.

## The dialect question, and why there is no third dialect

[[gcs-support]] framed the question: what matters is the request
dialect, not the endpoint. GCS needed a second dialect because Cloud
Storage does not apply `If-Match` to a PUT, so an etag token can never
fence there.

Azure needs no third dialect. `object_store` 0.11.2's Azure client sends
`If-None-Match: *` for `PutMode::Create` and `If-Match: <etag>` for
`PutMode::Update`, natively and with no `with_conditional_put`-style
opt-in (`azure/client.rs:543-550`), and Azure Blob honors both headers
on Put Blob. So the CAS token is the etag, exactly as on S3, and the
`StorageBackend::Azure` variant shares `token` and `update` with
`StorageBackend::S3`. That is why Azure is a much smaller change than
GCS was: a client, a credential policy, and a scheme.

The error mapping is free for the same reason it was on GCS. 412 →
`Error::Precondition` and 409 → `Error::AlreadyExists` happen in
`object_store`'s shared retry layer (`client/retry.rs:89-96`), not per
backend — the exact arm `put_cas` folds into the clean rejection
`Ok(None)`. No translation adapter exists.

The issue proposed building a "provider-neutral object store
interface". That seam already exists and has since [[gcs-support]]; the
proposal was written against the stale v0.1.0 public export. The linked
fork (crloz/celld, `azure-blob-storage-backend`) adds a 279-line
`object_store_backend.rs` on top of v0.1.0, which duplicates the landed
seam. This change adds a variant to the seam instead.

## Shape of the change

- `StorageBackend` grows an `Azure` variant. `split_spec` parses
  `az://`, `scheme()` answers `az`, and `token`/`update` fall in with
  the S3 arm.
- `Bucket::open_with_gcs_builder` becomes `open_with_sources`, taking a
  GCS builder and an explicit Azure environment. The old name stopped
  describing the seam when a second cloud backend arrived.
- `bucket::azure_replica_store` matches `bucket::gcs_replica_store`:
  the replica lane's only backend-aware site is store construction
  (`ltx_repl::start`), and everything downstream is already generic
  behind `Arc<dyn ObjectStore>`.
- The retry-free second transport for `put_cas` carries over unchanged.
  A retried conditional write can land on its own first attempt's etag
  change and misreport "may have committed" as a clean rejection, the
  same on Azure as on S3.
- Multipart is a non-issue for the fleet bucket: no call site streams a
  body, so `bucket.rs` has no multipart path at all. Only the LTX
  replica lane uses `put_multipart` above 5 MiB, and `object_store`'s
  Azure backend implements that with block blobs.
- The managed control plane (CMCP) stays S3-only, as it did for `gs://`;
  `--control-plane` with `az://` refuses at startup. An `az://` fleet is
  self-managed.

## Decisions

**The spec names the container; the account comes from the
environment.** `az://NAME[/PREFIX]` where NAME is the container and
`AZURE_STORAGE_ACCOUNT_NAME` carries the storage account. The
alternative, `az://account/container`, collides with the grammar: the
second path segment is the key prefix on `s3://` and `gs://`, so
overloading it would make one scheme parse differently from the other
two, and a fleet that had used a prefix could not tell the two readings
apart. Putting the account in the environment also matches how the
other two backends work — the spec names the container, the environment
carries the identity.

**The accepted Azure configuration is an allowlist, and the default is
refusal for a recognized setting.** celld supports exactly one storage
account key, managed identity, or workload identity on the public Azure
cloud. `bucket::accepts_azure_config_key` names the nine
`AzureConfigKey`s those families and Azurite need;
`bucket::azure_builder_for` passes only those to the
builder and refuses any other `AZURE_*` variable that `object_store`
would parse, naming it. An `AZURE_*` name that `AzureConfigKey` does not
parse remains ignored, exactly as it is in
`MicrosoftAzureBuilder::from_env`; it cannot affect the client. This
mirrors the deliberate narrowness the S3 path already applies
(`celld/docs/limitations.md`: no `~/.aws` profiles, no SSO). The refusal
is loud on purpose — a credential celld quietly ignores surfaces much
later as a permission error that points at the container instead of at
the configuration. One seam applies the policy, so the fleet client and
the replica store refuse identically.

The builder's credential precedence is not the policy. celld rejects an
account key mixed with any identity selector, and it rejects a workload
identity mixed with a managed-identity selector. It also rejects two
environment aliases that parse to the same `AzureConfigKey`, instead of
letting their iteration order choose the value. Any workload-specific
setting selects that family and requires `AZURE_CLIENT_ID`,
`AZURE_TENANT_ID`, and `AZURE_FEDERATED_TOKEN_FILE` together.

The same argument applies *inside* the managed-identity family, which the
first version of this missed. `AZURE_CLIENT_ID`, `AZURE_OBJECT_ID`, and
`AZURE_MSI_RESOURCE_ID` are three selectors, not three aliases, so the
duplicate-alias check does not see a pair of them. `object_store` resolves
a pair by precedence — `client_id`, then `object_id`, then `msi_res_id`
(`azure/credential.rs:720-732`) — so the node would authenticate as an
identity the operator did not choose, and the mistake would surface as a
permission error against the container. celld refuses more than one
selector unless a workload identity is in play, where `AZURE_CLIENT_ID`
is the family's own required setting.

celld also builds from `MicrosoftAzureBuilder::new()` rather than
`from_env()`, so it never reads `IDENTITY_ENDPOINT`
(`azure/builder.rs:45,523`). That variable is how Azure App Service and
Container Apps advertise their managed-identity endpoint, so those two
platforms reach no managed identity here; the IMDS default that an Azure
VM and an AKS node serve is what the live checklist tests.
`celld/docs/limitations.md` says so.

The AKS workload-identity webhook also injects
`AZURE_AUTHORITY_HOST`. celld accepts both canonical spellings of the
public authority, normalizes them to
`https://login.microsoftonline.com`, and refuses a sovereign or custom
authority. This keeps the public-Azure-only policy while accepting the
standard four-variable webhook environment.

The first version of this was a denylist, and review found three
escapes, which is the argument for the shape rather than for the
entries. `AZURE_USE_FABRIC_ENDPOINT=true` retargets the client at
OneLake (`azure/builder.rs:917-923`) while celld reports an Azure Blob
fleet. The four `AZURE_FABRIC_*` variables form a fourth credential
that `build()` resolves ahead of the account key
(`azure/builder.rs:930-950`). `AZURE_SKIP_SIGNATURE=true` makes every
request anonymous. `AzureConfigKey` is `#[non_exhaustive]`, so the
allowlist's wildcard arm also refuses whatever a later `object_store`
adds, and the policy cannot drift on a dependency bump.

**A Microsoft Entra identity needs blob data-plane access.** The managed
identity or workload identity needs read, write, list, and delete access
to the selected container. Azure's built-in `Storage Blob Data
Contributor` role supplies those operations. The account-key family uses
Shared Key authorization instead of Azure RBAC.

**Foreign-dialect flags refuse, they do not get reinterpreted.**
`--endpoint` and S3 static credentials with `az://` are startup errors,
as they are with `gs://`. `AZURE_STORAGE_ENDPOINT` falls to the
allowlist for the same reason: the endpoint follows from the account
name, and an override is either a mistake or an unqualified store.

**Azurite is the one allowed endpoint override, through
`AZURE_STORAGE_USE_EMULATOR`, and celld parses that switch itself.**
celld hands `object_store` a parsed bool rather than the raw string,
because `object_store`'s boolean parse accepts `y`/`n` as well as
`true`/`false` (`config.rs:78`) and a second parse here could disagree
with it. A disagreement over this one key is a two-writer bug, not a
config nit: celld would demand an account name, refuse
`AZURE_STORAGE_ENDPOINT`, and report a validated production
configuration, while `build()` took the emulator branch and pointed at
`127.0.0.1:10000` with the well-known Azurite key. Two nodes each with a
local Azurite would each own every cell. With one parser there is one
reading, and a value celld does not recognize refuses. Azurite's
conditional-write behavior is not qualified and the docs say so.

**The LTX timestamp metadata key is renamed on Azure only.** Azure blob
metadata names must be C# identifiers, so they cannot hold a hyphen, and
`METADATA_KEY_TIMESTAMP = "litestream-timestamp"`
(`celld/crates/ltx/src/client/object_store.rs`) is refused there. An
`az://` replica writes `litestream_timestamp` instead, selected by a new
`TimestampMetadataKey` on `ObjectStoreConfig` that `ltx_repl` sets from
the fleet bucket's backend. **This ends Litestream-tool interop on
Azure**: the key exists so external Litestream can do a timestamp
restore without downloading every candidate file, and it will not find a
renamed key. celld itself never reads the key back, so celld's own
restore is unaffected. The Litestream differential-oracle tests do not
see this at all: none of them constructs an `ObjectStoreClient` or names
the timestamp key. The key travels in `ObjectStoreConfig`, whose
`Default` and `from_url` both select the hyphenated key, so every
existing caller writes exactly the bytes it wrote before.

**The old epoch-seal create is gone on current main.** The node-log and
bundle-tier architecture recovers a prior owner's open session log into
the per-cell prefixes before a cold restore. A permanent epoch cut would
now exclude acknowledged rows that recovery or bundle draining uploads
later, so the seal path was deleted. The current provider safety boundary
is the shared `Bucket::put_cas` adapter. Ownership creates, fresh node-log
records, and other first-writer-wins callers all receive `Ok(None)` for
both `Error::AlreadyExists` and Azure's HTTP-412
`Error::Precondition`; every other error remains ambiguous and stays
`Err`. Deterministic private coverage pins that classification directly.

## Validation

**Azure Blob Storage is qualified: 2026-08-18.** Every item of the live
checklist below passes against a real Azure account, on the shipped
revision, under all three credential families — and so does the
block-blob multipart path the checklist did not previously reach.
`celld/docs/fencing.md` lists Azure among the qualified stores.

What is verified without an Azure account:

- The engine compiles with the `azure` feature of `object_store`, and
  `cargo test --locked` is green.
- Deterministic coverage in the private corpus
  (`tests/p0/runtime/bucket_backend.rs`, through the
  `CELLD_CONFORMANCE_BUCKET_TESTS` slot): `az://` spec parsing and
  backend selection, the scheme and prefix binding, the
  `az://`-with-S3-endpoint and `az://`-with-S3-credential rejections,
  thirteen refused recognized `AZURE_*` variables (the other credential
  sources, the fabric endpoint, the fabric session token, the skipped
  signature, and the endpoint and transport overrides), the ignored
  unrecognized-name boundary, the standard four-variable AKS environment,
  the public-authority validation, mixed credential families, duplicate
  aliases, each managed-identity selector alone and every pair of them
  refused, incomplete workload identities, the missing-account refusal,
  the emulator switch and every value only one parser would accept, etag
  token extraction and missing-token refusal, both clean CAS conflict
  errors, and the replica store's identical narrowing. The Azure
  environment is supplied explicitly through `bucket::AzureEnv`, the way
  `google_env_independent_builder` supplies the GCS builder, so ambient
  Azure configuration cannot make the tests flaky.
- A `celld-ltx` unit test pins the underscored metadata key and asserts
  the hyphenated key is then absent.
- The private Rust conformance corpus is green, including the existing
  S3 and GCS coverage.

**The live run, 2026-08-17.** A disposable `StorageV2` / `Standard_LRS`
account in `japaneast` holding one private container, on a free-trial
subscription; every resource was deleted afterwards. Two revisions of
this branch were exercised, and **neither is what landed**: the squash
commit `e121e571` carries a later fix — one managed-identity selector,
never two — that no live run has covered.

- **Items 1 and 2, at `4d518421`.** The four-step matrix passed under an
  account key, and again against a container with blob versioning
  enabled. The versioned run left two retained versions of the probe
  key, not three: the re-create that step 2 requires to be refused wrote
  nothing. That is the contract confirmed by the store's own bookkeeping
  rather than by the test's reporting. Both ran through the
  `put_cas_contract` entry point, which still lived in the public tree at
  that revision; a re-run today goes through the private harness the
  checklist now names.
- **Item 3, at `4d518421` and again at `6deef449`.** `celld deploy`, a
  counter DO served to n=4, `kill -9`, a wiped `CELLD_WATCH`, and a cold
  restart that reported `restore_plan … objects=4 bytes=2336` and
  `restored remote replica … from=1 to=2` at `epoch=2 fresh=false`, then
  kept counting from 5. Blob metadata on an LTX object carries
  `litestream_timestamp` and no hyphenated key, so the Azure-only rename
  is right on the wire.
- **Item 4, at `6deef449`.** The same smoke from a node on an Azure VM
  with a system-assigned identity, the box carrying no account key and
  no az CLI. Before the role assignment the identity obtained an IMDS
  token but the data plane answered `403
  AuthorizationPermissionMismatch`; 45 s after granting `Storage Blob
  Data Contributor` at container scope, 200. Token acquisition and
  authorization fail separately and are told apart by the error.
- **Item 5, at `6deef449`.** `celld diagnose` in an AKS pod under
  workload identity reports `ok bucket conditional write (create,
  reject-create, update, reject-stale)`. An identical Job differing only
  in a missing `azure.workload.identity/use` label is refused with 403:
  it reaches the node identity over IMDS, which holds no storage role.

One operational note: RBAC on a data-plane scope took 45 s to
propagate. A 403 in the first minutes after a role assignment is not a
failure yet.

**The second run, 2026-08-18, closed both gaps the first left.** Same
shape of environment, a fresh disposable resource group, and this time
the target was `origin/main` at `1e6bbe00` — the shipped revision,
including the one-managed-identity-selector fix that landed after the
first run.

- Items 1 through 5 all passed again, at that revision: the CAS matrix
  under an account key and with versioning enabled, the smoke from a
  laptop and again from a node on an Azure VM under a system-assigned
  identity, and `celld diagnose` in an AKS pod under workload identity.
  Both negative controls reproduced — 403 before the container-scoped
  role assignment and 200 forty-six seconds after it, and a pod refused
  when only the `azure.workload.identity/use` label is missing.
- **Multipart is covered, and stays covered.**
  `multipart_round_trip_against_real_bucket` now sits beside the CAS
  matrix in the corpus under the same gate and the same
  `CELLD_CAS_BUCKET`, so qualifying any provider exercises its multipart
  path in the same run. It wrote a 6,374,666-byte LTX file and read it
  back byte-for-byte, under an account key and again under a managed
  identity. Azure's committed block list for the object shows two
  blocks, 5,242,880 and 1,131,786 bytes — the provider's own record that
  `Put Block` ran twice and `Put Block List` committed the result, and
  that both arms of the chunking loop ran. Review moved the test onto the
  replica-lane store `ltx_repl` uses rather than the fleet bucket's, since
  that is the construction whose uploads it is about; it was re-run
  against a live account afterwards, so the recorded result is the
  committed code's.

**Still not covered:**

- Managed identity on App Service and Container Apps, per
  `celld/docs/limitations.md`.
- Per-blob write rate limits shaping lease cadence under sustained load,
  unmeasured here as on GCS.
- Multi-node contention: both runs were single-node.

**Live checklist — run in full on 2026-08-17 and again on 2026-08-18, as
recorded above. Re-run it against a candidate revision before claiming
that revision is qualified; `multipart_round_trip_against_real_bucket`
runs alongside item 1 and needs no separate step:**

1. The four-step CAS matrix — create / reject-create / update /
   reject-stale:

       CELLD_CAS_LIVE=1 CELLD_CAS_BUCKET=az://<container> \
         AZURE_STORAGE_ACCOUNT_NAME=<account> \
         AZURE_STORAGE_ACCOUNT_KEY=<key> \
         deno run -A tests/run.ts test

   Step 1 proves a conditional create applies on an absent key and
   answers a usable etag. Step 2 proves a create over an existing blob
   comes back as a clean rejection (`Ok(None)`) and not an error. This is
   the shared first-writer-wins boundary for ownership and node-log
   records. Step 3 proves an `If-Match` update with the
   current etag applies. Step 4 is the fencing case: an `If-Match`
   update with a stale etag must be `Ok(None)`, never `Ok(Some)` and
   never `Err`.
2. The same run against a container in an account with blob versioning
   enabled, since `x-ms-version-id` then appears on put results and
   must not displace the etag token.
3. An end-to-end smoke on an `az://<container>/smoke` prefix: `celld
   deploy` (the deploy pointer is itself a CAS create), a SQLite counter
   DO serving increments, then a kill, a wiped `CELLD_WATCH`, and a cold
   restart that restores the counter from the Azure replica alone. This
   is the only step that exercises the LTX lane and the renamed metadata
   key against real Azure. It does **not** reach the block-blob
   multipart path, as running it showed: a counter DO's transactions are
   kilobytes, and `client/object_store.rs` single-puts below 5 MiB.
4. One node on an Azure VM with a managed identity attached, and no
   `AZURE_STORAGE_ACCOUNT_KEY` in the environment — the credential mode
   the deterministic tests cannot reach, and the one a real deployment
   uses.
5. One AKS pod with the standard workload-identity webhook environment,
   after assigning `Storage Blob Data Contributor` on the test container.
   This proves token exchange and the data-plane RBAC boundary against
   Azure; deterministic construction tests cannot make that request.

Issue #137 is what happens when a store's conditional-write behavior is
assumed rather than tested; this record exists so that does not happen
twice.

Open follow-ups: a deterministic Azurite end-to-end fixture, if Azurite
turns out to honor the conditional headers; Azure Blob per-blob write
rate limits shaping lease cadence under load is unmeasured, as it is on
GCS.
