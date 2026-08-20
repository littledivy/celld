// Capacity, admission, and pressure-shedding suites, extracted verbatim
// from runtime_modes.ts. The harness lives in modes_shared.ts.
import assert from "node:assert/strict";
import {
  assertWebSocketEcho,
  availableLoopbackPort,
  binary,
  managedBucket,
  origin,
  PEER_PROTOCOL_VERSION,
  stop,
  waitForBody,
} from "./modes_shared.ts";

export async function concurrentCapacityHandoffsReserveBeforeActivation(): Promise<void> {
  const source = `
    export class TestObject {
      constructor(state) { this.state = state; }
      fetch(request) {
        const name = new URL(request.url).searchParams.get("name") ?? "missing";
        if (request.headers.get("Upgrade")?.toLowerCase() === "websocket") {
          const pair = new WebSocketPair();
          // Seed sockets stay non-hibernatable so their residents are never
          // shed candidates; the node stays latched at its high watermark.
          if (name.endsWith("-seed-pin")) {
            pair[0].accept();
          } else {
            this.state.acceptWebSocket(pair[0]);
          }
          return new Response(null, { status: 101, webSocket: pair[1] });
        }
        return new Response(name);
      }
      webSocketMessage(socket, message) { socket.send("echo:" + message); }
      webSocketClose(socket, code, reason) { socket.close(code, reason); }
    }
    export default {
      fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/health") return new Response("ready");
        const name = url.searchParams.get("name") ?? "missing";
        return env.OBJECT.getByName(name).fetch(new Request(
          "http://object/?name=" + encodeURIComponent(name),
          request,
        ));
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
    // Keep both target admissions in the ownership window together. The
    // resident reservation, not lucky activation completion order, must decide
    // which request consumes the target's final slot.
    cellOwnershipDelayMs: 250,
  });
  const nodes = [
    { name: "capacity-ingress", max: 4, activations: 8 },
    { name: "capacity-target-a", max: 4, activations: 2 },
    { name: "capacity-target-b", max: 4, activations: 2 },
    { name: "capacity-target-c", max: 4, activations: 2 },
  ];
  const runtimes = await Promise.all(
    nodes.map((node) => Deno.makeTempDir({ prefix: `${node.name}-` })),
  );
  const ports: number[] = [];
  while (ports.length < nodes.length) {
    const port = availableLoopbackPort();
    if (!ports.includes(port)) ports.push(port);
  }
  const children: Deno.ChildProcess[] = [];
  const start = (index: number) => {
    const node = nodes[index];
    const port = ports[index];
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
        TMPDIR: runtimes[index],
        CELLD_NODE: node.name,
        CELLD_ACTIVATIONS: String(node.activations),
        CELLD_TTL_MS: "10000",
        // Bucket posture pinned: this suite asserts pre-fleet-default
        // semantics (idle I/O counts, ack-time C1 reads).
        CELLD_DURABILITY: "bucket",
        CELLD_IDLE_EVICT_S: "3600",
        CELLD_MAX_RESIDENT_CELLS: String(node.max),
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
    children.push(child);
  };

  const pins: WebSocket[] = [];
  const pin = async (port: number, name: string) => {
    const socket = new WebSocket(`ws://127.0.0.1:${port}/?name=${name}`);
    await new Promise<void>((resolve, reject) => {
      socket.onopen = () => resolve();
      socket.onerror = () => reject(new Error(`${name} pin failed`));
    });
    pins.push(socket);
  };
  try {
    // Fill target B before any peer is visible so its own balancing policy
    // cannot redirect the fourth seed elsewhere. Seeds hold open regular
    // websockets: a merely-seeded node sheds back below its high watermark
    // and the reopened slot would absorb the burst loser locally.
    start(2);
    await waitForBody(ports[2], "ready", "/health");
    for (let index = 0; index < 4; index++) {
      await pin(ports[2], `target-b-${index}-seed-pin`);
    }

    // Fill the ingress the same way so every unowned burst placement is
    // forced remote.
    start(0);
    await waitForBody(ports[0], "ready", "/health");
    for (let index = 0; index < 4; index++) {
      await pin(ports[0], `ingress-${index}-seed-pin`);
    }

    start(1);
    await waitForBody(ports[1], "ready", "/health");
    for (let index = 0; index < 3; index++) {
      const name = `target-a-seed-${index}`;
      assert.equal(
        await (await fetch(`http://127.0.0.1:${ports[1]}/?name=${name}`)).text(),
        name,
      );
    }

    start(3);
    await waitForBody(ports[3], "ready", "/health");
    const leaseDeadline = Date.now() + 10_000;
    while (
      nodes.some((node) => bucket.readText(`nodes/${node.name}.json`) === undefined) &&
      Date.now() < leaseDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    for (const node of nodes) assert.ok(bucket.readText(`nodes/${node.name}.json`));

    // The stale-advisory forgeries below overwrite each target's lease
    // record, which steals the etag its owner renews against; a renewal
    // landing between the forgery and the burst is (correctly) rejected
    // and the node self-fences. Renewals run every TTL/3, so anchor the
    // forgery right AFTER each target's next renewal lands — the burst
    // then always has a full renewal period of quiet, at any phase.
    {
      const putsTo = (key: string) =>
        bucket.requests.filter((request) =>
          request.method === "PUT" && request.pathname.endsWith(`/${key}`)
        ).length;
      for (const node of [nodes[1], nodes[2], nodes[3]]) {
        const key = `nodes/${node.name}.json`;
        const before = putsTo(key);
        const renewalDeadline = Date.now() + 5_000;
        while (putsTo(key) === before && Date.now() < renewalDeadline) {
          await new Promise((resolve) => setTimeout(resolve, 25));
        }
        assert.ok(putsTo(key) > before, `${node.name} must renew before the forgery`);
      }
    }
    // Model the release-lab race: target A has one real slot left, but its
    // advisory record is stale and says zero residents. Full target B says
    // one, while spare target C says two, so both simultaneous handoffs first
    // choose A. Exactly one may reserve A's final slot; the other must reject
    // stale A and B before reaching C instead of becoming a 500 or
    // oversubscribing either full target.
    for (
      const [name, residents] of [
        [nodes[1].name, 0],
        [nodes[2].name, 1],
        [nodes[3].name, 2],
      ] as const
    ) {
      const key = `nodes/${name}.json`;
      const record = JSON.parse(bucket.readText(key) ?? "null");
      assert.ok(record);
      record.load = {
        ...(record.load ?? {}),
        resident_cells: residents,
        pressured: false,
        sampled_ms: Date.now(),
      };
      bucket.writeText(key, JSON.stringify(record));
    }

    const burstNames = ["capacity-burst-a", "capacity-burst-b"];
    const responses = await Promise.all(
      burstNames.map((name) =>
        fetch(`http://127.0.0.1:${ports[0]}/?name=${name}`, {
          signal: AbortSignal.timeout(20_000),
        })
      ),
    );
    assert.deepEqual(
      await Promise.all(responses.map(async (response) => ({
        status: response.status,
        body: await response.text(),
      }))),
      burstNames.map((body) => ({ status: 200, body })),
    );
    const burstOwnerNodes = bucket.keys()
      .filter((key) => key.startsWith("cells/TestObject:") && key.endsWith("/own.json"))
      .map((key) => JSON.parse(bucket.readText(key) ?? "{}"))
      .filter((record) => record.node !== nodes[0].name)
      .map((record) => record.node);
    assert.equal(
      burstOwnerNodes.filter((node) => node === nodes[1].name).length,
      4,
      "target A must stop at its four-cell resident watermark",
    );
    assert.equal(
      burstOwnerNodes.filter((node) => node === nodes[2].name).length,
      4,
      "target B's stale advisory must not let it exceed its four-cell watermark",
    );
    assert.equal(
      burstOwnerNodes.filter((node) => node === nodes[3].name).length,
      1,
      "the raced handoff must traverse two stale targets and reach the spare target",
    );
    await assertWebSocketEcho(ports[0], "capacity-admission-websocket", true);
  } finally {
    for (const socket of pins) socket.close();
    await stop(children, [bucket.server], runtimes);
  }
}

export async function capacitySamplingOutrunsSlowMaintenanceSweep(): Promise<void> {
  const source = `
    export class TestObject {
      fetch() { return new Response("sampled"); }
    }
    export default {
      fetch(request, env) {
        return env.OBJECT.getByName("slow-maintenance").fetch(request);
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
    listDelay: {
      prefixIncludes: "/ltx/e",
      milliseconds: 15_000,
    },
  });
  const runtime = await Deno.makeTempDir({
    prefix: "cells-slow-maintenance-runtime-",
  });
  const port = availableLoopbackPort();
  const environment = {
    TMPDIR: runtime,
    CELLD_TTL_MS: "3000",
    // Bucket posture pinned: this suite asserts pre-fleet-default
    // semantics (idle I/O counts, ack-time C1 reads).
    CELLD_DURABILITY: "bucket",
    CELLD_IDLE_EVICT_S: "1",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
    AWS_ACCESS_KEY_ID: "standalone-access",
    AWS_SECRET_ACCESS_KEY: "standalone-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
    RUST_LOG: "error",
  };
  const child = new Deno.Command(binary, {
    args: [
      "--bucket",
      "s3://managed-test",
      "--endpoint",
      origin(bucket.server),
      "--listen",
      `127.0.0.1:${port}`,
    ],
    env: environment,
    stdout: "null",
    stderr: "inherit",
  }).spawn();

  try {
    await waitForBody(port, "sampled");
    const response = await fetch(`http://127.0.0.1:${port}/`);
    assert.equal(await response.text(), "sampled");

    const slowSweepStarted = () =>
      bucket.requests.some((request) =>
        request.method === "GET" &&
        (request.pathname === "/managed-test/" || request.pathname === "/managed-test") &&
        (new URLSearchParams(request.search).get("prefix") ?? "").includes(
          "/ltx/e",
        )
      );
    const sweepDeadline = Date.now() + 15_000;
    while (!slowSweepStarted() && Date.now() < sweepDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    assert.ok(
      slowSweepStarted(),
      "the fixture must block the maintenance sweep in a replica check",
    );

    // The maintenance LIST remains blocked for fifteen seconds. Diagnose
    // after eleven: a sampler coupled to that sweep is necessarily >10 s
    // stale, while the independent five-second controller remains fresh.
    await new Promise((resolve) => setTimeout(resolve, 11_000));
    const nodeKey = bucket.keys().find((key) => key.startsWith("nodes/") && key.endsWith(".json"));
    assert.ok(nodeKey);
    const node = nodeKey.slice("nodes/".length, -".json".length);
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
        node,
      ],
      env: environment,
      stdout: "piped",
      stderr: "piped",
    }).output();
    const diagnosticOutput = [
      new TextDecoder().decode(diagnosed.stdout),
      new TextDecoder().decode(diagnosed.stderr),
    ].join("\n");
    assert.equal(diagnosed.success, true, diagnosticOutput);
    const loadAge = /\bload_age_ms=(\d+)/.exec(diagnosticOutput);
    assert.ok(loadAge, diagnosticOutput);
    assert.ok(
      Number(loadAge[1]) < 8_000,
      `capacity sample starved behind maintenance:\n${diagnosticOutput}`,
    );
  } finally {
    await stop([child], [bucket.server], [runtime]);
  }
}

export async function idleEvictionRechecksAfterSlowReplicaVerification(): Promise<void> {
  const source = `
    export class TestObject {
      constructor(state) { this.state = state; }
      async fetch() {
        await this.state.storage.put("last_touch", Date.now());
        return new Response("alive");
      }
    }
    export default {
      fetch(request, env) {
        return env.OBJECT.getByName("stale-idle-snapshot").fetch(request);
      }
    };`;
  const replicaDelayMs = 6_000;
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
    listDelay: {
      prefixIncludes: "/ltx/e",
      milliseconds: replicaDelayMs,
    },
  });
  const runtime = await Deno.makeTempDir({
    prefix: "cells-stale-idle-runtime-",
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
      TMPDIR: runtime,
      CELLD_TTL_MS: "3000",
      // Bucket posture pinned: this suite asserts pre-fleet-default
      // semantics (idle I/O counts, ack-time C1 reads).
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "4",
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

  const ownershipEpoch = (): number => {
    const key = bucket.keys().find((candidate) =>
      candidate.startsWith("cells/") && candidate.endsWith("/own.json")
    );
    assert.ok(key, "fixture ownership record must exist");
    const record = JSON.parse(bucket.readText(key) ?? "{}");
    assert.equal(typeof record.epoch, "number");
    return record.epoch;
  };

  try {
    await waitForBody(port, "alive");
    const initialEpoch = ownershipEpoch();
    const slowSweepStarted = () =>
      bucket.requests.some((request) =>
        request.method === "GET" &&
        (request.pathname === "/managed-test/" || request.pathname === "/managed-test") &&
        (new URLSearchParams(request.search).get("prefix") ?? "").includes(
          "/ltx/e",
        )
      );
    const sweepDeadline = Date.now() + 15_000;
    while (!slowSweepStarted() && Date.now() < sweepDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    assert.ok(
      slowSweepStarted(),
      "the fixture must block eviction in replica verification",
    );

    // Refresh the cell near the end of the remote LIST. The sweep selected
    // it from an older idle snapshot, but this completed dispatch makes that
    // decision stale before close exclusion is acquired.
    await new Promise((resolve) => setTimeout(resolve, replicaDelayMs - 1_500));
    const touched = await fetch(`http://127.0.0.1:${port}/`);
    assert.equal(await touched.text(), "alive");
    await new Promise((resolve) => setTimeout(resolve, 2_500));

    const afterSweep = await fetch(`http://127.0.0.1:${port}/`, {
      signal: AbortSignal.timeout(20_000),
    });
    assert.equal(await afterSweep.text(), "alive");
    assert.equal(
      ownershipEpoch(),
      initialEpoch,
      "a slow sweep must not evict and reactivate a cell touched after selection",
    );
  } finally {
    await stop([child], [bucket.server], [runtime]);
  }
}

// A full node declines a placement it does not own. Before the
// residency/RSS split, filling a node to its resident ceiling latched
// pressure shedding, so the node traded a live resident for every new
// placement — publishing the victim unowned and finishing below its own
// watermark (the concurrentCapacityHandoffs red). Residency is a hard cap
// now: the node keeps exactly what it admitted, and an unowned placement
// at a full node must route to a peer with room, never evict a resident.
export async function fullNodeDeclinesPlacementsToSpare(): Promise<void> {
  const source = `
    export class TestObject {
      constructor(state) { this.state = state; }
      async fetch(request) {
        if (request.method === "POST") {
          await this.state.storage.put("value", await request.text());
        }
        return new Response(await this.state.storage.get("value") ?? "missing");
      }
    }
    export default {
      fetch(request, env) {
        const name = new URL(request.url).searchParams.get("name") ?? "default";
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
  const loadedRuntime = await Deno.makeTempDir({
    prefix: "cells-pressure-loaded-",
  });
  const spareRuntime = await Deno.makeTempDir({ prefix: "cells-pressure-spare-" });
  const portLoaded = availableLoopbackPort();
  let portSpare = availableLoopbackPort();
  while (portSpare === portLoaded) portSpare = availableLoopbackPort();
  const children: Deno.ChildProcess[] = [];
  const commonEnvironment = {
    CELLD_TTL_MS: "3000",
    // Bucket posture pinned: this suite asserts pre-fleet-default
    // semantics (idle I/O counts, ack-time C1 reads).
    CELLD_DURABILITY: "bucket",
    CELLD_IDLE_EVICT_S: "3600",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
    AWS_ACCESS_KEY_ID: "standalone-access",
    AWS_SECRET_ACCESS_KEY: "standalone-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
    RUST_LOG: "error",
  };
  const startNode = (
    port: number,
    runtime: string,
    node: string,
    capped = false,
  ) =>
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
        ...commonEnvironment,
        TMPDIR: runtime,
        CELLD_NODE: node,
        ...(capped
          ? {
            CELLD_MAX_RESIDENT_CELLS: "8",
            CELLD_EVICTIONS: "4",
          }
          : {}),
      },
      stdout: "null",
      stderr: "inherit",
    }).spawn();

  const ownership = () =>
    bucket.keys()
      .filter((key) => key.startsWith("cells/") && key.endsWith("/own.json"))
      .map((key) =>
        JSON.parse(bucket.readText(key) ?? "{}") as {
          node: string;
          epoch: number;
        }
      );
  const ownedBy = (node: string) => ownership().filter((record) => record.node === node).length;

  try {
    const loaded = startNode(portLoaded, loadedRuntime, "pressure-loaded", true);
    const spare = startNode(portSpare, spareRuntime, "pressure-spare");
    children.push(loaded, spare);

    const writeRoom = async (port: number, index: number): Promise<void> => {
      const value = `durable-value-${index}`;
      const deadline = Date.now() + 20_000;
      for (;;) {
        try {
          const response = await fetch(
            `http://127.0.0.1:${port}/?name=room-${index}`,
            {
              method: "POST",
              body: value,
              signal: AbortSignal.timeout(2_000),
            },
          );
          assert.equal(response.status, 200);
          assert.equal(await response.text(), value);
          return;
        } catch (error) {
          if (Date.now() >= deadline) throw error;
          await new Promise((resolve) => setTimeout(resolve, 100));
        }
      }
    };

    // The loaded node has room for its first eight placements and must keep
    // all of them: filling to the cap is a legitimate state, not a pressure
    // signal.
    for (let index = 0; index < 8; index++) {
      await writeRoom(portLoaded, index);
    }
    const filledDeadline = Date.now() + 20_000;
    while (ownedBy("pressure-loaded") < 8 && Date.now() < filledDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    assert.equal(ownedBy("pressure-loaded"), 8);
    assert.equal(ownedBy("pressure-spare"), 0);

    // Four more placements through the full node's own ingress. Each must
    // land on the spare, and the full node must not shed a resident to take
    // any of them: a blank owner record is the shed-to-accept signature.
    for (let index = 8; index < 12; index++) {
      await writeRoom(portLoaded, index);
      assert.equal(
        ownedBy(""),
        0,
        `a full node must decline a placement, not shed a resident for it ` +
          `(after room-${index}: ${JSON.stringify(ownership())})`,
      );
      assert.equal(
        ownedBy("pressure-loaded"),
        8,
        `the full node must stop exactly at its resident cap ` +
          `(after room-${index}: ${JSON.stringify(ownership())})`,
      );
    }
    const spareDeadline = Date.now() + 20_000;
    while (ownedBy("pressure-spare") < 4 && Date.now() < spareDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    assert.equal(
      ownedBy("pressure-spare"),
      4,
      "the declined placements must land on the spare",
    );
    assert.equal(
      ownership().every((record) => record.epoch === 1),
      true,
      "declined placements are fresh cells, not recycled evictions",
    );

    // Every room reads back through the spare's ingress: eight forwarded to
    // the loaded owner, four served locally.
    for (let index = 0; index < 12; index++) {
      const response = await fetch(
        `http://127.0.0.1:${portSpare}/?name=room-${index}`,
      );
      assert.equal(response.status, 200);
      assert.equal(
        await response.text(),
        `durable-value-${index}`,
        "every room must stay readable across the fleet",
      );
    }

    const diagnosticDeadline = Date.now() + 15_000;
    let diagnosticOutput = "";
    for (;;) {
      const diagnosed = await new Deno.Command(binary, {
        args: [
          "diagnose",
          "--bucket",
          "s3://managed-test",
          "--endpoint",
          origin(bucket.server),
          "--listen",
          "127.0.0.1:0",
        ],
        env: commonEnvironment,
        stdout: "piped",
        stderr: "piped",
      }).output();
      diagnosticOutput = [
        new TextDecoder().decode(diagnosed.stdout),
        new TextDecoder().decode(diagnosed.stderr),
      ].join("\n");
      if (
        diagnosed.success &&
        /ok fleet 2 node lease\(s\) enumerated/.test(diagnosticOutput) &&
        /resident_cells=8/.test(diagnosticOutput) &&
        /resident_cells=4/.test(diagnosticOutput)
      ) {
        break;
      }
      if (Date.now() >= diagnosticDeadline) {
        assert.fail(`fleet load did not become diagnosable:\n${diagnosticOutput}`);
      }
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
    assert.match(diagnosticOutput, /ok peer pressure-loaded /);
    assert.match(diagnosticOutput, /ok peer pressure-spare /);

    const publicAdvertise = await new Deno.Command(binary, {
      args: [
        "diagnose",
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        "127.0.0.1:0",
        "--internal-listen",
        "127.0.0.1:0",
        "--advertise",
        "8.8.8.8:80",
      ],
      env: commonEnvironment,
      stdout: "piped",
      stderr: "piped",
    }).output();
    const publicAdvertiseOutput = [
      new TextDecoder().decode(publicAdvertise.stdout),
      new TextDecoder().decode(publicAdvertise.stderr),
    ].join("\n");
    assert.equal(publicAdvertise.success, false);
    assert.match(publicAdvertiseOutput, /public IP address/);

    const explicitlyUnsafe = await new Deno.Command(binary, {
      args: [
        "diagnose",
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        "127.0.0.1:0",
        "--internal-listen",
        "127.0.0.1:0",
        "--advertise",
        "8.8.8.8:80",
        "--unsafe-public-advertise",
      ],
      env: commonEnvironment,
      stdout: "piped",
      stderr: "piped",
    }).output();
    assert.equal(
      explicitlyUnsafe.success,
      true,
      new TextDecoder().decode(explicitlyUnsafe.stderr),
    );

    const tailscaleOverlay = await new Deno.Command(binary, {
      args: [
        "diagnose",
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        "127.0.0.1:0",
        "--internal-listen",
        "127.0.0.1:0",
        "--advertise",
        "100.64.0.1:80",
      ],
      env: commonEnvironment,
      stdout: "piped",
      stderr: "piped",
    }).output();
    assert.equal(
      tailscaleOverlay.success,
      true,
      new TextDecoder().decode(tailscaleOverlay.stderr),
    );

    bucket.writeText(
      "nodes/expired-diagnostic.json",
      JSON.stringify({
        node: "expired-diagnostic",
        expires_ms: 1,
        addr: "127.0.0.1:9",
        probe_public_key: "00".repeat(32),
        peer_protocol: PEER_PROTOCOL_VERSION,
      }),
    );
    bucket.writeText("nodes/malformed-diagnostic.json", "{not-json");
    bucket.writeText(
      "nodes/public-diagnostic.json",
      JSON.stringify({
        node: "public-diagnostic",
        expires_ms: Date.now() + 60_000,
        addr: "8.8.8.8:80",
        probe_public_key: "00".repeat(32),
        peer_protocol: PEER_PROTOCOL_VERSION,
      }),
    );
    bucket.writeText(
      "nodes/unreachable-diagnostic.json",
      JSON.stringify({
        node: "unreachable-diagnostic",
        expires_ms: Date.now() + 60_000,
        addr: "127.0.0.1:9",
        probe_public_key: "00".repeat(32),
        peer_protocol: PEER_PROTOCOL_VERSION,
      }),
    );
    bucket.writeText(
      "nodes/incompatible-diagnostic.json",
      JSON.stringify({
        node: "incompatible-diagnostic",
        expires_ms: Date.now() + 60_000,
        addr: "127.0.0.1:9",
        probe_public_key: "00".repeat(32),
        peer_protocol: 1,
      }),
    );
    const unhealthyFleet = await new Deno.Command(binary, {
      args: [
        "diagnose",
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        "127.0.0.1:0",
      ],
      env: commonEnvironment,
      stdout: "piped",
      stderr: "piped",
    }).output();
    const unhealthyOutput = [
      new TextDecoder().decode(unhealthyFleet.stdout),
      new TextDecoder().decode(unhealthyFleet.stderr),
    ].join("\n");
    assert.equal(unhealthyFleet.success, false);
    assert.match(unhealthyOutput, /skip peer expired-diagnostic: lease is expired/);
    assert.match(unhealthyOutput, /fail peer malformed-diagnostic:/);
    assert.match(
      unhealthyOutput,
      /fail peer public-diagnostic: unsafe public advertise address/,
    );
    assert.match(
      unhealthyOutput,
      /fail peer unreachable-diagnostic at 127\.0\.0\.1:9: .*connect directly/,
    );
    assert.match(
      unhealthyOutput,
      /fail peer incompatible-diagnostic at 127\.0\.0\.1:9: .*incompatible peer protocol 1/,
    );
    assert.match(unhealthyOutput, /ok peer pressure-loaded /);
    assert.match(unhealthyOutput, /ok peer pressure-spare /);
    assert.match(unhealthyOutput, /ok fleet skipped 1 expired node lease\(s\)/);
    assert.match(unhealthyOutput, /fleet diagnostics failed for 4 peer\(s\)/);

    const explicitExpired = await new Deno.Command(binary, {
      args: [
        "diagnose",
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        "127.0.0.1:0",
        "--peer",
        "expired-diagnostic",
      ],
      env: commonEnvironment,
      stdout: "piped",
      stderr: "piped",
    }).output();
    const explicitExpiredOutput = [
      new TextDecoder().decode(explicitExpired.stdout),
      new TextDecoder().decode(explicitExpired.stderr),
    ].join("\n");
    assert.equal(explicitExpired.success, false);
    assert.match(
      explicitExpiredOutput,
      /fail peer expired-diagnostic: .*lease is expired/,
    );
  } finally {
    await stop(children, [bucket.server], [loadedRuntime, spareRuntime]);
  }
}

// An RSS-latched node refuses admission while it recovers, and the fleet
// routes around it. The latch is driven by a real sample: CELLD_MAX_RSS_MB
// far below the process footprint latches the node at its first sample, so
// this test also proves the platform RSS sampler reports a nonzero figure —
// a sampler that returns 0 never latches and turns pressure shedding off
// silently.
export async function rssLatchedNodeRefusesAdmissionToSpare(): Promise<void> {
  const source = `
    export class TestObject {
      constructor(state) { this.state = state; }
      async fetch(request) {
        if (request.method === "POST") {
          await this.state.storage.put("value", await request.text());
        }
        return new Response(await this.state.storage.get("value") ?? "missing");
      }
    }
    export default {
      fetch(request, env) {
        const name = new URL(request.url).searchParams.get("name") ?? "default";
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
  const latchedRuntime = await Deno.makeTempDir({ prefix: "cells-rss-latched-" });
  const spareRuntime = await Deno.makeTempDir({ prefix: "cells-rss-spare-" });
  const portLatched = availableLoopbackPort();
  let portSpare = availableLoopbackPort();
  while (portSpare === portLatched) portSpare = availableLoopbackPort();
  let internalPortLatched = availableLoopbackPort();
  while ([portLatched, portSpare].includes(internalPortLatched)) {
    internalPortLatched = availableLoopbackPort();
  }
  const children: Deno.ChildProcess[] = [];
  const commonEnvironment = {
    CELLD_TTL_MS: "3000",
    // Bucket posture pinned: this suite asserts pre-fleet-default
    // semantics (idle I/O counts, ack-time C1 reads).
    CELLD_DURABILITY: "bucket",
    CELLD_IDLE_EVICT_S: "3600",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
    AWS_ACCESS_KEY_ID: "standalone-access",
    AWS_SECRET_ACCESS_KEY: "standalone-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
    RUST_LOG: "error",
  };
  const startNode = (
    port: number,
    runtime: string,
    node: string,
    rssCapMb?: number,
    internalPort?: number,
  ) =>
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
        ...commonEnvironment,
        TMPDIR: runtime,
        CELLD_NODE: node,
        ...(rssCapMb === undefined ? {} : { CELLD_MAX_RSS_MB: String(rssCapMb) }),
        ...(internalPort === undefined ? {} : { CELLD_INTERNAL_ADDR: `127.0.0.1:${internalPort}` }),
      },
      stdout: "null",
      stderr: "inherit",
    }).spawn();

  const ownership = () =>
    bucket.keys()
      .filter((key) => key.startsWith("cells/") && key.endsWith("/own.json"))
      .map((key) =>
        JSON.parse(bucket.readText(key) ?? "{}") as {
          node: string;
          epoch: number;
        }
      );
  const ownedBy = (node: string) => ownership().filter((record) => record.node === node).length;

  try {
    // A 16 MB ceiling is far below any real celld footprint, so the first
    // load sample latches the node.
    const latched = startNode(
      portLatched,
      latchedRuntime,
      "rss-latched",
      16,
      internalPortLatched,
    );
    const spare = startNode(portSpare, spareRuntime, "rss-spare");
    children.push(latched, spare);

    const latchDeadline = Date.now() + 20_000;
    for (;;) {
      try {
        const state = await (await fetch(
          `http://127.0.0.1:${internalPortLatched}/state`,
          { signal: AbortSignal.timeout(2_000) },
        )).json() as { shedding: unknown };
        if (state.shedding !== null) break;
      } catch {
        // The node is still starting.
      }
      assert.ok(
        Date.now() < latchDeadline,
        "the RSS sample must latch the node (a zero sampler never does)",
      );
      await new Promise((resolve) => setTimeout(resolve, 250));
    }

    // Writes through the latched node's own ingress must succeed by landing
    // every cell on the spare: a latched node keeps serving as ingress and
    // declines admission, rather than wedging its clients.
    for (let index = 0; index < 4; index++) {
      const value = `latched-value-${index}`;
      const deadline = Date.now() + 20_000;
      for (;;) {
        try {
          const response = await fetch(
            `http://127.0.0.1:${portLatched}/?name=room-${index}`,
            {
              method: "POST",
              body: value,
              signal: AbortSignal.timeout(2_000),
            },
          );
          assert.equal(response.status, 200);
          assert.equal(await response.text(), value);
          break;
        } catch (error) {
          if (Date.now() >= deadline) throw error;
          await new Promise((resolve) => setTimeout(resolve, 100));
        }
      }
    }

    const settleDeadline = Date.now() + 20_000;
    while (ownedBy("rss-spare") < 4 && Date.now() < settleDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    assert.equal(
      ownedBy("rss-spare"),
      4,
      `every placement must land on the spare ` +
        `(ownership: ${JSON.stringify(ownership())})`,
    );
    assert.equal(
      ownedBy("rss-latched"),
      0,
      "a latched node must not admit a new cell",
    );
    assert.equal(ownedBy(""), 0, "no cell may be published unowned");

    // The rooms stay readable through the latched ingress.
    for (let index = 0; index < 4; index++) {
      const response = await fetch(
        `http://127.0.0.1:${portLatched}/?name=room-${index}`,
      );
      assert.equal(response.status, 200);
      assert.equal(await response.text(), `latched-value-${index}`);
    }
  } finally {
    await stop(children, [bucket.server], [latchedRuntime, spareRuntime]);
  }
}

export async function transientCapacityWaitsForPressureShedding(): Promise<void> {
  const source = `
    export class TestObject {
      constructor(state) { this.state = state; }
      async fetch(request) {
        const url = new URL(request.url);
        const name = url.searchParams.get("name") ?? "missing";
        if (url.searchParams.has("pin")) {
          await this.state.storage.setAlarm(Date.now() + 600_000);
        }
        if (url.searchParams.has("unpin")) {
          await this.state.storage.deleteAlarm();
        }
        await this.state.storage.put("value", name);
        // An in-flight request is the only thing that holds a cell resident
        // unconditionally: shed_candidate skips any active cell, whatever the
        // node's pressure state.
        if (url.searchParams.has("hold")) {
          await new Promise((resolve) =>
            setTimeout(resolve, Number(url.searchParams.get("hold")))
          );
        }
        return new Response(name);
      }
    }
    export default {
      fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/health") return new Response("ready");
        const name = url.searchParams.get("name") ?? "missing";
        if (url.pathname === "/scope") {
          return new Response("TestObject:" + env.OBJECT.idFromName(name).toString());
        }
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
    replicaListDelayMs: 100,
  });
  const runtime = await Deno.makeTempDir({
    prefix: "cells-transient-capacity-",
  });
  const ingressRuntime = await Deno.makeTempDir({
    prefix: "cells-transient-capacity-ingress-",
  });
  const port = availableLoopbackPort();
  let ingressPort = availableLoopbackPort();
  while (ingressPort === port) ingressPort = availableLoopbackPort();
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
      CELLD_NODE: "transient-capacity",
      CELLD_ACTIVATIONS: "8",
      CELLD_TTL_MS: "3000",
      // Bucket posture pinned: this suite asserts pre-fleet-default
      // semantics (idle I/O counts, ack-time C1 reads).
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "3600",
      CELLD_MAX_RESIDENT_CELLS: "8",
      CELLD_EVICTIONS: "4",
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
  const children = [child];

  try {
    await waitForBody(port, "ready", "/health");
    const residentNames = Array.from(
      { length: 8 },
      (_, index) => `resident-room-${index}`,
    );
    for (const name of residentNames) {
      const response = await fetch(
        `http://127.0.0.1:${port}/?name=${encodeURIComponent(name)}&pin=1`,
      );
      assert.equal(response.status, 200, await response.text());
    }
    const replicaDeadline = Date.now() + 15_000;
    while (
      bucket.keys().filter((key) => key.includes("/ltx/")).length < residentNames.length &&
      Date.now() < replicaDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    assert.ok(
      bucket.keys().filter((key) => key.includes("/ltx/")).length >= residentNames.length,
      `the pinned residents must be restorable before the admission wait begins: ${
        bucket.keys().join(",")
      }`,
    );

    const names = Array.from(
      { length: 4 },
      (_, index) => `waiting-room-${index}`,
    );
    let completed = 0;
    const pending = names.map(async (name) => {
      try {
        const response = await fetch(
          `http://127.0.0.1:${port}/?name=${encodeURIComponent(name)}`,
          { signal: AbortSignal.timeout(30_000) },
        );
        return { status: response.status, body: await response.text() };
      } finally {
        completed++;
      }
    });
    // The pending requests have already observed the hard watermark. Make
    // the resident cache evictable without asking the clients to retry.
    await new Promise((resolve) => setTimeout(resolve, 250));
    assert.equal(
      completed,
      0,
      "foreground admissions must remain pending at transient capacity",
    );
    await Promise.all(residentNames.map(async (name) => {
      const response = await fetch(
        `http://127.0.0.1:${port}/?name=${encodeURIComponent(name)}&unpin=1`,
      );
      assert.equal(response.status, 200, await response.text());
    }));
    const results = await Promise.all(pending);
    assert.deepEqual(
      results,
      names.map((body) => ({ status: 200, body })),
      "evictable transient saturation must wait for shedding rather than become HTTP 500",
    );

    // Synthesize activation debt: a live local ownership record whose cell is
    // not resident. A remote foreground caller must wait on that real owner.
    // Treating the cell as a new admission would capacity-forward it to the
    // ingress, return two stale routes, and surface "owner unreachable" even
    // though both nodes are live.
    const debtName = "remote-owned-waiting";
    const debtScope = await (await fetch(
      `http://127.0.0.1:${port}/scope?name=${debtName}`,
    )).text();
    bucket.writeText(
      `cells/${debtScope}/own.json`,
      JSON.stringify({ node: "transient-capacity", epoch: 1 }),
    );
    const ingress = new Deno.Command(binary, {
      args: [
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        `127.0.0.1:${ingressPort}`,
      ],
      env: {
        TMPDIR: ingressRuntime,
        CELLD_NODE: "transient-capacity-ingress",
        CELLD_ACTIVATIONS: "4",
        CELLD_TTL_MS: "3000",
        // Bucket posture pinned: this suite asserts pre-fleet-default
        // semantics (idle I/O counts, ack-time C1 reads).
        CELLD_DURABILITY: "bucket",
        CELLD_IDLE_EVICT_S: "3600",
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
    children.push(ingress);
    await waitForBody(ingressPort, "ready", "/health");

    // Fill the owner to its ceiling and keep it there. An alarm will not do
    // it: reaching resident_high latches pressure, a latched node walks down
    // to resident_low, and shed_candidate takes any resident cell whose alarm
    // is already covered -- so filling the node is what frees the room the
    // next request was supposed to have to wait for. A cell with a request in
    // flight is never a candidate, whatever the pressure state, so these
    // eight hold every slot until they answer.
    const heldFor = 3_000;
    const held = residentNames.map(async (name) => {
      const response = await fetch(
        `http://127.0.0.1:${port}/?name=${encodeURIComponent(name)}&hold=${heldFor}`,
        { signal: AbortSignal.timeout(30_000) },
      );
      assert.equal(response.status, 200, await response.text());
    });
    // Let all eight reach the owner and become resident before asking for a
    // ninth; until they do, the node has room for honest reasons.
    await new Promise((resolve) => setTimeout(resolve, 1_500));

    // The guarded failure mode is an EARLY ERROR: a stale capacity-forward
    // answering "owner unreachable" while both nodes are live. Success may
    // now arrive fast — the #73 restore-plan change made an eviction's
    // durability proof one concurrent listing round instead of one listing
    // per level, so the owner can shed an idle resident and admit the
    // debt cell in well under the 250 ms this block once waited — so the
    // teeth are on WHAT comes back, never on how long it stays pending.
    const remotePending = (async () => {
      const response = await fetch(
        `http://127.0.0.1:${ingressPort}/?name=${debtName}`,
        { signal: AbortSignal.timeout(30_000) },
      );
      return { status: response.status, body: await response.text() };
    })();
    // The holds answer, the cells go idle, and only then can the owner shed
    // one to make room. Nothing else releases the request.
    await Promise.all(held);
    assert.deepEqual(
      await remotePending,
      { status: 200, body: debtName },
      "the live owner must activate its own debt after pressure shedding",
    );
  } finally {
    await stop(children, [bucket.server], [runtime, ingressRuntime]);
  }
}

export async function pressureSheddingCanRemainOwnerSticky(): Promise<void> {
  const source = `
    export class TestObject {
      constructor(state) { this.state = state; }
      async fetch(request) {
        if (request.method === "POST") {
          await this.state.storage.put("value", await request.text());
        }
        return new Response(await this.state.storage.get("value") ?? "missing");
      }
    }
    export default {
      fetch(request, env) {
        const url = new URL(request.url);
        const name = url.searchParams.get("name") ?? "default";
        if (url.pathname === "/scope") {
          return new Response("TestObject:" + env.OBJECT.idFromName(name).toString());
        }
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
    replicaListDelayMs: 250,
  });
  const runtime = await Deno.makeTempDir({ prefix: "cells-pressure-sticky-" });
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
      CELLD_NODE: "pressure-sticky",
      CELLD_ACTIVATIONS: "4",
      CELLD_TTL_MS: "3000",
      // Bucket posture pinned: this suite asserts pre-fleet-default
      // semantics (idle I/O counts, ack-time C1 reads).
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "3600",
      CELLD_MAX_RESIDENT_CELLS: "8",
      CELLD_EVICTIONS: "4",
      CELLD_PRESSURE_OWNERSHIP: "sticky",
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

  const databaseCount = async (): Promise<number> => {
    let count = 0;
    const visit = async (directory: string): Promise<void> => {
      for await (const entry of Deno.readDir(directory)) {
        const path = `${directory}/${entry.name}`;
        if (entry.isDirectory) await visit(path);
        else if (entry.name === "db.sqlite") count++;
      }
    };
    await visit(runtime);
    return count;
  };

  const evictionCacheScopes = async (): Promise<Set<string>> => {
    const scopes = new Set<string>();
    const visit = async (directory: string): Promise<void> => {
      for await (const entry of Deno.readDir(directory)) {
        const path = `${directory}/${entry.name}`;
        if (entry.isDirectory) await visit(path);
        else if (entry.name === "db.evicted") {
          const scope = path.split("/").find((part) => part.startsWith("TestObject:"));
          assert.ok(scope, `eviction snapshot has no cell scope: ${path}`);
          scopes.add(scope);
        }
      }
    };
    await visit(runtime);
    return scopes;
  };
  const replicaReadCount = (scope: string): number =>
    bucket.requests.filter((request) => {
      if (request.method !== "GET") return false;
      const prefix = new URLSearchParams(request.search ?? "").get("prefix") ?? "";
      const pathname = decodeURIComponent(request.pathname);
      const replicaPrefix = `cells/${scope}/ltx/`;
      return pathname.includes(`/${replicaPrefix}`) || prefix.includes(replicaPrefix);
    }).length;

  try {
    for (let index = 0; index < 12; index++) {
      const value = `sticky-value-${index}`;
      const deadline = Date.now() + 20_000;
      for (;;) {
        try {
          const response = await fetch(
            `http://127.0.0.1:${port}/?name=room-${index}`,
            { method: "POST", body: value, signal: AbortSignal.timeout(2_000) },
          );
          const body = await response.text();
          if (response.status !== 200) {
            throw new Error(`seed room-${index} returned ${response.status}: ${body}`);
          }
          assert.equal(body, value);
          break;
        } catch (error) {
          if (Date.now() >= deadline) throw error;
          await new Promise((resolve) => setTimeout(resolve, 100));
        }
      }
    }

    // Twelve cells on an eight-cell cap: each admission past the cap demand-
    // sheds the LRU resident, and sticky ownership hibernates it to the
    // node-local disk cache instead of releasing it. Residency settles at
    // the cap — the cap is a hard ceiling, never a pressure trigger that
    // walks the node below it.
    const hibernationDeadline = Date.now() + 30_000;
    while (
      Date.now() < hibernationDeadline &&
      ((await databaseCount()) !== 8 || (await evictionCacheScopes()).size < 4)
    ) {
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
    assert.equal(
      await databaseCount(),
      8,
      "a node filled past its cap must settle exactly at the cap",
    );
    const cachedScopes = await evictionCacheScopes();
    assert.equal(
      cachedScopes.size,
      4,
      "sticky demand shedding must retain displaced state in the disk cache",
    );
    // Sequential admissions nominate one victim each, so their replica
    // safety proofs never overlap. A single proof now lists every
    // compaction level concurrently (the #73 restore-plan change), so the
    // observable is DISTINCT CELLS with listings in flight: two cells at
    // once means a single waiter shed more than one victim — the
    // shed-per-trigger defect the DST pins as
    // a_parked_waiter_sheds_one_victim_not_one_per_trigger.
    assert.equal(
      bucket.maxConcurrentReplicaListCells(),
      1,
      "one waiter must cost one eviction, so proofs never overlap",
    );

    const ownershipBeforeRestore = bucket.keys()
      .filter((key) => key.startsWith("cells/") && key.endsWith("/own.json"))
      .map((key) => JSON.parse(bucket.readText(key) ?? "{}"));
    assert.equal(ownershipBeforeRestore.length, 12);
    assert.equal(
      ownershipBeforeRestore.every((record) =>
        record.node === "pressure-sticky" && record.epoch === 1
      ),
      true,
      "residency eviction must not become distributed ownership churn",
    );

    // Resolve names without dispatching to an actor, then wake an exact cache
    // miss. Background replica verification for other resident cells can run
    // concurrently, so the assertion is scoped to this hibernated cell.
    let cachedRoom: { index: number; scope: string } | undefined;
    for (let index = 0; index < 12 && !cachedRoom; index++) {
      const scope = await (await fetch(
        `http://127.0.0.1:${port}/scope?name=room-${index}`,
      )).text();
      if (cachedScopes.has(scope)) cachedRoom = { index, scope };
    }
    assert.ok(cachedRoom, "fixture must identify a sticky disk-cache miss");
    const replicaRequestsBefore = replicaReadCount(cachedRoom.scope);
    const response = await fetch(
      `http://127.0.0.1:${port}/?name=room-${cachedRoom.index}`,
      { signal: AbortSignal.timeout(5_000) },
    );
    assert.equal(response.status, 200);
    assert.equal(await response.text(), `sticky-value-${cachedRoom.index}`);
    // The wake consumed its snapshot and displaced another resident onto
    // disk, so the cache holds four scopes with one swapped out — and the
    // woken cell's scope is no longer among them.
    const scopesAfterWake = await evictionCacheScopes();
    assert.equal(
      scopesAfterWake.has(cachedRoom.scope),
      false,
      "a sticky disk-cache wake must consume its local snapshot",
    );
    assert.equal(
      replicaReadCount(cachedRoom.scope),
      replicaRequestsBefore,
      "same-node sticky cache wake must not touch the replica store",
    );
    const cachedOwner = JSON.parse(
      bucket.readText(`cells/${cachedRoom.scope}/own.json`) ?? "{}",
    );
    assert.deepEqual(
      cachedOwner,
      { node: "pressure-sticky", epoch: 2 },
      "a sticky disk-cache wake must fence its new writer generation",
    );

    // Twelve concurrent activations on an eight-cell cap: the overflow must
    // wait for demand shedding instead of leaking transient capacity as
    // HTTP 500.
    await Promise.all(
      Array.from({ length: 12 }, async (_, index) => {
        const response = await fetch(
          `http://127.0.0.1:${port}/?name=room-${index}`,
          { signal: AbortSignal.timeout(30_000) },
        );
        const body = await response.text();
        assert.equal(response.status, 200, body);
        assert.equal(body, `sticky-value-${index}`);
      }),
    );
    const ownershipAfterRestore = bucket.keys()
      .filter((key) => key.startsWith("cells/") && key.endsWith("/own.json"))
      .map((key) => JSON.parse(bucket.readText(key) ?? "{}"));
    assert.equal(
      ownershipAfterRestore.every((record) =>
        record.node === "pressure-sticky" &&
        Number.isSafeInteger(record.epoch) &&
        record.epoch >= 1
      ),
      true,
      "sticky restores must keep ownership on this node",
    );
    assert.equal(
      ownershipAfterRestore.some((record) => record.epoch > 1),
      true,
      "a restored writer generation must advance its fenced owner epoch",
    );
  } finally {
    await stop([child], [bucket.server], [runtime]);
  }
}

/// The black-box regression for disconnect cancellation
/// ([[engine/fleet-cold-activation-r2-storm]]): block activation with a
/// pinned resident, disconnect a queued cold request, then prove the
/// abandoned cell never claims, restores, starts, or displaces another
/// cell -- and that a live request for it afterwards still works.
export async function abandonedCapacityWaitIsCancelledNotRetained(): Promise<void> {
  const source = `
    export class TestObject {
      constructor(state) { this.state = state; }
      fetch(request) {
        if (request.headers.get("Upgrade")?.toLowerCase() === "websocket") {
          const pair = new WebSocketPair();
          // A plain accept keeps the pin non-hibernatable, so the resident
          // holds the node's only slot for the whole test.
          pair[0].accept();
          return new Response(null, { status: 101, webSocket: pair[1] });
        }
        return new Response("served");
      }
    }
    export default {
      fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/health") return new Response("cap-cancel-ready");
        const name = url.searchParams.get("name") ?? "missing";
        return env.OBJECT.getByName(name).fetch(new Request(
          "http://object/?name=" + encodeURIComponent(name),
          request,
        ));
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
  const runtime = await Deno.makeTempDir({ prefix: "cap-cancel-runtime-" });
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
      TMPDIR: runtime,
      CELLD_NODE: "cap-cancel-node",
      CELLD_INTERNAL_ADDR: `127.0.0.1:${internalPort}`,
      CELLD_TTL_MS: "10000",
      // Bucket posture pinned: this suite asserts pre-fleet-default
      // semantics (idle I/O counts, ack-time C1 reads).
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "3600",
      CELLD_MAX_RESIDENT_CELLS: "1",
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
  const abandonedScope = "TestObject:cap-cancel-abandoned";
  const settle = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
  let pin: WebSocket | undefined;
  try {
    await waitForBody(port, "cap-cancel-ready", "/health");
    pin = new WebSocket(`ws://127.0.0.1:${port}/?name=cap-cancel-pin`);
    await new Promise<void>((resolve, reject) => {
      pin!.onopen = () => resolve();
      pin!.onerror = () => reject(new Error("pin websocket failed"));
    });

    // A cold request queues behind the pinned resident, then its client
    // disconnects while the route is still resolving.
    const controller = new AbortController();
    const abandoned = fetch(
      `http://127.0.0.1:${internalPort}/do/cap-cancel-abandoned`,
      { signal: controller.signal },
    ).then((response) => response.text(), () => "aborted");
    await settle(400);
    controller.abort();
    assert.equal(await abandoned, "aborted");

    // The abandoned cell must never claim, restore, start, or publish.
    await settle(1500);
    assert.deepEqual(
      bucket.keys().filter((key) => key.startsWith(`cells/${abandonedScope}/`)),
      [],
      "an abandoned capacity wait must write nothing for its cell",
    );

    // Freeing the slot must not resurrect it: with the pin closed the cell
    // is evictable, and a retained waiter would displace it now.
    pin.close();
    pin = undefined;
    await settle(800);
    assert.equal(
      bucket.keys().some((key) => key.startsWith(`cells/${abandonedScope}/`)),
      false,
      "freed capacity must not activate a request whose caller is gone",
    );
    const state = JSON.parse(
      await (await fetch(`http://127.0.0.1:${internalPort}/state`)).text(),
    );
    assert.equal(
      state.residents.includes(abandonedScope),
      false,
      "the abandoned cell must not become resident",
    );

    // A live request afterwards still activates the cell normally.
    const revived = await fetch(
      `http://127.0.0.1:${internalPort}/do/cap-cancel-abandoned`,
    );
    assert.equal(revived.status, 200);
    assert.equal(await revived.text(), "served");
    assert.equal(
      bucket.keys().includes(`cells/${abandonedScope}/own.json`),
      true,
      "a live request after the cancellation claims the cell normally",
    );
  } finally {
    pin?.close();
    await stop([child], [bucket.server], [runtime]);
  }
}
