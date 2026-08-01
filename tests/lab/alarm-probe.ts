import { dirname } from "node:path";

interface Manifest {
  clients: Array<{ room: string }>;
  ingresses: string[];
}

interface Baseline {
  final_sequence: number;
}

interface AlarmFiring {
  run_id: string;
  generation: number;
  scheduled_at_ms: number;
  fired_at_ms: number;
  message_id: string;
}

interface AlarmStatus {
  run_id: string;
  firings: AlarmFiring[];
  pending: unknown;
}

interface History {
  messages: Array<{
    sequence: number;
    message_id: string;
    client_id: string;
    body: string;
  }>;
}

interface Options {
  manifest: string;
  results: string;
  runId: string;
  rooms: number | null;
  generations: number;
  firstDelayMs: number;
  jitterWindowMs: number;
  intervalMs: number;
  completionGraceMs: number;
  concurrency: number;
  requestTimeoutMs: number;
  maxLatenessP99Ms: number;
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

async function run(options: Options) {
  const manifest = JSON.parse(await Deno.readTextFile(options.manifest)) as Manifest;
  const allRooms = [...new Set(manifest.clients.map((client) => client.room))];
  const rooms = options.rooms === null ? allRooms : allRooms.slice(0, options.rooms);
  if (rooms.length === 0 || manifest.ingresses.length === 0) {
    throw new Error("manifest must contain rooms and ingresses");
  }
  if (options.rooms !== null && rooms.length !== options.rooms) {
    throw new Error(`manifest has only ${rooms.length} unique rooms`);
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
    output.writeSync(
      encoder.encode(`${JSON.stringify({ at: new Date().toISOString(), ...value })}\n`),
    );

  const baseline = new Map<string, Baseline>();
  let baselineFailures = 0;
  await mapLimit(rooms, options.concurrency, async (room, index) => {
    try {
      const value = await getJson<Baseline>(
        roomUrl(manifest.ingresses[index % manifest.ingresses.length], room, "verify"),
        options.requestTimeoutMs,
      );
      baseline.set(room, value);
      emit({
        type: "baseline",
        room,
        final_sequence: value.final_sequence,
        outcome: "success",
      });
    } catch (error) {
      baselineFailures++;
      emit({ type: "baseline", room, outcome: "failure", ...failure(error) });
    }
  });
  if (baselineFailures > 0) {
    output.close();
    throw new Error(`${baselineFailures} room baselines failed`);
  }

  const schedule = new Map<string, number>();
  let armFailures = 0;
  await mapLimit(rooms, options.concurrency, async (room, index) => {
    const scheduledAtMs = Date.now() + options.firstDelayMs +
      deterministicJitter(room, options.jitterWindowMs);
    schedule.set(room, scheduledAtMs);
    const started = performance.now();
    try {
      const response = await fetch(
        roomUrl(manifest.ingresses[index % manifest.ingresses.length], room, "alarm"),
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            run_id: options.runId,
            generations: options.generations,
            interval_ms: options.intervalMs,
            scheduled_at_ms: scheduledAtMs,
          }),
          signal: AbortSignal.timeout(options.requestTimeoutMs),
        },
      );
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      emit({
        type: "armed",
        room,
        scheduled_at_ms: scheduledAtMs,
        duration_ms: Math.round(performance.now() - started),
        outcome: "success",
      });
    } catch (error) {
      armFailures++;
      emit({
        type: "armed",
        room,
        scheduled_at_ms: scheduledAtMs,
        duration_ms: Math.round(performance.now() - started),
        outcome: "failure",
        ...failure(error),
      });
    }
  });

  const armedAtMs = Date.now();
  const earliestDueMs = Math.min(...schedule.values());
  const lastDueMs = Math.max(...schedule.values()) +
    (options.generations - 1) * options.intervalMs;
  const armingOverlappedDue = armedAtMs >= earliestDueMs;
  emit({
    type: "alarm_probe_ready",
    rooms: rooms.length,
    armed_at_ms: armedAtMs,
    earliest_due_ms: earliestDueMs,
    last_due_ms: lastDueMs,
    arm_failures: armFailures,
    arming_overlapped_due: armingOverlappedDue,
  });
  console.log(JSON.stringify({
    type: "alarm_probe_ready",
    rooms: rooms.length,
    armed_at_ms: armedAtMs,
    earliest_due_ms: earliestDueMs,
    last_due_ms: lastDueMs,
    arm_failures: armFailures,
    arming_overlapped_due: armingOverlappedDue,
  }));

  await delay(Math.max(0, lastDueMs + options.completionGraceMs - Date.now()));

  let roomErrors = 0;
  let earlyFirings = 0;
  let missingFirings = 0;
  let duplicateFirings = 0;
  let messageErrors = 0;
  const latenessMs: number[] = [];
  await mapLimit(rooms, options.concurrency, async (room, index) => {
    const expectedStart = schedule.get(room)!;
    try {
      const ingress = manifest.ingresses[index % manifest.ingresses.length];
      const [status, history] = await Promise.all([
        getJson<AlarmStatus>(
          `${roomUrl(ingress, room, "alarms")}?run_id=${encodeURIComponent(options.runId)}`,
          options.requestTimeoutMs,
        ),
        getJson<History>(
          `${roomUrl(ingress, room, "messages")}?after=${
            baseline.get(room)!.final_sequence
          }&limit=${options.generations}`,
          options.requestTimeoutMs,
        ),
      ]);
      const generations = new Set<number>();
      const firingEvidence: Array<Record<string, unknown>> = [];
      for (const firing of status.firings) {
        if (generations.has(firing.generation)) duplicateFirings++;
        generations.add(firing.generation);
        const expectedScheduled = expectedStart +
          (firing.generation - 1) * options.intervalMs;
        const lateness = firing.fired_at_ms - firing.scheduled_at_ms;
        if (
          firing.run_id !== options.runId ||
          firing.generation < 1 ||
          firing.generation > options.generations ||
          firing.scheduled_at_ms !== expectedScheduled ||
          firing.message_id !==
            `${options.runId}:alarm:${firing.generation}`
        ) {
          roomErrors++;
        }
        if (lateness < 0) earlyFirings++;
        latenessMs.push(lateness);
        firingEvidence.push({
          generation: firing.generation,
          scheduled_at_ms: firing.scheduled_at_ms,
          fired_at_ms: firing.fired_at_ms,
          lateness_ms: lateness,
          message_id: firing.message_id,
        });
      }
      const missingGenerations = Array.from(
        { length: options.generations },
        (_, generation) => generation + 1,
      ).filter((generation) => !generations.has(generation));
      missingFirings += missingGenerations.length;
      if (status.pending !== null) roomErrors++;

      const alarmMessages = history.messages.filter((message) =>
        message.message_id.startsWith(`${options.runId}:alarm:`)
      );
      if (alarmMessages.length !== options.generations) {
        messageErrors++;
      } else {
        for (let generation = 1; generation <= options.generations; generation++) {
          const message = alarmMessages[generation - 1];
          const scheduledAt = expectedStart + (generation - 1) * options.intervalMs;
          if (
            message.message_id !== `${options.runId}:alarm:${generation}` ||
            message.client_id !== "system" ||
            message.body !== `${options.runId}:${generation}:${scheduledAt}`
          ) {
            messageErrors++;
          }
        }
      }
      emit({
        type: "verified",
        room,
        firings: status.firings.length,
        firing_evidence: firingEvidence,
        missing_generations: missingGenerations,
        messages: alarmMessages.length,
        message_ids: alarmMessages.map((message) => message.message_id),
        pending: status.pending !== null,
        verified_at_ms: Date.now(),
        outcome: "success",
      });
    } catch (error) {
      roomErrors++;
      emit({ type: "verified", room, outcome: "failure", ...failure(error) });
    }
  });

  const lateness = distribution(latenessMs);
  const latenessWithinBudget = lateness !== null &&
    lateness.p99 <= options.maxLatenessP99Ms;
  const summary = {
    type: "alarm_probe_summary",
    ok: baselineFailures === 0 &&
      armFailures === 0 &&
      !armingOverlappedDue &&
      roomErrors === 0 &&
      earlyFirings === 0 &&
      missingFirings === 0 &&
      duplicateFirings === 0 &&
      messageErrors === 0 &&
      latenessWithinBudget,
    rooms: rooms.length,
    generations: options.generations,
    expected_firings: rooms.length * options.generations,
    observed_firings: latenessMs.length,
    baseline_failures: baselineFailures,
    arm_failures: armFailures,
    arming_overlapped_due: armingOverlappedDue,
    room_errors: roomErrors,
    early_firings: earlyFirings,
    missing_firings: missingFirings,
    duplicate_firings: duplicateFirings,
    message_errors: messageErrors,
    lateness_ms: lateness,
    max_lateness_p99_ms: options.maxLatenessP99Ms,
    lateness_within_budget: latenessWithinBudget,
  };
  emit(summary);
  output.close();
  console.log(JSON.stringify(summary));
  if (!summary.ok) Deno.exitCode = 3;
}

export function deterministicJitter(room: string, windowMs: number): number {
  if (windowMs === 0) return 0;
  let hash = 0x811c9dc5;
  for (const byte of new TextEncoder().encode(room)) {
    hash ^= byte;
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return hash % windowMs;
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

export function parseOptions(args: string[]): Options {
  const options: Options = {
    manifest: "",
    results: ".state/alarm-probe.jsonl",
    runId: `alarm-${Date.now()}`,
    rooms: null,
    generations: 3,
    firstDelayMs: 120_000,
    jitterWindowMs: 60_000,
    intervalMs: 60_000,
    completionGraceMs: 90_000,
    concurrency: 64,
    requestTimeoutMs: 20_000,
    maxLatenessP99Ms: 90_000,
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
      case "--run-id":
        options.runId = identifier(value(), flag);
        break;
      case "--rooms":
        options.rooms = positiveInteger(value(), flag);
        break;
      case "--generations":
        options.generations = positiveInteger(value(), flag);
        break;
      case "--first-delay-seconds":
        options.firstDelayMs = nonNegativeNumber(value(), flag) * 1_000;
        break;
      case "--jitter-window-seconds":
        options.jitterWindowMs = nonNegativeNumber(value(), flag) * 1_000;
        break;
      case "--interval-seconds":
        options.intervalMs = positiveNumber(value(), flag) * 1_000;
        break;
      case "--completion-grace-seconds":
        options.completionGraceMs = positiveNumber(value(), flag) * 1_000;
        break;
      case "--concurrency":
        options.concurrency = positiveInteger(value(), flag);
        break;
      case "--request-timeout-ms":
        options.requestTimeoutMs = positiveInteger(value(), flag);
        break;
      case "--max-lateness-p99-ms":
        options.maxLatenessP99Ms = positiveInteger(value(), flag);
        break;
      default:
        throw new Error(`unknown option: ${flag}`);
    }
  }
  if (options.manifest === "") throw new Error("--manifest is required");
  if (options.concurrency > 512) throw new Error("--concurrency must be <= 512");
  return options;
}

async function getJson<T>(url: string, timeoutMs: number): Promise<T> {
  const response = await fetch(url, {
    signal: AbortSignal.timeout(timeoutMs),
  });
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  return await response.json() as T;
}

function roomUrl(ingress: string, room: string, suffix: string): string {
  return new URL(
    `/rooms/${encodeURIComponent(room)}/${suffix}`,
    ingress.endsWith("/") ? ingress : `${ingress}/`,
  ).toString();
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

function failure(error: unknown) {
  return {
    message: error instanceof Error ? error.message : String(error),
  };
}

function delay(ms: number) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function identifier(value: string, flag: string): string {
  if (!/^[A-Za-z0-9._:@-]{1,200}$/.test(value)) {
    throw new Error(`${flag} must be a safe identifier`);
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

function positiveNumber(value: string, flag: string): number {
  const parsed = Number(value);
  if (!Number.isFinite(parsed) || parsed <= 0) {
    throw new Error(`${flag} must be a positive number`);
  }
  return parsed;
}

function nonNegativeNumber(value: string, flag: string): number {
  const parsed = Number(value);
  if (!Number.isFinite(parsed) || parsed < 0) {
    throw new Error(`${flag} must be a non-negative number`);
  }
  return parsed;
}
