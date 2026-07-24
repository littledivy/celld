/// <reference path="../worker-configuration.d.ts" />

interface NodeSession {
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
}

export class FleetPresence {
  constructor(
    private readonly state: DurableObjectState,
    _env: Env,
  ) {}

  async fetch(request: Request): Promise<Response> {
    const url = new URL(request.url);
    if (request.method === "GET" && url.pathname === "/snapshot") {
      return Response.json({ nodes: this.snapshot() });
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

  webSocketMessage(socket: WebSocket, message: string | ArrayBuffer): void {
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
        updatedAt: Date.now(),
      } satisfies NodeSession,
    );
    this.broadcastSnapshot();
  }

  webSocketClose(socket: WebSocket): void {
    socket.close();
    this.broadcastSnapshot();
  }

  webSocketError(socket: WebSocket): void {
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
}

function decodeNode(headers: Headers): NodeSession {
  const nodeSessionId = requiredHeader(headers, "X-Cells-Node-Session", 100);
  const installationId = requiredHeader(headers, "X-Cells-Installation", 100);
  const environmentId = requiredHeader(headers, "X-Cells-Environment", 100);
  const advertise = requiredHeader(headers, "X-Cells-Advertise", 200);
  const listen = requiredHeader(headers, "X-Cells-Listen", 200);
  const version = requiredHeader(headers, "X-Cells-Version", 80);
  const now = Date.now();
  return {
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
  };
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
