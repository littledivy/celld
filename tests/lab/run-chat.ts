import { fileURLToPath } from "node:url";
import { durableMessageIds, generateManifest, parseOptions } from "./swarm.ts";

interface ControllerOptions {
  shards: number;
  leadMs: number;
  startToleranceMs: number;
  verificationDelayMs: number;
  skipVerification: boolean;
  messagesPerRoomSecond: number | null;
  timeoutMs: number;
  outputDir: string;
  workloadArgs: string[];
}

interface ShardSummary {
  type: "summary";
  ok: boolean;
  trace_checksum: string;
  shard_index: number;
  shard_count: number;
  transport_sent_message_ids: number;
  observed_durable_message_ids: number;
  connection_opens: number;
  open_sockets_at_hold_end: number;
  rooms_verified: number;
  durable_messages: number;
  retained_heap_bytes: number;
  errors: Record<string, number>;
}

export interface DriverPortCapacity {
  source: string;
  first: number;
  last: number;
  available: number;
  clients: number;
  reserve_fraction: number;
  required: number;
  ok: boolean;
}

if (import.meta.main) {
  const options = parseControllerOptions(Deno.args);
  await run(options);
}

async function run(options: ControllerOptions) {
  await Deno.mkdir(options.outputDir, { recursive: true, mode: 0o700 });
  const manifestPath = `${options.outputDir}/manifest.json`;
  const combinedPath = `${options.outputDir}/results.jsonl`;
  const summaryPath = `${options.outputDir}/summary.json`;
  const initialSwarmOptions = parseOptions(options.workloadArgs);
  if (!options.workloadArgs.includes("--run-prefix")) {
    const unique = new Date().toISOString().replaceAll(/[-:.]/g, "");
    options.workloadArgs.push(
      "--run-prefix",
      `chat-${unique}-s${initialSwarmOptions.seed}`,
    );
  }
  const swarmOptions = parseOptions(options.workloadArgs);
  if (options.messagesPerRoomSecond !== null) {
    if (options.workloadArgs.includes("--message-rate")) {
      throw new Error(
        "--messages-per-room-second cannot be combined with --message-rate",
      );
    }
    swarmOptions.messageRate = swarmOptions.rooms * options.messagesPerRoomSecond;
  }
  const manifest = generateManifest(swarmOptions);
  const peakConnections = peakConnectionsPerIngress(
    manifest.events,
    manifest.clients.length,
    manifest.ingresses.length,
  );
  const driverPortCapacity = await detectDriverPortCapacity(
    Math.max(...peakConnections),
  );
  if (driverPortCapacity !== null && !driverPortCapacity.ok) {
    throw new Error(
      `driver ephemeral port capacity is too small: ${driverPortCapacity.available} ports ` +
        `(${driverPortCapacity.first}-${driverPortCapacity.last}) for a planned peak of ` +
        `${driverPortCapacity.clients} clients to one ingress with ` +
        `${driverPortCapacity.reserve_fraction * 100}% reserve; ` +
        `need ${driverPortCapacity.required}. Use more ingress destinations, a dedicated ` +
        `driver, or fewer clients.`,
    );
  }
  await Deno.writeTextFile(manifestPath, `${JSON.stringify(manifest)}\n`, {
    mode: 0o600,
  });

  const startAtMs = Date.now() + options.leadMs;
  const startAt = new Date(startAtMs).toISOString();
  const swarmPath = fileURLToPath(new URL("./swarm.ts", import.meta.url));
  const children: Deno.ChildProcess[] = [];
  let interrupted = false;
  let timedOut = false;
  const stopChildren = () => {
    interrupted = true;
    for (const child of children) {
      try {
        child.kill("SIGINT");
      } catch {
        // The shard already exited.
      }
    }
  };
  Deno.addSignalListener("SIGINT", stopChildren);
  const timeout = setTimeout(() => {
    timedOut = true;
    for (const child of children) {
      try {
        child.kill("SIGTERM");
      } catch {
        // The shard already exited.
      }
    }
  }, options.timeoutMs);

  const executions = Array.from({ length: options.shards }, (_, shard) => {
    const args = [
      "run",
      "--allow-env",
      "--allow-net",
      "--allow-read",
      "--allow-write",
      swarmPath,
      ...options.workloadArgs,
      "--manifest-input",
      manifestPath,
      "--results",
      `${options.outputDir}/shard-${shard}.jsonl`,
      "--shard-index",
      String(shard),
      "--shard-count",
      String(options.shards),
      "--start-at",
      startAt,
      "--start-tolerance-ms",
      String(options.startToleranceMs),
      "--verification-delay-seconds",
      String(shard === 0 ? options.verificationDelayMs / 1000 : 0),
      ...(options.skipVerification || shard !== 0 ? ["--skip-verify"] : []),
    ];
    const child = new Deno.Command(Deno.execPath(), {
      args,
      stdin: "null",
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    children.push(child);
    return child.output().then(async (output) => {
      await Promise.all([
        Deno.writeFile(`${options.outputDir}/shard-${shard}.stdout.log`, output.stdout, {
          mode: 0o600,
        }),
        Deno.writeFile(`${options.outputDir}/shard-${shard}.stderr.log`, output.stderr, {
          mode: 0o600,
        }),
      ]);
      return { shard, output };
    });
  });

  const completed = await Promise.all(executions);
  clearTimeout(timeout);
  Deno.removeSignalListener("SIGINT", stopChildren);

  const encoder = new TextEncoder();
  const combined = await Deno.open(combinedPath, {
    create: true,
    write: true,
    truncate: true,
    mode: 0o600,
  });
  const summaries: ShardSummary[] = [];
  const connectionLatencies: number[] = [];
  const eventLateness: number[] = [];
  const startLateness: number[] = [];
  const resultFiles: Array<{
    shard: number;
    path: string;
    sha256: string;
    records: number;
  }> = [];
  for (let shard = 0; shard < options.shards; shard++) {
    const path = `${options.outputDir}/shard-${shard}.jsonl`;
    let records = 0;
    let raw: string;
    try {
      raw = await Deno.readTextFile(path);
    } catch (error) {
      if (!(error instanceof Deno.errors.NotFound)) throw error;
      raw = `${
        JSON.stringify({
          type: "shard_output_missing",
          shard_index: shard,
        })
      }\n`;
      await Deno.writeTextFile(path, raw, { mode: 0o600 });
    }
    for (const line of raw.split("\n")) {
      if (line.length === 0) continue;
      const record = JSON.parse(line) as Record<string, unknown>;
      records++;
      if (record.type === "summary") {
        summaries.push(record as unknown as ShardSummary);
      }
      if (
        record.type === "event" &&
        record.ok === true &&
        (record.kind === "connect" || record.kind === "reconnect") &&
        typeof record.connect_ms === "number"
      ) {
        connectionLatencies.push(record.connect_ms);
      }
      if (record.type === "event" && typeof record.lateness_ms === "number") {
        eventLateness.push(record.lateness_ms);
      }
      if (record.type === "run_start" && typeof record.start_lateness_ms === "number") {
        startLateness.push(record.start_lateness_ms);
      }
      await combined.write(encoder.encode(`${
        JSON.stringify({
          source_shard: shard,
          ...record,
        })
      }\n`));
    }
    resultFiles.push({
      shard,
      path,
      sha256: await sha256File(path),
      records,
    });
  }

  const errors: Record<string, number> = {};
  for (const shard of summaries) {
    for (const [name, count] of Object.entries(shard.errors)) {
      errors[name] = (errors[name] ?? 0) + count;
    }
  }
  const processFailures = completed
    .filter(({ output }) => !output.success)
    .map(({ shard, output }) => ({ shard, code: output.code, signal: output.signal }));
  const checksumMatches = summaries.length === options.shards &&
    summaries.every((summary) =>
      summary.trace_checksum === manifest.trace_checksum &&
      summary.shard_count === options.shards
    );
  const summary = {
    schema: 1,
    type: "aggregate_summary",
    ok: !interrupted &&
      !timedOut &&
      processFailures.length === 0 &&
      checksumMatches &&
      summaries.every((shard) => shard.ok) &&
      Object.keys(errors).length === 0,
    interrupted,
    timed_out: timedOut,
    generated_at: new Date().toISOString(),
    start_at: startAt,
    trace_checksum: manifest.trace_checksum,
    manifest: {
      path: manifestPath,
      sha256: await sha256File(manifestPath),
      rooms: manifest.shape.rooms,
      clients: manifest.shape.clients,
      events: manifest.events.length,
      retained_heap_bytes: manifest.shape.retained_heap_bytes,
      run_prefix: manifest.shape.run_prefix,
    },
    shards: options.shards,
    shard_summaries: summaries.sort((left, right) => left.shard_index - right.shard_index),
    process_failures: processFailures,
    result_files: resultFiles,
    transport_sent_message_ids: sum(
      summaries.map((shard) => shard.transport_sent_message_ids),
    ),
    expected_durable_message_ids: durableMessageIds(manifest).size,
    durable_observations_across_clients: sum(
      summaries.map((shard) => shard.observed_durable_message_ids),
    ),
    connection_opens: connectionLatencies.length,
    open_sockets_at_hold_end: sum(
      summaries.map((shard) => shard.open_sockets_at_hold_end),
    ),
    connection_latency_ms: distribution(connectionLatencies),
    event_lateness_ms: distribution(eventLateness),
    shard_start_lateness_ms: distribution(startLateness),
    driver: {
      ephemeral_port_capacity: driverPortCapacity,
      planned_peak_connections_per_ingress: peakConnections,
    },
    rooms_verified: summaries[0]?.rooms_verified ?? 0,
    durable_messages: summaries[0]?.durable_messages ?? 0,
    errors,
  };
  await combined.write(encoder.encode(`${JSON.stringify(summary)}\n`));
  combined.close();
  await Deno.writeTextFile(summaryPath, `${JSON.stringify(summary, null, 2)}\n`, {
    mode: 0o600,
  });
  console.log(JSON.stringify(summary));
  if (!summary.ok) Deno.exitCode = 3;
}

export function assessDriverPortCapacity(
  clients: number,
  first: number,
  last: number,
  source: string,
  reserveFraction = 0.10,
): DriverPortCapacity {
  if (!Number.isSafeInteger(clients) || clients <= 0) {
    throw new Error("clients must be a positive integer");
  }
  if (
    !Number.isSafeInteger(first) ||
    !Number.isSafeInteger(last) ||
    first < 1 ||
    last < first ||
    reserveFraction < 0 ||
    reserveFraction >= 1
  ) {
    throw new Error("invalid ephemeral port range or reserve fraction");
  }
  const available = last - first + 1;
  const required = Math.ceil(clients / (1 - reserveFraction));
  return {
    source,
    first,
    last,
    available,
    clients,
    reserve_fraction: reserveFraction,
    required,
    ok: available >= required,
  };
}

export function peakConnectionsPerIngress(
  events: Array<{
    kind: string;
    client?: number;
    ingress?: number;
  }>,
  clients: number,
  ingresses: number,
): number[] {
  if (
    !Number.isSafeInteger(clients) || clients <= 0 ||
    !Number.isSafeInteger(ingresses) || ingresses <= 0
  ) {
    throw new Error("clients and ingresses must be positive integers");
  }
  const activeIngress = Array<number>(clients).fill(-1);
  const current = Array<number>(ingresses).fill(0);
  const peak = Array<number>(ingresses).fill(0);
  for (const event of events) {
    if (
      event.kind !== "connect" && event.kind !== "reconnect" &&
      event.kind !== "close" && event.kind !== "drop"
    ) {
      continue;
    }
    if (
      event.client === undefined ||
      !Number.isSafeInteger(event.client) ||
      event.client < 0 ||
      event.client >= clients
    ) {
      throw new Error("connection event has an invalid client");
    }
    const previous = activeIngress[event.client];
    if (previous >= 0) current[previous]--;
    activeIngress[event.client] = -1;
    if (event.kind === "connect" || event.kind === "reconnect") {
      if (
        event.ingress === undefined ||
        !Number.isSafeInteger(event.ingress) ||
        event.ingress < 0 ||
        event.ingress >= ingresses
      ) {
        throw new Error("connection event has an invalid ingress");
      }
      activeIngress[event.client] = event.ingress;
      current[event.ingress]++;
      peak[event.ingress] = Math.max(peak[event.ingress], current[event.ingress]);
    }
  }
  return peak;
}

async function detectDriverPortCapacity(
  peakConnectionsToOneIngress: number,
): Promise<DriverPortCapacity | null> {
  if (Deno.build.os === "linux") {
    const fields = (await Deno.readTextFile("/proc/sys/net/ipv4/ip_local_port_range"))
      .trim()
      .split(/\s+/)
      .map(Number);
    if (fields.length === 2) {
      return assessDriverPortCapacity(
        peakConnectionsToOneIngress,
        fields[0],
        fields[1],
        "/proc/sys/net/ipv4/ip_local_port_range",
      );
    }
  }
  if (Deno.build.os === "darwin") {
    const readSysctl = async (name: string) => {
      const output = await new Deno.Command("sysctl", {
        args: ["-n", name],
        stdout: "piped",
        stderr: "piped",
      }).output();
      if (!output.success) {
        throw new Error(`could not read ${name}`);
      }
      return Number(new TextDecoder().decode(output.stdout).trim());
    };
    return assessDriverPortCapacity(
      peakConnectionsToOneIngress,
      await readSysctl("net.inet.ip.portrange.first"),
      await readSysctl("net.inet.ip.portrange.last"),
      "sysctl net.inet.ip.portrange.first/last",
    );
  }
  return null;
}

function parseControllerOptions(args: string[]): ControllerOptions {
  const stamp = new Date().toISOString().replaceAll(/[-:.]/g, "");
  const options: ControllerOptions = {
    shards: 4,
    leadMs: 10_000,
    startToleranceMs: 1_000,
    verificationDelayMs: 30_000,
    skipVerification: false,
    messagesPerRoomSecond: null,
    timeoutMs: 15 * 60_000,
    outputDir: `.state/results/chat-${stamp}`,
    workloadArgs: [],
  };
  const reserved = new Set([
    "--generate-only",
    "--manifest",
    "--manifest-input",
    "--results",
    "--shard-count",
    "--shard-index",
    "--skip-verify",
    "--start-at",
  ]);
  for (let index = 0; index < args.length; index++) {
    const flag = args[index];
    const value = () => {
      const result = args[++index];
      if (result === undefined) throw new Error(`${flag} requires a value`);
      return result;
    };
    switch (flag) {
      case "--shards":
        options.shards = positiveInteger(value(), flag);
        break;
      case "--lead-seconds":
        options.leadMs = positiveNumber(value(), flag) * 1000;
        break;
      case "--start-tolerance-ms":
        options.startToleranceMs = nonnegativeInteger(value(), flag);
        break;
      case "--verification-delay-seconds":
        options.verificationDelayMs = nonnegativeNumber(value(), flag) * 1000;
        break;
      case "--skip-verification":
        options.skipVerification = true;
        break;
      case "--messages-per-room-second":
        options.messagesPerRoomSecond = nonnegativeNumber(value(), flag);
        break;
      case "--timeout-seconds":
        options.timeoutMs = positiveNumber(value(), flag) * 1000;
        break;
      case "--output-dir":
        options.outputDir = value();
        break;
      default:
        if (reserved.has(flag)) {
          throw new Error(`${flag} is controlled by run-chat.ts`);
        }
        options.workloadArgs.push(flag);
        break;
    }
  }
  if (options.shards > 64) throw new Error("--shards must be <= 64");
  return options;
}

function distribution(values: number[]) {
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

function sum(values: number[]) {
  return values.reduce((total, value) => total + value, 0);
}

async function sha256File(path: string) {
  const digest = await crypto.subtle.digest("SHA-256", await Deno.readFile(path));
  return [...new Uint8Array(digest)]
    .map((value) => value.toString(16).padStart(2, "0"))
    .join("");
}

function positiveInteger(value: string, flag: string) {
  const result = Number(value);
  if (!Number.isSafeInteger(result) || result <= 0) {
    throw new Error(`${flag} must be a positive integer`);
  }
  return result;
}

function nonnegativeInteger(value: string, flag: string) {
  const result = Number(value);
  if (!Number.isSafeInteger(result) || result < 0) {
    throw new Error(`${flag} must be a nonnegative integer`);
  }
  return result;
}

function positiveNumber(value: string, flag: string) {
  const result = Number(value);
  if (!Number.isFinite(result) || result <= 0) {
    throw new Error(`${flag} must be > 0`);
  }
  return result;
}

function nonnegativeNumber(value: string, flag: string) {
  const result = Number(value);
  if (!Number.isFinite(result) || result < 0) {
    throw new Error(`${flag} must be >= 0`);
  }
  return result;
}
