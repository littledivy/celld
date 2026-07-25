# Litestream 0.5.x: LTX, leases, VFS (state as of July 2026)

**Summary.** Litestream's 0.5.x line changes the build-vs-buy math for Cells
v2. Shipped and relevant: LTX format with compaction (fast PITR + forking),
wildcard/directory multi-DB replication from one process, read VFS. celld
pins **v0.5.15** (git 4e3f0c0), bundled and launched under celld's own
supervisor (`cells/crates/celld/src/replication.rs`,
`litestream-release.env`). Caveats that matter: the native S3 lease is dead
code — **not wired into the `replicate` daemon** as of v0.5.15
(`NewLeaser()` is called only from its own test file, no config key exists;
measured, `p0/P0C-FENCING.md`), so no design may treat it as a second
fencing layer; VFS WRITE mode is experimental with open correctness bugs;
the restore path has a cluster of open data-loss/TOCTOU issues under active
hardening; on macOS the live-sync loop does not track WAL frames during a
db's life, so celld hibernation fails closed there (below); and the whole
thing is a Go sidecar — no mature embeddable Rust equivalent exists
([[object-storage-cas]] surveys alternatives).

## Facts — shipped (release archaeology)

- v0.5.3 (2025-12): directory replication + PITR pragmas. v0.5.4: dynamic
  directory watcher (`watch: true`). v0.5.6 (2026-01): VFS write support behind
  LITESTREAM_WRITE_ENABLED; `litestream status`. v0.5.7: VFS
  compaction/hydration, IPC. **v0.5.8 (2026-02): distributed S3 leasing** +
  restore-from-0.3.x + runtime register/unregister. v0.5.9: follow mode
  (continuous restore), If-Match leasing. v0.5.10: post-restore integrity
  validation, VFS on PyPI/npm/RubyGems, idle CPU 0.7%→0.1%. v0.5.11: nightly
  soak CI. v0.5.14 (2026-07-06): S3 storage classes, compaction resumption.
  v0.5.15 (git 4e3f0c0): the directory-watch + IPC-socket dynamic-membership
  combination [[replication-density]] depends on; our pin. [1]
- Lease design (verified from s3/leaser.go): single `lock.json`, TTL 30s,
  {generation, expires_at, owner}; acquire If-None-Match:* or If-Match takeover;
  generation = fencing counter; renew If-Match (412 ⇒ fenced); NO clock-skew
  compensation; renewal loop still a pending PR. Details in
  [[object-storage-cas]]. But (summary above): none of this is reachable from
  the `replicate` daemon as of v0.5.15 — dead code. [2]
- LTX format: Apache-2.0 spec+Go lib (superfly/ltx). 100-byte header (page size,
  DB size, TXID range, timestamp, pre-apply CRC-64-ISO), page blocks, 24-byte
  trailer; TXID ranges → LSM-style compaction levels; snapshot = TXID 1. README
  underspecifies flags (COMPRESS_LZ4=0x01, NO_CHECKSUM=0x02) — read ltx.go. [3]
- Rust story: litetx crate stale (2023); litepages fork (2026-03) used by
  walrust (14 stars, in-process Rust SQLite→S3, mid- refactor). **No
  litestream-layout-compatible Rust impl exists.** Verneuil: proven embeddable
  Rust VFS→S3 but rollback-journal-only, dormant 21 months. Graft: promising
  Rust transactional page store on object storage, SSI, SQLite VFS — alpha, ~one
  person. [4]
- Wildcard/directory replication: stable; open issues are cost/scale (idle CPU
  per DB, S3 LIST volume, PUTs with zero writes: #1210/#1172/#1171), not
  correctness. [5]
- **Open data-loss/restore issues (2026-07-16)**: #1164/#1220 (restore
  corruption, reproduces in soak tests), #1307/#1270 (retention deletes LTX
  mid-restore, TOCTOU), #1309 (slow snapshot vs writes), #1342 (rename without
  dir fsync), #1310 (silent wedge on full disk), #1198/#1199, #1332, #1333. VFS
  write bugs: #1018 (buffer race → EOF), #1271 (FileSize race → malformed
  image). [5]
- **macOS live-sync defect (open, known issue, found 2026-07-24)**: on macOS
  the sync loop does not track WAL frames during a db's life (txid frozen,
  periodic fstat errors); data reaches the bucket only in the shutdown
  flush, which the unregister error can kill — leaving no replica. celld
  therefore **fails hibernation closed on macOS**: the replica presence
  check (`epoch_replicated`) refuses to delete local files when the bucket
  holds nothing for the epoch. Linux is unaffected (its "ensure wal exists"
  unregister error is the benign unlink-first handoff). Measured, alarm-wake
  e2e harness.
- Ben Johnson frames PITR + DB forking as primitives for AI agents. [6]
- DO's storage layer is litestream-inspired (WAL to object storage, 16MB/10s
  batches; PITR 30 days). [7]

## Position (inference)

- **Adopt**: LTX as the on-bucket format (spec is open, small, and becoming an
  ecosystem standard); litestream binary per NODE with directory replication
  for v2's write path. Fencing is entirely our per-node lease + epoch layer —
  the litestream lease cannot serve as defense-in-depth while it is unwired.
- **Do not adopt yet**: VFS write mode (open correctness bugs) — cells write to
  local SQLite, litestream replicates; hydrate-style instant activation can come
  later via read VFS or our own LTX reader.
- **Risk register**: restore-path issue cluster means v2 MUST verify restores
  (integrity check post-restore is now built-in, v0.5.10; run it always) and pin
  versions; the "shell out to a Go sidecar" dependency is acceptable for v0 but
  the LTX spec being open + litepages existing gives a credible path to an
  in-process Rust reader/writer if/when needed. Watch Graft.
- Wildcard idle-cost issues (#1210/#1171) matter at 10k cells/node — measure;
  may need batching config or upstream patches.

## Sources

- [1] https://github.com/benbjohnson/litestream/releases
- [2] https://github.com/benbjohnson/litestream/pull/1073
- [3] https://github.com/superfly/ltx
- [4] https://github.com/superfly/ltx-rs ; https://crates.io/crates/litepages ;
  https://github.com/russellromney/walrust ;
  https://github.com/backtrace-labs/verneuil ;
  https://github.com/orbitinghail/graft
- [5] https://github.com/benbjohnson/litestream/issues
- [6] https://fly.io/blog/litestream-revamped/
- [7]
  https://simonwillison.net/2024/Oct/13/zero-latency-sqlite-storage-in-every-durable-object/

(Fetched 2026-07-16, partly via research agent. Earlier launch-era caveats —
mtlynch's hold-off advice re 0.5.0-0.5.2,
https://mtlynch.io/notes/hold-off-on-litestream-0.5.0/ — are superseded by the
release history above but consistent with the still-open restore issues.)


