/// <reference lib="deno.worker" />
// One shard of the standing workload mix. The worker keeps separate ledgers
// for logical operations and transport attempts. A retry can therefore hide
// a brief backend outage without hiding that outage from the measurements.

import { executeWithRetry, operationId, retryableFailure, writePath } from "./mix-policy.ts";

interface Start {
  shard: number;
  driverId: string;
  runId: string;
  targets: string[];
  cells: number;
  hotCells: number;
  hotPrefix: string;
  rate: number;
  writeRate: number;
  timeoutMs: number;
  logicalDeadlineMs: number;
  maxAttempts: number;
  rampSeconds: number;
  t0: number;
}

export interface MixSummary {
  second: number;
  logicalOffered: number;
  logicalOk: number;
  logicalFirstAttemptOk: number;
  logicalRetryOk: number;
  logicalFailed: number;
  logicalFailureKinds: Record<string, number>;
  attempts: number;
  attemptsFailed: number;
  attemptKinds: Record<string, number>;
  logicalLatencyUsSum: number;
  logicalLatencyUsMax: number;
}

let cfg: Start;
const summaries = new Map<number, MixSummary>();

const summary = (): MixSummary => {
  const second = Math.floor((Date.now() - cfg.t0) / 1000);
  let value = summaries.get(second);
  if (!value) {
    value = {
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
    };
    summaries.set(second, value);
    for (const [past, done] of summaries) {
      if (past < second) {
        self.postMessage(done);
        summaries.delete(past);
      }
    }
  }
  return value;
};

const increment = (values: Record<string, number>, key: string) => {
  values[key] = (values[key] ?? 0) + 1;
};

let writeSeq = 0;
const request = async () => {
  summary().logicalOffered++;
  const write = Math.random() < cfg.writeRate / cfg.rate;
  const cellIndex = Math.floor(Math.random() * (write ? cfg.hotCells : cfg.cells));
  const cell = write ? `${cfg.hotPrefix}-${cellIndex}` : `mix-${cellIndex}`;
  const path = write
    ? writePath(
      cfg.hotPrefix,
      cellIndex,
      operationId(cfg.driverId, cfg.runId, cfg.shard, writeSeq++),
    )
    : `/w/${cell}`;
  const attemptKinds: Record<string, number> = {};

  const result = await executeWithRetry({
    deadlineMs: cfg.logicalDeadlineMs,
    maxAttempts: cfg.maxAttempts,
    attempt: async (_number, remainingMs) => {
      const target = cfg.targets[Math.floor(Math.random() * cfg.targets.length)];
      try {
        const response = await fetch(`${target}${path}`, {
          signal: AbortSignal.timeout(Math.max(1, Math.min(cfg.timeoutMs, remainingMs))),
        });
        await response.body?.cancel();
        if (response.status === 200) return { ok: true };
        const kind = `http_${response.status}`;
        return { ok: false, kind, retryable: retryableFailure(kind) };
      } catch (error) {
        const kind = error instanceof DOMException && error.name === "TimeoutError"
          ? "timeout"
          : "connect";
        return { ok: false, kind, retryable: true };
      }
    },
    onAttempt: (attempt) => {
      const value = summary();
      value.attempts++;
      if (!attempt.ok) {
        value.attemptsFailed++;
        const kind = attempt.kind ?? "unknown";
        increment(value.attemptKinds, kind);
        increment(attemptKinds, kind);
      }
    },
  });

  const value = summary();
  const latencyUs = Math.round(result.elapsedMs * 1_000);
  value.logicalLatencyUsSum += latencyUs;
  value.logicalLatencyUsMax = Math.max(value.logicalLatencyUsMax, latencyUs);
  if (result.ok) {
    value.logicalOk++;
    if (result.attempts === 1) value.logicalFirstAttemptOk++;
    else value.logicalRetryOk++;
  } else {
    value.logicalFailed++;
    increment(value.logicalFailureKinds, result.finalKind ?? "deadline");
    console.error(JSON.stringify({
      event: "mix_logical_failure",
      schema: 1,
      time_unix_us: Date.now() * 1_000,
      driver_id: cfg.driverId,
      run_id: cfg.runId,
      shard: cfg.shard,
      cell,
      operation: write ? "write" : "read",
      attempts: result.attempts,
      attempt_kinds: attemptKinds,
      final_kind: result.finalKind ?? "deadline",
      elapsed_ms: result.elapsedMs,
    }));
  }
};

self.onmessage = async (event: MessageEvent<Start>) => {
  cfg = event.data;
  const cap = Math.max(64, Math.ceil(cfg.rate * 2 * (cfg.timeoutMs / 1_000)));
  const inflight = new Set<Promise<void>>();
  let count = 0;
  // The ramp keeps a driver restart from activating the whole working set in
  // one second.
  const interval = () => {
    const up = Math.min(1, (Date.now() - cfg.t0) / (cfg.rampSeconds * 1_000));
    return 1_000 / (cfg.rate * Math.max(0.1, up));
  };
  let next = cfg.t0;
  while (true) {
    next += interval();
    const wait = next - Date.now();
    if (wait > 1) await new Promise((resolve) => setTimeout(resolve, wait));
    else if (count % 64 === 0) await new Promise((resolve) => setTimeout(resolve));
    count++;
    if (inflight.size >= cap) {
      const value = summary();
      value.logicalOffered++;
      value.logicalFailed++;
      increment(value.logicalFailureKinds, "overrun");
      continue;
    }
    const promise: Promise<void> = request().finally(() => inflight.delete(promise));
    inflight.add(promise);
  }
};
