// A closed-loop load driver that reports only what it verified.
//
// It exists because the off-the-shelf tools count a connection refusal as a
// response: `oha` reports "Success rate: 1.0000" for a wall of 500s, and a
// figure taken from that is fiction. Every sample here is gated on a 200 with
// the body the worker was asked for, and anything else is counted separately
// and reported. A run with failures is not silently averaged into the good
// ones.

export interface Sample {
  /** Offered concurrency for this step. */
  concurrency: number;
  /** Requests that returned 200 with the expected body. */
  ok: number;
  /** Non-200 responses, by status. */
  status: Record<string, number>;
  /** Connection-level failures, by cause. */
  transport: Record<string, number>;
  /** Achieved requests per second, counting verified responses only. */
  rps: number;
  /** Verified-response latency in milliseconds. */
  p50: number;
  p90: number;
  p99: number;
  p999: number;
  max: number;
  elapsedMs: number;
}

const tally = (map: Record<string, number>, key: string) => {
  map[key] = (map[key] ?? 0) + 1;
};

function percentile(sorted: number[], q: number): number {
  if (sorted.length === 0) return NaN;
  const rank = q * (sorted.length - 1);
  const low = Math.floor(rank);
  const high = Math.ceil(rank);
  if (low === high) return sorted[low];
  return sorted[low] + (sorted[high] - sorted[low]) * (rank - low);
}

/**
 * Drive `url` at `concurrency` for `durationMs`, then report.
 *
 * Closed loop on purpose: each worker issues its next request only when the
 * previous one settles, so offered load is bounded by the server's own pace.
 * That is the shape a knee chart wants — an open-loop generator queues without
 * limit and measures the queue rather than the service.
 */
export async function drive(
  url: (index: number) => string,
  concurrency: number,
  durationMs: number,
  verify: (response: Response) => Promise<boolean>,
): Promise<Sample> {
  const latencies: number[] = [];
  const status: Record<string, number> = {};
  const transport: Record<string, number> = {};
  let ok = 0;
  let issued = 0;
  const started = performance.now();
  const deadline = started + durationMs;

  const worker = async () => {
    while (performance.now() < deadline) {
      const index = issued++;
      const at = performance.now();
      try {
        const response = await fetch(url(index), {
          signal: AbortSignal.timeout(30_000),
        });
        const latency = performance.now() - at;
        if (response.status !== 200) {
          await response.body?.cancel();
          tally(status, String(response.status));
          continue;
        }
        if (!await verify(response)) {
          tally(status, "body-mismatch");
          continue;
        }
        latencies.push(latency);
        ok++;
      } catch (error) {
        const cause = (error as Error & { cause?: Error }).cause?.message ??
          (error as Error).message;
        tally(transport, cause.slice(0, 60));
      }
    }
  };

  await Promise.all(Array.from({ length: concurrency }, worker));
  const elapsedMs = performance.now() - started;
  latencies.sort((a, b) => a - b);
  return {
    concurrency,
    ok,
    status,
    transport,
    rps: (ok / elapsedMs) * 1000,
    p50: percentile(latencies, 0.5),
    p90: percentile(latencies, 0.9),
    p99: percentile(latencies, 0.99),
    p999: percentile(latencies, 0.999),
    max: latencies.at(-1) ?? NaN,
    elapsedMs,
  };
}

/** True when every response was verified — the gate on publishing a figure. */
export function clean(sample: Sample): boolean {
  return Object.keys(sample.status).length === 0 &&
    Object.keys(sample.transport).length === 0;
}
