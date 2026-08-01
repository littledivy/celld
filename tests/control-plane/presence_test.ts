import assert from "node:assert/strict";
import { presenceHeaders } from "../../control-plane/agent.ts";
import {
  decodeActiveCells,
  FleetPresence,
  hasSecondLocalNode,
  leaseSampleWindowStart,
  type NodeSession,
  persistLeaseSamples,
} from "../../control-plane/presence.ts";

class FakeStatement {
  values: unknown[] = [];

  constructor(readonly db: FakeDb, readonly sql: string) {}

  bind(...values: unknown[]): FakeStatement {
    this.values = values;
    return this;
  }

  run(): Promise<D1Result> {
    this.db.runs.push(this);
    return Promise.resolve({
      success: true,
      results: [],
      meta: { changes: 1 },
    } as unknown as D1Result);
  }
}

class FakeDb {
  readonly batches: FakeStatement[][] = [];
  readonly runs: FakeStatement[] = [];

  prepare(sql: string): FakeStatement {
    return new FakeStatement(this, sql);
  }

  batch(statements: FakeStatement[]): Promise<D1Result[]> {
    this.batches.push(statements);
    return Promise.resolve([]);
  }
}

class FailingDb extends FakeDb {
  override batch(_statements: FakeStatement[]): Promise<D1Result[]> {
    return Promise.reject(new Error("D1 unavailable"));
  }
}

class FakeSocket {
  attachment: NodeSession;
  sent: string[] = [];
  closed = false;

  constructor(attachment: NodeSession) {
    this.attachment = attachment;
  }

  serializeAttachment(value: NodeSession): void {
    this.attachment = value;
  }

  deserializeAttachment(): NodeSession {
    return this.attachment;
  }

  send(value: string): void {
    this.sent.push(value);
  }

  close(): void {
    this.closed = true;
  }
}

function node(overrides: Partial<NodeSession> = {}): NodeSession {
  return {
    fleetId: "fleet-presence-test",
    nodeSessionId: "node-session-test",
    installationId: "installation-test",
    environmentId: "environment-test",
    advertise: "127.0.0.1:8080",
    listen: "127.0.0.1:8080",
    version: "test",
    capabilities: ["sqlite-explorer-v1"],
    connectedAt: 1,
    updatedAt: 1,
    serving: true,
    ownedCells: 1,
    leaseActive: true,
    leaseActiveCells: 1,
    leaseActiveMs: 1_000,
    leaseClassAWrites: 2,
    leaseClassBReads: 3,
    leaseShadow: null,
    activity: {
      acquired: 0,
      proxied: 0,
      expiredOwnerLeases: 0,
      restored: 0,
      advancedEpochs: 0,
    },
    ...overrides,
  };
}

Deno.test("active cell inventory is bounded, validated, deduplicated, and sorted", () => {
  const cells = decodeActiveCells([
    { id: "Room:z", epoch: 2 },
    { id: "Room:a", epoch: 1 },
    { id: "Room:a", epoch: 9 },
    { id: "bad\nid", epoch: 1 },
    { id: "missing-epoch" },
    ...Array.from({ length: 60 }, (_, index) => ({
      id: `Room:${String(index).padStart(2, "0")}`,
      epoch: index + 1,
    })),
  ]);
  assert.equal(cells.length, 50);
  assert.deepEqual(cells.slice(0, 2), [
    { id: "Room:00", epoch: 1 },
    { id: "Room:01", epoch: 2 },
  ]);
  assert.equal(cells.some((cell) => cell.id.includes("\n")), false);
});

Deno.test("lease samples are replay-safe cumulative fleet windows", async () => {
  const db = new FakeDb();
  const observedAt = Date.UTC(2026, 6, 24, 15, 7);
  await persistLeaseSamples(
    db as unknown as D1Database,
    [
      node(),
      node({
        nodeSessionId: "node-session-two",
        leaseActiveMs: 2_000,
        leaseClassAWrites: 5,
        leaseClassBReads: 8,
      }),
    ],
    observedAt,
  );

  assert.equal(
    leaseSampleWindowStart(observedAt),
    Date.UTC(2026, 6, 24, 15, 5),
  );
  assert.equal(db.batches.length, 1);
  assert.equal(db.batches[0].length, 2);
  assert.deepEqual(db.batches[0][0].values, [
    "fleet-presence-test",
    "environment-test",
    "installation-test",
    "node-session-test",
    Date.UTC(2026, 6, 24, 15, 5),
    Date.UTC(2026, 6, 24, 15, 10),
    1,
    1,
    1_000,
    2,
    3,
    observedAt,
  ]);
  assert.match(
    db.batches[0][0].sql,
    /ON CONFLICT\(fleet_id, node_session_id, window_start\) DO UPDATE/,
  );
  assert.match(db.batches[0][0].sql, /lease_active_ms = MAX\(/);
  assert.match(db.batches[0][0].sql, /class_a_writes = MAX\(/);
  assert.match(db.batches[0][0].sql, /class_b_reads = MAX\(/);
});

Deno.test("presence attribution comes from the authenticated agent", () => {
  const source = new Headers({
    "Authorization": "Bearer secret",
    "X-Cells-Fleet": "spoofed-fleet",
    "X-Cells-Version": "1.2.3",
    "X-Cells-Capabilities": "assets-v1,bad value,assets-v1",
    "X-Cells-Hostname": "host-one",
    "X-Cells-OS": "linux",
    "X-Cells-Arch": "x86_64",
  });
  const headers = presenceHeaders(
    source,
    {
      instanceId: "installation-test",
      fleetId: "authenticated-fleet",
      environmentId: "environment-test",
    },
    "node-session-test",
    "127.0.0.1:8080",
    "127.0.0.1:8080",
  );
  assert.equal(headers.get("Authorization"), null);
  assert.equal(headers.get("X-Cells-Fleet"), "authenticated-fleet");
  assert.equal(headers.get("X-Cells-Installation"), "installation-test");
  assert.equal(headers.get("X-Cells-Environment"), "environment-test");
  assert.equal(headers.get("X-Cells-Node-Session"), "node-session-test");
  assert.equal(headers.get("X-Cells-Version"), "1.2.3");
  assert.equal(headers.get("X-Cells-Capabilities"), "assets-v1");
  assert.equal(headers.get("X-Cells-Hostname"), "host-one");
  assert.equal(headers.get("X-Cells-OS"), "linux");
  assert.equal(headers.get("X-Cells-Arch"), "x86_64");
});

Deno.test("second local node requires two sessions from one installation", () => {
  assert.equal(
    hasSecondLocalNode([
      node({ nodeSessionId: "node-one" }),
      node({
        nodeSessionId: "node-two",
        installationId: "installation-two",
      }),
    ], "installation-test"),
    false,
  );
  assert.equal(
    hasSecondLocalNode([
      node({ nodeSessionId: "node-one" }),
      node({ nodeSessionId: "node-two" }),
    ], "installation-test"),
    true,
  );
});

Deno.test("presence persists once per window plus a final disconnect sample", async () => {
  const db = new FakeDb();
  const socket = new FakeSocket(node());
  const state = {
    getWebSockets: () => [socket as unknown as WebSocket],
  };
  let now = Date.UTC(2026, 6, 24, 15, 7);
  const presence = new FleetPresence(
    state as unknown as DurableObjectState,
    { DB: db as unknown as D1Database } as Env,
    () => now,
  );

  await presence.webSocketMessage(
    socket as unknown as WebSocket,
    JSON.stringify({
      serving: true,
      owned_cells: 2,
      cells: [{ id: "Room:one", epoch: 3 }],
      cells_truncated: false,
      lease: {
        active: true,
        active_cells: 2,
        active_ms: 2_000,
        class_a_writes: 4,
        class_b_reads: 6,
      },
    }),
  );
  assert.equal(db.batches.length, 1);
  assert.deepEqual(socket.attachment.cells, [{ id: "Room:one", epoch: 3 }]);
  assert.equal(socket.attachment.cellsAvailable, true);
  assert.equal(socket.attachment.cellsTruncated, false);

  await presence.webSocketMessage(
    socket as unknown as WebSocket,
    JSON.stringify({
      lease: {
        active_ms: 3_000,
        class_a_writes: 5,
        class_b_reads: 7,
      },
    }),
  );
  assert.equal(
    db.batches.length,
    1,
    "ordinary presence pings in one window must not write D1",
  );

  now += 5 * 60 * 1000;
  await presence.webSocketMessage(
    socket as unknown as WebSocket,
    JSON.stringify({
      lease: {
        active_ms: 4_000,
        class_a_writes: 6,
        class_b_reads: 8,
      },
    }),
  );
  assert.equal(db.batches.length, 2);

  await presence.webSocketClose(socket as unknown as WebSocket);
  assert.equal(db.batches.length, 3);
  assert.equal(socket.closed, true);
});

Deno.test("explorer requests are transient, node-scoped, and correlated", async () => {
  const db = new FakeDb();
  const socket = new FakeSocket(node({ updatedAt: 10 }));
  const state = {
    getWebSockets: () => [socket as unknown as WebSocket],
  };
  const presence = new FleetPresence(
    state as unknown as DurableObjectState,
    { DB: db as unknown as D1Database } as Env,
  );

  const responsePromise = presence.fetch(
    new Request("https://presence.internal/explorer", {
      method: "POST",
      body: JSON.stringify({ operation: "list_cells", cursor: null }),
    }),
  );
  let request: Record<string, unknown> | undefined;
  for (let attempt = 0; attempt < 10 && !request; attempt++) {
    await new Promise((resolve) => setTimeout(resolve, 0));
    request = socket.sent
      .map((message) => JSON.parse(message))
      .find((message) => message.type === "explorer_request");
  }
  assert.ok(request);
  assert.equal(request.operation, "list_cells");
  assert.equal(typeof request.request_id, "string");

  await presence.webSocketMessage(
    socket as unknown as WebSocket,
    JSON.stringify({
      type: "explorer_response",
      request_id: request.request_id,
      ok: true,
      result: {
        cells: ["ChatRoom:one", "ChatRoom:two"],
        next_cursor: "opaque-cursor",
      },
    }),
  );
  const response = await responsePromise;
  assert.equal(response.status, 200);
  assert.deepEqual(await response.json(), {
    ok: true,
    result: {
      cells: ["ChatRoom:one", "ChatRoom:two"],
      next_cursor: "opaque-cursor",
    },
  });
  assert.equal(db.runs.length, 0);
  assert.equal(db.batches.length, 0);

  const invalid = await presence.fetch(
    new Request("https://presence.internal/explorer", {
      method: "POST",
      body: JSON.stringify({
        operation: "inspect_cell",
        cell_id: "ChatRoom:one",
        table: "x".repeat(201),
      }),
    }),
  );
  assert.equal(invalid.status, 400);
});

Deno.test("explorer retries a different compatible node after restore failure", async () => {
  const first = new FakeSocket(node({
    nodeSessionId: "node-first",
    updatedAt: 20,
  }));
  const second = new FakeSocket(node({
    nodeSessionId: "node-second",
    updatedAt: 10,
  }));
  const presence = new FleetPresence(
    {
      getWebSockets: () => [
        first as unknown as WebSocket,
        second as unknown as WebSocket,
      ],
    } as unknown as DurableObjectState,
    { DB: new FakeDb() as unknown as D1Database } as Env,
  );

  const responsePromise = presence.fetch(
    new Request("https://presence.internal/explorer", {
      method: "POST",
      body: JSON.stringify({
        operation: "inspect_cell",
        cell_id: "ChatRoom:one",
      }),
    }),
  );
  let firstRequest: Record<string, unknown> | undefined;
  for (let attempt = 0; attempt < 10 && !firstRequest; attempt++) {
    await new Promise((resolve) => setTimeout(resolve, 0));
    firstRequest = first.sent
      .map((message) => JSON.parse(message))
      .find((message) => message.type === "explorer_request");
  }
  assert.ok(firstRequest);
  await presence.webSocketMessage(
    first as unknown as WebSocket,
    JSON.stringify({
      type: "explorer_response",
      request_id: firstRequest.request_id,
      ok: false,
      error: "inspection_failed",
    }),
  );

  let secondRequest: Record<string, unknown> | undefined;
  for (let attempt = 0; attempt < 10 && !secondRequest; attempt++) {
    await new Promise((resolve) => setTimeout(resolve, 0));
    secondRequest = second.sent
      .map((message) => JSON.parse(message))
      .find((message) => message.type === "explorer_request");
  }
  assert.ok(secondRequest);
  assert.notEqual(secondRequest.request_id, firstRequest.request_id);
  await presence.webSocketMessage(
    second as unknown as WebSocket,
    JSON.stringify({
      type: "explorer_response",
      request_id: secondRequest.request_id,
      ok: true,
      result: {
        cell_id: "ChatRoom:one",
        epoch: 1,
        tables: [],
        tables_truncated: false,
        preview: null,
      },
    }),
  );

  const response = await responsePromise;
  assert.equal(response.status, 200);
  const payload = await response.json() as { ok: boolean };
  assert.equal(payload.ok, true);
});

Deno.test("active cell inspection is sent only to its v2 owner", async () => {
  const other = new FakeSocket(node({
    nodeSessionId: "node-other",
    capabilities: ["sqlite-explorer-v1", "sqlite-explorer-v2"],
    updatedAt: 20,
  }));
  const owner = new FakeSocket(node({
    nodeSessionId: "node-owner",
    capabilities: ["sqlite-explorer-v1", "sqlite-explorer-v2"],
    updatedAt: 10,
  }));
  const presence = new FleetPresence(
    {
      getWebSockets: () => [
        other as unknown as WebSocket,
        owner as unknown as WebSocket,
      ],
    } as unknown as DurableObjectState,
    { DB: new FakeDb() as unknown as D1Database } as Env,
  );
  const responsePromise = presence.fetch(
    new Request("https://presence.internal/explorer", {
      method: "POST",
      body: JSON.stringify({
        operation: "inspect_cell",
        cell_id: "ChatRoom:one",
        target_node_session_id: "node-owner",
      }),
    }),
  );
  let request: Record<string, unknown> | undefined;
  for (let attempt = 0; attempt < 10 && !request; attempt++) {
    await new Promise((resolve) => setTimeout(resolve, 0));
    request = owner.sent
      .map((message) => JSON.parse(message))
      .find((message) => message.type === "explorer_request");
  }
  assert.ok(request);
  assert.equal(request.target_node_session_id, "node-owner");
  assert.equal(other.sent.length, 0);
  await presence.webSocketMessage(
    owner as unknown as WebSocket,
    JSON.stringify({
      type: "explorer_response",
      request_id: request.request_id,
      ok: true,
      result: {
        cell_id: "ChatRoom:one",
        epoch: 2,
        source: "active",
        tables: [],
        tables_truncated: false,
        preview: null,
      },
    }),
  );
  assert.equal((await responsePromise).status, 200);
});

Deno.test("active cell inspection requires its owner to support v2", async () => {
  const owner = new FakeSocket(node({ nodeSessionId: "node-owner" }));
  const presence = new FleetPresence(
    { getWebSockets: () => [owner as unknown as WebSocket] } as unknown as DurableObjectState,
    { DB: new FakeDb() as unknown as D1Database } as Env,
  );
  const response = await presence.fetch(
    new Request("https://presence.internal/explorer", {
      method: "POST",
      body: JSON.stringify({
        operation: "inspect_cell",
        cell_id: "ChatRoom:one",
        target_node_session_id: "node-owner",
      }),
    }),
  );
  assert.equal(response.status, 503);
  assert.deepEqual(await response.json(), { error: "active_node_unavailable" });
  assert.equal(owner.sent.length, 0);
});

Deno.test("explorer requires a connected serving node", async () => {
  const presence = new FleetPresence(
    { getWebSockets: () => [] } as unknown as DurableObjectState,
    { DB: new FakeDb() as unknown as D1Database } as Env,
  );
  const response = await presence.fetch(
    new Request("https://presence.internal/explorer", {
      method: "POST",
      body: JSON.stringify({ operation: "list_cells", cursor: null }),
    }),
  );
  assert.equal(response.status, 503);
  assert.deepEqual(await response.json(), { error: "no_compatible_node" });
});

Deno.test("legacy lazy-lease shadow payloads are ignored, not persisted", async () => {
  const db = new FakeDb();
  const socket = new FakeSocket(node());
  const state = {
    getWebSockets: () => [socket as unknown as WebSocket],
  };
  const now = Date.UTC(2026, 6, 24, 15, 7);
  const presence = new FleetPresence(
    state as unknown as DurableObjectState,
    { DB: db as unknown as D1Database } as Env,
    () => now,
  );

  // Older celld builds still send this field. It must reach no table.
  await presence.webSocketMessage(
    socket as unknown as WebSocket,
    JSON.stringify({
      owned_cells: 1,
      lease: { active: true },
      lazy_lease_shadow: {
        dropped: 3,
        decisions: [{ sequence: 1, observed_at_ms: now + 1 }],
      },
    }),
  );
  assert.equal(
    db.batches.filter((batch) => batch.some((statement) => /lazy_lease_shadow/.test(statement.sql)))
      .length,
    0,
  );
  assert.equal(socket.attachment.leaseActive, true);
  assert.equal(socket.attachment.ownedCells, 1);
});

Deno.test("activity is cumulative, replay-safe, and advisory", async () => {
  const db = new FakeDb();
  const socket = new FakeSocket(node({
    activity: {
      acquired: 0,
      proxied: 0,
      expiredOwnerLeases: 0,
      restored: 0,
      advancedEpochs: 0,
    },
  }));
  const state = {
    getWebSockets: () => [socket as unknown as WebSocket],
  };
  let now = Date.UTC(2026, 6, 24, 15, 7);
  const presence = new FleetPresence(
    state as unknown as DurableObjectState,
    { DB: db as unknown as D1Database } as Env,
    () => now,
  );
  const update = {
    activity: {
      acquired: 2,
      proxied: 3,
      expired_owner_leases: 1,
      restored: 1,
      advanced_epochs: 1,
    },
  };

  await presence.webSocketMessage(
    socket as unknown as WebSocket,
    JSON.stringify(update),
  );
  assert.deepEqual(socket.attachment.activity, {
    acquired: 2,
    proxied: 3,
    expiredOwnerLeases: 1,
    restored: 1,
    advancedEpochs: 1,
  });
  // Presence records no funnel telemetry; activity stays an in-memory advisory feed.
  assert.equal(db.runs.length, 0);
  const firstActivityBroadcasts = socket.sent
    .map((message) => JSON.parse(message))
    .filter((message) => message.type === "activity");
  assert.equal(firstActivityBroadcasts.length, 1);
  assert.equal(firstActivityBroadcasts[0].events.length, 5);

  now += 1_000;
  await presence.webSocketMessage(
    socket as unknown as WebSocket,
    JSON.stringify(update),
  );
  await presence.webSocketMessage(
    socket as unknown as WebSocket,
    JSON.stringify({
      activity: {
        acquired: 1,
        proxied: 2,
        expired_owner_leases: 0,
        restored: 0,
        advanced_epochs: 0,
      },
    }),
  );
  assert.equal(
    socket.sent
      .map((message) => JSON.parse(message))
      .filter((message) => message.type === "activity").length,
    1,
    "duplicate and reordered cumulative reports must not create events",
  );
  assert.equal(db.runs.length, 0, "advisory presence must never write to D1");

  await presence.webSocketMessage(
    socket as unknown as WebSocket,
    JSON.stringify({ activity: { proxied: 5 } }),
  );
  const snapshotResponse = await presence.fetch(
    new Request("https://presence.internal/snapshot"),
  );
  const snapshot = await snapshotResponse.json() as {
    activity: Array<{ kind: string; count: number }>;
  };
  assert.equal(snapshot.activity.length, 6);
  assert.deepEqual(snapshot.activity.at(-1), {
    nodeSessionId: "node-session-test",
    installationId: "installation-test",
    environmentId: "environment-test",
    kind: "proxy",
    count: 2,
    observedAt: now,
  });

  await presence.webSocketClose(socket as unknown as WebSocket);
  const closedSnapshot = await (await presence.fetch(
    new Request("https://presence.internal/snapshot"),
  )).json() as { activity: Array<{ kind: string }> };
  assert.equal(closedSnapshot.activity.at(-1)?.kind, "disconnect");
});

Deno.test("presence shadow compares bucket truth without changing authority", async () => {
  const socket = new FakeSocket(node());
  const state = {
    getWebSockets: () => [socket as unknown as WebSocket],
  };
  const presence = new FleetPresence(
    state as unknown as DurableObjectState,
    { DB: new FakeDb() as unknown as D1Database } as Env,
    () => Date.UTC(2026, 6, 24, 15, 7),
  );
  const matching = {
    lease: { active: true, active_cells: 1 },
    lease_shadow: {
      bucket_status: "live",
      node: "node-session-test",
      advertise: "127.0.0.1:8080",
      expires_ms: Date.UTC(2026, 6, 24, 15, 8),
      checked_at_ms: Date.UTC(2026, 6, 24, 15, 7),
    },
  };

  await presence.webSocketMessage(
    socket as unknown as WebSocket,
    JSON.stringify(matching),
  );
  assert.equal(socket.attachment.leaseShadow?.agreement, "agree");
  assert.equal(
    socket.attachment.leaseShadow?.reason,
    "active_matches_live_bucket",
  );

  const warn = console.warn;
  const warnings: unknown[][] = [];
  console.warn = (...values: unknown[]) => warnings.push(values);
  try {
    const mismatch = {
      ...matching,
      lease_shadow: {
        ...matching.lease_shadow,
        advertise: "127.0.0.1:9999",
      },
    };
    await presence.webSocketMessage(
      socket as unknown as WebSocket,
      JSON.stringify(mismatch),
    );
    await presence.webSocketMessage(
      socket as unknown as WebSocket,
      JSON.stringify(mismatch),
    );
  } finally {
    console.warn = warn;
  }

  assert.equal(socket.attachment.leaseShadow?.agreement, "disagree");
  assert.equal(socket.attachment.leaseShadow?.reason, "advertise_mismatch");
  assert.equal(socket.attachment.leaseActive, true);
  assert.equal(socket.attachment.leaseActiveCells, 1);
  assert.equal(socket.attachment.ownedCells, 1);
  assert.equal(warnings.length, 1, "one disagreement transition should log once");
  const disagreementEvents = socket.sent
    .map((message) => JSON.parse(message))
    .filter((message) => message.type === "activity")
    .flatMap((message) => message.events)
    .filter((event) => event.kind === "presence_disagreement");
  assert.equal(
    disagreementEvents.length,
    1,
    "a repeated shadow mismatch must not become an action or event storm",
  );
});

Deno.test("lease-series failure does not fail presence or disconnect cleanup", async () => {
  const socket = new FakeSocket(node());
  const state = {
    getWebSockets: () => [socket as unknown as WebSocket],
  };
  const presence = new FleetPresence(
    state as unknown as DurableObjectState,
    { DB: new FailingDb() as unknown as D1Database } as Env,
  );

  await presence.webSocketMessage(
    socket as unknown as WebSocket,
    JSON.stringify({ lease: { active_ms: 2_000 } }),
  );
  assert.ok(socket.sent.length > 0, "presence must still broadcast its advisory snapshot");
  await presence.webSocketClose(socket as unknown as WebSocket);
  assert.equal(socket.closed, true);
});
