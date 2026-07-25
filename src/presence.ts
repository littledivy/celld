/// <reference path="../worker-configuration.d.ts" />

export interface NodeSession {
  fleetId: string;
  nodeSessionId: string;
  installationId: string;
  environmentId: string;
  advertise: string;
  listen: string;
  version: string;
  connectedAt: number;
  updatedAt: number;
  serving: boolean;
  ownedCells: number;
  leaseActive: boolean;
  leaseActiveCells: number;
  leaseActiveMs: number;
  leaseClassAWrites: number;
  leaseClassBReads: number;
  activity: ActivityCounters;
}

export interface ActivityCounters {
  acquired: number;
  proxied: number;
  expiredOwnerLeases: number;
  restored: number;
  advancedEpochs: number;
}

export type ActivityKind =
  | "acquire"
  | "proxy"
  | "lease_expiry"
  | "restore"
  | "epoch"
  | "disconnect";

export interface ActivityEvent {
  nodeSessionId: string;
  installationId: string;
  environmentId: string;
  kind: ActivityKind;
  count: number;
  observedAt: number;
}

interface PresenceMessage {
  serving?: unknown;
  owned_cells?: unknown;
  lease?: {
    active?: unknown;
    active_cells?: unknown;
    active_ms?: unknown;
    class_a_writes?: unknown;
    class_b_reads?: unknown;
  };
  activity?: {
    acquired?: unknown;
    proxied?: unknown;
    expired_owner_leases?: unknown;
    restored?: unknown;
    advanced_epochs?: unknown;
  };
}

const LEASE_SAMPLE_WINDOW_MS = 5 * 60 * 1000;
const MAX_ACTIVITY_EVENTS = 100;
const EMPTY_ACTIVITY: ActivityCounters = {
  acquired: 0,
  proxied: 0,
  expiredOwnerLeases: 0,
  restored: 0,
  advancedEpochs: 0,
};

export class FleetPresence {
  private lastPersistedWindowStart: number | null = null;
  private readonly activity: ActivityEvent[] = [];

  constructor(
    private readonly state: DurableObjectState,
    private readonly env: Env,
    private readonly clock: () => number = Date.now,
  ) {}

  async fetch(request: Request): Promise<Response> {
    const url = new URL(request.url);
    if (request.method === "GET" && url.pathname === "/snapshot") {
      return Response.json({
        nodes: this.snapshot(),
        activity: this.activity,
      });
    }
    if (request.method === "POST" && url.pathname === "/deployment") {
      const body = await request.text();
      this.broadcast(body || JSON.stringify({ type: "deployment" }));
      return Response.json({ ok: true });
    }
    if (
      request.method !== "GET" ||
      url.pathname !== "/connect" ||
      request.headers.get("Upgrade")?.toLowerCase() !== "websocket"
    ) {
      return Response.json({ error: "not_found" }, { status: 404 });
    }

    const node = decodeNode(request.headers);
    const pair = new WebSocketPair();
    const [client, server] = Object.values(pair);
    server.serializeAttachment(node);
    this.state.acceptWebSocket(server);
    this.broadcastSnapshot();
    return new Response(null, { status: 101, webSocket: client });
  }

  async webSocketMessage(socket: WebSocket, message: string | ArrayBuffer): Promise<void> {
    if (typeof message !== "string" || message.length > 4096) return;
    const current = socket.deserializeAttachment() as NodeSession | null;
    if (!current) return;
    let update: PresenceMessage;
    try {
      update = JSON.parse(message) as PresenceMessage;
    } catch {
      return;
    }
    const serving = typeof update.serving === "boolean" ? update.serving : current.serving;
    const ownedCells = boundedCounter(update.owned_cells, current.ownedCells, 1_000_000);
    const lease = update.lease ?? {};
    const previousActivity = current.activity ?? EMPTY_ACTIVITY;
    const nextActivity = decodeActivity(update.activity, previousActivity);
    this.recordActivityDeltas(current, previousActivity, nextActivity);
    socket.serializeAttachment(
      {
        ...current,
        serving,
        ownedCells,
        leaseActive: typeof lease.active === "boolean"
          ? lease.active
          : current.leaseActive ?? false,
        leaseActiveCells: boundedCounter(
          lease.active_cells,
          current.leaseActiveCells ?? 0,
          1_000_000,
        ),
        leaseActiveMs: boundedCounter(
          lease.active_ms,
          current.leaseActiveMs ?? 0,
          Number.MAX_SAFE_INTEGER,
        ),
        leaseClassAWrites: boundedCounter(
          lease.class_a_writes,
          current.leaseClassAWrites ?? 0,
          Number.MAX_SAFE_INTEGER,
        ),
        leaseClassBReads: boundedCounter(
          lease.class_b_reads,
          current.leaseClassBReads ?? 0,
          Number.MAX_SAFE_INTEGER,
        ),
        activity: nextActivity,
        updatedAt: this.clock(),
      } satisfies NodeSession,
    );
    this.broadcastSnapshot();
    await this.persistCurrentWindow();
  }

  async webSocketClose(socket: WebSocket): Promise<void> {
    const node = socket.deserializeAttachment() as NodeSession | null;
    await this.persistLeaseSamples(node ? [node] : []);
    if (node) this.recordActivity(node, "disconnect", 1);
    socket.close();
    this.broadcastSnapshot();
  }

  async webSocketError(socket: WebSocket): Promise<void> {
    const node = socket.deserializeAttachment() as NodeSession | null;
    await this.persistLeaseSamples(node ? [node] : []);
    if (node) this.recordActivity(node, "disconnect", 1);
    socket.close(1011, "presence transport error");
    this.broadcastSnapshot();
  }

  private snapshot(): NodeSession[] {
    return this.state.getWebSockets()
      .map((socket) => socket.deserializeAttachment() as NodeSession | null)
      .filter((node): node is NodeSession => node !== null)
      .map((node) => ({
        ...node,
        leaseActive: node.leaseActive ?? false,
        leaseActiveCells: node.leaseActiveCells ?? 0,
        leaseActiveMs: node.leaseActiveMs ?? 0,
        leaseClassAWrites: node.leaseClassAWrites ?? 0,
        leaseClassBReads: node.leaseClassBReads ?? 0,
        activity: node.activity ?? { ...EMPTY_ACTIVITY },
      }))
      .sort((left, right) => left.nodeSessionId.localeCompare(right.nodeSessionId));
  }

  private broadcastSnapshot(): void {
    this.broadcast(JSON.stringify({ type: "presence", nodes: this.snapshot() }));
  }

  private broadcast(message: string): void {
    for (const socket of this.state.getWebSockets()) {
      try {
        socket.send(message);
      } catch {
        // A close/error callback removes stale sockets. Presence is advisory;
        // one broken dashboard update must not affect another node.
      }
    }
  }

  private recordActivityDeltas(
    node: NodeSession,
    previous: ActivityCounters,
    next: ActivityCounters,
  ): void {
    const observations: Array<[ActivityKind, number]> = [
      ["acquire", next.acquired - previous.acquired],
      ["proxy", next.proxied - previous.proxied],
      ["lease_expiry", next.expiredOwnerLeases - previous.expiredOwnerLeases],
      ["restore", next.restored - previous.restored],
      ["epoch", next.advancedEpochs - previous.advancedEpochs],
    ];
    const events = observations
      .filter(([, count]) => count > 0)
      .map(([kind, count]) => this.appendActivity(node, kind, count));
    if (events.length) {
      this.broadcast(JSON.stringify({ type: "activity", events }));
    }
  }

  private recordActivity(
    node: NodeSession,
    kind: ActivityKind,
    count: number,
  ): void {
    const event = this.appendActivity(node, kind, count);
    this.broadcast(JSON.stringify({ type: "activity", events: [event] }));
  }

  private appendActivity(
    node: NodeSession,
    kind: ActivityKind,
    count: number,
  ): ActivityEvent {
    const event = {
      nodeSessionId: node.nodeSessionId,
      installationId: node.installationId,
      environmentId: node.environmentId,
      kind,
      count,
      observedAt: this.clock(),
    } satisfies ActivityEvent;
    this.activity.push(event);
    if (this.activity.length > MAX_ACTIVITY_EVENTS) {
      this.activity.splice(0, this.activity.length - MAX_ACTIVITY_EVENTS);
    }
    return event;
  }

  private async persistCurrentWindow(): Promise<void> {
    const now = this.clock();
    const windowStart = leaseSampleWindowStart(now);
    if (this.lastPersistedWindowStart === windowStart) return;
    this.lastPersistedWindowStart = windowStart;
    try {
      await persistLeaseSamples(this.env.DB, this.snapshot(), now);
    } catch (error) {
      if (this.lastPersistedWindowStart === windowStart) {
        this.lastPersistedWindowStart = null;
      }
      console.error("Could not persist advisory lease metrics", {
        error: error instanceof Error ? error.message : String(error),
      });
    }
  }

  private async persistLeaseSamples(nodes: NodeSession[]): Promise<void> {
    try {
      await persistLeaseSamples(this.env.DB, nodes, this.clock());
    } catch (error) {
      console.error("Could not persist final advisory lease metrics", {
        error: error instanceof Error ? error.message : String(error),
      });
    }
  }
}

function decodeNode(headers: Headers): NodeSession {
  const fleetId = requiredHeader(headers, "X-Cells-Fleet", 100);
  const nodeSessionId = requiredHeader(headers, "X-Cells-Node-Session", 100);
  const installationId = requiredHeader(headers, "X-Cells-Installation", 100);
  const environmentId = requiredHeader(headers, "X-Cells-Environment", 100);
  const advertise = requiredHeader(headers, "X-Cells-Advertise", 200);
  const listen = requiredHeader(headers, "X-Cells-Listen", 200);
  const version = requiredHeader(headers, "X-Cells-Version", 80);
  const now = Date.now();
  return {
    fleetId,
    nodeSessionId,
    installationId,
    environmentId,
    advertise,
    listen,
    version,
    connectedAt: now,
    updatedAt: now,
    serving: false,
    ownedCells: 0,
    leaseActive: false,
    leaseActiveCells: 0,
    leaseActiveMs: 0,
    leaseClassAWrites: 0,
    leaseClassBReads: 0,
    activity: { ...EMPTY_ACTIVITY },
  };
}

function decodeActivity(
  value: PresenceMessage["activity"],
  previous: ActivityCounters,
): ActivityCounters {
  const monotonic = (candidate: unknown, fallback: number): number => {
    const decoded = boundedCounter(candidate, fallback, Number.MAX_SAFE_INTEGER);
    return decoded >= fallback ? decoded : fallback;
  };
  return {
    acquired: monotonic(value?.acquired, previous.acquired),
    proxied: monotonic(value?.proxied, previous.proxied),
    expiredOwnerLeases: monotonic(
      value?.expired_owner_leases,
      previous.expiredOwnerLeases,
    ),
    restored: monotonic(value?.restored, previous.restored),
    advancedEpochs: monotonic(
      value?.advanced_epochs,
      previous.advancedEpochs,
    ),
  };
}

export function leaseSampleWindowStart(now: number): number {
  if (!Number.isSafeInteger(now) || now < 0) {
    throw new Error("lease sample time must be a non-negative integer");
  }
  return Math.floor(now / LEASE_SAMPLE_WINDOW_MS) * LEASE_SAMPLE_WINDOW_MS;
}

export async function persistLeaseSamples(
  db: D1Database,
  nodes: NodeSession[],
  observedAt: number,
): Promise<void> {
  if (nodes.length === 0) return;
  const windowStart = leaseSampleWindowStart(observedAt);
  const windowEnd = windowStart + LEASE_SAMPLE_WINDOW_MS;
  await db.batch(nodes.map((node) =>
    db.prepare(
      `INSERT INTO node_lease_samples (
         fleet_id, environment_id, installation_id, node_session_id,
         window_start, window_end, reported_active, reported_active_cells,
         lease_active_ms, class_a_writes, class_b_reads, observed_at
       ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
       ON CONFLICT(fleet_id, node_session_id, window_start) DO UPDATE SET
         environment_id = excluded.environment_id,
         installation_id = excluded.installation_id,
         window_end = excluded.window_end,
         reported_active = CASE
           WHEN excluded.observed_at >= node_lease_samples.observed_at
             THEN excluded.reported_active
           ELSE node_lease_samples.reported_active
         END,
         reported_active_cells = CASE
           WHEN excluded.observed_at >= node_lease_samples.observed_at
             THEN excluded.reported_active_cells
           ELSE node_lease_samples.reported_active_cells
         END,
         lease_active_ms = MAX(
           node_lease_samples.lease_active_ms,
           excluded.lease_active_ms
         ),
         class_a_writes = MAX(
           node_lease_samples.class_a_writes,
           excluded.class_a_writes
         ),
         class_b_reads = MAX(
           node_lease_samples.class_b_reads,
           excluded.class_b_reads
         ),
         observed_at = MAX(
           node_lease_samples.observed_at,
           excluded.observed_at
         )`,
    ).bind(
      node.fleetId,
      node.environmentId,
      node.installationId,
      node.nodeSessionId,
      windowStart,
      windowEnd,
      node.leaseActive ? 1 : 0,
      node.leaseActiveCells,
      node.leaseActiveMs,
      node.leaseClassAWrites,
      node.leaseClassBReads,
      observedAt,
    )
  ));
}

function boundedCounter(value: unknown, fallback: number, maximum: number): number {
  return Number.isSafeInteger(value) &&
      Number(value) >= 0 &&
      Number(value) <= maximum
    ? Number(value)
    : fallback;
}

function requiredHeader(headers: Headers, name: string, max: number): string {
  const value = headers.get(name)?.trim();
  if (!value || value.length > max || /[\r\n]/.test(value)) {
    throw new Error(`invalid ${name}`);
  }
  return value;
}
