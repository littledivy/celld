import assert from "node:assert/strict";
import { Miniflare } from "npm:miniflare@4.20260721.0";
import cmcpWorker from "../src/index.ts";
import type { SessionUser } from "../src/auth.ts";
import { sha256 } from "../src/crypto.ts";
import { acknowledgeUsageAlert, operatorAllowed, readOperatorSummary } from "../src/operator.ts";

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

function acknowledgementRequest(alertId: string, origin: string): Request {
  return new Request("https://celld.dev/control/operator/alerts/ack", {
    method: "POST",
    headers: { Origin: origin },
    body: new URLSearchParams({ alert_id: alertId }),
  });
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
