export interface Options {
  ingresses: string[];
  mode: "smoke" | "waterfall" | "ring" | "websocket";
  durationMs: number;
  concurrency: number;
  actors: number;
  hops: number;
  ringSize: number;
  sockets: number;
  requestTimeoutMs: number;
  prefix: string;
  results?: string;
}

interface ChainPayload {
  ok: boolean;
  prefix: string;
  size: number;
  hops: number;
  final_index: number;
  actor_id: string;
  actor_name: string;
}

interface Distribution {
  count: number;
  p50: number;
  p95: number;
  p99: number;
  max: number;
}

interface GroupObservation {
  requests: number;
  successes: number;
  failures: number;
  inFlight: number;
  maxInFlight: number;
  latencies: number[];
}

if (import.meta.main) {
  const options = parseOptions(Deno.args);
  const summary = options.mode === "smoke"
    ? await smoke(options)
    : options.mode === "websocket"
    ? await websocketBenchmark(options)
    : await chainBenchmark(options);
  const encoded = `${JSON.stringify(summary, null, 2)}\n`;
  console.log(encoded.trimEnd());
  if (options.results !== undefined) {
    await Deno.writeTextFile(options.results, encoded);
  }
  if ((summary as { failures?: number }).failures) Deno.exitCode = 1;
}

async function smoke(options: Options) {
  const cases = [
    { path: "/self", size: 1, hops: 1, finalIndex: 0 },
    { path: "/pair", size: 2, hops: 1, finalIndex: 1 },
    { path: "/cycle", size: 2, hops: 2, finalIndex: 0 },
  ];
  const results: Record<string, unknown>[] = [];
  const placements: Record<string, unknown>[] = [];
  for (let ingressIndex = 0; ingressIndex < options.ingresses.length; ingressIndex++) {
    const ingress = options.ingresses[ingressIndex];
    const peerIngress = options.ingresses[(ingressIndex + 1) % options.ingresses.length];
    const invokeIngress = options.ingresses[(ingressIndex + 2) % options.ingresses.length];
    const health = await fetchJson(
      new URL("/health", ingress),
      options.requestTimeoutMs,
    ) as { ok?: boolean; workload?: string };
    if (health.ok !== true || health.workload !== "actor-bench-v1") {
      throw new Error(`unexpected health response from ${ingress}: ${JSON.stringify(health)}`);
    }
    for (const testCase of cases) {
      const prefix = `${options.prefix}-s${ingressIndex}-${testCase.path.slice(1)}`;
      if (testCase.size === 2) {
        for (const [current, placementIngress] of [ingress, peerIngress].entries()) {
          const payload = await touch(
            placementIngress,
            prefix,
            testCase.size,
            current,
            options.requestTimeoutMs,
          );
          placements.push({
            prefix,
            current,
            requested_ingress: placementIngress,
            actor_id: payload.actor_id,
            actor_name: payload.actor_name,
          });
        }
      }
      const url = new URL(testCase.path, invokeIngress);
      url.searchParams.set("prefix", prefix);
      const phases = testCase.size === 1
        ? ["cold", "hot"] as const
        : ["warm_first", "warm_repeat"] as const;
      for (const phase of phases) {
        const started = performance.now();
        const payload = await fetchJson(url, options.requestTimeoutMs) as ChainPayload;
        const latencyMs = performance.now() - started;
        assertChain(payload, {
          prefix,
          size: testCase.size,
          hops: testCase.hops,
          finalIndex: testCase.finalIndex,
        });
        results.push({
          actor_a_ingress: ingress,
          actor_b_ingress: testCase.size === 2 ? peerIngress : ingress,
          invoke_ingress: invokeIngress,
          case: testCase.path.slice(1),
          phase,
          latency_ms: round(latencyMs),
          ...payload,
        });
      }
    }
  }
  return {
    schema: 1,
    mode: "smoke",
    passed: true,
    prefix: options.prefix,
    ingresses: options.ingresses.length,
    checks: results.length,
    placements,
    results,
  };
}

async function touch(
  ingress: string,
  prefix: string,
  size: number,
  current: number,
  timeoutMs: number,
) {
  const url = new URL("/touch", ingress);
  url.searchParams.set("prefix", prefix);
  url.searchParams.set("size", String(size));
  url.searchParams.set("current", String(current));
  const payload = await fetchJson(url, timeoutMs) as ChainPayload;
  assertChain(payload, { prefix, size, hops: 0, finalIndex: current });
  return payload;
}

export async function chainBenchmark(options: Options) {
  const startedAt = new Date().toISOString();
  const benchmarkStarted = performance.now();
  const deadline = benchmarkStarted + options.durationMs;
  const latencies: number[] = [];
  const errors: Record<string, number> = {};
  const errorSamples: Record<string, string[]> = {};
  const groups = Array.from(
    { length: options.actors },
    (): GroupObservation => ({
      requests: 0,
      successes: 0,
      failures: 0,
      inFlight: 0,
      maxInFlight: 0,
      latencies: [],
    }),
  );
  let requestIndex = 0;
  let successes = 0;

  await runBoundedRoundRobin(
    groups.map((_, index) => index),
    options.concurrency,
    () => performance.now() < deadline,
    async (actorGroup, sequence) => {
      requestIndex++;
      const index = sequence;
      const ingress = options.ingresses[index % options.ingresses.length];
      const group = groups[actorGroup];
      group.requests++;
      group.inFlight++;
      group.maxInFlight = Math.max(group.maxInFlight, group.inFlight);
      const prefix = `${options.prefix}-${actorGroup}`;
      const url = new URL(`/${options.mode}`, ingress);
      url.searchParams.set("prefix", prefix);
      url.searchParams.set("hops", String(options.hops));
      const expectedSize = options.mode === "waterfall" ? options.hops + 1 : options.ringSize;
      if (options.mode === "ring") url.searchParams.set("size", String(options.ringSize));

      const requestStarted = performance.now();
      try {
        const payload = await fetchJson(url, options.requestTimeoutMs) as ChainPayload;
        assertChain(payload, {
          prefix,
          size: expectedSize,
          hops: options.hops,
          finalIndex: options.hops % expectedSize,
        });
        const latency = performance.now() - requestStarted;
        latencies.push(latency);
        group.latencies.push(latency);
        group.successes++;
        successes++;
      } catch (error) {
        group.failures++;
        recordFailure(errors, errorSamples, error);
      } finally {
        group.inFlight--;
      }
    },
  );

  const elapsedMs = performance.now() - benchmarkStarted;
  return {
    schema: 4,
    mode: options.mode,
    prefix: options.prefix,
    started_at: startedAt,
    offered_duration_ms: options.durationMs,
    elapsed_ms: elapsedMs,
    drain_ms: Math.max(0, elapsedMs - options.durationMs),
    concurrency: options.concurrency,
    scheduler: "closed_loop_per_group",
    actors: options.actors,
    hops: options.hops,
    ring_size: options.mode === "ring" ? options.ringSize : undefined,
    requests: requestIndex,
    successes,
    failures: requestIndex - successes,
    errors,
    error_samples: errorSamples,
    requests_per_second: round(successes / (options.durationMs / 1000)),
    latency_ms: distribution(latencies),
    group_fairness: summarizeGroupObservations(groups),
  };
}

export function summarizeGroupObservations(groups: GroupObservation[]) {
  const attempted = groups.filter((group) => group.requests > 0);
  const succeeded = groups.filter((group) => group.successes > 0);
  const starved = groups.flatMap((group, index) => group.successes === 0 ? [index] : []);
  const overlapped = groups.flatMap((group, index) => group.maxInFlight > 1 ? [index] : []);
  const slowest = groups
    .map((group, index) => ({
      group: index,
      requests: group.requests,
      successes: group.successes,
      failures: group.failures,
      max_in_flight: group.maxInFlight,
      latency_p99_ms: distribution([...group.latencies]).p99,
    }))
    .sort((left, right) =>
      left.successes - right.successes ||
      left.requests - right.requests ||
      right.failures - left.failures ||
      right.latency_p99_ms - left.latency_p99_ms ||
      left.group - right.group
    )
    .slice(0, 20);
  return {
    groups: groups.length,
    groups_attempted: attempted.length,
    groups_succeeded: succeeded.length,
    groups_starved: starved.length,
    starved_group_sample: starved.slice(0, 100),
    starved_group_sample_truncated: starved.length > 100,
    groups_overlapped: overlapped.length,
    overlapped_group_sample: overlapped.slice(0, 100),
    overlapped_group_sample_truncated: overlapped.length > 100,
    requests_per_group: distribution(groups.map((group) => group.requests)),
    successes_per_group: distribution(groups.map((group) => group.successes)),
    failures_per_group: distribution(groups.map((group) => group.failures)),
    max_in_flight_per_group: distribution(groups.map((group) => group.maxInFlight)),
    successful_latency_p99_ms: distribution(
      succeeded.map((group) => distribution([...group.latencies]).p99),
    ),
    least_progress_groups: slowest,
  };
}

async function websocketBenchmark(options: Options) {
  const sockets: WebSocket[] = [];
  const connectMs: number[] = [];
  const readyMs: number[] = [];
  const rttMs: number[] = [];
  const errors: Record<string, number> = {};
  const errorSamples: Record<string, string[]> = {};

  const connections = await mapLimitSettled(
    Array.from({ length: options.sockets }, (_, index) => index),
    options.concurrency,
    async (index) => {
      const ingress = options.ingresses[index % options.ingresses.length];
      const url = new URL("/ws", ingress);
      url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
      url.searchParams.set("name", `${options.prefix}-ws-${index % options.actors}`);
      return await openWebSocket(url, options.requestTimeoutMs);
    },
  );
  let connectionFailures = 0;
  for (const connection of connections) {
    if (connection.status === "fulfilled") {
      sockets.push(connection.value.socket);
      connectMs.push(connection.value.openMs);
      readyMs.push(connection.value.readyMs);
    } else {
      recordFailure(errors, errorSamples, connection.reason);
      connectionFailures++;
    }
  }

  const deadline = performance.now() + options.durationMs;
  let sequence = 0;
  const failedSockets = new Set<WebSocket>();
  const echoSockets = sockets.map((socket, socketIndex) => ({ socket, socketIndex }));
  await runBoundedRoundRobin(
    echoSockets,
    options.concurrency,
    () => performance.now() < deadline,
    async ({ socket, socketIndex }) => {
      if (socket.readyState !== WebSocket.OPEN || failedSockets.has(socket)) return;
      const payload = `${socketIndex}:${sequence++}:${crypto.randomUUID()}`;
      const started = performance.now();
      try {
        await echo(socket, payload, options.requestTimeoutMs);
        rttMs.push(performance.now() - started);
      } catch (error) {
        recordFailure(errors, errorSamples, error);
        failedSockets.add(socket);
      }
    },
  );
  for (const socket of sockets) socket.close(1000, "benchmark complete");

  const echoFailures = failedSockets.size;
  const failures = connectionFailures + echoFailures;
  return {
    schema: 2,
    mode: "websocket",
    prefix: options.prefix,
    sockets_requested: options.sockets,
    sockets_opened: sockets.length,
    actors: options.actors,
    duration_ms: options.durationMs,
    echo_concurrency: Math.min(options.concurrency, sockets.length),
    echoes: rttMs.length,
    failures,
    connection_failures: connectionFailures,
    echo_failures: echoFailures,
    errors,
    error_samples: errorSamples,
    connection_open_ms: distribution(connectMs),
    connection_ready_ms: distribution(readyMs),
    round_trip_ms: distribution(rttMs),
  };
}

export async function runBoundedRoundRobin<T>(
  values: T[],
  concurrency: number,
  shouldContinue: () => boolean,
  visit: (value: T, sequence: number) => Promise<void>,
) {
  if (values.length === 0) return;
  const workers = Math.min(concurrency, values.length);
  // Only available values live in this fixed-size FIFO. A visitor returns its
  // value after completion, so the same ring/socket can never overlap itself.
  // Initial values stay ahead of repeats, preventing a fast worker partition
  // from cycling while a slow partition starves values it has not reached.
  const available = [...values];
  let head = 0;
  let tail = 0;
  let availableCount = values.length;
  let sequence = 0;
  await Promise.all(
    Array.from({ length: workers }, async () => {
      while (shouldContinue()) {
        // Every worker returns one value before taking another, so with at most
        // values.length workers the queue cannot be empty at this point.
        if (availableCount === 0) throw new Error("round-robin queue underflow");
        const value = available[head];
        head = (head + 1) % available.length;
        availableCount--;
        try {
          await visit(value, sequence++);
        } finally {
          available[tail] = value;
          tail = (tail + 1) % available.length;
          availableCount++;
        }
      }
    }),
  );
}

async function openWebSocket(url: URL, timeoutMs: number) {
  const started = performance.now();
  const socket = new WebSocket(url);
  try {
    await event(socket, "open", timeoutMs);
    const openMs = performance.now() - started;
    const message = await event(socket, "message", timeoutMs) as MessageEvent;
    if (message.data !== "ready") {
      throw new Error(`expected ready, received ${String(message.data)}`);
    }
    return { socket, openMs, readyMs: performance.now() - started };
  } catch (error) {
    socket.close();
    throw error;
  }
}

async function echo(socket: WebSocket, payload: string, timeoutMs: number) {
  const response = event(socket, "message", timeoutMs) as Promise<MessageEvent>;
  socket.send(payload);
  const message = await response;
  if (message.data !== payload) {
    throw new Error(`echo mismatch: expected ${payload}, received ${String(message.data)}`);
  }
}

function event(target: WebSocket, name: "open" | "message", timeoutMs: number) {
  return new Promise<Event>((resolve, reject) => {
    const timeout = setTimeout(
      () => finish(new DOMException(`${name} timed out`, "TimeoutError")),
      timeoutMs,
    );
    const success = (value: Event) => finish(undefined, value);
    const failure = () =>
      finish(
        new Error(`websocket ${target.readyState === WebSocket.CLOSED ? "closed" : "failed"}`),
      );
    const finish = (error?: Error, value?: Event) => {
      clearTimeout(timeout);
      target.removeEventListener(name, success);
      target.removeEventListener("error", failure);
      target.removeEventListener("close", failure);
      if (error !== undefined) reject(error);
      else resolve(value!);
    };
    target.addEventListener(name, success, { once: true });
    target.addEventListener("error", failure, { once: true });
    target.addEventListener("close", failure, { once: true });
  });
}

async function fetchJson(url: URL, timeoutMs: number) {
  const signal = AbortSignal.timeout(timeoutMs);
  const response = await fetch(url, { signal });
  const body = await response.text();
  if (!response.ok) {
    throw new Error(`${response.status} ${url}: ${body.slice(0, 500)}`);
  }
  try {
    return JSON.parse(body);
  } catch {
    throw new Error(`non-JSON response from ${url}: ${body.slice(0, 500)}`);
  }
}

function assertChain(
  payload: ChainPayload,
  expected: { prefix: string; size: number; hops: number; finalIndex: number },
) {
  if (
    payload.ok !== true || payload.prefix !== expected.prefix || payload.size !== expected.size ||
    payload.hops !== expected.hops || payload.final_index !== expected.finalIndex ||
    payload.actor_name !== `${expected.prefix}-${expected.finalIndex}` ||
    !/^[0-9a-f]{64}$/.test(payload.actor_id)
  ) {
    throw new Error(
      `chain mismatch: expected ${JSON.stringify(expected)}, received ${JSON.stringify(payload)}`,
    );
  }
}

export async function mapLimitSettled<T, R>(
  values: T[],
  limit: number,
  visit: (value: T) => Promise<R>,
): Promise<PromiseSettledResult<R>[]> {
  let next = 0;
  const results: PromiseSettledResult<R>[] = new Array(values.length);
  await Promise.all(Array.from({ length: Math.min(limit, values.length) }, async () => {
    while (next < values.length) {
      const index = next++;
      try {
        results[index] = { status: "fulfilled", value: await visit(values[index]) };
      } catch (reason) {
        results[index] = { status: "rejected", reason };
      }
    }
  }));
  return results;
}

function distribution(values: number[]): Distribution {
  if (values.length === 0) return { count: 0, p50: 0, p95: 0, p99: 0, max: 0 };
  values.sort((a, b) => a - b);
  const percentile = (value: number) =>
    values[Math.min(values.length - 1, Math.ceil(value * values.length) - 1)];
  return {
    count: values.length,
    p50: round(percentile(0.50)),
    p95: round(percentile(0.95)),
    p99: round(percentile(0.99)),
    max: round(values.at(-1)!),
  };
}

function round(value: number) {
  return Math.round(value * 100) / 100;
}

function failureKey(error: unknown) {
  if (!(error instanceof Error)) return `UnknownError: ${String(error).slice(0, 300)}`;
  return `${error.name}: ${error.message.slice(0, 300)}`;
}

function failureCategory(error: unknown): string {
  if (!(error instanceof Error)) return "unknown";
  const message = error.message;
  if (error.name === "TimeoutError") return "client_timeout";
  if (/timed out waiting for resident c/.test(message)) {
    return "resident_capacity_wait_timeout";
  }
  if (/resident capacity exhausted/.test(message)) return "resident_capacity_exhausted";
  if (/owner is currently unreachable/.test(message)) return "owner_unreachable";
  if (/chain mismatch/.test(message)) return "chain_mismatch";
  if (/non-JSON response/.test(message)) return "non_json_response";
  if (/websocket/i.test(message)) return "websocket_error";
  const status = message.match(/^(\d{3})\s/);
  if (status !== null) return `http_${status[1]}`;
  return error.name === "Error" ? "error" : error.name;
}

export function recordFailure(
  counts: Record<string, number>,
  samples: Record<string, string[]>,
  error: unknown,
): void {
  const category = failureCategory(error);
  counts[category] = (counts[category] ?? 0) + 1;
  const sample = failureKey(error);
  const categorySamples = samples[category] ??= [];
  if (categorySamples.length < 3 && !categorySamples.includes(sample)) {
    categorySamples.push(sample);
  }
}

function parseOptions(args: string[]): Options {
  const options: Options = {
    ingresses: [],
    mode: "smoke",
    durationMs: 30_000,
    concurrency: 32,
    actors: 100,
    hops: 10,
    ringSize: 10,
    sockets: 100,
    requestTimeoutMs: 30_000,
    prefix: `actor-${Date.now()}`,
  };
  const value = (flag: string, index: number) => {
    const result = args[index + 1];
    if (result === undefined) throw new Error(`${flag} requires a value`);
    return result;
  };
  for (let index = 0; index < args.length; index++) {
    const argument = args[index];
    switch (argument) {
      case "--ingress":
        options.ingresses.push(normalizeIngress(value(argument, index++)));
        break;
      case "--mode": {
        const mode = value(argument, index++);
        if (!["smoke", "waterfall", "ring", "websocket"].includes(mode)) {
          throw new Error(`invalid mode: ${mode}`);
        }
        options.mode = mode as Options["mode"];
        break;
      }
      case "--duration-seconds":
        options.durationMs = positiveInteger(value(argument, index++), argument) * 1000;
        break;
      case "--concurrency":
        options.concurrency = positiveInteger(value(argument, index++), argument);
        break;
      case "--actors":
        options.actors = positiveInteger(value(argument, index++), argument);
        break;
      case "--hops":
        options.hops = positiveInteger(value(argument, index++), argument);
        break;
      case "--ring-size":
        options.ringSize = positiveInteger(value(argument, index++), argument);
        break;
      case "--sockets":
        options.sockets = positiveInteger(value(argument, index++), argument);
        break;
      case "--request-timeout-ms":
        options.requestTimeoutMs = positiveInteger(value(argument, index++), argument);
        break;
      case "--prefix":
        options.prefix = value(argument, index++);
        break;
      case "--results":
        options.results = value(argument, index++);
        break;
      default:
        throw new Error(`unknown argument: ${argument}`);
    }
  }
  if (options.ingresses.length === 0) throw new Error("at least one --ingress is required");
  if (!/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,80}$/.test(options.prefix)) {
    throw new Error("--prefix must be a short actor-name-safe value");
  }
  if (options.hops > 256) throw new Error("--hops cannot exceed 256");
  return options;
}

function normalizeIngress(value: string) {
  const url = new URL(value);
  if (!url.pathname.endsWith("/")) url.pathname += "/";
  return url.toString();
}

function positiveInteger(value: string, flag: string) {
  if (!/^[1-9][0-9]*$/.test(value)) throw new Error(`${flag} requires a positive integer`);
  return Number(value);
}
