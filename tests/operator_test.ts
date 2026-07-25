import assert from "node:assert/strict";
import { Miniflare } from "npm:miniflare@4.20260721.0";
import cmcpWorker from "../src/index.ts";
import { pollInstanceClaim } from "../src/activation.ts";
import type { SessionUser } from "../src/auth.ts";
import { sha256 } from "../src/crypto.ts";
import { beginCredentialRotation } from "../src/credentials.ts";
import {
  acknowledgeUsageAlert,
  changeManagedStorageSuspension,
  operatorAllowed,
  readOperatorSummary,
} from "../src/operator.ts";
import { ManagedStorageSoftSuspendedError, provisionManagedStorage } from "../src/provisioning.ts";

const operator: SessionUser = {
  id: "user-operator",
  email: "operator@example.com",
  name: "CMCP Operator",
  pictureUrl: null,
  expiresAt: Date.now() + 60_000,
};

Deno.test("operator access requires an exact private allowlist entry", () => {
  assert.equal(operatorAllowed(operator, undefined), false);
  assert.equal(operatorAllowed(operator, ""), false);
  assert.equal(operatorAllowed(operator, "*"), false);
  assert.equal(operatorAllowed(operator, "other@example.com"), false);
  assert.equal(operatorAllowed(operator, "OPERATOR@EXAMPLE.COM"), true);
  assert.equal(operatorAllowed(operator, "USER-OPERATOR"), true);
});

Deno.test("operator summary aggregates delayed provider observations without secrets", async () => {
  const miniflare = await testDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await seedOperatorState(db);

    const summary = await readOperatorSummary(db, 25, {
      classAPerHour: 10_000,
      classBPerHour: 100_000,
      storedBytes: 1_000_000_000,
    });

    assert.equal(summary.betaLimit, 25);
    assert.equal(summary.admissions, 2);
    assert.equal(summary.fleets, 2);
    assert.equal(summary.buckets, 1);
    assert.equal(summary.readyBuckets, 1);
    assert.equal(summary.suspendedBuckets, 0);
    assert.equal(summary.failedProvisioning, 1);
    assert.equal(summary.activeCredentials, 3);
    assert.equal(summary.openAlerts, 1);
    assert.equal(summary.latestWindowStart, 200);
    assert.equal(summary.classAOperations, 25);
    assert.equal(summary.classBOperations, 37);
    assert.equal(summary.unclassifiedOperations, 5);
    assert.equal(summary.storedBytes, 550);
    const expectedWindowCost = 25 * 4.5 / 1_000_000 +
      37 * 0.36 / 1_000_000 +
      550 / 1_000_000_000 * 0.015 / (365.25 / 12 * 24);
    assert.ok(Math.abs(summary.marginalCostEstimateUsd - expectedWindowCost) < 1e-12);
    assert.deepEqual(summary.alerts, [{
      id: "fleet-one:200:class_a_hourly",
      fleetId: "fleet-one",
      fleetName: "First fleet",
      kind: "class_a_hourly",
      observedValue: 20,
      threshold: 10,
      firstObservedAt: 400,
      lastObservedAt: 500,
    }]);
    assert.deepEqual(summary.fleetControls, [{
      id: "fleet-one",
      name: "First fleet",
      storageStatus: "ready",
      suspensionReason: null,
      storagePolicyVersion: 0,
      activeCredentials: 1,
      provisioningInProgress: false,
      rotationInProgress: false,
      containmentStatus: "none",
      containmentId: null,
      containmentCredentialCount: 0,
      containmentRevokedCount: 0,
      containmentFailedCount: 0,
      exportAcknowledged: false,
    }, {
      id: "fleet-two",
      name: "Second fleet",
      storageStatus: "failed",
      suspensionReason: null,
      storagePolicyVersion: 0,
      activeCredentials: 2,
      provisioningInProgress: false,
      rotationInProgress: true,
      containmentStatus: "none",
      containmentId: null,
      containmentCredentialCount: 0,
      containmentRevokedCount: 0,
      containmentFailedCount: 0,
      exportAcknowledged: false,
    }]);
    assert.deepEqual(summary.containmentTargets, []);
    assert.doesNotMatch(JSON.stringify(summary), /access-key|secret-value|bucket-credential/);
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("operator route hides from non-operators and renders for an allowed session", async () => {
  const miniflare = await testDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await seedOperatorState(db);
    const sessionToken = "operator-session-token";
    await db.prepare(
      `INSERT INTO sessions (id, user_id, token_hash, created_at, expires_at)
       VALUES ('operator-session', ?, ?, 1, ?)`,
    ).bind(operator.id, await sha256(sessionToken), Date.now() + 60_000).run();
    const env = {
      DB: db,
      APP_ORIGIN: "https://celld.dev",
      CMCP_OPERATOR_ALLOWLIST: "someone-else@example.com",
      MANAGED_STORAGE_BETA_MAX_FLEETS: "25",
      R2_BETA_ALERT_CLASS_A_PER_HOUR: "10000",
      R2_BETA_ALERT_CLASS_B_PER_HOUR: "100000",
      R2_BETA_ALERT_STORED_BYTES: "1000000000",
    } as unknown as Env;

    const signedOut = await cmcpWorker.fetch(
      new Request("https://celld.dev/control/operator"),
      env,
    );
    assert.equal(signedOut.status, 303);
    assert.match(signedOut.headers.get("location") ?? "", /return_to=%2Fcontrol%2Foperator/);

    const hidden = await cmcpWorker.fetch(
      operatorRequest(sessionToken),
      env,
    );
    assert.equal(hidden.status, 404);

    env.CMCP_OPERATOR_ALLOWLIST = operator.email;
    const visible = await cmcpWorker.fetch(
      operatorRequest(sessionToken),
      env,
    );
    assert.equal(visible.status, 200);
    assert.match(visible.headers.get("content-type") ?? "", /text\/html/);
    const page = await visible.text();
    assert.match(page, /MANAGED STORAGE · OPERATOR/);
    assert.match(page, /Provisioned buckets/);
    assert.doesNotMatch(page, /access-key|token-one|provider error/);
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("operator alert acknowledgement is same-origin, audited, and has no authority side effect", async () => {
  const miniflare = await testDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await seedOperatorState(db);
    const env = { DB: db } as unknown as Env;
    const alertId = "fleet-one:200:class_a_hourly";

    const crossOrigin = await acknowledgeUsageAlert(
      acknowledgementRequest(alertId, "https://attacker.example"),
      env,
      operator,
    );
    assert.equal(crossOrigin.status, 403);
    assert.equal(await alertStatus(db, alertId), "open");

    const response = await acknowledgeUsageAlert(
      acknowledgementRequest(alertId, "https://celld.dev"),
      env,
      operator,
    );
    assert.equal(response.status, 303);
    assert.equal(response.headers.get("location"), "https://celld.dev/control/operator");
    assert.equal(await alertStatus(db, alertId), "acknowledged");
    const observedAt = await db.prepare(
      "SELECT last_observed_at FROM r2_usage_alerts WHERE id = ?",
    ).bind(alertId).first<{ last_observed_at: number }>();
    assert.equal(observedAt?.last_observed_at, 500);

    const audit = await db.prepare(
      `SELECT fleet_id, installation_id, actor_user_id, event, details_json
         FROM audit_events
        WHERE id = ?`,
    ).bind(`storage_alert_ack_${alertId}`).first<Record<string, unknown>>();
    assert.deepEqual(audit, {
      fleet_id: "fleet-one",
      installation_id: null,
      actor_user_id: operator.id,
      event: "managed_storage_alert_acknowledged",
      details_json: JSON.stringify({ alert_id: alertId }),
    });

    const authorityState = await db.prepare(
      `SELECT storage_status, bucket_name FROM fleets WHERE id = 'fleet-one'`,
    ).first<Record<string, unknown>>();
    const credentialState = await db.prepare(
      `SELECT credential_status, credential_id FROM instances WHERE id = 'installation-one'`,
    ).first<Record<string, unknown>>();
    assert.deepEqual(authorityState, {
      storage_status: "ready",
      bucket_name: "bucket-one",
    });
    assert.deepEqual(credentialState, {
      credential_status: "active",
      credential_id: "access-key",
    });

    await acknowledgeUsageAlert(
      acknowledgementRequest(alertId, "https://celld.dev"),
      env,
      operator,
    );
    const auditCount = await db.prepare(
      "SELECT COUNT(*) AS count FROM audit_events WHERE id = ?",
    ).bind(`storage_alert_ack_${alertId}`).first<{ count: number }>();
    assert.equal(auditCount?.count, 1);
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("operator soft suspension is replay-safe and leaves serving credentials active", async () => {
  const miniflare = await testDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await seedOperatorState(db);
    const agentToken = "agent-token";
    await db.prepare(
      "UPDATE instances SET token_hash = ? WHERE id = 'installation-one'",
    ).bind(await sha256(agentToken)).run();
    let provisionerCalls = 0;
    const env = {
      DB: db,
      SESSION_SECRET: "operator-test-session-secret",
      PROVISIONER: {
        fetch() {
          provisionerCalls++;
          throw new Error("provisioner must not be called while suspended");
        },
      },
    } as unknown as Env;

    const crossOrigin = await changeManagedStorageSuspension(
      suspensionRequest("suspend", "fleet-one", "fleet-one", "usage_review", "https://evil.test"),
      env,
      operator,
      "suspend",
    );
    assert.equal(crossOrigin.status, 403);

    const unconfirmed = await changeManagedStorageSuspension(
      suspensionRequest("suspend", "fleet-one", "wrong", "usage_review"),
      env,
      operator,
      "suspend",
    );
    assert.equal(unconfirmed.status, 400);

    const concurrentSuspensions = await Promise.all([
      changeManagedStorageSuspension(
        suspensionRequest("suspend", "fleet-one", "fleet-one", "usage_review"),
        env,
        operator,
        "suspend",
      ),
      changeManagedStorageSuspension(
        suspensionRequest("suspend", "fleet-one", "fleet-one", "usage_review"),
        env,
        operator,
        "suspend",
      ),
    ]);
    assert.deepEqual(concurrentSuspensions.map((response) => response.status), [303, 303]);
    assert.equal(
      concurrentSuspensions[0].headers.get("location"),
      "https://celld.dev/control/operator",
    );
    assert.deepEqual(await storagePolicyState(db, "fleet-one"), {
      storage_status: "suspended",
      bucket_name: "bucket-one",
      storage_suspension_reason: "usage_review",
      storage_policy_version: 1,
    });
    assert.deepEqual(
      await db.prepare(
        `SELECT credential_status, credential_id
           FROM instances WHERE id = 'installation-one'`,
      ).first(),
      { credential_status: "active", credential_id: "access-key" },
    );

    await assert.rejects(
      () => provisionManagedStorage(env, "fleet-one", "new-installation"),
      ManagedStorageSoftSuspendedError,
    );
    assert.equal(provisionerCalls, 0);
    const deviceCode = "soft-suspended-device-code";
    await db.prepare(
      `INSERT INTO instance_claims (
         id, device_code_hash, browser_code_hash, instance_id,
         requested_environment, status, created_at, expires_at, approved_at,
         user_id, fleet_id, environment_id
       ) VALUES (
         'claim-soft-suspended', ?, 'unused-browser-hash', 'new-installation',
         'prod', 'approved', 1, ?, 2, ?, 'fleet-one', 'environment-one'
       )`,
    ).bind(
      await sha256(deviceCode),
      Date.now() + 60_000,
      operator.id,
    ).run();
    const poll = await pollInstanceClaim(
      new Request("https://celld.dev/api/instances/claims/token", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ device_code: deviceCode }),
      }),
      env,
    );
    assert.equal(poll.status, 423);
    assert.deepEqual(await poll.json(), {
      status: "suspended",
      error: "managed_storage_soft_suspended",
    });
    assert.equal(provisionerCalls, 0);

    const rotation = await beginCredentialRotation(
      suspensionRequest("rotate", "fleet-one", "installation-one", null),
      env,
      operator,
      "installation-one",
    );
    assert.equal(rotation.status, 409);
    assert.match(await rotation.text(), /soft-suspended/);
    assert.equal(provisionerCalls, 0);

    const heartbeat = await cmcpWorker.fetch(
      new Request("https://celld.dev/api/agent/heartbeat", {
        method: "POST",
        headers: { Authorization: `Bearer ${agentToken}` },
      }),
      env,
    );
    assert.equal(heartbeat.status, 200);
    assert.equal((await heartbeat.json() as { ok: boolean }).ok, true);

    await changeManagedStorageSuspension(
      suspensionRequest("suspend", "fleet-one", "fleet-one", "usage_review"),
      env,
      operator,
      "suspend",
    );
    assert.equal((await storagePolicyState(db, "fleet-one"))?.storage_policy_version, 1);
    assert.equal(await policyAuditCount(db, "fleet-one"), 1);

    const changedReason = await changeManagedStorageSuspension(
      suspensionRequest("suspend", "fleet-one", "fleet-one", "billing_review"),
      env,
      operator,
      "suspend",
    );
    assert.equal(changedReason.status, 409);

    const resumed = await changeManagedStorageSuspension(
      suspensionRequest("resume", "fleet-one", "fleet-one", null),
      env,
      operator,
      "resume",
    );
    assert.equal(resumed.status, 303);
    assert.deepEqual(await storagePolicyState(db, "fleet-one"), {
      storage_status: "ready",
      bucket_name: "bucket-one",
      storage_suspension_reason: null,
      storage_policy_version: 2,
    });
    await changeManagedStorageSuspension(
      suspensionRequest("resume", "fleet-one", "fleet-one", null),
      env,
      operator,
      "resume",
    );
    assert.equal((await storagePolicyState(db, "fleet-one"))?.storage_policy_version, 2);
    assert.equal(await policyAuditCount(db, "fleet-one"), 2);
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("operator soft suspension refuses in-flight provisioning and rotation", async () => {
  const miniflare = await testDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await seedOperatorState(db);
    const env = { DB: db } as unknown as Env;
    await db.prepare(
      `INSERT INTO provisioning_attempts (
         id, fleet_id, installation_id, operation_id, status, created_at
       ) VALUES ('attempt-one', 'fleet-one', NULL, 'operation-one', 'started', 1)`,
    ).run();
    const request = () =>
      suspensionRequest("suspend", "fleet-one", "fleet-one", "manual_safety_hold");
    assert.equal(
      (await changeManagedStorageSuspension(request(), env, operator, "suspend")).status,
      409,
    );
    assert.equal((await storagePolicyState(db, "fleet-one"))?.storage_status, "ready");

    await db.prepare(
      "UPDATE provisioning_attempts SET status = 'succeeded', completed_at = 2",
    ).run();
    await db.prepare(
      `INSERT INTO instance_claims (
         id, device_code_hash, browser_code_hash, instance_id,
         requested_environment, status, user_id, fleet_id, environment_id,
         created_at, expires_at, approved_at, credential_delivery_started_at
       ) VALUES (
         'claim-provider-delivery', 'delivery-device-hash', 'delivery-browser-hash',
         'installation-delivery', 'prod', 'approved', ?, 'fleet-one',
         'environment-one', 1, 9999999999999, 2, 3
       )`,
    ).bind(operator.id).run();
    assert.equal(
      (await changeManagedStorageSuspension(request(), env, operator, "suspend")).status,
      409,
    );
    assert.equal((await storagePolicyState(db, "fleet-one"))?.storage_status, "ready");
    await db.prepare(
      `UPDATE instance_claims
          SET status = 'consumed', consumed_at = 4
        WHERE id = 'claim-provider-delivery'`,
    ).run();
    await db.prepare(
      `UPDATE instances
          SET credential_status = 'rotating', rotation_operation_id = 'rotation-one',
              rotation_started_at = 2
        WHERE id = 'installation-one'`,
    ).run();
    assert.equal(
      (await changeManagedStorageSuspension(request(), env, operator, "suspend")).status,
      409,
    );
    assert.equal((await storagePolicyState(db, "fleet-one"))?.storage_status, "ready");
    assert.equal(await policyAuditCount(db, "fleet-one"), 0);
  } finally {
    await miniflare.dispose();
  }
});

function acknowledgementRequest(alertId: string, origin: string): Request {
  return new Request("https://celld.dev/control/operator/alerts/ack", {
    method: "POST",
    headers: { Origin: origin },
    body: new URLSearchParams({ alert_id: alertId }),
  });
}

function suspensionRequest(
  action: "suspend" | "resume" | "rotate",
  fleetId: string,
  confirmation: string,
  reason: string | null,
  origin = "https://celld.dev",
): Request {
  const body = new URLSearchParams({
    fleet_id: fleetId,
    confirmation,
  });
  if (reason) body.set("reason", reason);
  return new Request(
    action === "rotate"
      ? "https://celld.dev/control/installations/installation-one/rotate"
      : `https://celld.dev/control/operator/fleets/${action}`,
    {
      method: "POST",
      headers: { Origin: origin },
      body,
    },
  );
}

function operatorRequest(sessionToken: string): Request {
  return new Request("https://celld.dev/control/operator", {
    headers: { Cookie: `cells_session=${sessionToken}` },
  });
}

async function alertStatus(db: D1Database, alertId: string): Promise<string | null> {
  return await db.prepare("SELECT status FROM r2_usage_alerts WHERE id = ?")
    .bind(alertId)
    .first<{ status: string }>()
    .then((row) => row?.status ?? null);
}

async function storagePolicyState(
  db: D1Database,
  fleetId: string,
): Promise<Record<string, unknown> | null> {
  return await db.prepare(
    `SELECT storage_status, bucket_name, storage_suspension_reason, storage_policy_version
       FROM fleets WHERE id = ?`,
  ).bind(fleetId).first<Record<string, unknown>>();
}

async function policyAuditCount(db: D1Database, fleetId: string): Promise<number> {
  return await db.prepare(
    `SELECT COUNT(*) AS count FROM audit_events
      WHERE fleet_id = ? AND event IN (
        'managed_storage_soft_suspended', 'managed_storage_soft_resumed'
      )`,
  ).bind(fleetId).first<{ count: number }>().then((row) => row?.count ?? 0);
}

async function testDatabase(): Promise<Miniflare> {
  const miniflare = new Miniflare({
    compatibilityDate: "2026-07-24",
    modules: true,
    script: "export default { fetch() { return new Response('ok'); } }",
    d1Databases: { DB: `operator-test-${crypto.randomUUID()}` },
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
      "0009_managed_storage_beta.sql",
      "0010_r2_usage_alerts.sql",
      "0011_managed_storage_suspension.sql",
      "0012_managed_storage_exports.sql",
      "0013_managed_storage_containment.sql",
    ]
  ) {
    const sql = await Deno.readTextFile(
      new URL(`../migrations/${migration}`, import.meta.url),
    );
    for (const statement of sql.split(";").map((value) => value.trim()).filter(Boolean)) {
      await db.prepare(statement).run();
    }
  }
  return miniflare;
}

async function seedOperatorState(db: D1Database): Promise<void> {
  await db.batch([
    db.prepare(
      `INSERT INTO users (
         id, google_sub, email, email_verified, name, created_at, updated_at
       ) VALUES (?, ?, ?, 1, ?, 1, 1)`,
    ).bind(operator.id, "google-operator", operator.email, operator.name),
    db.prepare(
      `INSERT INTO users (
         id, google_sub, email, email_verified, name, created_at, updated_at
       ) VALUES ('user-two', 'google-two', 'two@example.com', 1, 'Second', 1, 1)`,
    ),
    db.prepare(
      `INSERT INTO fleets (
         id, owner_user_id, name, created_at, storage_status, bucket_name
       ) VALUES ('fleet-one', ?, 'First fleet', 1, 'ready', 'bucket-one')`,
    ).bind(operator.id),
    db.prepare(
      `INSERT INTO fleets (
         id, owner_user_id, name, created_at, storage_status, provisioning_error
       ) VALUES ('fleet-two', 'user-two', 'Second fleet', 2, 'failed', 'provider error')`,
    ),
    db.prepare(
      `INSERT INTO environments (id, fleet_id, slug, created_at)
       VALUES ('environment-one', 'fleet-one', 'prod', 1)`,
    ),
    db.prepare(
      `INSERT INTO environments (id, fleet_id, slug, created_at)
       VALUES ('environment-two', 'fleet-two', 'prod', 1)`,
    ),
    db.prepare(
      `INSERT INTO instances (
         id, fleet_id, environment_id, name, token_hash, created_at, connected_at,
         last_seen_at, credential_id, credential_status
       ) VALUES (
         'installation-one', 'fleet-one', 'environment-one', 'One', 'token-one',
         1, 1, 1, 'access-key', 'active'
       )`,
    ),
    db.prepare(
      `INSERT INTO instances (
         id, fleet_id, environment_id, name, token_hash, created_at, connected_at,
         last_seen_at, credential_id, credential_status, pending_credential_id
       ) VALUES (
         'installation-two', 'fleet-two', 'environment-two', 'Two', 'token-two',
         1, 1, 1, 'rotating-key', 'rotating', 'pending-key'
       )`,
    ),
    db.prepare(
      `INSERT INTO managed_storage_beta_admissions (user_id, admitted_at)
       VALUES (?, 1)`,
    ).bind(operator.id),
    db.prepare(
      `INSERT INTO managed_storage_beta_admissions (user_id, admitted_at)
       VALUES ('user-two', 2)`,
    ),
    usageWindow(db, "fleet-one", 100, 200, 1, 2, 0, 100, 10),
    usageWindow(db, "fleet-one", 200, 300, 20, 30, 2, 200, 20),
    usageWindow(db, "fleet-two", 200, 300, 5, 7, 3, 300, 30),
    db.prepare(
      `INSERT INTO r2_usage_alerts (
         id, fleet_id, window_start, kind, observed_value, threshold,
         status, first_observed_at, last_observed_at
       ) VALUES (
         'fleet-one:200:class_a_hourly', 'fleet-one', 200, 'class_a_hourly',
         20, 10, 'open', 400, 500
       )`,
    ),
    db.prepare(
      `INSERT INTO r2_usage_alerts (
         id, fleet_id, window_start, kind, observed_value, threshold,
         status, first_observed_at, last_observed_at
       ) VALUES (
         'fleet-two:200:class_b_hourly', 'fleet-two', 200, 'class_b_hourly',
         7, 5, 'acknowledged', 400, 500
       )`,
    ),
  ]);
}

function usageWindow(
  db: D1Database,
  fleetId: string,
  start: number,
  end: number,
  classA: number,
  classB: number,
  unclassified: number,
  payload: number,
  metadata: number,
): D1PreparedStatement {
  return db.prepare(
    `INSERT INTO r2_usage_windows (
       fleet_id, window_start, window_end, class_a_operations, class_b_operations,
       unclassified_operations, payload_bytes, metadata_bytes, observed_at
     ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
  ).bind(
    fleetId,
    start,
    end,
    classA,
    classB,
    unclassified,
    payload,
    metadata,
    end + 100,
  );
}
