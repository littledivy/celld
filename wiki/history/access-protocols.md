# Access protocols: pgwire, ssh, and querying the bucket at rest

**Summary.** Access protocols win when they match the resource's mental model:
ssh is the universal client for COMPUTERS (exe.dev/ Sprites work because you get
a shell); pgwire/psql is the universal client for DATABASES. ryx.dev (ry's
2025-26 experiment: singleton JS-plus-SQLite cells managed entirely via ssh)
proved the mismatch — "ssh ryx.dev felt more like a party trick than a real
deployment mechanism" because the resource was database-shaped. Cells v2, sold
as the agent-state database, should therefore speak the database protocol: every
cell reachable over the Postgres wire protocol, with reads servable directly
from LTX in the bucket (DuckDB-from-S3 pattern) — including fleet-wide SQL over
hibernated cells without waking them.

## Facts

- ryx.dev (~/src/ryx.dev, github.com/denoland/ryx): "minimal serverless platform
  for single-instance JavaScript functions with persistent SQLite storage.
  Managed entirely via SSH." Deploy: `cat
  script.js | ssh ryx.dev deploy`;
  auth via ssh keys; each cell a singleton isolate at https://{slug}.ryx.dev.
  Rust + Deno; a Deno Company experiment. ry's verdict: ssh-as-interface was a
  party trick for this resource class (vs exe.dev, where ssh yields a shell
  because the resource IS a computer).
- DuckDB queries data directly on S3 (httpfs); litestream 0.5 ships a read VFS
  serving SQLite pages from object storage ([[retire-fake-litestream]]) — querying state
  at rest in the bucket is established practice.
- Prior art for pgwire→SQLite: Ben Johnson's postlite (archived experiment, same
  lineage as litestream). Known hard part: dialect and pg_catalog emulation —
  psql and simple drivers are tractable; BI tools that introspect catalogs are
  the difficult 20%.
- Malte Ubl (Vercel CTO; also just-bash author — [[competitors]]) has
  been considering a Postgres-protocol interface to SQLite (conversation with
  ry, mid-2026). Ally/adopt signal, not competition.

## Position (inference; pgwire RETRACTED same day)

1. **pgwire: proposed, then retracted** (ry, 2026-07-16: "postgres on top of
   sqlite seems only useful if you're building a serverless postgres system").
   The universal-client argument only applies when the DATABASE is the product
   interface; cells' product interface is the DO API, and
   encapsulation-behind-code is the abstraction's point — nobody psqls into a
   Durable Object. pgwire would buy dialect masking, catalog emulation, and a
   running endpoint (a pager) for what native tools deliver for free. Malte's
   angle is a different product (serverless Postgres) that someone could build
   ON an open LTX state plane; not us.
2. **What survives, protocol-free — "the file format is the API"**:
   - Per-cell inspection: SQLite's own universal client.
     `cells
     sqlite <id>` restores a read replica from LTX to a temp file
     and opens sqlite3. No service, no translation, no write path. The console's
     explorer uses the same reader.
   - Fleet-wide SQL at rest: DuckDB, the tool people already use to query files
     in buckets — an LTX reader extension or export-to- Parquet, then
     `SELECT ... FROM cells('s3://...')` across 50k sleeping agents from a
     laptop. Zero service, zero pager.
3. **The tidy interface formulation**: cells has three interfaces, all existing
   standards, none invented, none masked — the DO class contract (code), SQLite
   semantics (state), the documented bucket/LTX layout (ops + analytics). No
   front door exists; the client SDK is the only ingress, consistent with the
   gateway rejection.
4. **Keep from ryx.dev**: ssh-key auth as zero-signup identity for the dev tier,
   and the pipe-to-deploy CLI UX — divorced from ssh-as-interface. Drop: ssh as
   the access protocol.

## Sources

- ~/src/ryx.dev SPEC.md (read 2026-07-16); ry's account of the experiment and
  the Malte Ubl conversation (2026-07-16).
- https://github.com/benbjohnson/postlite
- https://duckdb.org/docs/extensions/httpfs ; [[retire-fake-litestream]]


