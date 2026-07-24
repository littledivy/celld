export class P {
  constructor(state, env) { this.state = state; }
  async fetch(request) {
    const items = [];
    for (let i = 0; i < 200; i++)
      items.push({ id: i, name: "item-" + i, tag: "abcdefghijklmnop", active: i % 2 === 0, note: "some descriptive text here" });
    return new Response(JSON.stringify({ ok: true, count: items.length, items }),
      { headers: { "content-type": "application/json" } });
  }
}
export default {
  async fetch(request, env) {
    return env.P.get(env.P.idFromName("p1")).fetch(request);
  }
};
