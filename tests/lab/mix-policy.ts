export interface AttemptResult {
  ok: boolean;
  kind?: string;
  retryable?: boolean;
}

export interface LogicalResult {
  ok: boolean;
  attempts: number;
  finalKind: string | null;
  elapsedMs: number;
}

export interface RetryOptions {
  deadlineMs: number;
  maxAttempts: number;
  attempt: (number: number, remainingMs: number) => Promise<AttemptResult>;
  onAttempt?: (result: AttemptResult) => void;
  now?: () => number;
  sleep?: (delayMs: number) => Promise<void>;
  random?: () => number;
}

export function operationId(
  driverId: string,
  runId: string,
  shard: number,
  sequence: number,
): string {
  return `${driverId}:${runId}:${shard}:${sequence}`;
}

export function writePath(prefix: string, index: number, writeId: string): string {
  return `/w/${encodeURIComponent(prefix)}-${index}/write?write_id=${encodeURIComponent(writeId)}`;
}

export function retryableFailure(kind: string): boolean {
  if (kind === "connect" || kind === "timeout") return true;
  const status = /^http_(\d+)$/.exec(kind);
  return status !== null && Number(status[1]) >= 500;
}

export function retryDelayMs(failedAttempts: number, random = Math.random): number {
  const ceiling = Math.min(500, 50 * 2 ** Math.max(0, failedAttempts - 1));
  return Math.round(ceiling * (0.75 + random() * 0.5));
}

export async function executeWithRetry(options: RetryOptions): Promise<LogicalResult> {
  const now = options.now ?? Date.now;
  const sleep = options.sleep ??
    ((delayMs) => new Promise((resolve) => setTimeout(resolve, delayMs)));
  const random = options.random ?? Math.random;
  const started = now();
  let attempts = 0;
  let finalKind: string | null = null;

  while (attempts < options.maxAttempts) {
    const remainingMs = options.deadlineMs - (now() - started);
    if (remainingMs <= 0) break;
    const result = await options.attempt(attempts + 1, remainingMs);
    attempts++;
    options.onAttempt?.(result);
    if (result.ok) {
      return { ok: true, attempts, finalKind: null, elapsedMs: now() - started };
    }
    finalKind = result.kind ?? "unknown";
    if (!result.retryable || attempts >= options.maxAttempts) break;
    const delayMs = retryDelayMs(attempts, random);
    if (now() - started + delayMs >= options.deadlineMs) break;
    await sleep(delayMs);
  }

  return { ok: false, attempts, finalKind, elapsedMs: now() - started };
}
