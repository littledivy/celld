// One Counter cell per /c/<name> path. Each cell is its own SQLite
// database; concurrent requests to the same name serialize on its thread.
export class Counter {
  constructor(state, env) {
    this.state = state;
  }

  async fetch(request) {
    let n = (await this.state.storage.get("n")) ?? 0;
    n++;
    await this.state.storage.put("n", n);
    const name = new URL(request.url).pathname.slice("/c/".length);
    return Response.json({ name, n });
  }
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname.startsWith("/c/") && url.pathname.length > 3) {
      const name = url.pathname.slice("/c/".length);
      const id = env.COUNTER.idFromName(name);
      return env.COUNTER.get(id).fetch(request);
    }
    return new Response(
      "celld demo. Try: curl http://localhost:8080/c/hello\n",
      { status: url.pathname === "/" ? 200 : 404 },
    );
  },
};
