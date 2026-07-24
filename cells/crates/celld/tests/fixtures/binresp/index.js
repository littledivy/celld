export class B {
  constructor(state, env) { this.state = state; }
  async fetch(request) {
    const buf = new Uint8Array(256);
    for (let i = 0; i < 256; i++) buf[i] = i;
    return new Response(buf, { headers: { "content-type": "application/octet-stream" } });
  }
}
export default { async fetch(request, env) { return env.B.get(env.B.idFromName("b")).fetch(request); } };
