export type AssetVersion = "A" | "B";

export interface ExpectedAsset {
  path: string;
  body: Uint8Array;
  contentType: string | null;
}

interface PreparedAsset extends ExpectedAsset {
  sha256: string;
}

interface RequestResult {
  node: number;
  path: string;
  elapsedMs: number;
  bytes: number;
  status: number;
  outcome: "ok" | "transport" | "status" | "integrity";
  version: AssetVersion | null;
  detail?: string;
  atMs: number;
}

interface Distribution {
  count: number;
  p50_ms: number | null;
  p95_ms: number | null;
  p99_ms: number | null;
  max_ms: number | null;
}

const encoder = new TextEncoder();

export function expectedAssets(version: AssetVersion): ExpectedAsset[] {
  const color = version === "A" ? "2457ff" : "dc2f55";
  const page = `<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="celld-asset-version" content="${version}">
<link rel="stylesheet" href="/assets/site.css">
<main>celld release lab asset version ${version}</main>
<script type="module" src="/assets/app.js"></script>
</html>
`;
  const script = `export const assetVersion = "${version}";
document.querySelector("main").dataset.assetVersion = assetVersion;
`;
  const style = `:root { color-scheme: light dark; --release-lab-accent: #${color}; }
main { color: var(--release-lab-accent); }
`;
  return [
    { path: "/", body: encoder.encode(page), contentType: "text/html; charset=utf-8" },
    {
      path: "/assets/app.js",
      body: encoder.encode(script),
      contentType: "text/javascript; charset=utf-8",
    },
    {
      path: "/assets/site.css",
      body: encoder.encode(style),
      contentType: "text/css; charset=utf-8",
    },
    {
      path: "/assets/large.bin",
      body: new Uint8Array(1024 * 1024).fill(version.charCodeAt(0)),
      contentType: null,
    },
  ];
}

async function prepareExpected(): Promise<Record<AssetVersion, Map<string, PreparedAsset>>> {
  const prepared = {} as Record<AssetVersion, Map<string, PreparedAsset>>;
  for (const version of ["A", "B"] as const) {
    const entries = await Promise.all(
      expectedAssets(version).map(async (asset) => ({
        ...asset,
        sha256: await sha256(asset.body),
      })),
    );
    prepared[version] = new Map(entries.map((asset) => [asset.path, asset]));
  }
  return prepared;
}

async function sha256(body: Uint8Array): Promise<string> {
  const view = body.buffer instanceof ArrayBuffer
    ? body as Uint8Array<ArrayBuffer>
    : new Uint8Array(body);
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", view));
  return [...digest].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

async function requestAsset(
  ingress: string,
  node: number,
  path: string,
  expected: Record<AssetVersion, Map<string, PreparedAsset>>,
  acceptedVersions: readonly AssetVersion[],
  timeoutMs: number,
): Promise<RequestResult> {
  const started = performance.now();
  const atMs = Date.now();
  let response: Response;
  try {
    response = await fetch(new URL(path, ingress), {
      signal: AbortSignal.timeout(timeoutMs),
    });
  } catch (error) {
    return {
      node,
      path,
      elapsedMs: performance.now() - started,
      bytes: 0,
      status: 0,
      outcome: "transport",
      version: null,
      detail: error instanceof Error ? error.message : String(error),
      atMs,
    };
  }
  if (response.status !== 200) {
    await response.body?.cancel();
    return {
      node,
      path,
      elapsedMs: performance.now() - started,
      bytes: 0,
      status: response.status,
      outcome: "status",
      version: null,
      detail: `HTTP ${response.status}`,
      atMs,
    };
  }

  let body: Uint8Array;
  try {
    body = new Uint8Array(await response.arrayBuffer());
  } catch (error) {
    return {
      node,
      path,
      elapsedMs: performance.now() - started,
      bytes: 0,
      status: response.status,
      outcome: "transport",
      version: null,
      detail: `response body interrupted: ${
        error instanceof Error ? error.message : String(error)
      }`,
      atMs,
    };
  }
  const digest = await sha256(body);
  const matches = acceptedVersions.filter((version) =>
    expected[version].get(path)?.sha256 === digest
  );
  const version = matches.length === 1 ? matches[0] : null;
  const asset = version ? expected[version].get(path)! : null;
  const headerVersion = response.headers.get("x-celld-asset-version");
  const etag = response.headers.get("etag");
  const contentLength = response.headers.get("content-length");
  const contentType = response.headers.get("content-type");
  const cacheControl = response.headers.get("cache-control");
  const expectedCache = path === "/" ? "no-cache" : "public, max-age=31536000, immutable";
  const failures = [
    !asset && `unknown body sha256=${digest}`,
    asset && headerVersion !== version &&
    `header version=${JSON.stringify(headerVersion)} body version=${version}`,
    asset && etag !== `"${asset.sha256}"` &&
    `etag=${JSON.stringify(etag)} expected="${asset.sha256}"`,
    asset && contentLength !== String(asset.body.byteLength) &&
    `content-length=${JSON.stringify(contentLength)} expected=${asset.body.byteLength}`,
    asset && contentType !== asset.contentType &&
    `content-type=${JSON.stringify(contentType)} expected=${JSON.stringify(asset.contentType)}`,
    asset && cacheControl !== expectedCache &&
    `cache-control=${JSON.stringify(cacheControl)} expected=${JSON.stringify(expectedCache)}`,
  ].filter((failure): failure is string => Boolean(failure));
  return {
    node,
    path,
    elapsedMs: performance.now() - started,
    bytes: body.byteLength,
    status: response.status,
    outcome: failures.length === 0 ? "ok" : "integrity",
    version,
    detail: failures.length ? failures.join("; ") : undefined,
    atMs,
  };
}

async function protocolSmoke(
  ingress: string,
  expected: Record<AssetVersion, Map<string, PreparedAsset>>,
  version: AssetVersion,
  timeoutMs: number,
): Promise<Array<Record<string, unknown>>> {
  const results: Array<Record<string, unknown>> = [];
  const script = expected[version].get("/assets/app.js")!;
  const conditional = await fetch(new URL("/assets/app.js", ingress), {
    headers: { "If-None-Match": `"${script.sha256}"` },
    signal: AbortSignal.timeout(timeoutMs),
  });
  results.push({
    check: "conditional",
    ok: conditional.status === 304 && (await conditional.arrayBuffer()).byteLength === 0,
    status: conditional.status,
  });

  const range = await fetch(new URL("/assets/large.bin", ingress), {
    headers: { Range: "bytes=0-1023" },
    signal: AbortSignal.timeout(timeoutMs),
  });
  const rangeBody = new Uint8Array(await range.arrayBuffer());
  results.push({
    check: "range",
    ok: range.status === 206 &&
      range.headers.get("content-range") === "bytes 0-1023/1048576" &&
      rangeBody.byteLength === 1024 &&
      rangeBody.every((byte) => byte === version.charCodeAt(0)),
    status: range.status,
    content_range: range.headers.get("content-range"),
    bytes: rangeBody.byteLength,
  });

  const redirect = await fetch(new URL("/legacy-app", ingress), {
    redirect: "manual",
    signal: AbortSignal.timeout(timeoutMs),
  });
  results.push({
    check: "redirect",
    ok: redirect.status === 302 &&
      redirect.headers.get("location") === "/assets/app.js",
    status: redirect.status,
    location: redirect.headers.get("location"),
  });
  return results;
}

function distribution(values: number[]): Distribution {
  if (values.length === 0) {
    return { count: 0, p50_ms: null, p95_ms: null, p99_ms: null, max_ms: null };
  }
  values.sort((left, right) => left - right);
  const percentile = (fraction: number) =>
    values[Math.min(values.length - 1, Math.ceil(values.length * fraction) - 1)];
  return {
    count: values.length,
    p50_ms: round(percentile(0.5)),
    p95_ms: round(percentile(0.95)),
    p99_ms: round(percentile(0.99)),
    max_ms: round(values.at(-1)!),
  };
}

function round(value: number): number {
  return Math.round(value * 1000) / 1000;
}

function summarize(
  results: RequestResult[],
  elapsedMs: number,
): Record<string, unknown> {
  const outcomes = Object.fromEntries(
    ["ok", "transport", "status", "integrity"].map((outcome) => [
      outcome,
      results.filter((result) => result.outcome === outcome).length,
    ]),
  );
  const successes = results.filter((result) => result.outcome === "ok");
  const status = Object.fromEntries(
    [...new Set(results.map((result) => result.status))].sort((a, b) => a - b)
      .map((code) => [String(code), results.filter((result) => result.status === code).length]),
  );
  const versions = Object.fromEntries(
    ["A", "B"].map((version) => [
      version,
      successes.filter((result) => result.version === version).length,
    ]),
  );
  return {
    elapsed_ms: round(elapsedMs),
    requests: results.length,
    requests_per_second: round(results.length * 1000 / elapsedMs),
    successful_bytes: successes.reduce((sum, result) => sum + result.bytes, 0),
    successful_bytes_per_second: round(
      successes.reduce((sum, result) => sum + result.bytes, 0) * 1000 / elapsedMs,
    ),
    outcomes,
    status,
    versions,
    latency: distribution(successes.map((result) => result.elapsedMs)),
    anomaly_examples: results
      .filter((result) => result.outcome !== "ok")
      .slice(0, 20),
  };
}

async function runConcurrent(
  ingresses: string[],
  paths: string[],
  expected: Record<AssetVersion, Map<string, PreparedAsset>>,
  acceptedVersions: readonly AssetVersion[],
  durationMs: number,
  concurrency: number,
  timeoutMs: number,
): Promise<{ results: RequestResult[]; elapsedMs: number }> {
  const results: RequestResult[] = [];
  const started = performance.now();
  const deadline = started + durationMs;
  let sequence = 0;
  await Promise.all(
    Array.from({ length: concurrency }, async () => {
      while (performance.now() < deadline) {
        const current = sequence++;
        const node = current % ingresses.length;
        const path = paths[Math.floor(current / ingresses.length) % paths.length];
        results.push(
          await requestAsset(
            ingresses[node],
            node,
            path,
            expected,
            acceptedVersions,
            timeoutMs,
          ),
        );
      }
    }),
  );
  return { results, elapsedMs: performance.now() - started };
}

async function steady(
  ingresses: string[],
  version: AssetVersion,
  expected: Record<AssetVersion, Map<string, PreparedAsset>>,
  durationMs: number,
  concurrency: number,
  timeoutMs: number,
): Promise<Record<string, unknown>> {
  const paths = [...expected[version].keys()];
  const cold: RequestResult[] = [];
  for (let node = 0; node < ingresses.length; node++) {
    for (const path of paths) {
      cold.push(
        await requestAsset(ingresses[node], node, path, expected, [version], timeoutMs),
      );
    }
  }
  // One independent warm request ensures each body is in every node's local
  // cache before the throughput intervals begin.
  const warm = await Promise.all(
    ingresses.flatMap((ingress, node) =>
      paths.map((path) => requestAsset(ingress, node, path, expected, [version], timeoutMs))
    ),
  );
  const protocol = await protocolSmoke(ingresses[0], expected, version, timeoutMs);
  const throughput: Record<string, unknown> = {};
  for (const path of paths) {
    const run = await runConcurrent(
      ingresses,
      [path],
      expected,
      [version],
      durationMs,
      concurrency,
      timeoutMs,
    );
    throughput[path] = summarize(run.results, run.elapsedMs);
  }
  return {
    schema: 1,
    mode: "steady",
    version,
    started_at: new Date().toISOString(),
    ingresses,
    duration_ms_per_asset: durationMs,
    concurrency,
    cold: summarize(cold, cold.reduce((sum, result) => sum + result.elapsedMs, 0)),
    cold_requests: cold,
    warmup: summarize(warm, warm.reduce((sum, result) => sum + result.elapsedMs, 0)),
    protocol,
    throughput,
  };
}

async function cutover(
  ingresses: string[],
  expected: Record<AssetVersion, Map<string, PreparedAsset>>,
  durationMs: number,
  concurrency: number,
  timeoutMs: number,
): Promise<Record<string, unknown>> {
  const paths = [...expected.A.keys()];
  const run = await runConcurrent(
    ingresses,
    paths,
    expected,
    ["A", "B"],
    durationMs,
    concurrency,
    timeoutMs,
  );
  const nodes = ingresses.map((ingress, node) => {
    const nodeResults = run.results.filter((result) => result.node === node);
    const a = nodeResults.filter((result) => result.outcome === "ok" && result.version === "A");
    const b = nodeResults.filter((result) => result.outcome === "ok" && result.version === "B");
    return {
      node,
      ingress,
      summary: summarize(nodeResults, run.elapsedMs),
      first_a_at: a.length
        ? new Date(a.reduce((value, result) => Math.min(value, result.atMs), Infinity))
          .toISOString()
        : null,
      last_a_at: a.length
        ? new Date(a.reduce((value, result) => Math.max(value, result.atMs), -Infinity))
          .toISOString()
        : null,
      first_b_at: b.length
        ? new Date(b.reduce((value, result) => Math.min(value, result.atMs), Infinity))
          .toISOString()
        : null,
      last_b_at: b.length
        ? new Date(b.reduce((value, result) => Math.max(value, result.atMs), -Infinity))
          .toISOString()
        : null,
    };
  });
  return {
    schema: 1,
    mode: "cutover",
    started_at: new Date(Date.now() - run.elapsedMs).toISOString(),
    completed_at: new Date().toISOString(),
    ingresses,
    duration_ms: durationMs,
    concurrency,
    summary: summarize(run.results, run.elapsedMs),
    nodes,
  };
}

function hasGateFailure(result: Record<string, unknown>): boolean {
  const summaries = result.mode === "steady"
    ? [
      result.cold as Record<string, unknown>,
      result.warmup as Record<string, unknown>,
      ...Object.values(result.throughput as Record<string, Record<string, unknown>>),
    ]
    : [result.summary as Record<string, unknown>];
  const summaryFailure = summaries.some((summary) => {
    const outcomes = summary.outcomes as Record<string, number>;
    const status = summary.status as Record<string, number>;
    const requests = summary.requests as number;
    return outcomes.integrity > 0 || outcomes.status > 0 ||
      outcomes.transport / Math.max(1, requests) > 0.10 ||
      Number(status["404"] ?? 0) > 0;
  });
  const protocolFailure = result.mode === "steady" &&
    (result.protocol as Array<{ ok: boolean }>).some((check) => !check.ok);
  return summaryFailure || protocolFailure;
}

async function main(): Promise<void> {
  const args = parseOptions(Deno.args);
  const mode = args.mode;
  const ingresses = args.ingresses.map((value) => value.endsWith("/") ? value : `${value}/`);
  const durationMs = args.durationSeconds * 1000;
  const concurrency = args.concurrency;
  const timeoutMs = args.requestTimeoutMs;
  const output = args.output;
  if (
    !["steady", "cutover"].includes(mode) || ingresses.length === 0 ||
    !Number.isFinite(durationMs) || durationMs <= 0 ||
    !Number.isInteger(concurrency) || concurrency <= 0 ||
    !Number.isFinite(timeoutMs) || timeoutMs <= 0 || !output
  ) {
    throw new Error(
      "usage: asset-probe.ts --mode steady|cutover --ingress URL [...] " +
        "--output FILE [--expected-version A|B] [--duration-seconds N] [--concurrency N]",
    );
  }
  const expected = await prepareExpected();
  let result: Record<string, unknown>;
  if (mode === "steady") {
    const version = args.expectedVersion as AssetVersion;
    if (!["A", "B"].includes(version)) {
      throw new Error("steady mode requires --expected-version A|B");
    }
    result = await steady(ingresses, version, expected, durationMs, concurrency, timeoutMs);
  } else {
    result = await cutover(ingresses, expected, durationMs, concurrency, timeoutMs);
  }
  await Deno.writeTextFile(output, `${JSON.stringify(result, null, 2)}\n`);
  console.log(JSON.stringify({
    mode: result.mode,
    output,
    gate_failure: hasGateFailure(result),
    summary: result.mode === "steady" ? result.throughput : result.summary,
  }));
  if (hasGateFailure(result)) Deno.exit(1);
}

interface ProbeOptions {
  mode: string;
  ingresses: string[];
  expectedVersion: string;
  output: string;
  durationSeconds: number;
  concurrency: number;
  requestTimeoutMs: number;
}

function parseOptions(arguments_: string[]): ProbeOptions {
  const options: ProbeOptions = {
    mode: "steady",
    ingresses: [],
    expectedVersion: "",
    output: "",
    durationSeconds: 15,
    concurrency: 64,
    requestTimeoutMs: 10_000,
  };
  for (let index = 0; index < arguments_.length; index++) {
    const argument = arguments_[index];
    const value = () => {
      const next = arguments_[++index];
      if (next === undefined) throw new Error(`${argument} requires a value`);
      return next;
    };
    switch (argument) {
      case "--mode":
        options.mode = value();
        break;
      case "--ingress":
        options.ingresses.push(value());
        break;
      case "--expected-version":
        options.expectedVersion = value();
        break;
      case "--output":
        options.output = value();
        break;
      case "--duration-seconds":
        options.durationSeconds = Number(value());
        break;
      case "--concurrency":
        options.concurrency = Number(value());
        break;
      case "--request-timeout-ms":
        options.requestTimeoutMs = Number(value());
        break;
      default:
        throw new Error(`unknown argument: ${argument}`);
    }
  }
  return options;
}

if (import.meta.main) {
  await main();
}
