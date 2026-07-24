// Same dispatch path plus exactly one SQLite read per request.
export class Bench {
  constructor(state, env) { this.state = state; }
  async fetch(request) {
    const n = (await this.state.storage.get("n")) ?? 0;
    return new Response(String(n));
  }
}
export default {
  async fetch(request, env) {
    return env.BENCH.get(env.BENCH.idFromName("b1")).fetch(request);
  }
};
