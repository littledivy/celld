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
}

interface PresenceMessage {
  serving?: unknown;
  owned_cells?: unknown;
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
    const ownedCells = Number.isSafeInteger(update.owned_cells) &&
        Number(update.owned_cells) >= 0 &&
        Number(update.owned_cells) <= 1_000_000
      ? Number(update.owned_cells)
      : current.ownedCells;
    socket.serializeAttachment(
      {
        ...current,
        serving,
        ownedCells,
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
  };
}

function requiredHeader(headers: Headers, name: string, max: number): string {
  const value = headers.get(name)?.trim();
  if (!value || value.length > max || /[\r\n]/.test(value)) {
    throw new Error(`invalid ${name}`);
  }
  return value;
}
