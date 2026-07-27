import page from "./dist/index.html";

interface Env {
  CHAT_ROOMS: DurableObjectNamespace;
}

interface StoredMessage {
  id: string;
  name: string;
  text: string;
  sentAt: number;
}

export class ChatRoom {
  constructor(private ctx: DurableObjectState) {}

  async fetch(request: Request): Promise<Response> {
    if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
      return new Response("Expected a WebSocket upgrade", { status: 426 });
    }
    const [client, server] = Object.values(new WebSocketPair());
    this.ctx.acceptWebSocket(server);
    const messages = (await this.ctx.storage.get<StoredMessage[]>("messages")) ?? [];
    server.send(JSON.stringify({ type: "history", messages }));
    return new Response(null, { status: 101, webSocket: client });
  }

  async webSocketMessage(_socket: WebSocket, payload: string | ArrayBuffer): Promise<void> {
    if (typeof payload !== "string" || payload.length > 2_200) return;
    let input: { name?: unknown; text?: unknown };
    try {
      input = JSON.parse(payload);
    } catch {
      return;
    }
    const name = typeof input.name === "string" ? input.name.trim().slice(0, 28) : "";
    const text = typeof input.text === "string" ? input.text.trim().slice(0, 500) : "";
    if (!name || !text) return;

    const message = { id: crypto.randomUUID(), name, text, sentAt: Date.now() };
    const messages = (await this.ctx.storage.get<StoredMessage[]>("messages")) ?? [];
    messages.push(message);
    await this.ctx.storage.put("messages", messages.slice(-50));
    const encoded = JSON.stringify(message);
    for (const connection of this.ctx.getWebSockets()) connection.send(encoded);
  }
}

export default {
  fetch(request: Request, env: Env): Promise<Response> | Response {
    const match = new URL(request.url).pathname.match(/^\/api\/rooms\/([a-z0-9-]{1,40})$/i);
    if (match) return env.CHAT_ROOMS.getByName(match[1]).fetch(request);
    return new Response(page, {
      headers: {
        "content-type": "text/html; charset=utf-8",
        "cache-control": "public, max-age=60",
      },
    });
  },
} satisfies ExportedHandler<Env>;
