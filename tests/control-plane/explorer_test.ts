import assert from "node:assert/strict";
import { durableCellPage, inspectCell } from "../../control-plane/explorer.ts";

function envWithResponse(response: Response): Env {
  const stub = {
    fetch: () => Promise.resolve(response.clone()),
  };
  return {
    FLEET_PRESENCE: {
      idFromName: (name: string) => name,
      get: () => stub,
    },
  } as unknown as Env;
}

Deno.test("durable cell pages validate node responses", async () => {
  const result = await durableCellPage(
    envWithResponse(Response.json({
      ok: true,
      result: {
        cells: ["ChatRoom:one", "", 42, "ChatRoom:two"],
        next_cursor: "opaque",
      },
    })),
    "fleet-one",
    null,
  );
  assert.deepEqual(result, {
    value: {
      cells: ["ChatRoom:one", "ChatRoom:two"],
      cursor: null,
      nextCursor: "opaque",
    },
    error: null,
  });
});

Deno.test("cell inspection decodes bounded schemas and rows", async () => {
  const result = await inspectCell(
    envWithResponse(Response.json({
      ok: true,
      result: {
        cell_id: "ChatRoom:one",
        epoch: 7,
        tables: [{
          name: "messages",
          kind: "table",
          sql: "CREATE TABLE messages (id INTEGER, body TEXT)",
        }],
        tables_truncated: false,
        preview: {
          table: "messages",
          columns: ["id", "body"],
          rows: [[
            { type: "integer", value: "1" },
            { type: "text", value: "hello", bytes: 5 },
          ]],
          truncated: false,
        },
      },
    })),
    "fleet-one",
    "ChatRoom:one",
    "messages",
  );
  assert.equal(result.error, null);
  assert.equal(result.value?.epoch, 7);
  assert.equal(result.value?.tables[0].name, "messages");
  assert.deepEqual(result.value?.preview?.rows[0], [
    {
      type: "integer",
      value: "1",
      truncated: undefined,
      bytes: undefined,
    },
    {
      type: "text",
      value: "hello",
      truncated: undefined,
      bytes: 5,
    },
  ]);
});

Deno.test("cell inspection does not trust mismatched node identities", async () => {
  const result = await inspectCell(
    envWithResponse(Response.json({
      ok: true,
      result: {
        cell_id: "ChatRoom:other",
        epoch: 1,
        tables: [],
        preview: null,
      },
    })),
    "fleet-one",
    "ChatRoom:one",
    null,
  );
  assert.deepEqual(result, {
    value: null,
    error: "invalid node inspection response",
  });
});

Deno.test("cell inspection turns protocol failures into operator guidance", async () => {
  const result = await inspectCell(
    envWithResponse(Response.json(
      { ok: false, error: "inspection_failed" },
      { status: 502 },
    )),
    "fleet-one",
    "ChatRoom:one",
    null,
  );
  assert.deepEqual(result, {
    value: null,
    error: "connected celld nodes could not restore this replicated snapshot",
  });
});

Deno.test("active inspection targets its owner and preserves live snapshot provenance", async () => {
  let body: Record<string, unknown> | null = null;
  const env = {
    FLEET_PRESENCE: {
      idFromName: (name: string) => name,
      get: () => ({
        fetch: (_url: string, init?: RequestInit) => {
          body = JSON.parse(String(init?.body));
          return Promise.resolve(Response.json({
            ok: true,
            result: {
              cell_id: "ChatRoom:one",
              epoch: 4,
              source: "active",
              tables: [],
              tables_truncated: false,
              preview: null,
            },
          }));
        },
      }),
    },
  } as unknown as Env;
  const result = await inspectCell(
    env,
    "fleet-one",
    "ChatRoom:one",
    null,
    "node-owner",
  );
  assert.equal(result.value?.source, "active");
  assert.deepEqual(body, {
    operation: "inspect_cell",
    cell_id: "ChatRoom:one",
    table: null,
    target_node_session_id: "node-owner",
  });
});

Deno.test("active inspection explains that its owner needs an update", async () => {
  const result = await inspectCell(
    envWithResponse(Response.json(
      { ok: false, error: "active_node_unavailable" },
      { status: 503 },
    )),
    "fleet-one",
    "ChatRoom:one",
    null,
    "node-owner",
  );
  assert.deepEqual(result, {
    value: null,
    error: "the owning celld disconnected or must be updated for live SQLite inspection",
  });
});
