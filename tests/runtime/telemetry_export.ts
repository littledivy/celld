// Integration tests for both telemetry exports, against real consumers:
//
//  - the Parquet leg: celld writes telemetry into the S3 fixture, the
//    exact exported bytes are laid out on disk, and a real DuckDB runs
//    the documented bootstrap over them — views, the slowest-requests
//    query, and the (trace_id, span_id) logs-to-traces join. This gates
//    the schema and file format, hermetically; the S3-transport side
//    (httpfs against minio) is a manual check recorded in
//    wiki/designs/otel.md.
//  - the collector leg: a real, pinned otelcol receives the OTLP/HTTP
//    protobuf export and its debug exporter's decoded output is
//    asserted — no unmarshal errors, the caller's trace id adopted, the
//    caller's span as the SERVER span's parent, the console line's body.
//    This gates the hand-rolled protobuf encoding against the actual
//    OpenTelemetry decoder, not against our own reader.
//
// Both consumers are external binaries: taken from PATH when present,
// otherwise downloaded once, pinned, into tests/.cache/tools.

import { S3Fixture } from "./s3_fixture.ts";

const binary = Deno.args[0];
if (!binary) {
  throw new Error("usage: telemetry_export.ts /path/to/celld");
}

const runtimeRoot = decodeURIComponent(new URL(".", import.meta.url).pathname).replace(/\/$/, "");
const toolCache = `${runtimeRoot}/../.cache/tools`;

const DUCKDB_VERSION = "1.5.5";
const OTELCOL_VERSION = "0.158.0";

// A throw, not Deno.exit: exit skips the legs' finally blocks, and every
// failed leg then leaks its celld and otelcol until they load the machine
// enough to fail the next run's deadlines too.
function fail(message: string): never {
  throw new Error(`telemetry-export: ${message}`);
}

async function inPath(name: string): Promise<string | null> {
  try {
    const found = new Deno.Command("which", { args: [name], stdout: "piped" });
    const { success, stdout } = await found.output();
    if (!success) return null;
    const path = new TextDecoder().decode(stdout).trim();
    return path.length > 0 ? path : null;
  } catch {
    return null;
  }
}

async function download(url: string, to: string): Promise<void> {
  const response = await fetch(url);
  if (!response.ok) fail(`download failed (${response.status}): ${url}`);
  await Deno.mkdir(to.slice(0, to.lastIndexOf("/")), { recursive: true });
  const file = await Deno.open(to, { create: true, write: true, truncate: true });
  await response.body!.pipeTo(file.writable);
}

/// duckdb: PATH, else the pinned CLI zip for this platform.
async function duckdb(): Promise<string> {
  const onPath = await inPath("duckdb");
  if (onPath) return onPath;
  const cached = `${toolCache}/duckdb-${DUCKDB_VERSION}/duckdb`;
  try {
    await Deno.stat(cached);
    return cached;
  } catch { /* download below */ }
  const asset = Deno.build.os === "darwin"
    ? "duckdb_cli-osx-universal.zip"
    : `duckdb_cli-linux-${Deno.build.arch === "aarch64" ? "arm64" : "amd64"}.zip`;
  const zip = `${toolCache}/duckdb-${DUCKDB_VERSION}/cli.zip`;
  console.error(`telemetry-export: downloading duckdb ${DUCKDB_VERSION}`);
  await download(
    `https://github.com/duckdb/duckdb/releases/download/v${DUCKDB_VERSION}/${asset}`,
    zip,
  );
  const unzip = new Deno.Command("unzip", {
    args: ["-o", zip, "-d", `${toolCache}/duckdb-${DUCKDB_VERSION}`],
    stdout: "null",
  });
  if (!(await unzip.output()).success) fail("unzip duckdb failed");
  await Deno.chmod(cached, 0o755);
  return cached;
}

/// otelcol: PATH, else the pinned core-distribution tarball.
async function otelcol(): Promise<string> {
  const onPath = await inPath("otelcol");
  if (onPath) return onPath;
  const cached = `${toolCache}/otelcol-${OTELCOL_VERSION}/otelcol`;
  try {
    await Deno.stat(cached);
    return cached;
  } catch { /* download below */ }
  const os = Deno.build.os === "darwin" ? "darwin" : "linux";
  const arch = Deno.build.arch === "aarch64" ? "arm64" : "amd64";
  const tgz = `${toolCache}/otelcol-${OTELCOL_VERSION}/otelcol.tgz`;
  console.error(`telemetry-export: downloading otelcol ${OTELCOL_VERSION}`);
  await download(
    `https://github.com/open-telemetry/opentelemetry-collector-releases/releases/download/v${OTELCOL_VERSION}/otelcol_${OTELCOL_VERSION}_${os}_${arch}.tar.gz`,
    tgz,
  );
  const untar = new Deno.Command("tar", {
    args: ["-xzf", tgz, "-C", `${toolCache}/otelcol-${OTELCOL_VERSION}`, "otelcol"],
    stdout: "null",
  });
  if (!(await untar.output()).success) fail("untar otelcol failed");
  return cached;
}

function freePort(): number {
  const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const port = (listener.addr as Deno.NetAddr).port;
  listener.close();
  return port;
}

async function startCelld(
  env: Record<string, string>,
): Promise<{ child: Deno.ChildProcess; origin: string; internalOrigin: string }> {
  const port = freePort();
  let internalPort = freePort();
  while (internalPort === port) internalPort = freePort();
  const child = new Deno.Command(binary, {
    env: {
      ...Deno.env.toObject(),
      CELLD_ADDR: `127.0.0.1:${port}`,
      CELLD_INTERNAL_ADDR: `127.0.0.1:${internalPort}`,
      ...env,
    },
    stdout: "null",
    stderr: "piped",
  }).spawn();
  const origin = `http://127.0.0.1:${port}`;
  const internalOrigin = `http://127.0.0.1:${internalPort}`;
  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline) {
    try {
      if ((await fetch(`${origin}/__celld/health`)).ok) {
        return { child, origin, internalOrigin };
      }
    } catch { /* still starting */ }
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  try {
    child.kill("SIGKILL");
  } catch { /* already exited */ }
  const stderr = await new Response(child.stderr).text();
  fail(`celld did not become ready: ${stderr}`);
}

async function stopCelld(child: Deno.ChildProcess, internalOrigin: string): Promise<void> {
  await fetch(`${internalOrigin}/shutdown`, { method: "POST" }).catch(() => {});
  await child.status;
  await child.stderr.cancel();
}

const CALLER_TRACE = "abadc0de".repeat(4);
const CALLER_SPAN = "1234567890abcdef";

const SCRIPT = `export class Probe {
  async fetch(request) {
    if (new URL(request.url).pathname === "/do-throw") {
      throw new Error("export-test-boom");
    }
    console.log("export-test-do-log");
    return new Response("from-do");
  }
}
export default {
  async fetch(request, env) {
    const path = new URL(request.url).pathname;
    if (path === "/do" || path === "/do-throw") {
      return env.PROBE.get(env.PROBE.idFromName("q")).fetch(request);
    }
    console.log("export-test-worker-log");
    await fetch("OUTBOUND_URL").catch(() => {});
    return new Response("ok");
  }
};`;

/// Drive the same traffic through both legs: plain requests, one DO
/// call, and one request carrying a caller's traceparent.
async function drive(origin: string): Promise<void> {
  for (let i = 0; i < 5; i++) {
    await (await fetch(`${origin}/`)).text();
  }
  await (await fetch(`${origin}/do`)).text();
  await fetch(`${origin}/do-throw`).then((r) => r.text()).catch(() => {});
  await (await fetch(`${origin}/`, {
    headers: { traceparent: `00-${CALLER_TRACE}-${CALLER_SPAN}-01` },
  })).text();
}

async function parquetLeg(duckdbBin: string): Promise<void> {
  const s3 = new S3Fixture();
  const work = await Deno.makeTempDir({ prefix: "telemetry-export-parquet-" });
  await Deno.writeTextFile(
    `${work}/app.js`,
    SCRIPT.replace("OUTBOUND_URL", `${s3.origin()}/export-test-probe`),
  );
  const { child, origin, internalOrigin } = await startCelld({
    // The fixture serves exactly one bucket, by this name.
    CELLD_TEST_BUCKET: "managed-test",
    CELLD_NODE: "export-node",
    S3_ENDPOINT: s3.origin(),
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
    AWS_MAX_ATTEMPTS: "1",
    CELLD_TEST_SCRIPT_PATH: `${work}/app.js`,
    CELLD_TEST_DO_CLASSES: "Probe",
    CELLD_TEST_DO_BINDINGS: "PROBE=Probe",
    CELLD_TEST_DATA_DIR: `${work}/data`,
    CELLD_OTEL: "1",
    CELLD_OTEL_FLUSH_MS: "100",
  });
  try {
    await drive(origin);
    const deadline = Date.now() + 5_000;
    const keys = () =>
      [...s3.objects.keys()].filter((key) =>
        key.startsWith("telemetry/") && key.endsWith(".parquet")
      );
    // Spans land across several flushes; Parquet footer statistics show
    // string values in the clear, so wait until the last request's
    // markers are present before snapshotting the bucket.
    const decoder = new TextDecoder();
    const bytesUnder = (prefix: string) =>
      keys().filter((key) => key.startsWith(prefix))
        .map((key) => decoder.decode(s3.objects.get(key)!.body)).join("");
    while (Date.now() < deadline) {
      const traces = bytesUnder("telemetry/traces/");
      const logs = bytesUnder("telemetry/logs/");
      if (
        traces.includes("celld.cell_fetch") &&
        traces.includes("export-test-boom") &&
        traces.includes(CALLER_TRACE) &&
        logs.includes("export-test-do-log")
      ) break;
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    // Lay the exported bytes out exactly as they sit in the bucket, and
    // point the documented bootstrap at them.
    for (const key of keys()) {
      const path = `${work}/bucket/${key}`;
      await Deno.mkdir(path.slice(0, path.lastIndexOf("/")), { recursive: true });
      await Deno.writeFile(path, s3.objects.get(key)!.body);
    }
    const sql = `
CREATE VIEW traces AS SELECT * FROM
  read_parquet('${work}/bucket/telemetry/traces/*/*/*/*/*/*.parquet');
CREATE VIEW logs AS SELECT * FROM
  read_parquet('${work}/bucket/telemetry/logs/*/*/*/*/*/*.parquet');
SELECT name, count(*) AS n FROM traces GROUP BY 1 ORDER BY 1;
SELECT l.body, t.name FROM logs l
  JOIN traces t ON l.trace_id = t.trace_id AND l.span_id = t.span_id
  ORDER BY 1, 2;
SELECT count(*) AS adopted FROM traces WHERE trace_id = '${CALLER_TRACE}';
SELECT count(*) AS outbound FROM traces
  WHERE name = 'fetch' AND url LIKE '%export-test-probe%' AND http_status IS NOT NULL;
SELECT count(*) AS errored FROM traces
  WHERE name = 'celld.cell_fetch' AND ok = false AND error LIKE '%export-test-boom%';
`;
    const query = new Deno.Command(duckdbBin, {
      args: ["-json", "-c", sql],
      stdout: "piped",
      stderr: "piped",
    });
    const result = await query.output();
    const stdout = new TextDecoder().decode(result.stdout);
    if (!result.success) {
      fail(`duckdb failed: ${new TextDecoder().decode(result.stderr)}`);
    }
    // -json prints one array per statement, pretty-printed across
    // lines; arrays are separated by a newline before the next bracket.
    const rows = stdout.trim().split(/\n(?=\[)/).map((chunk) => {
      try {
        return JSON.parse(chunk);
      } catch {
        fail(`unparseable duckdb output:\n${stdout}`);
      }
    });
    const [byName, joined, adopted, outbound, errored] = rows;
    const names = byName.map((row: { name: string }) => row.name);
    for (const required of ["celld.fetch", "celld.cell_fetch", "fetch"]) {
      if (!names.includes(required)) fail(`missing span name ${required}: ${names}`);
    }
    const bodies = joined.map((row: { body: string; name: string }) => `${row.body}@${row.name}`);
    if (!bodies.includes("export-test-worker-log@celld.fetch")) {
      fail(`worker log did not join its span: ${bodies}`);
    }
    if (!bodies.includes("export-test-do-log@celld.cell_fetch")) {
      fail(`DO log did not join its span: ${bodies}`);
    }
    if (Number(adopted[0].adopted) < 1) fail("the caller's trace id was not adopted");
    if (Number(outbound[0].outbound) < 1) fail("no outbound fetch span with url and status");
    if (Number(errored[0].errored) < 1) {
      fail("uncaught exception was not captured in span.error");
    }
    console.error("telemetry-export: parquet leg passed (duckdb read both signals)");
  } finally {
    await stopCelld(child, internalOrigin);
    await s3.server.shutdown();
    await Deno.remove(work, { recursive: true });
  }
}

async function collectorLeg(otelcolBin: string): Promise<void> {
  const work = await Deno.makeTempDir({ prefix: "telemetry-export-otlp-" });
  const otlpPort = freePort();
  await Deno.writeTextFile(
    `${work}/otelcol.yaml`,
    `receivers:
  otlp:
    protocols:
      http:
        endpoint: 127.0.0.1:${otlpPort}
exporters:
  debug:
    verbosity: detailed
service:
  pipelines:
    traces: { receivers: [otlp], exporters: [debug] }
    logs: { receivers: [otlp], exporters: [debug] }
  telemetry:
    metrics: { level: none }
`,
  );
  const collector = new Deno.Command(otelcolBin, {
    args: ["--config", `${work}/otelcol.yaml`],
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  // The collector's logger — and with it the debug exporter's decoded
  // output — writes to stderr; accumulate both streams in memory.
  let collected = "";
  const streamDecoder = new TextDecoder();
  const collect = async (stream: ReadableStream<Uint8Array>) => {
    for await (const chunk of stream) collected += streamDecoder.decode(chunk);
  };
  const logPump = Promise.allSettled([
    collect(collector.stdout),
    collect(collector.stderr),
  ]);
  await Deno.writeTextFile(`${work}/app.js`, SCRIPT.replace("OUTBOUND_URL", "http://127.0.0.1:9/"));
  const { child, origin, internalOrigin } = await startCelld({
    CELLD_TEST_SCRIPT_PATH: `${work}/app.js`,
    CELLD_TEST_DO_CLASSES: "Probe",
    CELLD_TEST_DO_BINDINGS: "PROBE=Probe",
    CELLD_TEST_DATA_DIR: `${work}/data`,
    CELLD_OTEL: "1",
    CELLD_OTEL_SINK: "otlp",
    CELLD_OTEL_FLUSH_MS: "100",
    OTEL_EXPORTER_OTLP_ENDPOINT: `http://127.0.0.1:${otlpPort}`,
    OTEL_SERVICE_NAME: "celld-export-test",
  });
  try {
    // Wait for the collector to actually accept connections before driving:
    // celld sheds telemetry it cannot deliver, so spans flushed against an
    // unbound port are gone forever, not late. A fixed sleep missed exactly
    // that under load.
    const bindDeadline = Date.now() + 10_000;
    while (true) {
      try {
        const probe = await Deno.connect({ hostname: "127.0.0.1", port: otlpPort });
        probe.close();
        break;
      } catch {
        if (Date.now() > bindDeadline) fail("otelcol never bound its OTLP port");
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
    }
    await drive(origin);
    const deadline = Date.now() + 10_000;
    let text = "";
    while (Date.now() < deadline) {
      text = collected;
      if (
        text.includes(CALLER_TRACE) &&
        text.includes("export-test-worker-log") &&
        text.includes("export-test-do-log")
      ) break;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    if (/unmarshal|failed to decode/i.test(text)) fail("the collector reported decode errors");
    // The collector's own decoder must show the adopted trace, the
    // caller's span as the parent, the service, and both log bodies.
    for (
      const marker of [
        `Trace ID       : ${CALLER_TRACE}`,
        `Parent ID      : ${CALLER_SPAN}`,
        "Name           : celld.fetch",
        "Name           : celld.cell_fetch",
        "service.name: Str(celld-export-test)",
        "Body: Str(export-test-worker-log)",
        "Body: Str(export-test-do-log)",
      ]
    ) {
      if (!text.includes(marker)) fail(`collector output is missing: ${marker}`);
    }
    console.error("telemetry-export: collector leg passed (otelcol decoded both signals)");
  } finally {
    await stopCelld(child, internalOrigin);
    collector.kill("SIGTERM");
    await collector.status;
    await logPump;
    await Deno.remove(work, { recursive: true });
  }
}

await parquetLeg(await duckdb());
await collectorLeg(await otelcol());
console.error("telemetry-export: both legs passed");
