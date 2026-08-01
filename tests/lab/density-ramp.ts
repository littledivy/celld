interface Options {
  ingresses: string[];
  runPrefix: string;
  resumeExisting: boolean;
  ownerNodes: number;
  startPerNode: number;
  targetPerNode: number;
  stepPerNode: number;
  holdSeconds: number;
  heapKb: number;
  writeEverySeconds: number;
  concurrency: number;
  requestTimeoutMs: number;
  stopErrorRate: number;
}

interface Result {
  ok: boolean;
  latencyMs: number;
  status?: number;
  error?: string;
  detail?: string;
}

const options = parseOptions(Deno.args);
let stopping = false;
Deno.addSignalListener("SIGINT", () => stopping = true);

let activeCells = options.resumeExisting ? options.startPerNode * options.ownerNodes : 0;
let cycle = 0;
for (
  let perNode = options.startPerNode;
  perNode <= options.targetPerNode && !stopping;
  perNode += options.stepPerNode
) {
  const targetCells = perNode * options.ownerNodes;
  if (targetCells > activeCells) {
    const ids = range(activeCells, targetCells);
    const writeId = writeIdAt(Date.now(), options.writeEverySeconds);
    const activation = await runRequests(ids, (cell) => {
      const ingress = options.ingresses[cell % options.ownerNodes];
      return requestCell(ingress, cell, options.heapKb, writeId);
    }, options.concurrency);
    emit(sample("activation", perNode, targetCells, activation));
    activeCells = targetCells;
    if (errorRate(activation) > options.stopErrorRate) {
      emit({
        type: "boundary",
        run_prefix: options.runPrefix || "default",
        reason: "activation_error_rate",
        per_node: perNode,
        total_cells: targetCells,
      });
      Deno.exit(3);
    }
  }

  const deadline = Date.now() + options.holdSeconds * 1000;
  const held: Result[] = [];
  let sweepExceededErrorRate = false;
  while (Date.now() < deadline && !stopping) {
    const currentCycle = cycle++;
    const writeId = writeIdAt(Date.now(), options.writeEverySeconds);
    const sweep = await runRequests(range(0, activeCells), (cell) => {
      // Ownership was seeded through cell % ownerNodes. Rotate ingress
      // independently afterward so forwarding is ordinary fleet traffic.
      const ingress = options.ingresses[
        (cell + currentCycle + 1) % options.ingresses.length
      ];
      return requestCell(ingress, cell, options.heapKb, writeId);
    }, options.concurrency);
    held.push(...sweep);
    emit({
      ...sample("hold_sweep", perNode, targetCells, sweep),
      cycle: currentCycle,
    });
    if (errorRate(sweep) > options.stopErrorRate) {
      sweepExceededErrorRate = true;
      break;
    }
  }
  const heldSample = sample("hold", perNode, targetCells, held);
  emit(heldSample);
  if (sweepExceededErrorRate || errorRate(held) > options.stopErrorRate) {
    emit({
      type: "boundary",
      run_prefix: options.runPrefix || "default",
      reason: sweepExceededErrorRate ? "hold_sweep_error_rate" : "hold_error_rate",
      per_node: perNode,
      total_cells: targetCells,
      error_rate: errorRate(held),
    });
    Deno.exit(3);
  }
}

emit({
  type: "complete",
  run_prefix: options.runPrefix || "default",
  stopped: stopping,
  total_cells: activeCells,
  cycles: cycle,
});

async function requestCell(
  ingress: string,
  cell: number,
  heapKb: number,
  writeId: string | null,
): Promise<Result> {
  const name = options.runPrefix === "" ? `c${cell}` : `${options.runPrefix}-c${cell}`;
  const url = new URL(`/${name}`, withTrailingSlash(ingress));
  url.searchParams.set("heap_kb", String(heapKb));
  if (writeId !== null) url.searchParams.set("write_id", writeId);
  const started = performance.now();
  try {
    const response = await fetch(url, {
      signal: AbortSignal.timeout(options.requestTimeoutMs),
    });
    const detail = response.ok ? undefined : await boundedResponseBody(response, 512);
    if (response.ok) await response.body?.cancel();
    return {
      ok: response.ok,
      latencyMs: performance.now() - started,
      status: response.status,
      error: response.ok ? undefined : `http_${response.status}`,
      detail,
    };
  } catch (error) {
    return {
      ok: false,
      latencyMs: performance.now() - started,
      error: error instanceof Error ? error.name : String(error),
    };
  }
}

async function runRequests(
  values: number[],
  operation: (value: number) => Promise<Result>,
  concurrency: number,
): Promise<Result[]> {
  const results = new Array<Result>(values.length);
  let next = 0;
  await Promise.all(
    Array.from({ length: Math.min(concurrency, values.length) }, async () => {
      while (true) {
        const index = next++;
        if (index >= values.length) return;
        results[index] = await operation(values[index]);
      }
    }),
  );
  return results;
}

function sample(
  phase: string,
  perNode: number,
  totalCells: number,
  results: Result[],
): Record<string, unknown> {
  const latencies = results.map((result) => result.latencyMs).sort((a, b) => a - b);
  const errors: Record<string, number> = {};
  const errorDetails: Record<string, number> = {};
  for (const result of results) {
    if (!result.ok) {
      const key = result.error ?? "unknown";
      errors[key] = (errors[key] ?? 0) + 1;
      if (result.detail) {
        errorDetails[result.detail] = (errorDetails[result.detail] ?? 0) + 1;
      }
    }
  }
  return {
    type: "sample",
    at: new Date().toISOString(),
    run_prefix: options.runPrefix || "default",
    phase,
    per_node: perNode,
    total_cells: totalCells,
    requests: results.length,
    successes: results.filter((result) => result.ok).length,
    error_rate: errorRate(results),
    errors,
    error_details: Object.fromEntries(
      Object.entries(errorDetails)
        .sort((left, right) => right[1] - left[1])
        .slice(0, 8),
    ),
    latency_ms: {
      p50: percentile(latencies, 0.50),
      p95: percentile(latencies, 0.95),
      p99: percentile(latencies, 0.99),
      max: latencies.at(-1) ?? null,
    },
  };
}

function errorRate(results: Result[]): number {
  if (results.length === 0) return 0;
  return results.filter((result) => !result.ok).length / results.length;
}

function percentile(sorted: number[], fraction: number): number | null {
  if (sorted.length === 0) return null;
  return sorted[Math.ceil(fraction * sorted.length) - 1];
}

function writeIdAt(now: number, everySeconds: number): string | null {
  return everySeconds === 0 ? null : String(Math.floor(now / (everySeconds * 1000)));
}

function range(start: number, end: number): number[] {
  return Array.from({ length: Math.max(0, end - start) }, (_, index) => start + index);
}

function withTrailingSlash(value: string): string {
  return value.endsWith("/") ? value : `${value}/`;
}

async function boundedResponseBody(response: Response, maximumBytes: number): Promise<string> {
  const reader = response.body?.getReader();
  if (!reader) return "";
  const chunks: Uint8Array[] = [];
  let length = 0;
  try {
    while (length < maximumBytes) {
      const { done, value } = await reader.read();
      if (done) break;
      const remaining = maximumBytes - length;
      const chunk = value.byteLength > remaining ? value.subarray(0, remaining) : value;
      chunks.push(chunk);
      length += chunk.byteLength;
      if (chunk.byteLength < value.byteLength) break;
    }
  } finally {
    await reader.cancel();
  }
  const bytes = new Uint8Array(length);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return Array.from(
    new TextDecoder().decode(bytes),
    (character) => {
      const codePoint = character.codePointAt(0)!;
      return codePoint <= 0x1f || codePoint === 0x7f ? " " : character;
    },
  )
    .join("")
    .replaceAll(/\s+/g, " ")
    .trim();
}

function emit(value: unknown): void {
  console.log(JSON.stringify(value));
}

function parseOptions(args: string[]): Options {
  const options: Options = {
    ingresses: [],
    runPrefix: "",
    resumeExisting: false,
    ownerNodes: 0,
    startPerNode: 25,
    targetPerNode: 250,
    stepPerNode: 25,
    holdSeconds: 60,
    heapKb: 100,
    writeEverySeconds: 10,
    concurrency: 64,
    requestTimeoutMs: 10_000,
    stopErrorRate: 0.01,
  };
  for (let index = 0; index < args.length; index++) {
    const flag = args[index];
    const value = () => {
      const result = args[++index];
      if (result === undefined) throw new Error(`${flag} requires a value`);
      return result;
    };
    switch (flag) {
      case "--ingress":
        options.ingresses.push(value());
        break;
      case "--run-prefix":
        options.runPrefix = runPrefix(flag, value());
        break;
      case "--resume-existing":
        options.resumeExisting = true;
        break;
      case "--owner-nodes":
        options.ownerNodes = integer(flag, value(), 1);
        break;
      case "--start-per-node":
        options.startPerNode = integer(flag, value(), 1);
        break;
      case "--target-per-node":
        options.targetPerNode = integer(flag, value(), 1);
        break;
      case "--step-per-node":
        options.stepPerNode = integer(flag, value(), 1);
        break;
      case "--hold-seconds":
        options.holdSeconds = integer(flag, value(), 1);
        break;
      case "--heap-kb":
        options.heapKb = integer(flag, value(), 0);
        break;
      case "--write-every-seconds":
        options.writeEverySeconds = integer(flag, value(), 0);
        break;
      case "--concurrency":
        options.concurrency = integer(flag, value(), 1);
        break;
      case "--request-timeout-ms":
        options.requestTimeoutMs = integer(flag, value(), 1);
        break;
      case "--stop-error-rate":
        options.stopErrorRate = decimal(flag, value(), 0, 1);
        break;
      case "--help":
      case "-h":
        console.log(
          "usage: deno run --allow-net density-ramp.ts --ingress URL... " +
            "[--run-prefix SLUG] [--resume-existing] " +
            "[--owner-nodes 4] [--start-per-node 25] " +
            "[--target-per-node 250] [--step-per-node 25] " +
            "[--hold-seconds 60] [--heap-kb 100] " +
            "[--write-every-seconds 10] [--concurrency 64] " +
            "[--request-timeout-ms 10000] [--stop-error-rate 0.01]",
        );
        Deno.exit(0);
        break;
      default:
        throw new Error(`unknown argument: ${flag}`);
    }
  }
  if (options.ingresses.length === 0) {
    throw new Error("at least one --ingress is required");
  }
  if (options.ownerNodes === 0) options.ownerNodes = options.ingresses.length;
  if (options.ownerNodes > options.ingresses.length) {
    throw new Error("--owner-nodes cannot exceed the number of ingresses");
  }
  if (options.startPerNode > options.targetPerNode) {
    throw new Error("--start-per-node cannot exceed --target-per-node");
  }
  return options;
}

function integer(flag: string, value: string, minimum: number): number {
  const parsed = Number(value);
  if (!Number.isSafeInteger(parsed) || parsed < minimum) {
    throw new Error(`${flag} must be an integer >= ${minimum}`);
  }
  return parsed;
}

function decimal(
  flag: string,
  value: string,
  minimum: number,
  maximum: number,
): number {
  const parsed = Number(value);
  if (!Number.isFinite(parsed) || parsed < minimum || parsed > maximum) {
    throw new Error(`${flag} must be between ${minimum} and ${maximum}`);
  }
  return parsed;
}

function runPrefix(flag: string, value: string): string {
  if (!/^[a-z0-9](?:[a-z0-9-]{0,62})$/.test(value)) {
    throw new Error(
      `${flag} must be a lowercase alphanumeric slug of at most 63 characters`,
    );
  }
  return value;
}
