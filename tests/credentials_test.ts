import assert from "node:assert/strict";
import { Miniflare } from "npm:miniflare@4.20260721.0";
import {
  admitManagedStorageBeta,
  approveInstanceClaim,
  cleanupAbandonedProvisioning,
  pollInstanceClaim,
} from "../control-plane/activation.ts";
import { agentPrincipal, handleAgentRequest } from "../control-plane/agent.ts";
import type { SessionUser } from "../control-plane/auth.ts";
import {
  acknowledgeCredentialHandoff,
  beginCredentialRotation,
  cleanupAbandonedCredentialRotations,
  nextCredentialRotation,
  revokeInstallation,
} from "../control-plane/credentials.ts";
import { sha256 } from "../control-plane/crypto.ts";

const user: SessionUser = {
  id: "user-credential-test",
  email: "credential@example.com",
  name: "Credential Test",
  pictureUrl: null,
  expiresAt: Date.now() + 60_000,
};

Deno.test("credential rotation is two-phase, retry-safe, and revocable", async () => {
  const miniflare = new Miniflare({
    compatibilityDate: "2026-07-24",
    modules: true,
    script: "export default { fetch() { return new Response('ok'); } }",
    d1Databases: { DB: `credential-test-${crypto.randomUUID()}` },
  });
  try {
    const db = await miniflare.getD1Database("DB");
    await applyMigrations(db);

    const oldToken = "old-installation-control-token";
    const oldCredential = "old-provider-credential";
    const replacementCredential = "replacement-provider-credential";
    const installationId = "inst_credential_test";
    const fleetId = "fleet_credential_test";
    const environmentId = "environment_credential_test";
    const now = Date.now();
    await db.batch([
      db.prepare(
        `INSERT INTO users (
           id, google_sub, email, email_verified, name, created_at, updated_at
         ) VALUES (?, ?, ?, 1, ?, ?, ?)`,
      ).bind(user.id, "google-credential-test", user.email, user.name, now, now),
      db.prepare(
        "INSERT INTO fleets (id, owner_user_id, name, created_at) VALUES (?, ?, ?, ?)",
      ).bind(fleetId, user.id, "Credential fleet", now),
      db.prepare(
        "INSERT INTO environments (id, fleet_id, slug, created_at) VALUES (?, ?, 'prod', ?)",
      ).bind(environmentId, fleetId, now),
      db.prepare(
        `INSERT INTO instances (
           id, fleet_id, environment_id, name, token_hash, credential_id,
           credential_status, credential_version, created_at, connected_at, last_seen_at
         ) VALUES (?, ?, ?, 'Credential laptop', ?, ?, 'active', 1, ?, ?, ?)`,
      ).bind(
        installationId,
        fleetId,
        environmentId,
        await sha256(oldToken),
        oldCredential,
        now,
        now,
        now,
      ),
    ]);

    let finalizeFailures = 1;
    const provisionerCalls: Array<{ path: string; body: Record<string, unknown> }> = [];
    const provisioner = {
      fetch: async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
        const request = new Request(input, init);
        const path = new URL(request.url).pathname;
        const body = await request.json<Record<string, unknown>>();
        provisionerCalls.push({ path, body });
        if (path === "/rotate") {
          return Response.json({
            handoff_id: body.operation_id,
            bucket: "cells-fleet-credential-test",
            endpoint: "https://account.r2.cloudflarestorage.com",
            region: "auto",
            credential_id: replacementCredential,
            access_key_id: replacementCredential,
            secret_access_key: "replacement-secret-delivered-once",
          });
        }
        if (path === "/finalize" && finalizeFailures-- > 0) {
          return Response.json({ error: "temporary_provider_failure" }, { status: 503 });
        }
        if (path === "/finalize" || path === "/cancel" || path === "/revoke") {
          return Response.json({ ok: true });
        }
        return Response.json({ error: "unexpected_operation" }, { status: 404 });
      },
    };
    const env = {
      DB: db,
      PROVISIONER: provisioner,
      SESSION_SECRET: "credential-test-session-secret-at-least-32-bytes",
    } as unknown as Env;

    const wrongConfirmation = await beginCredentialRotation(
      formRequest(`/control/installations/${installationId}/rotate`, "wrong-installation"),
      env,
      user,
      installationId,
    );
    assert.equal(wrongConfirmation.status, 400);
    assert.equal(provisionerCalls.length, 0);

    const started = await beginCredentialRotation(
      formRequest(`/control/installations/${installationId}/rotate`, installationId),
      env,
      user,
      installationId,
    );
    assert.equal(started.status, 303);
    assert.equal(provisionerCalls.filter((call) => call.path === "/rotate").length, 1);
    assert.equal(provisionerCalls[0].body.credential_id, oldCredential);

    const staged = await nextCredentialRotation(env, {
      instanceId: installationId,
      fleetId,
      environmentId,
    });
    assert.equal(staged.status, 200);
    const replacement = await staged.json<{
      credential_handoff_id: string;
      credential_version: number;
      instance_token: string;
      access_key_id: string;
      secret_access_key: string;
    }>();
    assert.equal(replacement.credential_version, 2);
    assert.equal(replacement.access_key_id, replacementCredential);
    assert.equal(replacement.secret_access_key, "replacement-secret-delivered-once");
    assert.equal(provisionerCalls.filter((call) => call.path === "/rotate").length, 2);

    const oldPrincipal = await authenticate(env, oldToken);
    const pendingPrincipal = await authenticate(env, replacement.instance_token);
    assert.equal(oldPrincipal?.instanceId, installationId);
    assert.equal(pendingPrincipal?.instanceId, installationId);

    await assert.rejects(
      acknowledgeCredentialHandoff(
        env,
        pendingPrincipal!,
        replacement.credential_handoff_id,
      ),
      /finalization returned HTTP 503/,
    );
    const afterFailedFinalize = await db.prepare(
      "SELECT credential_status, credential_id FROM instances WHERE id = ?",
    ).bind(installationId).first<{
      credential_status: string;
      credential_id: string;
    }>();
    assert.deepEqual(afterFailedFinalize, {
      credential_status: "rotating",
      credential_id: oldCredential,
    });
    assert.equal((await authenticate(env, oldToken))?.instanceId, installationId);
    assert.equal(
      (await authenticate(env, replacement.instance_token))?.instanceId,
      installationId,
    );

    await acknowledgeCredentialHandoff(
      env,
      pendingPrincipal!,
      replacement.credential_handoff_id,
    );
    const rotated = await db.prepare(
      `SELECT credential_status, credential_id, credential_version,
              pending_credential_id, pending_token_hash, last_credential_handoff_id
         FROM instances WHERE id = ?`,
    ).bind(installationId).first<Record<string, unknown>>();
    assert.deepEqual(rotated, {
      credential_status: "active",
      credential_id: replacementCredential,
      credential_version: 2,
      pending_credential_id: null,
      pending_token_hash: null,
      last_credential_handoff_id: replacement.credential_handoff_id,
    });
    assert.equal(await authenticate(env, oldToken), null);
    assert.equal(
      (await authenticate(env, replacement.instance_token))?.instanceId,
      installationId,
    );

    // An ambiguous ACK retry is a no-op and does not finalize or audit twice.
    const finalizeCount = provisionerCalls.filter((call) => call.path === "/finalize").length;
    await acknowledgeCredentialHandoff(
      env,
      pendingPrincipal!,
      replacement.credential_handoff_id,
    );
    assert.equal(
      provisionerCalls.filter((call) => call.path === "/finalize").length,
      finalizeCount,
    );
    const rotationAudits = await db.prepare(
      `SELECT COUNT(*) AS count FROM audit_events
        WHERE installation_id = ? AND event = 'installation_credential_rotated'`,
    ).bind(installationId).first<{ count: number }>();
    assert.equal(rotationAudits?.count, 1);

    const revoked = await revokeInstallation(
      formRequest(`/control/installations/${installationId}/revoke`, installationId),
      env,
      user,
      installationId,
    );
    assert.equal(revoked.status, 303);
    const revokeCalls = provisionerCalls.filter((call) => call.path === "/revoke");
    assert.equal(revokeCalls.length, 1);
    assert.equal(revokeCalls[0].body.credential_id, replacementCredential);
    assert.equal(await authenticate(env, replacement.instance_token), null);

    const revokedAgain = await revokeInstallation(
      formRequest(`/control/installations/${installationId}/revoke`, installationId),
      env,
      user,
      installationId,
    );
    assert.equal(revokedAgain.status, 303);
    assert.equal(provisionerCalls.filter((call) => call.path === "/revoke").length, 1);
    const cancelCountBeforeCleanup = provisionerCalls.filter((call) =>
      call.path === "/cancel"
    ).length;

    const abandonedId = "inst_abandoned_test";
    await insertInstallation(
      db,
      abandonedId,
      fleetId,
      environmentId,
      "abandoned-control-token",
      "abandoned-old-provider-credential",
      now,
    );
    const abandonedStarted = await beginCredentialRotation(
      formRequest(`/control/installations/${abandonedId}/rotate`, abandonedId),
      env,
      user,
      abandonedId,
    );
    assert.equal(abandonedStarted.status, 303);
    const cleanupNow = now + 48 * 60 * 60 * 1000;
    await db.prepare(
      "UPDATE instances SET rotation_started_at = ? WHERE id = ?",
    ).bind(now, abandonedId).run();
    assert.deepEqual(
      await cleanupAbandonedCredentialRotations(env, cleanupNow),
      { cleaned: 1, failed: 0 },
    );
    const abandoned = await db.prepare(
      `SELECT credential_status, credential_id, pending_credential_id,
              rotation_operation_id, rotation_delivered_at
         FROM instances WHERE id = ?`,
    ).bind(abandonedId).first<Record<string, unknown>>();
    assert.deepEqual(abandoned, {
      credential_status: "active",
      credential_id: "abandoned-old-provider-credential",
      pending_credential_id: null,
      rotation_operation_id: null,
      rotation_delivered_at: null,
    });
    assert.equal(
      provisionerCalls.filter((call) => call.path === "/cancel").length,
      cancelCountBeforeCleanup + 1,
    );

    const deliveredId = "inst_delivered_test";
    await insertInstallation(
      db,
      deliveredId,
      fleetId,
      environmentId,
      "delivered-control-token",
      "delivered-old-provider-credential",
      now,
    );
    const deliveredStarted = await beginCredentialRotation(
      formRequest(`/control/installations/${deliveredId}/rotate`, deliveredId),
      env,
      user,
      deliveredId,
    );
    assert.equal(deliveredStarted.status, 303);
    const deliveredResponse = await nextCredentialRotation(env, {
      instanceId: deliveredId,
      fleetId,
      environmentId,
    });
    assert.equal(deliveredResponse.status, 200);
    await db.prepare(
      "UPDATE instances SET rotation_started_at = ? WHERE id = ?",
    ).bind(now, deliveredId).run();
    assert.deepEqual(
      await cleanupAbandonedCredentialRotations(env, cleanupNow),
      { cleaned: 0, failed: 0 },
    );
    const delivered = await db.prepare(
      `SELECT credential_status, rotation_delivered_at
         FROM instances WHERE id = ?`,
    ).bind(deliveredId).first<{
      credential_status: string;
      rotation_delivered_at: number | null;
    }>();
    assert.equal(delivered?.credential_status, "rotating");
    assert.ok((delivered?.rotation_delivered_at ?? 0) > 0);
    assert.equal(
      provisionerCalls.filter((call) => call.path === "/cancel").length,
      cancelCountBeforeCleanup + 1,
    );

    const wrongAgentRevoke = await handleAgentRequest(
      agentRequest(
        "/api/agent/credentials/revoke",
        "delivered-control-token",
        { installation_id: "wrong-installation" },
      ),
      env,
    );
    assert.equal(wrongAgentRevoke?.status, 400);
    const revokeCountBefore = provisionerCalls.filter((call) => call.path === "/revoke").length;
    const agentRevoke = await handleAgentRequest(
      agentRequest(
        "/api/agent/credentials/revoke",
        "delivered-control-token",
        { installation_id: deliveredId },
      ),
      env,
    );
    assert.equal(agentRevoke?.status, 200);
    assert.equal(
      provisionerCalls.filter((call) => call.path === "/revoke").length,
      revokeCountBefore + 2,
    );
    assert.equal(await authenticate(env, "delivered-control-token"), null);
    const revokeRetry = await handleAgentRequest(
      agentRequest(
        "/api/agent/credentials/revoke",
        "delivered-control-token",
        { installation_id: deliveredId },
      ),
      env,
    );
    assert.equal(revokeRetry?.status, 200);
    assert.equal(
      provisionerCalls.filter((call) => call.path === "/revoke").length,
      revokeCountBefore + 2,
    );
    const revokedHeartbeat = await handleAgentRequest(
      agentRequest(
        "/api/agent/heartbeat",
        "delivered-control-token",
        {},
      ),
      env,
    );
    assert.equal(revokedHeartbeat?.status, 401);
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("approved re-enrollment rotates a disclose-once managed credential", async () => {
  const miniflare = new Miniflare({
    compatibilityDate: "2026-07-24",
    modules: true,
    script: "export default { fetch() { return new Response('ok'); } }",
    d1Databases: { DB: `credential-reenrollment-${crypto.randomUUID()}` },
  });
  try {
    const db = await miniflare.getD1Database("DB");
    await applyMigrations(db);
    const now = Date.now();
    const fleetId = "fleet_reenrollment_test";
    const environmentId = "environment_reenrollment_test";
    const installationId = "inst_reenrollment_test";
    const oldToken = "reenrollment-old-control-token";
    await db.batch([
      db.prepare(
        `INSERT INTO users (
           id, google_sub, email, email_verified, name, created_at, updated_at
         ) VALUES (?, ?, ?, 1, ?, ?, ?)`,
      ).bind(user.id, "google-reenrollment", user.email, user.name, now, now),
      db.prepare(
        `INSERT INTO fleets (
           id, owner_user_id, name, created_at, storage_status,
           bucket_name, bucket_endpoint, bucket_region, provisioned_at
         ) VALUES (?, ?, ?, ?, 'ready', ?, ?, 'auto', ?)`,
      ).bind(
        fleetId,
        user.id,
        "Re-enrollment fleet",
        now,
        "cells-reenrollment-test",
        "https://account.r2.cloudflarestorage.com",
        now,
      ),
      db.prepare(
        "INSERT INTO environments (id, fleet_id, slug, created_at) VALUES (?, ?, 'prod', ?)",
      ).bind(environmentId, fleetId, now),
    ]);
    await insertInstallation(
      db,
      installationId,
      fleetId,
      environmentId,
      oldToken,
      "reenrollment-old-provider-credential",
      now,
    );
    const claim = await insertPendingClaim(
      db,
      "claim_reenrollment_test",
      installationId,
      "reenrollment-device-code",
      "reenrollment-browser-code",
      now,
    );

    const calls: Array<{ path: string; body: Record<string, unknown> }> = [];
    const env = {
      DB: db,
      SESSION_SECRET: "reenrollment-session-secret-at-least-32-bytes",
      MANAGED_STORAGE_ALLOWLIST: "*",
      MANAGED_STORAGE_BETA_MAX_FLEETS: "25",
      PROVISIONER: {
        fetch: async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
          const request = new Request(input, init);
          const path = new URL(request.url).pathname;
          const body = await request.json<Record<string, unknown>>();
          calls.push({ path, body });
          if (path === "/rotate") {
            return Response.json({
              handoff_id: body.operation_id,
              bucket: "cells-reenrollment-test",
              endpoint: "https://account.r2.cloudflarestorage.com",
              region: "auto",
              credential_id: "reenrollment-new-provider-credential",
              access_key_id: "reenrollment-new-provider-credential",
              secret_access_key: "reenrollment-new-provider-secret",
            });
          }
          if (path === "/finalize") return Response.json({ ok: true });
          return Response.json({ error: "unexpected_operation" }, { status: 404 });
        },
      },
    } as unknown as Env;

    const approval = await approveInstanceClaim(
      approvalRequest("reenrollment-browser-code"),
      env,
      user,
    );
    assert.equal(approval.status, 303);
    assert.equal(
      calls.some((call) => call.path === "/provision"),
      false,
      "a disclose-once initial handoff must not be replayed",
    );

    const poll = await pollInstanceClaim(claimPollRequest(claim.deviceCode), env);
    assert.equal(poll.status, 200);
    const replacement = await poll.json<{
      status: string;
      credential_handoff_id: string;
      credential_version: number;
      instance_token: string;
      access_key_id: string;
      secret_access_key: string;
    }>();
    assert.equal(replacement.status, "connected");
    assert.equal(replacement.credential_version, 2);
    assert.equal(replacement.access_key_id, "reenrollment-new-provider-credential");
    assert.equal(replacement.secret_access_key, "reenrollment-new-provider-secret");
    assert.deepEqual(calls.map((call) => call.path), ["/rotate"]);

    const pendingPrincipal = await authenticate(env, replacement.instance_token);
    assert.equal(pendingPrincipal?.instanceId, installationId);
    assert.equal((await authenticate(env, oldToken))?.instanceId, installationId);
    await acknowledgeCredentialHandoff(
      env,
      pendingPrincipal!,
      replacement.credential_handoff_id,
    );

    assert.deepEqual(
      await db.prepare(
        `SELECT credential_status, credential_id, credential_version,
                pending_credential_id, pending_token_hash
           FROM instances WHERE id = ?`,
      ).bind(installationId).first(),
      {
        credential_status: "active",
        credential_id: "reenrollment-new-provider-credential",
        credential_version: 2,
        pending_credential_id: null,
        pending_token_hash: null,
      },
    );
    assert.equal(await authenticate(env, oldToken), null);
    assert.equal(
      (await authenticate(env, replacement.instance_token))?.instanceId,
      installationId,
    );
    assert.deepEqual(calls.map((call) => call.path), ["/rotate", "/finalize"]);
    assert.deepEqual(
      await db.prepare(
        "SELECT status FROM instance_claims WHERE id = ?",
      ).bind(claim.claimId).first(),
      { status: "consumed" },
    );

    const moved = await insertPendingClaim(
      db,
      "claim_reenrollment_moved",
      installationId,
      "reenrollment-moved-device-code",
      "reenrollment-moved-browser-code",
      now,
    );
    assert.equal(
      (await approveInstanceClaim(
        approvalRequest("reenrollment-moved-browser-code", "staging"),
        env,
        user,
      )).status,
      303,
    );
    const movedPoll = await pollInstanceClaim(
      claimPollRequest(moved.deviceCode),
      env,
    );
    assert.equal(movedPoll.status, 409);
    assert.deepEqual(await movedPoll.json(), {
      status: "reconnect_required",
      error: "installation_environment_mismatch",
      message: 'This installation is already enrolled in environment "prod". ' +
        "Retry with `celld connect --env prod --force`, or revoke the installation " +
        "in the control panel before enrolling it elsewhere.",
    });
    assert.deepEqual(calls.map((call) => call.path), ["/rotate", "/finalize"]);
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("managed revocation cancels provisioning before a credential ID exists", async () => {
  const miniflare = new Miniflare({
    compatibilityDate: "2026-07-24",
    modules: true,
    script: "export default { fetch() { return new Response('ok'); } }",
    d1Databases: { DB: `credential-cancel-test-${crypto.randomUUID()}` },
  });
  try {
    const db = await miniflare.getD1Database("DB");
    await applyMigrations(db);
    const now = Date.now();
    const fleetId = "fleet_pending_credential";
    const environmentId = "environment_pending_credential";
    const installationId = "inst_pending_credential";
    await db.batch([
      db.prepare(
        `INSERT INTO users (
           id, google_sub, email, email_verified, name, created_at, updated_at
         ) VALUES (?, ?, ?, 1, ?, ?, ?)`,
      ).bind(user.id, "google-pending-credential", user.email, user.name, now, now),
      db.prepare(
        "INSERT INTO fleets (id, owner_user_id, name, created_at) VALUES (?, ?, ?, ?)",
      ).bind(fleetId, user.id, "Pending credential fleet", now),
      db.prepare(
        "INSERT INTO environments (id, fleet_id, slug, created_at) VALUES (?, ?, 'prod', ?)",
      ).bind(environmentId, fleetId, now),
      db.prepare(
        `INSERT INTO instances (
           id, fleet_id, environment_id, name, token_hash, credential_id,
           credential_status, credential_version, created_at, connected_at, last_seen_at
         ) VALUES (?, ?, ?, 'Pending credential laptop', ?, NULL, 'active', 1, ?, ?, ?)`,
      ).bind(
        installationId,
        fleetId,
        environmentId,
        await sha256("pending-control-token"),
        now,
        now,
        now,
      ),
    ]);

    const calls: string[] = [];
    const env = {
      DB: db,
      PROVISIONER: {
        fetch(input: RequestInfo | URL): Promise<Response> {
          calls.push(new URL(new Request(input).url).pathname);
          return Promise.resolve(Response.json({ ok: true }));
        },
      },
    } as unknown as Env;
    const response = await revokeInstallation(
      formRequest(`/control/installations/${installationId}/revoke`, installationId),
      env,
      user,
      installationId,
    );
    assert.equal(response.status, 303);
    assert.deepEqual(calls, ["/cancel"]);
    assert.deepEqual(
      await db.prepare(
        "SELECT credential_status FROM instances WHERE id = ?",
      ).bind(installationId).first(),
      { credential_status: "revoked" },
    );
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("initial provisioning cleanup only cancels a never-delivered handoff", async () => {
  const miniflare = new Miniflare({
    compatibilityDate: "2026-07-24",
    modules: true,
    script: "export default { fetch() { return new Response('ok'); } }",
    d1Databases: { DB: `provisioning-cleanup-test-${crypto.randomUUID()}` },
  });
  try {
    const db = await miniflare.getD1Database("DB");
    await applyMigrations(db);
    const now = Date.now();
    await db.prepare(
      `INSERT INTO users (
         id, google_sub, email, email_verified, name, created_at, updated_at
       ) VALUES (?, ?, ?, 1, ?, ?, ?)`,
    ).bind(user.id, "google-provisioning-cleanup", user.email, user.name, now, now).run();

    const calls: Array<{ path: string; body: Record<string, unknown> }> = [];
    const provisioner = {
      fetch: async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
        const request = new Request(input, init);
        const path = new URL(request.url).pathname;
        const body = await request.json<Record<string, unknown>>();
        calls.push({ path, body });
        if (path === "/provision") {
          const installationId = String(body.installation_id);
          return Response.json({
            handoff_id: body.operation_id,
            bucket: "cells-provisioning-cleanup",
            endpoint: "https://account.r2.cloudflarestorage.com",
            region: "auto",
            credential_id: `provider-${installationId}`,
            access_key_id: `access-${installationId}`,
            secret_access_key: `secret-${installationId}`,
          });
        }
        if (path === "/cancel") return Response.json({ ok: true });
        return Response.json({ error: "unexpected_operation" }, { status: 404 });
      },
    };
    const env = {
      DB: db,
      PROVISIONER: provisioner,
      SESSION_SECRET: "provisioning-cleanup-session-secret-at-least-32-bytes",
      MANAGED_STORAGE_ALLOWLIST: "*",
      MANAGED_STORAGE_BETA_MAX_FLEETS: "25",
    } as unknown as Env;

    const abandoned = await insertPendingClaim(
      db,
      "claim_abandoned_provisioning",
      "inst_abandoned_provisioning",
      "abandoned-device-code",
      "abandoned-browser-code",
      now,
    );
    const approved = await approveInstanceClaim(
      approvalRequest("abandoned-browser-code"),
      env,
      user,
    );
    assert.equal(approved.status, 303);
    assert.equal(calls.filter((call) => call.path === "/provision").length, 1);
    const staged = await db.prepare(
      `SELECT status, credential_delivery_started_at
         FROM instance_claims WHERE id = ?`,
    ).bind(abandoned.claimId).first<Record<string, unknown>>();
    assert.deepEqual(staged, {
      status: "approved",
      credential_delivery_started_at: null,
    });

    const cleanupNow = now + 48 * 60 * 60 * 1000;
    await db.prepare(
      "UPDATE instance_claims SET approved_at = ? WHERE id = ?",
    ).bind(now, abandoned.claimId).run();
    assert.deepEqual(
      await cleanupAbandonedProvisioning(env, cleanupNow),
      { cleaned: 1, failed: 0 },
    );
    assert.equal(calls.filter((call) => call.path === "/cancel").length, 1);
    const abandonedPoll = await pollInstanceClaim(
      claimPollRequest(abandoned.deviceCode),
      env,
    );
    assert.equal(abandonedPoll.status, 410);
    assert.deepEqual(await abandonedPoll.json(), { status: "abandoned" });

    const delivered = await insertPendingClaim(
      db,
      "claim_delivered_provisioning",
      "inst_delivered_provisioning",
      "delivered-device-code",
      "delivered-browser-code",
      now,
    );
    assert.equal(
      (await approveInstanceClaim(
        approvalRequest("delivered-browser-code"),
        env,
        user,
      )).status,
      303,
    );
    const delivery = await pollInstanceClaim(
      claimPollRequest(delivered.deviceCode),
      env,
    );
    assert.equal(delivery.status, 200);
    const payload = await delivery.json<{
      status: string;
      instance_id: string;
      secret_access_key: string;
    }>();
    assert.equal(payload.status, "connected");
    assert.equal(payload.instance_id, delivered.installationId);
    assert.equal(
      payload.secret_access_key,
      `secret-${delivered.installationId}`,
    );
    await db.prepare(
      "UPDATE instance_claims SET approved_at = ? WHERE id = ?",
    ).bind(now, delivered.claimId).run();
    assert.deepEqual(
      await cleanupAbandonedProvisioning(env, cleanupNow),
      { cleaned: 0, failed: 0 },
    );
    assert.equal(calls.filter((call) => call.path === "/cancel").length, 1);
    const deliveredMarker = await db.prepare(
      `SELECT credential_delivery_started_at, provisioning_cleanup_started_at
         FROM instance_claims WHERE id = ?`,
    ).bind(delivered.claimId).first<{
      credential_delivery_started_at: number | null;
      provisioning_cleanup_started_at: number | null;
    }>();
    assert.ok((deliveredMarker?.credential_delivery_started_at ?? 0) > 0);
    assert.equal(deliveredMarker?.provisioning_cleanup_started_at, null);
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("managed storage beta admission is atomic and durable", async () => {
  const miniflare = new Miniflare({
    compatibilityDate: "2026-07-24",
    modules: true,
    script: "export default { fetch() { return new Response('ok'); } }",
    d1Databases: { DB: `beta-admission-${crypto.randomUUID()}` },
  });
  try {
    const db = await miniflare.getD1Database("DB");
    await applyMigrations(db);
    const now = Date.now();
    const users = ["beta-user-a", "beta-user-b", "beta-user-c"];
    await db.batch(
      users.map((id) =>
        db.prepare(
          `INSERT INTO users (
             id, google_sub, email, email_verified, created_at, updated_at
           ) VALUES (?, ?, ?, 1, ?, ?)`,
        ).bind(id, `google-${id}`, `${id}@example.com`, now, now)
      ),
    );

    const admitted = await Promise.all(
      users.map((id) => admitManagedStorageBeta(db, id, "2", now)),
    );
    assert.equal(admitted.filter(Boolean).length, 2);
    const admittedUser = users[admitted.findIndex(Boolean)];
    const deniedUser = users[admitted.findIndex((value) => !value)];
    assert.equal(
      await admitManagedStorageBeta(db, admittedUser, "1", now + 1),
      true,
      "an existing admission survives a lower future cohort cap",
    );
    assert.equal(
      await admitManagedStorageBeta(db, deniedUser, "2", now + 1),
      false,
      "a denied account cannot race past the full cohort",
    );
    assert.deepEqual(
      await db.prepare(
        "SELECT COUNT(*) AS count FROM managed_storage_beta_admissions",
      ).first<{ count: number }>(),
      { count: 2 },
    );

    const deniedClaim = await insertPendingClaim(
      db,
      "claim_beta_capacity_denied",
      "inst_beta_capacity_denied",
      "beta-capacity-device-code",
      "beta-capacity-browser-code",
      now,
    );
    let provisionerCalls = 0;
    const denied = await approveInstanceClaim(
      approvalRequest("beta-capacity-browser-code"),
      {
        DB: db,
        MANAGED_STORAGE_ALLOWLIST: "*",
        MANAGED_STORAGE_BETA_MAX_FLEETS: "2",
        PROVISIONER: {
          fetch(): Promise<Response> {
            provisionerCalls++;
            return Promise.resolve(Response.json({ error: "must_not_run" }, { status: 500 }));
          },
        },
      } as unknown as Env,
      {
        id: deniedUser,
        email: `${deniedUser}@example.com`,
        name: "Denied Beta User",
        pictureUrl: null,
        expiresAt: now + 60_000,
      },
    );
    assert.equal(denied.status, 503);
    assert.equal(provisionerCalls, 0);
    assert.equal(
      await db.prepare("SELECT id FROM fleets WHERE owner_user_id = ?")
        .bind(deniedUser)
        .first(),
      null,
    );
    assert.deepEqual(
      await db.prepare("SELECT status FROM instance_claims WHERE id = ?")
        .bind(deniedClaim.claimId)
        .first(),
      { status: "pending" },
    );
  } finally {
    await miniflare.dispose();
  }
});

async function applyMigrations(db: D1Database): Promise<void> {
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
      "0015_product_funnel.sql",
      "0016_byo_storage.sql",
    ]
  ) {
    const sql = await Deno.readTextFile(
      new URL(`../migrations/${migration}`, import.meta.url),
    );
    for (
      const statement of sql.split(";").map((value) => value.trim()).filter(Boolean)
    ) {
      await db.prepare(statement).run();
    }
  }
}

async function insertPendingClaim(
  db: D1Database,
  claimId: string,
  installationId: string,
  deviceCode: string,
  browserCode: string,
  now: number,
): Promise<{
  claimId: string;
  installationId: string;
  deviceCode: string;
}> {
  await db.prepare(
    `INSERT INTO instance_claims (
       id, device_code_hash, browser_code_hash, instance_id, instance_name,
       requested_environment, version, platform, status, created_at, expires_at
     ) VALUES (?, ?, ?, ?, 'Cleanup laptop', 'prod', '0.0.0',
               'darwin-arm64', 'pending', ?, ?)`,
  ).bind(
    claimId,
    await sha256(deviceCode),
    await sha256(browserCode),
    installationId,
    now,
    now + 10 * 60 * 1000,
  ).run();
  return { claimId, installationId, deviceCode };
}

async function insertInstallation(
  db: D1Database,
  installationId: string,
  fleetId: string,
  environmentId: string,
  token: string,
  credentialId: string,
  now: number,
): Promise<void> {
  await db.prepare(
    `INSERT INTO instances (
       id, fleet_id, environment_id, name, token_hash, credential_id,
       credential_status, credential_version, created_at, connected_at, last_seen_at
     ) VALUES (?, ?, ?, 'Credential test', ?, ?, 'active', 1, ?, ?, ?)`,
  ).bind(
    installationId,
    fleetId,
    environmentId,
    await sha256(token),
    credentialId,
    now,
    now,
    now,
  ).run();
}

function approvalRequest(browserCode: string, environment = "prod"): Request {
  return new Request("https://celld.dev/control/connect", {
    method: "POST",
    headers: {
      "Content-Type": "application/x-www-form-urlencoded",
      Origin: "https://celld.dev",
    },
    body: new URLSearchParams({ code: browserCode, environment }),
  });
}

function claimPollRequest(deviceCode: string): Request {
  return new Request("https://celld.dev/api/instances/claims/token", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ device_code: deviceCode }),
  });
}

function formRequest(path: string, confirmation: string): Request {
  return new Request(`https://celld.dev${path}`, {
    method: "POST",
    headers: {
      "Content-Type": "application/x-www-form-urlencoded",
      Origin: "https://celld.dev",
    },
    body: new URLSearchParams({ confirmation }),
  });
}

function authenticate(env: Env, token: string) {
  return agentPrincipal(
    new Request("https://celld.dev/api/agent/heartbeat", {
      headers: { Authorization: `Bearer ${token}` },
    }),
    env,
  );
}

function agentRequest(path: string, token: string, body: unknown): Request {
  return new Request(`https://celld.dev${path}`, {
    method: "POST",
    headers: {
      Authorization: `Bearer ${token}`,
      "Content-Type": "application/json",
    },
    body: JSON.stringify(body),
  });
}

// audit-2026-07-25: instances.id is a global primary key and the claim's
// instance_id arrives from an unauthenticated caller, so claim consumption
// used to re-point a victim's row at the attacker's fleet — killing their
// agent token and orphaning their live R2 credential out of every revocation
// path. The fix shipped without a test that attempts the attack; this is it.
Deno.test("a claim cannot capture an installation enrolled in another fleet", async () => {
  const miniflare = new Miniflare({
    compatibilityDate: "2026-07-24",
    modules: true,
    script: "export default { fetch() { return new Response('ok'); } }",
    d1Databases: { DB: `takeover-test-${crypto.randomUUID()}` },
  });
  try {
    const db = await miniflare.getD1Database("DB");
    await applyMigrations(db);
    const now = Date.now();

    const victimInstallation = "inst_victim_installation";
    const victimFleet = "fleet_victim";
    const victimEnvironment = "environment_victim";
    const victimToken = "victim-installation-control-token";
    const victimCredential = "victim-provider-credential";
    await db.batch([
      db.prepare(
        `INSERT INTO users (
           id, google_sub, email, email_verified, name, created_at, updated_at
         ) VALUES (?, ?, ?, 1, ?, ?, ?)`,
      ).bind("user-victim", "google-victim", "victim@example.com", "Victim", now, now),
      db.prepare(
        `INSERT INTO users (
           id, google_sub, email, email_verified, name, created_at, updated_at
         ) VALUES (?, ?, ?, 1, ?, ?, ?)`,
      ).bind(
        "user-attacker",
        "google-attacker",
        "attacker@example.com",
        "Attacker",
        now,
        now,
      ),
      db.prepare(
        "INSERT INTO fleets (id, owner_user_id, name, created_at) VALUES (?, ?, ?, ?)",
      ).bind(victimFleet, "user-victim", "Victim fleet", now),
    ]);
    await db.prepare(
      "INSERT INTO environments (id, fleet_id, slug, created_at) VALUES (?, ?, ?, ?)",
    ).bind(victimEnvironment, victimFleet, "prod", now).run();
    await insertInstallation(
      db,
      victimInstallation,
      victimFleet,
      victimEnvironment,
      victimToken,
      victimCredential,
      now,
    );

    // the attacker claims the victim's installation id from their own session
    const claim = await insertPendingClaim(
      db,
      "claim_takeover_attempt",
      victimInstallation,
      "takeover-device-code",
      "takeover-browser-code",
      now,
    );
    const env = {
      DB: db,
      SESSION_SECRET: "takeover-test-session-secret-at-least-32-bytes-long",
      MANAGED_STORAGE_ALLOWLIST: "*",
      MANAGED_STORAGE_BETA_MAX_FLEETS: "25",
    } as unknown as Env;

    const approval = await approveInstanceClaim(
      approvalRequest("takeover-browser-code"),
      env,
      { ...user, id: "user-attacker", email: "attacker@example.com" },
    );
    assert.equal(approval.status, 409, "approval must refuse a foreign id");

    // the victim's row is untouched: same fleet, same token, same credential
    const row = await db.prepare(
      `SELECT fleet_id, environment_id, token_hash, credential_id, credential_status
         FROM instances WHERE id = ?`,
    ).bind(victimInstallation).first<Record<string, unknown>>();
    assert.deepEqual(row, {
      fleet_id: victimFleet,
      environment_id: victimEnvironment,
      token_hash: await sha256(victimToken),
      credential_id: victimCredential,
      credential_status: "active",
    });
    // and the claim did not consume
    const claimRow = await db.prepare(
      "SELECT status FROM instance_claims WHERE id = ?",
    ).bind(claim.claimId).first<{ status: string }>();
    assert.equal(claimRow?.status, "pending");
  } finally {
    await miniflare.dispose();
  }
});
