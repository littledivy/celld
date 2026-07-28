import assert from "node:assert/strict";
import { Miniflare } from "npm:miniflare@4.20260721.0";
import {
  approveInstanceClaim,
  browserClaim,
  createInstanceClaim,
  pollInstanceClaim,
} from "../control-plane/activation.ts";
import type { SessionUser } from "../control-plane/auth.ts";
import { beginCredentialRotation, revokeInstallation } from "../control-plane/credentials.ts";
import { changeManagedStorageSuspension } from "../control-plane/operator.ts";
import { startManagedStorageExport } from "../control-plane/storage_export.ts";
import { ingestRecentR2Usage } from "../control-plane/metering.ts";

const user: SessionUser = {
  id: "user-byo",
  email: "byo@example.com",
  name: "BYO User",
  pictureUrl: null,
  expiresAt: Date.now() + 60_000,
};

Deno.test("BYO enrollment never provisions or hands storage secrets to CMCP", async () => {
  const miniflare = await database();
  try {
    const db = await miniflare.getD1Database("DB");
    await insertUser(db);
    let provisionerCalls = 0;
    const env = {
      DB: db,
      SESSION_SECRET: "byo-session-secret-at-least-32-bytes",
      MANAGED_STORAGE_ALLOWLIST: "",
      MANAGED_STORAGE_BETA_MAX_FLEETS: "1",
      PROVISIONER: {
        fetch(): Promise<Response> {
          provisionerCalls++;
          throw new Error("BYO enrollment must not call the managed provisioner");
        },
      },
    } as unknown as Env;

    const created = await createByoClaim(env, "inst_byo_primary", "customer-bucket");
    assert.equal(created.response.status, 201);
    const claim = await browserClaim(created.browserCode, env);
    assert.equal(claim?.storageOrigin, "byo");
    assert.equal(claim?.bucket, "customer-bucket");
    assert.equal(claim?.endpoint, "https://objects.example.com");
    assert.equal(claim?.region, "us-west-2");

    const approved = await approveInstanceClaim(
      approvalRequest(created.browserCode),
      env,
      user,
    );
    assert.equal(approved.status, 303);
    assert.equal(provisionerCalls, 0);

    const connected = await pollInstanceClaim(
      pollRequest(created.deviceCode),
      env,
    );
    assert.equal(connected.status, 200);
    const payload = await connected.json<Record<string, unknown>>();
    assert.deepEqual(payload, {
      status: "connected",
      storage_origin: "byo",
      credential_version: 1,
      instance_token: payload.instance_token,
      instance_id: "inst_byo_primary",
      fleet_id: payload.fleet_id,
      environment_id: payload.environment_id,
      bucket: "customer-bucket",
      endpoint: "https://objects.example.com",
      region: "us-west-2",
    });
    assert.equal(typeof payload.instance_token, "string");
    assert.equal(provisionerCalls, 0);

    const fleet = await db.prepare(
      `SELECT storage_origin, storage_status, bucket_name, bucket_endpoint, bucket_region,
              provisioning_operation_id, provisioning_attempts
         FROM fleets WHERE owner_user_id = ?`,
    ).bind(user.id).first<Record<string, unknown>>();
    assert.deepEqual(fleet, {
      storage_origin: "byo",
      storage_status: "ready",
      bucket_name: "customer-bucket",
      bucket_endpoint: "https://objects.example.com",
      bucket_region: "us-west-2",
      provisioning_operation_id: null,
      provisioning_attempts: 0,
    });
    assert.deepEqual(
      await db.prepare(
        `SELECT credential_id, credential_status
           FROM instances WHERE id = 'inst_byo_primary'`,
      ).first(),
      { credential_id: null, credential_status: "active" },
    );
    let analyticsCalls = 0;
    await ingestRecentR2Usage(
      {
        ...env,
        R2_ANALYTICS_LOOKBACK_HOURS: "2",
        CLOUDFLARE_ACCOUNT_ID: "must-not-be-used",
        CLOUDFLARE_ANALYTICS_TOKEN: "must-not-be-used",
      } as unknown as Env,
      Date.UTC(2026, 6, 25, 12),
      () => {
        analyticsCalls++;
        throw new Error("BYO fleet must not enter managed R2 metering");
      },
    );
    assert.equal(analyticsCalls, 0);

    const fleetId = String(payload.fleet_id);
    const rotation = await beginCredentialRotation(
      confirmationRequest(
        "https://celld.dev/control/installations/inst_byo_primary/rotate",
        "inst_byo_primary",
      ),
      env,
      user,
      "inst_byo_primary",
    );
    assert.equal(rotation.status, 409);
    assert.match(await rotation.text(), /no managed storage credential/i);

    const exportResponse = await startManagedStorageExport(
      fleetConfirmationRequest(
        "https://celld.dev/control/storage/export/start",
        fleetId,
      ),
      env,
      user,
    );
    assert.equal(exportResponse.status, 409);
    assert.match(await exportResponse.text(), /customer-owned credentials/i);

    const suspension = await changeManagedStorageSuspension(
      fleetConfirmationRequest(
        "https://celld.dev/control/operator/fleets/suspend",
        fleetId,
        "provider_incident",
      ),
      env,
      user,
      "suspend",
    );
    assert.equal(suspension.status, 409);
    assert.match(await suspension.text(), /bucket owner/i);
    assert.equal(provisionerCalls, 0);

    const revoked = await revokeInstallation(
      confirmationRequest(
        "https://celld.dev/control/installations/inst_byo_primary/revoke",
        "inst_byo_primary",
      ),
      env,
      user,
      "inst_byo_primary",
    );
    assert.equal(revoked.status, 303);
    assert.equal(provisionerCalls, 0);
    assert.deepEqual(
      await db.prepare(
        `SELECT credential_status FROM instances WHERE id = 'inst_byo_primary'`,
      ).first(),
      { credential_status: "revoked" },
    );
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("an enrolled fleet cannot silently change storage origin or BYO target", async () => {
  const miniflare = await database();
  try {
    const db = await miniflare.getD1Database("DB");
    await insertUser(db);
    const env = {
      DB: db,
      SESSION_SECRET: "byo-session-secret-at-least-32-bytes",
      MANAGED_STORAGE_ALLOWLIST: "",
      MANAGED_STORAGE_BETA_MAX_FLEETS: "1",
      PROVISIONER: {
        fetch(): Promise<Response> {
          throw new Error("storage mismatch must not call the provisioner");
        },
      },
    } as unknown as Env;

    const first = await createByoClaim(env, "inst_byo_first", "customer-bucket");
    assert.equal(
      (await approveInstanceClaim(approvalRequest(first.browserCode), env, user)).status,
      303,
    );

    const same = await createByoClaim(env, "inst_byo_second", "customer-bucket");
    assert.equal(
      (await approveInstanceClaim(approvalRequest(same.browserCode), env, user)).status,
      303,
    );

    const other = await createByoClaim(env, "inst_byo_other", "other-bucket");
    const rejected = await approveInstanceClaim(
      approvalRequest(other.browserCode),
      env,
      user,
    );
    assert.equal(rejected.status, 409);
    assert.match(await rejected.text(), /migration must be explicit/i);
    assert.deepEqual(
      await db.prepare(
        "SELECT status FROM instance_claims WHERE instance_id = 'inst_byo_other'",
      ).first(),
      { status: "pending" },
    );

    const managed = await createClaim(env, {
      instance_id: "inst_managed_other",
      environment: "prod",
      storage_origin: "managed_r2",
    });
    const managedRejected = await approveInstanceClaim(
      approvalRequest(managed.browserCode),
      {
        ...env,
        MANAGED_STORAGE_ALLOWLIST: user.email,
      } as unknown as Env,
      user,
    );
    assert.equal(managedRejected.status, 409);
    assert.match(await managedRejected.text(), /migration must be explicit/i);
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("BYO claim validation rejects malformed descriptors and secret-shaped fields", async () => {
  const miniflare = await database();
  try {
    const db = await miniflare.getD1Database("DB");
    const env = { DB: db } as unknown as Env;
    for (
      const body of [
        {
          instance_id: "inst_byo_missing",
          environment: "prod",
          storage_origin: "byo",
          region: "us-east-1",
        },
        {
          instance_id: "inst_byo_path",
          environment: "prod",
          storage_origin: "byo",
          bucket: "bucket/path",
          region: "us-east-1",
        },
        {
          instance_id: "inst_byo_endpoint",
          environment: "prod",
          storage_origin: "byo",
          bucket: "bucket",
          endpoint: "file:///tmp/bucket",
          region: "us-east-1",
        },
        {
          instance_id: "inst_byo_endpoint_secret",
          environment: "prod",
          storage_origin: "byo",
          bucket: "bucket",
          endpoint: "https://access-key:secret-key@objects.example.com",
          region: "us-east-1",
        },
        {
          instance_id: "inst_managed_fields",
          environment: "prod",
          storage_origin: "managed_r2",
          bucket: "unexpected",
        },
        {
          instance_id: "inst_byo_secret",
          environment: "prod",
          storage_origin: "byo",
          bucket: "bucket",
          region: "us-east-1",
          access_key_id: "must-never-be-accepted",
          secret_access_key: "must-never-be-accepted",
        },
      ]
    ) {
      const response = await createInstanceClaim(jsonRequest(body), env);
      assert.equal(response.status, 400);
      assert.deepEqual(await response.json(), { error: "invalid_storage" });
    }

    assert.deepEqual(
      await db.prepare("SELECT COUNT(*) AS count FROM instance_claims").first(),
      { count: 0 },
    );
  } finally {
    await miniflare.dispose();
  }
});

async function createByoClaim(
  env: Env,
  instanceId: string,
  bucket: string,
): Promise<{ response: Response; deviceCode: string; browserCode: string }> {
  return await createClaim(env, {
    instance_id: instanceId,
    instance_name: "BYO laptop",
    environment: "prod",
    version: "test",
    platform: "test",
    storage_origin: "byo",
    bucket,
    endpoint: "https://objects.example.com",
    region: "us-west-2",
  });
}

async function createClaim(
  env: Env,
  body: Record<string, unknown>,
): Promise<{ response: Response; deviceCode: string; browserCode: string }> {
  const response = await createInstanceClaim(jsonRequest(body), env);
  const payload = await response.clone().json<{
    device_code: string;
    verification_uri_complete: string;
  }>();
  return {
    response,
    deviceCode: payload.device_code,
    browserCode: new URL(payload.verification_uri_complete).pathname.split("/").at(-1)!,
  };
}

function jsonRequest(body: Record<string, unknown>): Request {
  return new Request("https://celld.dev/api/instances/claims", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
}

function pollRequest(deviceCode: string): Request {
  return new Request("https://celld.dev/api/instances/claims/token", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ device_code: deviceCode }),
  });
}

function approvalRequest(browserCode: string): Request {
  const form = new FormData();
  form.set("code", browserCode);
  form.set("environment", "prod");
  return new Request(`https://celld.dev/control/auth/${browserCode}`, {
    method: "POST",
    headers: { Origin: "https://celld.dev" },
    body: form,
  });
}

function confirmationRequest(url: string, installationId: string): Request {
  const form = new FormData();
  form.set("confirmation", installationId);
  return new Request(url, {
    method: "POST",
    headers: { Origin: "https://celld.dev" },
    body: form,
  });
}

function fleetConfirmationRequest(
  url: string,
  fleetId: string,
  reason?: string,
): Request {
  const form = new FormData();
  form.set("fleet_id", fleetId);
  form.set("confirmation", fleetId);
  if (reason) form.set("reason", reason);
  return new Request(url, {
    method: "POST",
    headers: { Origin: "https://celld.dev" },
    body: form,
  });
}

async function insertUser(db: D1Database): Promise<void> {
  await db.prepare(
    `INSERT INTO users (
       id, google_sub, email, email_verified, name, created_at, updated_at
     ) VALUES (?, 'google-byo', ?, 1, ?, 1, 1)`,
  ).bind(user.id, user.email, user.name).run();
}

async function database(): Promise<Miniflare> {
  const miniflare = new Miniflare({
    compatibilityDate: "2026-07-24",
    modules: true,
    script: "export default { fetch() { return new Response('ok'); } }",
    d1Databases: { DB: `byo-storage-test-${crypto.randomUUID()}` },
  });
  const db = await miniflare.getD1Database("DB");
  const migrations: string[] = [];
  for await (const entry of Deno.readDir(new URL("../migrations/", import.meta.url))) {
    if (entry.isFile && /^\d{4}_.+\.sql$/.test(entry.name)) migrations.push(entry.name);
  }
  migrations.sort();
  for (const migration of migrations) {
    const sql = await Deno.readTextFile(
      new URL(`../migrations/${migration}`, import.meta.url),
    );
    const withoutComments = sql.replace(/^\s*--.*$/gm, "");
    for (
      const statement of withoutComments.split(";").map((value) => value.trim()).filter(Boolean)
    ) {
      await db.prepare(statement).run();
    }
  }
  return miniflare;
}
