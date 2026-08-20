# S5b whole-node filesystem simulation

Status: implemented on 2026-08-19. This layer covers the local node-storage
surface in the private World corpus. It does not run a kernel crash, a process
kill, or a machine power loss.

## Claim

The S5b filesystem model records a begin event and a completion event for each
in-scope local operation. The operation log includes stable operation and
blocking-lane identities, paths, handle identities, and requested bytes.

The legal-image checker folds that operation log for the selected crash kind.
It accepts an image only when the completed and outstanding operations can
produce that image under the modeled rules.

`CrashKill` retains completed successful mutations and removes SQLite
shared-memory files. An outstanding write can contribute no bytes, a partial
prefix, or all requested bytes. The checker explores the legal subsets and
orders of a bounded set of outstanding operations.

`CrashPower` starts from the modeled file and directory barriers. A file sync
makes the file bytes eligible for persistence. A directory sync makes only its
direct child entries durable, so the directory's own entry requires a parent
sync. The crash projection removes a durable entry below a non-durable
ancestor. The checker also explores the modeled prefixes between a durable
file image and a visible file image.

These rules define a simulation envelope. They do not describe one specific
filesystem, storage device, sector-atomicity boundary, or power-loss behavior.
S5c compares real `SIGKILL` outcomes only with the `CrashKill` envelope.
`CrashPower` remains a model-only claim until the external machine power-loss
gate runs.

## Filesystem seam

`celld-ltx` exports `FileSystem`, `HostFile`, and `LtxHost` delegation without a
test-only gate. The shipping `celld` crate consumes this public seam because it
is a separate crate. The celld execution domain owns the same filesystem
through `asyncrt::fs()`. Production installs `DirectFileSystem`, and the
deterministic World installs the private model.

The filesystem surface contains these path operations:

| operation | in-scope use |
| --- | --- |
| `read` | a database, WAL, LTX object, staged upload, follower entry, or marker |
| `read_dir` | LTX, local-cell, follower, and garbage-collection inventories |
| `metadata` | file type, size, modification time, activation, and marker checks |
| `create` | an atomic LTX object, restore file, or marker |
| `open` | a WAL header or database page read |
| `write` | a complete-file, marker, or follower-file write |
| `sync_all` | a file barrier or directory-entry barrier |
| `rename` | LTX publication, restore, activation, eviction, marker, or follower state |
| `remove_file` | cleanup, eviction, a WAL sibling, follower truncation, or garbage collection |
| `remove_dir_all` | an obsolete LTX, snapshot, cell, or follower tree |
| `create_dir_all` | an LTX level, restore directory, cell, or peer-log directory |

An open `HostFile` also exposes `write_all`, `read_exact_at`, and `sync_all`.
The checker requires each handle operation to reference an earlier matching
`create` or `open` event for the same path.

The executable boundary audit scans each production Rust file in the LTX and
celld crates. It rejects each unclassified direct filesystem call, including a
call in a new module. The Clippy gate also rejects each listed direct
filesystem API after an import or alias. Each non-storage host module requires
an explicit exemption. The debug-only V8 startup barrier remains outside node
storage.

## Legal-image checker boundary

The checker reconstructs visible bytes, durable bytes, synced-file bytes,
directory entries, open handles, and outstanding operations from the initial
image and the operation log. It rejects a completion without a begin event, a
duplicate operation, a non-monotone sequence, an invalid handle, and a
handle-path mismatch.

The checker is a separate event fold, but it is not fully independent of
`FsModel`. The initial image and each candidate image originate from the model
or from a materialized model image. The destructive teeth qualify the second
fold against common omissions; they do not create an external filesystem
oracle.

`FsModel` delegates each logged operation to `DirectFileSystem`, but it derives
each candidate image from the operation log. A node-storage call that bypasses
the injected filesystem can therefore change the backing tree without changing
a candidate image. The whole-crate audit and Clippy gate reject a direct Rust
bypass. SQLite file I/O stays in the S5a named VFS, and dependency-owned file
I/O stays outside this Rust call-site audit.

The 64-lane case uses a per-file shortcut because an exponential enumeration
is not bounded at that width. The shortcut checks the complete candidate path
set and each affected file. It uses a power-loss shortcut only when the
visible and durable baselines are equivalent.

The model treats a completed failed operation as a no-op. A destructive test
rejects an image that gives a failed call a filesystem side effect. This scope
does not model a failed write with partial kernel side effects, `ENOSPC`, a
delayed writeback error, or a device failure.

The preserved-snapshot cache installs an adoption only after a complete scan.
A scan failure keeps the known index and does not stop safe eviction from that
lower bound. One failed delete remains accounted and does not stop the remaining
LRU candidates. The prune reports the first error after it attempts the safe
work. A failed snapshot metadata read forces the next prune to adopt the
complete on-disk index. Persistent errors that prevent both metadata accounting
and a complete scan can leave unknown bytes outside the cache ceiling.

## Durability policy

S5b exposes existing barriers to the model and does not add a new production
barrier. An atomic LTX publication syncs the temporary file and renames it. Its
final directory entry can remain absent from a `CrashPower` image until its
parent directory is synced.

The clean-reload marker uses a temporary write and rename without a file or
directory sync. It is visible after `CrashKill`, and the modeled power loss can
remove it.

Follower state keeps its nested `<node>/<generation>` layout. The append and
seal paths sync their files, and the directory barriers extend from the leaf
directory to the follower data root. A leaf sync does not persist the leaf's
own entry, so each ancestor barrier is load-bearing. The physical-image case
exercises append, seal, truncate, and recovery. Separate S3 policy schedules
cover fragment garbage collection and total disk amnesia.

## Shipping paths and synthetic overlap

The shipping-world case routes capture, staged upload, L1 compaction, an
eviction snapshot, the production `PreservedCache` prune path, and remote
restore through the injected filesystem. It checks the exact restored workload
tags and the expected operation classes in the log.

A separate synthetic case parks one model read, one model rename, and two
model syncs on deterministic blocking lanes. It proves that the checker can
quantify over mixed outstanding operations and their completion orders. It
does not execute a shipping compactor, activation path, capture path, or cell
sync at that rendezvous.

Another synthetic case parks 64 writes on 64 blocking lanes. Its candidate
selects an absent, partial, or complete result for each lane. A tooth detects a
model that retains only one outstanding operation.

## Combined subjects and fleet policy

The combined checker folds the S5a SQLite persistence log and the S5b
filesystem operation log. SQLite-controlled files use the S5a image, and the
remaining local files use the S5b image.

Stock SQLite performs recovery and `PRAGMA integrity_check` on materialized
images. The shipping `celld-ltx` decoder verifies each generated LTX object.
These subjects do not provide the expected crash image.

The follower physical-image case is separate from the S3 bucket-policy cases.
The S3 schedules require an open current-epoch fragment to survive garbage
collection and an all-amnesiac active ensemble to write a declared-loss object
before sealing. S5b does not describe these schedules as one kernel process.

## Gates and evidence

The S5b corpus is `tests/p0/runtime/world_s5b.rs`. Its 15 focused tests cover
the filesystem and handle surfaces, kill and power images, barriers,
outstanding-lane orders, failed-call boundaries, shipping storage paths,
combined SQLite and LTX subjects, and follower persistence policy.

Run the focused corpus with:

```sh
deno run -A tests/run.ts rust-filter conformance_world_s5b_tests --nocapture
```

Run the boundary audit with:

```sh
deno run -A tests/dst/boundary_audit.ts
```

The push-only T0 lane invokes all 15 tests by their exact names. The exact-name
check fails when a test is renamed, removed, or ignored. The tooth manifest
invokes eight S5b destructive probes, so it contains 37 private and 24
decision-core teeth after this slice.

The private locked Clippy gate compiles the external corpus includes:

```sh
deno run -A tests/run.ts lint
```

## External gates

S5c must run real celld subprocesses and kill them at selected storage points.
Each recovered result must fall inside the S5a and S5b `CrashKill` envelope. A
long kill soak, a platform filesystem matrix, and a real machine power-loss
test remain external.

Credentialed object-store probes, a dedicated runner, a production deployment,
and a release-lab qualification also remain external. S5b does not widen those
claims.
