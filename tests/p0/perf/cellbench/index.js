// Warm-path benchmark: a DO with a trivial handler. Measures the cell dispatch
// path (tokio → mpsc → JS thread → V8) with no storage in the way.
export class Bench {
  constructor(state, env) { this.state = state; }
  async fetch(request) { return new Response("ok"); }
}
export default {
  async fetch(request, env) {
    return env.BENCH.get(env.BENCH.idFromName("b1")).fetch(request);
  }
};
