import assert from "node:assert/strict";
import { Miniflare } from "npm:miniflare@4.20260721.0";
import cmcpWorker from "../control-plane/index.ts";
import type { SessionUser } from "../control-plane/auth.ts";
import {
  acknowledgeManagedStorageExport,
  startManagedStorageExport,
} from "../control-plane/storage_export.ts";

const user: SessionUser = {
  id: "user-export-test",
  email: "export@example.com",
  name: "Export Test",
  pictureUrl: null,
  expiresAt: Date.now() + 60_000,
};
const fleetId = "fleet_export_test";
const bucket = "cells-fleet-export-test";
const endpoint = "https://0123456789abcdef0123456789abcdef.r2.cloudflarestorage.com";
const ttlMs = 7 * 24 * 60 * 60 * 1000;

Deno.test("storage export route requires authentication", async () => {
  const response = await cmcpWorker.fetch(
    exportRequest("/control/storage/export/start", fleetId),
    {} as Env,
  );
  assert.equal(response.status, 303);
  assert.match(response.headers.get("location") ?? "", /return_to=%2Fcontrol%3Fview%3Dstorage/);
});

Deno.test("read-only export is owner-scoped, retry-safe, and stores no credential in D1", async () => {
  const miniflare = await testDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await seedFleet(db);
    const now = Date.UTC(2026, 6, 24, 12);
    const calls: Array<{ path: string; body: Record<string, unknown> }> = [];
    const env = exportEnv(db, async (request) => {
      const path = new URL(request.url).pathname;
      const body = await request.json<Record<string, unknown>>();
      calls.push({ path, body });
      if (path === "/export") {
        return Response.json({
          handoff_id: body.operation_id,
          bucket,
          endpoint,
          region: "auto",
          access_key_id: "temporary-access-key",
          secret_access_key: "temporary-secret-key",
          session_token: "temporary-session-token",
          expires_at: now + ttlMs,
        });
      }
      if (path === "/ack") return Response.json({ ok: true });
      return Response.json({ error: "unexpected_operation" }, { status: 404 });
    });

    const first = await startManagedStorageExport(
      exportRequest("/control/storage/export/start", fleetId),
      env,
      user,
      now,
    );
    assert.equal(first.status, 200);
    assert.match(first.headers.get("cache-control") ?? "", /no-store/);
    assert.equal(first.headers.get("referrer-policy"), "no-referrer");
    const firstPage = await first.text();
    assert.match(firstPage, /temporary-access-key/);
    assert.match(firstPage, /temporary-secret-key/);
    assert.match(firstPage, /temporary-session-token/);
    assert.match(firstPage, /cannot write, delete, or change the fleet/);

    const firstOperation = String(calls[0].body.operation_id);
    assert.equal(calls[0].path, "/export");
    assert.deepEqual(calls[0].body, {
      operation_id: firstOperation,
      fleet_id: fleetId,
      installation_id: "storage_export",
    });

    const retry = await startManagedStorageExport(
      exportRequest("/control/storage/export/start", fleetId),
      env,
      user,
      now + 1,
    );
    assert.equal(retry.status, 200);
    assert.equal(calls[1].body.operation_id, firstOperation);
    assert.equal(await exportCount(db), 1);

    const stored = await db.prepare(
      "SELECT * FROM managed_storage_exports WHERE id = ?",
    ).bind(firstOperation).first<Record<string, unknown>>();
    assert.equal(stored?.status, "delivered");
    assert.equal(stored?.expires_at, now + ttlMs);
    assert.doesNotMatch(
      JSON.stringify(stored),
      /temporary-(access|secret|session)-key|temporary-session-token/,
    );
    const audits = await db.prepare(
      "SELECT details_json FROM audit_events WHERE fleet_id = ?",
    ).bind(fleetId).all<{ details_json: string }>();
    assert.equal(audits.results.length, 1);
    assert.doesNotMatch(JSON.stringify(audits.results), /temporary-(access|secret|session)/);

    const acknowledged = await acknowledgeManagedStorageExport(
      acknowledgementRequest(firstOperation, fleetId),
      env,
      user,
      now + 2,
    );
    assert.equal(acknowledged.status, 303);
    assert.equal(
      acknowledged.headers.get("location"),
      "https://celld.dev/control?view=storage&export=acknowledged",
    );
    assert.equal(calls[2].path, "/ack");
    assert.deepEqual(calls[2].body, {
      operation_id: firstOperation,
      fleet_id: fleetId,
      installation_id: "storage_export",
    });
    assert.deepEqual(
      await db.prepare(
        "SELECT status, acknowledged_at FROM managed_storage_exports WHERE id = ?",
      ).bind(firstOperation).first(),
      { status: "acknowledged", acknowledged_at: now + 2 },
    );

    const replacement = await startManagedStorageExport(
      exportRequest("/control/storage/export/start", fleetId),
      env,
      user,
      now + 3,
    );
    assert.equal(replacement.status, 200);
    assert.notEqual(calls[3].body.operation_id, firstOperation);
    assert.equal(await exportCount(db), 2);
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("storage export rejects cross-origin, wrong-owner, and unconfirmed requests", async () => {
  const miniflare = await testDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await seedFleet(db);
    let calls = 0;
    const env = exportEnv(db, () => {
      calls++;
      throw new Error("provisioner should not be called");
    });

    const crossOrigin = await startManagedStorageExport(
      exportRequest("/control/storage/export/start", fleetId, fleetId, "https://evil.test"),
      env,
      user,
    );
    assert.equal(crossOrigin.status, 403);

    const unconfirmed = await startManagedStorageExport(
      exportRequest("/control/storage/export/start", fleetId, "wrong-fleet"),
      env,
      user,
    );
    assert.equal(unconfirmed.status, 400);

    const otherUser = { ...user, id: "different-user" };
    const unowned = await startManagedStorageExport(
      exportRequest("/control/storage/export/start", fleetId),
      env,
      otherUser,
    );
    assert.equal(unowned.status, 404);
    assert.equal(calls, 0);
    assert.equal(await exportCount(db), 0);
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("provider failure keeps one operation ID for bounded retry", async () => {
  const miniflare = await testDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await seedFleet(db, "suspended");
    const now = Date.UTC(2026, 6, 24, 12);
    const operationIds: string[] = [];
    let attempts = 0;
    const env = exportEnv(db, async (request) => {
      const body = await request.json<Record<string, unknown>>();
      operationIds.push(String(body.operation_id));
      if (attempts++ === 0) {
        return Response.json({ error: "provider_unavailable" }, { status: 503 });
      }
      return Response.json({
        handoff_id: body.operation_id,
        bucket,
        endpoint,
        region: "auto",
        access_key_id: "temporary-access-key",
        secret_access_key: "temporary-secret-key",
        session_token: "temporary-session-token",
        expires_at: now + ttlMs,
      });
    });

    const failed = await startManagedStorageExport(
      exportRequest("/control/storage/export/start", fleetId),
      env,
      user,
      now,
    );
    assert.equal(failed.status, 502);
    const failedRow = await db.prepare(
      "SELECT id, status, error FROM managed_storage_exports",
    ).first<{ id: string; status: string; error: string }>();
    assert.equal(failedRow?.status, "failed");
    assert.equal(failedRow?.error, "provisioner returned HTTP 503");

    const recovered = await startManagedStorageExport(
      exportRequest("/control/storage/export/start", fleetId),
      env,
      user,
      now + 1,
    );
    assert.equal(recovered.status, 200);
    assert.deepEqual(operationIds, [failedRow?.id, failedRow?.id]);
    assert.equal(await exportCount(db), 1);
    assert.deepEqual(
      await db.prepare(
        "SELECT status, error FROM managed_storage_exports WHERE id = ?",
      ).bind(failedRow?.id).first(),
      { status: "delivered", error: null },
    );
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("acknowledgement failure retains retrievable export metadata", async () => {
  const miniflare = await testDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await seedFleet(db);
    const now = Date.UTC(2026, 6, 24, 12);
    await db.prepare(
      `INSERT INTO managed_storage_exports (
         id, fleet_id, requested_by_user_id, status, requested_at, delivered_at, expires_at
       ) VALUES ('export_ack_test', ?, ?, 'delivered', ?, ?, ?)`,
    ).bind(fleetId, user.id, now, now, now + ttlMs).run();
    const env = exportEnv(
      db,
      () => Promise.resolve(Response.json({ error: "unavailable" }, { status: 503 })),
    );

    const failed = await acknowledgeManagedStorageExport(
      acknowledgementRequest("export_ack_test", fleetId),
      env,
      user,
      now + 1,
    );
    assert.equal(failed.status, 502);
    assert.equal(
      (await db.prepare(
        "SELECT status FROM managed_storage_exports WHERE id = 'export_ack_test'",
      ).first<{ status: string }>())?.status,
      "delivered",
    );
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("console reconciles provisioner acknowledgement and expiry tombstones", async () => {
  const miniflare = await testDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await seedFleet(db);
    const now = Date.UTC(2026, 6, 24, 12);
    await db.prepare(
      `INSERT INTO managed_storage_exports (
         id, fleet_id, requested_by_user_id, status, requested_at, delivered_at, expires_at
       ) VALUES ('export_reconcile_ack', ?, ?, 'delivered', ?, ?, ?)`,
    ).bind(fleetId, user.id, now, now, now + ttlMs).run();
    let terminal: "acknowledged" | "expired" = "acknowledged";
    const env = exportEnv(db, () =>
      Promise.resolve(
        Response.json(
          {
            error: terminal === "acknowledged"
              ? "credential_handoff_already_acknowledged"
              : "credential_handoff_expired",
          },
          { status: terminal === "acknowledged" ? 409 : 410 },
        ),
      ));

    const acknowledged = await startManagedStorageExport(
      exportRequest("/control/storage/export/start", fleetId),
      env,
      user,
      now + 1,
    );
    assert.equal(acknowledged.status, 409);
    assert.equal(
      (await db.prepare(
        "SELECT status FROM managed_storage_exports WHERE id = 'export_reconcile_ack'",
      ).first<{ status: string }>())?.status,
      "acknowledged",
    );

    terminal = "expired";
    const expired = await startManagedStorageExport(
      exportRequest("/control/storage/export/start", fleetId),
      env,
      user,
      now + 2,
    );
    assert.equal(expired.status, 410);
    assert.deepEqual(
      await db.prepare(
        `SELECT status, error FROM managed_storage_exports
          WHERE id != 'export_reconcile_ack'`,
      ).first(),
      { status: "expired", error: null },
    );
  } finally {
    await miniflare.dispose();
  }
});

function exportRequest(
  path: string,
  requestedFleetId: string,
  confirmation = requestedFleetId,
  origin = "https://celld.dev",
): Request {
  return new Request(`https://celld.dev${path}`, {
    method: "POST",
    headers: {
      Origin: origin,
      "Content-Type": "application/x-www-form-urlencoded",
    },
    body: new URLSearchParams({
      fleet_id: requestedFleetId,
      confirmation,
    }),
  });
}

function acknowledgementRequest(exportId: string, requestedFleetId: string): Request {
  return new Request("https://celld.dev/control/storage/export/ack", {
    method: "POST",
    headers: {
      Origin: "https://celld.dev",
      "Content-Type": "application/x-www-form-urlencoded",
    },
    body: new URLSearchParams({
      export_id: exportId,
      fleet_id: requestedFleetId,
    }),
  });
}

function exportEnv(
  db: D1Database,
  handler: (request: Request) => Response | Promise<Response>,
): Env {
  return {
    DB: db,
    PROVISIONER: {
      fetch(input: RequestInfo | URL, init?: RequestInit) {
        return handler(new Request(input, init));
      },
    },
  } as unknown as Env;
}

async function testDatabase(): Promise<Miniflare> {
  const miniflare = new Miniflare({
    compatibilityDate: "2026-07-24",
    modules: true,
    script: "export default { fetch() { return new Response('ok'); } }",
    d1Databases: { DB: `storage-export-test-${crypto.randomUUID()}` },
  });
  const db = await miniflare.getD1Database("DB");
  for (
    const migration of [
      "0001_auth.sql",
      "0002_fleets.sql",
      "0003_deployments.sql",
      "0004_managed_storage.sql",
      "0005_r2_usage.sql",
      "0006_credential_lifecycle.sql",
      "0007_r2_metering_cursor.sql",
      "0008_node_lease_samples.sql",
      "0009_managed_storage_beta.sql",
      "0010_r2_usage_alerts.sql",
      "0011_managed_storage_suspension.sql",
      "0012_managed_storage_exports.sql",
      "0013_managed_storage_containment.sql",
      "0016_byo_storage.sql",
    ]
  ) {
    const sql = await Deno.readTextFile(
      new URL(`../migrations/${migration}`, import.meta.url),
    );
    for (
      const statement of sql
        .replaceAll(/^--.*$/gm, "")
        .split(";")
        .map((value) => value.trim())
        .filter(Boolean)
    ) {
      await db.prepare(statement).run();
    }
  }
  return miniflare;
}

async function seedFleet(db: D1Database, status = "ready"): Promise<void> {
  await db.batch([
    db.prepare(
      `INSERT INTO users (
         id, google_sub, email, email_verified, name, created_at, updated_at
       ) VALUES (?, 'google-export-test', ?, 1, ?, 1, 1)`,
    ).bind(user.id, user.email, user.name),
    db.prepare(
      `INSERT INTO fleets (
         id, owner_user_id, name, created_at, storage_status, bucket_name, bucket_endpoint
       ) VALUES (?, ?, 'Export fleet', 1, ?, ?, ?)`,
    ).bind(fleetId, user.id, status, bucket, endpoint),
  ]);
}

async function exportCount(db: D1Database): Promise<number> {
  return await db.prepare(
    "SELECT COUNT(*) AS count FROM managed_storage_exports",
  ).first<{ count: number }>().then((row) => row?.count ?? 0);
}
