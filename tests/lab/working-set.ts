import { dirname } from "node:path";
import { createHash, createHmac } from "node:crypto";
import { RETAINED_HEAP_BYTES, rollingChecksum } from "./chatroom/index.js";

const INITIAL_CHECKSUM = "cbf29ce484222325";

interface Manifest {
  ingresses: string[];
  internals: string[];
}

interface RuntimeState {
  occupied: number;
  shedding: string | null;
  residents: string[];
  published: string[];
}

interface ResidencySnapshot {
  type: "residency_snapshot";
  phase: string;
  total_residents: number;
  unique_residents: number;
  duplicate_scopes: string[];
  resident_scopes: string[];
  failures: string[];
  nodes: Array<{
    internal: string;
    occupied: number;
    shedding: string | null;
    residents: string[];
    published: number;
  }>;
}

interface LoadSocket {
  send(value: string): void;
  close(code?: number, reason?: string): void;
  terminate(): void;
  on(event: "message", listener: (data: { toString(): string }) => void): void;
  once(event: "open", listener: () => void): void;
  once(event: "close", listener: (code: number, reason: { toString(): string }) => void): void;
  once(event: "error", listener: (error: Error) => void): void;
}

interface LoadSocketConstructor {
  new (url: string, options: { handshakeTimeout: number }): LoadSocket;
}

export interface WorkingSetOptions {
  manifest: string;
  results: string;
  corpus: string;
  namespace: string;
  cells: number;
  residentTarget: number;
  hotCells: number;
  seedConcurrency: number;
  seedRetryMs: number;
  requestConcurrency: number;
  requestRate: number;
  phaseDurationMs: number;
  settleDurationMs: number;
  requestTimeoutMs: number;
  finalSample: number;
  seed: number;
  skipSeed: boolean;
}

export interface PhasePlan {
  name: "stable_hotset" | "shifted_hotset" | "uniform_thrash";
  durationMs: number;
  hotStart: number | null;
  hotCells: number;
  hotTrafficFraction: number;
}

export function achievedRequestsPerSecond(
  requests: number,
  requestDurationMs: number,
): number {
  return Math.round(requests / requestDurationMs * 1_000 * 100) / 100;
}

interface VerifyPayload {
  count: number;
  final_sequence: number;
  rolling_checksum: string;
  retained_heap_bytes: number;
}

if (import.meta.main) {
  await run(parseOptions(Deno.args));
}

export function parseOptions(args: string[]): WorkingSetOptions {
  const options: WorkingSetOptions = {
    manifest: "",
    results: ".state/working-set.jsonl",
    corpus: ".state/working-set-corpus.json",
    namespace: "",
    cells: 100_000,
    residentTarget: 10_000,
    hotCells: 8_000,
    seedConcurrency: 96,
    seedRetryMs: 600_000,
    requestConcurrency: 256,
    requestRate: 200,
    phaseDurationMs: 300_000,
    settleDurationMs: 30_000,
    requestTimeoutMs: 30_000,
    finalSample: 10_000,
    seed: 20260731,
    skipSeed: false,
  };
  for (let index = 0; index < args.length; index++) {
    const flag = args[index];
    const value = () => {
      const next = args[++index];
      if (next === undefined) throw new Error(`${flag} requires a value`);
      return next;
    };
    switch (flag) {
      case "--manifest":
        options.manifest = value();
        break;
      case "--results":
        options.results = value();
        break;
      case "--corpus":
        options.corpus = value();
        break;
      case "--namespace":
        options.namespace = identifier(value(), flag);
        break;
      case "--cells":
        options.cells = positiveInteger(value(), flag);
        break;
      case "--resident-target":
        options.residentTarget = positiveInteger(value(), flag);
        break;
      case "--hot-cells":
        options.hotCells = positiveInteger(value(), flag);
        break;
      case "--seed-concurrency":
        options.seedConcurrency = positiveInteger(value(), flag);
        break;
      case "--seed-retry-seconds":
        options.seedRetryMs = positiveNumber(value(), flag) * 1_000;
        break;
      case "--request-concurrency":
        options.requestConcurrency = positiveInteger(value(), flag);
        break;
      case "--request-rate":
        options.requestRate = positiveNumber(value(), flag);
        break;
      case "--phase-duration-seconds":
        options.phaseDurationMs = positiveNumber(value(), flag) * 1_000;
        break;
      case "--settle-seconds":
        options.settleDurationMs = nonNegativeNumber(value(), flag) * 1_000;
        break;
      case "--request-timeout-ms":
        options.requestTimeoutMs = positiveInteger(value(), flag);
        break;
      case "--final-sample":
        options.finalSample = nonNegativeInteger(value(), flag);
        break;
      case "--seed":
        options.seed = nonNegativeInteger(value(), flag);
        break;
      case "--skip-seed":
        options.skipSeed = true;
        break;
      default:
        throw new Error(`unknown option: ${flag}`);
    }
  }
  if (options.manifest === "" || options.namespace === "") {
    throw new Error("--manifest and --namespace are required");
  }
  if (options.residentTarget >= options.cells) {
    throw new Error("--resident-target must be below --cells");
  }
  if (options.hotCells > options.residentTarget) {
    throw new Error("--hot-cells must not exceed --resident-target");
  }
  if (options.hotCells * 2 > options.cells) {
    throw new Error("--cells must contain two disjoint hot cohorts");
  }
  if (options.finalSample > options.cells) {
    throw new Error("--final-sample must not exceed --cells");
  }
  // The shifted phase's cohort starts at --resident-target. Without this
  // bound the driver silently addresses rooms beyond the seeded corpus,
  // minting brand-new cells mid-experiment (observed: a 10,000-cell run
  // created ~2,500 unintended cells and jammed the fleet's ceiling).
  if (options.residentTarget + options.hotCells > options.cells) {
    throw new Error(
      "--resident-target plus --hot-cells must fit within --cells: " +
        "the shifted cohort would address unseeded rooms",
    );
  }
  return options;
}

export function phasePlan(options: WorkingSetOptions): PhasePlan[] {
  return [
    {
      name: "stable_hotset",
      durationMs: options.phaseDurationMs,
      hotStart: 0,
      hotCells: options.hotCells,
      hotTrafficFraction: 0.9,
    },
    {
      name: "shifted_hotset",
      durationMs: options.phaseDurationMs,
      hotStart: options.residentTarget,
      hotCells: options.hotCells,
      hotTrafficFraction: 0.9,
    },
    {
      name: "uniform_thrash",
      durationMs: options.phaseDurationMs,
      hotStart: null,
      hotCells: 0,
      hotTrafficFraction: 0,
    },
  ];
}

export function roomName(namespace: string, index: number): string {
  return `lru-${namespace}-cell-${String(index).padStart(6, "0")}`;
}

export function roomScope(namespace: string, index: number): string {
  const scriptName = "release-chatroom";
  const className = "ChatRoom";
  const namespaceKey = `cells:v1:${scriptName.length}:${scriptName}:${className}`;
  const key = createHash("sha256").update(namespaceKey).digest();
  const first = createHmac("sha256", key).update(roomName(namespace, index)).digest().subarray(
    0,
    16,
  );
  const second = createHmac("sha256", key).update(first).digest().subarray(0, 16);
  return `${className}:${Buffer.concat([first, second]).toString("hex")}`;
}

export function seedMessage(namespace: string, index: number) {
  const messageId = `seed:${namespace}:${index}`;
  const clientId = `seed-${namespace}`;
  const body = `cell:${namespace}:${index}`;
  return {
    messageId,
    clientId,
    body,
    checksum: rollingChecksum(INITIAL_CHECKSUM, 1, messageId, clientId, body),
  };
}

export function finalSampleIndices(cells: number, count: number, seed: number): number[] {
  if (count === 0) return [];
  const stride = coprimeStride(cells);
  const offset = seed % cells;
  return Array.from({ length: count }, (_, index) => (offset + index * stride) % cells);
}

export function chooseRequest(
  phase: PhasePlan,
  cells: number,
  random: () => number,
): { index: number; cohort: "hot" | "cold" | "uniform" } {
  if (phase.hotStart === null) {
    return { index: Math.floor(random() * cells), cohort: "uniform" };
  }
  if (random() < phase.hotTrafficFraction) {
    return {
      index: phase.hotStart + zipfIndex(phase.hotCells, random()),
      cohort: "hot",
    };
  }
  const coldCells = cells - phase.hotCells;
  let index = Math.floor(random() * coldCells);
  if (index >= phase.hotStart) index += phase.hotCells;
  return { index, cohort: "cold" };
}

async function run(options: WorkingSetOptions) {
  const manifest = JSON.parse(await Deno.readTextFile(options.manifest)) as Manifest;
  if (!Array.isArray(manifest.ingresses) || manifest.ingresses.length === 0) {
    throw new Error("manifest must contain at least one ingress");
  }
  if (
    !Array.isArray(manifest.internals) ||
    manifest.internals.length !== manifest.ingresses.length
  ) {
    throw new Error("manifest must contain one internal address for each ingress");
  }
  for (const ingress of manifest.ingresses) new URL(ingress);
  for (const internal of manifest.internals) new URL(internal);
  await Deno.mkdir(dirname(options.results), { recursive: true });
  await Deno.mkdir(dirname(options.corpus), { recursive: true });
  const output = await Deno.open(options.results, {
    create: true,
    write: true,
    truncate: true,
    mode: 0o600,
  });
  const encoder = new TextEncoder();
  const emit = (value: Record<string, unknown>) =>
    output.writeSync(
      encoder.encode(`${JSON.stringify({ at: new Date().toISOString(), ...value })}\n`),
    );
  const { default: webSocketPackage } = await import("npm:ws@8.18.3");
  const WebSocketClient = webSocketPackage as unknown as LoadSocketConstructor;
  const startedAt = new Date().toISOString();
  emit({
    type: "run_start",
    namespace: options.namespace,
    cells: options.cells,
    resident_target: options.residentTarget,
    hot_cells: options.hotCells,
    seed: options.seed,
  });

  let seedFailures = 0;
  if (!options.skipSeed) {
    const started = performance.now();
    let completed = 0;
    await mapLimit(range(options.cells), options.seedConcurrency, async (cell) => {
      try {
        await retryFor(
          options.seedRetryMs,
          async (attempt) =>
            await seedCell(
              WebSocketClient,
              manifest.ingresses[(cell + attempt) % manifest.ingresses.length],
              options,
              cell,
            ),
        );
      } catch (error) {
        seedFailures++;
        emit({ type: "seed_failure", cell, ...failure(error) });
      }
      completed++;
      if (completed % 1_000 === 0 || completed === options.cells) {
        emit({
          type: "seed_progress",
          completed,
          failures: seedFailures,
          elapsed_ms: Math.round(performance.now() - started),
        });
        console.log(JSON.stringify({ type: "seed_progress", completed, failures: seedFailures }));
      }
    });
    emit({
      type: "seed_complete",
      cells: options.cells,
      failures: seedFailures,
      duration_ms: Math.round(performance.now() - started),
    });
  }
  let residencyFailures = 0;
  const seededResidency = await captureResidency(
    manifest.internals,
    "seed_complete",
    options.requestTimeoutMs,
    emit,
  );
  residencyFailures += seededResidency.failures.length;

  await Deno.writeTextFile(
    options.corpus,
    `${
      JSON.stringify(
        {
          schema: 1,
          generated_at: new Date().toISOString(),
          namespace: options.namespace,
          cells: options.cells,
          resident_target: options.residentTarget,
          hot_cells: options.hotCells,
          retained_heap_bytes: RETAINED_HEAP_BYTES,
          seed_formula: "one deterministic message per indexed room",
          ingresses: manifest.ingresses,
        },
        null,
        2,
      )
    }\n`,
    { mode: 0o600 },
  );

  let phaseFailures = 0;
  const phaseSummaries: Record<string, unknown>[] = [];
  for (const phase of phasePlan(options)) {
    const summary = await runPhase(
      manifest.ingresses,
      manifest.internals,
      options,
      phase,
      emit,
    );
    phaseSummaries.push(summary);
    phaseFailures += Number(summary.failures);
    residencyFailures += Number(summary.residency_snapshot_failures);
  }

  const sampleStarted = performance.now();
  let sampleFailures = 0;
  const sampleLatencies: number[] = [];
  const sample = finalSampleIndices(options.cells, options.finalSample, options.seed);
  emit({ type: "final_sample_start", cells: sample.length });
  await mapLimit(sample, options.requestConcurrency, async (cell, request) => {
    const started = performance.now();
    try {
      await verifyCell(
        manifest.ingresses[request % manifest.ingresses.length],
        options,
        cell,
      );
      sampleLatencies.push(Math.round(performance.now() - started));
    } catch (error) {
      sampleFailures++;
      emit({ type: "final_sample_failure", cell, ...failure(error) });
    }
  });
  const finalResidency = await captureResidency(
    manifest.internals,
    "final_sample",
    options.requestTimeoutMs,
    emit,
  );
  residencyFailures += finalResidency.failures.length;
  const summary = {
    type: "working_set_summary",
    ok: seedFailures === 0 && phaseFailures === 0 && sampleFailures === 0 &&
      residencyFailures === 0,
    started_at: startedAt,
    namespace: options.namespace,
    cells: options.cells,
    resident_target: options.residentTarget,
    hot_cells: options.hotCells,
    seed_failures: seedFailures,
    phase_failures: phaseFailures,
    residency_snapshot_failures: residencyFailures,
    final_sample_cells: sample.length,
    final_sample_failures: sampleFailures,
    final_sample_duration_ms: Math.round(performance.now() - sampleStarted),
    final_sample_latency_ms: distribution(sampleLatencies),
    phases: phaseSummaries,
  };
  emit(summary);
  output.close();
  console.log(JSON.stringify(summary));
  if (!summary.ok) Deno.exit(3);
}

async function seedCell(
  WebSocketClient: LoadSocketConstructor,
  ingress: string,
  options: WorkingSetOptions,
  index: number,
): Promise<void> {
  const room = roomName(options.namespace, index);
  const expected = seedMessage(options.namespace, index);
  const url = new URL(`/rooms/${encodeURIComponent(room)}`, trailingSlash(ingress));
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  url.searchParams.set("client_id", expected.clientId);
  url.searchParams.set("after", "0");
  await new Promise<void>((resolve, reject) => {
    const socket = new WebSocketClient(url.toString(), {
      handshakeTimeout: options.requestTimeoutMs,
    });
    let settled = false;
    let observed = false;
    let ready = false;
    const timeout = setTimeout(
      () => finish(new Error(`seed timeout for ${room}`)),
      options.requestTimeoutMs,
    );
    const finish = (error?: Error) => {
      if (settled) return;
      settled = true;
      clearTimeout(timeout);
      socket.terminate();
      if (error === undefined) resolve();
      else reject(error);
    };
    socket.once("open", () => {});
    socket.on("message", (data) => {
      try {
        const message = JSON.parse(data.toString());
        if (message.type === "message") {
          if (
            message.sequence !== 1 ||
            message.message_id !== expected.messageId ||
            message.client_id !== expected.clientId ||
            message.body !== expected.body ||
            message.checksum !== expected.checksum
          ) {
            finish(new Error(`seed ledger mismatch for ${room}`));
            return;
          }
          observed = true;
          if (ready) finish();
        } else if (message.type === "ready") {
          if (message.has_more || (message.final_sequence !== 0 && message.final_sequence !== 1)) {
            finish(new Error(`unexpected seed cursor for ${room}`));
            return;
          }
          ready = true;
          if (message.final_sequence === 0) {
            socket.send(JSON.stringify({
              type: "message",
              message_id: expected.messageId,
              body: expected.body,
            }));
          } else if (observed) {
            finish();
          }
        } else if (message.type === "error") {
          finish(new Error(`seed server error for ${room}: ${message.error}`));
        }
      } catch (error) {
        finish(error instanceof Error ? error : new Error(String(error)));
      }
    });
    socket.once("close", (code, reason) => {
      finish(new Error(`seed socket closed for ${room}: ${code} ${reason.toString()}`));
    });
    socket.once("error", (error) => finish(error));
  });
}

async function runPhase(
  ingresses: string[],
  internals: string[],
  options: WorkingSetOptions,
  phase: PhasePlan,
  emit: (value: Record<string, unknown>) => void,
): Promise<Record<string, unknown>> {
  const startedAt = new Date().toISOString();
  emit({ type: "phase_start", phase: phase.name, ...phase });
  console.log(JSON.stringify({ type: "phase_start", phase: phase.name, at: startedAt }));
  const started = performance.now();
  const deadline = started + phase.durationMs;
  const intervalMs = 1_000 / options.requestRate;
  const random = xorshift32(options.seed ^ hash32(phase.name));
  const inFlight = new Set<Promise<void>>();
  const latencies: Record<string, number[]> = { hot: [], cold: [], uniform: [] };
  let requests = 0;
  let successes = 0;
  let failures = 0;
  let maxLatenessMs = 0;
  const launch = (request: number) => {
    const selected = chooseRequest(phase, options.cells, random);
    const due = started + request * intervalMs;
    const requestStarted = performance.now();
    maxLatenessMs = Math.max(maxLatenessMs, requestStarted - due);
    const ingress = ingresses[request % ingresses.length];
    const task = verifyCell(ingress, options, selected.index).then(() => {
      successes++;
      const latency = Math.round(performance.now() - requestStarted);
      latencies[selected.cohort].push(latency);
      emit({
        type: "request",
        phase: phase.name,
        request,
        cell: selected.index,
        cohort: selected.cohort,
        latency_ms: latency,
        outcome: "success",
      });
    }).catch((error) => {
      failures++;
      emit({
        type: "request",
        phase: phase.name,
        request,
        cell: selected.index,
        cohort: selected.cohort,
        latency_ms: Math.round(performance.now() - requestStarted),
        outcome: "failure",
        ...failure(error),
      });
    }).finally(() => inFlight.delete(task));
    inFlight.add(task);
  };
  while (performance.now() < deadline) {
    while (inFlight.size >= options.requestConcurrency) await Promise.race(inFlight);
    const due = started + requests * intervalMs;
    const wait = due - performance.now();
    if (wait > 0) await delay(wait);
    launch(requests++);
  }
  await Promise.allSettled(inFlight);
  const requestDurationMs = Math.round(performance.now() - started);
  emit({ type: "phase_settle_start", phase: phase.name, duration_ms: options.settleDurationMs });
  await delay(options.settleDurationMs);
  const residency = await captureResidency(
    internals,
    phase.name,
    options.requestTimeoutMs,
    emit,
  );
  const durationMs = Math.round(performance.now() - started);
  const summary = {
    type: "phase_summary",
    phase: phase.name,
    started_at: startedAt,
    duration_ms: durationMs,
    request_duration_ms: requestDurationMs,
    settle_duration_ms: options.settleDurationMs,
    requests,
    successes,
    failures,
    resident_cells: residency.unique_residents,
    duplicate_resident_scopes: residency.duplicate_scopes.length,
    residency_snapshot_failures: residency.failures.length,
    achieved_requests_per_second: achievedRequestsPerSecond(requests, requestDurationMs),
    max_event_lateness_ms: Math.round(maxLatenessMs),
    latency_ms: {
      hot: distribution(latencies.hot),
      cold: distribution(latencies.cold),
      uniform: distribution(latencies.uniform),
    },
  };
  emit(summary);
  console.log(JSON.stringify(summary));
  return summary;
}

async function captureResidency(
  internals: string[],
  phase: string,
  timeoutMs: number,
  emit: (value: Record<string, unknown>) => void,
): Promise<ResidencySnapshot> {
  const failures: string[] = [];
  const nodes = await Promise.all(internals.map(async (internal) => {
    try {
      const response = await fetch(new URL("/state", trailingSlash(internal)), {
        signal: AbortSignal.timeout(timeoutMs),
      });
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      const state = await response.json() as Partial<RuntimeState>;
      if (
        !Number.isSafeInteger(state.occupied) || !Array.isArray(state.residents) ||
        !state.residents.every((scope) => typeof scope === "string") ||
        !Array.isArray(state.published)
      ) {
        throw new Error("invalid /state payload");
      }
      return {
        internal,
        occupied: state.occupied as number,
        shedding: typeof state.shedding === "string" ? state.shedding : null,
        residents: state.residents as string[],
        published: state.published.length,
      };
    } catch (error) {
      failures.push(`${internal}: ${error instanceof Error ? error.message : String(error)}`);
      return { internal, occupied: 0, shedding: null, residents: [], published: 0 };
    }
  }));
  const counts = new Map<string, number>();
  for (const node of nodes) {
    for (const scope of node.residents) counts.set(scope, (counts.get(scope) ?? 0) + 1);
  }
  const residentScopes = [...counts.keys()].sort();
  const duplicateScopes = residentScopes.filter((scope) => (counts.get(scope) ?? 0) > 1);
  const snapshot: ResidencySnapshot = {
    type: "residency_snapshot",
    phase,
    total_residents: nodes.reduce((sum, node) => sum + node.residents.length, 0),
    unique_residents: residentScopes.length,
    duplicate_scopes: duplicateScopes,
    resident_scopes: residentScopes,
    failures,
    nodes,
  };
  emit({ ...snapshot });
  console.log(JSON.stringify({
    type: snapshot.type,
    phase,
    total_residents: snapshot.total_residents,
    unique_residents: snapshot.unique_residents,
    duplicate_scopes: duplicateScopes.length,
    failures: failures.length,
  }));
  return snapshot;
}

async function verifyCell(
  ingress: string,
  options: WorkingSetOptions,
  index: number,
): Promise<void> {
  const room = roomName(options.namespace, index);
  const url = new URL(`/rooms/${encodeURIComponent(room)}/verify`, trailingSlash(ingress));
  const response = await fetch(url, { signal: AbortSignal.timeout(options.requestTimeoutMs) });
  if (!response.ok) throw new Error(`verify ${room}: HTTP ${response.status}`);
  const received = await response.json() as VerifyPayload;
  const expected = seedMessage(options.namespace, index);
  if (
    received.count !== 1 ||
    received.final_sequence !== 1 ||
    received.rolling_checksum !== expected.checksum ||
    received.retained_heap_bytes !== RETAINED_HEAP_BYTES
  ) {
    throw new Error(`verify ${room}: ledger mismatch ${JSON.stringify(received)}`);
  }
}

export function distribution(values: number[]) {
  if (values.length === 0) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const percentile = (fraction: number) => sorted[Math.ceil(sorted.length * fraction) - 1];
  return {
    count: sorted.length,
    p50: percentile(0.5),
    p95: percentile(0.95),
    p99: percentile(0.99),
    max: sorted.at(-1),
  };
}

function zipfIndex(size: number, random: number): number {
  // A bounded inverse-power approximation. Squaring gives a stable heavy head
  // without a large per-driver CDF table; the uniform cold tail stays separate.
  return Math.min(size - 1, Math.floor(size * random * random));
}

function xorshift32(seed: number): () => number {
  let state = seed >>> 0 || 0x9e3779b9;
  return () => {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    return (state >>> 0) / 0x1_0000_0000;
  };
}

function hash32(value: string): number {
  let hash = 0x811c9dc5;
  for (const byte of new TextEncoder().encode(value)) {
    hash ^= byte;
    hash = Math.imul(hash, 0x01000193);
  }
  return hash >>> 0;
}

function coprimeStride(cells: number): number {
  let stride = Math.min(7_919, cells - 1);
  while (stride > 1 && gcd(stride, cells) !== 1) stride--;
  return stride || 1;
}

function gcd(a: number, b: number): number {
  while (b !== 0) [a, b] = [b, a % b];
  return a;
}

async function retryFor(durationMs: number, operation: (attempt: number) => Promise<void>) {
  let last: unknown;
  const deadline = performance.now() + durationMs;
  for (let attempt = 0;; attempt++) {
    try {
      await operation(attempt);
      return;
    } catch (error) {
      last = error;
      if (performance.now() >= deadline) throw last;
      await delay(Math.min(2_000, 100 + attempt * 100));
    }
  }
}

async function mapLimit<T>(
  values: Iterable<T>,
  concurrency: number,
  operation: (value: T, index: number) => Promise<void>,
) {
  const pending = [...values];
  let next = 0;
  await Promise.all(
    Array.from({ length: Math.min(concurrency, pending.length) }, async () => {
      while (true) {
        const index = next++;
        if (index >= pending.length) return;
        await operation(pending[index], index);
      }
    }),
  );
}

function range(length: number): Iterable<number> {
  return {
    *[Symbol.iterator]() {
      for (let index = 0; index < length; index++) yield index;
    },
  };
}

function trailingSlash(value: string): string {
  return value.endsWith("/") ? value : `${value}/`;
}

function failure(error: unknown) {
  return { message: error instanceof Error ? error.message : String(error) };
}

function delay(ms: number) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function identifier(value: string, flag: string): string {
  if (!/^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$/.test(value)) {
    throw new Error(`${flag} must be a safe 1-64 character identifier`);
  }
  return value;
}

function positiveInteger(value: string, flag: string): number {
  const parsed = Number(value);
  if (!Number.isSafeInteger(parsed) || parsed <= 0) {
    throw new Error(`${flag} must be a positive integer`);
  }
  return parsed;
}

function nonNegativeInteger(value: string, flag: string): number {
  const parsed = Number(value);
  if (!Number.isSafeInteger(parsed) || parsed < 0) {
    throw new Error(`${flag} must be a non-negative integer`);
  }
  return parsed;
}

function positiveNumber(value: string, flag: string): number {
  const parsed = Number(value);
  if (!Number.isFinite(parsed) || parsed <= 0) {
    throw new Error(`${flag} must be a positive number`);
  }
  return parsed;
}

function nonNegativeNumber(value: string, flag: string): number {
  const parsed = Number(value);
  if (!Number.isFinite(parsed) || parsed < 0) throw new Error(`${flag} must be non-negative`);
  return parsed;
}
