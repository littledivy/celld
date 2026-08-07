// A connect handler that writes before it speaks: the ready frame it sends
// after a storage write is exactly the frame the output gate must hold and
// then deliver — not silently lose. The frame's flush outlives the dispatch
// that produced it, which is the property under test.
export class Greeter {
  constructor(state) {
    this.state = state;
  }

  async fetch(request) {
    if (request.headers.get("Upgrade")?.toLowerCase() === "websocket") {
      const pair = new WebSocketPair();
      this.state.acceptWebSocket(pair[0]);
      const greeted = ((await this.state.storage.get("greeted")) ?? 0) + 1;
      await this.state.storage.put("greeted", greeted);
      pair[0].send(JSON.stringify({ type: "ready", greeted }));
      return new Response(null, { status: 101, webSocket: pair[1] });
    }
    return new Response("greeter");
  }

  webSocketMessage(ws, message) {
    ws.send(`echo:${message}`);
  }
}

export default {
  fetch(request, env) {
    const id = env.GREETER.idFromName("the-greeter");
    return env.GREETER.get(id).fetch(request);
  },
};
