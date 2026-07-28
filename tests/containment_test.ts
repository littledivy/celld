import assert from "node:assert/strict";
import { Miniflare } from "npm:miniflare@4.20260721.0";
import { agentPrincipal } from "../control-plane/agent.ts";
import type { SessionUser } from "../control-plane/auth.ts";
import {
  advanceManagedStorageContainment,
  changeManagedStorageContainment,
} from "../control-plane/containment.ts";
import { sha256 } from "../control-plane/crypto.ts";
import cmcpWorker from "../control-plane/index.ts";
import { changeManagedStorageSuspension, readOperatorSummary } from "../control-plane/operator.ts";

const operator: SessionUser = {
  id: "containment-operator",
  email: "containment-operator@example.com",
  name: "Containment Operator",
  pictureUrl: null,
  expiresAt: Date.now() + 60_000,
};

Deno.test("hard containment fails closed before any provider call", async () => {
  const miniflare = await containmentDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await seedFleet(db, 2, false);
    let providerCalls = 0;
    const env = {
      DB: db,
      PROVISIONER: {
        fetch() {
          providerCalls++;
          return Promise.resolve(Response.json({ ok: true }));
        },
      },
    } as unknown as Env;

    assert.equal(
      (await changeManagedStorageContainment(
        containmentRequest("start", {
          origin: "https://attacker.example",
          count: 2,
          reason: "confirmed_credential_compromise",
          exportDisposition: "immediate_security_override",
        }),
        env,
        operator,
        "start",
      )).status,
      403,
    );
    assert.equal(
      (await changeManagedStorageContainment(
        containmentRequest("start", {
          count: 1,
          reason: "confirmed_credential_compromise",
          exportDisposition: "immediate_security_override",
        }),
        env,
        operator,
        "start",
      )).status,
      409,
    );
    assert.equal(
      (await changeManagedStorageContainment(
        containmentRequest("start", {
          count: 2,
          reason: "approved_billing_containment",
          exportDisposition: "immediate_security_override",
        }),
        env,
        operator,
        "start",
      )).status,
      409,
    );
    assert.equal(
      (await changeManagedStorageContainment(
        containmentRequest("start", {
          count: 2,
          reason: "approved_billing_containment",
          exportDisposition: "acknowledged_export",
        }),
        env,
        operator,
        "start",
      )).status,
      409,
    );
    await db.prepare(
      `INSERT INTO instance_claims (
         id, device_code_hash, browser_code_hash, instance_id,
         requested_environment, status, user_id, fleet_id, environment_id,
         created_at, expires_at, approved_at, credential_delivery_started_at
       ) VALUES (
         'claim-provider-delivery', 'delivery-device-hash', 'delivery-browser-hash',
         'installation-delivery', 'prod', 'approved', ?, 'fleet-containment',
         'environment-containment', 1, 9999999999999, 2, 3
       )`,
    ).bind(operator.id).run();
    assert.equal(
      (await changeManagedStorageContainment(
        containmentRequest("start", {
          count: 2,
          reason: "confirmed_credential_compromise",
          exportDisposition: "immediate_security_override",
        }),
        env,
        operator,
        "start",
      )).status,
      409,
    );
    assert.equal(providerCalls, 0);
    assert.deepEqual(await fleetContainment(db), {
      storage_status: "suspended",
      storage_containment_status: "none",
      storage_containment_id: null,
      storage_contained_at: null,
    });
    assert.equal(await containmentCount(db), 0);
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("hard containment revokes the exact snapshot and cannot resume provisioning", async () => {
  const miniflare = await containmentDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    const tokens = await seedFleet(db, 2, true);
    await db.prepare(
      `UPDATE instances
          SET pending_credential_id = 'provider-pending-01',
              pending_token_hash = 'pending-control-hash'
        WHERE id = 'installation-01'`,
    ).run();
    const calls: Array<Record<string, string>> = [];
    const env = {
      DB: db,
      PROVISIONER: {
        async fetch(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
          assert.equal(new URL(String(input)).pathname, "/revoke");
          calls.push(await new Request(input, init).json<Record<string, string>>());
          return Response.json({ ok: true });
        },
      },
    } as unknown as Env;

    const response = await changeManagedStorageContainment(
      containmentRequest("start", {
        count: 3,
        reason: "approved_billing_containment",
        exportDisposition: "acknowledged_export",
      }),
      env,
      operator,
      "start",
    );
    assert.equal(response.status, 303);
    assert.equal(response.headers.get("location"), "https://celld.dev/control/operator");
    assert.equal(calls.length, 3);
    assert.deepEqual(
      calls.map((call) => call.credential_id).sort(),
      ["provider-credential-01", "provider-credential-02", "provider-pending-01"],
    );
    assert.equal(new Set(calls.map((call) => call.operation_id)).size, 3);

    const operation = await containmentOperation(db);
    assert.deepEqual(operation, {
      status: "complete",
      credential_count: 3,
      revoked_count: 3,
      failed_count: 0,
      last_error: null,
    });
    assert.deepEqual(await fleetContainment(db), {
      storage_status: "suspended",
      storage_containment_status: "contained",
      storage_containment_id: await containmentId(db),
      storage_contained_at: (await fleetContainment(db))?.storage_contained_at,
    });
    assert.ok(Number((await fleetContainment(db))?.storage_contained_at) > 0);
    const revokedInstances = await db.prepare(
      `SELECT id, credential_status, revoked_at
         FROM instances ORDER BY id`,
    ).all<{
      id: string;
      credential_status: string;
      revoked_at: number;
    }>();
    assert.deepEqual(
      revokedInstances.results,
      [
        {
          id: "installation-01",
          credential_status: "revoked",
          revoked_at: await instanceRevokedAt(db, "installation-01"),
        },
        {
          id: "installation-02",
          credential_status: "revoked",
          revoked_at: await instanceRevokedAt(db, "installation-02"),
        },
      ],
    );
    for (const [index, token] of tokens.entries()) {
      assert.equal(
        await agentPrincipal(agentRequest(token), env),
        null,
        `installation ${index + 1} control token is disabled after containment`,
      );
    }

    const callsBeforeReplay = calls.length;
    assert.equal(
      (await changeManagedStorageContainment(
        containmentRequest("start", {
          count: 3,
          reason: "approved_billing_containment",
          exportDisposition: "acknowledged_export",
        }),
        env,
        operator,
        "start",
      )).status,
      303,
    );
    assert.equal(calls.length, callsBeforeReplay);

    const resume = await changeManagedStorageSuspension(
      suspensionRequest("fleet-containment", "fleet-containment"),
      env,
      operator,
      "resume",
    );
    assert.equal(resume.status, 409);
    assert.match(await resume.text(), /cannot resume/i);
    assert.deepEqual(await auditCounts(db), {
      requested: 1,
      revoked: 3,
      failed: 0,
      completed: 1,
    });
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("partial, ambiguous, and stale in-flight revocations resume with stable IDs", async () => {
  const miniflare = await containmentDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await seedFleet(db, 2, false);
    const calls: Array<Record<string, string>> = [];
    let loseSecondResponse = true;
    const env = {
      DB: db,
      PROVISIONER: {
        async fetch(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
          const body = await new Request(input, init).json<Record<string, string>>();
          calls.push(body);
          if (body.credential_id === "provider-credential-02" && loseSecondResponse) {
            loseSecondResponse = false;
            throw new Error("provider response lost with Bearer must-not-leak");
          }
          return Response.json({ ok: true });
        },
      },
    } as unknown as Env;

    assert.equal(
      (await changeManagedStorageContainment(
        containmentRequest("start", {
          count: 2,
          reason: "confirmed_credential_compromise",
          exportDisposition: "immediate_security_override",
        }),
        env,
        operator,
        "start",
      )).status,
      303,
    );
    assert.deepEqual(await containmentOperation(db), {
      status: "partial",
      credential_count: 2,
      revoked_count: 1,
      failed_count: 1,
      last_error: "provider response lost with Bearer [redacted]",
    });
    const targetsAfterFailure = await targetRows(db);
    assert.deepEqual(
      targetsAfterFailure.map(({ credential_id, status, attempts, error }) => ({
        credential_id,
        status,
        attempts,
        error,
      })),
      [
        {
          credential_id: "provider-credential-01",
          status: "revoked",
          attempts: 1,
          error: null,
        },
        {
          credential_id: "provider-credential-02",
          status: "failed",
          attempts: 1,
          error: "provider response lost with Bearer [redacted]",
        },
      ],
    );
    const partialInstances = await db.prepare(
      "SELECT id, credential_status FROM instances ORDER BY id",
    ).all<{ id: string; credential_status: string }>();
    assert.deepEqual(
      partialInstances.results,
      [
        { id: "installation-01", credential_status: "revoked" },
        { id: "installation-02", credential_status: "active" },
      ],
    );

    const failedTarget = targetsAfterFailure[1];
    const failedOperationId = failedTarget.operation_id;
    const processDeathAt = Date.now();
    await db.prepare(
      `UPDATE managed_storage_containment_credentials
          SET status = 'revoking', attempt_started_at = ?, error = NULL
        WHERE id = ?`,
    ).bind(processDeathAt, failedTarget.id).run();

    const callsBeforeFreshRetry = calls.length;
    const containment = await containmentId(db);
    await advanceManagedStorageContainment(env, containment, processDeathAt + 30_000);
    assert.equal(calls.length, callsBeforeFreshRetry);
    assert.equal((await targetRows(db))[1].status, "revoking");

    await advanceManagedStorageContainment(env, containment, processDeathAt + 60_001);
    assert.equal(calls.length, callsBeforeFreshRetry + 1);
    assert.equal(calls.at(-1)?.credential_id, "provider-credential-02");
    assert.equal(calls.at(-1)?.operation_id, failedOperationId);
    assert.deepEqual(await containmentOperation(db), {
      status: "complete",
      credential_count: 2,
      revoked_count: 2,
      failed_count: 0,
      last_error: null,
    });
    assert.deepEqual(await auditCounts(db), {
      requested: 1,
      revoked: 2,
      failed: 1,
      completed: 1,
    });
    assert.equal(
      calls.filter((call) => call.credential_id === "provider-credential-01").length,
      1,
      "an already successful target is never repeated",
    );

    const summary = await readOperatorSummary(db, 25, {
      classAPerHour: 10_000,
      classBPerHour: 100_000,
      storedBytes: 1_000_000_000,
    });
    const fleet = summary.fleetControls.find((value) => value.id === "fleet-containment");
    assert.equal(fleet?.containmentStatus, "contained");
    assert.equal(fleet?.containmentRevokedCount, 2);
    assert.equal(fleet?.containmentFailedCount, 0);
    assert.equal(summary.containmentTargets.length, 2);
    assert.ok(summary.containmentTargets.every((target) => target.status === "revoked"));
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("hard containment advances a bounded credential batch", async () => {
  const miniflare = await containmentDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await seedFleet(db, 12, false);
    const calls: string[] = [];
    const env = {
      DB: db,
      PROVISIONER: {
        async fetch(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
          const body = await new Request(input, init).json<{ credential_id: string }>();
          calls.push(body.credential_id);
          return Response.json({ ok: true });
        },
      },
    } as unknown as Env;
    assert.equal(
      (await changeManagedStorageContainment(
        containmentRequest("start", {
          count: 12,
          reason: "provider_security_incident",
          exportDisposition: "immediate_security_override",
        }),
        env,
        operator,
        "start",
      )).status,
      303,
    );
    assert.equal(calls.length, 10);
    assert.deepEqual(await containmentOperation(db), {
      status: "partial",
      credential_count: 12,
      revoked_count: 10,
      failed_count: 0,
      last_error: null,
    });
    assert.equal(
      (await changeManagedStorageContainment(
        containmentRequest("retry", { count: 12 }),
        env,
        operator,
        "retry",
      )).status,
      303,
    );
    assert.equal(calls.length, 12);
    assert.equal(new Set(calls).size, 12);
    assert.equal((await containmentOperation(db))?.status, "complete");
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("concurrent containment retries claim a failed target once", async () => {
  const miniflare = await containmentDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await seedFleet(db, 1, false);
    let fail = true;
    let providerCalls = 0;
    const env = {
      DB: db,
      PROVISIONER: {
        async fetch(): Promise<Response> {
          providerCalls++;
          if (fail) throw new Error("injected provider failure");
          await new Promise((resolve) => setTimeout(resolve, 20));
          return Response.json({ ok: true });
        },
      },
    } as unknown as Env;
    assert.equal(
      (await changeManagedStorageContainment(
        containmentRequest("start", {
          count: 1,
          reason: "confirmed_credential_compromise",
          exportDisposition: "immediate_security_override",
        }),
        env,
        operator,
        "start",
      )).status,
      303,
    );
    assert.equal(providerCalls, 1);
    assert.equal((await containmentOperation(db))?.status, "partial");

    fail = false;
    const id = await containmentId(db);
    await Promise.all([
      advanceManagedStorageContainment(env, id),
      advanceManagedStorageContainment(env, id),
    ]);
    assert.equal(providerCalls, 2);
    assert.equal((await containmentOperation(db))?.status, "complete");
    assert.equal((await targetRows(db))[0].attempts, 2);
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("containment routes require authentication and the exact operator allowlist", async () => {
  const miniflare = await containmentDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await seedFleet(db, 1, false);
    const sessionToken = "containment-session-token";
    await db.prepare(
      `INSERT INTO sessions (
         id, user_id, token_hash, created_at, expires_at
       ) VALUES ('containment-session', ?, ?, 1, ?)`,
    ).bind(operator.id, await sha256(sessionToken), Date.now() + 60_000).run();
    let providerCalls = 0;
    const env = {
      DB: db,
      APP_ORIGIN: "https://celld.dev",
      CMCP_OPERATOR_ALLOWLIST: "different@example.com",
      PROVISIONER: {
        fetch() {
          providerCalls++;
          return Promise.resolve(Response.json({ ok: true }));
        },
      },
    } as unknown as Env;
    const signedOut = await cmcpWorker.fetch(
      containmentRequest("start", {
        count: 1,
        reason: "confirmed_credential_compromise",
        exportDisposition: "immediate_security_override",
      }),
      env,
    );
    assert.equal(signedOut.status, 303);
    assert.match(signedOut.headers.get("location") ?? "", /auth\/google/);

    const hiddenRequest = containmentRequest("start", {
      count: 1,
      reason: "confirmed_credential_compromise",
      exportDisposition: "immediate_security_override",
    });
    hiddenRequest.headers.set("Cookie", `cells_session=${sessionToken}`);
    const hidden = await cmcpWorker.fetch(hiddenRequest, env);
    assert.equal(hidden.status, 404);
    assert.deepEqual(await hidden.json(), { error: "not_found" });
    assert.equal(providerCalls, 0);
    assert.equal(await containmentCount(db), 0);
  } finally {
    await miniflare.dispose();
  }
});

async function containmentDatabase(): Promise<Miniflare> {
  const miniflare = new Miniflare({
    compatibilityDate: "2026-07-24",
    modules: true,
    script: "export default { fetch() { return new Response('ok'); } }",
    d1Databases: { DB: `containment-test-${crypto.randomUUID()}` },
  });
  const db = await miniflare.getD1Database("DB");
  const migrations: string[] = [];
  for await (const entry of Deno.readDir(new URL("../migrations/", import.meta.url))) {
    if (entry.isFile && /^\d{4}_.+\.sql$/.test(entry.name)) migrations.push(entry.name);
  }
  migrations.sort();
  for (const migration of migrations) {
    const sql = (await Deno.readTextFile(
      new URL(`../migrations/${migration}`, import.meta.url),
    )).replaceAll(/^--.*$/gm, "");
    for (const statement of sql.split(";").map((value) => value.trim()).filter(Boolean)) {
      try {
        await db.prepare(statement).run();
      } catch (error) {
        throw new Error(`failed to apply ${migration}: ${statement.slice(0, 120)}`, {
          cause: error,
        });
      }
    }
  }
  return miniflare;
}

async function seedFleet(
  db: D1Database,
  credentialCount: number,
  acknowledgedExport: boolean,
): Promise<string[]> {
  await db.batch([
    db.prepare(
      `INSERT INTO users (
         id, google_sub, email, email_verified, name, created_at, updated_at
       ) VALUES (?, 'google-containment-operator', ?, 1, ?, 1, 1)`,
    ).bind(operator.id, operator.email, operator.name),
    db.prepare(
      `INSERT INTO fleets (
         id, owner_user_id, name, created_at, storage_status, bucket_name,
         bucket_endpoint, storage_suspended_at, storage_suspension_reason,
         storage_policy_version
       ) VALUES (
         'fleet-containment', ?, 'Containment fleet', 1, 'suspended',
         'cells-fleetcontainment', 'https://account.r2.cloudflarestorage.com',
         2, 'manual_safety_hold', 1
       )`,
    ).bind(operator.id),
    db.prepare(
      `INSERT INTO environments (id, fleet_id, slug, created_at)
       VALUES ('environment-containment', 'fleet-containment', 'prod', 1)`,
    ),
  ]);
  const tokens: string[] = [];
  for (let index = 1; index <= credentialCount; index++) {
    const suffix = String(index).padStart(2, "0");
    const token = `control-token-${suffix}`;
    tokens.push(token);
    await db.prepare(
      `INSERT INTO instances (
         id, fleet_id, environment_id, name, token_hash, created_at, connected_at,
         last_seen_at, credential_id, credential_status, credential_version
       ) VALUES (?, 'fleet-containment', 'environment-containment', ?, ?, 1, 1, 1, ?,
                 'active', 1)`,
    ).bind(
      `installation-${suffix}`,
      `Installation ${suffix}`,
      await sha256(token),
      `provider-credential-${suffix}`,
    ).run();
  }
  if (acknowledgedExport) {
    await db.prepare(
      `INSERT INTO managed_storage_exports (
         id, fleet_id, requested_by_user_id, status, requested_at, delivered_at,
         acknowledged_at, expires_at
       ) VALUES (
         'export-acknowledged', 'fleet-containment', ?, 'acknowledged',
         1, 2, 3, 604800003
       )`,
    ).bind(operator.id).run();
  }
  return tokens;
}

function containmentRequest(
  action: "start" | "retry",
  options: {
    count: number;
    reason?: string;
    exportDisposition?: string;
    origin?: string;
    confirmation?: string;
  },
): Request {
  const body = new URLSearchParams({
    fleet_id: "fleet-containment",
    confirmation: options.confirmation ?? "fleet-containment",
    credential_count: String(options.count),
  });
  if (options.reason) body.set("reason", options.reason);
  if (options.exportDisposition) {
    body.set("export_disposition", options.exportDisposition);
  }
  return new Request(
    `https://celld.dev/control/operator/fleets/contain${action === "retry" ? "/retry" : ""}`,
    {
      method: "POST",
      headers: { Origin: options.origin ?? "https://celld.dev" },
      body,
    },
  );
}

function suspensionRequest(fleetId: string, confirmation: string): Request {
  return new Request("https://celld.dev/control/operator/fleets/resume", {
    method: "POST",
    headers: { Origin: "https://celld.dev" },
    body: new URLSearchParams({ fleet_id: fleetId, confirmation }),
  });
}

function agentRequest(token: string): Request {
  return new Request("https://celld.dev/api/agent/heartbeat", {
    headers: { Authorization: `Bearer ${token}` },
  });
}

function containmentOperation(db: D1Database): Promise<Record<string, unknown> | null> {
  return db.prepare(
    `SELECT status, credential_count, revoked_count, failed_count, last_error
       FROM managed_storage_containments WHERE fleet_id = 'fleet-containment'`,
  ).first<Record<string, unknown>>();
}

function containmentId(db: D1Database): Promise<string> {
  return db.prepare(
    "SELECT id FROM managed_storage_containments WHERE fleet_id = 'fleet-containment'",
  ).first<{ id: string }>().then((row) => {
    if (!row) throw new Error("missing containment operation");
    return row.id;
  });
}

function containmentCount(db: D1Database): Promise<number> {
  return db.prepare(
    "SELECT COUNT(*) AS count FROM managed_storage_containments",
  ).first<{ count: number }>().then((row) => row?.count ?? 0);
}

function fleetContainment(db: D1Database): Promise<Record<string, unknown> | null> {
  return db.prepare(
    `SELECT storage_status, storage_containment_status,
            storage_containment_id, storage_contained_at
       FROM fleets WHERE id = 'fleet-containment'`,
  ).first<Record<string, unknown>>();
}

function targetRows(db: D1Database): Promise<Array<TargetRecord>> {
  return db.prepare(
    `SELECT id, credential_id, operation_id, status, attempts, error
       FROM managed_storage_containment_credentials
      ORDER BY credential_id`,
  ).all<TargetRecord>().then((result) => result.results);
}

interface TargetRecord {
  id: string;
  credential_id: string;
  operation_id: string;
  status: string;
  attempts: number;
  error: string | null;
}

function instanceRevokedAt(db: D1Database, id: string): Promise<number | null> {
  return db.prepare("SELECT revoked_at FROM instances WHERE id = ?")
    .bind(id)
    .first<{ revoked_at: number | null }>()
    .then((row) => row?.revoked_at ?? null);
}

async function auditCounts(db: D1Database): Promise<Record<string, number>> {
  const rows = await db.prepare(
    `SELECT event, COUNT(*) AS count
       FROM audit_events
      WHERE event LIKE 'managed_storage_containment_%'
      GROUP BY event`,
  ).all<{ event: string; count: number }>();
  const counts = new Map(rows.results.map((row) => [row.event, row.count]));
  return {
    requested: counts.get("managed_storage_containment_requested") ?? 0,
    revoked: counts.get("managed_storage_containment_credential_revoked") ?? 0,
    failed: counts.get("managed_storage_containment_credential_failed") ?? 0,
    completed: counts.get("managed_storage_containment_completed") ?? 0,
  };
}
