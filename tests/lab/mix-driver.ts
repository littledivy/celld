// The standing workload records logical operation outcomes separately from
// individual transport attempts. Each ten-second JSON event is an exact
// client-side ledger that can be exported to Parquet.
//
//   MIX_ORIGIN       one health-checked front door, for example HAProxy
//   MIX_NODES        fallback path to [{name, ip}, ...] for direct traffic
//   MIX_RATE         offered logical operations per second (default 15000)
//   MIX_THREADS      worker shards (default: cpu count - 2)
//   MIX_CELLS        read space size (default 40000)
//   MIX_HOT_CELLS    hot write set size (default 50)
//   MIX_HOT_PREFIX   versioned durable write set (default hot-v2)
//   MIX_WRITE_RATE   durable logical writes per second (default 10)
//   MIX_ATTEMPT_TIMEOUT_MS  one transport attempt (default 25000)
//   MIX_LOGICAL_TIMEOUT_MS  complete retry deadline (default 30000)
//   MIX_MAX_ATTEMPTS bounded attempts per logical operation (default 30)
//
// usage: deno run -A mix-driver.ts

import type { MixSummary } from "./mix-worker.ts";

const origin = Deno.env.get("MIX_ORIGIN");
const targets = origin ? [origin.replace(/\/$/, "")] : (JSON.parse(
  await Deno.readTextFile(Deno.env.get("MIX_NODES") ?? "/root/mix/nodes.json"),
) as { name: string; ip: string }[]).map((node) => `http://${node.ip}:8080`);
const rate = Number(Deno.env.get("MIX_RATE") ?? 15_000);
const threads = Number(
  Deno.env.get("MIX_THREADS") ?? Math.max(2, navigator.hardwareConcurrency - 2),
);
const cells = Number(Deno.env.get("MIX_CELLS") ?? 40_000);
const hotCells = Number(Deno.env.get("MIX_HOT_CELLS") ?? 50);
const hotPrefix = Deno.env.get("MIX_HOT_PREFIX") ?? "hot-v2";
const writeRate = Number(Deno.env.get("MIX_WRITE_RATE") ?? 10);
const timeoutMs = Number(Deno.env.get("MIX_ATTEMPT_TIMEOUT_MS") ?? 25_000);
const logicalDeadlineMs = Number(Deno.env.get("MIX_LOGICAL_TIMEOUT_MS") ?? 30_000);
const maxAttempts = Number(Deno.env.get("MIX_MAX_ATTEMPTS") ?? 30);
const driverId = Deno.env.get("MIX_DRIVER_ID") ?? Deno.env.get("HOSTNAME") ?? "unknown";
const region = Deno.env.get("MIX_REGION") ?? "unknown";
const commit = Deno.env.get("MIX_COMMIT") ?? "unknown";
const runId = crypto.randomUUID();

const emptySummary = (second: number): MixSummary => ({
  second,
  logicalOffered: 0,
  logicalOk: 0,
  logicalFirstAttemptOk: 0,
  logicalRetryOk: 0,
  logicalFailed: 0,
  logicalFailureKinds: {},
  attempts: 0,
  attemptsFailed: 0,
  attemptKinds: {},
  logicalLatencyUsSum: 0,
  logicalLatencyUsMax: 0,
});

const addKinds = (into: Record<string, number>, from: Record<string, number>) => {
  for (const [kind, count] of Object.entries(from)) {
    into[kind] = (into[kind] ?? 0) + count;
  }
};

const t0 = Date.now() + 250;
const merged = new Map<number, MixSummary>();
for (let shard = 0; shard < threads; shard++) {
  const worker = new Worker(new URL("./mix-worker.ts", import.meta.url), {
    type: "module",
  });
  worker.onmessage = (event: MessageEvent<MixSummary>) => {
    const source = event.data;
    let value = merged.get(source.second);
    if (!value) {
      value = emptySummary(source.second);
      merged.set(source.second, value);
    }
    value.logicalOffered += source.logicalOffered;
    value.logicalOk += source.logicalOk;
    value.logicalFirstAttemptOk += source.logicalFirstAttemptOk;
    value.logicalRetryOk += source.logicalRetryOk;
    value.logicalFailed += source.logicalFailed;
    addKinds(value.logicalFailureKinds, source.logicalFailureKinds);
    value.attempts += source.attempts;
    value.attemptsFailed += source.attemptsFailed;
    addKinds(value.attemptKinds, source.attemptKinds);
    value.logicalLatencyUsSum += source.logicalLatencyUsSum;
    value.logicalLatencyUsMax = Math.max(
      value.logicalLatencyUsMax,
      source.logicalLatencyUsMax,
    );
  };
  worker.postMessage({
    shard,
    driverId,
    runId,
    targets,
    cells,
    hotCells,
    hotPrefix,
    rate: rate / threads,
    writeRate: writeRate / threads,
    timeoutMs,
    logicalDeadlineMs,
    maxAttempts,
    rampSeconds: 120,
    t0,
  });
}

console.error(JSON.stringify({
  event: "mix_start",
  schema: 1,
  time_unix_us: Date.now() * 1_000,
  driver_id: driverId,
  run_id: runId,
  region,
  commit,
  origin: targets.join(","),
  logical_rate: rate,
  threads,
  cells,
  hot_cells: hotCells,
  hot_prefix: hotPrefix,
  write_rate: writeRate,
  attempt_timeout_ms: timeoutMs,
  logical_timeout_ms: logicalDeadlineMs,
  max_attempts: maxAttempts,
}));

let emittedThrough = -1;
setInterval(() => {
  const now = Math.floor((Date.now() - t0) / 1_000);
  // Leave one complete second for every worker to publish its shard summary.
  const through = now - 2;
  const from = emittedThrough + 1;
  if (through < from) return;
  const value = emptySummary(from);
  for (let second = from; second <= through; second++) {
    const source = merged.get(second);
    if (!source) continue;
    value.logicalOffered += source.logicalOffered;
    value.logicalOk += source.logicalOk;
    value.logicalFirstAttemptOk += source.logicalFirstAttemptOk;
    value.logicalRetryOk += source.logicalRetryOk;
    value.logicalFailed += source.logicalFailed;
    addKinds(value.logicalFailureKinds, source.logicalFailureKinds);
    value.attempts += source.attempts;
    value.attemptsFailed += source.attemptsFailed;
    addKinds(value.attemptKinds, source.attemptKinds);
    value.logicalLatencyUsSum += source.logicalLatencyUsSum;
    value.logicalLatencyUsMax = Math.max(
      value.logicalLatencyUsMax,
      source.logicalLatencyUsMax,
    );
  }
  emittedThrough = through;
  for (const [second] of merged) {
    if (second <= emittedThrough) merged.delete(second);
  }
  console.error(JSON.stringify({
    event: "mix_window",
    schema: 1,
    time_unix_us: Date.now() * 1_000,
    window_start_second: from,
    window_end_second: through,
    window_seconds: through - from + 1,
    driver_id: driverId,
    run_id: runId,
    region,
    commit,
    origin: targets.join(","),
    logical_offered: value.logicalOffered,
    logical_ok: value.logicalOk,
    logical_first_attempt_ok: value.logicalFirstAttemptOk,
    logical_retry_ok: value.logicalRetryOk,
    logical_failed: value.logicalFailed,
    logical_failure_kinds: value.logicalFailureKinds,
    attempts_total: value.attempts,
    attempts_failed: value.attemptsFailed,
    attempt_kinds: value.attemptKinds,
    logical_latency_us_sum: value.logicalLatencyUsSum,
    logical_latency_us_max: value.logicalLatencyUsMax,
  }));
}, 10_000);
