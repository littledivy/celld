export class RegularSocket {
  fetch() {
    const pair = new WebSocketPair();
    const server = pair[0];
    server.accept();
    server.addEventListener("message", (event) => {
      server.send(`echo:${event.data}`);
    });
    return new Response(null, { status: 101, webSocket: pair[1] });
  }
}

export default {
  fetch(request, env) {
    return env.REGULAR.get(env.REGULAR.idFromName(new URL(request.url).pathname)).fetch(request);
  },
};
