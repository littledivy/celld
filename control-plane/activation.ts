/// <reference path="../worker-configuration.d.ts" />

import type { SessionUser } from "./auth.ts";
import { ManagedInstallationReconnectError, reconnectManagedInstallation } from "./credentials.ts";
import type { ActivityEvent, NodeSession } from "./presence.ts";
import { randomToken, sha256, signPayload } from "./crypto.ts";
import { type BackgroundTasks, deferProductFunnelStage } from "./funnel.ts";
import { json, logEvent, sameOriginForm } from "./http.ts";
import {
  cancelManagedStorageRotation,
  ManagedStorageSoftSuspendedError,
  provisioningOperationId,
  provisionManagedStorage,
} from "./provisioning.ts";
import { type FleetUsageSummary, readFleetUsageSummary } from "./metering.ts";
import { normalizeEnvironment } from "./validation.ts";

const CLAIM_TTL_MS = 10 * 60 * 1000;
const POLL_INTERVAL_SECONDS = 2;
const INSTANCE_TOKEN_TTL_MS = 10 * 365 * 24 * 60 * 60 * 1000;
const ABANDONED_PROVISIONING_MS = 24 * 60 * 60 * 1000;
const CLEANUP_RETRY_MS = 15 * 60 * 1000;
const INSTANCE_ID_PATTERN = /^[A-Za-z0-9_-]{8,100}$/;
const BROWSER_CODE_PATTERN = /^[A-Za-z0-9_-]{12,100}$/;

export function browserClaimPath(code: string): string {
  return `/control/auth/${encodeURIComponent(code)}`;
}

export function browserClaimCode(pathname: string): string | null {
  const prefix = "/control/auth/";
  if (!pathname.startsWith(prefix)) return null;
  const code = pathname.slice(prefix.length);
  return BROWSER_CODE_PATTERN.test(code) ? code : null;
}

interface CreateClaimBody {
  instance_id?: unknown;
  instance_name?: unknown;
  environment?: unknown;
  version?: unknown;
  platform?: unknown;
  storage_origin?: unknown;
  bucket?: unknown;
  endpoint?: unknown;
  region?: unknown;
  access_key_id?: unknown;
  secret_access_key?: unknown;
  session_token?: unknown;
}

interface PollClaimBody {
  device_code?: unknown;
}

interface RequestedStorage {
  origin: "managed_r2" | "byo";
  bucket: string | null;
  endpoint: string | null;
  region: string | null;
}

interface ClaimRow {
  id: string;
  instance_id: string;
  instance_name: string | null;
  requested_environment: string;
  version: string | null;
  platform: string | null;
  storage_origin: "managed_r2" | "byo";
  requested_bucket: string | null;
  requested_endpoint: string | null;
  requested_region: string | null;
  status: "pending" | "approved" | "consumed";
  user_id: string | null;
  fleet_id: string | null;
  environment_id: string | null;
  expires_at: number;
  approved_at: number | null;
  credential_delivery_started_at: number | null;
  provisioning_cleanup_started_at: number | null;
}

export interface BrowserClaim {
  browserCode: string;
  instanceId: string;
  instanceName: string | null;
  requestedEnvironment: string;
  version: string | null;
  platform: string | null;
  storageOrigin: "managed_r2" | "byo";
  bucket: string | null;
  endpoint: string | null;
  region: string | null;
  status: "pending" | "approved" | "consumed";
  expiresAt: number;
}

export interface FleetSummary {
  id: string;
  name: string;
  apiTokenVersion: number;
  storage: {
    origin: "managed_r2" | "byo";
    status: string;
    bucket: string | null;
    endpoint: string | null;
  };
  usage: FleetUsageSummary | null;
  presenceAvailable: boolean;
  nodes: NodeSession[];
  activity: ActivityEvent[];
  environments: Array<{
    id: string;
    slug: string;
    instances: Array<{
      id: string;
      name: string | null;
      version: string | null;
      platform: string | null;
      connectedAt: number;
      lastSeenAt: number;
      credentialStatus: string;
      credentialVersion: number;
      credentialError: string | null;
      rotationStartedAt: number | null;
    }>;
    deployments: Array<{
      id: string;
      scriptName: string;
      version: string;
      status: string;
      createdAt: number;
      completedAt: number | null;
      error: string | null;
    }>;
  }>;
}

interface InstanceTokenPayload {
  kind: "instance";
  exp: number;
  instanceId: string;
  fleetId: string;
  environmentId: string;
}

export async function createInstanceClaim(
  request: Request,
  env: Env,
  background?: BackgroundTasks,
): Promise<Response> {
  const body = await readJson<CreateClaimBody>(request);
  if (!body) return json({ error: "invalid_json" }, { status: 400 });

  const instanceId = stringValue(body.instance_id, 100);
  const instanceName = optionalString(body.instance_name, 80);
  const environment = normalizeEnvironment(body.environment);
  const version = optionalString(body.version, 40);
  const platform = optionalString(body.platform, 80);
  const storage = requestedStorage(body);

  if (!instanceId || !INSTANCE_ID_PATTERN.test(instanceId)) {
    return json({ error: "invalid_instance_id" }, { status: 400 });
  }
  if (!environment) return json({ error: "invalid_environment" }, { status: 400 });
  if (!storage) return json({ error: "invalid_storage" }, { status: 400 });

  const now = Date.now();
  const id = crypto.randomUUID();
  const deviceCode = randomToken(32);
  const browserCode = randomToken(18);
  const expiresAt = now + CLAIM_TTL_MS;

  await env.DB.prepare(
    `INSERT INTO instance_claims (
       id, device_code_hash, browser_code_hash, instance_id, instance_name,
       requested_environment, version, platform, storage_origin,
       requested_bucket, requested_endpoint, requested_region,
       status, created_at, expires_at
     ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?, ?)`,
  ).bind(
    id,
    await sha256(deviceCode),
    await sha256(browserCode),
    instanceId,
    instanceName,
    environment,
    version,
    platform,
    storage.origin,
    storage.bucket,
    storage.endpoint,
    storage.region,
    now,
    expiresAt,
  ).run();

  const verificationUrl = new URL(browserClaimPath(browserCode), request.url);
  logEvent("instance_claim_created", {
    claim_id: id,
    instance_id: instanceId,
    environment,
    storage_origin: storage.origin,
    expires_at: expiresAt,
  });
  void deferProductFunnelStage(background, env.DB, {
    stage: "managed_start",
    installationId: instanceId,
    source: "instance_claim_created",
    sourceEventId: id,
    occurredAt: now,
  });

  return json({
    device_code: deviceCode,
    verification_uri: new URL("/control/auth", request.url).toString(),
    verification_uri_complete: verificationUrl.toString(),
    expires_in: CLAIM_TTL_MS / 1000,
    interval: POLL_INTERVAL_SECONDS,
  }, { status: 201 });
}

export async function pollInstanceClaim(
  request: Request,
  env: Env,
  background?: BackgroundTasks,
): Promise<Response> {
  const body = await readJson<PollClaimBody>(request);
  const deviceCode = body && stringValue(body.device_code, 100);
  if (!deviceCode) return json({ error: "invalid_device_code" }, { status: 400 });

  const claim = await env.DB.prepare(
    `SELECT id, instance_id, instance_name, requested_environment, version, platform,
            storage_origin, requested_bucket, requested_endpoint, requested_region,
            status, user_id, fleet_id, environment_id, expires_at, approved_at,
            credential_delivery_started_at, provisioning_cleanup_started_at
       FROM instance_claims
      WHERE device_code_hash = ?`,
  ).bind(await sha256(deviceCode)).first<ClaimRow>();

  if (!claim) return json({ error: "invalid_device_code" }, { status: 404 });
  if (claim.expires_at <= Date.now() && claim.status === "pending") {
    return json({ status: "expired" }, { status: 410 });
  }
  if (claim.status === "pending") {
    return json({ status: "pending", interval: POLL_INTERVAL_SECONDS });
  }
  if (
    !claim.user_id || !claim.fleet_id || !claim.environment_id || !claim.approved_at
  ) {
    throw new Error(`Approved claim ${claim.id} is missing ownership`);
  }

  // This claim and abandoned-provision cleanup race through D1. Cleanup may
  // revoke a staged token only before any agent has attempted to receive it.
  // After this marker lands, a lost response may still have reached celld's
  // atomic local save, so no timer is allowed to revoke the credential.
  const delivery = claim.storage_origin === "managed_r2"
    ? await env.DB.prepare(
      `UPDATE instance_claims
        SET credential_delivery_started_at =
              COALESCE(credential_delivery_started_at, ?)
      WHERE id = ?
        AND status IN ('approved', 'consumed')
        AND provisioning_cleanup_started_at IS NULL`,
    ).bind(Date.now(), claim.id).run()
    : null;
  if (delivery && !delivery.meta.changes) {
    return json({ status: "abandoned" }, { status: 410 });
  }

  let recovery = null;
  let storage = null;
  if (claim.storage_origin === "managed_r2") {
    try {
      recovery = await reconnectManagedInstallation(
        env,
        claim.user_id,
        claim.instance_id,
        claim.fleet_id,
        claim.environment_id,
      );
      storage = recovery?.storage ??
        await provisionManagedStorage(env, claim.fleet_id, claim.instance_id);
    } catch (error) {
      if (error instanceof ManagedStorageSoftSuspendedError) {
        return json({
          status: "suspended",
          error: "managed_storage_soft_suspended",
        }, { status: 423 });
      }
      if (error instanceof ManagedInstallationReconnectError) {
        return json({
          status: "reconnect_required",
          error: error.code,
          message: error.message,
        }, { status: 409 });
      }
      throw error;
    }
  }
  const token = recovery?.installationToken ??
    await instanceToken(claim, env.SESSION_SECRET);
  const credentialVersion = recovery?.credentialVersion ?? 1;
  const now = Date.now();
  const installationWrite = recovery
    ? env.DB.prepare(
      `UPDATE instances
          SET name = ?, version = ?, platform = ?, connected_at = ?, last_seen_at = ?
        WHERE id = ? AND fleet_id = ? AND environment_id = ?
          AND credential_status = 'rotating'`,
    ).bind(
      claim.instance_name,
      claim.version,
      claim.platform,
      now,
      now,
      claim.instance_id,
      claim.fleet_id,
      claim.environment_id,
    )
    : env.DB.prepare(
      `INSERT INTO instances (
           id, fleet_id, environment_id, name, version, platform, token_hash,
           credential_id, created_at, connected_at, last_seen_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
           fleet_id = excluded.fleet_id,
           environment_id = excluded.environment_id,
           name = excluded.name,
           version = excluded.version,
           platform = excluded.platform,
           token_hash = excluded.token_hash,
           credential_id = excluded.credential_id,
           credential_status = 'active',
           connected_at = excluded.connected_at,
           last_seen_at = excluded.last_seen_at
         WHERE instances.fleet_id = excluded.fleet_id`,
    ).bind(
      claim.instance_id,
      claim.fleet_id,
      claim.environment_id,
      claim.instance_name,
      claim.version,
      claim.platform,
      await sha256(token),
      storage?.credentialId ?? null,
      claim.approved_at,
      now,
      now,
    );
  await env.DB.batch([
    installationWrite,
    env.DB.prepare(
      `UPDATE instance_claims
          SET status = 'consumed', consumed_at = COALESCE(consumed_at, ?)
        WHERE id = ?`,
    ).bind(now, claim.id),
    ...(storage && !recovery
      ? [
        env.DB.prepare(
          `UPDATE provisioning_attempts
          SET installation_id = ?
        WHERE operation_id = ?`,
        ).bind(claim.instance_id, storage.handoffId),
      ]
      : []),
  ]);

  // The upsert above refuses to cross fleets; if a row was enrolled elsewhere
  // between approval and now, nothing was written and the token we are about
  // to hand out would not authenticate. Say so instead.
  const written = await env.DB.prepare(
    "SELECT fleet_id FROM instances WHERE id = ?",
  ).bind(claim.instance_id).first<{ fleet_id: string }>();
  if (written?.fleet_id !== claim.fleet_id) {
    return json({ error: "instance_id_taken" }, { status: 409 });
  }

  logEvent("instance_claim_consumed", {
    claim_id: claim.id,
    instance_id: claim.instance_id,
    fleet_id: claim.fleet_id,
    environment_id: claim.environment_id,
  });
  void deferProductFunnelStage(background, env.DB, {
    stage: "enrollment",
    installationId: claim.instance_id,
    fleetId: claim.fleet_id,
    source: "instance_claim_consumed",
    sourceEventId: claim.id,
    occurredAt: now,
  });

  return json({
    status: "connected",
    storage_origin: claim.storage_origin,
    credential_handoff_id: storage?.handoffId,
    credential_version: credentialVersion,
    instance_token: token,
    instance_id: claim.instance_id,
    fleet_id: claim.fleet_id,
    environment_id: claim.environment_id,
    bucket: storage?.bucket ?? claim.requested_bucket,
    endpoint: storage?.endpoint ?? claim.requested_endpoint,
    region: storage?.region ?? claim.requested_region,
    access_key_id: storage?.accessKeyId,
    secret_access_key: storage?.secretAccessKey,
  });
}

export async function browserClaim(
  code: string | null,
  env: Env,
): Promise<BrowserClaim | null> {
  if (!code || code.length > 100) return null;
  const row = await env.DB.prepare(
    `SELECT instance_id, instance_name, requested_environment, version, platform,
            storage_origin, requested_bucket, requested_endpoint, requested_region,
            status, expires_at
       FROM instance_claims
      WHERE browser_code_hash = ?`,
  ).bind(await sha256(code)).first<{
    instance_id: string;
    instance_name: string | null;
    requested_environment: string;
    version: string | null;
    platform: string | null;
    storage_origin: "managed_r2" | "byo";
    requested_bucket: string | null;
    requested_endpoint: string | null;
    requested_region: string | null;
    status: "pending" | "approved" | "consumed";
    expires_at: number;
  }>();
  if (!row) return null;
  return {
    browserCode: code,
    instanceId: row.instance_id,
    instanceName: row.instance_name,
    requestedEnvironment: row.requested_environment,
    version: row.version,
    platform: row.platform,
    storageOrigin: row.storage_origin,
    bucket: row.requested_bucket,
    endpoint: row.requested_endpoint,
    region: row.requested_region,
    status: row.status,
    expiresAt: row.expires_at,
  };
}

export async function approveInstanceClaim(
  request: Request,
  env: Env,
  user: SessionUser,
): Promise<Response> {
  if (!sameOriginForm(request)) return new Response("Invalid request origin.", { status: 403 });

  const form = await request.formData();
  const browserCode = stringValue(form.get("code"), 100);
  const environment = normalizeEnvironment(form.get("environment"));
  if (!browserCode || !environment) {
    return new Response("Invalid activation request.", { status: 400 });
  }

  const now = Date.now();
  const claim = await env.DB.prepare(
    `SELECT id, instance_id, status, expires_at, storage_origin,
            requested_bucket, requested_endpoint, requested_region
       FROM instance_claims
      WHERE browser_code_hash = ?`,
  ).bind(await sha256(browserCode)).first<{
    id: string;
    instance_id: string;
    status: string;
    expires_at: number;
    storage_origin: "managed_r2" | "byo";
    requested_bucket: string | null;
    requested_endpoint: string | null;
    requested_region: string | null;
  }>();
  if (!claim) return new Response("Activation link not found.", { status: 404 });
  if (claim.expires_at <= now) return new Response("Activation link expired.", { status: 410 });
  if (claim.status !== "pending") {
    return Response.redirect(new URL("/control?connected=1", request.url).toString(), 303);
  }
  const existingFleet = await env.DB.prepare(
    `SELECT storage_origin, bucket_name, bucket_endpoint, bucket_region
       FROM fleets WHERE owner_user_id = ?`,
  ).bind(user.id).first<{
    storage_origin: "managed_r2" | "byo";
    bucket_name: string | null;
    bucket_endpoint: string | null;
    bucket_region: string | null;
  }>();
  if (
    existingFleet &&
    (existingFleet.storage_origin !== claim.storage_origin ||
      (claim.storage_origin === "byo" &&
        (existingFleet.bucket_name !== claim.requested_bucket ||
          existingFleet.bucket_endpoint !== claim.requested_endpoint ||
          existingFleet.bucket_region !== claim.requested_region)))
  ) {
    return new Response(
      "This account's fleet uses a different storage origin or bucket. Storage migration must be explicit.",
      { status: 409 },
    );
  }
  if (claim.storage_origin === "managed_r2") {
    if (!managedStorageAllowed(user, env.MANAGED_STORAGE_ALLOWLIST)) {
      logEvent("managed_storage_allowlist_denied", {
        user_id: user.id,
        email: user.email,
      });
      return new Response(
        "Managed storage is currently an invited alpha. Use a BYO bucket or request access.",
        { status: 403 },
      );
    }
    if (
      !await admitManagedStorageBeta(
        env.DB,
        user.id,
        env.MANAGED_STORAGE_BETA_MAX_FLEETS,
        now,
      )
    ) {
      logEvent("managed_storage_beta_capacity_reached", {
        user_id: user.id,
      });
      return new Response(
        "The managed-storage beta is currently full. No bucket or credential was created.",
        { status: 503 },
      );
    }
  }

  const defaultName = user.name ? `${user.name}'s fleet` : "My fleet";
  await env.DB.prepare(
    `INSERT OR IGNORE INTO fleets (
       id, owner_user_id, name, created_at, storage_origin, storage_status,
       bucket_name, bucket_endpoint, bucket_region, provisioned_at
     ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
  ).bind(
    crypto.randomUUID(),
    user.id,
    defaultName,
    now,
    claim.storage_origin,
    claim.storage_origin === "byo" ? "ready" : "pending",
    claim.requested_bucket,
    claim.requested_endpoint,
    claim.requested_region,
    claim.storage_origin === "byo" ? now : null,
  ).run();
  const fleet = await env.DB.prepare(
    `SELECT id, storage_origin, bucket_name, bucket_endpoint, bucket_region
       FROM fleets WHERE owner_user_id = ?`,
  ).bind(user.id).first<{
    id: string;
    storage_origin: "managed_r2" | "byo";
    bucket_name: string | null;
    bucket_endpoint: string | null;
    bucket_region: string | null;
  }>();
  if (!fleet) throw new Error(`Could not create fleet for user ${user.id}`);
  if (
    fleet.storage_origin !== claim.storage_origin ||
    (claim.storage_origin === "byo" &&
      (fleet.bucket_name !== claim.requested_bucket ||
        fleet.bucket_endpoint !== claim.requested_endpoint ||
        fleet.bucket_region !== claim.requested_region))
  ) {
    return new Response(
      "This account's fleet uses a different storage origin or bucket. Storage migration must be explicit.",
      { status: 409 },
    );
  }

  // instances.id is a global primary key and the claim's instance_id arrives
  // from an unauthenticated caller. Approving a claim for an id enrolled in
  // someone else's fleet would re-point their row: their agent token stops
  // authenticating and their live R2 credential is orphaned out of every
  // revocation path.
  const owner = await env.DB.prepare(
    "SELECT fleet_id FROM instances WHERE id = ?",
  ).bind(claim.instance_id).first<{ fleet_id: string }>();
  if (owner && owner.fleet_id !== fleet.id) {
    logEvent("instance_claim_foreign_id_rejected", {
      claim_id: claim.id,
      instance_id: claim.instance_id,
      fleet_id: fleet.id,
    });
    return new Response(
      "This installation ID is already enrolled in another fleet.",
      { status: 409 },
    );
  }

  await env.DB.prepare(
    `INSERT OR IGNORE INTO environments (id, fleet_id, slug, created_at)
     VALUES (?, ?, ?, ?)`,
  ).bind(crypto.randomUUID(), fleet.id, environment, now).run();
  const targetEnvironment = await env.DB.prepare(
    "SELECT id FROM environments WHERE fleet_id = ? AND slug = ?",
  ).bind(fleet.id, environment).first<{ id: string }>();
  if (!targetEnvironment) throw new Error(`Could not create environment ${environment}`);

  const result = await env.DB.prepare(
    `UPDATE instance_claims
        SET status = 'approved', user_id = ?, fleet_id = ?, environment_id = ?,
            requested_environment = ?, approved_at = ?
      WHERE id = ? AND status = 'pending' AND expires_at > ?`,
  ).bind(
    user.id,
    fleet.id,
    targetEnvironment.id,
    environment,
    now,
    claim.id,
    now,
  ).run();
  if (!result.meta.changes) {
    return new Response("Activation was already used.", { status: 409 });
  }

  logEvent("instance_claim_approved", {
    claim_id: claim.id,
    instance_id: claim.instance_id,
    user_id: user.id,
    fleet_id: fleet.id,
    environment_id: targetEnvironment.id,
    environment,
  });

  // Start the bucket/credential operation while the browser is present. The
  // agent poll repeats this deterministic operation, so a Worker failure or
  // browser retry cannot create a second live credential. The secret remains
  // staged in the isolated provisioner until celld asks for it.
  if (claim.storage_origin === "managed_r2" && !owner) {
    try {
      await provisionManagedStorage(env, fleet.id, claim.instance_id);
    } catch {
      logEvent("managed_storage_provisioning_deferred", {
        claim_id: claim.id,
        instance_id: claim.instance_id,
        fleet_id: fleet.id,
      });
    }
  }
  return Response.redirect(new URL("/control?connected=1", request.url).toString(), 303);
}

export async function cleanupAbandonedProvisioning(
  env: Env,
  now = Date.now(),
): Promise<{ cleaned: number; failed: number }> {
  const cutoff = now - ABANDONED_PROVISIONING_MS;
  const retryBefore = now - CLEANUP_RETRY_MS;
  const candidates = await env.DB.prepare(
    `SELECT id, fleet_id, instance_id
       FROM instance_claims
      WHERE status = 'approved'
        AND storage_origin = 'managed_r2'
        AND fleet_id IS NOT NULL
        AND approved_at <= ?
        AND credential_delivery_started_at IS NULL
        AND provisioning_cleanup_completed_at IS NULL
        AND (
          provisioning_cleanup_started_at IS NULL OR
          provisioning_cleanup_started_at <= ?
        )
      ORDER BY approved_at
      LIMIT 100`,
  ).bind(cutoff, retryBefore).all<{
    id: string;
    fleet_id: string;
    instance_id: string;
  }>();

  let cleaned = 0;
  let failed = 0;
  for (const candidate of candidates.results) {
    const claimed = await env.DB.prepare(
      `UPDATE instance_claims
          SET provisioning_cleanup_started_at = ?
        WHERE id = ? AND fleet_id = ? AND status = 'approved'
          AND credential_delivery_started_at IS NULL
          AND provisioning_cleanup_completed_at IS NULL
          AND (
            provisioning_cleanup_started_at IS NULL OR
            provisioning_cleanup_started_at <= ?
          )`,
    ).bind(
      now,
      candidate.id,
      candidate.fleet_id,
      retryBefore,
    ).run();
    if (!claimed.meta.changes) continue;

    try {
      const operationId = provisioningOperationId(
        candidate.fleet_id,
        candidate.instance_id,
      );
      const cancellation = await cancelManagedStorageRotation(
        env,
        operationId,
        candidate.fleet_id,
        candidate.instance_id,
      );
      if (cancellation !== "cancelled") {
        throw new Error("delivered provisioning handoff cannot be abandoned automatically");
      }
      const completed = await env.DB.prepare(
        `UPDATE instance_claims
            SET provisioning_cleanup_completed_at = ?
          WHERE id = ? AND fleet_id = ? AND status = 'approved'
            AND credential_delivery_started_at IS NULL
            AND provisioning_cleanup_started_at = ?
            AND provisioning_cleanup_completed_at IS NULL`,
      ).bind(now, candidate.id, candidate.fleet_id, now).run();
      if (!completed.meta.changes) {
        throw new Error("provisioning cleanup lost its D1 claim");
      }
      await env.DB.prepare(
        `INSERT OR IGNORE INTO audit_events (
           id, fleet_id, installation_id, event, details_json, created_at
         ) VALUES (?, ?, NULL, 'managed_storage_provisioning_abandoned', ?, ?)`,
      ).bind(
        `provisioning_abandoned_${candidate.id}`,
        candidate.fleet_id,
        JSON.stringify({
          claim_id: candidate.id,
          installation_id: candidate.instance_id,
        }),
        now,
      ).run();
      cleaned++;
    } catch {
      failed++;
    }
  }

  if (failed) {
    throw new Error(`provisioning cleanup failed for ${failed} claim(s)`);
  }
  return { cleaned, failed };
}

export function managedStorageAllowed(
  user: Pick<SessionUser, "id" | "email">,
  allowlist: string | undefined,
): boolean {
  const entries = new Set(
    (allowlist ?? "")
      .split(",")
      .map((entry) => entry.trim().toLowerCase())
      .filter(Boolean),
  );
  return entries.has("*") ||
    entries.has(user.id.toLowerCase()) ||
    entries.has(user.email.toLowerCase());
}

export async function admitManagedStorageBeta(
  db: D1Database,
  userId: string,
  configuredLimit: string | undefined,
  now = Date.now(),
): Promise<boolean> {
  const limit = managedStorageBetaLimit(configuredLimit);
  await db.prepare(
    `INSERT OR IGNORE INTO managed_storage_beta_admissions (user_id, admitted_at)
     SELECT ?, ?
      WHERE (SELECT COUNT(*) FROM managed_storage_beta_admissions) < ?`,
  ).bind(userId, now, limit).run();
  return await db.prepare(
    `SELECT 1 AS admitted
       FROM managed_storage_beta_admissions
      WHERE user_id = ?`,
  ).bind(userId).first<{ admitted: number }>() !== null;
}

export function managedStorageBetaLimit(value: string | undefined): number {
  const parsed = Number(value);
  if (!Number.isSafeInteger(parsed) || parsed < 1 || parsed > 10_000) {
    throw new Error("MANAGED_STORAGE_BETA_MAX_FLEETS must be an integer from 1 to 10000");
  }
  return parsed;
}

export async function fleetForUser(env: Env, userId: string): Promise<FleetSummary | null> {
  const fleet = await env.DB.prepare(
    `SELECT id, name, api_token_version, storage_origin, storage_status,
            bucket_name, bucket_endpoint
       FROM fleets WHERE owner_user_id = ?`,
  ).bind(userId).first<{
    id: string;
    name: string;
    api_token_version: number;
    storage_origin: "managed_r2" | "byo";
    storage_status: string;
    bucket_name: string | null;
    bucket_endpoint: string | null;
  }>();
  if (!fleet) return null;
  const [presence, usage] = await Promise.all([
    fleetPresence(env, fleet.id),
    readFleetUsageSummary(env.DB, fleet.id),
  ]);

  const environments = await env.DB.prepare(
    "SELECT id, slug FROM environments WHERE fleet_id = ? ORDER BY slug",
  ).bind(fleet.id).all<{ id: string; slug: string }>();
  const instances = await env.DB.prepare(
    `SELECT id, environment_id, name, version, platform, connected_at, last_seen_at,
            credential_status, credential_version, credential_error, rotation_started_at
       FROM instances
      WHERE fleet_id = ?
      ORDER BY connected_at DESC`,
  ).bind(fleet.id).all<{
    id: string;
    environment_id: string;
    name: string | null;
    version: string | null;
    platform: string | null;
    connected_at: number;
    last_seen_at: number;
    credential_status: string;
    credential_version: number;
    credential_error: string | null;
    rotation_started_at: number | null;
  }>();
  const deployments = await env.DB.prepare(
    `SELECT id, environment_id, script_name, version, status, created_at, completed_at, error
       FROM deployments
      WHERE environment_id IN (SELECT id FROM environments WHERE fleet_id = ?)
      ORDER BY created_at DESC
      LIMIT 100`,
  ).bind(fleet.id).all<{
    id: string;
    environment_id: string;
    script_name: string;
    version: string;
    status: string;
    created_at: number;
    completed_at: number | null;
    error: string | null;
  }>();

  return {
    id: fleet.id,
    name: fleet.name,
    apiTokenVersion: fleet.api_token_version,
    storage: {
      origin: fleet.storage_origin,
      status: fleet.storage_status,
      bucket: fleet.bucket_name,
      endpoint: fleet.bucket_endpoint,
    },
    usage,
    presenceAvailable: presence.available,
    nodes: presence.nodes,
    activity: presence.activity,
    environments: environments.results.map((environment) => ({
      id: environment.id,
      slug: environment.slug,
      instances: instances.results
        .filter((instance) => instance.environment_id === environment.id)
        .map((instance) => ({
          id: instance.id,
          name: instance.name,
          version: instance.version,
          platform: instance.platform,
          connectedAt: instance.connected_at,
          lastSeenAt: instance.last_seen_at,
          credentialStatus: instance.credential_status,
          credentialVersion: instance.credential_version,
          credentialError: instance.credential_error,
          rotationStartedAt: instance.rotation_started_at,
        })),
      deployments: deployments.results
        .filter((deployment) => deployment.environment_id === environment.id)
        .map((deployment) => ({
          id: deployment.id,
          scriptName: deployment.script_name,
          version: deployment.version,
          status: deployment.status,
          createdAt: deployment.created_at,
          completedAt: deployment.completed_at,
          error: deployment.error,
        })),
    })),
  };
}

async function fleetPresence(
  env: Env,
  fleetId: string,
): Promise<{
  available: boolean;
  nodes: FleetSummary["nodes"];
  activity: FleetSummary["activity"];
}> {
  try {
    const stub = env.FLEET_PRESENCE.get(env.FLEET_PRESENCE.idFromName(fleetId));
    const response = await stub.fetch("https://presence.internal/snapshot");
    if (!response.ok) {
      return { available: false, nodes: [], activity: [] };
    }
    const body = await response.json<{
      nodes?: FleetSummary["nodes"];
      activity?: FleetSummary["activity"];
    }>();
    return {
      available: true,
      nodes: Array.isArray(body.nodes) ? body.nodes : [],
      activity: Array.isArray(body.activity) ? body.activity : [],
    };
  } catch {
    return { available: false, nodes: [], activity: [] };
  }
}

function instanceToken(claim: ClaimRow, secret: string): Promise<string> {
  return signPayload<InstanceTokenPayload>({
    kind: "instance",
    exp: claim.approved_at! + INSTANCE_TOKEN_TTL_MS,
    instanceId: claim.instance_id,
    fleetId: claim.fleet_id!,
    environmentId: claim.environment_id!,
  }, secret);
}

async function readJson<T>(request: Request): Promise<T | null> {
  if (!request.headers.get("Content-Type")?.toLowerCase().startsWith("application/json")) {
    return null;
  }
  try {
    return await request.json<T>();
  } catch {
    return null;
  }
}

function stringValue(value: unknown, maxLength: number): string | null {
  if (typeof value !== "string") return null;
  const result = value.trim();
  return result && result.length <= maxLength ? result : null;
}

function optionalString(value: unknown, maxLength: number): string | null {
  if (value === undefined || value === null || value === "") return null;
  return stringValue(value, maxLength);
}

function requestedStorage(body: CreateClaimBody): RequestedStorage | null {
  if (
    body.access_key_id !== undefined || body.secret_access_key !== undefined ||
    body.session_token !== undefined
  ) {
    return null;
  }
  const origin = body.storage_origin === undefined ? "managed_r2" : body.storage_origin;
  if (origin === "managed_r2") {
    if (
      body.bucket !== undefined || body.endpoint !== undefined ||
      body.region !== undefined
    ) {
      return null;
    }
    return {
      origin: "managed_r2",
      bucket: null,
      endpoint: null,
      region: null,
    };
  }
  if (origin !== "byo") return null;

  const bucket = stringValue(body.bucket, 255);
  const endpoint = optionalString(body.endpoint, 500);
  const region = stringValue(body.region, 100);
  if (
    !bucket || bucket.includes("/") || bucket.includes("?") ||
    bucket.includes("#") || /\s/.test(bucket) ||
    !region || !/^[A-Za-z0-9-]+$/.test(region)
  ) {
    return null;
  }
  if (endpoint !== null) {
    try {
      const url = new URL(endpoint);
      if (
        !["http:", "https:"].includes(url.protocol) || !url.hostname ||
        url.username || url.password ||
        url.search || url.hash
      ) {
        return null;
      }
    } catch {
      return null;
    }
  }
  return { origin: "byo", bucket, endpoint, region };
}
