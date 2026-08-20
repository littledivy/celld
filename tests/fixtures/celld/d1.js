// Exercises the D1 binding from a stateless Worker, so every call crosses
// into the database cell's own isolate.
const failure = (error) =>
  Response.json({ message: String(error && error.message || error) }, {
    status: 500,
  });

// A Durable Object that reaches D1. The database is a different cell, so this
// is a cell calling a cell, not a binding call from the stateless tier.
export class Probe {
  constructor(_ctx, env) {
    this.env = env;
  }
  async fetch() {
    await this.env.DB.exec(
      "CREATE TABLE IF NOT EXISTS probe (id INTEGER PRIMARY KEY, n INTEGER);",
    );
    await this.env.DB.prepare(
      "INSERT INTO probe (id, n) VALUES (1, 1) " +
        "ON CONFLICT(id) DO UPDATE SET n = n + 1",
    ).run();
    const n = await this.env.DB.prepare("SELECT n FROM probe WHERE id = 1")
      .first("n");
    return Response.json({ n });
  }
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    try {
      switch (url.pathname) {
        case "/exec": {
          const result = await env.DB.exec(
            "CREATE TABLE IF NOT EXISTS users (id INTEGER PRIMARY KEY, " +
              "name TEXT, score INTEGER);\n" +
              "DELETE FROM users;",
          );
          return Response.json({ count: result.count });
        }
        case "/insert": {
          const result = await env.DB.prepare(
            "INSERT INTO users (name, score) VALUES (?, ?)",
          )
            .bind(url.searchParams.get("name"), Number(url.searchParams.get("score")))
            .run();
          return Response.json({
            success: result.success,
            last_row_id: result.meta.last_row_id,
            changes: result.meta.changes,
            changed_db: result.meta.changed_db,
            rows_written: result.meta.rows_written,
          });
        }
        case "/all": {
          const result = await env.DB.prepare(
            "SELECT name, score FROM users ORDER BY score DESC",
          ).all();
          return Response.json({
            success: result.success,
            results: result.results,
            served_by_primary: result.meta.served_by_primary,
          });
        }
        case "/first": {
          const row = await env.DB.prepare(
            "SELECT name, score FROM users ORDER BY score DESC",
          ).first();
          const name = await env.DB.prepare(
            "SELECT name, score FROM users ORDER BY score DESC",
          ).first("name");
          const missing = await env.DB.prepare(
            "SELECT name FROM users WHERE name = ?",
          ).bind("nobody").first();
          return Response.json({ row, name, missing });
        }
        case "/raw": {
          const rows = await env.DB.prepare(
            "SELECT name, score FROM users ORDER BY score DESC",
          ).raw();
          const withNames = await env.DB.prepare(
            "SELECT name, score FROM users ORDER BY score DESC",
          ).raw({ columnNames: true });
          return Response.json({ rows, withNames });
        }
        case "/bind-reuse": {
          // One prepared statement, two bindings: each `bind` must produce an
          // independent statement rather than mutate the original.
          const statement = env.DB.prepare(
            "SELECT score FROM users WHERE name = ?",
          );
          const first = await statement.bind("ada").first("score");
          const second = await statement.bind("grace").first("score");
          return Response.json({ first, second });
        }
        case "/blob": {
          await env.DB.exec(
            "CREATE TABLE IF NOT EXISTS blobs (id INTEGER PRIMARY KEY, body BLOB);",
          );
          await env.DB.prepare("INSERT INTO blobs (body) VALUES (?)")
            .bind(new Uint8Array([1, 2, 3]).buffer)
            .run();
          const body = await env.DB.prepare(
            "SELECT body FROM blobs ORDER BY id DESC",
          ).first("body");
          return Response.json({ bytes: Array.from(new Uint8Array(body)) });
        }
        case "/sql-error": {
          try {
            await env.DB.prepare("SELECT * FROM does_not_exist").all();
          } catch (error) {
            return Response.json({
              message: String(error.message),
              hasCause: error.cause !== undefined,
            });
          }
          return Response.json({ message: "no error" });
        }
        case "/types": {
          await env.DB.exec(
            "CREATE TABLE IF NOT EXISTS types (i INTEGER, r REAL, t TEXT, " +
              "n INTEGER, b INTEGER);",
          );
          await env.DB.prepare(
            "INSERT INTO types (i, r, t, n, b) VALUES (?, ?, ?, ?, ?)",
          )
            // SQLite has no boolean, so a bound `true` must arrive as 1.
            .bind(42, 1.5, "text", null, true)
            .run();
          const row = await env.DB.prepare(
            "SELECT i, r, t, n, b FROM types",
          ).first();
          return Response.json(row);
        }
        case "/meta": {
          const result = await env.DB.prepare("SELECT 1 AS a, 2 AS b").all();
          const meta = result.meta;
          return Response.json({
            rows_read: meta.rows_read,
            changed_db: meta.changed_db,
            // Connection-level in SQLite, so a read must report zeroes, not
            // leftovers from whatever statement last wrote on this cell.
            last_row_id: meta.last_row_id,
            changes: meta.changes,
            durationIsNumber: typeof meta.duration === "number",
            sizeIsNumber: typeof meta.size_after === "number",
            served_by: meta.served_by,
          });
        }
        case "/too-many": {
          // Generated rather than inserted: the cap is about what crosses the
          // isolate boundary, not about what is stored.
          try {
            await env.DB.prepare(
              "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL " +
                "SELECT x + 1 FROM c WHERE x < 100001) SELECT x FROM c",
            ).all();
          } catch (error) {
            return Response.json({ message: String(error.message) });
          }
          return Response.json({ message: "no error" });
        }
        case "/first-large": {
          // The same over-cap result set as /too-many, read through first():
          // one row crosses the boundary, so the cap must not fire and the
          // 100001 rows must not be cloned to return one.
          const x = await env.DB.prepare(
            "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL " +
              "SELECT x + 1 FROM c WHERE x < 100001) SELECT x FROM c",
          ).first("x");
          return Response.json({ x });
        }
        case "/exec-error": {
          try {
            await env.DB.exec("THIS IS NOT SQL;");
          } catch (error) {
            return Response.json({ message: String(error.message) });
          }
          return Response.json({ message: "no error" });
        }
        case "/alias": {
          // DB and ALIAS name one database_name, so they must be one cell.
          await env.DB.exec(
            "CREATE TABLE IF NOT EXISTS shared (v TEXT);\nDELETE FROM shared;",
          );
          await env.DB.prepare("INSERT INTO shared (v) VALUES (?)")
            .bind("written-through-DB")
            .run();
          const throughAlias = await env.ALIAS.prepare(
            "SELECT v FROM shared",
          ).first("v");
          return Response.json({ throughAlias });
        }
        case "/isolation": {
          // OTHER names a different database, so it must be a different cell
          // with its own SQLite file.
          for (const binding of ["DB", "OTHER"]) {
            await env[binding].exec(
              "CREATE TABLE IF NOT EXISTS marks (who TEXT);\nDELETE FROM marks;",
            );
            await env[binding].prepare("INSERT INTO marks (who) VALUES (?)")
              .bind(binding)
              .run();
          }
          return Response.json({
            db: await env.DB.prepare("SELECT who FROM marks").first("who"),
            other: await env.OTHER.prepare("SELECT who FROM marks").first(
              "who",
            ),
          });
        }
        case "/bind-bytes": {
          // Byte-shaped binds must store BLOBs. The first adapter's encoding
          // recognized only ArrayBuffer; a Uint8Array (what applications
          // usually hold) fell through a JSON round-trip to SQL NULL, and
          // nothing said so (celld#29 review, N1).
          await env.DB.exec(
            "CREATE TABLE IF NOT EXISTS bytebinds (id INTEGER PRIMARY KEY, body BLOB);\n" +
              "DELETE FROM bytebinds;",
          );
          const insert = env.DB.prepare("INSERT INTO bytebinds (body) VALUES (?)");
          await insert.bind(new Uint8Array([4, 5, 6])).run();
          await insert.bind([7, 8]).run();
          const rows = await env.DB.prepare(
            "SELECT body, typeof(body) AS kind FROM bytebinds ORDER BY id",
          ).all();
          return Response.json({
            stored: rows.results.map((row) => ({
              kind: row.kind,
              bytes: Array.from(new Uint8Array(row.body)),
            })),
          });
        }
        case "/bind-invalid": {
          // Unsupported bind values must throw D1_TYPE_ERROR at bind(), as
          // upstream does, instead of silently becoming SQL NULL.
          const attempts = {};
          for (
            const [label, value] of [
              ["object", {}],
              ["undefined", undefined],
              ["function", () => 1],
            ]
          ) {
            try {
              env.DB.prepare("SELECT ?").bind(value);
              attempts[label] = "no error";
            } catch (error) {
              attempts[label] = {
                message: String(error.message),
                hasCause: error.cause !== undefined,
              };
            }
          }
          return Response.json(attempts);
        }
        case "/ddl-meta": {
          // changed_db comes from SQLite's own statement-readonly flag. The
          // first adapter inferred it from rows_written, and a DROP TABLE
          // writes no rows, so DDL reported changed_db: false (celld#29
          // review, N6). Upstream reports true for both.
          const created = await env.DB.prepare(
            "CREATE TABLE ddlprobe (id INTEGER)",
          ).run();
          const dropped = await env.DB.prepare("DROP TABLE ddlprobe").run();
          const read = await env.DB.prepare("SELECT 1").run();
          return Response.json({
            create: created.meta.changed_db,
            drop: dropped.meta.changed_db,
            drop_rows_written: dropped.meta.rows_written,
            read: read.meta.changed_db,
          });
        }
        case "/proto-column": {
          // A column named __proto__ must survive result shaping. Property
          // assignment walks the prototype chain and drops it; upstream uses
          // Object.fromEntries (celld#29 review, N8).
          const row = await env.DB.prepare(
            'SELECT 1 AS "__proto__", 2 AS plain',
          ).first();
          return Response.json({
            proto: Object.getOwnPropertyDescriptor(row, "__proto__")?.value ?? null,
            plain: row.plain,
          });
        }
        case "/missing-column": {
          // first(column) with an absent column carries its own family and a
          // cause, as upstream (celld#29 review, N9).
          try {
            await env.DB.prepare("SELECT 1 AS present").first("absent");
          } catch (error) {
            return Response.json({
              message: String(error.message),
              hasCause: error.cause !== undefined,
            });
          }
          return Response.json({ message: "no error" });
        }
        case "/returning-drain": {
          // The row cap fires, and the statement must still have completed:
          // an INSERT ... RETURNING does its writes as its steps happen, so
          // a cursor abandoned at the cap silently loses the rows past it
          // (celld#29 review, M1). The count proves every step ran.
          await env.DB.exec(
            "CREATE TABLE IF NOT EXISTS drained (x INTEGER);\nDELETE FROM drained;",
          );
          let message = "no error";
          try {
            await env.DB.prepare(
              "INSERT INTO drained (x) " +
                "SELECT x FROM (WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL " +
                "SELECT x + 1 FROM c WHERE x < 100002) SELECT x FROM c) " +
                "RETURNING x",
            ).all();
          } catch (error) {
            message = String(error.message);
          }
          const n = await env.DB.prepare(
            "SELECT count(*) AS n FROM drained",
          ).first("n");
          return Response.json({ message, n });
        }
        case "/byte-cap": {
          // Wide rows blow memory long before 100,000 of them: eighty rows
          // of 500 KB are 40 MB, over the 32 MiB result bound. The refusal
          // must be its own message, and the binding must still work
          // afterwards.
          let message = "no error";
          try {
            await env.DB.prepare(
              "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL " +
                "SELECT x + 1 FROM c WHERE x < 80) " +
                "SELECT zeroblob(500000) AS b FROM c",
            ).all();
          } catch (error) {
            message = String(error.message);
          }
          const after = await env.DB.prepare("SELECT 1 AS ok").first("ok");
          return Response.json({ message, after });
        }
        case "/blob-byte-cap": {
          // The cap must charge the array-of-JSON-values representation
          // before expanding a BLOB. Raw byte length alone lets this value
          // allocate far beyond the isolate heap before the cap can fire.
          let message = "no error";
          try {
            await env.DB.prepare("SELECT zeroblob(2000000) AS b").all();
          } catch (error) {
            message = String(error.message);
          }
          let splitMessage = "no error";
          try {
            await env.DB.prepare(
              "SELECT zeroblob(500000) AS a, zeroblob(600000) AS b",
            ).all();
          } catch (error) {
            splitMessage = String(error.message);
          }
          const after = await env.DB.prepare("SELECT 1 AS ok").first("ok");
          return Response.json({ message, splitMessage, after });
        }
        case "/escaped-text-byte-cap": {
          // Six million NULs occupy six million decoded bytes, but JSON must
          // encode each one as `\u0000`, so the caller receives 36 million
          // bytes unless the result budget charges the serialized shape. Use
          // small rows so SQLite's per-value limit is not the refusal tested.
          let message = "no error";
          try {
            await env.DB.prepare(
              "WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL " +
                "SELECT n + 1 FROM c WHERE n < 30) " +
                "SELECT CAST(zeroblob(200000) AS TEXT) AS value FROM c",
            ).all();
          } catch (error) {
            message = String(error.message);
          }
          const after = await env.DB.prepare("SELECT 1 AS ok").first("ok");
          return Response.json({ message, after });
        }
        case "/meta-scan": {
          await env.DB.exec(
            "CREATE TABLE IF NOT EXISTS scan_rows (n INTEGER);\n" +
              "DELETE FROM scan_rows;\n" +
              "WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < 100) " +
              "INSERT INTO scan_rows SELECT n FROM c;",
          );
          const result = await env.DB.prepare("SELECT sum(n) AS total FROM scan_rows").all();
          return Response.json({
            total: result.results[0].total,
            rows_read: result.meta.rows_read,
            served_by_region: result.meta.served_by_region,
          });
        }
        case "/batch": {
          await env.DB.exec(
            "CREATE TABLE IF NOT EXISTS batched (n INTEGER UNIQUE);\nDELETE FROM batched;",
          );
          const insert = env.DB.prepare("INSERT INTO batched (n) VALUES (?)");
          const results = await env.DB.batch([
            insert.bind(1),
            insert.bind(2),
            env.DB.prepare("SELECT count(*) AS n FROM batched"),
          ]);
          let failure = "no error";
          try {
            await env.DB.batch([insert.bind(3), insert.bind(2)]);
          } catch (error) {
            failure = String(error.message);
          }
          const after = await env.DB.prepare("SELECT count(*) AS n FROM batched").first("n");
          return Response.json({
            resultCount: results.length,
            seenInsideTransaction: results[2].results[0].n,
            failure,
            after,
          });
        }
        case "/batch-durations": {
          const results = await env.DB.batch([
            env.DB.prepare(
              "WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL " +
                "SELECT n + 1 FROM c WHERE n < 200000) " +
                "SELECT sum(n) AS total FROM c",
            ),
            env.DB.prepare("SELECT 1 AS value"),
          ]);
          return Response.json({
            first: results[0].meta.duration,
            second: results[1].meta.duration,
          });
        }
        case "/batch-rollback-conflict": {
          await env.DB.exec(
            "CREATE TABLE IF NOT EXISTS rollback_batched (n INTEGER UNIQUE);\n" +
              "DELETE FROM rollback_batched;",
          );
          let failure = "no error";
          try {
            await env.DB.batch([
              env.DB.prepare("INSERT INTO rollback_batched VALUES (1)"),
              env.DB.prepare("INSERT OR ROLLBACK INTO rollback_batched VALUES (1)"),
            ]);
          } catch (error) {
            failure = String(error.message);
          }
          const after = await env.DB.prepare(
            "SELECT count(*) AS n FROM rollback_batched",
          ).first("n");
          return Response.json({ failure, after });
        }
        case "/session": {
          const session = env.DB.withSession("first-primary");
          const before = session.getBookmark();
          const value = await session.prepare("SELECT 42 AS n").first("n");
          const bookmark = session.getBookmark();
          const resumed = env.DB.withSession(bookmark);
          const resumedBefore = resumed.getBookmark();
          const batch = await resumed.batch([
            resumed.prepare("SELECT 1 AS n"),
            resumed.prepare("SELECT 2 AS n"),
          ]);
          return Response.json({
            before,
            value,
            bookmark,
            resumedBefore,
            resumedAfter: resumed.getBookmark(),
            batch: batch.map((result) => result.results[0].n),
          });
        }
        case "/identity-write": {
          await env.DB.exec(
            "CREATE TABLE IF NOT EXISTS identity_probe (value TEXT);\nDELETE FROM identity_probe;",
          );
          await env.DB.prepare("INSERT INTO identity_probe VALUES (?)")
            .bind("stable")
            .run();
          return Response.json({ ok: true });
        }
        case "/identity-read": {
          const value = await env.DB.prepare("SELECT value FROM identity_probe").first("value");
          return Response.json({ value });
        }
        case "/exec-no-semicolon": {
          // Upstream runs `DB.exec("select 1")`; the JS remainder parser
          // used to refuse it as incomplete (celld#29 review, N5).
          const result = await env.DB.exec("select 1");
          return Response.json({ count: result.count });
        }
        case "/from-do": {
          return await env.PROBE.getByName("probe").fetch(request);
        }
        case "/unimplemented": {
          const messages = {};
          for (const method of ["dump"]) {
            try {
              await env.DB[method]();
              messages[method] = "no error";
            } catch (error) {
              messages[method] = String(error.message);
            }
          }
          return Response.json(messages);
        }
        default:
          return new Response("not found", { status: 404 });
      }
    } catch (error) {
      return failure(error);
    }
  },
};
