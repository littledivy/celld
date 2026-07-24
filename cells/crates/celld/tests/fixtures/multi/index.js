// Routes /name -> cell "M:name", DO returns "ok" (no storage) — isolates
// multi-cell DISPATCH cost, not storage.
export class M {
  constructor(state, env) { this.state = state; }
  async fetch(request) { return new Response("ok " + new URL(request.url).pathname); }
}
export default {
  async fetch(request, env) {
    const name = new URL(request.url).pathname.slice(1) || "default";
    return env.M.get(env.M.idFromName(name)).fetch(request);
  }
};
