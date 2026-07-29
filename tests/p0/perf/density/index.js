// Density fixture: one trivial DO per path segment, no storage in the way.
// `/cN` activates cell N, so N requests leave N resident cells behind.
export class Cell {
  constructor(state, env) { this.state = state; }
  async fetch(request) { return new Response("ok"); }
}
export default {
  async fetch(request, env) {
    const name = new URL(request.url).pathname.slice(1) || "c0";
    return env.CELL.get(env.CELL.idFromName(name)).fetch(request);
  },
};
