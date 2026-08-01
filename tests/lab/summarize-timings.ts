const CELL_PHASES = [
  "total_us",
  "latch_wait_us",
  "ownership_read_us",
  "node_lease_lookup_us",
  "capacity_lookup_us",
  "capacity_wait_us",
  "activation_slot_wait_us",
  "lease_permit_us",
  "ownership_acquire_us",
  "replica_discovery_us",
  "restore_us",
  // Retain the synchronous field when summarizing journals from the first
  // timing candidate. New runtimes report startup asynchronously below.
  "isolate_startup_us",
  "registry_insert_us",
] as const;

const ISOLATE_STARTUP_PHASES = ["total_us"] as const;

const WORKER_FETCH_PHASES = [
  "total_us",
  "queue_wait_us",
  "execution_us",
] as const;

const WEBSOCKET_PHASES = [
  "total_us",
  "body_read_us",
  "worker_dispatch_us",
] as const;

const WEBSOCKET_ROUTE_PHASES = [
  "total_us",
  "route_resolution_us",
  "dispatch_us",
] as const;

type TimingFields = Record<string, string>;

export function parseTimingLine(line: string): TimingFields | undefined {
  if (
    !line.includes('event="cell_route_timing"') &&
    !line.includes('event="cell_isolate_startup_timing"') &&
    !line.includes('event="worker_fetch_timing"') &&
    !line.includes('event="websocket_connection_timing"') &&
    !line.includes('event="websocket_route_timing"')
  ) {
    return undefined;
  }
  const fields: TimingFields = {};
  for (
    const match of line.matchAll(
      /\b([a-z][a-z0-9_]*)=(?:"([^"]*)"|([^\s]+))/g,
    )
  ) {
    fields[match[1]] = match[2] ?? match[3];
  }
  return fields.event ? fields : undefined;
}

function percentile(sorted: number[], quantile: number): number {
  return sorted[Math.max(0, Math.ceil(sorted.length * quantile) - 1)];
}

function distribution(values: number[]) {
  values.sort((a, b) => a - b);
  const sum = values.reduce((total, value) => total + value, 0);
  return {
    count: values.length,
    p50_us: percentile(values, 0.50),
    p95_us: percentile(values, 0.95),
    p99_us: percentile(values, 0.99),
    max_us: values.at(-1)!,
    mean_us: Math.round(sum / values.length),
  };
}

function phaseDistribution(values: number[]) {
  const nonzero = values.filter((value) => value > 0);
  return {
    ...distribution(values),
    zero_count: values.length - nonzero.length,
    nonzero: nonzero.length > 0 ? distribution(nonzero) : null,
  };
}

function countBy(events: TimingFields[], field: string): Record<string, number> {
  const counts: Record<string, number> = {};
  for (const event of events) {
    const value = event[field] ?? "";
    counts[value] = (counts[value] ?? 0) + 1;
  }
  return Object.fromEntries(
    Object.entries(counts).sort(([left], [right]) => left.localeCompare(right)),
  );
}

function summarizeEvent(
  events: TimingFields[],
  phases: readonly string[],
  groups: readonly string[],
) {
  const nodes: Record<string, {
    count: number;
    phases: Record<string, ReturnType<typeof phaseDistribution>>;
  }> = {};
  for (const node of [...new Set(events.map((event) => event.node ?? ""))].sort()) {
    if (node === "") continue;
    const nodeEvents = events.filter((event) => event.node === node);
    nodes[node] = {
      count: nodeEvents.length,
      phases: summarizePhases(nodeEvents, phases),
    };
  }
  return {
    count: events.length,
    groups: Object.fromEntries(groups.map((group) => [group, countBy(events, group)])),
    phases: summarizePhases(events, phases),
    nodes,
  };
}

function summarizePhases(
  events: TimingFields[],
  phases: readonly string[],
) {
  const phaseSummary: Record<string, ReturnType<typeof phaseDistribution>> = {};
  for (const phase of phases) {
    const values = events
      .map((event) => Number(event[phase]))
      .filter((value) => Number.isSafeInteger(value) && value >= 0);
    if (values.length > 0) {
      phaseSummary[phase] = phaseDistribution(values);
    }
  }
  return phaseSummary;
}

export function summarizeTimingLines(lines: Iterable<string>) {
  const events = Array.from(lines, parseTimingLine).filter(
    (event): event is TimingFields => event !== undefined,
  );
  return summarizeTimingEvents(events);
}

function summarizeTimingEvents(events: TimingFields[]) {
  const cellRoutes = events.filter((event) => event.event === "cell_route_timing");
  const isolateStartups = events.filter(
    (event) => event.event === "cell_isolate_startup_timing",
  );
  const workerFetches = events.filter(
    (event) => event.event === "worker_fetch_timing",
  );
  const websocketConnections = events.filter(
    (event) => event.event === "websocket_connection_timing",
  );
  const websocketRoutes = events.filter(
    (event) => event.event === "websocket_route_timing",
  );
  return {
    schema: 2,
    cell_route: summarizeEvent(
      cellRoutes,
      CELL_PHASES,
      ["outcome", "failure_phase", "fresh"],
    ),
    cell_isolate_startup: summarizeEvent(
      isolateStartups,
      ISOLATE_STARTUP_PHASES,
      ["outcome", "failure_phase", "fresh"],
    ),
    worker_fetch: summarizeEvent(
      workerFetches,
      WORKER_FETCH_PHASES,
      ["outcome"],
    ),
    websocket_connection: summarizeEvent(
      websocketConnections,
      WEBSOCKET_PHASES,
      ["outcome", "route"],
    ),
    websocket_route: summarizeEvent(
      websocketRoutes,
      WEBSOCKET_ROUTE_PHASES,
      ["outcome", "route", "attempts"],
    ),
  };
}

async function* readTextLines(path: string): AsyncGenerator<string> {
  const file = await Deno.open(path, { read: true });
  const decoder = new TextDecoder();
  const buffer = new Uint8Array(64 * 1024);
  let pending = "";
  try {
    while (true) {
      const read = await file.read(buffer);
      if (read === null) break;
      pending += decoder.decode(buffer.subarray(0, read), { stream: true });
      let newline;
      while ((newline = pending.indexOf("\n")) !== -1) {
        const line = pending.slice(0, newline);
        yield line.endsWith("\r") ? line.slice(0, -1) : line;
        pending = pending.slice(newline + 1);
      }
    }
    pending += decoder.decode();
    if (pending.length > 0) {
      yield pending.endsWith("\r") ? pending.slice(0, -1) : pending;
    }
  } finally {
    file.close();
  }
}

export async function summarizeTimingFiles(paths: Iterable<string>) {
  const events: TimingFields[] = [];
  for (const path of paths) {
    for await (const line of readTextLines(path)) {
      const event = parseTimingLine(line);
      if (event) events.push(event);
    }
  }
  return summarizeTimingEvents(events);
}

if (import.meta.main) {
  console.log(JSON.stringify(await summarizeTimingFiles(Deno.args), null, 2));
}
