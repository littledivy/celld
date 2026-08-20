// The D1 differential oracle (celld#29 review, NA): the compatibility matrix
// in tests/fixtures/celld/d1-differential.js runs once under celld and once
// under Cloudflare's own client — workerd's d1-api shim, driven headless
// through miniflare, whose local D1 backend is the implementation `wrangler
// dev` ships. The two reports are then deep-compared case by case, so a claim
// like "byte-array binds store BLOBs" is checked against what Cloudflare
// executes, not against what a reviewer remembers of d1-api.ts.
//
// Divergences celld chose on purpose are pinned in DIVERGENT below with both
// sides' exact values, so drift on either side — a celld regression, or an
// upstream behavior change arriving with a miniflare bump — fails this suite
// instead of passing quietly. The oracle leg runs against the repo's own
// deno.lock, so miniflare's whole dependency graph is pinned; bumping it is a
// deliberate act that re-runs the matrix.
import { assert, assertEquals } from "jsr:@std/assert@1";

const binary = Deno.args[0];

/// Pinned: the oracle must not move under the suite. 4.20260721.0 is the
/// first-party local stack used elsewhere in this repository, and the
/// repo's deno.lock (copied into the oracle leg's workdir, enforced with
/// `--frozen`) pins the transitive graph below it. Bumping either is a
/// deliberate act that re-runs the matrix against the new upstream.
const MINIFLARE = "npm:miniflare@4.20260721.0";

const fixture = decodeURIComponent(
  new URL("../fixtures/celld/d1-differential.js", import.meta.url).pathname,
);

type Report = Record<string, Record<string, unknown>>;

function freePort(): number {
  const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const port = (listener.addr as Deno.NetAddr).port;
  listener.close();
  return port;
}

/// The matrix under celld: the fixture Worker over a local-script node.
async function celldReport(): Promise<Report> {
  const port = freePort();
  const child = new Deno.Command(binary, {
    env: {
      ...Deno.env.toObject(),
      CELLD_ADDR: `127.0.0.1:${port}`,
      CELLD_DURABILITY: "bucket",
      CELLD_TEST_SCRIPT_PATH: fixture,
      CELLD_TEST_D1_BINDINGS: "DB=differential",
    },
    stdout: "null",
    stderr: "piped",
  }).spawn();
  const stderr = new Response(child.stderr).text();
  const origin = `http://127.0.0.1:${port}`;
  try {
    const deadline = Date.now() + 15_000;
    while (true) {
      try {
        const health = await fetch(`${origin}/__celld/health`);
        // Read the body: an unread body parks the pooled connection, and a
        // later fetch can queue behind it forever.
        await health.text();
        if (health.ok) break;
      } catch {
        // Not listening yet.
      }
      if (Date.now() >= deadline) {
        // Kill first: the stderr promise resolves only when the child's
        // pipe closes, so reading it from a live child waits forever — a
        // template literal in an assert message evaluates its await even
        // when the assertion holds, which is exactly how the first version
        // of this loop hung.
        child.kill("SIGKILL");
        await child.status;
        assert(false, `celld did not start: ${await stderr}`);
      }
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    const response = await fetch(`${origin}/matrix`);
    const body = await response.text();
    assertEquals(response.status, 200, body);
    return JSON.parse(body);
  } finally {
    child.kill("SIGKILL");
    await child.status;
    await stderr;
  }
}

/// The matrix under the oracle: the same Worker module through workerd's D1
/// client and Miniflare's local simulator.
/// Runs as a subprocess whose cwd sits outside the repo, because the repo's
/// deno-managed node_modules refuses workerd's install script and miniflare
/// then hangs waiting for a binary that never arrived; from a bare directory,
/// Deno serves miniflare and workerd from its global cache.
///
/// The repo's deno.lock rides along and the leg runs `--frozen`, because a
/// bare temp dir consults no lockfile at all: only the top-level miniflare
/// specifier was pinned and every run resolved the transitive graph fresh.
async function oracleReport(): Promise<Report> {
  const workdir = await Deno.makeTempDir({ prefix: "celld-d1-oracle-" });
  try {
    await Deno.copyFile(fixture, `${workdir}/matrix-worker.js`);
    await Deno.copyFile(
      decodeURIComponent(new URL("../../deno.lock", import.meta.url).pathname),
      `${workdir}/deno.lock`,
    );
    // A config file makes the temp dir a project root, so `deno run` consults
    // the copied lock. nodeModulesDir stays "none": a node_modules here would
    // re-run workerd's refused install script.
    await Deno.writeTextFile(
      `${workdir}/deno.json`,
      `{"nodeModulesDir": "none"}\n`,
    );
    await Deno.writeTextFile(
      `${workdir}/runner.ts`,
      `import { Miniflare } from "${MINIFLARE}";
       const mf = new Miniflare({
         modules: true,
         script: await Deno.readTextFile(new URL("./matrix-worker.js", import.meta.url)),
         d1Databases: { DB: "differential" },
       });
       const response = await mf.dispatchFetch("http://localhost/matrix");
       console.log(await response.text());
       await mf.dispose();
      `,
    );
    const output = await new Deno.Command("deno", {
      args: ["run", "-A", "--frozen", `${workdir}/runner.ts`],
      cwd: workdir,
      stdout: "piped",
      stderr: "piped",
    }).output();
    const stdout = new TextDecoder().decode(output.stdout);
    assert(
      output.success,
      `the oracle leg failed: ${new TextDecoder().decode(output.stderr)}`,
    );
    return JSON.parse(stdout);
  } finally {
    await Deno.remove(workdir, { recursive: true });
  }
}

/// Cases where celld's answer must equal the oracle's, byte for byte —
/// including exact error messages where a family guarantees its text.
const IDENTICAL = [
  "bind_types",
  "bind_bytes",
  "bind_views",
  "bind_nan",
  "bind_infinity",
  "bind_undefined",
  "bind_object",
  "bind_bigint",
  "bind_function",
  "wrong_binds",
  "blob_shapes",
  "select_1",
  "proto_column",
  "duplicate_join_columns",
  "insert_returning",
  "first_norows",
  "first_missing_column",
  "numbers",
  "insert_meta",
  "ddl_meta",
  "update_where_zero",
  "exec_nosemi",
  "exec_multiline",
  "exec_partial_failure",
  "exec_open_quote",
  "batch",
  "session",
];

/// Cases where only the error family is guaranteed: SQLite's message text
/// reaches the application in both implementations, but upstream decorates it
/// ("Error in line 1: ...", a ": SQLITE_ERROR" suffix) and celld reports
/// SQLite's text alone. wiki/designs/d1.md, decision 5 records the choice.
const FAMILY_ONLY = ["missing_table", "exec_bad_sql"];

/// Divergences celld chose, pinned on both sides so neither can drift
/// unnoticed. Each entry names its reason.
const DIVERGENT: Record<
  string,
  { oracle: unknown; celld: unknown; why: string }
> = {
  // Upstream's exec() splits its input by LINE and counts lines; two
  // statements on one line count as one and both run. celld counts what
  // SQLite executed, because the count is the only receipt exec() returns
  // and a receipt that miscounts is not worth returning.
  exec_sameline: {
    oracle: { ok: { count: 1, rows: 3 } },
    celld: { ok: { count: 2, rows: 3 } },
    why: "exec count is per statement in celld, per input line upstream",
  },
  // Upstream's local D1 runs every statement of a multi-statement prepare()
  // and returns the last result set, so the prefix statements execute before
  // anything validates. celld refuses the input outright: the review named
  // that prefix execution a mutation-before-error hole, and refusing is the
  // only shape that closes it.
  multi_statement_prepare: {
    oracle: {
      ok: { results: [{ b: 2 }] },
    },
    celld: {
      family: "D1_ERROR",
      message: "D1_ERROR: A prepared SQL statement must contain only one statement.",
      hasCause: true,
    },
    why: "celld refuses multi-statement prepare; upstream runs all, returns last",
  },
  // last_row_id and changes are connection-global in SQLite. Upstream
  // reports them on every statement, so a read reports the last write's
  // leftovers; celld zeroes them for a read-only statement (decision 5 on
  // wiki/designs/d1.md). changed_db agrees on both sides.
  read_meta: {
    oracle: { ok: { changed_db: false, zeroed: false } },
    celld: { ok: { changed_db: false, zeroed: true } },
    why: "celld zeroes connection-global meta on reads; upstream reports leftovers",
  },
};

Deno.test("celld's D1 binding answers as workerd's D1 answers", async () => {
  console.error("differential: oracle leg starting");
  const oracle = await oracleReport();
  console.error("differential: oracle leg done; celld leg starting");
  const celld = await celldReport();
  console.error("differential: celld leg done");

  const covered = new Set([...IDENTICAL, ...FAMILY_ONLY, ...Object.keys(DIVERGENT)]);
  // Every case the worker runs must be classified, so adding a matrix case
  // without deciding its compatibility contract is a failure here, not a
  // silently uncompared report.
  for (const name of Object.keys(oracle)) {
    assert(covered.has(name), `matrix case ${name} is not classified`);
  }
  for (const name of covered) {
    assert(name in oracle, `matrix case ${name} missing from the oracle report`);
    assert(name in celld, `matrix case ${name} missing from the celld report`);
  }

  for (const name of IDENTICAL) {
    assertEquals(
      celld[name],
      oracle[name],
      `case ${name}: celld diverges from workerd D1`,
    );
  }
  for (const name of FAMILY_ONLY) {
    assertEquals(
      celld[name].family,
      oracle[name].family,
      `case ${name}: error family diverges`,
    );
    assertEquals(celld[name].hasCause, oracle[name].hasCause, `case ${name}: cause`);
  }
  for (const [name, pinned] of Object.entries(DIVERGENT)) {
    assertEquals(
      prune(celld[name], pinned.celld),
      pinned.celld,
      `case ${name} (celld side): ${pinned.why}`,
    );
    assertEquals(
      prune(oracle[name], pinned.oracle),
      pinned.oracle,
      `case ${name} (oracle side): ${pinned.why}`,
    );
  }
});

/// Keep only the keys the pin mentions, recursively, so a pin can name the
/// fields that diverge without freezing incidental ones (meta.duration).
function prune(actual: unknown, pin: unknown): unknown {
  if (
    typeof pin !== "object" || pin === null || Array.isArray(pin) ||
    typeof actual !== "object" || actual === null || Array.isArray(actual)
  ) {
    return actual;
  }
  const kept: Record<string, unknown> = {};
  for (const key of Object.keys(pin)) {
    kept[key] = prune(
      (actual as Record<string, unknown>)[key],
      (pin as Record<string, unknown>)[key],
    );
  }
  return kept;
}
