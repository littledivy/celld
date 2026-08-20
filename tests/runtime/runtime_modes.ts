import assert from "node:assert/strict";
import {
  availableLoopbackPort,
  binary,
  managedBucket,
  origin,
  PEER_PROTOCOL_VERSION,
  PEER_PROTOCOL_VERSION_TEXT,
  requiresDebugBuild,
  skipFlakyUnderLoad,
  stop,
  UNROUTABLE_ADDR,
  waitForBody,
  waitForExit,
  waitForJson,
} from "./modes_shared.ts";
import {
  byoEnrollmentColdStartsWithoutControlPlane,
  credentialLifecycleCommands,
  freshEnrollmentAndExpiredClaims,
  secondMachineEnrollment,
  simultaneousFirstEnrollment,
  standaloneNeverContactsControlPlane,
} from "./modes_enrollment.ts";
import {
  outboundWebSocketClients,
  outboundWebSocketsSurviveConcurrentLoad,
} from "./modes_outbound_ws.ts";
import { sqliteExplorerReadsHibernatedReplica } from "./modes_explorer.ts";
import {
  alarmOnlyWritesAreDurablyReplicated,
  managedStartupFailureStatesAreSpecific,
  revokedControlCredentialDoesNotStopServing,
  twoBareManagedNodesProxyAndFailOver,
  twoCachedManagedNodesStartWhileControlIsUnavailable,
  warmManagedRestartUsesSavedEnrollment,
} from "./modes_managed.ts";
import { bucketPostureTakeoverRecoversFleetTail } from "./modes_fleet.ts";
import { sameWorkerServesAcrossRuntimeModes } from "./modes_origins.ts";
import {
  liveOwnerRoutingDoesNotCauseTakeover,
  unavailableNodeLookupIsNegativeCached,
} from "./modes_routing.ts";
import {
  demandDrivenShutdownDefersSuccessorRestore,
  firstReadinessWaitsForASettledFleet,
  simultaneousDonorsSerializeTheirDrains,
} from "./modes_handoff.ts";
import {
  completedDeathSweepRetiresOnlyExpiredNodeLeases,
  incompleteDeadNodeReconciliationBacksOffWithoutLosingSignals,
  markerGcRetiresOverlappingGenerationsWithoutOwnershipReads,
  wakeEntriesMirrorCommittedAlarms,
} from "./modes_waker_gc.ts";
import { workerdCompatibilityRunsAcrossRuntimeModes } from "./modes_workerd.ts";
import {
  abandonedCapacityWaitIsCancelledNotRetained,
  capacitySamplingOutrunsSlowMaintenanceSweep,
  concurrentCapacityHandoffsReserveBeforeActivation,
  fullNodeDeclinesPlacementsToSpare,
  idleEvictionRechecksAfterSlowReplicaVerification,
  pressureSheddingCanRemainOwnerSticky,
  rssLatchedNodeRefusesAdmissionToSpare,
  transientCapacityWaitsForPressureShedding,
} from "./modes_capacity.ts";

Deno.env.set("NO_COLOR", "1");

const selectedSuite = Deno.args[1] ?? "all";
if (
  !binary ||
  ![
    "all",
    "workerd",
    "byo",
    "credentials",
    "managed-startup",
    "managed-failover",
    "alarm-durability",
    "origins",
    "explorer",
    "activation-cancel",
    "activation-startup",
    "lease-authority",
    "owner-routing",
    "handoff",
    "routing",
    "reentrant",
    "sampling",
    "capacity",
    "capacity-admission",
    "pressure-floor",
    "pressure-sticky",
    "replication",
    "waker-gc",
    "wake-entries",
    "stall-fence",
    "restore-lifetime",
    "local-reuse",
    "fleet",
    "dispatch",
    "peer-retry",
    "replication-gate",
    "truncated-body",
    "outbound-ws",
    "ws-stress",
  ].includes(
    selectedSuite,
  )
) {
  throw new Error(
    "usage: runtime_modes.ts /path/to/celld [all|workerd|byo|credentials|managed-startup|managed-failover|alarm-durability|origins|explorer|activation-cancel|activation-startup|lease-authority|owner-routing|handoff|routing|reentrant|sampling|capacity|capacity-admission|pressure-floor|pressure-sticky|replication|waker-gc|wake-entries|stall-fence|restore-lifetime|local-reuse|fleet|dispatch|peer-retry|replication-gate|truncated-body|outbound-ws|ws-stress]",
  );
}
async function publicHelpListsConfigurationSurface(): Promise<void> {
  const output = await new Deno.Command(binary, {
    args: ["-h"],
    env: { RUST_LOG: "error" },
    stdout: "piped",
    stderr: "piped",
  }).output();
  const help = new TextDecoder().decode(output.stdout);
  assert.equal(output.success, true, new TextDecoder().decode(output.stderr));
  assert.match(help, /Documentation: https:\/\/celld\.dev\/docs/);
  assert.match(help, /^ENVIRONMENT:$/m);
  for (
    const name of [
      "CELLD_BUCKET",
      "S3_ENDPOINT",
      "AWS_ACCESS_KEY_ID",
      "CELLD_ADDR",
      "CELLD_ADVERTISE",
      "CELLD_ESBUILD",
      "CELLD_INTERNAL_ADDR",
      "CELLD_MAX_RESIDENT_CELLS",
      "CELLD_PRESSURE_OWNERSHIP",
      "CELLD_VARS_FILE",
      "RUST_LOG",
    ]
  ) {
    assert.match(help, new RegExp(`\\b${name}\\b`));
  }
  assert.doesNotMatch(help, /managed control plane|CMCP/i);
}

async function transientlyUnreachableOwnerIsRedispatched(): Promise<void> {
  const objectBody = "peer-retry-body";
  const source = `
    export class TestObject {
      async fetch() {
        return new Response(${JSON.stringify(objectBody)});
      }
    }
    export default {
      async fetch(request, env) {
        const id = env.OBJECT.idFromName("peer-retry");
        if (new URL(request.url).pathname === "/scope") {
          return new Response("TestObject:" + id.toString());
        }
        const response = await env.OBJECT.get(id).fetch("http://object/");
        return new Response(await response.text());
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
  const ownerNode = "peer-retry-owner";
  const peerNode = "peer-retry-peer";
  const peerAccessKey = "peer-retry-access";
  const runtimeOwner = await Deno.makeTempDir({ prefix: "cells-peer-retry-o-" });
  const runtimePeer = await Deno.makeTempDir({ prefix: "cells-peer-retry-p-" });
  const portOwner = availableLoopbackPort();
  let portPeer = availableLoopbackPort();
  while (portPeer === portOwner) portPeer = availableLoopbackPort();
  const children: Deno.ChildProcess[] = [];
  const logs: Promise<string>[] = [];
  const startNode = (
    port: number,
    runtime: string,
    node: string,
    accessKey: string,
  ) => {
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
        CELLD_TTL_MS: "10000",
        // Bucket posture pinned: this suite asserts ack-time C1 reads,
        // which the fleet default (2026-08-14) legitimately skips.
        CELLD_DURABILITY: "bucket",
        CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
        AWS_ACCESS_KEY_ID: accessKey,
        AWS_SECRET_ACCESS_KEY: "standalone-secret",
        AWS_REGION: "auto",
        AWS_EC2_METADATA_DISABLED: "true",
        RUST_LOG: "celld=info",
        TMPDIR: runtime,
        CELLD_NODE: node,
      },
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    // celld's tracing subscriber writes to stdout, not stderr.
    logs.push(new Response(child.stdout).text());
    logs.push(new Response(child.stderr).text());
    return child;
  };

  let logText = "";
  try {
    children.push(
      startNode(portOwner, runtimeOwner, ownerNode, "owner-retry-access"),
    );
    // Activate the cell on the owner so the peer has someone to forward to.
    await waitForBody(portOwner, objectBody);
    const scope = await (
      await fetch(`http://127.0.0.1:${portOwner}/scope`)
    ).text();
    children.push(startNode(portPeer, runtimePeer, peerNode, peerAccessKey));
    // Ready the peer on a path that does not route to the cell: resolving the
    // owner here would cache its address and the fault below would never fire.
    await waitForBody(portPeer, scope, "/scope");

    // Arm the fault only against the peer's credentials: the owner reads its
    // own record on the lease path, and must not consume the one-shot.
    bucket.setUnroutableNode(ownerNode, peerAccessKey, 1);
    const response = await fetch(`http://127.0.0.1:${portPeer}/`, {
      signal: AbortSignal.timeout(30_000),
    });
    const body = await response.text();
    bucket.setUnroutableNode(null, null, 0);

    assert.equal(
      body,
      objectBody,
      "a peer must recover from an unroutable owner by re-resolving and re-sending",
    );
    assert.equal(response.status, 200);
  } finally {
    for (const child of children) {
      try {
        child.kill("SIGKILL");
      } catch {
        // Already exited.
      }
      await child.status;
    }
    await bucket.server.shutdown();
    logText = (await Promise.all(logs)).join("\n");
    await Deno.remove(runtimeOwner, { recursive: true });
    await Deno.remove(runtimePeer, { recursive: true });
  }
  // The fault must actually have fired: without this the test would pass just
  // as well against a peer that never attempted the bad address. Asserted
  // after cleanup so it cannot mask a failure raised inside the body.
  assert.ok(
    /peer owner unreachable[^\n]*connect=true/.test(logText),
    "the peer must have recorded a connect-phase failure against the owner",
  );
  assert.ok(
    logText.includes(UNROUTABLE_ADDR),
    `the peer must have attempted ${UNROUTABLE_ADDR}`,
  );
}

/// A peer response whose body fails mid-read is a TRUNCATED response, not an
/// empty one. celld defaulted that case to an empty body, so the caller got a
/// 200 with no content and no way to distinguish it from a cell that
/// legitimately returned nothing — silent corruption on the ordinary
/// (non-streamed) proxy path.
///
/// The fake owner here declares more body than it sends and then closes, which
/// is exactly what a peer dying mid-response looks like on the wire.
async function truncatedPeerBodyIsNotReportedAsSuccess(
  mode: "unmarked" | "streamed" | "streamed-complete" = "unmarked",
): Promise<void> {
  const source = `
    export class TestObject {
      fetch() { return new Response("real-body"); }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        const id = env.OBJECT.idFromName("truncated");
        if (url.pathname === "/scope") {
          return new Response("TestObject:" + id.toString());
        }
        try {
          const response = await env.OBJECT.get(id).fetch("http://object/");
          return new Response(JSON.stringify({
            ok: true,
            body: await response.text(),
          }), { headers: { "content-type": "application/json" } });
        } catch (error) {
          return new Response(JSON.stringify({ ok: false, message: String(error) }), {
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

  // A peer that answers the celld protocol, promises 4096 bytes, sends a few,
  // and hangs up.
  let truncatedRequests = 0;
  const ownerListener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const ownerPort = (ownerListener.addr as Deno.NetAddr).port;
  const ownerLoop = (async () => {
    for await (const connection of ownerListener) {
      truncatedRequests++;
      (async () => {
        try {
          const buffer = new Uint8Array(65536);
          await connection.read(buffer);
          // "streamed-complete" is the positive control: the same streamed
          // path, but the body is delivered in full. Without it, the
          // truncated cases could pass for reasons unrelated to truncation.
          const complete = mode === "streamed-complete";
          const payload = complete ? "streamed-body-ok" : '{"status":200,"body';
          await connection.write(
            new TextEncoder().encode(
              "HTTP/1.1 200 OK\r\n" +
                `x-cells-peer-version: ${PEER_PROTOCOL_VERSION_TEXT}\r\n` +
                (mode === "unmarked" ? "" : "x-celld-body-stream: 1\r\n") +
                "content-type: text/plain\r\n" +
                `content-length: ${complete ? payload.length : 4096}\r\n\r\n` +
                payload,
            ),
          );
        } catch {
          // The peer closing first is the point of the fixture.
        }
        try {
          connection.close();
        } catch {
          // Already closed.
        }
      })();
    }
  })();

  const runtimeDirectory = await Deno.makeTempDir({
    prefix: `celld-truncated-${mode}-`,
  });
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
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_NODE: `truncated-proxy-${mode}`,
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "celld=warn",
    },
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  const logs = [
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
  ];

  let logText = "";
  let payload: Record<string, unknown> = {};
  try {
    const scope = await (async () => {
      const deadline = Date.now() + 20_000;
      while (Date.now() < deadline) {
        try {
          const response = await fetch(`http://127.0.0.1:${port}/scope`, {
            signal: AbortSignal.timeout(500),
          });
          const text = await response.text();
          if (text.startsWith("TestObject:")) return text;
        } catch {
          // Not serving yet.
        }
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
      throw new Error("runtime never served /scope");
    })();

    // Point the cell at the fake owner, with a live lease so the route is used.
    const ownerNode = "truncating-owner";
    bucket.writeText(
      `nodes/${ownerNode}.json`,
      JSON.stringify({
        node: ownerNode,
        expires_ms: Date.now() + 300_000,
        addr: `127.0.0.1:${ownerPort}`,
        peer_protocol: PEER_PROTOCOL_VERSION,
      }),
    );
    bucket.writeText(
      `cells/${scope}/own.json`,
      JSON.stringify({ node: ownerNode, epoch: 1 }),
    );

    const response = await fetch(`http://127.0.0.1:${port}/`, {
      signal: AbortSignal.timeout(30_000),
    });
    payload = await response.json();
  } finally {
    try {
      child.kill("SIGKILL");
    } catch {
      // Already exited.
    }
    await child.status;
    try {
      ownerListener.close();
    } catch {
      // Already closed.
    }
    await ownerLoop.catch(() => {});
    await bucket.server.shutdown();
    logText = (await Promise.all(logs)).join("\n");
    await Deno.remove(runtimeDirectory, { recursive: true });
  }

  assert.ok(
    truncatedRequests > 0,
    "the proxy must have reached the truncating owner",
  );
  if (mode === "streamed-complete") {
    assert.equal(
      payload.ok,
      true,
      `the streamed path must deliver a complete body (got ${JSON.stringify(payload)})`,
    );
    assert.equal(payload.body, "streamed-body-ok");
  } else {
    assert.equal(
      payload.ok,
      false,
      `a truncated peer body must not be reported as success (got ${JSON.stringify(payload)})`,
    );
  }
  // The owner ran the request, so a truncated body must never be re-sent:
  // a redispatch could double-apply. Streaming makes this structural -- the
  // head has gone out before the failure is known -- and the connection
  // count proves it: exactly one request reached the owner.
  assert.equal(
    truncatedRequests,
    1,
    `a truncated peer body must never be redispatched (${logText.slice(-400)})`,
  );
}

/// Outbound WebSocket clients from a Durable Object: `new WebSocket(url)`.
///
/// The socket lives in the host, decoupled from the isolate, and is NOT
/// hibernatable — it pins its cell resident for the life of the connection.
/// That makes two host-side bounds part of the contract rather than polish: a
/// handshake that never completes must not hold the originating event open
/// forever, and one cell must not be able to consume a node's residency budget
/// by opening sockets in a loop.
async function nodeLeaseUsesDedicatedStorageTransport(): Promise<void> {
  const source = `
    export class TestObject {
      fetch() { return new Response("ok"); }
    }
    export default {
      fetch(request, env) {
        const name = new URL(request.url).searchParams.get("name") ?? "one";
        return env.OBJECT.getByName(name).fetch(request);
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
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "celld-lease-transport-",
  });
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
      CELLD_NODE: "dedicated-lease-transport",
      CELLD_TTL_MS: "1000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "60",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  try {
    await Promise.all(
      Array.from(
        { length: 32 },
        (_, index) => waitForBody(port, "ok", `/?name=cell-${index}`),
      ),
    );
    const renewDeadline = Date.now() + 4_000;
    while (
      bucket.requests.filter((request) =>
          request.method === "PUT" && request.pathname.includes("/nodes/")
        ).length < 2 && Date.now() < renewDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    const authorityWrites = bucket.requests.filter((request) =>
      request.method === "PUT" &&
      request.pathname.includes("/nodes/dedicated-lease-transport.json")
    );
    const cellRequests = bucket.requests.filter((request) => request.pathname.includes("/cells/"));
    assert.ok(authorityWrites.length >= 2, "the node lease must acquire and renew");
    assert.ok(
      authorityWrites.every((request) => request.leaseLane),
      "every node-lease authority write must use the isolated storage lane",
    );
    const authorityRecord = JSON.parse(
      bucket.readText("nodes/dedicated-lease-transport.json") ?? "null",
    ) as { ownership_index_generation?: string } | null;
    assert.match(
      authorityRecord?.ownership_index_generation ?? "",
      /^[0-9a-f]{64}$/,
      "the authority lease must identify this exact process generation",
    );
    assert.ok(
      cellRequests.length > 0,
      "ordinary cell storage must be exercised",
    );
    assert.ok(
      cellRequests.every((request) => !request.leaseLane),
      "the isolated lease lane must not leak into bulk cell traffic",
    );
  } finally {
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

/// Concurrent `blockConcurrencyWhile` on one cell.
///
/// The check the input gate exists for, and the one no unit test can make:
/// the gate's own suite passed while this deadlocked. Every request does a
/// read-modify-write across a real await inside a block, so a cell that
/// delivers a second event mid-block loses increments, and a cell that lets
/// a started event wait for the gate stops answering at all.
///
/// Two assertions, and both matter. Every request must answer 200 — before
/// the gate all but one returned 500 and the cell stayed dead. And the
/// counter must equal the request count exactly: a gate that merely made
/// them not crash, while still interleaving, would drop writes here.
///
/// `/plain` is the control. It awaits just as long and holds nothing, so it
/// must NOT serialise — a gate that shut on everything would pass the two
/// assertions above and destroy the concurrency the cell contract promises.
/// Cells of one class share module scope, because Durable Objects do.
///
/// Cloudflare states it and gives this exact example
/// (durable-objects/reference/in-memory-state/): "A given instance of a
/// Durable Object may share global memory with other instances defined in
/// the same Worker code... Two different instances of Counter will each have
/// their own separate memory for this.value, but might share memory for the
/// global variable value." Confirmed against workerd through wrangler: three
/// distinct object ids reported one module instantiation and one counter.
///
/// The reason it is `may` in the docs and asserted here: Cloudflare is
/// describing what it does not guarantee, and celld is deciding what it
/// does. A runtime that isolates where Cloudflare shares lets code pass
/// locally and fail in production, which is the wrong direction for a
/// compatibility target — the surprise belongs on the developer's machine.
///
/// Under one cell per isolate this cannot hold, so it pins the property that
/// makes cells share isolates at all. `this` state must stay separate; that
/// half is what makes the shared half safe to have.
async function cellsOfOneClassShareModuleScope(): Promise<void> {
  const source = `
    let shared = 0;
    const moduleId = Math.random().toString(36).slice(2, 10);
    export class TestObject {
      constructor(state) { this.state = state; this.own = 0; }
      async fetch() {
        shared++;
        this.own++;
        return Response.json({ shared, own: this.own, moduleId });
      }
    }
    export default {
      fetch(request, env) {
        const input = new URL(request.url);
        if (input.pathname === "/health") return new Response("ready");
        const name = input.searchParams.get("name");
        return env.OBJECT.getByName(name).fetch(request);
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
  const runtime = await Deno.makeTempDir({ prefix: "celld-shared-scope-" });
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
      CELLD_NODE: "shared-scope",
      CELLD_ACTIVATIONS: "4",
      CELLD_TTL_MS: "3000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "60",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  try {
    await waitForBody(port, "ready", "/health");
    const call = async (name: string) => {
      const response = await fetch(
        `http://127.0.0.1:${port}/?name=${name}`,
        { signal: AbortSignal.timeout(10_000) },
      );
      assert.equal(response.status, 200, `${name} must answer`);
      return await response.json() as {
        shared: number;
        own: number;
        moduleId: string;
      };
    };

    // Sequential, so `shared` is a count and not a race.
    const seen = [await call("alpha"), await call("alpha")];
    for (let index = 1; index < 32; index++) {
      seen.push(await call(`cell-${index}`));
    }
    seen.push(await call("overflow"), await call("alpha"));

    // The guaranteed half, true of every cell however it is placed: `this`
    // belongs to the cell. alpha counts 1,2,3 across its own calls while
    // beta and gamma each start again.
    assert.deepEqual(
      [seen[0].own, seen[1].own, seen[2].own, seen[33].own, seen[34].own],
      [1, 2, 1, 1, 3],
      "`this` state must stay private across the placement boundary",
    );

    // The first 32 cells fill one isolate. The 33rd distinct cell must start
    // a second isolate, while alpha must return to its original isolate.
    assert.equal(
      new Set(seen.map((result) => result.moduleId)).size,
      2,
      "the 33rd cell must cross the engine's per-isolate placement limit",
    );
    assert.equal(seen[0].moduleId, seen[32].moduleId);
    assert.notEqual(seen[32].moduleId, seen[33].moduleId);
    assert.equal(seen[0].moduleId, seen[34].moduleId);
    assert.deepEqual([seen[32].shared, seen[33].shared, seen[34].shared], [33, 1, 34]);

    const concurrent = await Promise.all(
      Array.from({ length: 64 }, (_, index) => call(`concurrent-${index}`)),
    );
    const perModule = new Map<string, number>();
    for (const result of concurrent) {
      perModule.set(result.moduleId, (perModule.get(result.moduleId) ?? 0) + 1);
    }
    assert.ok(
      [...perModule.values()].every((cells) => cells <= 32),
      `concurrent placement overfilled an isolate: ${JSON.stringify([...perModule])}`,
    );
  } finally {
    await stop([child], [bucket.server], [runtime]);
  }
}

/// Three properties of a cell's event ordering, all asserted.
///
/// - **Delivery is ordered.** Two calls issued back-to-back on one stub
///   reach the cell in that order, even though their handlers then
///   interleave. Completion order is free; delivery order is not.
/// - **A critical section holds off what follows it**, so a call issued
///   after one that enters `blockConcurrencyWhile` observes the block's
///   writes rather than racing them.
/// - **A failed critical section rejects both the call that entered it and
///   the call queued behind it**, with the block's own error. Delivering
///   the queued one would run it against a cell whose state the reset threw
///   away.
///
/// The first of those was broken when this test was written, and this test
/// is what found it — but not the first time it ran. It asserted the order,
/// passed, and was reported green; run repeatedly it failed about two runs
/// in three, because step 8 deleted the channel that had been holding the
/// order and nothing replaced it. `js::CallOrder` replaced it, and the rate
/// went from 15 reorderings in 960 samples to none in 1280.
///
/// Which is why each round now takes eight samples rather than one. A
/// property that fails a few percent of the time is not caught by a test
/// that looks once, and the two gate properties below are only as sound as
/// the delivery order they are measured against — assert them against
/// unordered delivery and they are coin tosses wearing an assertion.
async function cellEventOrderingSurvivesConcurrency(): Promise<void> {
  const source = `
    export class TestObject {
      constructor(state) { this.state = state; this.marks = []; }
      async fetch(request) {
        const url = new URL(request.url);
        if (url.pathname === "/marks") {
          const marks = this.marks.join(",");
          this.marks = [];
          return new Response(marks);
        }
        if (url.pathname === "/mark") {
          const n = url.searchParams.get("n");
          this.marks.push("enter" + n);
          // The first sleeps so the second can overtake it if delivery is
          // unordered; overtaking on *completion* is expected and fine.
          if (n === "1") await new Promise((r) => setTimeout(r, 25));
          this.marks.push("exit" + n);
          return new Response("ok");
        }
        if (url.pathname === "/block") {
          await this.state.blockConcurrencyWhile(async () => {
            await new Promise((r) => setTimeout(r, 30));
            this.passed = true;
          });
          return new Response("blocked");
        }
        if (url.pathname === "/break") {
          await this.state.blockConcurrencyWhile(async () => {
            await new Promise((r) => setTimeout(r, 30));
            throw new Error("broken critical section");
          });
          return new Response("unreachable");
        }
        return new Response(this.passed ? "after" : "BEFORE");
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/health") return new Response("ready");
        const cell = env.OBJECT.getByName(url.searchParams.get("cell"));
        if (url.pathname === "/order") {
          const first = cell.fetch(new Request("http://c/mark?n=1"));
          const second = cell.fetch(new Request("http://c/mark?n=2"));
          await Promise.all([first, second]);
          return await cell.fetch(new Request("http://c/marks"));
        }
        // Issued in the same tick, which is the point: ordered delivery is
        // what puts the racer behind the block rather than beside it.
        if (url.pathname === "/gated") {
          const blocking = cell.fetch(new Request("http://c/block"));
          const racer = cell.fetch(new Request("http://c/probe"));
          const [, seen] = await Promise.all([blocking, racer]);
          return new Response(await seen.text());
        }
        const blocking = cell.fetch(new Request("http://c/break"));
        const racer = cell.fetch(new Request("http://c/probe"));
        const settled = await Promise.allSettled([blocking, racer]);
        return Response.json(settled.map((r) =>
          r.status === "fulfilled" ? "ok" : String(r.reason && r.reason.message)
        ));
      },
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
  const runtime = await Deno.makeTempDir({ prefix: "celld-event-order-" });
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
      CELLD_NODE: "event-order",
      CELLD_ACTIVATIONS: "4",
      CELLD_TTL_MS: "3000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "60",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  const get = async (path: string, cell: string) => {
    const response = await fetch(`http://127.0.0.1:${port}${path}?cell=${cell}`, {
      signal: AbortSignal.timeout(20_000),
    });
    return await response.text();
  };
  try {
    await waitForBody(port, "ready", "/health");
    // Repeated because an ordering bug here would be a race, not a constant.
    for (let round = 0; round < 6; round++) {
      const marks = await Promise.all(
        Array.from({ length: 8 }, (_, k) => get("/order", `ord${round}_${k}`)),
      );
      for (const seen of marks) {
        assert.equal(
          seen,
          "enter1,enter2,exit2,exit1",
          "delivery must follow send order, and handlers must still interleave",
        );
      }
      assert.equal(
        await get("/gated", `gate${round}`),
        "after",
        "a call issued after one entering a critical section must not race it",
      );
      const broken = JSON.parse(await get("/broke", `brk${round}`));
      for (const [index, outcome] of broken.entries()) {
        assert.match(
          outcome,
          /broken critical section/,
          `a failed critical section must reject call ${index}: ${outcome}`,
        );
      }
    }
  } finally {
    await stop([child], [bucket.server], [runtime]);
  }
}

async function concurrentBlockConcurrencyWhileStaysAtomic(): Promise<void> {
  const source = `
    export class TestObject {
      constructor(state) { this.state = state; this.storage = state.storage; }
      async fetch(request) {
        const path = new URL(request.url).pathname;
        if (path === "/read") {
          return new Response(String((await this.storage.get("n")) ?? 0));
        }
        if (path === "/plain") {
          await new Promise((resolve) => setTimeout(resolve, 30));
          return new Response("plain");
        }
        const out = await this.state.blockConcurrencyWhile(async () => {
          const before = (await this.storage.get("n")) ?? 0;
          await new Promise((resolve) => setTimeout(resolve, 30));
          await this.storage.put("n", before + 1);
          return before + 1;
        });
        return new Response(String(out));
      }
    }
    export default {
      fetch(request, env) {
        if (new URL(request.url).pathname === "/health") {
          return new Response("ready");
        }
        return env.OBJECT.getByName("one").fetch(request);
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
  const runtime = await Deno.makeTempDir({ prefix: "celld-input-gate-" });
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
      CELLD_NODE: "input-gate",
      CELLD_ACTIVATIONS: "4",
      CELLD_TTL_MS: "3000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "60",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  const CONCURRENCY = 24;
  try {
    await waitForBody(port, "ready", "/health");
    const blocked = await Promise.all(
      Array.from({ length: CONCURRENCY }, () =>
        fetch(`http://127.0.0.1:${port}/rmw`, {
          signal: AbortSignal.timeout(30_000),
        })),
    );
    for (const [index, response] of blocked.entries()) {
      const text = await response.text();
      assert.equal(
        response.status,
        200,
        `blockConcurrencyWhile ${index} must answer: ${text}`,
      );
    }
    const counter = await fetch(`http://127.0.0.1:${port}/read`, {
      signal: AbortSignal.timeout(10_000),
    });
    assert.equal(
      await counter.text(),
      String(CONCURRENCY),
      "every block must see the previous block's write",
    );

    const started = Date.now();
    const plain = await Promise.all(
      Array.from({ length: CONCURRENCY }, () =>
        fetch(`http://127.0.0.1:${port}/plain`, {
          signal: AbortSignal.timeout(30_000),
        })),
    );
    const elapsed = Date.now() - started;
    for (const response of plain) {
      assert.equal(response.status, 200, "an ungated handler must answer");
      await response.text();
    }
    // Serialised they would take CONCURRENCY * 30ms. Half of that is a wide
    // margin over the true concurrent cost and still far under the serial
    // one, so this fails on a gate that shuts against everything.
    assert.ok(
      elapsed < CONCURRENCY * 15,
      `handlers holding nothing must still overlap: ${elapsed}ms for \
${CONCURRENCY} x 30ms`,
    );
  } finally {
    await stop([child], [bucket.server], [runtime]);
  }
}

/// Frames within one socket are delivered in order, and two sockets on the
/// same cell overlap.
///
/// The order is produced by the per-socket read loop in `websocket_task`,
/// which awaits each dispatch before it reads the next frame — the shape
/// workerd's `readLoop` has. It is not produced by the cell's job channel,
/// which is what `designs/deleting-the-pump.md` step 8 removes. Each handler
/// sleeps longer the earlier the frame is, so anything that dispatches frames
/// concurrently answers them backwards.
async function socketFramesStayOrderedPerSocket(): Promise<void> {
  const source = `
    export class TestObject {
      constructor(state) { this.state = state; }
      async fetch(request) {
        const pair = new WebSocketPair();
        this.state.acceptWebSocket(pair[0], ["ordered"]);
        return new Response(null, { status: 101, webSocket: pair[1] });
      }
      async webSocketMessage(socket, message) {
        const seq = Number(message);
        await new Promise((resolve) => setTimeout(resolve, (8 - seq) * 25));
        socket.send(message);
      }
    }
    export default {
      fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/health") return new Response("ready");
        return env.OBJECT.getByName("one").fetch(request);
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
  const runtime = await Deno.makeTempDir({ prefix: "celld-ws-order-" });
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
      CELLD_NODE: "ws-order",
      CELLD_ACTIVATIONS: "4",
      CELLD_TTL_MS: "3000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "60",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  const FRAMES = 8;
  // One socket's replies, in the order they arrived.
  const echoes = (): Promise<string[]> =>
    new Promise((resolve, reject) => {
      const socket = new WebSocket(`ws://127.0.0.1:${port}/ws`, ["ordered"]);
      const seen: string[] = [];
      const timer = setTimeout(
        () => reject(new Error(`only ${seen.length} of ${FRAMES} echoed`)),
        30_000,
      );
      socket.onerror = () => reject(new Error("socket failed"));
      socket.onopen = () => {
        for (let seq = 0; seq < FRAMES; seq++) socket.send(String(seq));
      };
      socket.onmessage = (event) => {
        seen.push(String(event.data));
        if (seen.length < FRAMES) return;
        clearTimeout(timer);
        socket.close();
        resolve(seen);
      };
    });
  try {
    await waitForBody(port, "ready", "/health");
    const expected = Array.from({ length: FRAMES }, (_, seq) => String(seq));
    // Three rounds, not one. Ordered delivery of a cell's events was
    // asserted once, passed, and was wrong about two runs in three; this is
    // the same kind of guarantee and deserves more than one look. It has
    // held over 78 sockets by hand, which is what you would expect of a
    // guarantee that is structural rather than raced — one read loop per
    // socket, which does not pull the next frame until this one is done.
    for (let round = 0; round < 3; round++) {
      const started = Date.now();
      const [first, second] = await Promise.all([echoes(), echoes()]);
      const elapsed = Date.now() - started;
      assert.deepEqual(first, expected, "socket 1 must echo in send order");
      assert.deepEqual(second, expected, "socket 2 must echo in send order");
      // One socket costs sum((8-seq)*25) = 900ms. Two sockets that did not
      // overlap would cost 1800ms, so 1400ms fails only on serialisation.
      assert.ok(
        elapsed < 1400,
        `two sockets on one cell must overlap: ${elapsed}ms`,
      );
    }
  } finally {
    await stop([child], [bucket.server], [runtime]);
  }
}

async function actorFetchCyclesRemainReentrant(): Promise<void> {
  if (skipFlakyUnderLoad("actorFetchCyclesRemainReentrant")) return;
  const source = `
    export class TestObject {
      constructor(state, env) { this.env = env; }
      async fetch(request) {
        const url = new URL(request.url);
        const size = Number(url.searchParams.get("size"));
        const prefix = url.searchParams.get("prefix");
        const current = Number(url.searchParams.get("current"));
        const remaining = Number(url.searchParams.get("remaining"));
        const completed = Number(url.searchParams.get("completed"));
        if (remaining === 0) {
          return Response.json({ size, final: current, hops: completed });
        }
        const next = (current + 1) % size;
        const target = new URL("http://actor/chain");
        target.searchParams.set("size", String(size));
        target.searchParams.set("prefix", prefix);
        target.searchParams.set("current", String(next));
        target.searchParams.set("remaining", String(remaining - 1));
        target.searchParams.set("completed", String(completed + 1));
        return await this.env.OBJECT.getByName(prefix + "-" + next).fetch(target);
      }
    }
    export default {
      fetch(request, env) {
        const input = new URL(request.url);
        if (input.pathname === "/health") return new Response("ready");
        const target = new URL("http://actor/chain");
        for (const name of ["size", "remaining", "prefix"]) {
          target.searchParams.set(name, input.searchParams.get(name));
        }
        target.searchParams.set("current", "0");
        target.searchParams.set("completed", "0");
        return env.OBJECT.getByName(input.searchParams.get("prefix") + "-0").fetch(target);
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
  const runtime = await Deno.makeTempDir({ prefix: "celld-reentrant-fetch-" });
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
      CELLD_NODE: "reentrant-fetch",
      CELLD_ACTIVATIONS: "4",
      CELLD_TTL_MS: "3000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "60",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  try {
    await waitForBody(port, "ready", "/health");
    for (
      const expected of [
        { name: "A-to-A", size: 1, hops: 1, final: 0 },
        { name: "A-to-B", size: 2, hops: 1, final: 1 },
        { name: "A-to-B-to-A", size: 2, hops: 2, final: 0 },
        { name: "ten-hop-waterfall", size: 11, hops: 10, final: 10 },
      ]
    ) {
      const response = await fetch(
        `http://127.0.0.1:${port}/?size=${expected.size}&remaining=${expected.hops}&prefix=sequential-${expected.hops}`,
        { signal: AbortSignal.timeout(10_000) },
      );
      assert.equal(response.status, 200, `${expected.name} must complete`);
      assert.deepEqual(await response.json(), {
        size: expected.size,
        final: expected.final,
        hops: expected.hops,
      });
    }
    const concurrent = await Promise.all(
      Array.from({ length: 8 }, (_, index) =>
        fetch(
          `http://127.0.0.1:${port}/?size=11&remaining=10&prefix=concurrent-${index}`,
          { signal: AbortSignal.timeout(10_000) },
        )),
    );
    for (const [index, response] of concurrent.entries()) {
      assert.equal(response.status, 200, `concurrent waterfall ${index} must complete`);
      assert.deepEqual(await response.json(), { size: 11, final: 10, hops: 10 });
    }
    // The release lab found that a warm fleet with many overlapping rings can
    // deliver a second top-level Worker fetch to a cell while its isolate is
    // pumping a nested actor event. That Worker event must fall back to the
    // stateless pool, not escape as "reentrant worker-fetch unsupported".
    // Reuse every ring for the second round so this covers the warm shape that
    // exposed the failure rather than only concurrent cold activation.
    for (let round = 0; round < 2; round++) {
      const overlapped = await Promise.all(
        Array.from({ length: 256 }, (_, index) =>
          fetch(
            `http://127.0.0.1:${port}/?size=11&remaining=10&prefix=overlapped-${index}`,
            { signal: AbortSignal.timeout(30_000) },
          )),
      );
      for (const [index, response] of overlapped.entries()) {
        const text = await response.text();
        assert.equal(
          response.status,
          200,
          `warm overlapped waterfall ${round}:${index} failed: ${text}`,
        );
        assert.deepEqual(JSON.parse(text), { size: 11, final: 10, hops: 10 });
      }
    }
  } finally {
    await stop([child], [bucket.server], [runtime]);
  }
}

async function coldActivationsRespectDedicatedBudget(): Promise<void> {
  const source = `
    export class TestObject {
      fetch() { return new Response("ok"); }
    }
    export default {
      fetch(request, env) {
        const name = new URL(request.url).searchParams.get("name") ?? "one";
        return env.OBJECT.getByName(name).fetch(request);
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    cellOwnershipDelayMs: 100,
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "celld-activation-budget-",
  });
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
      CELLD_NODE: "activation-budget",
      CELLD_ACTIVATIONS: "2",
      CELLD_TTL_MS: "10000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "60",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  try {
    await Promise.all(
      Array.from(
        { length: 16 },
        (_, index) => waitForBody(port, "ok", `/?name=cell-${index}`),
      ),
    );
    assert.equal(
      bucket.maxConcurrentCellOwnershipRequests(),
      2,
      "all cold ownership work must honor CELLD_ACTIVATIONS",
    );
  } finally {
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

async function cancelledColdRoutesReleaseActivationAdmission(): Promise<void> {
  const source = `
    export class TestObject {
      fetch() { return new Response("ok"); }
    }
    export default {
      fetch(request, env) {
        const name = new URL(request.url).searchParams.get("name") ?? "one";
        return env.OBJECT.getByName(name).fetch(request);
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    cellOwnershipDelayMs: 2_000,
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "celld-activation-cancel-",
  });
  const port = availableLoopbackPort();
  let internalPort = availableLoopbackPort();
  while (internalPort === port) internalPort = availableLoopbackPort();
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
      CELLD_NODE: "activation-cancel",
      CELLD_INTERNAL_ADDR: `127.0.0.1:${internalPort}`,
      CELLD_ACTIVATIONS: "1",
      CELLD_TTL_MS: "10000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "60",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "null",
  }).spawn();
  try {
    await waitForBody(port, '{"ok":true}', "/__celld/health");
    const controllers = Array.from({ length: 32 }, () => new AbortController());
    const abandoned = controllers.map((controller, index) =>
      fetch(`http://127.0.0.1:${port}/?name=abandoned-${index}`, {
        signal: controller.signal,
      }).catch(() => null)
    );
    const admissionDeadline = Date.now() + 10_000;
    let restoring = 0;
    while (restoring < controllers.length && Date.now() < admissionDeadline) {
      const state = await fetch(`http://127.0.0.1:${internalPort}/state`, {
        signal: AbortSignal.timeout(1_000),
      });
      restoring = Number(
        ((await state.json()) as { restoring: number }).restoring,
      );
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
    assert.equal(
      restoring,
      controllers.length,
      "every abandoned Worker route must reach cold-route admission",
    );
    assert.equal(
      bucket.maxConcurrentCellOwnershipRequests(),
      1,
      "the abandoned requests must reach cold-route admission",
    );
    for (const controller of controllers) {
      controller.abort(new Error("test caller disconnected"));
    }
    await Promise.allSettled(abandoned);

    const cancellationDeadline = Date.now() + 5_000;
    while (restoring > 1 && Date.now() < cancellationDeadline) {
      const state = await fetch(`http://127.0.0.1:${internalPort}/state`, {
        signal: AbortSignal.timeout(1_000),
      });
      restoring = Number(
        ((await state.json()) as { restoring: number }).restoring,
      );
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
    assert.ok(
      restoring <= 1,
      `disconnected Worker routes must leave cold admission; ${restoring} remain`,
    );

    const started = Date.now();
    const sentinel = await fetch(
      `http://127.0.0.1:${port}/?name=live-sentinel`,
      { signal: AbortSignal.timeout(10_000) },
    );
    const text = await sentinel.text();
    assert.equal(sentinel.status, 200, text);
    assert.equal(text, "ok");
    assert.ok(
      Date.now() - started < 10_000,
      "a live route must not wait behind disconnected cold callers",
    );
  } finally {
    try {
      child.kill("SIGKILL");
    } catch {
      // The process may already have exited after a failed assertion.
    }
    await child.status.catch(() => null);
    await bucket.server.shutdown().catch(() => {});
    await Deno.remove(runtimeDirectory, { recursive: true }).catch(() => {});
  }
}

async function idleKeepAliveDoesNotPinShutdown(): Promise<void> {
  const bucket = managedBucket(
    `export default { fetch() { return new Response("ok"); } };`,
  );
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "celld-idle-keepalive-drain-",
  });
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
      CELLD_NODE: "idle-keepalive-drain",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  let stopStarted = 0;
  try {
    await waitForBody(port, '{"ok":true}', "/__celld/health");
    stopStarted = Date.now();
  } finally {
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
  const stopElapsed = Date.now() - stopStarted;
  assert.ok(
    stopElapsed < 5_000,
    `an idle keep-alive must not pin graceful shutdown; took ${stopElapsed}ms`,
  );
}

async function plannedReloadPreservesCellOwnership(): Promise<void> {
  const node = "planned-reload-owner";
  const source = `
    export class TestObject {
      constructor(state) { this.storage = state.storage; }
      async fetch(request) {
        const url = new URL(request.url);
        if (url.searchParams.has("put")) {
          await this.storage.put("value", url.searchParams.get("put"));
        }
        return new Response(String(await this.storage.get("value")));
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/hang") {
          return new Response(new ReadableStream({
            start(controller) {
              controller.enqueue(new TextEncoder().encode("open"));
            }
          }));
        }
        const id = env.OBJECT.idFromName("planned-reload");
        if (url.pathname === "/scope") {
          return new Response("TestObject:" + id.toString());
        }
        return env.OBJECT.get(id).fetch(request);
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
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "celld-planned-reload-",
  });
  const port = availableLoopbackPort();
  let internalPort = availableLoopbackPort();
  while (internalPort === port) internalPort = availableLoopbackPort();
  const spawn = () =>
    new Deno.Command(binary, {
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
        CELLD_WATCH: runtimeDirectory,
        CELLD_NODE: node,
        CELLD_INTERNAL_ADDR: `127.0.0.1:${internalPort}`,
        CELLD_SHUTDOWN_DRAIN_MS: "5000",
        AWS_ACCESS_KEY_ID: "standalone-access",
        AWS_SECRET_ACCESS_KEY: "standalone-secret",
        AWS_REGION: "auto",
        AWS_EC2_METADATA_DISABLED: "true",
        RUST_LOG: "error",
      },
      stdout: "null",
      stderr: "inherit",
    }).spawn();
  let child = spawn();
  let exited = false;
  try {
    await waitForBody(port, '{"ok":true}', "/__celld/health");
    const scope = await (await fetch(`http://127.0.0.1:${port}/scope`)).text();
    assert.match(scope, /^TestObject:/);
    assert.equal(
      await (await fetch(`http://127.0.0.1:${port}/?put=preserved`)).text(),
      "preserved",
    );
    const ownershipKey = `cells/${scope}/own.json`;
    const before = bucket.readText(ownershipKey);
    assert.ok(before, "the request must establish cell ownership");
    assert.equal(JSON.parse(before).node, node);
    const stale = `${runtimeDirectory}/Stale:orphan/ltx/e9/db.sqlite`;
    await Deno.mkdir(stale.slice(0, -"/db.sqlite".length), {
      recursive: true,
    });
    await Deno.writeTextFile(stale, "stale");
    const hanging = await fetch(`http://127.0.0.1:${port}/hang`);
    const hangingReader = hanging.body?.getReader();
    assert.equal(
      new TextDecoder().decode((await hangingReader?.read())?.value),
      "open",
      "the response stream must be active before preserve starts",
    );
    const restartRequestsAt = bucket.requests.length;

    const preserveStarted = Date.now();
    const response = await fetch(
      `http://127.0.0.1:${internalPort}/shutdown?handoff=preserve`,
      { method: "POST" },
    );
    assert.equal(response.status, 200);
    const status = await Promise.race([
      child.status,
      new Promise<never>((_, reject) =>
        setTimeout(() => reject(new Error("planned reload did not exit")), 5_000)
      ),
    ]);
    exited = true;
    assert.equal(status.success, true);
    assert.ok(
      Date.now() - preserveStarted < 4_000,
      "a completed Worker response stream must not consume the full preserve deadline",
    );
    await hangingReader?.cancel().catch(() => {});
    assert.equal(
      bucket.readText(ownershipKey),
      before,
      "a planned same-node reload must not release or advance ownership",
    );

    child = spawn();
    exited = false;
    await waitForBody(port, '{"ok":true}', "/__celld/health");
    assert.equal(
      await (await fetch(`http://127.0.0.1:${port}/`)).text(),
      "preserved",
      "the replacement must resume the preserved cell",
    );
    const after = bucket.readText(ownershipKey);
    assert.ok(after);
    assert.equal(JSON.parse(after).node, node);
    assert.equal(
      JSON.parse(after).epoch,
      JSON.parse(before).epoch,
      "the node-level generation handoff must retain each cell epoch",
    );
    assert.equal(
      await Deno.stat(stale).then(() => true).catch(() => false),
      false,
      "the clean predecessor must prune stale live-named databases",
    );
    const reloadRequests = bucket.requests.slice(restartRequestsAt);
    const requestTarget = (request: (typeof reloadRequests)[number]) =>
      decodeURIComponent(`${request.pathname}${request.search ?? ""}`);
    assert.equal(
      reloadRequests.filter((request) => requestTarget(request).includes(ownershipKey)).length,
      0,
      "a clean reload must perform no per-cell owner operations",
    );
    assert.equal(
      reloadRequests.filter((request) => requestTarget(request).includes(`cells/${scope}/ltx/`))
        .length,
      0,
      "a clean reload must not discover or restore the cell through R2",
    );
    await fetch(
      `http://127.0.0.1:${internalPort}/shutdown?handoff=preserve`,
      { method: "POST" },
    );
    const replacementStatus = await child.status;
    exited = true;
    assert.equal(replacementStatus.success, true);
  } finally {
    if (!exited) {
      try {
        child.kill("SIGKILL");
      } catch {
        // The process may already have exited after a failed assertion.
      }
      await child.status.catch(() => null);
    }
    await bucket.server.shutdown().catch(() => {});
    await Deno.remove(runtimeDirectory, { recursive: true }).catch(() => {});
  }
}

// A cold replica can take minutes to reconstruct, but it has no published
// runtime that a same-node replacement can preserve. It must not consume the
// shutdown grace and invalidate the local-reload certificate for warm cells.
async function plannedReloadRetiresColdRestore(): Promise<void> {
  const source = `
    export class TestObject {
      constructor(state) { this.storage = state.storage; }
      async fetch(request) {
        const url = new URL(request.url);
        if (url.searchParams.has("put")) {
          await this.storage.put("value", url.searchParams.get("put"));
        }
        return new Response(String(await this.storage.get("value")));
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        const id = env.OBJECT.idFromName(url.searchParams.get("name") ?? "warm");
        if (url.pathname === "/scope") {
          return new Response("TestObject:" + id.toString());
        }
        return env.OBJECT.get(id).fetch(request);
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
    replicaListDelayMs: 5_000,
  });
  const sourceDirectory = await Deno.makeTempDir({
    prefix: "celld-preserve-source-",
  });
  const targetDirectory = await Deno.makeTempDir({
    prefix: "celld-preserve-target-",
  });
  const sourcePort = availableLoopbackPort();
  const targetPort = availableLoopbackPort();
  let targetInternalPort = availableLoopbackPort();
  while ([sourcePort, targetPort].includes(targetInternalPort)) {
    targetInternalPort = availableLoopbackPort();
  }
  const children: Deno.ChildProcess[] = [];
  const spawn = (
    node: string,
    port: number,
    directory: string,
    internalPort?: number,
  ) => {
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
        TMPDIR: directory,
        CELLD_WATCH: directory,
        CELLD_NODE: node,
        ...(internalPort === undefined ? {} : { CELLD_INTERNAL_ADDR: `127.0.0.1:${internalPort}` }),
        // 2s, not 1s: the final warm-resume assertion requires the
        // predecessor's lease to outlive the replacement's boot, and a
        // debug build's boot sits within ~10ms of a 1s window on a dev
        // machine — the test flapped on binary size alone.
        CELLD_TTL_MS: "2000",
        // Bucket posture pinned: this suite asserts ack-time C1 reads,
        // which the fleet default (2026-08-14) legitimately skips.
        CELLD_DURABILITY: "bucket",
        CELLD_SHUTDOWN_DRAIN_MS: "2000",
        AWS_ACCESS_KEY_ID: "standalone-access",
        AWS_SECRET_ACCESS_KEY: "standalone-secret",
        AWS_REGION: "auto",
        AWS_EC2_METADATA_DISABLED: "true",
        RUST_LOG: "error",
      },
      stdout: "null",
      stderr: "inherit",
    }).spawn();
    children.push(child);
    return child;
  };

  try {
    const predecessor = spawn("preserve-source", sourcePort, sourceDirectory);
    await waitForBody(sourcePort, '{"ok":true}', "/__celld/health");
    const sourcePut = await fetch(
      `http://127.0.0.1:${sourcePort}/?name=cold&put=durable`,
      { signal: AbortSignal.timeout(30_000) },
    );
    assert.equal(await sourcePut.text(), "durable");
    const coldScope = await (
      await fetch(`http://127.0.0.1:${sourcePort}/scope?name=cold`)
    ).text();
    predecessor.kill("SIGKILL");
    const predecessorStatus = await waitForExit(predecessor, 5_000);
    assert.equal(predecessorStatus.success, false);
    const sourceLease = JSON.parse(
      bucket.readText("nodes/preserve-source.json") ?? "null",
    ) as { expires_ms?: number } | null;
    const sourceLeaseExpiresMs = sourceLease?.expires_ms;
    assert.ok(Number.isFinite(sourceLeaseExpiresMs));
    await new Promise((resolve) =>
      setTimeout(
        resolve,
        Math.max(0, sourceLeaseExpiresMs! - Date.now() + 10),
      )
    );

    let target = spawn(
      "preserve-target",
      targetPort,
      targetDirectory,
      targetInternalPort,
    );
    await waitForBody(targetPort, '{"ok":true}', "/__celld/health");
    const targetPut = await fetch(
      `http://127.0.0.1:${targetPort}/?name=warm&put=preserved`,
      { signal: AbortSignal.timeout(30_000) },
    );
    assert.equal(await targetPut.text(), "preserved");
    const warmScope = await (
      await fetch(`http://127.0.0.1:${targetPort}/scope?name=warm`)
    ).text();
    const coldRequest = fetch(`http://127.0.0.1:${targetPort}/?name=cold`, {
      signal: AbortSignal.timeout(10_000),
    }).catch(() => null);
    const coldPrefix = `cells/${coldScope}/ltx/e`;
    const restoreObservedBy = Date.now() + 5_000;
    while (
      !bucket.requests.some((request) =>
        request.method === "GET" &&
        decodeURIComponent(`${request.pathname}${request.search}`).includes(coldPrefix)
      )
    ) {
      assert.ok(Date.now() < restoreObservedBy, "the cold restore did not start");
      await new Promise((resolve) => setTimeout(resolve, 10));
    }

    const shutdownStarted = Date.now();
    const response = await fetch(
      `http://127.0.0.1:${targetInternalPort}/shutdown?handoff=preserve`,
      { method: "POST" },
    );
    assert.equal(response.status, 200);
    const targetStatus = await waitForExit(target, 3_000);
    assert.equal(targetStatus.success, true);
    assert.ok(
      Date.now() - shutdownStarted < 2_000,
      "a cold restore consumed the preserve shutdown grace",
    );
    await coldRequest;

    const restartRequestsAt = bucket.requests.length;
    target = spawn(
      "preserve-target",
      targetPort,
      targetDirectory,
      targetInternalPort,
    );
    await waitForBody(targetPort, '{"ok":true}', "/__celld/health");
    assert.equal(
      await (await fetch(`http://127.0.0.1:${targetPort}/?name=warm`)).text(),
      "preserved",
      "the replacement must resume the warm resident",
    );
    const reloadRequests = bucket.requests.slice(restartRequestsAt);
    const requestTarget = (request: (typeof reloadRequests)[number]) =>
      decodeURIComponent(`${request.pathname}${request.search ?? ""}`);
    assert.equal(
      reloadRequests.filter((request) =>
        requestTarget(request).includes(`cells/${warmScope}/own.json`)
      ).length,
      0,
      "a concurrent cold restore must not disable warm ownership reuse",
    );
    assert.equal(
      reloadRequests.filter((request) => requestTarget(request).includes(`cells/${warmScope}/ltx/`))
        .length,
      0,
      "a concurrent cold restore must not force warm replica reconstruction",
    );
    await fetch(
      `http://127.0.0.1:${targetInternalPort}/shutdown?handoff=preserve`,
      { method: "POST" },
    );
    const replacementStatus = await waitForExit(target, 3_000);
    assert.equal(replacementStatus.success, true);
  } finally {
    bucket.releaseStalledRequests();
    await stop(children, [bucket.server], [sourceDirectory, targetDirectory]);
  }
}

async function activationWaitsForIsolateStartup(): Promise<void> {
  if (!requiresDebugBuild("activationWaitsForIsolateStartup")) return;
  const source = `
    export class TestObject {
      fetch() { return new Response("startup-barrier-ready"); }
    }
    export default {
      fetch(request, env) {
        return env.OBJECT.getByName("startup-barrier").fetch(request);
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
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "celld-activation-timing-barrier-",
  });
  const barrier = `${runtimeDirectory}/release-cell-startup`;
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
      CELLD_TTL_MS: "10000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
      CELLD_TEST_CELL_STARTUP_BARRIER: barrier,
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "celld=info",
    },
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  const observed: string[] = [];
  const childStatus = child.status.then((status) => {
    observed.push(`celld exited code=${status.code} success=${status.success}`);
    return status;
  });
  let routeResolve: ((line: string) => void) | undefined;
  let startupResolve: ((line: string) => void) | undefined;
  const routeObserved = new Promise<string>((resolve) => routeResolve = resolve);
  const startupObserved = new Promise<string>((resolve) => startupResolve = resolve);
  const pumpLogs = async (stream: ReadableStream<Uint8Array>) => {
    const decoder = new TextDecoder();
    let pending = "";
    for await (const chunk of stream) {
      pending += decoder.decode(chunk, { stream: true });
      let newline;
      while ((newline = pending.indexOf("\n")) !== -1) {
        const line = pending.slice(0, newline);
        pending = pending.slice(newline + 1);
        observed.push(line);
        const activatedRoute = line.includes('event="cell_route_timing"') &&
          line.includes('outcome="activated"');
        const publishedRuntime = line.includes('event="cell_runtime_publication"') &&
          line.includes('outcome="published"');
        if (activatedRoute || publishedRuntime) {
          routeResolve?.(line);
          routeResolve = undefined;
        }
        if (
          line.includes('event="cell_isolate_startup_timing"') &&
          line.includes('outcome="ready"')
        ) {
          startupResolve?.(line);
          startupResolve = undefined;
        }
      }
    }
  };
  const logPump = Promise.all([
    pumpLogs(child.stdout),
    pumpLogs(child.stderr),
  ]);
  const within = async <T>(promise: Promise<T>, label: string) => {
    let timeout: ReturnType<typeof setTimeout> | undefined;
    try {
      return await Promise.race([
        promise,
        new Promise<never>((_, reject) => {
          timeout = setTimeout(
            () => reject(new Error(`${label}:\n${observed.join("\n")}`)),
            10_000,
          );
        }),
      ]);
    } finally {
      if (timeout !== undefined) clearTimeout(timeout);
    }
  };

  try {
    const listenDeadline = Date.now() + 10_000;
    while (true) {
      try {
        const connection = await Deno.connect({
          hostname: "127.0.0.1",
          port,
        });
        connection.close();
        break;
      } catch {
        if (Date.now() >= listenDeadline) {
          throw new Error(`celld did not listen:\n${observed.join("\n")}`);
        }
        await new Promise((resolve) => setTimeout(resolve, 25));
      }
    }

    const response = (async () => {
      const deadline = Date.now() + 10_000;
      while (true) {
        try {
          return await fetch(`http://127.0.0.1:${port}/`, {
            signal: AbortSignal.timeout(15_000),
          });
        } catch (error) {
          if (Date.now() >= deadline) throw error;
          await new Promise((resolve) => setTimeout(resolve, 25));
        }
      }
    })().then(
      (value) => ({ value, error: undefined }),
      (error) => ({ value: undefined, error }),
    );
    const routeCompletedWhileBlocked = await Promise.race([
      routeObserved.then(() => true),
      new Promise<false>((resolve) => setTimeout(() => resolve(false), 250)),
    ]);
    assert.equal(
      routeCompletedWhileBlocked,
      false,
      "activation must not publish a resident route before isolate startup succeeds",
    );
    await assert.rejects(
      Deno.stat(barrier),
      Deno.errors.NotFound,
      "the test must hold isolate startup until it checks route admission",
    );
    await Deno.writeTextFile(barrier, "continue");
    const fetched = await response;
    if (fetched.error) throw fetched.error;
    assert.ok(fetched.value, "a fetch with no error must carry a response");
    assert.equal(await fetched.value.text(), "startup-barrier-ready");
    const startupLine = await within(startupObserved, "isolate startup timing was not emitted");
    const routeLine = await within(routeObserved, "activation timing was not emitted");
    assert.match(routeLine, /isolate_startup_us=[1-9][0-9]*/);
    assert.ok(
      observed.indexOf(startupLine) < observed.indexOf(routeLine),
      "isolate readiness must precede resident route publication",
    );
  } finally {
    await Deno.writeTextFile(barrier, "continue").catch(() => {});
    await stop([child], [bucket.server], [runtimeDirectory]);
    await logPump;
    await childStatus;
  }
}

async function failedIsolateStartupDoesNotPoisonIngress(): Promise<void> {
  if (!requiresDebugBuild("failedIsolateStartupDoesNotPoisonIngress")) return;
  const source = `
    export class TestObject {
      fetch() { return new Response("cell-ready"); }
    }
    export default {
      fetch(request, env) {
        if (new URL(request.url).pathname === "/activate") {
          return env.OBJECT.getByName("startup-failure").fetch(request);
        }
        return new Response("worker-healthy");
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
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "celld-isolate-startup-failure-",
  });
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
      CELLD_NODE: "failed-isolate-startup",
      CELLD_TTL_MS: "10000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
      CELLD_TEST_CELL_STARTUP_FAILURE: "1",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  try {
    await waitForBody(port, "worker-healthy");
    const activation = await fetch(`http://127.0.0.1:${port}/activate`, {
      signal: AbortSignal.timeout(10_000),
    });
    assert.equal(activation.status, 500);
    assert.match(
      await activation.text(),
      /injected cell isolate startup failure|route failed: RuntimeFailed/,
      "the injected adapter failure must cross ingress as a server error",
    );

    for (let attempt = 0; attempt < 20; attempt++) {
      const response = await fetch(`http://127.0.0.1:${port}/`, {
        signal: AbortSignal.timeout(1_000),
      });
      assert.equal(response.status, 200);
      assert.equal(
        await response.text(),
        "worker-healthy",
        "a failed cell isolate must not leave a dead resident Worker route",
      );
    }
  } finally {
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

async function stalledLeaseRenewalStillSelfFences(): Promise<void> {
  const bucket = managedBucket(
    `export class Agent { fetch() { return new Response("fence-agent"); } }
     export default {
       fetch(request, env) {
         return new URL(request.url).pathname === "/cell"
           ? env.AGENT.getByName("fence-cell").fetch(request)
           : new Response("stall-fence-ready");
       }
     };`,
    {
      doClasses: ["Agent"],
      sqliteClasses: ["Agent"],
      rawMetadata: {
        bindings: [{
          type: "durable_object_namespace",
          name: "AGENT",
          class_name: "Agent",
        }],
      },
    },
  );
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-stall-fence-" });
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
      CELLD_NODE: "stall-fence-node",
      CELLD_TTL_MS: "1000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "600",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "piped",
  }).spawn();
  try {
    await waitForBody(port, "stall-fence-ready");
    // Own a cell: the fence is only due while the node has dependents.
    await waitForBody(port, "fence-agent", "/cell");
    bucket.setNodeLeaseWritesStalled(true);
    // Generous versus the 1 s TTL, tight versus "never": the pre-watchdog
    // build survived 124 s of this on the real fleet.
    const status = await waitForExit(child, 15_000);
    const errors = await new Response(child.stderr).text();
    assert.equal(
      status.success,
      false,
      `a node whose lease renewal hangs must not keep serving:\n${errors}`,
    );
    assert.equal(
      status.code,
      3,
      `a stalled lease renewal must self-fence with the fence exit code:\n${errors}`,
    );
  } finally {
    bucket.releaseStalledRequests();
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

// Storage that HANGS must not hang a request forever. The AWS SDK's default
// connect timeout only bounds NEW connections; a black-holed pooled
// connection has no read timeout, which is what let a partitioned node's
// lease renewal wait indefinitely on 2026-08-01. With explicit operation
// timeouts every storage-dependent request fails in bounded time instead.
async function stalledStorageFailsRequestsInBoundedTime(): Promise<void> {
  const bucket = managedBucket(
    `export class Agent { fetch() { return new Response("bounded-agent"); } }
     export default {
       fetch(request, env) {
         return new URL(request.url).pathname.startsWith("/cell")
           ? env.AGENT.getByName(new URL(request.url).searchParams.get("n"))
               .fetch(request)
           : new Response("bounded-ready");
       }
     };`,
    {
      doClasses: ["Agent"],
      sqliteClasses: ["Agent"],
      rawMetadata: {
        bindings: [{
          type: "durable_object_namespace",
          name: "AGENT",
          class_name: "Agent",
        }],
      },
    },
  );
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-bounded-" });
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
      CELLD_NODE: "bounded-storage-node",
      // Long TTL: this test is about the REQUEST path's storage bound, not
      // about the lease watchdog fencing the process.
      CELLD_TTL_MS: "600000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "600",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  try {
    await waitForBody(port, "bounded-ready");
    await waitForBody(port, "bounded-agent", "/cell?n=warm");
    bucket.setAllRequestsStalled(true);
    // A cold cell must consult storage, which now hangs. The request must
    // resolve (success or error) inside the operation timeout budget, not
    // wait forever.
    const started = Date.now();
    let settled = false;
    try {
      const response = await fetch(`http://127.0.0.1:${port}/cell?n=cold-one`, {
        signal: AbortSignal.timeout(90_000),
      });
      await response.text();
      settled = true;
    } catch (error) {
      // A transport error from celld closing the request is still "settled";
      // only the client-side 90 s timeout means celld hung.
      settled = !(error instanceof DOMException && error.name === "TimeoutError");
    }
    const elapsed = Date.now() - started;
    assert.ok(
      settled,
      `a storage-dependent request hung past 90 s while storage stalled`,
    );
    assert.ok(
      elapsed < 75_000,
      `storage-dependent request took ${elapsed} ms; operation timeouts must bound it`,
    );
  } finally {
    bucket.releaseStalledRequests();
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

// A cell that hibernates and wakes on the SAME node must not re-download
// its replica. Cold restore costs 46 sequential storage round trips
// (measured 2026-08-01), and before this the local fast path was doubly
// dead: idle hibernation deleted the file, and the cache was keyed by the
// hibernated epoch while activation looked under the advanced one — 0
// local reuses in 910 fleet activations.
async function sameNodeWakeReusesLocalReplica(): Promise<void> {
  const bucket = managedBucket(
    `export class Agent {
       constructor(state) { this.state = state; }
       async fetch(request) {
         const url = new URL(request.url);
         if (url.searchParams.has("put")) {
           await this.state.storage.put("k", url.searchParams.get("put"));
           return new Response("stored");
         }
         return new Response(String(await this.state.storage.get("k")));
       }
     }
     export default {
       fetch(request, env) {
         return new URL(request.url).pathname === "/cell"
           ? env.AGENT.getByName("reuse-cell").fetch(request)
           : new Response("reuse-ready");
       }
     };`,
    {
      doClasses: ["Agent"],
      sqliteClasses: ["Agent"],
      rawMetadata: {
        bindings: [{
          type: "durable_object_namespace",
          name: "AGENT",
          class_name: "Agent",
        }],
      },
    },
  );
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-reuse-" });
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
      CELLD_NODE: "reuse-node",
      CELLD_TTL_MS: "60000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "3",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  try {
    await waitForBody(port, "reuse-ready");
    await waitForBody(port, "stored", "/cell?put=v1");
    // Past the 3 s idle threshold plus a 5 s sweep tick and the hibernation
    // sync wait, so the cell has really left the watched tree.
    await new Promise((resolve) => setTimeout(resolve, 14_000));
    const before = bucket.requests.length;
    const response = await (await fetch(`http://127.0.0.1:${port}/cell`, {
      signal: AbortSignal.timeout(60_000),
    })).text();
    assert.equal(response, "v1", "the woken cell must retain its state");
    // The reuse path renames a local file: it must fetch no replica objects.
    const after = bucket.requests.slice(before);
    const replicaFetches = after.filter((request) =>
      request.method === "GET" && request.pathname.includes("/ltx/")
    ).length;
    assert.equal(
      replicaFetches,
      0,
      `a same-node wake fetched ${replicaFetches} replica objects; it must reuse the local file`,
    );
  } finally {
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

// A replica restore is a sequence of object-store operations, not one object
// read. It belongs to the cell after its first caller disconnects. Retiring it
// early discards the completed local replica, and the next request starts the
// same reconstruction again.
async function slowRestoreOutlivesOperationDeadline(): Promise<void> {
  const bucket = managedBucket(
    `export class Agent {
       constructor(state) { this.state = state; }
       async fetch(request) {
         const value = new URL(request.url).searchParams.get("put");
         if (value !== null) {
           await this.state.storage.put("k", value);
           return new Response("stored");
         }
         return new Response(String(await this.state.storage.get("k")));
       }
     }
     export default {
       fetch(request, env) {
         return new URL(request.url).pathname === "/cell"
           ? env.AGENT.getByName("slow-restore").fetch(request)
           : new Response("slow-restore-ready");
       }
     };`,
    {
      doClasses: ["Agent"],
      sqliteClasses: ["Agent"],
      rawMetadata: {
        bindings: [{
          type: "durable_object_namespace",
          name: "AGENT",
          class_name: "Agent",
        }],
      },
      // The slowness must sit on the object DOWNLOADS: the restore plan's
      // per-level listings are issued concurrently since the #73 fix, so a
      // listing delay no longer makes a restore slow — and the eviction
      // durability proof at shutdown lists but never downloads, so this
      // delay keeps the drain fast while the restore still outlives the
      // 1 s operation deadline below.
      replicaGetDelayMs: 2_500,
    },
  );
  const sourceDirectory = await Deno.makeTempDir({ prefix: "celld-restore-source-" });
  const targetDirectory = await Deno.makeTempDir({ prefix: "celld-restore-target-" });
  const sourcePort = availableLoopbackPort();
  const targetPort = availableLoopbackPort();
  const children: Deno.ChildProcess[] = [];
  const spawn = (
    node: string,
    port: number,
    directory: string,
    operationDeadlineMs: number,
  ) => {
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
        TMPDIR: directory,
        CELLD_WATCH: directory,
        CELLD_NODE: node,
        CELLD_TTL_MS: "1000",
        // Bucket posture pinned: this suite asserts ack-time C1 reads,
        // which the fleet default (2026-08-14) legitimately skips.
        CELLD_DURABILITY: "bucket",
        CELLD_SHUTDOWN_DRAIN_MS: "1000",
        CELLD_OPERATION_DEADLINE_MS: String(operationDeadlineMs),
        AWS_ACCESS_KEY_ID: "standalone-access",
        AWS_SECRET_ACCESS_KEY: "standalone-secret",
        AWS_REGION: "auto",
        AWS_EC2_METADATA_DISABLED: "true",
        RUST_LOG: "error",
      },
      stdout: "null",
      stderr: "inherit",
    }).spawn();
    children.push(child);
    return child;
  };

  try {
    const source = spawn("restore-source", sourcePort, sourceDirectory, 15_000);
    await waitForBody(sourcePort, "slow-restore-ready");
    await waitForBody(sourcePort, "stored", "/cell?put=durable-value");
    source.kill("SIGKILL");
    const sourceStatus = await waitForExit(source, 5_000);
    assert.equal(sourceStatus.success, false, "the source must stop without a handoff");
    const ownerKey = bucket.keys().find((key) => key.endsWith("/own.json"));
    assert.ok(ownerKey, "the source request must create an owner record");
    const owner = JSON.parse(bucket.readText(ownerKey) ?? "null");
    assert.equal(owner.node, "restore-source", `the source did not own ${ownerKey}`);
    // Preserve the remote replica but let the source node lease expire. The
    // target must take over through the same cold-failover path as the fleet.
    await new Promise((resolve) => setTimeout(resolve, 1_500));

    spawn("restore-target", targetPort, targetDirectory, 1_000);
    await waitForBody(targetPort, "slow-restore-ready");
    const started = Date.now();
    const disconnected = await fetch(`http://127.0.0.1:${targetPort}/cell`, {
      signal: AbortSignal.timeout(2_000),
    }).then(() => false, () => true);
    assert.equal(disconnected, true, "the first caller must leave during restore");

    const response = await fetch(`http://127.0.0.1:${targetPort}/cell`, {
      signal: AbortSignal.timeout(20_000),
    });
    const body = await response.text();
    assert.equal(response.status, 200, body);
    assert.equal(body, "durable-value");
    const elapsed = Date.now() - started;
    assert.ok(elapsed >= 200, `the replica delay did not take effect: ${elapsed} ms`);
    assert.ok(elapsed < 20_000, `the restore exceeded the test bound: ${elapsed} ms`);
  } finally {
    await stop(children, [bucket.server], [sourceDirectory, targetDirectory]);
  }
}

// The local hibernation cache must stay bounded, and a cell whose cache was
// pruned must still wake correctly — the cache duplicates bucket state, so
// eviction may only cost a restore, never data. Guards the disk cost the
// same-node reuse optimization introduced.
async function localCacheStaysBoundedAndPrunedCellsStillWake(): Promise<void> {
  const bucket = managedBucket(
    `export class Agent {
       constructor(state) { this.state = state; }
       async fetch(request) {
         const url = new URL(request.url);
         const name = url.searchParams.get("n") ?? "x";
         if (url.searchParams.has("put")) {
           await this.state.storage.put(name, url.searchParams.get("put"));
           return new Response("stored");
         }
         return new Response(String(await this.state.storage.get(name)));
       }
     }
     export default {
       fetch(request, env) {
         const url = new URL(request.url);
         return url.pathname === "/cell"
           ? env.AGENT.getByName(url.searchParams.get("n")).fetch(request)
           : new Response("cache-ready");
       }
     };`,
    {
      doClasses: ["Agent"],
      sqliteClasses: ["Agent"],
      rawMetadata: {
        bindings: [{
          type: "durable_object_namespace",
          name: "AGENT",
          class_name: "Agent",
        }],
      },
    },
  );
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-cache-" });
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
      CELLD_NODE: "cache-node",
      CELLD_TTL_MS: "60000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "3",
      // One page-ish: every preserved replica exceeds it, so the cache is
      // driven to its floor and the prune path is exercised for real.
      CELLD_LOCAL_CACHE_MAX_BYTES: "4096",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  const cacheFiles = async (): Promise<number> => {
    let count = 0;
    const walk = async (dir: string) => {
      for await (const item of Deno.readDir(dir)) {
        const path = `${dir}/${item.name}`;
        if (item.isDirectory) await walk(path);
        else if (item.name.endsWith(".evicted")) count++;
      }
    };
    try {
      await walk(runtimeDirectory);
    } catch { /* directory may vanish under teardown */ }
    return count;
  };
  try {
    await waitForBody(port, "cache-ready");
    for (const name of ["a", "b", "c", "d"]) {
      await waitForBody(port, "stored", `/cell?n=${name}&put=v-${name}`);
    }
    // Hibernate them all, then wait past the prune cadence (12 maintenance
    // ticks at 5 s) so the bound is enforced at least once.
    await new Promise((resolve) => setTimeout(resolve, 75_000));
    const cached = await cacheFiles();
    assert.ok(
      cached <= 1,
      `a 4 KiB budget must not retain ${cached} preserved replicas`,
    );
    // The load-bearing half: a cell whose cache was pruned still wakes with
    // its state intact, by falling back to the bucket.
    const value = await (await fetch(`http://127.0.0.1:${port}/cell?n=a`, {
      signal: AbortSignal.timeout(60_000),
    })).text();
    assert.equal(value, "v-a", "a pruned cell must still restore its state");
  } finally {
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

// CONFORMANCE with the timed model (tests/dst/src/timed.rs). The model
// asserts INV-FENCE-TIMELY: once renewals stop succeeding the node halts
// within TTL plus one renewal period, for ANY effect duration including
// unbounded. A simulation cannot check that the ENGINE obeys its own model —
// only running the binary can — so this test verifies the real process
// against the model's bound, computed by the same rule.
//
// It also pins the WATCHDOG specifically. The renewal loop and the watchdog
// are independent layers of the same rule, so a test that merely asserts
// "the process exited" stays green when either one is deleted. With the
// renewal-loop fence disabled, only the watchdog can halt this node.
async function watchdogAloneFencesWithinTheModelledBound(): Promise<void> {
  const ttlMs = 1_000;
  // The model's rule: TTL + one renewal period (ttl/5), plus generous slack
  // for process scheduling. Deleting the watchdog does not make this slow —
  // it makes it never happen.
  const boundMs = ttlMs + ttlMs / 5;
  const bucket = managedBucket(
    `export class Agent { fetch() { return new Response("wd-agent"); } }
     export default {
       fetch(request, env) {
         return new URL(request.url).pathname === "/cell"
           ? env.AGENT.getByName("wd-cell").fetch(request)
           : new Response("wd-ready");
       }
     };`,
    {
      doClasses: ["Agent"],
      sqliteClasses: ["Agent"],
      rawMetadata: {
        bindings: [{
          type: "durable_object_namespace",
          name: "AGENT",
          class_name: "Agent",
        }],
      },
    },
  );
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-watchdog-" });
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
      CELLD_NODE: "watchdog-conformance-node",
      CELLD_TTL_MS: String(ttlMs),
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "600",
      // Only the watchdog may fence, so this test fails if it is removed.
      CELLD_TEST_DISABLE_RENEWAL_FENCE: "1",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "warn",
    },
    // celld's tracing subscriber writes to STDOUT, so the fence event this
    // test identifies by name arrives there, not on stderr.
    stdout: "piped",
    stderr: "null",
  }).spawn();
  try {
    await waitForBody(port, "wd-ready");
    // Own a cell: the fence is only due while the node has dependents.
    await waitForBody(port, "wd-agent", "/cell");
    // Black-hole the lease writes: the renewal future never returns, which
    // is the 2026-08-01 partition's shape and what defeats a coupled fence.
    bucket.setNodeLeaseWritesStalled(true);
    const started = Date.now();
    const status = await waitForExit(child, 30_000);
    const elapsed = Date.now() - started;
    const logs = await new Response(child.stdout).text();
    assert.equal(
      status.code,
      3,
      `the watchdog alone must fence the node (exit ${status.code})\n${logs}`,
    );
    assert.ok(
      logs.includes("node_lease_watchdog_fence"),
      `the WATCHDOG must be what fenced, not another path:\n${logs.slice(-1500)}`,
    );
    // Conformance with the model's bound. Slack covers process scheduling and
    // the stall taking effect; the failure mode this guards is unbounded.
    assert.ok(
      elapsed < boundMs + 10_000,
      `fenced ${elapsed} ms after the stall; the model bounds it at ${boundMs} ms`,
    );
  } finally {
    bucket.releaseStalledRequests();
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

// CONFORMANCE with the timed model's INV-DISPATCH-TIMELY: a due alarm is
// dispatched promptly regardless of concurrent maintenance work. The model
// asserts it structurally; only the running engine can show the wake path is
// actually decoupled. Re-serializing the wake batch into the maintenance
// cycle — the pre-2026-08-01 shape that produced a 52 s p99 on the fleet —
// must make this fail.
async function dueAlarmsDispatchWhileMaintenanceIsLoaded(): Promise<void> {
  const source = `
    export class Agent {
      constructor(state) { this.state = state; }
      async fetch(request) {
        const url = new URL(request.url);
        if (url.pathname === "/arm") {
          const at = Date.now() + 20000;
          await this.state.storage.setAlarm(at);
          return new Response(String(at));
        }
        return new Response(JSON.stringify({
          firedAt: (await this.state.storage.get("firedAt")) ?? null,
          dueAt: (await this.state.storage.get("dueAt")) ?? null,
        }));
      }
      async alarm() {
        await this.state.storage.put("firedAt", Date.now());
      }
    }
    export default {
      fetch(request, env) {
        const url = new URL(request.url);
        const name = url.searchParams.get("n") ?? "a";
        return url.pathname === "/"
          ? new Response("dispatch-ready")
          : env.AGENT.getByName(name).fetch(request);
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["Agent"],
    sqliteClasses: ["Agent"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "AGENT",
        class_name: "Agent",
      }],
    },
  });
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-dispatch-" });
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
      CELLD_NODE: "dispatch-node",
      CELLD_TTL_MS: "60000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      // Hibernate quickly so the alarm fires through the WAKE path — the one
      // that must not queue behind maintenance — rather than resident polling.
      CELLD_IDLE_EVICT_S: "2",
      CELLD_ALARM_RESIDENT_MS: "0",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  try {
    await waitForBody(port, "dispatch-ready");
    // Load the maintenance cycle with many resident cells so its sweep has
    // real per-cell work to do — the queue a re-serialized wake batch would
    // sit behind.
    for (let i = 0; i < 24; i++) {
      await waitForBody(port, "dispatch-ready", "/").catch(() => {});
      await (await fetch(`http://127.0.0.1:${port}/x?n=load-${i}`)).text();
    }
    // A COHORT with staggered due times, not one alarm. A single alarm
    // measures only where its due moment happens to fall inside the wake
    // cadence — with a slow tick its lateness is uniform over the period, so
    // a single sample passes or fails by coin flip. This is the same phase-luck
    // lesson the timed model forced (see tests/dst/src/timed.rs).
    const targets = ["t0", "t1", "t2", "t3"];
    const armed: Record<string, number> = {};
    for (const name of targets) {
      armed[name] = Number(
        await (await fetch(`http://127.0.0.1:${port}/arm?n=${name}`)).text(),
      );
      await new Promise((resolve) => setTimeout(resolve, 3_000));
    }
    // The alarm is 20 s out against a 2 s idle threshold, so the cell REALLY
    // hibernates first and its firing must come through the wake path. A
    // nearer alarm would be fired by the resident scheduler and would prove
    // nothing about wake decoupling — the first version of this test made
    // exactly that mistake and passed against a reverted wake tick.
    // Do NOT poll: every request to this cell resets its idle clock and
    // keeps it resident, so the RESIDENT scheduler fires the alarm and the
    // wake path is never exercised. (The first version of this test polled
    // every 250 ms and passed against a reverted wake tick for exactly that
    // reason.) Wait quietly past the due time, then read once.
    await new Promise((resolve) => setTimeout(resolve, 60_000));
    let worst = 0;
    for (const name of targets) {
      const body = await (await fetch(`http://127.0.0.1:${port}/get?n=${name}`)).text();
      const firedAt: number | null = JSON.parse(body).firedAt;
      assert.ok(firedAt !== null, `alarm ${name} must fire`);
      worst = Math.max(worst, firedAt - armed[name]);
    }

    // The model bounds dispatch by its own tick (1 s) plus restore work. The
    // pre-fix shape queued behind a whole maintenance cycle and measured 52 s
    // p99 on the fleet, so this bound separates the two regimes decisively.
    // The dedicated 1 s wake tick plus restore lands well inside this. A
    // wake batch coupled to the maintenance cadence cannot: its lateness
    // spans the whole cycle, and a staggered cohort always samples the bad
    // end of that range.
    assert.ok(
      worst < 8_000,
      `worst alarm fired ${worst} ms after its due time; a decoupled wake ` +
        `tick must dispatch promptly even with maintenance loaded`,
    );
  } finally {
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

/// The consume-delete of a wake entry is gated on the consuming commit being
/// replicated: deleting the entry while the commit that consumed the alarm is
/// still only local means a crash loses both the alarm and the durable hint
/// that would have revived it. The gate proves durability through the
/// in-process ltx replicator; the fixture's replica-write fault turns the
/// proof off after arming, which is the state this test observes.
///
/// `sync` selects the modelled replicator: "ok" reports the commit durable,
/// "reject" answers 500 so celld sees `SyncWait::Failed`, and "unregistered"
/// answers 404 until celld repairs the registration itself — the fleet showed
/// the directory watcher missing 22-35% of resident databases, and an
/// unregistered cell must self-repair rather than wedge the consume forever.
async function replicationGateHoldsConsumeDelete(
  sync: "ok" | "reject",
): Promise<void> {
  const source = `
    export class Agent {
      constructor(state) { this.state = state; }
      async fetch(request) {
        if (new URL(request.url).pathname === "/arm") {
          const due = Date.now() + 8000;
          await this.state.storage.setAlarm(due);
          return new Response(String(due));
        }
        const fires = (await this.state.storage.get("fires")) ?? 0;
        return new Response(JSON.stringify({
          fires,
          pending: await this.state.storage.getAlarm(),
        }));
      }
      async alarm() {
        const fires = (await this.state.storage.get("fires")) ?? 0;
        await this.state.storage.put("fires", fires + 1);
      }
    }
    export default {
      fetch(request, env) {
        return env.AGENT.getByName("replication-gate").fetch(request);
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["Agent"],
    sqliteClasses: ["Agent"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "AGENT",
        class_name: "Agent",
      }],
    },
  });
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: `celld-replication-gate-${sync}-`,
  });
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
      // Replication starts healthy so the arm can be acknowledged --
      // setAlarm is a write, and the output gate will not ack one the
      // replica cannot prove. The fault this test is named for is applied
      // after arming, the state whose behaviour it exists to observe.
      CELLD_TTL_MS: "60000",
      // Bucket posture pinned: this suite asserts ack-time C1 reads,
      // which the fleet default (2026-08-14) legitimately skips.
      CELLD_DURABILITY: "bucket",
      CELLD_ALARM_RESIDENT_MS: "2000",
      CELLD_IDLE_EVICT_S: "3",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "celld=warn",
    },
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  // celld's tracing subscriber writes to stdout.
  const logs = [
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
  ];

  const isEntry = (pathname: string) =>
    pathname.includes("/wake/") && !pathname.includes("waker.json");
  const wakePuts = () =>
    bucket.requests.filter((request) => request.method === "PUT" && isEntry(request.pathname));
  const wakeDeletes = () =>
    bucket.requests.filter((request) => request.method === "DELETE" && isEntry(request.pathname));

  let logText = "";
  let deletes = -1;
  try {
    const deadline = Date.now() + 20_000;
    let armed = false;
    while (Date.now() < deadline && !armed) {
      try {
        const response = await fetch(`http://127.0.0.1:${port}/arm`, {
          signal: AbortSignal.timeout(500),
        });
        armed = /^\d+$/.test(await response.text());
      } catch {
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
    }
    assert.ok(armed, "the fixture must arm its alarm");
    // Armed and durable. Now break replication the way this case is named
    // for, so what follows observes the consume-delete gate rather than an
    // arm that never landed.
    if (sync === "reject") bucket.faults.failReplicaWrites = true;

    const putDeadline = Date.now() + 15_000;
    while (wakePuts().length === 0 && Date.now() < putDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 200));
    }
    assert.ok(
      wakePuts().length > 0,
      "the committed alarm must be mirrored into a wake entry",
    );

    // Let the alarm fire and give the maintenance loop several cycles to
    // attempt the consume-delete.
    const fireDeadline = Date.now() + 40_000;
    while (Date.now() < fireDeadline) {
      const state = await waitForJson(port).catch(() => null);
      if (state && (state.fires as number) >= 1) break;
      await new Promise((resolve) => setTimeout(resolve, 500));
    }
    await new Promise((resolve) => setTimeout(resolve, 20_000));
    deletes = wakeDeletes().length;
  } finally {
    try {
      child.kill("SIGKILL");
    } catch {
      // Already exited.
    }
    await child.status;
    await bucket.server.shutdown();
    logText = (await Promise.all(logs)).join("\n");
    await Deno.remove(runtimeDirectory, { recursive: true });
  }

  if (sync === "reject") {
    // The gate must have been consulted and refused. Without this the test
    // would also pass against a build that never reached the consume path.
    assert.ok(
      /ltx upload failed/.test(logText),
      "the replication gate must have been consulted and refused",
    );
    assert.equal(
      deletes,
      0,
      "an unreplicated consume must not delete the wake entry",
    );
  } else {
    assert.ok(
      !/ltx upload failed/.test(logText),
      "a healthy replicator must not fail the gate",
    );
    assert.ok(
      deletes > 0,
      "a replicated consume must delete the wake entry",
    );
  }
}

if (selectedSuite === "pressure-sticky") {
  await pressureSheddingCanRemainOwnerSticky();
  await rssLatchedNodeRefusesAdmissionToSpare();
} else if (selectedSuite === "pressure-floor") {
  await rssLatchedNodeRefusesAdmissionToSpare();
} else if (selectedSuite === "capacity") {
  await concurrentCapacityHandoffsReserveBeforeActivation();
  await transientCapacityWaitsForPressureShedding();
  await abandonedCapacityWaitIsCancelledNotRetained();
  await capacitySamplingOutrunsSlowMaintenanceSweep();
  await idleEvictionRechecksAfterSlowReplicaVerification();
  await fullNodeDeclinesPlacementsToSpare();
  await pressureSheddingCanRemainOwnerSticky();
  await rssLatchedNodeRefusesAdmissionToSpare();
} else if (selectedSuite === "capacity-admission") {
  await concurrentCapacityHandoffsReserveBeforeActivation();
  await transientCapacityWaitsForPressureShedding();
  await abandonedCapacityWaitIsCancelledNotRetained();
} else if (selectedSuite === "sampling") {
  await capacitySamplingOutrunsSlowMaintenanceSweep();
  await idleEvictionRechecksAfterSlowReplicaVerification();
} else if (selectedSuite === "routing") {
  await activationWaitsForIsolateStartup();
  await failedIsolateStartupDoesNotPoisonIngress();
  await coldActivationsRespectDedicatedBudget();
  await nodeLeaseUsesDedicatedStorageTransport();
  await unavailableNodeLookupIsNegativeCached();
  await liveOwnerRoutingDoesNotCauseTakeover();
} else if (selectedSuite === "reentrant") {
  await actorFetchCyclesRemainReentrant();
  await concurrentBlockConcurrencyWhileStaysAtomic();
  await cellEventOrderingSurvivesConcurrency();
  await cellsOfOneClassShareModuleScope();
  await socketFramesStayOrderedPerSocket();
} else if (selectedSuite === "explorer") {
  await sqliteExplorerReadsHibernatedReplica();
} else if (selectedSuite === "activation-cancel") {
  await cancelledColdRoutesReleaseActivationAdmission();
  await idleKeepAliveDoesNotPinShutdown();
  await plannedReloadPreservesCellOwnership();
} else if (selectedSuite === "activation-startup") {
  await activationWaitsForIsolateStartup();
  await failedIsolateStartupDoesNotPoisonIngress();
} else if (selectedSuite === "lease-authority") {
  await nodeLeaseUsesDedicatedStorageTransport();
} else if (selectedSuite === "owner-routing") {
  await unavailableNodeLookupIsNegativeCached();
  await liveOwnerRoutingDoesNotCauseTakeover();
} else if (selectedSuite === "handoff") {
  await demandDrivenShutdownDefersSuccessorRestore();
  await firstReadinessWaitsForASettledFleet();
  await simultaneousDonorsSerializeTheirDrains();
} else if (selectedSuite === "waker-gc") {
  await completedDeathSweepRetiresOnlyExpiredNodeLeases();
  await markerGcRetiresOverlappingGenerationsWithoutOwnershipReads();
  await incompleteDeadNodeReconciliationBacksOffWithoutLosingSignals();
} else if (selectedSuite === "byo") {
  await byoEnrollmentColdStartsWithoutControlPlane();
} else if (selectedSuite === "credentials") {
  await freshEnrollmentAndExpiredClaims();
  await simultaneousFirstEnrollment();
  await secondMachineEnrollment();
  await credentialLifecycleCommands();
} else if (selectedSuite === "managed-startup") {
  await managedStartupFailureStatesAreSpecific();
} else if (selectedSuite === "managed-failover") {
  await twoBareManagedNodesProxyAndFailOver();
} else if (selectedSuite === "alarm-durability") {
  await alarmOnlyWritesAreDurablyReplicated();
} else if (selectedSuite === "wake-entries") {
  await wakeEntriesMirrorCommittedAlarms();
  await dueAlarmsDispatchWhileMaintenanceIsLoaded();
} else if (selectedSuite === "dispatch") {
  await dueAlarmsDispatchWhileMaintenanceIsLoaded();
} else if (selectedSuite === "peer-retry") {
  await transientlyUnreachableOwnerIsRedispatched();
} else if (selectedSuite === "outbound-ws") {
  await outboundWebSocketClients();
} else if (selectedSuite === "ws-stress") {
  await outboundWebSocketsSurviveConcurrentLoad();
} else if (selectedSuite === "truncated-body") {
  await truncatedPeerBodyIsNotReportedAsSuccess("streamed-complete");
  await truncatedPeerBodyIsNotReportedAsSuccess("unmarked");
  await truncatedPeerBodyIsNotReportedAsSuccess("streamed");
} else if (selectedSuite === "replication-gate") {
  await replicationGateHoldsConsumeDelete("reject");
  await replicationGateHoldsConsumeDelete("ok");
} else if (selectedSuite === "local-reuse") {
  await plannedReloadPreservesCellOwnership();
  await plannedReloadRetiresColdRestore();
  await sameNodeWakeReusesLocalReplica();
  await localCacheStaysBoundedAndPrunedCellsStillWake();
} else if (selectedSuite === "fleet") {
  await bucketPostureTakeoverRecoversFleetTail();
} else if (selectedSuite === "stall-fence") {
  await stalledLeaseRenewalStillSelfFences();
  await watchdogAloneFencesWithinTheModelledBound();
  await stalledStorageFailsRequestsInBoundedTime();
} else if (selectedSuite === "restore-lifetime") {
  await slowRestoreOutlivesOperationDeadline();
} else if (selectedSuite === "all") {
  await publicHelpListsConfigurationSurface();
  await standaloneNeverContactsControlPlane();
  await freshEnrollmentAndExpiredClaims();
  await byoEnrollmentColdStartsWithoutControlPlane();
  await simultaneousFirstEnrollment();
  await secondMachineEnrollment();
  await credentialLifecycleCommands();
  await sameWorkerServesAcrossRuntimeModes("managed_r2");
  await sameWorkerServesAcrossRuntimeModes("byo");
} else if (selectedSuite === "origins") {
  await sameWorkerServesAcrossRuntimeModes("managed_r2");
  await sameWorkerServesAcrossRuntimeModes("byo");
}
if (
  selectedSuite !== "byo" &&
  selectedSuite !== "credentials" &&
  selectedSuite !== "managed-startup" &&
  selectedSuite !== "managed-failover" &&
  selectedSuite !== "alarm-durability" &&
  selectedSuite !== "explorer" &&
  selectedSuite !== "activation-cancel" &&
  selectedSuite !== "activation-startup" &&
  selectedSuite !== "lease-authority" &&
  selectedSuite !== "owner-routing" &&
  selectedSuite !== "handoff" &&
  selectedSuite !== "routing" &&
  selectedSuite !== "reentrant" &&
  selectedSuite !== "sampling" &&
  selectedSuite !== "capacity" &&
  selectedSuite !== "capacity-admission" &&
  selectedSuite !== "pressure-sticky" &&
  selectedSuite !== "waker-gc" &&
  selectedSuite !== "restore-lifetime" &&
  selectedSuite !== "local-reuse" &&
  selectedSuite !== "fleet"
) {
  await workerdCompatibilityRunsAcrossRuntimeModes("managed_r2");
  await workerdCompatibilityRunsAcrossRuntimeModes("byo");
}
if (selectedSuite === "all") {
  await managedStartupFailureStatesAreSpecific();
  await revokedControlCredentialDoesNotStopServing();
  await twoCachedManagedNodesStartWhileControlIsUnavailable();
  await warmManagedRestartUsesSavedEnrollment();
  await twoBareManagedNodesProxyAndFailOver();
  await alarmOnlyWritesAreDurablyReplicated();
  await activationWaitsForIsolateStartup();
  await failedIsolateStartupDoesNotPoisonIngress();
  await coldActivationsRespectDedicatedBudget();
  await cancelledColdRoutesReleaseActivationAdmission();
  await idleKeepAliveDoesNotPinShutdown();
  await plannedReloadPreservesCellOwnership();
  await plannedReloadRetiresColdRestore();
  await nodeLeaseUsesDedicatedStorageTransport();
  await unavailableNodeLookupIsNegativeCached();
  await liveOwnerRoutingDoesNotCauseTakeover();
  await demandDrivenShutdownDefersSuccessorRestore();
  await firstReadinessWaitsForASettledFleet();
  await simultaneousDonorsSerializeTheirDrains();
  await actorFetchCyclesRemainReentrant();
  await concurrentBlockConcurrencyWhileStaysAtomic();
  await cellEventOrderingSurvivesConcurrency();
  await cellsOfOneClassShareModuleScope();
  await socketFramesStayOrderedPerSocket();
  await concurrentCapacityHandoffsReserveBeforeActivation();
  await transientCapacityWaitsForPressureShedding();
  await abandonedCapacityWaitIsCancelledNotRetained();
  await capacitySamplingOutrunsSlowMaintenanceSweep();
  await idleEvictionRechecksAfterSlowReplicaVerification();
  await fullNodeDeclinesPlacementsToSpare();
  await pressureSheddingCanRemainOwnerSticky();
  await rssLatchedNodeRefusesAdmissionToSpare();
  await sqliteExplorerReadsHibernatedReplica();
  await completedDeathSweepRetiresOnlyExpiredNodeLeases();
  await markerGcRetiresOverlappingGenerationsWithoutOwnershipReads();
  await incompleteDeadNodeReconciliationBacksOffWithoutLosingSignals();
  await wakeEntriesMirrorCommittedAlarms();
  await dueAlarmsDispatchWhileMaintenanceIsLoaded();
  await slowRestoreOutlivesOperationDeadline();
  await sameNodeWakeReusesLocalReplica();
  await localCacheStaysBoundedAndPrunedCellsStillWake();
  await bucketPostureTakeoverRecoversFleetTail();
}
if (selectedSuite === "all" || selectedSuite === "origins") {
  await stalledLeaseRenewalStillSelfFences();
  await watchdogAloneFencesWithinTheModelledBound();
  await stalledStorageFailsRequestsInBoundedTime();
}
console.log("CMCP/standalone runtime mode matrix passed");
