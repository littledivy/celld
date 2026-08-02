// Outbound WebSocket client probe: the same work driven through both paths
// celld now supports, so their behaviour under load can be compared directly.
//
//   /do?...      a Durable Object opens the socket. Cell-backed delivery: the
//                socket outlives the event and pins its cell resident.
//   /worker?...  a stateless Worker opens it. Isolate-polled delivery: the
//                socket lives and dies with the request.
//
// Each request opens a socket, exchanges `messages` frames, and closes.

const TEXT = "x".repeat(64);

async function exchange(target, messages, binary) {
  const started = Date.now();
  return await new Promise((resolve) => {
    let socket;
    try {
      socket = new WebSocket(target, []);
    } catch (error) {
      resolve({ ok: false, stage: "construct", error: String(error) });
      return;
    }
    let seen = 0;
    let opened = 0;
    const timer = setTimeout(() => {
      try {
        socket.close(1000, "timeout");
      } catch { /* already closing */ }
      resolve({ ok: false, stage: "timeout", seen, opened_ms: opened });
    }, 25000);
    const send = () => {
      if (binary) socket.send(new Uint8Array(64));
      else socket.send(TEXT);
    };
    socket.addEventListener("open", () => {
      opened = Date.now() - started;
      send();
    });
    socket.addEventListener("message", () => {
      seen++;
      if (seen < messages) {
        send();
        return;
      }
      clearTimeout(timer);
      resolve({
        ok: true,
        seen,
        opened_ms: opened,
        total_ms: Date.now() - started,
      });
      try {
        socket.close(1000, "done");
      } catch { /* already closing */ }
    });
    socket.addEventListener("error", (event) => {
      clearTimeout(timer);
      resolve({
        ok: false,
        stage: "error",
        seen,
        error: String(event?.message ?? ""),
      });
    });
  });
}

export class WsClient {
  constructor(state) {
    this.state = state;
  }
  async fetch(request) {
    const url = new URL(request.url);
    const result = await exchange(
      url.searchParams.get("target"),
      Number(url.searchParams.get("messages") ?? 4),
      url.searchParams.get("binary") === "1",
    );
    // Touch storage so the cell is a real Durable Object, not a shell.
    const count = ((await this.state.storage.get("runs")) ?? 0) + 1;
    await this.state.storage.put("runs", count);
    return Response.json({ ...result, path: "do", runs: count });
  }
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname === "/worker") {
      const result = await exchange(
        url.searchParams.get("target"),
        Number(url.searchParams.get("messages") ?? 4),
        url.searchParams.get("binary") === "1",
      );
      return Response.json({ ...result, path: "worker" });
    }
    if (url.pathname === "/do") {
      const name = url.searchParams.get("cell") ?? "ws-client-0";
      return env.WS_CLIENT.get(env.WS_CLIENT.idFromName(name)).fetch(request);
    }
    return new Response("ws-client-probe", { status: 200 });
  },
};
