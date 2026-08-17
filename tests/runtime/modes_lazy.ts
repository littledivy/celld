// Lazy lease authority and the SQLite explorer: what an idle node stops
// writing, what an active one still fences on, and what a hibernated
// replica can still be read for. Extracted verbatim from runtime_modes.ts.
import assert from "node:assert/strict";
import {
  availableLoopbackPort,
  binary,
  installationStorageConfig,
  listeningDemoPorts,
  localServer,
  managedBucket,
  type ManagedStorageOrigin,
  origin,
  type RecordedRequest,
  stop,
  waitForBody,
  waitForExit,
  waitForNewDemoPort,
} from "./modes_shared.ts";

export async function lazyShadowOnlyObservesRelease(): Promise<void> {
  const responseBody = `lazy-shadow-${crypto.randomUUID()}`;
  const source = `
    export class TestObject {
      fetch() { return new Response(${JSON.stringify(responseBody)}); }
    }
    export default {
      fetch(request, env) {
        return env.OBJECT.getByName("shadow").fetch(request);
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
  const presenceMessages: Array<Record<string, unknown>> = [];
  const control = localServer((request) => {
    const pathname = new URL(request.url).pathname;
    assert.equal(
      request.headers.get("Authorization"),
      "Bearer installation-secret",
    );
    if (
      pathname === "/api/agent/presence" &&
      request.headers.get("Upgrade")?.toLowerCase() === "websocket"
    ) {
      const { socket, response } = Deno.upgradeWebSocket(request);
      socket.onmessage = (event) => {
        if (typeof event.data === "string") {
          presenceMessages.push(JSON.parse(event.data));
        }
      };
      return response;
    }
    if (
      pathname === "/api/agent/commands/next" &&
      request.method === "POST"
    ) {
      return new Response(null, { status: 204 });
    }
    return Response.json({ error: "not_found" }, { status: 404 });
  });
  const configDirectory = await Deno.makeTempDir({
    prefix: "cells-lazy-shadow-config-",
  });
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "cells-lazy-shadow-runtime-",
  });
  await Deno.writeTextFile(
    `${configDirectory}/cloud.json`,
    JSON.stringify({
      version: 1,
      installation_id: "inst_lazy_shadow",
      installation_token: "installation-secret",
      fleet_id: "fleet-lazy-shadow",
      environment_id: "environment-lazy-shadow",
      control_url: origin(control),
      environment: "prod",
      script_name: "hello",
      storage: {
        bucket: "managed-test",
        endpoint: origin(bucket.server),
        region: "auto",
        access_key_id: "managed-access",
        secret_access_key: "managed-secret",
      },
    }),
  );
  const existingPorts = await listeningDemoPorts();
  const child = new Deno.Command(binary, {
    args: ["--control-plane"],
    env: {
      CELLD_CONFIG_DIR: configDirectory,
      TMPDIR: runtimeDirectory,
      CELLD_TTL_MS: "1000",
      // Bucket posture pinned: this suite asserts pre-fleet-default
      // semantics (idle I/O counts, ack-time C1 reads).
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "1",
      CELLD_LEASE_LINGER_MS: "0",
      CELLD_LAZY_NODE_LEASE: "shadow",
      CELLD_PRESENCE_HEARTBEAT_MS: "100",
      CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "info",
    },
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  const logs = Promise.all([
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
  ]).then((parts) => parts.join("\n"));
  try {
    const port = await waitForNewDemoPort(existingPorts);
    const nodeLeaseWrites = () =>
      bucket.requests.filter((request) =>
        request.method === "PUT" && request.pathname.includes("/nodes/")
      ).length;
    const idleWrites = nodeLeaseWrites();
    await new Promise((resolve) => setTimeout(resolve, 2_000));
    assert.ok(
      nodeLeaseWrites() > idleWrites,
      "shadow mode must retain the continuous authoritative lease while idle",
    );

    const response = await fetch(`http://127.0.0.1:${port}/`);
    assert.equal(await response.text(), responseBody);
    const activeWrites = nodeLeaseWrites();
    await new Promise((resolve) => setTimeout(resolve, 7_000));
    assert.ok(
      nodeLeaseWrites() > activeWrites,
      "shadow release proposals must never stop authoritative renewal",
    );

    child.kill("SIGTERM");
    await child.status;
    const logText = await logs;
    assert.equal(
      [...logText.matchAll(/node_lease_shadow_release/g)].length,
      2,
      "shadow mode must emit one idle release proposal per active lifecycle",
    );
    assert.doesNotMatch(
      logText,
      /node_lease_released/,
      "shadow mode must never execute its proposed release",
    );
    const decisions = new Map<number, Record<string, unknown>>();
    let dropped = 0;
    for (const message of presenceMessages) {
      const shadow = message.lazy_lease_shadow as
        | { dropped?: unknown; decisions?: unknown }
        | undefined;
      if (!shadow) continue;
      dropped = Math.max(dropped, Number(shadow.dropped ?? 0));
      if (!Array.isArray(shadow.decisions)) continue;
      for (const decision of shadow.decisions) {
        if (
          decision && typeof decision === "object" &&
          Number.isSafeInteger((decision as Record<string, unknown>).sequence)
        ) {
          decisions.set(
            Number((decision as Record<string, unknown>).sequence),
            decision as Record<string, unknown>,
          );
        }
      }
    }
    assert.equal(dropped, 0);
    assert.equal(decisions.size, 2);
    assert.deepEqual([...decisions.keys()], [1, 2]);
    for (const decision of decisions.values()) {
      assert.equal(
        (decision.snapshot as Record<string, unknown>).mode,
        "shadow",
      );
      assert.equal(
        (decision.snapshot as Record<string, unknown>).active_cells,
        0,
      );
      assert.equal(
        (decision.expected as Record<string, unknown>).shadow_release,
        true,
      );
      assert.match(
        String(
          (decision.expected as Record<string, unknown>).authority_action,
        ),
        /^(hold|renew)$/,
      );
    }
  } finally {
    await stop(
      [child],
      [control, bucket.server],
      [configDirectory, runtimeDirectory],
    );
  }
}

export async function sqliteExplorerReadsHibernatedReplica(): Promise<void> {
  const source = `
    export class TestObject {
      constructor(state) { this.storage = state.storage; }
      fetch() {
        this.storage.sql.exec(
          "CREATE TABLE IF NOT EXISTS notes (id INTEGER PRIMARY KEY, body TEXT NOT NULL)"
        );
        this.storage.sql.exec(
          "INSERT OR REPLACE INTO notes (id, body) VALUES (1, 'hello from hibernation')"
        );
        return new Response("stored");
      }
    }
    export default {
      fetch(request, env) {
        return env.OBJECT.getByName("explorer").fetch(request);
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
  let presenceSocket: WebSocket | null = null;
  const presenceMessages: Array<Record<string, unknown>> = [];
  const control = localServer((request) => {
    const pathname = new URL(request.url).pathname;
    if (
      pathname === "/api/agent/presence" &&
      request.headers.get("Upgrade")?.toLowerCase() === "websocket"
    ) {
      assert.match(
        request.headers.get("X-Cells-Capabilities") ?? "",
        /sqlite-explorer-v2/,
      );
      const { socket, response } = Deno.upgradeWebSocket(request);
      socket.onopen = () => presenceSocket = socket;
      socket.onmessage = (event) => {
        if (typeof event.data === "string") {
          presenceMessages.push(JSON.parse(event.data));
        }
      };
      return response;
    }
    if (
      pathname === "/api/agent/commands/next" &&
      request.method === "POST"
    ) {
      return new Response(null, { status: 204 });
    }
    return Response.json({ error: "not_found" }, { status: 404 });
  });
  const configDirectory = await Deno.makeTempDir({
    prefix: "cells-explorer-config-",
  });
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "cells-explorer-runtime-",
  });
  await Deno.writeTextFile(
    `${configDirectory}/cloud.json`,
    JSON.stringify({
      version: 1,
      installation_id: "inst_sqlite_explorer",
      installation_token: "installation-secret",
      fleet_id: "fleet-sqlite-explorer",
      environment_id: "environment-sqlite-explorer",
      control_url: origin(control),
      environment: "prod",
      script_name: "hello",
      storage: {
        bucket: "managed-test",
        endpoint: origin(bucket.server),
        region: "auto",
        access_key_id: "managed-access",
        secret_access_key: "managed-secret",
      },
    }),
  );
  const existingPorts = await listeningDemoPorts();
  const child = new Deno.Command(binary, {
    args: ["--control-plane"],
    env: {
      CELLD_CONFIG_DIR: configDirectory,
      TMPDIR: runtimeDirectory,
      CELLD_TTL_MS: "1000",
      // Bucket posture pinned: this suite asserts pre-fleet-default
      // semantics (idle I/O counts, ack-time C1 reads).
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "1",
      CELLD_PRESENCE_HEARTBEAT_MS: "100",
      CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  const responseFor = async (requestId: string): Promise<Record<string, unknown>> => {
    const deadline = Date.now() + 15_000;
    while (Date.now() < deadline) {
      const response = presenceMessages.find((message) =>
        message.type === "explorer_response" &&
        message.request_id === requestId
      );
      if (response) return response;
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    throw new Error(`explorer response ${requestId} did not arrive`);
  };
  try {
    const port = await waitForNewDemoPort(existingPorts);
    assert.equal(await (await fetch(`http://127.0.0.1:${port}/`)).text(), "stored");
    const residencyDeadline = Date.now() + 5_000;
    while (
      !presenceMessages.some((message) => message.owned_cells === 1) &&
      Date.now() < residencyDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    assert.ok(
      presenceMessages.some((message) => message.owned_cells === 1),
      "the fixture cell must first become resident",
    );
    const residentPresence = presenceMessages.findLast((message) =>
      message.owned_cells === 1 && Array.isArray(message.cells)
    );
    const residentCell = (residentPresence?.cells as Array<{ id: string }> | undefined)?.[0]?.id;
    assert.match(residentCell ?? "", /^TestObject:[0-9a-f]{64}$/);
    const explorerSocket = presenceSocket as WebSocket | null;
    assert.ok(explorerSocket, "celld must keep its outbound control socket connected");
    explorerSocket.send(JSON.stringify({
      type: "explorer_request",
      request_id: "inspect-active",
      operation: "inspect_cell",
      cell_id: residentCell,
      table: "notes",
    }));
    const activeInspection = await responseFor("inspect-active");
    assert.equal(activeInspection.ok, true, JSON.stringify(activeInspection));
    assert.equal(
      (activeInspection.result as { source?: string }).source,
      "active",
      "resident cells must be inspected from an owning-node snapshot",
    );
    const residentMessage = presenceMessages.findLastIndex((message) => message.owned_cells === 1);
    const hibernationDeadline = Date.now() + 15_000;
    while (
      !presenceMessages.slice(residentMessage + 1).some((message) => message.owned_cells === 0) &&
      Date.now() < hibernationDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    assert.ok(
      presenceMessages.slice(residentMessage + 1).some((message) => message.owned_cells === 0),
      "the fixture cell must hibernate before inspection",
    );
    // Hibernation's last replica upload lands on the replication process's
    // schedule, not this test's. Sampling the baseline while one is still in
    // flight books it against the inspection that follows, which is how this
    // assertion failed most runs while inspection stayed read-only. Let the
    // count stop moving first, then take the baseline.
    const cellWrites = () =>
      bucket.requests.filter((request) =>
        request.method === "PUT" && request.pathname.includes("/cells/")
      ).length;
    const quiesceDeadline = Date.now() + 15_000;
    let writesBeforeInspection = cellWrites();
    for (;;) {
      await new Promise((resolve) => setTimeout(resolve, 500));
      const settled = cellWrites();
      if (settled === writesBeforeInspection || Date.now() >= quiesceDeadline) {
        writesBeforeInspection = settled;
        break;
      }
      writesBeforeInspection = settled;
    }
    explorerSocket.send(JSON.stringify({
      type: "explorer_request",
      request_id: "list-hibernated",
      operation: "list_cells",
      cursor: null,
    }));
    const list = await responseFor("list-hibernated");
    assert.equal(list.ok, true, JSON.stringify(list));
    const cells = (list.result as { cells: string[] }).cells;
    assert.equal(cells.length, 1);
    assert.match(cells[0], /^TestObject:[0-9a-f]{64}$/);

    explorerSocket.send(JSON.stringify({
      type: "explorer_request",
      request_id: "inspect-hibernated",
      operation: "inspect_cell",
      cell_id: cells[0],
      table: "notes",
    }));
    const inspected = await responseFor("inspect-hibernated");
    assert.equal(inspected.ok, true, JSON.stringify(inspected));
    const result = inspected.result as {
      epoch: number;
      source: string;
      tables: Array<{ name: string; sql: string }>;
      preview: {
        table: string;
        columns: string[];
        rows: Array<Array<{ type: string; value: string }>>;
      };
    };
    assert.equal(result.epoch, 1);
    assert.equal(result.source, "replicated");
    assert.match(
      result.tables.find((table) => table.name === "notes")?.sql ?? "",
      /CREATE TABLE notes/,
    );
    assert.deepEqual(result.preview.columns, ["id", "body"]);
    assert.deepEqual(
      result.preview.rows[0].map((value) => value.value),
      ["1", "hello from hibernation"],
    );
    assert.equal(
      bucket.requests.filter((request) =>
        request.method === "PUT" && request.pathname.includes("/cells/")
      ).length,
      writesBeforeInspection,
      "inspection must not write to the fleet bucket",
    );
    const postInspectionDeadline = Date.now() + 2_000;
    while (Date.now() < postInspectionDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    assert.equal(
      [...presenceMessages].reverse().find((message) => typeof message.owned_cells === "number")
        ?.owned_cells,
      0,
      "inspection must not reactivate application code",
    );
  } finally {
    await stop(
      [child],
      [control, bucket.server],
      [configDirectory, runtimeDirectory],
    );
  }
}

export async function lazyIdleNodeStopsAuthoritativeLeaseWrites(): Promise<void> {
  const responseBody = `lazy-cell-${crypto.randomUUID()}`;
  const source = `
    export class TestObject {
      constructor(state) {
        this.state = state;
        this.storage = state.storage;
      }
      async fetch(request) {
        const url = new URL(request.url);
        if (url.pathname === "/slow") {
          await scheduler.wait(5500);
          return new Response("slow-complete");
        }
        if (url.pathname === "/arm") {
          await this.storage.put("alarm-fired", 0);
          await this.storage.setAlarm(Date.now() + 5500);
          return new Response("armed");
        }
        if (url.pathname === "/alarm-status") {
          return new Response(String(await this.storage.get("alarm-fired") ?? 0));
        }
        if (url.pathname === "/ws") {
          const pair = new WebSocketPair();
          this.state.acceptWebSocket(pair[0], ["lazy-pin"]);
          return new Response(null, { status: 101, webSocket: pair[1] });
        }
        const value = (await this.storage.get("value") ?? 0) + 1;
        await this.storage.put("value", value);
        return new Response(String(value));
      }
      async alarm() {
        await this.storage.put("alarm-fired", 1);
      }
      webSocketMessage(socket, message) {
        socket.send("echo:" + message);
      }
    }
    export default {
      fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/health") {
          return new Response(${JSON.stringify(responseBody)});
        }
        const name = url.searchParams.get("name") ?? "demo";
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
  const controlRequests: RecordedRequest[] = [];
  const control = localServer((request) => {
    controlRequests.push({
      method: request.method,
      pathname: new URL(request.url).pathname,
    });
    return new Response(null, { status: 503 });
  });
  const configDirectory = await Deno.makeTempDir({ prefix: "cells-lazy-mode-" });
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "cells-lazy-runtime-" });
  await Deno.writeTextFile(
    `${configDirectory}/cloud.json`,
    JSON.stringify({
      version: 1,
      installation_id: "inst_lazy_integration",
      installation_token: "installation-secret",
      fleet_id: "fleet-lazy-integration",
      environment_id: "environment-lazy-integration",
      control_url: origin(control),
      environment: "prod",
      script_name: "hello",
      storage: {
        bucket: "managed-test",
        endpoint: origin(bucket.server),
        region: "auto",
        access_key_id: "managed-access",
        secret_access_key: "managed-secret",
      },
    }),
  );
  const existingPorts = await listeningDemoPorts();
  const child = new Deno.Command(binary, {
    args: ["--control-plane"],
    env: {
      CELLD_CONFIG_DIR: configDirectory,
      TMPDIR: runtimeDirectory,
      CELLD_TTL_MS: "1000",
      // Bucket posture pinned: this suite asserts pre-fleet-default
      // semantics (idle I/O counts, ack-time C1 reads).
      CELLD_DURABILITY: "bucket",
      CELLD_IDLE_EVICT_S: "1",
      CELLD_LAZY_NODE_LEASE: "lazy",
      CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();

  try {
    const port = await waitForNewDemoPort(existingPorts);
    const controlDeadline = Date.now() + 5_000;
    while (controlRequests.length === 0 && Date.now() < controlDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    const nodeLeaseWrites = () =>
      bucket.requests.filter((request) =>
        request.method === "PUT" && request.pathname.includes("/nodes/")
      ).length;
    const nodeLeaseOperations = () =>
      bucket.requests.filter((request) => request.pathname.includes("/nodes/"))
        .length;
    const waitForWriteAdvance = async (
      before: number,
      message: string,
      timeoutMs = 4_000,
    ): Promise<number> => {
      const deadline = Date.now() + timeoutMs;
      while (Date.now() < deadline) {
        const current = nodeLeaseWrites();
        if (current > before) return current;
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
      throw new Error(message);
    };
    const waitForWritesToStop = async (
      message: string,
      timeoutMs = 12_000,
    ): Promise<number> => {
      const deadline = Date.now() + timeoutMs;
      let previous = nodeLeaseWrites();
      let unchangedSince = Date.now();
      while (Date.now() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 100));
        const current = nodeLeaseWrites();
        if (current !== previous) {
          previous = current;
          unchangedSince = Date.now();
        } else if (current > 0 && Date.now() - unchangedSince >= 1_500) {
          return current;
        }
      }
      throw new Error(message);
    };
    assert.equal(
      nodeLeaseWrites(),
      0,
      "an idle lazy node must not acquire an authoritative node lease",
    );
    // Recovery-before-install (lease-fold): every boot reads the node's
    // own lease record once, in every posture, to check for an
    // unrecovered predecessor fleet log — a fleet-durability predecessor
    // must block the boot even when this boot is bucket-lazy. That one
    // boot-time read is not idle cost; idle must still add nothing.
    const bootReads = nodeLeaseOperations();
    assert.ok(
      bootReads <= 1,
      `boot performs at most the single recovery-before-install read, saw ${bootReads}`,
    );
    await new Promise((resolve) => setTimeout(resolve, 2_000));
    assert.equal(
      nodeLeaseOperations(),
      bootReads,
      "managed lazy mode must default to zero-linger without idle lease reads or writes",
    );

    const response = await fetch(`http://127.0.0.1:${port}/?name=reacquire`);
    assert.equal(await response.text(), "1");
    assert.ok(
      nodeLeaseWrites() >= 1,
      "first cell activation must acquire a node lease before serving",
    );

    const firstReleasedCount = await waitForWritesToStop(
      "lease writes must stop after the first cell hibernates",
    );
    const reacquired = await fetch(
      `http://127.0.0.1:${port}/?name=reacquire`,
    );
    assert.equal(await reacquired.text(), "2");
    await waitForWriteAdvance(
      firstReleasedCount,
      "reactivating a hibernated cell must reacquire the node lease",
    );
    await waitForWritesToStop(
      "the reacquired node lease must release after the cell hibernates again",
    );

    const slow = fetch(`http://127.0.0.1:${port}/slow?name=slow`);
    const slowLeaseStart = await waitForWriteAdvance(
      nodeLeaseWrites(),
      "a slow request must acquire the node lease",
    );
    await new Promise((resolve) => setTimeout(resolve, 2_000));
    assert.ok(
      nodeLeaseWrites() > slowLeaseStart,
      "an in-flight request must keep the node lease renewing",
    );
    assert.equal(await (await slow).text(), "slow-complete");
    await waitForWritesToStop(
      "the lease must release after the slow request becomes durably idle",
    );

    const armed = await fetch(`http://127.0.0.1:${port}/arm?name=alarm`);
    assert.equal(await armed.text(), "armed");
    const alarmLeaseStart = nodeLeaseWrites();
    await new Promise((resolve) => setTimeout(resolve, 2_000));
    assert.ok(
      nodeLeaseWrites() > alarmLeaseStart,
      "a pending alarm must keep the node lease renewing",
    );
    const alarmDeadline = Date.now() + 8_000;
    let alarmFired = false;
    while (Date.now() < alarmDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 500));
      const status = await fetch(
        `http://127.0.0.1:${port}/alarm-status?name=alarm`,
      );
      if (await status.text() === "1") {
        alarmFired = true;
        break;
      }
    }
    assert.ok(alarmFired, "the pinned alarm must fire");
    await waitForWritesToStop(
      "the lease must release after the alarm fires and the cell hibernates",
    );

    const socket = new WebSocket(
      `ws://127.0.0.1:${port}/ws?name=socket`,
    );
    await new Promise<void>((resolve, reject) => {
      const timeout = setTimeout(
        () => reject(new Error("lazy WebSocket did not open")),
        5_000,
      );
      socket.addEventListener("open", () => {
        clearTimeout(timeout);
        resolve();
      }, { once: true });
      socket.addEventListener("error", () => {
        clearTimeout(timeout);
        reject(new Error("lazy WebSocket failed to open"));
      }, { once: true });
    });
    const echoed = new Promise<string>((resolve, reject) => {
      const timeout = setTimeout(
        () => reject(new Error("lazy WebSocket did not echo")),
        5_000,
      );
      socket.addEventListener("message", (event) => {
        clearTimeout(timeout);
        resolve(String(event.data));
      }, { once: true });
    });
    socket.send("pinned");
    assert.equal(await echoed, "echo:pinned");
    const socketLeaseStart = nodeLeaseWrites();
    await new Promise((resolve) => setTimeout(resolve, 2_000));
    assert.ok(
      nodeLeaseWrites() > socketLeaseStart,
      "a host-held hibernatable WebSocket must keep the node lease renewing",
    );
    socket.close(1000, "lazy pin complete");
    await waitForWritesToStop(
      "the lease must release after the last host WebSocket closes",
    );

    const releasedCount = nodeLeaseWrites();
    const releasedOperations = nodeLeaseOperations();
    bucket.setNodeLeaseWritesAvailable(false);
    await new Promise((resolve) => setTimeout(resolve, 2_000));
    assert.equal(
      nodeLeaseWrites(),
      releasedCount,
      "lease writes must stop after the final idle cell is durably hibernated",
    );
    assert.equal(
      nodeLeaseOperations(),
      releasedOperations,
      "an idle released node must perform no periodic lease reads or writes",
    );
    const health = await fetch(`http://127.0.0.1:${port}/health`);
    assert.equal(await health.text(), responseBody);

    const ownershipBeforeBlockedActivation = bucket.keys().filter((key) =>
      key.startsWith("cells/") && key.endsWith("/own.json")
    ).length;
    const blocked = await fetch(
      `http://127.0.0.1:${port}/?name=blocked-activation`,
    );
    assert.equal(
      blocked.status,
      500,
      "a cell must not serve when its node lease cannot be acquired",
    );
    assert.equal(
      bucket.keys().filter((key) => key.startsWith("cells/") && key.endsWith("/own.json")).length,
      ownershipBeforeBlockedActivation,
      "failed node-lease acquisition must happen before cell ownership",
    );
    bucket.setNodeLeaseWritesAvailable(true);
    const unblocked = await fetch(
      `http://127.0.0.1:${port}/?name=blocked-activation`,
    );
    assert.equal(await unblocked.text(), "1");
  } finally {
    await stop(
      [child],
      [control, bucket.server],
      [configDirectory, runtimeDirectory],
    );
  }
}

export async function lazyActiveNodeSelfFencesOnLeaseFailureAcrossModes(
  storageOrigin: ManagedStorageOrigin,
): Promise<void> {
  const source = `
    export class TestObject {
      fetch() { return new Response("active"); }
    }
    export default {
      fetch(request, env) {
        return env.OBJECT.getByName("active").fetch(request);
      }
    };`;
  for (
    const mode of [
      { name: "standalone", managed: false, controlAvailable: false },
      { name: "managed-online", managed: true, controlAvailable: true },
      { name: "managed-offline", managed: true, controlAvailable: false },
    ]
  ) {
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
    let controlRequests = 0;
    let presenceConnected = false;
    const control = localServer((request) => {
      controlRequests++;
      const url = new URL(request.url);
      if (
        mode.controlAvailable &&
        url.pathname === "/api/agent/presence" &&
        request.headers.get("Upgrade")?.toLowerCase() === "websocket"
      ) {
        assert.equal(
          request.headers.get("Authorization"),
          "Bearer installation-secret",
        );
        const { socket, response } = Deno.upgradeWebSocket(request);
        socket.onopen = () => {
          presenceConnected = true;
        };
        socket.onmessage = () => {};
        return response;
      }
      if (
        mode.controlAvailable &&
        url.pathname === "/api/agent/commands/next" &&
        request.method === "POST"
      ) {
        return new Response(null, { status: 204 });
      }
      return new Response(null, { status: 503 });
    });
    const configDirectory = await Deno.makeTempDir({
      prefix: `cells-lazy-fence-${mode.name}-config-`,
    });
    const runtimeDirectory = await Deno.makeTempDir({
      prefix: `cells-lazy-fence-${mode.name}-runtime-`,
    });
    if (mode.managed) {
      await Deno.writeTextFile(
        `${configDirectory}/cloud.json`,
        JSON.stringify({
          version: 1,
          installation_id: `inst_lazy_fence_${mode.name.replace("-", "_")}`,
          installation_token: "installation-secret",
          fleet_id: `fleet-lazy-fence-${mode.name}`,
          environment_id: `environment-lazy-fence-${mode.name}`,
          control_url: origin(control),
          environment: "prod",
          script_name: "hello",
          ...installationStorageConfig(storageOrigin, origin(bucket.server)),
        }),
      );
    }
    const existingPorts = await listeningDemoPorts();
    const standalonePort = availableLoopbackPort();
    const child = new Deno.Command(binary, {
      args: mode.managed ? ["--control-plane"] : [
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        `127.0.0.1:${standalonePort}`,
      ],
      env: {
        CELLD_CONFIG_DIR: configDirectory,
        TMPDIR: runtimeDirectory,
        CELLD_NODE: `lazy-fence-${mode.name}`,
        CELLD_TTL_MS: "1000",
        // Bucket posture pinned: this suite asserts pre-fleet-default
        // semantics (idle I/O counts, ack-time C1 reads).
        CELLD_DURABILITY: "bucket",
        CELLD_IDLE_EVICT_S: "60",
        CELLD_LEASE_LINGER_MS: "0",
        CELLD_LAZY_NODE_LEASE: "lazy",
        CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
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
      const port = mode.managed ? await waitForNewDemoPort(existingPorts) : standalonePort;
      await waitForBody(port, "active");
      if (mode.controlAvailable) {
        const presenceDeadline = Date.now() + 5_000;
        while (!presenceConnected && Date.now() < presenceDeadline) {
          await new Promise((resolve) => setTimeout(resolve, 50));
        }
        assert.equal(
          presenceConnected,
          true,
          "managed-online must connect to CMCP before the bucket failure",
        );
      } else if (mode.managed) {
        assert.ok(
          controlRequests > 0,
          "managed-offline must attempt CMCP before the bucket failure",
        );
      } else {
        assert.equal(
          controlRequests,
          0,
          "standalone must not contact CMCP before the bucket failure",
        );
      }
      bucket.setNodeLeaseWritesAvailable(false);
      const status = await waitForExit(child, 8_000);
      const errors = await new Response(child.stderr).text();
      assert.equal(status.success, false, `${mode.name} stayed live:\n${errors}`);
      assert.equal(
        status.code,
        3,
        `${mode.name} must self-fence identically when its authoritative node lease cannot renew:\n${errors}`,
      );
    } finally {
      await stop(
        [child],
        [control, bucket.server],
        [configDirectory, runtimeDirectory],
      );
    }
  }
}

// A node whose lease renewal HANGS (black-holed storage, not refused) must
// still self-fence within its TTL. Found red on the lab fleet 2026-08-01: a
// 124-second R2 partition never fenced a 10-second-TTL node, because the
// fence decision sat behind the renewal's own await inside the lease lock.
// The watchdog that fixed it reads only atomics, so this test fails against
// any implementation that couples the fence to renewal I/O.
