export class Counter {
  constructor(state) {
    this.state = state;
  }

  async fetch(request) {
    const url = request ? new URL(request.url) : null;
    const notify = url?.searchParams.get("notify");
    if (notify) await fetch(notify, { method: "POST" });
    const waitMs = Number(url?.searchParams.get("wait") ?? 0);
    if (waitMs > 0) await scheduler.wait(waitMs);
    // A response the caller must receive incrementally: the first chunk is
    // immediate, the rest arrives much later. A forwarding node that buffers
    // instead of streaming cannot tell the difference until it is measured.
    if (url?.searchParams.has("stream")) {
      const encoder = new TextEncoder();
      return new Response(
        new ReadableStream({
          async start(controller) {
            controller.enqueue(encoder.encode("first\n"));
            await new Promise((resolve) => setTimeout(resolve, 1500));
            controller.enqueue(encoder.encode("second\n"));
            controller.close();
          },
        }),
        { headers: { "content-type": "text/plain" } },
      );
    }
    // Reads the request body to the end and reports when the first and last
    // chunks arrived, relative to the start of the read. When the Worker that
    // routes here owns this cell, the dispatch forwards the body as a stream
    // rather than collecting it first, so a slow upload arrives here spread
    // over time and lastMs-firstMs is large; a collected body arrives at once
    // and the gap is ~0 (#156).
    if (url?.searchParams.has("body-timing")) {
      const reader = request.body.getReader();
      const start = Date.now();
      let firstMs = null;
      let lastMs = 0;
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        if (value && value.length) {
          if (firstMs === null) firstMs = Date.now() - start;
          lastMs = Date.now() - start;
        }
      }
      return new Response(
        JSON.stringify({ firstMs, lastMs, streamed: request._bodyBytes === null }),
        {
          headers: { "content-type": "application/json" },
        },
      );
    }
    // Reads the whole request body and reports its exact length and a content
    // hash (FNV-1a/32). When the routing node does not own this cell, the
    // forwarded body is collected to bytes, base64-signed into a peer frame,
    // and rebuilt on this node -- the remote path that would ship an empty or
    // truncated body if collection failed silently. Matching length and hash
    // against what the client sent proves that path is byte-for-byte faithful.
    if (url?.searchParams.has("body-echo")) {
      const reader = request.body.getReader();
      let length = 0;
      let hash = 0x811c9dc5;
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        for (let i = 0; i < value.length; i++) {
          hash = Math.imul(hash ^ value[i], 0x01000193);
        }
        length += value.length;
      }
      return new Response(
        JSON.stringify({ length, hash: hash >>> 0 }),
        { headers: { "content-type": "application/json" } },
      );
    }
    // A handler whose only mutation is deleteAll: the DROP TABLE sweep
    // changes no rows, so only the schema-cookie term of write_position can
    // put this response behind the output gate.
    if (url?.searchParams.has("wipe")) {
      await this.state.storage.deleteAll();
      return new Response("wiped", {
        headers: { "content-type": "text/plain" },
      });
    }
    if (request && new URL(request.url).searchParams.has("peek")) {
      return new Response(String((await this.state.storage.get("count")) ?? 0), {
        headers: { "content-type": "text/plain" },
      });
    }
    // A socket the isolate accepts itself, so the output gate may hold its
    // frames rather than capture them. Its message handler only reads, so
    // the frames it sends can only be held by a gate that trails the cell's
    // newest pending write. Its close handler chooses a reason, which the
    // peer sees only if that frame outlives the close dispatch.
    if (request && new URL(request.url).searchParams.has("ws")) {
      const writeOnClose = new URL(request.url).searchParams.has("write-on-close");
      const pair = new WebSocketPair();
      const server = pair[0];
      server.accept();
      server.addEventListener("message", async () => {
        server.send(String((await this.state.storage.get("count")) ?? 0));
      });
      server.addEventListener("close", async () => {
        if (writeOnClose) {
          const closes = ((await this.state.storage.get("closes")) ?? 0) + 1;
          await this.state.storage.put("closes", closes);
        }
        const count = (await this.state.storage.get("count")) ?? 0;
        server.close(1000, `closed at ${count}`);
      });
      return new Response(null, { status: 101, webSocket: pair[1] });
    }
    // The hibernatable counterpart of the socket above. The host accepts this
    // one, so its frames are captured and released from the cell's barrier
    // queue rather than held by an in-handler durability ticket, and its
    // messages arrive at `webSocketMessage` below. The connect handler writes
    // nothing, so the frames that handler later sends are the only thing that
    // can reveal a write another request is still proving durable.
    if (request && new URL(request.url).searchParams.has("ws-hibernatable")) {
      const pair = new WebSocketPair();
      this.state.acceptWebSocket(pair[0]);
      return new Response(null, { status: 101, webSocket: pair[1] });
    }
    // A read-only handler that reveals what it read through an outbound
    // fetch. It writes nothing, so only a gate that trails the cell's newest
    // pending write -- rather than this event's own write position -- can hold
    // the collector request back.
    if (request && new URL(request.url).searchParams.has("peek-fetch")) {
      const sink = new URL(request.url).searchParams.get("sink");
      if (!sink) return new Response("missing sink", { status: 400 });
      const count = (await this.state.storage.get("count")) ?? 0;
      const collected = await fetch(sink, { method: "POST", body: String(count) });
      if (!collected.ok) throw new Error(`collector returned ${collected.status}`);
      return new Response(String(count), {
        headers: { "content-type": "text/plain" },
      });
    }
    const count = (await this.state.storage.get("count")) ?? 0;
    await this.state.storage.put("count", count + 1);
    return new Response(String(count + 1), {
      headers: { "content-type": "text/plain" },
    });
  }

  // Reads and answers, writing nothing. Whatever this frame carries has left
  // the process for good.
  async webSocketMessage(ws, message) {
    if (String(message) === "peek") {
      ws.send(String((await this.state.storage.get("count")) ?? 0));
    }
  }
}

export default {
  fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname === "/counter") {
      const id = env.COUNTER.idFromName(url.searchParams.get("name") ?? "default");
      return env.COUNTER.get(id).fetch(request);
    }
    return new Response("stateless");
  },
};
