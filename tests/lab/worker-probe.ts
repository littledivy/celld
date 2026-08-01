interface Options {
  ingresses: string[];
  expectedVersions: string[];
  profile: "noop" | "cpu";
  durationMs: number;
  concurrency: number;
  iterations: number;
  timeoutMs: number;
  maxTransportFraction: number;
  output: string;
}

interface WorkerReply {
  source: string;
  version: string;
  profile: string;
  seed: number;
  iterations?: number;
  checksum?: number;
}

interface Outcome {
  kind: "ok" | "transport" | "status" | "integrity";
  node: number;
  ingress: string;
  atMs: number;
  latencyMs: number;
  status?: number;
  version?: string;
  detail?: string;
}

export interface OutcomeCounts {
  ok: number;
  transport: number;
  status: number;
  integrity: number;
}

interface IngressStats {
  node: number;
  ingress: string;
  outcomes: OutcomeCounts;
  versions: Record<string, number>;
  firstVersionAt: Record<string, string>;
  lastVersionAt: Record<string, string>;
}

if (import.meta.main) {
  const options = parseOptions(Deno.args);
  const result = await run(options);
  await Deno.writeTextFile(options.output, `${JSON.stringify(result, null, 2)}\n`);
  console.log(JSON.stringify(result));
  if (!result.ok) Deno.exitCode = 3;
}

async function run(options: Options) {
  // Keep response verification O(1) during the timed interval. Recomputing the
  // Worker CPU loop on the driver for every response would benchmark the load
  // generator rather than celld.
  const expectedChecksums = options.profile === "cpu"
    ? Array.from({ length: 64 }, (_, seed) => checksum(seed, options.iterations))
    : [];
  const startedAt = new Date().toISOString();
  const started = performance.now();
  const deadline = started + options.durationMs;
  const latencies: number[] = [];
  const anomalies: Outcome[] = [];
  const counts: OutcomeCounts = { ok: 0, transport: 0, status: 0, integrity: 0 };
  const versions = Object.fromEntries(options.expectedVersions.map((version) => [version, 0]));
  const ingressStats: IngressStats[] = options.ingresses.map((ingress, node) => ({
    node,
    ingress,
    outcomes: { ok: 0, transport: 0, status: 0, integrity: 0 },
    versions: Object.fromEntries(options.expectedVersions.map((version) => [version, 0])),
    firstVersionAt: {},
    lastVersionAt: {},
  }));
  let sequence = 0;

  await Promise.all(
    Array.from({ length: options.concurrency }, async () => {
      while (performance.now() < deadline) {
        const current = sequence++;
        const outcome = await request(options, current, expectedChecksums);
        counts[outcome.kind]++;
        const ingress = ingressStats[outcome.node];
        ingress.outcomes[outcome.kind]++;
        if (outcome.kind === "ok") {
          latencies.push(outcome.latencyMs);
          const version = outcome.version!;
          versions[version]++;
          ingress.versions[version]++;
          const at = new Date(outcome.atMs).toISOString();
          ingress.firstVersionAt[version] ??= at;
          ingress.lastVersionAt[version] = at;
        } else if (anomalies.length < 20) {
          anomalies.push(outcome);
        }
      }
    }),
  );

  const elapsedMs = performance.now() - started;
  const requests = Object.values(counts).reduce((sum, count) => sum + count, 0);
  const failures = requests - counts.ok;
  const ok = probeIsHealthy(counts, requests, options.maxTransportFraction);
  return {
    schema: 1,
    type: "worker_probe_summary",
    ok,
    started_at: startedAt,
    profile: options.profile,
    iterations: options.profile === "cpu" ? options.iterations : 0,
    ingresses: options.ingresses,
    expected_versions: options.expectedVersions,
    max_transport_fraction: options.maxTransportFraction,
    duration_ms: round(elapsedMs),
    concurrency: options.concurrency,
    requests,
    requests_per_second: round(requests * 1000 / elapsedMs),
    failures,
    outcomes: counts,
    versions,
    latency_ms: distribution(latencies),
    per_ingress: ingressStats.map((stats) => ({
      node: stats.node,
      ingress: stats.ingress,
      outcomes: stats.outcomes,
      versions: stats.versions,
      first_version_at: stats.firstVersionAt,
      last_version_at: stats.lastVersionAt,
    })),
    anomaly_examples: anomalies,
  };
}

export function probeIsHealthy(
  counts: OutcomeCounts,
  requests: number,
  maxTransportFraction: number,
): boolean {
  return requests > 0 && counts.status === 0 && counts.integrity === 0 &&
    counts.transport / Math.max(1, requests) <= maxTransportFraction;
}

async function request(
  options: Options,
  sequence: number,
  expectedChecksums: number[],
): Promise<Outcome> {
  const seed = options.profile === "cpu" ? sequence % expectedChecksums.length : sequence >>> 0;
  const node = sequence % options.ingresses.length;
  const ingress = options.ingresses[node];
  const url = new URL(`/worker/${options.profile}`, ingress);
  url.searchParams.set("seed", String(seed));
  if (options.profile === "cpu") {
    url.searchParams.set("iterations", String(options.iterations));
  }
  const started = performance.now();
  const atMs = Date.now();
  try {
    const response = await fetch(url, { signal: AbortSignal.timeout(options.timeoutMs) });
    const latencyMs = performance.now() - started;
    if (!response.ok) {
      return { kind: "status", node, ingress, atMs, latencyMs, status: response.status };
    }
    const value = await response.json() as WorkerReply;
    const expectedChecksum = options.profile === "cpu" ? expectedChecksums[seed] : undefined;
    if (
      value.source !== "worker" || !options.expectedVersions.includes(value.version) ||
      value.profile !== options.profile || value.seed !== seed ||
      (options.profile === "cpu" &&
        (value.iterations !== options.iterations || value.checksum !== expectedChecksum))
    ) {
      return {
        kind: "integrity",
        node,
        ingress,
        atMs,
        latencyMs,
        status: response.status,
        detail: JSON.stringify(value).slice(0, 500),
      };
    }
    return {
      kind: "ok",
      node,
      ingress,
      atMs,
      latencyMs,
      status: response.status,
      version: value.version,
    };
  } catch (error) {
    return {
      kind: "transport",
      node,
      ingress,
      atMs,
      latencyMs: performance.now() - started,
      detail: error instanceof Error ? error.message : String(error),
    };
  }
}

export function checksum(seed: number, iterations: number): number {
  let value = seed >>> 0;
  for (let index = 0; index < iterations; index++) {
    value = Math.imul(value ^ index, 0x9e3779b1) >>> 0;
    value = ((value << 13) | (value >>> 19)) >>> 0;
  }
  return value;
}

function distribution(values: number[]) {
  if (values.length === 0) return null;
  values.sort((left, right) => left - right);
  const percentile = (fraction: number) =>
    values[Math.max(0, Math.ceil(values.length * fraction) - 1)];
  return {
    p50: round(percentile(0.50)),
    p95: round(percentile(0.95)),
    p99: round(percentile(0.99)),
    max: round(values[values.length - 1]),
  };
}

function round(value: number): number {
  return Math.round(value * 1000) / 1000;
}

export function parseOptions(args: string[]): Options {
  const options: Options = {
    ingresses: [],
    expectedVersions: [],
    profile: "noop",
    durationMs: 30_000,
    concurrency: 64,
    iterations: 100_000,
    timeoutMs: 10_000,
    maxTransportFraction: 0,
    output: "worker-probe.json",
  };
  for (let index = 0; index < args.length; index++) {
    const flag = args[index];
    const value = () => {
      const next = args[++index];
      if (next === undefined) throw new Error(`${flag} requires a value`);
      return next;
    };
    switch (flag) {
      case "--ingress":
        options.ingresses.push(new URL(value()).toString());
        break;
      case "--expected-version": {
        const version = value();
        if (!/^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/.test(version)) {
          throw new Error("--expected-version has an invalid value");
        }
        options.expectedVersions.push(version);
        break;
      }
      case "--profile": {
        const profile = value();
        if (profile !== "noop" && profile !== "cpu") {
          throw new Error("--profile must be noop or cpu");
        }
        options.profile = profile;
        break;
      }
      case "--duration-seconds":
        options.durationMs = positiveInteger(value(), flag) * 1_000;
        break;
      case "--concurrency":
        options.concurrency = positiveInteger(value(), flag);
        break;
      case "--iterations":
        options.iterations = positiveInteger(value(), flag);
        break;
      case "--timeout-ms":
        options.timeoutMs = positiveInteger(value(), flag);
        break;
      case "--max-transport-fraction":
        options.maxTransportFraction = fraction(value(), flag);
        break;
      case "--output":
        options.output = value();
        break;
      default:
        throw new Error(`unknown option: ${flag}`);
    }
  }
  if (options.ingresses.length === 0) throw new Error("at least one --ingress is required");
  if (options.expectedVersions.length === 0) options.expectedVersions.push("baseline");
  options.expectedVersions = [...new Set(options.expectedVersions)];
  if (options.concurrency > 4096) throw new Error("--concurrency must be <= 4096");
  if (options.iterations > 10_000_000) throw new Error("--iterations must be <= 10000000");
  return options;
}

function fraction(raw: string, flag: string): number {
  const value = Number(raw);
  if (!Number.isFinite(value) || value < 0 || value > 1) {
    throw new Error(`${flag} must be a number from 0 through 1`);
  }
  return value;
}

function positiveInteger(raw: string, flag: string): number {
  const value = Number(raw);
  if (!Number.isSafeInteger(value) || value <= 0) {
    throw new Error(`${flag} must be a positive integer`);
  }
  return value;
}
