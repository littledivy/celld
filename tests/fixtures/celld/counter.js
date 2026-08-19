export class Counter {
  constructor(state) {
    this.state = state;
  }

  async fetch(request) {
    // A response the caller must receive incrementally: the first chunk is
    // immediate, the rest arrives much later. A forwarding node that buffers
    // instead of streaming cannot tell the difference until it is measured.
    if (request && new URL(request.url).searchParams.has("stream")) {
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
    // A handler whose only mutation is deleteAll: the DROP TABLE sweep
    // changes no rows, so only the schema-cookie term of write_position can
    // put this response behind the output gate.
    if (request && new URL(request.url).searchParams.has("wipe")) {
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
    const count = (await this.state.storage.get("count")) ?? 0;
    await this.state.storage.put("count", count + 1);
    return new Response(String(count + 1), {
      headers: { "content-type": "text/plain" },
    });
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
