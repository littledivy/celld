// Owner routing: a live owner keeps its cells, and a lookup for a node
// that is not there is negatively cached. Extracted verbatim from
// runtime_modes.ts.
import assert from "node:assert/strict";
import {
  assertCrossNodeBroadcastSurvivesTraffic,
  assertCrossNodeWebSocketBroadcast,
  assertWebSocketEcho,
  availableLoopbackPort,
  binary,
  managedBucket,
  origin,
  PEER_PROTOCOL_VERSION,
  PEER_PROTOCOL_VERSION_TEXT,
  signedPeerHeaders,
  stop,
  waitForBody,
  waitForJson,
} from "./modes_shared.ts";

export async function liveOwnerRoutingDoesNotCauseTakeover(): Promise<void> {
  const objectBody = `routable-owner-${crypto.randomUUID()}`;
  const source = `
    export class TestObject {
      constructor(state) { this.state = state; }
      async fetch(request) {
        if (request.headers.get("Upgrade") === "websocket") {
          const pair = new WebSocketPair();
          this.state.acceptWebSocket(pair[0], ["routing-contract"]);
          return new Response(null, { status: 101, webSocket: pair[1] });
        }
        if (new URL(request.url).pathname === "/binary") {
          return new Response(request.body);
        }
        await this.state.storage.put("replicated", true);
        return new Response(${JSON.stringify(objectBody)});
      }
      webSocketMessage(socket, message) {
        for (const peer of this.state.getWebSockets()) {
          peer.send("echo:" + message);
        }
      }
      webSocketClose(socket, code, reason) {
        socket.close(code, reason);
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        const id = env.OBJECT.idFromName(
          url.searchParams.get("cell") ?? "routing-contract",
        );
        const scope = "TestObject:" + id.toString();
        if (url.pathname === "/scope") {
          return new Response(scope);
        }
        if (url.pathname === "/ws") {
          return env.OBJECT.get(id).fetch(request);
        }
        if (url.pathname === "/binary") {
          return env.OBJECT.get(id).fetch("http://object/binary", {
            method: "POST",
            body: await request.arrayBuffer(),
          });
        }
        try {
          const response = await env.OBJECT.get(id).fetch("http://object/");
          return new Response(JSON.stringify({
            ok: true,
            body: await response.text(),
          }), { headers: { "content-type": "application/json" } });
        } catch (error) {
          return new Response(JSON.stringify({
            ok: false,
            name: error?.name,
            code: error?.code,
            retryable: error?.retryable,
            message: error?.message,
          }), {
            status: 503,
            headers: { "content-type": "application/json" },
          });
        }
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  const runtimeA = await Deno.makeTempDir({ prefix: "cells-routing-owner-" });
  const runtimeB = await Deno.makeTempDir({ prefix: "cells-routing-peer-" });
  const portA = availableLoopbackPort();
  let portB = availableLoopbackPort();
  while (portB === portA) portB = availableLoopbackPort();
  let internalPortA = availableLoopbackPort();
  while (internalPortA === portA || internalPortA === portB) {
    internalPortA = availableLoopbackPort();
  }
  let internalPortB = availableLoopbackPort();
  while (
    internalPortB === portA ||
    internalPortB === portB ||
    internalPortB === internalPortA
  ) {
    internalPortB = availableLoopbackPort();
  }
  const children: Deno.ChildProcess[] = [];
  const childLogs: Promise<string>[] = [];
  const commonEnvironment = {
    CELLD_TTL_MS: "10000",
    // Bucket posture pinned: this suite asserts ack-time C1 reads,
    // which the fleet default (2026-08-14) legitimately skips.
    CELLD_DURABILITY: "bucket",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
    // This long routing matrix restarts the same logical owner to exercise
    // local epoch reuse. Paced fleet handoff has a focused process test.
    CELLD_PACED_HANDOFF: "off",
    AWS_ACCESS_KEY_ID: "standalone-access",
    AWS_SECRET_ACCESS_KEY: "standalone-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
    // The cold-activation assertion below reads `cell_route_timing` out of the
    // node's log. That event moved to the `timing` target at debug level when
    // per-request logging came off the hot path, so it has to be opted into
    // by target -- `celld=info` alone no longer matches it.
    RUST_LOG: "celld=info,timing=debug",
  };
  const startNode = (port: number, runtime: string) => {
    const child = new Deno.Command(binary, {
      args: [
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        `127.0.0.1:${port}`,
        "--internal-listen",
        `127.0.0.1:${port === portA ? internalPortA : internalPortB}`,
      ],
      env: {
        ...commonEnvironment,
        TMPDIR: runtime,
        CELLD_NODE: port === portA ? "routing-owner" : "routing-peer",
      },
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    childLogs.push(new Response(child.stdout).text());
    childLogs.push(new Response(child.stderr).text());
    return child;
  };

  try {
    let owner = startNode(portA, runtimeA);
    children.push(owner);
    const activated = await waitForJson(portA);
    const scope = await (await fetch(`http://127.0.0.1:${portA}/scope`)).text();
    assert.deepEqual(activated, { ok: true, body: objectBody });

    const freshName = "fresh-operation-budget";
    const freshScope = await (
      await fetch(`http://127.0.0.1:${portA}/scope?cell=${freshName}`)
    ).text();
    const freshStart = bucket.requests.length;
    assert.deepEqual(
      await waitForJson(portA, `/?cell=${freshName}`),
      { ok: true, body: objectBody },
    );
    const freshRequests = bucket.requests.slice(freshStart);
    const freshOwnershipPath = `/managed-test/cells/${freshScope}/own.json`;
    const freshNodeLease = JSON.parse(
      bucket.readText("nodes/routing-owner.json") ?? "null",
    ) as { ownership_index_generation?: string } | null;
    assert.match(
      freshNodeLease?.ownership_index_generation ?? "",
      /^[0-9a-f]{64}$/,
      "new node leases must advertise a per-process ownership-index generation",
    );
    // Arm-time wake entries retired the node-cells recovery index: a fresh
    // activation must not spend a Class A PUT on a marker no reader needs.
    const markerPut = freshRequests.findIndex((request) =>
      request.method === "PUT" &&
      decodeURIComponent(request.pathname).includes("/node-cells/")
    );
    const ownershipPut = freshRequests.findIndex((request) =>
      request.method === "PUT" &&
      decodeURIComponent(request.pathname) === freshOwnershipPath
    );
    assert.equal(
      markerPut,
      -1,
      "fresh activation must not publish a node-cell marker",
    );
    assert.ok(ownershipPut >= 0, "fresh activation must CAS its ownership");
    const ownershipReads = freshRequests
      .map((request, index) => ({ request, index }))
      .filter(({ request }) =>
        request.method === "GET" &&
        decodeURIComponent(request.pathname) === freshOwnershipPath
      );
    assert.equal(
      ownershipReads.filter(({ index }) => index < ownershipPut).length,
      1,
      "fresh activation must not reread a missing ownership record",
    );
    // After the CAS, exactly one more read: the write's durability proof
    // confirms the record still names this node before the response is
    // acknowledged, so a write proven durable into an orphaned epoch can
    // never be acked. One GET per gated proof is that check's whole budget.
    assert.equal(
      ownershipReads.filter(({ index }) => index > ownershipPut).length,
      1,
      "the durability proof confirms ownership exactly once before acking",
    );
    assert.equal(
      freshRequests.filter((request) =>
        request.method === "PUT" &&
        decodeURIComponent(request.pathname) === freshOwnershipPath
      ).length,
      1,
      "fresh activation must conditionally create ownership exactly once",
    );
    assert.equal(
      freshRequests.filter((request) =>
        request.method === "GET" &&
        (request.pathname === "/managed-test/" || request.pathname === "/managed-test") &&
        new URLSearchParams(request.search).get("prefix") ===
          `cells/${freshScope}/ltx/`
      ).length,
      0,
      "proven epoch-one activation must not scan for an impossible prior replica",
    );

    const ownershipKey = `cells/${scope}/own.json`;
    const ownershipBefore = bucket.readText(ownershipKey);
    assert.ok(ownershipBefore, "owner activation must publish cell ownership");
    const ownerNode = JSON.parse(ownershipBefore).node as string;
    const ownerLease = bucket.readText(`nodes/${ownerNode}.json`);
    assert.ok(
      ownerLease,
      "the owning node lease must remain authoritative",
    );
    assert.equal(
      JSON.parse(ownerLease).peer_protocol,
      PEER_PROTOCOL_VERSION,
      "node leases must advertise the authenticated peer protocol",
    );
    const storedPeerSecret = bucket.readText("fleet/peer-auth.json");
    assert.ok(storedPeerSecret, "the fleet must bootstrap one peer authentication secret");
    const peerSecret = JSON.parse(storedPeerSecret) as { version: number; key: string };
    assert.equal(peerSecret.version, 1);
    assert.match(peerSecret.key, /^[0-9a-f]{64}$/);

    const abortPath = `/__abort/${scope}/00000000000000000000000000000001`;
    const unsigned = await fetch(`http://127.0.0.1:${internalPortA}${abortPath}`, {
      method: "POST",
    });
    assert.equal(unsigned.status, 401);
    assert.equal(
      unsigned.headers.get("x-cells-peer-version"),
      PEER_PROTOCOL_VERSION_TEXT,
    );

    const replayHeaders = await signedPeerHeaders({
      key: peerSecret.key,
      source: "black-box-test",
      target: ownerNode,
      method: "POST",
      path: abortPath,
      nonce: "01".repeat(16),
    });
    const accepted = await fetch(`http://127.0.0.1:${internalPortA}${abortPath}`, {
      method: "POST",
      headers: replayHeaders,
    });
    assert.equal(accepted.status, 204);
    assert.equal(
      accepted.headers.get("x-cells-peer-version"),
      PEER_PROTOCOL_VERSION_TEXT,
    );

    const malformedAbortPath = `/__abort/Counter:..%2F..%2Fpwn/00000000000000000000000000000002`;
    const malformedAbortHeaders = await signedPeerHeaders({
      key: peerSecret.key,
      source: "black-box-test",
      target: ownerNode,
      method: "POST",
      path: malformedAbortPath,
    });
    assert.equal(
      (await fetch(`http://127.0.0.1:${internalPortA}${malformedAbortPath}`, {
        method: "POST",
        headers: malformedAbortHeaders,
      })).status,
      400,
      "an authenticated abort cannot carry a storage path in its scope",
    );

    const replayed = await fetch(`http://127.0.0.1:${internalPortA}${abortPath}`, {
      method: "POST",
      headers: replayHeaders,
    });
    assert.equal(replayed.status, 409);

    const wrongTarget = await signedPeerHeaders({
      key: peerSecret.key,
      source: "black-box-test",
      target: "different-node",
      method: "POST",
      path: abortPath,
    });
    const wrongTargetResponse = await fetch(
      `http://127.0.0.1:${internalPortA}${abortPath}`,
      {
        method: "POST",
        headers: wrongTarget,
      },
    );
    assert.equal(wrongTargetResponse.status, 409);
    assert.equal(
      wrongTargetResponse.headers.get("x-cells-route-error"),
      "stale-owner",
      "an authenticated request for the prior node session must refresh routing",
    );
    const forgedWrongTarget = new Headers(wrongTarget);
    forgedWrongTarget.set("x-cells-peer-signature", "00".repeat(32));
    const forgedWrongTargetResponse = await fetch(
      `http://127.0.0.1:${internalPortA}${abortPath}`,
      {
        method: "POST",
        headers: forgedWrongTarget,
      },
    );
    assert.equal(forgedWrongTargetResponse.status, 401);
    assert.equal(
      forgedWrongTargetResponse.headers.get("x-cells-route-error"),
      null,
      "an unauthenticated target mismatch must not become a routing hint",
    );

    const expired = await signedPeerHeaders({
      key: peerSecret.key,
      source: "black-box-test",
      target: ownerNode,
      method: "POST",
      path: abortPath,
      timestamp: Date.now() - 30_001,
    });
    assert.equal(
      (await fetch(`http://127.0.0.1:${internalPortA}${abortPath}`, {
        method: "POST",
        headers: expired,
      })).status,
      401,
    );

    const rpcPath = `/__rpc/${scope}`;
    const bodyTamper = await signedPeerHeaders({
      key: peerSecret.key,
      source: "black-box-test",
      target: ownerNode,
      method: "POST",
      path: rpcPath,
      body: "",
    });
    assert.equal(
      (await fetch(`http://127.0.0.1:${internalPortA}${rpcPath}`, {
        method: "POST",
        headers: bodyTamper,
        body: "{}",
      })).status,
      401,
    );

    const incompatible = await fetch(`http://127.0.0.1:${internalPortA}${abortPath}`, {
      method: "POST",
      headers: { "x-cells-peer-version": "1" },
    });
    assert.equal(incompatible.status, 426);
    assert.equal(
      incompatible.headers.get("x-cells-peer-version"),
      PEER_PROTOCOL_VERSION_TEXT,
    );

    const peer = startNode(portB, runtimeB);
    children.push(peer);
    const routable = await waitForJson(portB);
    assert.deepEqual(
      routable,
      { ok: true, body: objectBody },
      "a routable peer must proxy to the live owner",
    );

    const cachedNames = ["route-cache-a", "route-cache-b"];
    const cachedScopes: string[] = [];
    for (const name of cachedNames) {
      assert.deepEqual(
        await waitForJson(portA, `/?cell=${name}`),
        { ok: true, body: objectBody },
      );
      cachedScopes.push(
        await (await fetch(`http://127.0.0.1:${portA}/scope?cell=${name}`)).text(),
      );
    }
    const cachedOwnerLease = JSON.parse(
      bucket.readText(`nodes/${ownerNode}.json`) ?? "{}",
    ) as { expires_ms?: number };
    assert.ok(cachedOwnerLease.expires_ms);
    await new Promise((resolve) =>
      setTimeout(
        resolve,
        Math.max(0, cachedOwnerLease.expires_ms! - Date.now() + 100),
      )
    );
    const routeRefreshStart = bucket.requests.length;
    for (const name of cachedNames) {
      assert.deepEqual(
        await waitForJson(portB, `/?cell=${name}`),
        { ok: true, body: objectBody },
      );
    }
    const routeRefreshes = bucket.requests.slice(routeRefreshStart);
    const ownerLeasePath = `/managed-test/nodes/${ownerNode}.json`;
    assert.equal(
      routeRefreshes.filter((request) =>
        request.method === "GET" && request.pathname === ownerLeasePath
      ).length,
      1,
      "an expired route must refresh the shared owner lease once for all cells",
    );
    for (const cachedScope of cachedScopes) {
      // Two reads, each with one owner: the ingress peer reads the stable
      // ownership mapping once to route, and the owner's durability proof
      // confirms the record once before acknowledging the forwarded write
      // (a write proven durable into an orphaned epoch must not be acked).
      assert.equal(
        routeRefreshes.filter((request) =>
          request.method === "GET" &&
          decodeURIComponent(request.pathname) ===
            `/managed-test/cells/${cachedScope}/own.json`
        ).length,
        2,
        "route read plus ack-time ownership confirmation, nothing more",
      );
    }

    const peerNodeKey = bucket.keys().find((key) =>
      key.startsWith("nodes/") && key !== `nodes/${ownerNode}.json`
    );
    assert.ok(peerNodeKey, "the ingress peer must publish its own node lease");
    const peerNode = peerNodeKey.slice("nodes/".length, -".json".length);
    const stalePath = `/__do/${scope}`;
    const staleBody = JSON.stringify({
      name: null,
      url: "http://object/",
      method: "GET",
      bodyBase64: "",
      headers: [],
      requestId: null,
    });
    const staleHeaders = await signedPeerHeaders({
      key: peerSecret.key,
      source: "black-box-test",
      target: peerNode,
      method: "POST",
      path: stalePath,
      body: staleBody,
    });
    const stale = await fetch(`http://127.0.0.1:${internalPortB}${stalePath}`, {
      method: "POST",
      headers: staleHeaders,
      body: staleBody,
    });
    assert.equal(stale.status, 409);
    assert.equal(stale.headers.get("x-cells-route-error"), "stale-owner");
    const binaryBody = Uint8Array.from([
      0,
      255,
      128,
      1,
      2,
      3,
      13,
      10,
      240,
      159,
      146,
      169,
    ]);
    const binaryResponse = await fetch(`http://127.0.0.1:${portB}/binary`, {
      method: "POST",
      body: binaryBody,
    });
    assert.equal(binaryResponse.status, 200);
    assert.deepEqual(
      new Uint8Array(await binaryResponse.arrayBuffer()),
      binaryBody,
      "cross-node requests must preserve arbitrary body bytes",
    );
    await assertWebSocketEcho(portB, "cross-node-routing", true);
    await assertCrossNodeWebSocketBroadcast(portA, portB);
    await assertCrossNodeBroadcastSurvivesTraffic(portA, portB);

    // A remote route can outlive the owner's resident isolate. Restarting the
    // same node session preserves its advertised address and local state but
    // correctly advances the cell's fencing epoch on activation. The first
    // accepted WebSocket must tunnel with that new epoch, not the ingress's
    // cached pre-restart epoch. This is the same transition as idle
    // hibernation against the in-memory S3 fixture.
    const coldName = "cross-node-websocket-after-owner-restart";
    const coldScope = await (
      await fetch(
        `http://127.0.0.1:${portA}/scope?cell=${encodeURIComponent(coldName)}`,
      )
    ).text();
    assert.deepEqual(
      await waitForJson(portA, `/?cell=${encodeURIComponent(coldName)}`),
      { ok: true, body: objectBody },
    );
    assert.deepEqual(
      await waitForJson(portB, `/?cell=${encodeURIComponent(coldName)}`),
      { ok: true, body: objectBody },
      "the ingress must cache the live owner's pre-restart route",
    );
    const coldOwnershipKey = `cells/${coldScope}/own.json`;
    const coldOwnershipBefore = JSON.parse(
      bucket.readText(coldOwnershipKey) ?? "null",
    ) as { epoch: number } | null;
    assert.ok(coldOwnershipBefore);
    owner.kill("SIGTERM");
    await owner.status;
    owner = startNode(portA, runtimeA);
    children.push(owner);
    assert.deepEqual(await waitForJson(portA), { ok: true, body: objectBody });
    await assertWebSocketEcho(portB, coldName, true, "cell");
    const coldOwnershipAfter = JSON.parse(
      bucket.readText(coldOwnershipKey) ?? "null",
    ) as { epoch: number } | null;
    assert.ok(coldOwnershipAfter);
    assert.equal(
      coldOwnershipAfter.epoch,
      coldOwnershipBefore.epoch + 1,
      "the first post-restart WebSocket must activate a fresh epoch",
    );
    const ownershipAfterRestart = bucket.readText(ownershipKey);
    assert.ok(ownershipAfterRestart);

    const diagnosed = await new Deno.Command(binary, {
      args: [
        "diagnose",
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        "127.0.0.1:0",
        "--peer",
        ownerNode,
      ],
      env: commonEnvironment,
      stdout: "piped",
      stderr: "piped",
    }).output();
    const diagnosticOutput = [
      new TextDecoder().decode(diagnosed.stdout),
      new TextDecoder().decode(diagnosed.stderr),
    ].join("\n");
    assert.equal(diagnosed.success, true, diagnosticOutput);
    assert.match(diagnosticOutput, /ok bucket s3:\/\/managed-test/);
    assert.match(
      diagnosticOutput,
      new RegExp(
        `ok peer ${ownerNode} at 127\\.0\\.0\\.1:${internalPortA} \\(signed direct probe\\)`,
      ),
    );
    assert.equal(
      bucket.readText(ownershipKey),
      ownershipAfterRestart,
      "connectivity diagnostics must not change cell ownership",
    );

    const interruptedSocket = new WebSocket(
      `ws://127.0.0.1:${portB}/ws?name=owner-loss`,
    );
    await new Promise<void>((resolve, reject) => {
      const timeout = setTimeout(
        () => reject(new Error("owner-loss WebSocket did not open")),
        5_000,
      );
      interruptedSocket.addEventListener("open", () => {
        clearTimeout(timeout);
        resolve();
      }, { once: true });
      interruptedSocket.addEventListener("error", () => {
        clearTimeout(timeout);
        reject(new Error("owner-loss WebSocket failed to open"));
      }, { once: true });
    });
    const preFailureEcho = new Promise<string>((resolve, reject) => {
      const timeout = setTimeout(
        () => reject(new Error("owner-loss WebSocket did not echo before failure")),
        5_000,
      );
      interruptedSocket.addEventListener("message", (event) => {
        clearTimeout(timeout);
        resolve(String(event.data));
      }, { once: true });
    });
    interruptedSocket.send("before-owner-loss");
    assert.equal(await preFailureEcho, "echo:before-owner-loss");
    const interruptedClose = new Promise<CloseEvent>((resolve, reject) => {
      const timeout = setTimeout(
        () => reject(new Error("owner-loss WebSocket did not close")),
        5_000,
      );
      interruptedSocket.addEventListener("close", (event) => {
        clearTimeout(timeout);
        resolve(event);
      }, { once: true });
    });
    owner.kill("SIGKILL");
    await owner.status;
    const ownerLossClose = await interruptedClose;
    assert.equal(ownerLossClose.code, 1012);
    assert.equal(ownerLossClose.reason, "owner unavailable");

    for (let attempt = 0; attempt < 2; attempt++) {
      const response = await fetch(`http://127.0.0.1:${portB}/`, {
        signal: AbortSignal.timeout(5_000),
      });
      assert.equal(response.status, 503);
      assert.deepEqual(await response.json(), {
        ok: false,
        name: "DurableObjectRoutingError",
        code: "owner_unreachable",
        retryable: true,
        message: "The Durable Object owner is currently unreachable",
      });
      assert.equal(
        bucket.readText(ownershipKey),
        ownershipAfterRestart,
        "an unreachable but live owner must never trigger acquisition or takeover",
      );
    }
    peer.kill("SIGTERM");
    await peer.status;
    const logs = (await Promise.all(childLogs)).join("\n");
    const routeTiming = logs.split("\n").find((line) =>
      line.includes('event="cell_route_timing"') &&
      line.includes('outcome="activated"')
    );
    assert.ok(
      routeTiming,
      `cold activation must emit its canonical timing event:\n${logs}`,
    );
    for (
      const field of [
        "scope",
        "node",
        "region",
        "runtime_version",
        "total_us",
        "latch_wait_us",
        "ownership_read_us",
        "node_lease_lookup_us",
        "capacity_lookup_us",
        "capacity_wait_us",
        "activation_slot_wait_us",
        "lease_permit_us",
        "ownership_acquire_us",
        "replica_discovery_us",
        "restore_us",
        "registry_insert_us",
      ]
    ) {
      assert.match(routeTiming, new RegExp(`\\b${field}=`));
    }
    const isolateStartupTiming = logs.split("\n").find((line) =>
      line.includes('event="cell_isolate_startup_timing"') &&
      line.includes('outcome="ready"')
    );
    assert.ok(
      isolateStartupTiming,
      "cold activation must emit its asynchronous isolate startup timing event",
    );
    for (
      const field of [
        "scope",
        "node",
        "region",
        "runtime_version",
        "epoch",
        "fresh",
        "total_us",
      ]
    ) {
      assert.match(isolateStartupTiming, new RegExp(`\\b${field}=`));
    }
    const workerFetchTiming = logs.split("\n").find((line) =>
      line.includes('event="worker_fetch_timing"') &&
      line.includes('outcome="completed"')
    );
    assert.ok(
      workerFetchTiming,
      "a stateless Worker fetch must emit queue and execution phases",
    );
    for (
      const field of [
        "request_id",
        "node",
        "region",
        "runtime_version",
        "total_us",
        "queue_wait_us",
        "execution_us",
      ]
    ) {
      assert.match(workerFetchTiming, new RegExp(`\\b${field}=`));
    }
    const websocketTiming = logs.split("\n").find((line) =>
      line.includes('event="websocket_connection_timing"') &&
      line.includes('outcome="accepted"')
    );
    assert.ok(websocketTiming, "WebSocket ingress must emit its canonical timing event");
    for (
      const field of [
        "route",
        "scope",
        "request_id",
        "node",
        "region",
        "runtime_version",
        "status",
        "total_us",
        "body_read_us",
        "worker_dispatch_us",
      ]
    ) {
      assert.match(websocketTiming, new RegExp(`\\b${field}=`));
    }
    const websocketRouteTiming = logs.split("\n").find((line) =>
      line.includes('event="websocket_route_timing"') &&
      line.includes('outcome="ok"')
    );
    assert.ok(
      websocketRouteTiming,
      "a WebSocket DO call must emit its route and dispatch phases",
    );
    for (
      const field of [
        "route",
        "peer_node",
        "scope",
        "request_id",
        "attempts",
        "total_us",
        "route_resolution_us",
        "dispatch_us",
      ]
    ) {
      assert.match(websocketRouteTiming, new RegExp(`\\b${field}=`));
    }
  } catch (error) {
    await stop(children, [], []);
    const logs = (await Promise.all(childLogs))
      .map((log) => log.slice(-16_384))
      .join("\n");
    console.error(`routing child logs (tail):\n${logs}`);
    throw error;
  } finally {
    await stop(children, [bucket.server], [runtimeA, runtimeB]);
  }
}

export async function unavailableNodeLookupIsNegativeCached(): Promise<void> {
  const source = `
    export class TestObject {
      fetch() { return new Response("served"); }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/") return new Response("ready");
        const id = env.OBJECT.idFromName(url.searchParams.get("name"));
        if (url.pathname === "/scope") {
          return new Response("TestObject:" + id.toString());
        }
        try {
          return await env.OBJECT.get(id).fetch("http://object/");
        } catch (error) {
          return new Response(String(error), { status: 503 });
        }
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  // Keep the routing read budget independent from the concurrently scheduled
  // dead-node reconciliation path, which legitimately re-reads an expired lease
  // before conditional retirement.
  bucket.writeText(
    "wake/waker.json",
    JSON.stringify({ node: "routing-budget-holder", expires_ms: Date.now() + 60_000 }),
  );
  const runtime = await Deno.makeTempDir({ prefix: "cells-negative-node-cache-" });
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
      TMPDIR: runtime,
      CELLD_TTL_MS: "10000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();

  const staleNode = "expired-shared-owner";
  const staleLeasePath = `/managed-test/nodes/${staleNode}.json`;
  try {
    await waitForBody(port, "ready");
    const names = Array.from({ length: 32 }, (_, index) => `negative-cache-${index}`);
    const scopes = await Promise.all(names.map(async (name) =>
      await (await fetch(
        `http://127.0.0.1:${port}/scope?name=${encodeURIComponent(name)}`,
      )).text()
    ));
    bucket.writeText(
      `nodes/${staleNode}.json`,
      JSON.stringify({
        node: staleNode,
        expires_ms: Date.now() - 1_000,
        addr: "127.0.0.1:1",
        peer_protocol: PEER_PROTOCOL_VERSION,
      }),
    );
    for (const scope of scopes) {
      bucket.writeText(
        `cells/${scope}/own.json`,
        JSON.stringify({
          node: staleNode,
          epoch: 1,
        }),
      );
    }

    const requestStart = bucket.requests.length;
    const responses = await Promise.all(
      names.map((name) =>
        fetch(`http://127.0.0.1:${port}/cell?name=${encodeURIComponent(name)}`, {
          signal: AbortSignal.timeout(10_000),
        })
      ),
    );
    assert.equal(responses.length, names.length);
    const staleLeaseReads = bucket.requests.slice(requestStart).filter((request) =>
      request.method === "GET" && request.pathname === staleLeasePath
    ).length;
    assert.ok(
      staleLeaseReads <= names.length + 2,
      `an unavailable shared node must be read once for routing plus once per authoritative ` +
        `takeover, not once per serialized routing waiter: ${staleLeaseReads} reads`,
    );
  } finally {
    await stop([child], [bucket.server], [runtime]);
  }
}
