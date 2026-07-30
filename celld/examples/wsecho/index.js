// Hibernatable WebSocket: a DO whose webSocketMessage echoes and persists a
// count. The socket is held by the host, so the DO can hibernate between
// messages and wake with count intact. celld route: ws://.../__ws/W:w
export class W {
  constructor(state, env) { this.state = state; }
  async fetch(request) { return new Response("ws only"); }
  async webSocketMessage(ws, msg) {
    let count = (await this.state.storage.get("count")) ?? 0;
    count++;
    await this.state.storage.put("count", count);
    ws.send(JSON.stringify({ echo: msg, count }));
  }
}
export default {
  async fetch(request, env) {
    return env.W.get(env.W.idFromName("w")).fetch(request);
  }
};
