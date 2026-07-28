import assert from "node:assert/strict";
import { Miniflare } from "npm:miniflare@4.20260721.0";
import cmcpWorker from "../control-plane/index.ts";
import { pollInstanceClaim } from "../control-plane/activation.ts";
import type { SessionUser } from "../control-plane/auth.ts";
import { sha256 } from "../control-plane/crypto.ts";
import { beginCredentialRotation } from "../control-plane/credentials.ts";
import {
  acknowledgeUsageAlert,
  changeManagedStorageSuspension,
  invalidateLazyShadowGapSession,
  markLazyShadowCorpusAdded,
  operatorAllowed,
  readOperatorSummary,
} from "../control-plane/operator.ts";
import { type NodeSession, persistLazyLeaseShadow } from "../control-plane/presence.ts";
import {
  ManagedStorageSoftSuspendedError,
  provisionManagedStorage,
} from "../control-plane/provisioning.ts";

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
    assert.equal(summary.pendingLazyShadowEvents, 0);
    assert.equal(summary.lazyShadowGaps, 0);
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
      storageOrigin: "managed_r2",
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
      storageOrigin: "managed_r2",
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
    assert.deepEqual(summary.lazyShadowEvents, []);
    assert.deepEqual(summary.lazyShadowGapDetails, []);
    assert.deepEqual(
      summary.productFunnel.map((stage) => [
        stage.stage,
        stage.subjectKind,
        stage.subjects,
      ]),
      [
        ["managed_start", "installation", 1],
        ["enrollment", "installation", 1],
        ["second_local_node", "fleet", 0],
        ["first_deploy", "fleet", 1],
        ["first_durable_cell", "fleet", 0],
        ["allowance_pressure", "fleet", 1],
        ["paid", "fleet", 0],
      ],
    );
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
    assert.match(page, /LAZY LEASES · SHADOW TRIAGE/);
    assert.match(page, /Lazy authority remains off by default/);
    assert.match(page, /PRODUCT FUNNEL · ADVISORY/);
    assert.match(page, /Managed start \(install proxy\)/);
    assert.match(page, /public installer downloads are not tracked/);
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

Deno.test("lazy-lease shadow triage requires a committed corpus case and is advisory", async () => {
  const miniflare = await testDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await seedOperatorState(db);
    await db.batch([
      db.prepare(
        `INSERT INTO lazy_lease_shadow_events (
           fleet_id, environment_id, installation_id, node_session_id,
           sequence, observed_at, snapshot_json, expected_json
         ) VALUES (
           'fleet-one', 'environment-one', 'installation-one', 'node-shadow-one',
           7, 700, ?, ?
         )`,
      ).bind(
        JSON.stringify({
          mode: "shadow",
          active_cells: 0,
          serving_cells: 0,
          idle_ms: 100,
          linger_ms: 0,
          lease_active: true,
          elapsed_since_ok_ms: 100,
          elapsed_since_renew_ms: 100,
          ttl_ms: 1_000,
          shadow_release_reported: false,
        }),
        JSON.stringify({
          shadow_release: true,
          authority_action: "hold",
        }),
      ),
      db.prepare(
        `INSERT INTO lazy_lease_shadow_gaps (
           fleet_id, environment_id, installation_id, node_session_id,
           dropped_count, first_observed_at, last_observed_at
         ) VALUES (
           'fleet-one', 'environment-one', 'installation-one', 'node-shadow-gap',
           2, 600, 800
         )`,
      ),
    ]);
    const env = { DB: db } as unknown as Env;
    const policy = {
      classAPerHour: 10_000,
      classBPerHour: 100_000,
      storedBytes: 1_000_000_000,
    };
    const before = await readOperatorSummary(db, 25, policy);
    assert.equal(before.pendingLazyShadowEvents, 1);
    assert.equal(before.lazyShadowGaps, 1);
    assert.deepEqual(
      before.lazyShadowEvents.map((event) => ({
        fleetId: event.fleetId,
        nodeSessionId: event.nodeSessionId,
        sequence: event.sequence,
      })),
      [{
        fleetId: "fleet-one",
        nodeSessionId: "node-shadow-one",
        sequence: 7,
      }],
    );
    assert.equal(before.lazyShadowGapDetails[0].droppedCount, 2);

    const crossOrigin = await markLazyShadowCorpusAdded(
      lazyShadowTriageRequest("node-shadow-one", 7, "canary idle release", "https://evil.test"),
      env,
      operator,
    );
    assert.equal(crossOrigin.status, 403);

    const invalidCase = await markLazyShadowCorpusAdded(
      lazyShadowTriageRequest("node-shadow-one", 7, "../not-a-case"),
      env,
      operator,
    );
    assert.equal(invalidCase.status, 400);

    const authorityBefore = await storagePolicyState(db, "fleet-one");
    const credentialBefore = await db.prepare(
      `SELECT credential_status, credential_id
         FROM instances WHERE id = 'installation-one'`,
    ).first<Record<string, unknown>>();
    const response = await markLazyShadowCorpusAdded(
      lazyShadowTriageRequest("node-shadow-one", 7, "canary idle release"),
      env,
      operator,
    );
    assert.equal(response.status, 303);
    const triaged = await db.prepare(
      `SELECT status, corpus_case, triaged_by
         FROM lazy_lease_shadow_events
        WHERE fleet_id = 'fleet-one'
          AND node_session_id = 'node-shadow-one' AND sequence = 7`,
    ).first<Record<string, unknown>>();
    assert.deepEqual(triaged, {
      status: "corpus_added",
      corpus_case: "canary idle release",
      triaged_by: operator.id,
    });
    assert.deepEqual(await storagePolicyState(db, "fleet-one"), authorityBefore);
    assert.deepEqual(
      await db.prepare(
        `SELECT credential_status, credential_id
           FROM instances WHERE id = 'installation-one'`,
      ).first<Record<string, unknown>>(),
      credentialBefore,
    );
    const audit = await db.prepare(
      `SELECT fleet_id, installation_id, actor_user_id, event, details_json
         FROM audit_events
        WHERE id = 'lazy_shadow_fleet-one_node-shadow-one_7'`,
    ).first<Record<string, unknown>>();
    assert.deepEqual(audit, {
      fleet_id: "fleet-one",
      installation_id: "installation-one",
      actor_user_id: operator.id,
      event: "lazy_lease_shadow_corpus_added",
      details_json: JSON.stringify({
        node_session_id: "node-shadow-one",
        sequence: 7,
        corpus_case: "canary idle release",
      }),
    });

    const replay = await markLazyShadowCorpusAdded(
      lazyShadowTriageRequest("node-shadow-one", 7, "canary idle release"),
      env,
      operator,
    );
    assert.equal(replay.status, 303);
    const conflicting = await markLazyShadowCorpusAdded(
      lazyShadowTriageRequest("node-shadow-one", 7, "different corpus case"),
      env,
      operator,
    );
    assert.equal(conflicting.status, 409);
    const after = await readOperatorSummary(db, 25, policy);
    assert.equal(after.pendingLazyShadowEvents, 0);
    assert.equal(after.lazyShadowGaps, 1, "overflow remains a separate soak blocker");

    const unconfirmedGap = await invalidateLazyShadowGapSession(
      lazyShadowGapRequest("node-shadow-gap", "node-shadow-replacement", "wrong"),
      env,
      operator,
    );
    assert.equal(unconfirmedGap.status, 400);
    const resolvedGap = await invalidateLazyShadowGapSession(
      lazyShadowGapRequest(
        "node-shadow-gap",
        "node-shadow-replacement",
        "node-shadow-gap",
      ),
      env,
      operator,
    );
    assert.equal(resolvedGap.status, 303);
    assert.deepEqual(
      await db.prepare(
        `SELECT status, replacement_node_session_id, resolved_by
           FROM lazy_lease_shadow_gaps
          WHERE fleet_id = 'fleet-one' AND node_session_id = 'node-shadow-gap'`,
      ).first<Record<string, unknown>>(),
      {
        status: "session_invalidated",
        replacement_node_session_id: "node-shadow-replacement",
        resolved_by: operator.id,
      },
    );
    const gapAudit = await db.prepare(
      `SELECT event, installation_id, details_json
         FROM audit_events
        WHERE id = 'lazy_shadow_gap_fleet-one_node-shadow-gap'`,
    ).first<Record<string, unknown>>();
    assert.deepEqual(gapAudit, {
      event: "lazy_lease_shadow_gap_session_invalidated",
      installation_id: "installation-one",
      details_json: JSON.stringify({
        node_session_id: "node-shadow-gap",
        replacement_node_session_id: "node-shadow-replacement",
      }),
    });
    const final = await readOperatorSummary(db, 25, policy);
    assert.equal(final.lazyShadowGaps, 0);
    await persistLazyLeaseShadow(
      db,
      lazyShadowNode("node-shadow-gap"),
      [],
      3,
      900,
    );
    assert.deepEqual(
      await db.prepare(
        `SELECT dropped_count, status, replacement_node_session_id, resolved_at, resolved_by
           FROM lazy_lease_shadow_gaps
          WHERE fleet_id = 'fleet-one' AND node_session_id = 'node-shadow-gap'`,
      ).first<Record<string, unknown>>(),
      {
        dropped_count: 3,
        status: "open",
        replacement_node_session_id: null,
        resolved_at: null,
        resolved_by: null,
      },
      "a later overflow on the invalidated session must reopen the blocker",
    );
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

function lazyShadowTriageRequest(
  nodeSessionId: string,
  sequence: number,
  corpusCase: string,
  origin = "https://celld.dev",
): Request {
  return new Request("https://celld.dev/control/operator/lazy-shadow/corpus", {
    method: "POST",
    headers: { Origin: origin },
    body: new URLSearchParams({
      fleet_id: "fleet-one",
      node_session_id: nodeSessionId,
      sequence: String(sequence),
      corpus_case: corpusCase,
    }),
  });
}

function lazyShadowGapRequest(
  nodeSessionId: string,
  replacementNodeSessionId: string,
  confirmation: string,
  origin = "https://celld.dev",
): Request {
  return new Request("https://celld.dev/control/operator/lazy-shadow/gap", {
    method: "POST",
    headers: { Origin: origin },
    body: new URLSearchParams({
      fleet_id: "fleet-one",
      node_session_id: nodeSessionId,
      replacement_node_session_id: replacementNodeSessionId,
      confirmation,
    }),
  });
}

function lazyShadowNode(nodeSessionId: string): NodeSession {
  return {
    fleetId: "fleet-one",
    nodeSessionId,
    installationId: "installation-one",
    environmentId: "environment-one",
    advertise: "127.0.0.1:8080",
    listen: "127.0.0.1:8080",
    version: "test",
    connectedAt: 1,
    updatedAt: 1,
    serving: false,
    ownedCells: 0,
    leaseActive: true,
    leaseActiveCells: 0,
    leaseActiveMs: 1,
    leaseClassAWrites: 1,
    leaseClassBReads: 1,
    leaseShadow: null,
    activity: {
      acquired: 0,
      proxied: 0,
      expiredOwnerLeases: 0,
      restored: 0,
      advancedEpochs: 0,
    },
  };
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
      "0014_lazy_lease_shadow_triage.sql",
      "0015_product_funnel.sql",
      "0016_byo_storage.sql",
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
    db.prepare(
      `INSERT INTO product_funnel_events (
         id, stage, subject_kind, subject_id, fleet_id, installation_id,
         source, source_event_id, occurred_at, recorded_at
       ) VALUES
         (
           'managed_start:installation:installation-one', 'managed_start',
           'installation', 'installation-one', NULL, 'installation-one',
           'test', 'claim-one', 10, 10
         ),
         (
           'enrollment:installation:installation-one', 'enrollment',
           'installation', 'installation-one', 'fleet-one', 'installation-one',
           'test', 'claim-one', 20, 20
         ),
         (
           'first_deploy:fleet:fleet-one', 'first_deploy',
           'fleet', 'fleet-one', 'fleet-one', NULL,
           'test', 'deployment-one', 30, 30
         ),
         (
           'allowance_pressure:fleet:fleet-one', 'allowance_pressure',
           'fleet', 'fleet-one', 'fleet-one', NULL,
           'test', 'alert-one', 40, 40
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
