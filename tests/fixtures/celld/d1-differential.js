// The D1 compatibility matrix, as one Worker. tests/runtime/d1_differential.ts
// runs this same module under celld and under workerd's D1 client with
// Miniflare's local simulator. It then deep-compares the reports. Every case
// here is a claim about the official local stack, not the production service.
// Each case returns only the fields it is about, which is what
// makes the two reports comparable by construction.
//
// Error cases report `{ family, message }`. The harness compares `family` for
// every case and `message` only where celld guarantees upstream's exact text;
// the deliberate message divergences are listed in the harness, not here.

const report = async (fn) => {
  try {
    return { ok: await fn() };
  } catch (error) {
    const message = String(error && error.message || error);
    const colon = message.indexOf(":");
    return {
      family: colon > 0 ? message.slice(0, colon) : "NO_FAMILY",
      message,
      hasCause: error.cause !== undefined,
    };
  }
};

export default {
  async fetch(_request, env) {
    const DB = env.DB;
    const out = {};
    const run = async (name, fn) => {
      out[name] = await report(fn);
    };

    // ---- binds: every supported type, and every refused one ----
    await run("bind_types", async () => {
      const one = async (value) => await DB.prepare("SELECT ? AS v").bind(value).first("v");
      return {
        int: await one(42),
        real: await one(1.5),
        text: await one("text"),
        null: await one(null),
        // SQLite has no boolean; upstream converts at bind().
        bool: await one(true),
      };
    });
    await run("bind_bytes", async () => {
      await DB.exec("CREATE TABLE bytebinds (id INTEGER PRIMARY KEY, body BLOB)");
      const insert = DB.prepare("INSERT INTO bytebinds (body) VALUES (?)");
      await insert.bind(new Uint8Array([1, 2, 3]).buffer).run();
      await insert.bind(new Uint8Array([4, 5])).run();
      await insert.bind([6]).run();
      const rows = await DB.prepare(
        "SELECT typeof(body) AS kind, body FROM bytebinds ORDER BY id",
      ).all();
      return rows.results.map((row) => ({ kind: row.kind, body: row.body }));
    });
    await run("bind_views", async () => {
      await DB.exec("CREATE TABLE viewbinds (id INTEGER PRIMARY KEY, body BLOB)");
      const insert = DB.prepare("INSERT INTO viewbinds (body) VALUES (?)");
      // Element values, not the byte window: 2 bytes stored, not 4.
      await insert.bind(new Uint16Array([65, 66])).run();
      // Elements truncate to bytes: -1 stores 0xff, 1.5 stores 0x01.
      await insert.bind(new Int8Array([-1, 2])).run();
      await insert.bind(new Float32Array([1.5])).run();
      // A view with an offset binds its window's elements, not its buffer.
      await insert.bind(new Uint8Array(new Uint8Array([9, 10, 11, 12]).buffer, 1, 2))
        .run();
      const rows = await DB.prepare(
        "SELECT length(body) AS len, body FROM viewbinds ORDER BY id",
      ).all();
      return rows.results.map((row) => ({ len: row.len, body: row.body }));
    });
    // A non-finite number has no JSON form; both sides store SQL NULL.
    await run("bind_nan", () => DB.prepare("SELECT typeof(?1) AS kind, ?1 AS v").bind(NaN).first());
    await run(
      "bind_infinity",
      () => DB.prepare("SELECT typeof(?1) AS kind, ?1 AS v").bind(Infinity).first(),
    );
    await run("bind_undefined", () => DB.prepare("SELECT ?").bind(undefined).all());
    await run("bind_object", () => DB.prepare("SELECT ?").bind({}).all());
    await run("bind_bigint", () => DB.prepare("SELECT ?").bind(10n).all());
    await run("bind_function", () => DB.prepare("SELECT ?").bind(() => 1).all());
    await run("wrong_binds", () => DB.prepare("SELECT ?").all());

    // ---- BLOB result shape: an array of bytes on every read path ----
    await run("blob_shapes", async () => {
      const all = await DB.prepare("SELECT body FROM bytebinds WHERE id = 1").all();
      const raw = await DB.prepare("SELECT body FROM bytebinds WHERE id = 1").raw();
      const first = await DB.prepare("SELECT body FROM bytebinds WHERE id = 1")
        .first("body");
      return {
        all: all.results,
        raw,
        first,
        firstIsArray: Array.isArray(first),
      };
    });

    // ---- result shaping ----
    await run("select_1", async () => {
      const statement = DB.prepare("select 1;");
      return {
        all: (await statement.all()).results,
        raw: await statement.raw(),
        first: await statement.first(),
        firstCol: await statement.first("1"),
      };
    });
    await run("proto_column", async () => {
      const all = await DB.prepare('SELECT 1 AS "__proto__", 2 AS plain').all();
      const row = all.results[0];
      return {
        proto: Object.getOwnPropertyDescriptor(row, "__proto__")?.value ?? null,
        plain: row.plain,
        first: await DB.prepare('SELECT 1 AS "__proto__"').first("__proto__"),
      };
    });
    await run("duplicate_join_columns", async () => {
      await DB.exec("CREATE TABLE abc (a INT, b INT, c INT)");
      await DB.exec("CREATE TABLE cde (c TEXT, d TEXT, e TEXT)");
      await DB.exec("INSERT INTO abc VALUES (1,2,3)");
      await DB.exec("INSERT INTO cde VALUES ('A','B','C')");
      return {
        // Objects sadly lose the duplicate column; raw() keeps it. Both
        // behaviors are upstream's own (d1-api-test-common.js).
        all: (await DB.prepare("SELECT * FROM abc, cde").all()).results,
        raw: await DB.prepare("SELECT * FROM abc, cde").raw(),
        withNames: await DB.prepare("SELECT * FROM abc, cde")
          .raw({ columnNames: true }),
      };
    });
    await run("insert_returning", async () => {
      await DB.exec("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT)");
      const result = await DB.prepare(
        "INSERT INTO users (name) VALUES ('ada'), ('grace') RETURNING *",
      ).run();
      return { success: result.success, results: result.results };
    });
    await run("first_norows", () => DB.prepare("SELECT 1 AS a WHERE 0").first());
    await run("first_missing_column", () => DB.prepare("SELECT 1 AS present").first("absent"));
    await run(
      "numbers",
      () => DB.prepare("SELECT 9007199254740993 AS big, 1.5 AS f, -0.0 AS z").first(),
    );

    // ---- meta ----
    await run("insert_meta", async () => {
      const result = await DB.prepare("INSERT INTO users (name) VALUES (?)")
        .bind("lin").run();
      return {
        last_row_id: result.meta.last_row_id,
        changes: result.meta.changes,
        changed_db: result.meta.changed_db,
        rows_written: result.meta.rows_written,
      };
    });
    await run("ddl_meta", async () => {
      const created = await DB.prepare("CREATE TABLE ddl (x INTEGER)").run();
      const dropped = await DB.prepare("DROP TABLE ddl").run();
      return {
        create_changed_db: created.meta.changed_db,
        drop_changed_db: dropped.meta.changed_db,
        drop_rows_written: dropped.meta.rows_written,
      };
    });
    await run("read_meta", async () => {
      const result = await DB.prepare("SELECT count(*) AS n FROM users").all();
      return {
        changed_db: result.meta.changed_db,
        // celld zeroes the connection-global fields on a read-only
        // statement; upstream reports whatever the last write left. The
        // harness pins each side.
        zeroed: result.meta.last_row_id === 0 && result.meta.changes === 0,
      };
    });

    await run("update_where_zero", async () => {
      // Write-shaped, changes nothing: changed_db must be false, so
      // sqlite3_stmt_readonly alone cannot answer it.
      const result = await DB.prepare("UPDATE users SET name = 'x' WHERE 0").run();
      return {
        changed_db: result.meta.changed_db,
        changes: result.meta.changes,
        rows_written: result.meta.rows_written,
      };
    });

    // ---- errors ----
    await run("missing_table", () => DB.prepare("SELECT * FROM nope").all());
    await run("exec_bad_sql", () => DB.exec("NOT SQL"));

    // ---- exec ----
    await run("exec_nosemi", async () => ({
      count: (await DB.exec("select 1")).count,
    }));
    await run("exec_multiline", async () => ({
      count: (await DB.exec(
        "CREATE TABLE lines (a INTEGER);\nINSERT INTO lines VALUES (1);",
      )).count,
    }));
    await run("exec_sameline", async () => ({
      count: (await DB.exec(
        "INSERT INTO lines VALUES (2); INSERT INTO lines VALUES (3);",
      )).count,
      rows: await DB.prepare("SELECT count(*) AS n FROM lines").first("n"),
    }));
    await run("exec_partial_failure", async () => {
      let family = "no error";
      try {
        await DB.exec(
          "INSERT INTO lines VALUES (4);\nBROKEN;\nINSERT INTO lines VALUES (5);",
        );
      } catch (error) {
        family = String(error.message).split(":")[0];
      }
      return {
        family,
        // Nothing lands: exec is one transaction on both sides.
        survivors: await DB.prepare("SELECT count(*) AS n FROM lines").first("n"),
      };
    });
    await run("exec_open_quote", async () => {
      let family = "no error";
      try {
        await DB.exec("INSERT INTO lines VALUES (6);\nINSERT INTO lines VALUES ('x");
      } catch (error) {
        family = String(error.message).split(":")[0];
      }
      return {
        family,
        survivors: await DB.prepare("SELECT count(*) AS n FROM lines").first("n"),
      };
    });

    await run("batch", async () => {
      await DB.exec("CREATE TABLE batched (n INTEGER UNIQUE)");
      const insert = DB.prepare("INSERT INTO batched VALUES (?)");
      const results = await DB.batch([
        insert.bind(1),
        insert.bind(2),
        DB.prepare("SELECT count(*) AS n FROM batched"),
      ]);
      let family = "no error";
      try {
        await DB.batch([insert.bind(3), insert.bind(2)]);
      } catch (error) {
        family = String(error.message).split(":")[0];
      }
      return {
        count: results.length,
        inside: results[2].results[0].n,
        family,
        after: await DB.prepare("SELECT count(*) AS n FROM batched").first("n"),
      };
    });

    await run("session", async () => {
      const session = DB.withSession("first-primary");
      const before = session.getBookmark();
      const value = await session.prepare("SELECT 42 AS n").first("n");
      const bookmark = session.getBookmark();
      const resumed = DB.withSession(bookmark);
      const resumedBeforeSame = resumed.getBookmark() === bookmark;
      const results = await resumed.batch([
        resumed.prepare("SELECT 1 AS n"),
        resumed.prepare("SELECT 2 AS n"),
      ]);
      return {
        before,
        value,
        hasBookmark: typeof bookmark === "string" && bookmark.length > 0,
        resumedBeforeSame,
        hasResumedBookmark: typeof resumed.getBookmark() === "string",
        batch: results.map((result) => result.results[0].n),
      };
    });

    // ---- multi-statement prepare ----
    await run("multi_statement_prepare", () => DB.prepare("SELECT 1 AS a; SELECT 2 AS b;").all());

    return Response.json(out);
  },
};
