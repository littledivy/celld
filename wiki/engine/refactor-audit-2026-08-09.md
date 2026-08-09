# Refactor audit, 2026-08-09

## Scope

This audit covers the 32 commits from `db2c1849` through `89db49b1`. The
original range changed 71 files, added 839 lines, and deleted 1,735 lines. The
net reduction was 896 lines.

The review did not treat a passing suite as proof that every deletion was
safe. It inspected each diff, traced removed behavior to its callers and
contracts, ran the complete local gates, and ran the LTX interoperability tests
against the pinned Litestream v0.5.11 binary.

## Conclusions

The refactors did not change the LTX byte format or the acknowledgement path
that enforces the current RPO=0 contract. The deterministic ownership model,
the private durability and alarm suites, the runtime black-box suite, and the
real Litestream oracle pass after the review.

One compatibility regression was real. Commit `97b56206` stopped writing the
standard `litestream-timestamp` S3 object metadata. celld does not read that
metadata during its TXID-based restore, so the deletion did not weaken celld's
acknowledgement or recovery path. However, an external Litestream timestamp
restore uses the metadata to select the correct LTX file without downloading
every candidate. The corrective change restores metadata on both single and
multipart uploads. It does not restore celld's unused metadata-read fan-out, so
the former extra HEAD requests and trait plumbing remain deleted.

The LTX oracle also had a false-skip bug. The pinned binary prints `0.5.11`, but
the test accepted only versions beginning with `v0.5`. The corrected probe
accepts both forms. The repository design document now names the actual v0.5.11
pin instead of v0.5.15.

The original range contains 17 commits with no message body. Several are
locally safe, but the absent reasoning made API deletions and behavior changes
look equivalent to mechanical cleanup. The ledger below records that missing
context.

## RPO=0 assessment

RPO=0 remains the specified acknowledgement contract: a cell write is not
acknowledged before its durable LTX position reaches object storage. None of
the 32 commits bypasses that gate or changes its state transitions.

The most relevant changes were:

- `e66e1d84` disables synchronous writes only while celld initializes an empty
  database. No user transaction can run during that interval. celld restores
  `synchronous=NORMAL` before the database becomes available, and a crash can
  rebuild the empty schema.
- `12249aee` changes the in-memory representation of decoded restore pages, not
  the LTX bytes or their validation. The real Litestream cross-restore oracle
  passes in both directions.
- `8e49ae59` adds a reverse index for active requests. The core validates the
  index against the authoritative request map after state transitions, and the
  deterministic model suite passes.
- `a3739e8a` replaces a temporary `Disposition` with the same poison predicate:
  poison is true exactly when SQLite reports corruption, the operation is not
  readonly, and no prior storage error exists. The corruption and fault suites
  pass.
- `97b56206` removed an interoperability hint, not durable data or an
  acknowledgement condition. The write-side hint is restored because removing
  it bought almost no runtime benefit.

This is strong evidence for the modeled contract, not an absolute proof across
every object-store implementation and infrastructure failure. The residual
boundary is the same as before this range: the contract depends on a provider
honoring successful object writes and on the production configuration matching
the modeled failure assumptions.

## Commit ledger

| Commit | Classification | Audit result |
| --- | --- | --- |
| `db2c1849` | Intentional policy change | Removes CPU-based shedding because it selected cells by idleness and could not causally reduce CPU demand. RSS shedding remains. This changes the configuration contract; it is not a semantic-only refactor. Pressure and runtime suites pass. |
| `c966ba0f` | Runtime-preserving simplification | Removes an unused redispatch recommendation. Every retry already invalidated the route, so the removed branch could not alter a retry. Routing model tests pass. |
| `9b0ccc69` | Documentation | Records the cold-cell fsync finding and its measured impact. No runtime code changes. |
| `e66e1d84` | Intentional performance change | Avoids an fsync while constructing a fresh, empty database. `synchronous=NORMAL` is restored before user work. Private durability tests pass. |
| `3ab56efd` | Runtime-preserving simplification | Replaces an alarm result wrapper with its only consumed value, an optional retry deadline. The production and mirrored DST implementations changed together; alarm tests pass. |
| `a605aee1` | Intentional streaming change | Sends asset bodies through the existing response stream instead of buffering up to 25 MiB and wrapping one chunk in a channel. This improves memory use and makes consumer backpressure direct. Asset runtime tests pass. |
| `2153196e` | Documentation | Clarifies decentralized placement. No runtime code changes. |
| `3741a0a2` | Internal API deletion | Removes `auto_recover_enabled`, which had no read and changed no recovery decision. Runtime behavior is unchanged, but downstream source code using the unpublished crate field would break. |
| `8e49ae59` | Performance refactor | Adds a reverse request-to-cell index for `is_active`. State validation recomputes the relation from the authoritative map. Logic and DST model tests pass. |
| `03f1251a` | Security fix | Replaces ordinary secret equality with a constant-time byte comparison. Accept/reject semantics remain the same. |
| `8ed5b7f0` | Mixed cleanup and fix | Removes unused `init`, `config`, and multipart concurrency plumbing. The concurrency setting was never applied. It also makes `skip_verify` disable certificate validation instead of enabling plaintext HTTP. This is a source API break and a TLS correctness improvement. |
| `0c867598` | Intentional robustness change | Adds a 30-second HTTP header-read timeout so slowloris connections cannot occupy sockets indefinitely. Runtime timeout tests pass. |
| `12249aee` | Runtime-preserving data-flow refactor | Validates and decodes restore pages once, then applies the retained pages. Goldens, properties, fuzz cases, fault tests, and the real binary oracle pass. |
| `2b28b92c` | Internal API and state deletion | Removes unused WAL reader fields and makes WAL constants private. Parsing behavior is unchanged. Code importing the unpublished public names would stop compiling. |
| `62057157` | Documentation | Records robustness findings for connection storms and hot cells. No runtime code changes. |
| `548002b5` | Capability and API deletion | Removes byte-range parameters because every celld restore requested the whole LTX file. Current runtime behavior is unchanged. The unpublished client trait loses a range-read capability that a future or external caller could have used. |
| `2f0df641` | Release-pipeline refactor | Makes the final image inherit the tested binary, so the workflow does not rebuild it after the test stage. The release script checks that linkage. The Docker daemon was unavailable locally, so CI remains the end-to-end image-build gate. |
| `a11e1814` | Runtime-preserving ownership refactor | Replaces an over-broad `S3Ownership` construction with narrow read helpers and removes an unused environment constructor. Lease decoding and CAS behavior remain unchanged; ownership and runtime S3 suites pass. |
| `ba62274` | Documentation | Records the isolate-reaping investigation. No runtime code changes. |
| `a3739e8a` | Runtime-preserving simplification | Returns the poison predicate directly. A truth-table comparison of the old and new expressions is identical, and SQLite corruption/fault tests pass. |
| `e798f586` | Dependency cleanup | Removes direct dependencies with no source references. Locked builds and clippy pass. |
| `f08c5420` | Configuration contract deletion | Removes low-water settings and lab aliases that production parsed but never consulted. Runtime decisions are unchanged, but deployments relying on those accepted names now get an explicit unknown/absent setting instead of a silently ignored one. |
| `414d8a98` | Runtime-preserving simplification | Removes `Result` plumbing from salt scans over already bounded slices and deletes a checkpoint boolean with no reader. LTX fault and recovery tests pass. |
| `985960b8` | Test-data cleanup | Deletes two binary database fixtures with no test or source references. The consumed WAL and golden LTX fixtures remain. |
| `a62fbb77` | Documentation | Records the cell-isolate pool root cause. No runtime code changes. |
| `c652f874` | Parser simplification | Replaces handwritten RFC3339 calendar arithmetic with `chrono`. It preserves valid standard timestamps and rejects invalid civil dates more accurately. The restored metadata formatter has explicit Go-compatible examples. |
| `fadba7cd` | Dead capability and API deletion | Removes a 263-line retention module with no constructor, import, or call from celld. Runtime behavior is unchanged. The unpublished crate no longer exposes a dormant retention implementation. |
| `5e71db1e` | Runtime compatibility refactor | Removes custom JSON operations for zlib and relies on the Workerd Node compatibility implementation. The private Node zlib conformance case and full runtime suite pass. |
| `df69395e` | Duplicate-test deletion | Removes a standalone recovery case already represented in the table-driven corruption suite. Coverage of the condition remains. |
| `886a32a3` | Runtime-preserving wire refactor | Reuses `NodeLeaseWire` instead of a duplicate fleet-only decode struct with the same fields and Serde defaults. Fleet lease tests pass. |
| `97b56206` | Compatibility regression; corrected | The unused metadata-read path was valid dead code, but removing metadata emission broke external Litestream timestamp restores. The corrective change restores emission without restoring the read fan-out. |
| `89db49b1` | Build fix | Makes the Docker test stage use the selected Cargo profile instead of hard-coding release. Cargo lab-profile checks pass. A local Docker build was not possible because no daemon was available. |

## Compatibility boundary

The on-disk LTX format remains compatible with Litestream v0.5.11. The real
binary reads celld output, celld reads its output, and the byte-identity cases
pass. S3 objects again carry `litestream-timestamp`, so external Litestream
timestamp restores retain their fast and accurate selection path.

The Rust source API is not backward compatible across this range. The
`celld-ltx` package has `publish = false`, and celld was its only production
consumer, but public items were still removed. The deletions include recovery
configuration, client initialization/configuration access, range reads, the
metadata-read selector, WAL helper names, and the retention module. If the
project wants the vendored crate to act as a stable embedding API, those
deletions need a separate compatibility policy. They do not affect the current
celld binary.

## Verification

The review ran these gates successfully:

- `cargo fmt --all` in `celld/` and `tests/dst/`.
- `cargo clippy --all-targets --locked -- -D warnings` in both Rust workspaces.
- `cargo test --locked` in `celld/`.
- `cargo test --locked` in `tests/dst/`.
- `deno task check` and `deno task test:private` at the repository root.
- `differential_xtool` and `integration_file` with the pinned Litestream v0.5.11
  binary explicitly selected.

The engine workspace passed 17 celld unit tests, 82 celld-ltx unit tests, and
all 51 LTX integration, fault, fuzz, helper, and property test functions. The
two MinIO functions self-skip when MinIO is unavailable. The explicit
real-binary run passed five differential cases and three file integration
cases. The deterministic simulator passed all 220 tests. The full private gate
passed 240 conformance tests with one intentional ignore, all 66 runtime
black-box tests, the CMCP/standalone mode matrix, the asset deployment path,
both telemetry export legs, and the native deployment path.

The only unavailable local gate is an actual Docker image build. CI has the
daemon and remains authoritative for the two Dockerfile/workflow commits.
