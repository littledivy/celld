interface Options {
  example: "hello" | "webapi" | "counter" | "async" | "body" | "router" | "wsecho" | "alarm";
  ingresses: string[];
  requests: number;
  concurrency: number;
  actors: number;
  timeoutMs: number;
  prefix: string;
  upstreamHost?: string;
  upstreamPort: number;
  results?: string;
}

interface ProbeContext {
  options: Options;
  requests: number;
  completed: number;
  latencies: number[];
}

interface Check {
  name: string;
  passed: boolean;
  detail?: unknown;
  error?: string;
}

if (import.meta.main) {
  const options = parseOptions(Deno.args);
  const context: ProbeContext = { options, requests: 0, completed: 0, latencies: [] };
  let upstream: Deno.HttpServer | undefined;
  if (options.example === "async") {
    if (options.upstreamHost === undefined) {
      throw new Error("async probe requires --upstream-host");
    }
    upstream = Deno.serve(
      { hostname: "0.0.0.0", port: options.upstreamPort, onListen: () => {} },
      () => new Response("controlled-upstream-body"),
    );
  }

  const startedAt = new Date().toISOString();
  const started = performance.now();
  let checks: Check[];
  try {
    checks = await runProbe(context);
  } finally {
    await upstream?.shutdown();
  }
  const failures = checks.filter((check) => !check.passed).length;
  const summary = {
    schema: 1,
    example: options.example,
    prefix: options.prefix,
    started_at: startedAt,
    elapsed_ms: round(performance.now() - started),
    ingresses: options.ingresses.length,
    requested_load_requests: options.requests,
    actors: options.actors,
    requests: context.requests,
    completed_requests: context.completed,
    failures,
    latency_ms: distribution(context.latencies),
    checks,
  };
  const encoded = `${JSON.stringify(summary, null, 2)}\n`;
  console.log(encoded.trimEnd());
  if (options.results !== undefined) await Deno.writeTextFile(options.results, encoded);
  if (failures > 0) Deno.exitCode = 1;
}

async function runProbe(context: ProbeContext): Promise<Check[]> {
  const checks: Check[] = [];
  const check = async (name: string, operation: () => Promise<unknown>) => {
    console.log(JSON.stringify({ type: "phase", phase: name, state: "start" }));
    try {
      checks.push({ name, passed: true, detail: await operation() });
    } catch (error) {
      checks.push({ name, passed: false, error: failureKey(error) });
    }
    console.log(JSON.stringify({
      type: "phase",
      phase: name,
      state: "end",
      passed: checks.at(-1)!.passed,
    }));
  };

  switch (context.options.example) {
    case "hello":
      await check("exact responses", () => probeHello(context));
      break;
    case "webapi":
      await check("web platform values", () => probeWebApi(context));
      break;
    case "counter":
      await check("gap-free serialized counter", () => probeCounter(context));
      break;
    case "async":
      await check("timer event-loop progress", () => probeAsyncTimer(context));
      await check("controlled outbound fetch", () => probeAsyncFetch(context));
      await check("gap-free async storage", () => probeAsyncCounter(context));
      break;
    case "body":
      await check("exact bodies and per-cell sums", () => probeBody(context));
      break;
    case "router":
      await check("independent gap-free routes", () => probeRouter(context));
      break;
    case "wsecho":
      await check("websocket upgrade and durable count", () => probeWebSocket(context));
      break;
    case "alarm":
      await check("one arm produces one firing", () => probeAlarm(context));
      break;
  }
  return checks;
}

async function probeHello(context: ProbeContext) {
  await runLoad(context, async (index, ingress) => {
    const url = new URL(`/hello-${index}`, ingress);
    url.searchParams.set("probe", context.options.prefix);
    const response = await fetchText(context, url);
    const expected = `Hello from cells! url=${runtimeRequestUrl(url)}`;
    if (response !== expected) throw new Error(`response mismatch: ${response.slice(0, 300)}`);
  });
  return { exact_responses: context.options.requests };
}

async function probeWebApi(context: ProbeContext) {
  await runLoad(context, async (index, ingress) => {
    const url = new URL(`/web-${index}`, ingress);
    url.searchParams.set("foo", `${context.options.prefix}-${index}`);
    const payload = await fetchJson(context, url) as Record<string, unknown>;
    const expected = {
      pathname: `/web-${index}`,
      search: `?foo=${context.options.prefix}-${index}`,
      query_foo: `${context.options.prefix}-${index}`,
      encoded_len: 5,
      b64: "aGVsbG8=",
      back: "hello",
      header: "1, 2",
      protocol: "http:",
      host: "cell",
    };
    if (JSON.stringify(payload) !== JSON.stringify(expected)) {
      throw new Error(`response mismatch: ${JSON.stringify(payload)}`);
    }
  });
  return { exact_responses: context.options.requests };
}

async function probeCounter(context: ProbeContext) {
  const baseline = await fetchJson(
    context,
    new URL(`/${context.options.prefix}-baseline`, context.options.ingresses[0]),
  ) as { n: number };
  const values = await mapLoad(context, async (_index, ingress) => {
    const payload = await fetchJson(context, new URL("/", ingress)) as { n: number };
    return payload.n;
  });
  assertGapFree(values, baseline.n + 1, context.options.requests, "counter");
  return { baseline: baseline.n, final: baseline.n + context.options.requests };
}

async function probeAsyncTimer(context: ProbeContext) {
  const values = await Promise.all(context.options.ingresses.map(async (ingress) => {
    const payload = await fetchJson(context, new URL("/timer", ingress)) as { waitedMs: number };
    if (!Number.isFinite(payload.waitedMs) || payload.waitedMs < 20) {
      throw new Error(`timer returned ${JSON.stringify(payload)}`);
    }
    return payload.waitedMs;
  }));
  return { waited_ms: distribution(values) };
}

async function probeAsyncFetch(context: ProbeContext) {
  const upstream = `http://${context.options.upstreamHost}:${context.options.upstreamPort}/probe`;
  const values = await Promise.all(context.options.ingresses.map(async (ingress) => {
    const url = new URL("/fetch", ingress);
    url.searchParams.set("url", upstream);
    const payload = await fetchJson(context, url) as { status: number; len: number };
    if (payload.status !== 200 || payload.len !== 24) {
      throw new Error(`outbound fetch returned ${JSON.stringify(payload)}`);
    }
    return payload;
  }));
  return { upstream, responses: values.length };
}

async function probeAsyncCounter(context: ProbeContext) {
  const baseline = await fetchJson(
    context,
    new URL(`/${context.options.prefix}-baseline`, context.options.ingresses[0]),
  ) as { n: number };
  const values = await mapLoad(context, async (_index, ingress) => {
    const payload = await fetchJson(context, new URL("/", ingress)) as { n: number };
    return payload.n;
  });
  assertGapFree(values, baseline.n + 1, context.options.requests, "async counter");
  return { baseline: baseline.n, final: baseline.n + context.options.requests };
}

async function probeBody(context: ProbeContext) {
  const population = await measurePhase(
    context,
    "population",
    () =>
      mapLimit(
        Array.from({ length: context.options.actors }, (_, actor) => actor),
        context.options.concurrency,
        async (actor) => {
          const url = new URL(`/${context.options.prefix}-${actor}`, ingressFor(context, actor));
          const payload = await fetchJson(context, url, {
            method: "POST",
            body: JSON.stringify({ n: 0, marker: `baseline-${actor}` }),
          }) as { echoed: { marker: string }; sum: number };
          if (payload.echoed.marker !== `baseline-${actor}`) {
            throw new Error(`baseline echo ${actor}`);
          }
          return payload.sum;
        },
      ),
  );
  const baselines = population.value;
  const values = Array.from({ length: context.options.actors }, () => [] as number[]);
  const verification = await measurePhase(
    context,
    "verification",
    () =>
      runLoad(context, async (index, ingress) => {
        const actor = index % context.options.actors;
        const marker = `${context.options.prefix}-${index}`;
        const payload = await fetchJson(
          context,
          new URL(`/${context.options.prefix}-${actor}`, ingress),
          { method: "POST", body: JSON.stringify({ n: 1, marker }) },
        ) as { echoed: { n: number; marker: string }; sum: number };
        if (payload.echoed.n !== 1 || payload.echoed.marker !== marker) {
          throw new Error(`echo mismatch for ${marker}: ${JSON.stringify(payload)}`);
        }
        values[actor].push(payload.sum);
      }),
  );
  for (let actor = 0; actor < values.length; actor++) {
    assertGapFree(values[actor], baselines[actor] + 1, values[actor].length, `body actor ${actor}`);
  }
  return {
    actors: context.options.actors,
    exact_responses: context.options.requests,
    phases: { population: population.metrics, verification: verification.metrics },
  };
}

async function probeRouter(context: ProbeContext) {
  const population = await measurePhase(
    context,
    "population",
    () =>
      mapLimit(
        Array.from({ length: context.options.actors }, (_, actor) => actor),
        context.options.concurrency,
        async (actor) => {
          const name = `${context.options.prefix}-${actor}`;
          const payload = await fetchJson(
            context,
            new URL(`/${name}`, ingressFor(context, actor)),
          ) as { name: string; n: number };
          if (payload.name !== name) throw new Error(`route mismatch for ${name}`);
          return payload.n;
        },
      ),
  );
  const baselines = population.value;
  const values = Array.from({ length: context.options.actors }, () => [] as number[]);
  const verification = await measurePhase(
    context,
    "verification",
    () =>
      runLoad(context, async (index, ingress) => {
        const actor = index % context.options.actors;
        const name = `${context.options.prefix}-${actor}`;
        const payload = await fetchJson(context, new URL(`/${name}`, ingress)) as {
          name: string;
          n: number;
        };
        if (payload.name !== name) throw new Error(`route mismatch for ${name}`);
        values[actor].push(payload.n);
      }),
  );
  for (let actor = 0; actor < values.length; actor++) {
    assertGapFree(
      values[actor],
      baselines[actor] + 1,
      values[actor].length,
      `router actor ${actor}`,
    );
  }
  return {
    actors: context.options.actors,
    exact_responses: context.options.requests,
    phases: { population: population.metrics, verification: verification.metrics },
  };
}

async function probeWebSocket(context: ProbeContext) {
  const ingress = context.options.ingresses[0];
  const url = new URL("/", ingress);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  const socket = new WebSocket(url);
  await socketEvent(socket, "open", context.options.timeoutMs);
  const counts: number[] = [];
  try {
    for (let index = 0; index < context.options.requests; index++) {
      const marker = `${context.options.prefix}-${index}`;
      const response = socketEvent(socket, "message", context.options.timeoutMs) as Promise<
        MessageEvent
      >;
      socket.send(marker);
      const event = await response;
      const payload = JSON.parse(String(event.data)) as { echo: string; count: number };
      if (payload.echo !== marker) throw new Error(`echo mismatch: ${JSON.stringify(payload)}`);
      counts.push(payload.count);
    }
  } finally {
    socket.close(1000, "probe complete");
  }
  assertGapFree(counts, counts[0], counts.length, "websocket count");
  return { first_count: counts[0], final_count: counts.at(-1), echoes: counts.length };
}

async function probeAlarm(context: ProbeContext) {
  const ingress = context.options.ingresses[0];
  const before = await fetchJson(context, new URL("/", ingress)) as {
    fires: number;
    pendingAlarm: number | null;
  };
  const armed = await fetchJson(context, new URL("/arm", ingress)) as {
    armed: boolean;
    at: number;
  };
  if (armed.armed !== true || !Number.isFinite(armed.at)) {
    throw new Error(`arm failed: ${JSON.stringify(armed)}`);
  }
  const deadline = performance.now() + Math.max(10_000, context.options.timeoutMs);
  while (performance.now() < deadline) {
    await new Promise((resolve) => setTimeout(resolve, 100));
    const after = await fetchJson(context, new URL("/", ingress)) as {
      fires: number;
      pendingAlarm: number | null;
    };
    if (after.fires === before.fires + 1 && after.pendingAlarm === null) {
      return { before: before.fires, after: after.fires, armed_at: armed.at };
    }
    if (after.fires > before.fires + 1) {
      throw new Error(`alarm duplicated: ${JSON.stringify(after)}`);
    }
  }
  throw new Error(`alarm did not fire once after baseline ${before.fires}`);
}

async function runLoad(
  context: ProbeContext,
  operation: (index: number, ingress: string) => Promise<void>,
) {
  await mapLimit(
    Array.from({ length: context.options.requests }, (_, index) => index),
    context.options.concurrency,
    async (index) => await operation(index, ingressFor(context, index)),
  );
}

async function mapLoad<T>(
  context: ProbeContext,
  operation: (index: number, ingress: string) => Promise<T>,
) {
  return await mapLimit(
    Array.from({ length: context.options.requests }, (_, index) => index),
    context.options.concurrency,
    async (index) => await operation(index, ingressFor(context, index)),
  );
}

async function fetchJson(context: ProbeContext, url: URL, init?: RequestInit) {
  const body = await fetchText(context, url, init);
  try {
    return JSON.parse(body);
  } catch {
    throw new Error(`non-JSON response from ${url}: ${body.slice(0, 300)}`);
  }
}

async function fetchText(context: ProbeContext, url: URL, init?: RequestInit) {
  const started = performance.now();
  context.requests++;
  try {
    const response = await fetch(url, {
      ...init,
      signal: AbortSignal.timeout(context.options.timeoutMs),
    });
    const body = await response.text();
    context.latencies.push(performance.now() - started);
    if (!response.ok) throw new Error(`${response.status} ${url}: ${body.slice(0, 300)}`);
    return body;
  } finally {
    context.completed++;
    if (context.completed % 100 === 0) {
      console.log(JSON.stringify({
        type: "progress",
        completed_requests: context.completed,
        attempted_requests: context.requests,
      }));
    }
  }
}

export async function measurePhase<T>(
  context: Pick<ProbeContext, "requests" | "completed" | "latencies">,
  name: string,
  operation: () => Promise<T>,
) {
  const started = performance.now();
  const requestStart = context.requests;
  const completedStart = context.completed;
  const latencyStart = context.latencies.length;
  console.log(JSON.stringify({ type: "subphase", phase: name, state: "start" }));
  const value = await operation();
  const elapsedMs = performance.now() - started;
  const completed = context.completed - completedStart;
  const metrics = {
    elapsed_ms: round(elapsedMs),
    attempted_requests: context.requests - requestStart,
    completed_requests: completed,
    requests_per_second: round(completed / (elapsedMs / 1000)),
    latency_ms: distribution(context.latencies.slice(latencyStart)),
  };
  console.log(JSON.stringify({ type: "subphase", phase: name, state: "end", ...metrics }));
  return { value, metrics };
}

export function assertGapFree(values: number[], first: number, count: number, label: string) {
  if (values.length !== count) {
    throw new Error(`${label}: expected ${count} values, received ${values.length}`);
  }
  const sorted = [...values].sort((left, right) => left - right);
  for (let index = 0; index < sorted.length; index++) {
    if (sorted[index] !== first + index) {
      throw new Error(`${label}: expected ${first + index} at ${index}, received ${sorted[index]}`);
    }
  }
}

// celld deliberately presents ingress requests to Workers with a stable internal
// origin. The externally addressed path and query string remain observable.
export function runtimeRequestUrl(external: URL) {
  return new URL(`${external.pathname}${external.search}`, "http://cell");
}

export async function mapLimit<T, R>(
  values: T[],
  limit: number,
  operation: (value: T) => Promise<R>,
) {
  let next = 0;
  let firstError: unknown;
  const results = new Array<R>(values.length);
  await Promise.all(Array.from({ length: Math.min(limit, values.length) }, async () => {
    while (next < values.length && firstError === undefined) {
      const index = next++;
      try {
        results[index] = await operation(values[index]);
      } catch (error) {
        firstError ??= error;
      }
    }
  }));
  if (firstError !== undefined) throw firstError;
  return results;
}

function socketEvent(socket: WebSocket, name: "open" | "message", timeoutMs: number) {
  return new Promise<Event>((resolve, reject) => {
    const timeout = setTimeout(
      () => finish(new DOMException(`${name} timed out`, "TimeoutError")),
      timeoutMs,
    );
    const success = (event: Event) => finish(undefined, event);
    const failure = () => finish(new Error(`websocket failed in state ${socket.readyState}`));
    const finish = (error?: Error, event?: Event) => {
      clearTimeout(timeout);
      socket.removeEventListener(name, success);
      socket.removeEventListener("error", failure);
      socket.removeEventListener("close", failure);
      if (error !== undefined) reject(error);
      else resolve(event!);
    };
    socket.addEventListener(name, success, { once: true });
    socket.addEventListener("error", failure, { once: true });
    socket.addEventListener("close", failure, { once: true });
  });
}

function ingressFor(context: ProbeContext, index: number) {
  return context.options.ingresses[index % context.options.ingresses.length];
}

function distribution(values: number[]) {
  if (values.length === 0) return { count: 0, p50: 0, p95: 0, p99: 0, max: 0 };
  const sorted = [...values].sort((left, right) => left - right);
  const at = (percentile: number) =>
    sorted[Math.min(sorted.length - 1, Math.ceil(percentile * sorted.length) - 1)];
  return {
    count: sorted.length,
    p50: round(at(0.50)),
    p95: round(at(0.95)),
    p99: round(at(0.99)),
    max: round(sorted.at(-1)!),
  };
}

function failureKey(error: unknown) {
  return error instanceof Error
    ? `${error.name}: ${error.message.slice(0, 500)}`
    : `UnknownError: ${String(error).slice(0, 500)}`;
}

function round(value: number) {
  return Math.round(value * 100) / 100;
}

function parseOptions(args: string[]): Options {
  const options: Options = {
    example: "hello",
    ingresses: [],
    requests: 100,
    concurrency: 32,
    actors: 16,
    timeoutMs: 30_000,
    prefix: `example-${Date.now()}`,
    upstreamPort: 19_090,
  };
  const value = (flag: string, index: number) => {
    const result = args[index + 1];
    if (result === undefined) throw new Error(`${flag} requires a value`);
    return result;
  };
  for (let index = 0; index < args.length; index++) {
    const argument = args[index];
    switch (argument) {
      case "--example": {
        const example = value(argument, index++);
        if (!/^(hello|webapi|counter|async|body|router|wsecho|alarm)$/.test(example)) {
          throw new Error(`invalid example: ${example}`);
        }
        options.example = example as Options["example"];
        break;
      }
      case "--ingress":
        options.ingresses.push(normalizeIngress(value(argument, index++)));
        break;
      case "--requests":
        options.requests = positiveInteger(value(argument, index++), argument);
        break;
      case "--concurrency":
        options.concurrency = positiveInteger(value(argument, index++), argument);
        break;
      case "--actors":
        options.actors = positiveInteger(value(argument, index++), argument);
        break;
      case "--timeout-ms":
        options.timeoutMs = positiveInteger(value(argument, index++), argument);
        break;
      case "--prefix":
        options.prefix = value(argument, index++);
        break;
      case "--upstream-host":
        options.upstreamHost = value(argument, index++);
        break;
      case "--upstream-port":
        options.upstreamPort = positiveInteger(value(argument, index++), argument);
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
