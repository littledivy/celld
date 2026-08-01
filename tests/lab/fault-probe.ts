import { dirname } from "node:path";

interface VerifyPayload {
  count: number;
  final_sequence: number;
  rolling_checksum: string;
  retained_heap_bytes: number;
}

interface ProbeOptions {
  manifest: string;
  results: string;
  durationMs: number;
  requestRate: number;
  concurrency: number;
  requestTimeoutMs: number;
  recoveryTimeoutMs: number;
  maxRecoveryP99Ms: number | null;
  excludedIngresses: number[];
}

interface Manifest {
  clients: Array<{ room: string }>;
  ingresses: string[];
}

interface Distribution {
  p50: number;
  p95: number;
  p99: number;
  max: number;
}

if (import.meta.main) {
  await run(parseOptions(Deno.args));
}

async function run(options: ProbeOptions) {
  const manifest = JSON.parse(await Deno.readTextFile(options.manifest)) as Manifest;
  for (const index of options.excludedIngresses) {
    if (index >= manifest.ingresses.length) {
      throw new Error(
        `--exclude-ingress ${index} is outside the ${manifest.ingresses.length} manifest ingresses`,
      );
    }
  }
  const excludedIngresses = new Set(options.excludedIngresses);
  manifest.ingresses = manifest.ingresses.filter((_, index) => !excludedIngresses.has(index));
  const rooms = [...new Set(manifest.clients.map((client) => client.room))];
  if (rooms.length === 0 || manifest.ingresses.length === 0) {
    throw new Error("manifest must contain rooms and ingresses");
  }
  await Deno.mkdir(dirname(options.results), { recursive: true });
  const output = await Deno.open(options.results, {
    create: true,
    write: true,
    truncate: true,
    mode: 0o600,
  });
  const encoder = new TextEncoder();
  const emit = (value: Record<string, unknown>) =>
    output.writeSync(encoder.encode(`${
      JSON.stringify({
        at: new Date().toISOString(),
        ...value,
      })
    }\n`));

  const baseline = new Map<string, VerifyPayload>();
  const baselineStarted = Date.now();
  let baselineRequests = 0;
  await mapLimit(rooms, options.concurrency, async (room, index) => {
    const payload = await retryVerify(
      manifest.ingresses,
      room,
      index,
      options.requestTimeoutMs,
      options.recoveryTimeoutMs,
      (attempt, durationMs, error) => {
        baselineRequests++;
        emit({
          type: "baseline_attempt",
          room,
          attempt,
          duration_ms: durationMs,
          outcome: error === undefined ? "success" : "failure",
          ...(error === undefined ? {} : failure(error)),
        });
      },
    );
    baseline.set(room, payload);
  });
  const baselineMs = Date.now() - baselineStarted;
  emit({
    type: "baseline",
    rooms: baseline.size,
    requests: baselineRequests,
    duration_ms: baselineMs,
  });
  console.log(JSON.stringify({
    type: "fault_probe_ready",
    rooms: baseline.size,
    baseline_ms: baselineMs,
  }));

  const started = performance.now();
  const deadline = started + options.durationMs;
  const intervalMs = 1000 / options.requestRate;
  const inFlight = new Set<Promise<void>>();
  const failures: Record<string, number> = {};
  const outageStarted = new Map<string, number>();
  const recoveryTasks = new Map<string, Promise<void>>();
  const recoveryMs: number[] = [];
  const requestLatencyMs: number[] = [];
  let requests = 0;
  let successes = 0;
  let recoveryRequests = 0;
  let recoveryFailures = 0;
  let integrityErrors = 0;

  const recordRecovery = (
    room: string,
    source: "traffic" | "active_retry",
    attempt?: number,
  ) => {
    const outage = outageStarted.get(room);
    if (outage === undefined) return;
    const elapsed = Date.now() - outage;
    outageStarted.delete(room);
    recoveryMs.push(elapsed);
    emit({ type: "recovery", room, recovery_ms: elapsed, source, attempt });
  };

  const startRecovery = (room: string, offset: number) => {
    if (recoveryTasks.has(room)) return;
    const task = (async () => {
      const deadline = Date.now() + options.recoveryTimeoutMs;
      let attempt = 0;
      while (Date.now() < deadline && outageStarted.has(room)) {
        await delay(Math.min(1_000, 100 + attempt * 100));
        if (!outageStarted.has(room)) return;
        const started = performance.now();
        recoveryRequests++;
        try {
          const payload = await verify(
            manifest.ingresses[(offset + attempt) % manifest.ingresses.length],
            room,
            options.requestTimeoutMs,
          );
          const durationMs = Math.round(performance.now() - started);
          const expected = baseline.get(room)!;
          if (!sameLedger(payload, expected)) {
            integrityErrors++;
            emit({
              type: "recovery_integrity_error",
              room,
              expected,
              received: payload,
            });
          }
          emit({
            type: "recovery_attempt",
            room,
            attempt,
            duration_ms: durationMs,
            outcome: "success",
          });
          recordRecovery(room, "active_retry", attempt);
          return;
        } catch (error) {
          recoveryFailures++;
          emit({
            type: "recovery_attempt",
            room,
            attempt,
            duration_ms: Math.round(performance.now() - started),
            outcome: "failure",
            ...failure(error),
          });
        }
        attempt++;
      }
    })().finally(() => recoveryTasks.delete(room));
    recoveryTasks.set(room, task);
  };

  const launch = (index: number) => {
    const room = rooms[index % rooms.length];
    const ingressIndex = index % manifest.ingresses.length;
    const requestStarted = performance.now();
    const task = verify(
      manifest.ingresses[ingressIndex],
      room,
      options.requestTimeoutMs,
    ).then((payload) => {
      successes++;
      requestLatencyMs.push(Math.round(performance.now() - requestStarted));
      const expected = baseline.get(room)!;
      if (!sameLedger(payload, expected)) {
        integrityErrors++;
        emit({ type: "integrity_error", room, expected, received: payload });
      }
      recordRecovery(room, "traffic");
    }).catch((error) => {
      const name = failureName(error);
      failures[name] = (failures[name] ?? 0) + 1;
      if (!outageStarted.has(room)) {
        outageStarted.set(room, Date.now());
        startRecovery(room, index);
      }
      emit({
        type: "transient_failure",
        room,
        ingress: ingressIndex,
        duration_ms: Math.round(performance.now() - requestStarted),
        ...failure(error),
      });
    }).finally(() => inFlight.delete(task));
    inFlight.add(task);
  };

  while (performance.now() < deadline) {
    while (inFlight.size >= options.concurrency) {
      await Promise.race(inFlight);
    }
    const due = started + requests * intervalMs;
    const wait = due - performance.now();
    if (wait > 0) await delay(wait);
    launch(requests++);
  }
  await Promise.allSettled(inFlight);
  await Promise.allSettled([...recoveryTasks.values()]);

  let unrecovered = 0;
  const finalRecoveryDeadline = Date.now() + options.recoveryTimeoutMs;
  await mapLimit(rooms, options.concurrency, async (room, index) => {
    try {
      const payload = await retryVerify(
        manifest.ingresses,
        room,
        index,
        options.requestTimeoutMs,
        options.recoveryTimeoutMs,
        undefined,
        finalRecoveryDeadline,
      );
      const expected = baseline.get(room)!;
      if (!sameLedger(payload, expected)) {
        integrityErrors++;
        emit({ type: "final_integrity_error", room, expected, received: payload });
      }
      const outage = outageStarted.get(room);
      if (outage !== undefined) {
        const elapsed = Date.now() - outage;
        outageStarted.delete(room);
        recoveryMs.push(elapsed);
        emit({ type: "final_recovery", room, recovery_ms: elapsed });
      }
    } catch (error) {
      unrecovered++;
      emit({
        type: "unrecovered",
        room,
        message: error instanceof Error ? error.message : String(error),
      });
    }
  });

  const recoveryDistribution = distribution(recoveryMs);
  const recoveryWithinBudget = options.maxRecoveryP99Ms === null ||
    recoveryDistribution === null ||
    recoveryDistribution.p99 <= options.maxRecoveryP99Ms;
  const summary = {
    type: "fault_probe_summary",
    ok: integrityErrors === 0 && unrecovered === 0 && recoveryWithinBudget,
    rooms: rooms.length,
    requests,
    successes,
    target_request_rate: options.requestRate,
    achieved_request_rate: Math.round(
      requests / (options.durationMs / 1_000) * 100,
    ) / 100,
    recovery_requests: recoveryRequests,
    recovery_failures: recoveryFailures,
    transient_failures: failures,
    integrity_errors: integrityErrors,
    unrecovered_rooms: unrecovered,
    request_latency_ms: distribution(requestLatencyMs),
    recovery_ms: recoveryDistribution,
    max_recovery_p99_ms: options.maxRecoveryP99Ms,
    recovery_within_budget: recoveryWithinBudget,
  };
  emit(summary);
  output.close();
  console.log(JSON.stringify(summary));
  if (!summary.ok) Deno.exitCode = 3;
}

async function retryVerify(
  ingresses: string[],
  room: string,
  offset: number,
  requestTimeoutMs: number,
  recoveryTimeoutMs: number,
  onAttempt?: (attempt: number, durationMs: number, error?: unknown) => void,
  absoluteDeadlineMs?: number,
): Promise<VerifyPayload> {
  const deadline = Math.min(
    Date.now() + recoveryTimeoutMs,
    absoluteDeadlineMs ?? Number.POSITIVE_INFINITY,
  );
  let attempt = 0;
  let lastError: unknown;
  while (Date.now() < deadline) {
    const started = performance.now();
    try {
      const payload = await verify(
        ingresses[(offset + attempt) % ingresses.length],
        room,
        requestTimeoutMs,
      );
      onAttempt?.(attempt, Math.round(performance.now() - started));
      return payload;
    } catch (error) {
      lastError = error;
      onAttempt?.(attempt, Math.round(performance.now() - started), error);
      attempt++;
      await delay(Math.min(1000, 100 + attempt * 100));
    }
  }
  throw lastError ?? new Error(`verification recovery timed out for ${room}`);
}

async function verify(
  ingress: string,
  room: string,
  timeoutMs: number,
): Promise<VerifyPayload> {
  const url = new URL(
    `/rooms/${encodeURIComponent(room)}/verify`,
    withTrailingSlash(ingress),
  );
  const response = await fetch(url, {
    signal: AbortSignal.timeout(timeoutMs),
  });
  if (!response.ok) {
    throw new Error(`HTTP ${response.status}`);
  }
  return await response.json() as VerifyPayload;
}

export function sameLedger(left: VerifyPayload, right: VerifyPayload): boolean {
  return left.count === right.count &&
    left.final_sequence === right.final_sequence &&
    left.rolling_checksum === right.rolling_checksum &&
    left.retained_heap_bytes === right.retained_heap_bytes;
}

export function distribution(values: number[]): Distribution | null {
  if (values.length === 0) return null;
  const sorted = [...values].sort((left, right) => left - right);
  const percentile = (fraction: number) =>
    sorted[Math.max(0, Math.ceil(sorted.length * fraction) - 1)];
  return {
    p50: percentile(0.50),
    p95: percentile(0.95),
    p99: percentile(0.99),
    max: sorted[sorted.length - 1],
  };
}

export function parseOptions(args: string[]): ProbeOptions {
  const options: ProbeOptions = {
    manifest: "",
    results: ".state/fault-probe.jsonl",
    durationMs: 300_000,
    requestRate: 200,
    concurrency: 64,
    requestTimeoutMs: 20_000,
    recoveryTimeoutMs: 120_000,
    maxRecoveryP99Ms: null,
    excludedIngresses: [],
  };
  for (let index = 0; index < args.length; index++) {
    const flag = args[index];
    const value = () => {
      const result = args[++index];
      if (result === undefined) throw new Error(`${flag} requires a value`);
      return result;
    };
    switch (flag) {
      case "--manifest":
        options.manifest = value();
        break;
      case "--results":
        options.results = value();
        break;
      case "--duration-seconds":
        options.durationMs = positiveNumber(value(), flag) * 1000;
        break;
      case "--request-rate":
        options.requestRate = positiveNumber(value(), flag);
        break;
      case "--concurrency":
        options.concurrency = positiveInteger(value(), flag);
        break;
      case "--request-timeout-ms":
        options.requestTimeoutMs = positiveInteger(value(), flag);
        break;
      case "--recovery-timeout-seconds":
        options.recoveryTimeoutMs = positiveNumber(value(), flag) * 1000;
        break;
      case "--max-recovery-p99-ms":
        options.maxRecoveryP99Ms = positiveInteger(value(), flag);
        break;
      case "--exclude-ingress":
        options.excludedIngresses.push(nonNegativeInteger(value(), flag));
        break;
      default:
        throw new Error(`unknown option: ${flag}`);
    }
  }
  if (options.manifest === "") throw new Error("--manifest is required");
  if (options.concurrency > 512) throw new Error("--concurrency must be <= 512");
  if (new Set(options.excludedIngresses).size !== options.excludedIngresses.length) {
    throw new Error("--exclude-ingress values must be unique");
  }
  return options;
}

async function mapLimit<T>(
  values: T[],
  concurrency: number,
  operation: (value: T, index: number) => Promise<void>,
) {
  let next = 0;
  await Promise.all(
    Array.from({ length: Math.min(concurrency, values.length) }, async () => {
      while (true) {
        const index = next++;
        if (index >= values.length) return;
        await operation(values[index], index);
      }
    }),
  );
}

function failureName(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  const status = /^HTTP (\d+)$/.exec(message)?.[1];
  return status === undefined ? "transport" : `http_${status}`;
}

function failure(error: unknown) {
  return {
    name: failureName(error),
    message: error instanceof Error ? error.message : String(error),
  };
}

function withTrailingSlash(value: string): string {
  return value.endsWith("/") ? value : `${value}/`;
}

function positiveInteger(value: string, flag: string): number {
  const parsed = Number(value);
  if (!Number.isSafeInteger(parsed) || parsed <= 0) {
    throw new Error(`${flag} must be a positive integer`);
  }
  return parsed;
}

function positiveNumber(value: string, flag: string): number {
  const parsed = Number(value);
  if (!Number.isFinite(parsed) || parsed <= 0) {
    throw new Error(`${flag} must be positive`);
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

function delay(ms: number) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}
