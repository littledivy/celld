// Streaming probe: a Durable Object that returns a ReadableStream whose
// chunks are generated over time, plus a durable write mid-stream.
//
// The interesting cases are all cross-node: celld proxies a DO request to its
// owner over peer HTTP and forwards the body as a stream, so chunk integrity,
// ordering, backpressure and early client disconnect all traverse a real
// network hop. The durability question is separate and sharper — a streamed
// response is an OUTPUT EDGE the sync gate does not cover, so a client can
// observe bytes describing a write that is not yet replicated.
export class Streamer {
  constructor(state) {
    this.state = state;
  }
  async fetch(request) {
    const url = new URL(request.url);
    if (url.pathname.endsWith("/count")) {
      return new Response(JSON.stringify({
        writes: (await this.state.storage.get("writes")) ?? 0,
      }));
    }
    const chunks = Number(url.searchParams.get("chunks") ?? 8);
    const delayMs = Number(url.searchParams.get("delay") ?? 50);
    const size = Number(url.searchParams.get("size") ?? 16);
    // A durable write BEFORE any byte is emitted: if the response streams
    // while this is unreplicated, the client has observed an unrecoverable
    // effect.
    const writes = ((await this.state.storage.get("writes")) ?? 0) + 1;
    await this.state.storage.put("writes", writes);
    const encoder = new TextEncoder();
    const stream = new ReadableStream({
      async start(controller) {
        for (let i = 0; i < chunks; i++) {
          // Each chunk is self-describing so the client can verify order,
          // completeness, and that nothing was coalesced or truncated.
          const payload = `${i}:${"x".repeat(size)}\n`;
          controller.enqueue(encoder.encode(payload));
          if (delayMs > 0) await new Promise((r) => setTimeout(r, delayMs));
        }
        controller.close();
      },
    });
    return new Response(stream, {
      headers: { "content-type": "text/plain", "x-writes": String(writes) },
    });
  }
}
export default {
  fetch(request, env) {
    const url = new URL(request.url);
    const name = url.searchParams.get("n") ?? "stream-1";
    return env.STREAMER.get(env.STREAMER.idFromName(name)).fetch(request);
  },
};
