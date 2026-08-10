// The knee fixture: the cheapest honest request on each path.
//
// Deliberately does no work beyond dispatch, so the curve measures celld's
// request path rather than the worker's. `/c/*` routes through a cell so the
// stateless and cell paths can be charted against the same load generator.
export class Cell {
  constructor(state) {
    this.state = state;
  }
  async fetch(request) {
    const url = new URL(request.url);
    if (url.pathname === "/c/noop") return Response.json({ ok: true, path: "cell" });
    if (url.pathname === "/c/write") {
      const n = ((await this.state.storage.get("n")) ?? 0) + 1;
      await this.state.storage.put("n", n);
      return Response.json({ ok: true, n });
    }
    return new Response("not found", { status: 404 });
  }
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname === "/health") return new Response("ready");
    if (url.pathname === "/w/noop") return Response.json({ ok: true, path: "stateless" });
    // Holds its affiliation across an await: the shape that fills
    // CELLD_MAX_REQUESTS and exposes admission shedding. A node with
    // CELLD_MAX_REQUESTS=N has a hard capacity of N/(ms/1000) rps here.
    if (url.pathname === "/w/slow") {
      const ms = Number(url.searchParams.get("ms") ?? 50);
      await new Promise((resolve) => setTimeout(resolve, ms));
      return Response.json({ ok: true, path: "slow" });
    }
    // CPU-bound JS: the shape that makes the isolate the bottleneck rather
    // than the HTTP path. One isolate can run one of these at a time, because
    // v8::Locker admits a single thread, so this is what isolate scaling has
    // to move.
    if (url.pathname === "/w/cpu") {
      const iterations = Number(url.searchParams.get("iterations") ?? 20000);
      let value = Number(url.searchParams.get("seed") ?? 0) >>> 0;
      for (let i = 0; i < iterations; i++) {
        value = Math.imul(value ^ i, 0x9e3779b1) >>> 0;
        value = ((value << 13) | (value >>> 19)) >>> 0;
      }
      return Response.json({ ok: true, path: "cpu", value });
    }
    if (url.pathname.startsWith("/c/")) {
      // `seed=rand` picks a fresh cell per request, so a generator that can
      // only send one fixed URL (wrk) still spreads dispatch across the
      // cell space instead of hammering one cell's single loop.
      const param = url.searchParams.get("seed") ?? "0";
      const seed = param === "rand" ? Math.floor(Math.random() * 997) : param;
      return env.CELL.getByName(`k-${seed}`).fetch(request);
    }
    return new Response("not found", { status: 404 });
  },
};
