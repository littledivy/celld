interface Options {
  ingresses: string[];
  cell: string;
  expectedVersion: "A" | "B";
  expectedCreatedBy: "A";
  requests: number;
  concurrency: number;
  timeoutMs: number;
  output?: string;
}

interface Reply {
  source: string;
  version: string;
  created_by: string;
  count: number;
}

if (import.meta.main) {
  const options = parseOptions(Deno.args);
  const startedAt = new Date().toISOString();
  const started = performance.now();
  const latencies: number[] = [];
  let sequence = 0;
  const request = async (ingress: string): Promise<Reply> => {
    const url = new URL(`/${options.cell}`, ingress);
    const requestStarted = performance.now();
    const response = await fetch(url, { signal: AbortSignal.timeout(options.timeoutMs) });
    const body = await response.text();
    latencies.push(performance.now() - requestStarted);
    if (!response.ok) throw new Error(`${response.status} from ${url}: ${body.slice(0, 300)}`);
    let value: Reply;
    try {
      value = JSON.parse(body) as Reply;
    } catch {
      throw new Error(`non-JSON response from ${url}: ${body.slice(0, 300)}`);
    }
    if (
      value.source !== "stateful-cutover" || value.version !== options.expectedVersion ||
      value.created_by !== options.expectedCreatedBy || !Number.isSafeInteger(value.count) ||
      value.count < 1
    ) {
      throw new Error(`response integrity failure: ${body.slice(0, 500)}`);
    }
    return value;
  };

  const baseline = await request(options.ingresses[0]);
  const values = await mapLimit(
    Array.from({ length: options.requests }, (_, index) => index),
    options.concurrency,
    async () => {
      const ingress = options.ingresses[sequence++ % options.ingresses.length];
      return (await request(ingress)).count;
    },
  );
  assertGapFree(values, baseline.count + 1, options.requests);
  const elapsedMs = performance.now() - started;
  const summary = {
    schema: 1,
    type: "stateful_cutover_phase",
    ok: true,
    started_at: startedAt,
    cell: options.cell,
    ingresses: options.ingresses,
    expected_version: options.expectedVersion,
    expected_created_by: options.expectedCreatedBy,
    interval: {
      baseline: baseline.count,
      final: baseline.count + options.requests,
      writes: options.requests,
    },
    requests: options.requests + 1,
    concurrency: options.concurrency,
    elapsed_ms: round(elapsedMs),
    requests_per_second: round((options.requests + 1) * 1000 / elapsedMs),
    latency_ms: distribution(latencies),
  };
  const encoded = `${JSON.stringify(summary, null, 2)}\n`;
  console.log(encoded.trimEnd());
  if (options.output !== undefined) await Deno.writeTextFile(options.output, encoded);
}

function assertGapFree(values: number[], first: number, count: number): void {
  if (values.length !== count) {
    throw new Error(`expected ${count} values, received ${values.length}`);
  }
  const sorted = [...values].sort((left, right) => left - right);
  for (let index = 0; index < sorted.length; index++) {
    if (sorted[index] !== first + index) {
      throw new Error(`expected counter ${first + index}, received ${sorted[index]}`);
    }
  }
}

async function mapLimit<T, R>(
  values: T[],
  limit: number,
  operation: (value: T) => Promise<R>,
): Promise<R[]> {
  const results = new Array<R>(values.length);
  let next = 0;
  await Promise.all(Array.from({ length: Math.min(limit, values.length) }, async () => {
    while (true) {
      const index = next++;
      if (index >= values.length) return;
      results[index] = await operation(values[index]);
    }
  }));
  return results;
}

function parseOptions(args: string[]): Options {
  const options: Options = {
    ingresses: [],
    cell: "",
    expectedVersion: "A",
    expectedCreatedBy: "A",
    requests: 200,
    concurrency: 32,
    timeoutMs: 30_000,
  };
  const value = (flag: string, index: number) => {
    const result = args[index + 1];
    if (result === undefined) throw new Error(`${flag} requires a value`);
    return result;
  };
  for (let index = 0; index < args.length; index++) {
    const argument = args[index];
    switch (argument) {
      case "--ingress": {
        const ingress = new URL(value(argument, index++));
        if (!ingress.pathname.endsWith("/")) ingress.pathname += "/";
        options.ingresses.push(ingress.toString());
        break;
      }
      case "--cell":
        options.cell = value(argument, index++);
        break;
      case "--expected-version": {
        const version = value(argument, index++);
        if (version !== "A" && version !== "B") throw new Error("version must be A or B");
        options.expectedVersion = version;
        break;
      }
      case "--expected-created-by": {
        const createdBy = value(argument, index++);
        if (createdBy !== "A") throw new Error("creation marker must be A");
        options.expectedCreatedBy = createdBy;
        break;
      }
      case "--requests":
        options.requests = positiveInteger(value(argument, index++), argument);
        break;
      case "--concurrency":
        options.concurrency = positiveInteger(value(argument, index++), argument);
        break;
      case "--timeout-ms":
        options.timeoutMs = positiveInteger(value(argument, index++), argument);
        break;
      case "--output":
        options.output = value(argument, index++);
        break;
      default:
        throw new Error(`unknown argument: ${argument}`);
    }
  }
  if (options.ingresses.length === 0) throw new Error("at least one --ingress is required");
  if (!/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,80}$/.test(options.cell)) {
    throw new Error("--cell must be a short actor-name-safe value");
  }
  if (options.concurrency > 4096) throw new Error("--concurrency must be <= 4096");
  return options;
}

function positiveInteger(value: string, flag: string): number {
  if (!/^[1-9][0-9]*$/.test(value)) throw new Error(`${flag} requires a positive integer`);
  return Number(value);
}

function distribution(values: number[]) {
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
