// Outbound WebSocket suites, extracted verbatim from runtime_modes.ts:
// the client-behaviour matrix and the concurrent-load stress. The
// harness lives in modes_shared.ts.
import assert from "node:assert/strict";
import { availableLoopbackPort, binary, managedBucket, origin } from "./modes_shared.ts";

export async function outboundWebSocketClients(): Promise<void> {
  const source = `
    export class Client {
      constructor(state) { this.state = state; this.held = []; }
      async fetch(request) {
        const url = new URL(request.url);
        const target = url.searchParams.get("url");
        const mode = url.searchParams.get("mode") ?? "text";
        const protocols = url.searchParams.get("proto")
          ? [url.searchParams.get("proto")] : [];
        if (url.pathname === "/abrupt") {
          // Open, ask the peer to vanish, and report what the socket saw. A
          // remote peer disappearing is the ordinary failure for an outbound
          // socket, and must surface as an error event then unclean close.
          const seen = [];
          const outcome = await new Promise((resolve) => {
            const socket = new WebSocket(target, []);
            const done = setTimeout(
              () => resolve({ ok: false, stage: "stuck", seen }),
              20000,
            );
            socket.addEventListener("error", () => seen.push("error"));
            socket.addEventListener("close", (event) => {
              seen.push("close");
              clearTimeout(done);
              resolve({
                ok: true,
                seen,
                code: event.code,
                wasClean: event.wasClean,
              });
            });
          });
          return Response.json(outcome);
        }
        if (url.pathname === "/spec") {
          const failures = [];
          const check = (name, fn) => {
            try {
              fn();
            } catch (error) {
              failures.push(name + ": " + String(error));
            }
          };
          const expectThrow = (name, fn, expected) => {
            try {
              fn();
              failures.push(name + ": expected " + expected);
            } catch (error) {
              if (error?.name !== expected) {
                failures.push(name + ": got " + error?.name);
              }
            }
          };
          check("statics", () => {
            if (WebSocket.CONNECTING !== 0 || WebSocket.OPEN !== 1 ||
              WebSocket.CLOSING !== 2 || WebSocket.CLOSED !== 3) {
              throw new Error("spec ready-state constants missing");
            }
          });
          check("emptyProtocolsArray", () => {
            const ws = new WebSocket("wss://example.invalid/", []);
            if (ws.url !== "wss://example.invalid/") throw new Error("url " + ws.url);
            if (ws.protocol !== "") throw new Error("protocol " + ws.protocol);
            if (ws.readyState !== WebSocket.CONNECTING) {
              throw new Error("readyState " + ws.readyState);
            }
            ws.close();
          });
          check("singleProtocolString", () => {
            const ws = new WebSocket("wss://example.invalid/", "chat");
            ws.close();
          });
          expectThrow(
            "invalidProtocolToken",
            () => new WebSocket("wss://example.invalid/", "has spaces"),
            "SyntaxError",
          );
          expectThrow(
            "duplicateProtocols",
            () => new WebSocket("wss://example.invalid/", ["chat", "chat"]),
            "SyntaxError",
          );
          expectThrow(
            "closeReasonTooLong",
            () => {
              const ws = new WebSocket("wss://example.invalid/");
              ws.close(1000, "x".repeat(124));
            },
            "SyntaxError",
          );
          expectThrow(
            "closeReasonMultibyteExceeds",
            () => {
              const ws = new WebSocket("wss://example.invalid/");
              ws.close(1000, "\u00e9".repeat(62));
            },
            "SyntaxError",
          );
          check("closeReasonExact123Bytes", () => {
            const ws = new WebSocket("wss://example.invalid/");
            ws.close(1000, "x".repeat(123));
          });
          return Response.json({ ok: failures.length === 0, failures });
        }
        const hold = url.pathname === "/hold";
        const result = await new Promise((resolve) => {
          let socket;
          try {
            socket = new WebSocket(target, protocols);
          } catch (error) {
            resolve({ ok: false, stage: "construct", message: String(error) });
            return;
          }
          const timer = setTimeout(
            () => resolve({ ok: false, stage: "stuck" }),
            25000,
          );
          socket.addEventListener("open", async () => {
            if (hold) {
              this.held.push(socket);
              clearTimeout(timer);
              resolve({ ok: true, held: true, protocol: socket.protocol });
              return;
            }
            // A write before the send arms the output gate: the frame
            // describes an effect of a write the fleet has not yet proven
            // durable, so the host holds it until it has.
            if (mode === "gated") {
              const n = ((await this.state.storage.get("n")) ?? 0) + 1;
              await this.state.storage.put("n", n);
              socket.send("gated-" + n);
              return;
            }
            if (mode === "binary") socket.send(new Uint8Array([7, 8, 9]));
            else socket.send("ping");
          });
          socket.addEventListener("message", (event) => {
            clearTimeout(timer);
            const binary = event.data instanceof ArrayBuffer;
            resolve({
              ok: true,
              binary,
              protocol: socket.protocol,
              data: binary
                ? Array.from(new Uint8Array(event.data))
                : event.data,
            });
            socket.close(1000, "done");
          });
          socket.addEventListener("error", (event) => {
            clearTimeout(timer);
            resolve({
              ok: false,
              stage: "error",
              message: String(event?.message ?? ""),
            });
          });
        });
        return Response.json(result);
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/upgrade") {
          // The other Cloudflare idiom: fetch with an Upgrade header. The
          // socket arrives on the response and delivers nothing until
          // accept() is called.
          const response = await fetch(url.searchParams.get("url"), {
            headers: { Upgrade: "websocket" },
          });
          const socket = response.webSocket;
          if (!socket) {
            return Response.json({
              ok: false,
              stage: "declined",
              status: response.status,
              body: await response.text(),
            });
          }
          socket.accept();
          const result = await new Promise((resolve) => {
            const timer = setTimeout(
              () => resolve({ ok: false, stage: "stuck" }),
              20000,
            );
            socket.addEventListener("message", (event) => {
              clearTimeout(timer);
              resolve({ ok: true, status: response.status, data: event.data });
              socket.close(1000, "done");
            });
            socket.send("upgrade-ping");
          });
          return Response.json(result);
        }
        if (url.pathname === "/worker") {
          // No Durable Object anywhere: this is the Cloudflare case celld
          // could not express, where the socket belongs to the request.
          const target = url.searchParams.get("url");
          const result = await new Promise((resolve) => {
            let socket;
            try {
              socket = new WebSocket(target, []);
            } catch (error) {
              resolve({ ok: false, stage: "construct", message: String(error) });
              return;
            }
            const timer = setTimeout(
              () => resolve({ ok: false, stage: "stuck" }),
              20000,
            );
            socket.addEventListener("open", () => socket.send("worker-ping"));
            socket.addEventListener("message", (event) => {
              clearTimeout(timer);
              resolve({ ok: true, data: event.data, protocol: socket.protocol });
              socket.close(1000, "done");
            });
            socket.addEventListener("error", (event) => {
              clearTimeout(timer);
              resolve({
                ok: false,
                stage: "error",
                message: String(event?.message ?? ""),
              });
            });
          });
          return Response.json(result);
        }
        const name = url.searchParams.get("cell") ?? "one";
        return env.CLIENT.get(env.CLIENT.idFromName(name)).fetch(request);
      },
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["Client"],
    sqliteClasses: ["Client"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "CLIENT",
        class_name: "Client",
      }],
    },
  });

  // An echo server that negotiates a subprotocol when one is offered.
  const echo = Deno.serve({ hostname: "127.0.0.1", port: 0 }, (request) => {
    if (new URL(request.url).pathname === "/decline") {
      return new Response("no upgrade here", { status: 404 });
    }
    const offered = request.headers.get("sec-websocket-protocol");
    const protocol = offered?.split(",")[0]?.trim();
    const { socket, response } = Deno.upgradeWebSocket(
      request,
      protocol ? { protocol } : {},
    );
    socket.binaryType = "arraybuffer";
    socket.onmessage = (event) => {
      try {
        socket.send(event.data);
      } catch {
        // Peer closed first.
      }
    };
    socket.onerror = () => {};
    return response;
  });
  const echoPort = (echo.addr as Deno.NetAddr).port;

  // A peer that completes a real handshake and then drops the transport with
  // no close frame — a crashed or partitioned server. Deno's own socket
  // cannot express this: it refuses to send 1006 and falls back to a clean
  // close, which is precisely the case that must NOT be reported here.
  const vanish = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const vanishPort = (vanish.addr as Deno.NetAddr).port;
  const vanishLoop = (async () => {
    for await (const connection of vanish) {
      (async () => {
        try {
          const buffer = new Uint8Array(4096);
          const read = await connection.read(buffer);
          const request = new TextDecoder().decode(
            buffer.subarray(0, read ?? 0),
          );
          const key = /sec-websocket-key:\s*(\S+)/i.exec(request)?.[1] ?? "";
          const digest = await crypto.subtle.digest(
            "SHA-1",
            new TextEncoder().encode(
              key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11",
            ),
          );
          const accept = btoa(String.fromCharCode(...new Uint8Array(digest)));
          await connection.write(
            new TextEncoder().encode(
              "HTTP/1.1 101 Switching Protocols\r\n" +
                "Upgrade: websocket\r\nConnection: Upgrade\r\n" +
                `Sec-WebSocket-Accept: ${accept}\r\n\r\n`,
            ),
          );
        } catch {
          // The drop below is the point.
        }
        try {
          connection.close();
        } catch {
          // Already closed.
        }
      })();
    }
  })();

  // A listener that completes the TCP connect and then says nothing, so the
  // handshake hangs and only the host-side timeout can end it.
  const blackhole = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const blackholePort = (blackhole.addr as Deno.NetAddr).port;
  const held: Deno.Conn[] = [];
  const blackholeLoop = (async () => {
    for await (const connection of blackhole) held.push(connection);
  })();

  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-obws-" });
  const port = availableLoopbackPort();
  const child = new Deno.Command(binary, {
    args: [
      "--bucket",
      "s3://managed-test",
      "--endpoint",
      origin(bucket.server),
      "--listen",
      `127.0.0.1:${port}`,
    ],
    env: {
      TMPDIR: runtimeDirectory,
      CELLD_TTL_MS: "60000",
      // Bucket posture pinned: this suite asserts pre-fleet-default
      // semantics (idle I/O counts, ack-time C1 reads).
      CELLD_DURABILITY: "bucket",
      CELLD_NODE: "outbound-ws",
      // Short enough to assert on, long enough not to race a local handshake.
      CELLD_OUTBOUND_WS_CONNECT_MS: "2000",
      CELLD_MAX_OUTBOUND_WEBSOCKETS: "2",
      // A ceiling of 4 leaves room for 2 pinned cells at 50%, so the
      // node-wide outbound budget is reachable inside a test.
      CELLD_MAX_RESIDENT_CELLS: "4",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "celld=warn",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();

  const call = async (path: string, query: string) => {
    const response = await fetch(
      `http://127.0.0.1:${port}${path}?${query}`,
      { signal: AbortSignal.timeout(30_000) },
    );
    return await response.json() as Record<string, unknown>;
  };
  const wsUrl = (path = "") => `ws://127.0.0.1:${echoPort}${path}`;

  try {
    // Wait for the deployment before the first outbound attempt.
    const deadline = Date.now() + 20_000;
    let ready = false;
    while (Date.now() < deadline && !ready) {
      try {
        const probe = await call(
          "/connect",
          `url=${encodeURIComponent(wsUrl())}&cell=warmup`,
        );
        ready = probe.ok === true;
      } catch {
        await new Promise((resolve) => setTimeout(resolve, 150));
      }
    }
    assert.ok(ready, "the fixture must complete one outbound round trip");

    const text = await call(
      "/connect",
      `url=${encodeURIComponent(wsUrl())}&cell=text&proto=chat.v1`,
    );
    assert.equal(text.ok, true, `text round trip failed: ${JSON.stringify(text)}`);
    assert.equal(text.binary, false, "a text frame must arrive as a string");
    assert.equal(text.data, "ping");
    assert.equal(
      text.protocol,
      "chat.v1",
      "the negotiated subprotocol must reach the socket",
    );

    // A frame the output gate held must still be sent once the write behind
    // it is durable. The queue of held frames is filled inside the isolate
    // and drained by an op, and an op runs on the host runtime — so while
    // that queue was thread-local it was drained empty on the wrong thread
    // and the frame never left the process. Nothing covered this.
    const gated = await call(
      "/connect",
      `url=${encodeURIComponent(wsUrl())}&cell=gated&mode=gated`,
    );
    assert.equal(gated.ok, true, `gated round trip failed: ${JSON.stringify(gated)}`);
    assert.equal(
      gated.data,
      "gated-1",
      "a frame held by the output gate must still reach the peer",
    );

    const binary = await call(
      "/connect",
      `url=${encodeURIComponent(wsUrl())}&cell=binary&mode=binary`,
    );
    assert.equal(binary.ok, true, `binary round trip failed: ${JSON.stringify(binary)}`);
    assert.equal(
      binary.binary,
      true,
      "a binary frame must arrive as an ArrayBuffer, not a lossy string",
    );
    assert.deepEqual(binary.data, [7, 8, 9]);

    // A handshake that never completes must end at the host timeout, not hang
    // the originating event. The fixture's own 25s guard would report "stuck".
    const started = Date.now();
    const stalled = await call(
      "/connect",
      `url=${encodeURIComponent(`ws://127.0.0.1:${blackholePort}/`)}&cell=stalled`,
    );
    const elapsed = Date.now() - started;
    assert.equal(
      stalled.stage,
      "error",
      `a stalled handshake must surface as an error: ${JSON.stringify(stalled)}`,
    );
    assert.ok(
      elapsed < 15_000,
      `the handshake timeout must bound the wait, took ${elapsed}ms`,
    );

    // The per-cell ceiling: two sockets held open, the third refused.
    for (const index of [1, 2]) {
      const holdResult = await call(
        "/hold",
        `url=${encodeURIComponent(wsUrl())}&cell=capped`,
      );
      assert.equal(
        holdResult.ok,
        true,
        `hold ${index} must succeed: ${JSON.stringify(holdResult)}`,
      );
    }
    const refused = await call(
      "/connect",
      `url=${encodeURIComponent(wsUrl())}&cell=capped`,
    );
    assert.equal(
      refused.ok,
      false,
      `the third outbound socket must be refused: ${JSON.stringify(refused)}`,
    );
    assert.match(
      String(refused.message),
      /outbound WebSocket/i,
      "the refusal must name the outbound socket ceiling",
    );

    // The Cloudflare case: a socket opened from a plain Worker, with no
    // Durable Object involved. celld required a DO event until now.
    const worker = await call(
      "/worker",
      `url=${encodeURIComponent(wsUrl())}`,
    );
    assert.equal(
      worker.ok,
      true,
      `a Worker must be able to open an outbound socket: ${JSON.stringify(worker)}`,
    );
    assert.equal(worker.data, "worker-ping");

    // fetch() with an Upgrade header, from a Worker.
    const upgraded = await call(
      "/upgrade",
      `url=${encodeURIComponent(wsUrl())}`,
    );
    assert.equal(
      upgraded.ok,
      true,
      `fetch upgrade must yield a live socket: ${JSON.stringify(upgraded)}`,
    );
    assert.equal(upgraded.status, 101, "an upgraded response is 101");
    assert.equal(upgraded.data, "upgrade-ping");

    // A server that answers without upgrading returns an ordinary response,
    // not a connection error, and carries no socket.
    const declined = await call(
      "/upgrade",
      `url=${encodeURIComponent(`ws://127.0.0.1:${echoPort}/decline`)}`,
    );
    assert.equal(
      declined.stage,
      "declined",
      `a refused upgrade is an ordinary response: ${JSON.stringify(declined)}`,
    );
    assert.equal(declined.status, 404);
    assert.equal(declined.body, "no upgrade here");

    // An abnormal close must fire `error` before `close`, per the spec and
    // workerd. celld fired only `close`, so onerror never ran.
    const abrupt = await call(
      "/abrupt",
      `url=${encodeURIComponent(`ws://127.0.0.1:${vanishPort}/`)}&cell=abrupt`,
    );
    assert.equal(
      abrupt.ok,
      true,
      `the abrupt-close probe must finish: ${JSON.stringify(abrupt)}`,
    );
    assert.deepEqual(
      abrupt.seen,
      ["error", "close"],
      `an abnormal close fires error then close: ${JSON.stringify(abrupt)}`,
    );
    assert.equal(abrupt.wasClean, false);

    // Constructor and close() validation, ported from workerd's
    // `websocket-constructor-test.js` (the cases that need no live peer).
    const spec = await call("/spec", "cell=spec");
    assert.deepEqual(
      spec,
      { ok: true, failures: [] },
      `WebSocket constructor conformance: ${JSON.stringify(spec)}`,
    );

    // workerd rejects a non-ws scheme in the constructor, synchronously.
    const badScheme = await call(
      "/connect",
      `url=${encodeURIComponent("http://127.0.0.1:1/")}&cell=scheme`,
    );
    assert.equal(
      badScheme.stage,
      "construct",
      `a non-ws scheme must throw from the constructor: ${JSON.stringify(badScheme)}`,
    );
    assert.match(String(badScheme.message), /ws or wss/);

    // The per-cell ceiling is per cell: a second cell may still pin one.
    const other = await call(
      "/hold",
      `url=${encodeURIComponent(wsUrl())}&cell=elsewhere`,
    );
    assert.equal(
      other.ok,
      true,
      `the per-cell ceiling must not be node-wide: ${JSON.stringify(other)}`,
    );

    // But the node-wide budget is: an outbound socket pins its cell against
    // eviction, so pinning the whole residency ceiling would leave the sweep
    // nothing to evict and admission waiting on capacity that cannot be
    // freed. With a ceiling of 4, two pinned cells is the limit.
    const pinned = await call(
      "/hold",
      `url=${encodeURIComponent(wsUrl())}&cell=third-pin`,
    );
    assert.equal(
      pinned.ok,
      false,
      `a third pinned cell must be refused: ${JSON.stringify(pinned)}`,
    );
    assert.match(
      String(pinned.message),
      /residency ceiling/,
      "the refusal must name the node-wide pin budget",
    );
  } finally {
    try {
      child.kill("SIGKILL");
    } catch {
      // Already exited.
    }
    await child.status;
    for (const connection of held) {
      try {
        connection.close();
      } catch {
        // Already closed.
      }
    }
    try {
      blackhole.close();
    } catch {
      // Already closed.
    }
    await blackholeLoop.catch(() => {});
    try {
      vanish.close();
    } catch {
      // Already closed.
    }
    await vanishLoop.catch(() => {});
    await echo.shutdown();
    await bucket.server.shutdown();
    // The replicator child can still be writing as it dies; a failed cleanup
    // must not mask the assertions above.
    try {
      await Deno.remove(runtimeDirectory, { recursive: true });
    } catch {
      // Left for the OS.
    }
  }
}

/// Load through both outbound-WebSocket delivery paths at once.
///
/// The two paths have different machinery and different failure modes. A
/// Durable Object socket is pushed events by the host and pins its cell
/// resident; a Worker socket is polled by the isolate and is torn down by the
/// request's region. Under concurrency the interesting question is not
/// throughput but whether either path leaks: sockets that outlive their
/// request, queues left in the registry, cells pinned by connections nobody
/// holds any more.
///
/// The echo peer counts opens and closes, so a leak shows up as a gap.
export async function outboundWebSocketsSurviveConcurrentLoad(): Promise<void> {
  const source = `
    const TEXT = "y".repeat(32);
    async function exchange(target, rounds) {
      return await new Promise((resolve) => {
        let socket;
        try {
          socket = new WebSocket(target, []);
        } catch (error) {
          resolve({ ok: false, stage: "construct" });
          return;
        }
        let seen = 0;
        const timer = setTimeout(() => resolve({ ok: false, stage: "stuck" }), 20000);
        socket.addEventListener("open", () => socket.send(TEXT));
        socket.addEventListener("message", () => {
          seen++;
          if (seen < rounds) { socket.send(TEXT); return; }
          clearTimeout(timer);
          resolve({ ok: true, seen });
          socket.close(1000, "done");
        });
        socket.addEventListener("error", () => {
          clearTimeout(timer);
          resolve({ ok: false, stage: "error", seen });
        });
      });
    }
    export class WsClient {
      constructor(state) { this.state = state; }
      async fetch(request) {
        const url = new URL(request.url);
        const result = await exchange(
          url.searchParams.get("target"),
          Number(url.searchParams.get("rounds") ?? 3),
        );
        const runs = ((await this.state.storage.get("runs")) ?? 0) + 1;
        await this.state.storage.put("runs", runs);
        return Response.json({ ...result, path: "do", runs });
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/abandon") {
          // Open and walk away without closing. Nothing in the application
          // will ever close this socket; only the request's region can.
          const socket = new WebSocket(url.searchParams.get("target"), []);
          await new Promise((resolve) => {
            socket.addEventListener("open", resolve);
            socket.addEventListener("error", resolve);
          });
          return Response.json({ ok: true, path: "abandon" });
        }
        if (url.pathname === "/worker") {
          const result = await exchange(
            url.searchParams.get("target"),
            Number(url.searchParams.get("rounds") ?? 3),
          );
          return Response.json({ ...result, path: "worker" });
        }
        const name = url.searchParams.get("cell") ?? "c0";
        return env.WS_CLIENT.get(env.WS_CLIENT.idFromName(name)).fetch(request);
      },
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["WsClient"],
    sqliteClasses: ["WsClient"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "WS_CLIENT",
        class_name: "WsClient",
      }],
    },
  });

  let opened = 0;
  let closed = 0;
  const echo = Deno.serve({ hostname: "127.0.0.1", port: 0 }, (request) => {
    const { socket, response } = Deno.upgradeWebSocket(request);
    socket.binaryType = "arraybuffer";
    opened++;
    socket.onmessage = (event) => {
      try {
        socket.send(event.data);
      } catch {
        // Peer closed first.
      }
    };
    socket.onclose = () => {
      closed++;
    };
    socket.onerror = () => {};
    return response;
  });
  const target = `ws://127.0.0.1:${(echo.addr as Deno.NetAddr).port}/`;

  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-ws-stress-" });
  const port = availableLoopbackPort();
  const child = new Deno.Command(binary, {
    args: [
      "--bucket",
      "s3://managed-test",
      "--endpoint",
      origin(bucket.server),
      "--listen",
      `127.0.0.1:${port}`,
    ],
    env: {
      TMPDIR: runtimeDirectory,
      CELLD_TTL_MS: "60000",
      // Bucket posture pinned: this suite asserts pre-fleet-default
      // semantics (idle I/O counts, ack-time C1 reads).
      CELLD_DURABILITY: "bucket",
      CELLD_NODE: "ws-stress",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "celld=warn",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();

  const CONCURRENCY = 24;
  const PER_PATH = 240;
  const CELLS = 40;
  const results = { do: { ok: 0, fail: 0 }, worker: { ok: 0, fail: 0 } };
  const stages: Record<string, number> = {};
  let liveOpened = -1;
  let liveClosed = -1;

  try {
    // Wait for the deployment, then a warm round trip on each path.
    const deadline = Date.now() + 30_000;
    let ready = false;
    while (Date.now() < deadline && !ready) {
      try {
        const probe = await fetch(
          `http://127.0.0.1:${port}/worker?target=${encodeURIComponent(target)}&rounds=1`,
          { signal: AbortSignal.timeout(3000) },
        );
        ready = ((await probe.json()) as { ok?: boolean }).ok === true;
      } catch {
        await new Promise((resolve) => setTimeout(resolve, 200));
      }
    }
    assert.ok(ready, "the probe must complete one outbound round trip");

    // Abandoned sockets first: if the region does not reclaim them, the peer
    // still holds them open when the leak check runs at the end.
    const ABANDONED = 40;
    for (let batch = 0; batch < ABANDONED; batch += 8) {
      await Promise.all(
        Array.from({ length: Math.min(8, ABANDONED - batch) }, async () => {
          const url = new URL(`http://127.0.0.1:${port}/abandon`);
          url.searchParams.set("target", target);
          // The pump is registered as waitUntil work, so a socket nobody
          // closes keeps the request open until the region reclaims it.
          // Without that, this call never returns.
          const response = await fetch(url, {
            signal: AbortSignal.timeout(30_000),
          }).catch((error) => {
            throw new Error(
              `an abandoned socket blocked its request: ${error}`,
            );
          });
          assert.equal(
            ((await response.json()) as { ok?: boolean }).ok,
            true,
            "an abandoned-socket request must still answer",
          );
        }),
      );
    }

    let issued = 0;
    const drive = async () => {
      for (;;) {
        const seq = issued++;
        if (seq >= PER_PATH * 2) return;
        const path = seq % 2 === 0 ? "do" : "worker";
        const url = new URL(`http://127.0.0.1:${port}/${path}`);
        url.searchParams.set("target", target);
        url.searchParams.set("rounds", "3");
        if (path === "do") url.searchParams.set("cell", `c${seq % CELLS}`);
        try {
          const response = await fetch(url, {
            signal: AbortSignal.timeout(30_000),
          });
          const body = await response.json() as { ok?: boolean; stage?: string };
          if (body.ok) results[path].ok++;
          else {
            results[path].fail++;
            const key = `${path}:${body.stage ?? "unknown"}`;
            stages[key] = (stages[key] ?? 0) + 1;
          }
        } catch (error) {
          results[path].fail++;
          const key = `${path}:${error instanceof Error ? error.name : "throw"}`;
          stages[key] = (stages[key] ?? 0) + 1;
        }
      }
    };
    await Promise.all(Array.from({ length: CONCURRENCY }, () => drive()));

    // Read the leak counters while celld is still ALIVE. Killing the process
    // closes every socket, so a gap measured after teardown is always zero
    // and the check would prove nothing.
    await new Promise((resolve) => setTimeout(resolve, 2000));
    liveOpened = opened;
    liveClosed = closed;
  } finally {
    try {
      child.kill("SIGKILL");
    } catch {
      // Already exited.
    }
    await child.status;
    await echo.shutdown().catch(() => {});
    await bucket.server.shutdown();
    try {
      await Deno.remove(runtimeDirectory, { recursive: true });
    } catch {
      // The replicator child may still be writing.
    }
  }

  assert.equal(
    results.do.fail + results.worker.fail,
    0,
    `both paths must complete under load: ${JSON.stringify({ results, stages })}`,
  );
  assert.equal(results.do.ok, PER_PATH);
  assert.equal(results.worker.ok, PER_PATH);
  // Every socket opened must have been closed. A Worker socket the region
  // forgot, or a cell socket left behind by a finished event, shows up here as
  // a peer connection that never went away.
  assert.ok(
    liveOpened >= PER_PATH * 2 + 40,
    `the peer must have seen every connection: opened ${liveOpened}`,
  );
  assert.equal(
    liveOpened - liveClosed,
    0,
    `every outbound socket must be closed while the node is still running: ` +
      `opened ${liveOpened}, closed ${liveClosed}`,
  );
}
