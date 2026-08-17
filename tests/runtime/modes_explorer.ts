// The SQLite explorer: what a hibernated replica can still be read for
// without waking application code.
import assert from "node:assert/strict";
import {
  binary,
  listeningDemoPorts,
  localServer,
  managedBucket,
  origin,
  stop,
  waitForNewDemoPort,
} from "./modes_shared.ts";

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
