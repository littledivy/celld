# S5a SQLite persistence-order simulation

Status: implemented and locally qualified on 2026-08-16. This layer covers
SQLite-controlled file bytes in the private World corpus. It does not cover the
whole node filesystem.

## Claim

An S5a tape determines the SQLite host callbacks, write outcomes, explicit
persistence choices, and the crash cut. Replaying the same tape produces the
same VFS log, SQLite images, LTX object bytes, and trace hash.

The claim applies to explored SQLite schedules only. A green run means that the
generated crash image is exactly the image selected by the independent
persistence-log fold. Stock SQLite recovery and the shipping `celld-ltx` sync
path must then recover the independently recorded workload fold. Every corpus
schedule makes an image that both subjects accept, therefore no case exercises
a rejection. A rejection needs bytes outside the modeled durability choices,
and this layer does not make those bytes.

The layer does not claim LTX-file persistence, a clean-reload-marker barrier,
follower-fragment persistence, rename or parent-directory durability, a real
SIGKILL, or a power failure. S5b owns the whole-filesystem model. S5c owns the
real subprocess-kill cross-check.

## Intercepted connections

The private named VFS records every main-database open with a stable role. The
controlled tape and a separate shipping-path probe each require this exact
inventory:

| role | required opens | shipping path |
| --- | ---: | --- |
| `celld_ltx_db` | 2 | the managed `Db` connection and its read-lock connection |
| `scripted_writer` | 1 | the corpus-owned real SQLite writer |
| `sqlite_snapshot_source` | 1 | the read-only source of the shipping backup helper |
| `sqlite_snapshot_destination` | 1 | the destination of the shipping backup helper |

The scripted alarm reader also uses the named VFS when a World schedule opens
it. It is not one of the five main connections in the S5a acceptance scenario.

The exact inventory reddens when a known connection stops using the named VFS,
and it reddens when an extra named connection appears. A connection on the
default VFS makes no event, therefore the inventory cannot see that connection.
The guarantee is that the five known connections cannot leave the log silently.

`LtxRepl` passes its optional VFS name to both managed `Db` connections and to
both connections in `sqlite_snapshot`. Production leaves the option empty, so
ordinary builds use the SQLite default VFS. The persistence controller and its
test controls compile only with `celld_internal_tests`.

## Persistence semantics

The named VFS delegates successful operations to the real default VFS. SQLite
therefore reads and locks real files, and it remains the database under test.
The controller records a second state for each SQLite-controlled file:

- A successful write changes visible bytes and enters the pending operation
  log.
- A successful `xSync` moves all earlier pending writes and truncates for that
  file into the durable image.
- A tape can persist a selected range before a sync. The torn-WAL corpus uses
  this operation for short accepted prefixes.
- A short write writes its selected prefix and returns
  `SQLITE_IOERR_WRITE`. Separate schedules return an IO error from a write, a
  sync, or a truncate.
- A completed SQLite VFS delete removes the file from the S5a durable image.
  S5b later decides whether the parent-directory entry survives a power loss.
- A crash image excludes `-shm`. S5a does not make a lock or shared-memory
  reset claim.

SQLite caches a process-global PRNG above `xRandomness`. A VFS callback alone
cannot reset that cache between two replay runs. Each tape replay therefore
runs in a dedicated test process and resets the bundled SQLite test PRNG from
the tape seed. This prevents another parallel SQLite test from changing the
rollback-journal nonces or WAL salts. The VFS still routes `xRandomness`,
`xCurrentTime`, and `xSleep` through the execution domain, and a tooth detects
an ambient callback. The helper process and the test control do not compile
into an ordinary celld build.

## Independent checker

The persistence log records the initial bytes, each requested and accepted
write range, each truncate, each selected persistence range, each successful
sync, and each delete. The corpus-side legal-image checker folds only this log.
It imports no SQLite recovery code and no `celld-ltx` verification helper.

The controller's durable image and the independent fold must agree before a
subject runs. Stock SQLite then performs recovery and `PRAGMA integrity_check`.
A separate scratch copy receives the intact LTX metadata and runs the shipping
`Db::sync` verification path. Neither subject supplies the expected image.

The checker is independent of the two subjects, and it is not independent of
the controller. Both apply the same pending-until-sync rule, and the
`apply_write` helper is identical in each. Their agreement is therefore a
double-entry check of one durability model. It detects a divergence between the
two implementations, and it cannot detect an error in the model. The real
subprocess-kill cross-check in S5c is the external check on that model.

The checker has direct qualification over generated files from 1 through 16
bytes and over known partial-persist and sync histories. It rejects a missing
persisted range, an unchosen extra range, an invalid reference, a duplicate
initial image, and a regressed log sequence. Each rejection test names the
expected message, so a case that misses its own rule fails.

## Local evidence

The S5a corpus is `tests/p0/runtime/world_s5a.rs`. Its eight tests cover:

- a clean capture, passive checkpoint, shipping snapshot, recovery, and LTX
  verification path;
- byte-identical generation and direct tape replay;
- torn WAL prefixes of 1, 8, 16, 24, and 31 bytes;
- write and sync IO errors in the seeded recovery corpus;
- a truncate IO error during a real `wal_checkpoint(TRUNCATE)`;
- a real SQLite busy timeout whose sleeps are domain timers;
- visible-but-not-persisted writes with `synchronous=OFF`;
- a trace-hash tooth for every SQLite and LTX object;
- connection bypass, ambient callback, illegal-image, and common-mode-oracle
  teeth.

The focused command is:

```sh
deno run -A tests/run.ts rust-filter conformance_world_s5a_tests --nocapture
```

The push-only T0 lane invokes all eight tests by their exact names. The exact
name check fails if a test is renamed or is no longer executable. The tooth
lane also invokes each S5a destructive probe from the static manifest.

The private locked Clippy gate also compiles the external corpus includes:

```sh
deno run -A tests/run.ts lint
```

The complete repository and private gates remain required before a release.
Platform-specific filesystem behavior, a dedicated-host swarm, and a long
subprocess-kill soak remain external checks. They cannot widen this
SQLite-only claim.
