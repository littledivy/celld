/// <reference path="../worker-configuration.d.ts" />

import type { SessionUser } from "./auth.ts";
import { sha256, signPayload } from "./crypto.ts";
import { json, sameOriginForm } from "./http.ts";
import {
  acknowledgeManagedStorage,
  cancelManagedStorageRotation,
  finalizeManagedStorageRotation,
  type ManagedStorageCredential,
  ManagedStorageSoftSuspendedError,
  provisioningOperationId,
  revokeManagedStorageCredential,
  rotateManagedStorage,
} from "./provisioning.ts";

const INSTALLATION_TOKEN_TTL_MS = 10 * 365 * 24 * 60 * 60 * 1000;
const ABANDONED_ROTATION_MS = 24 * 60 * 60 * 1000;
const CLEANUP_RETRY_MS = 15 * 60 * 1000;
const INSTALLATION_ID_PATTERN = /^[A-Za-z0-9_-]{8,100}$/;

interface CredentialRow {
  id: string;
  fleet_id: string;
  environment_id: string;
  credential_id: string | null;
  credential_status: "active" | "rotating" | "revoked";
  credential_version: number;
  pending_credential_id: string | null;
  pending_token_hash: string | null;
  rotation_operation_id: string | null;
  rotation_started_at: number | null;
  rotation_delivered_at: number | null;
  rotation_cleanup_started_at: number | null;
  last_credential_handoff_id: string | null;
}

interface InstallationCredentialRow extends CredentialRow {
  storage_origin: "managed_r2" | "byo";
  environment_slug: string;
}

interface RotatedTokenPayload {
  kind: "instance";
  exp: number;
  instanceId: string;
  fleetId: string;
  environmentId: string;
  credentialVersion: number;
}

interface PreparedRotation {
  handoffId: string;
  installationToken: string;
  credentialVersion: number;
  storage: ManagedStorageCredential;
}

export interface ReconnectedManagedInstallation {
  handoffId: string;
  installationToken: string;
  credentialVersion: number;
  storage: ManagedStorageCredential;
}

export class ManagedInstallationReconnectError extends Error {
  constructor(
    public readonly code:
      | "installation_environment_mismatch"
      | "installation_revoked"
      | "installation_has_no_managed_credential",
    message: string,
  ) {
    super(message);
    this.name = "ManagedInstallationReconnectError";
  }
}

export async function beginCredentialRotation(
  request: Request,
  env: Env,
  user: SessionUser,
  installationId: string,
): Promise<Response> {
  if (!sameOriginForm(request)) return new Response("Invalid request origin.", { status: 403 });
  if (!INSTALLATION_ID_PATTERN.test(installationId)) {
    return new Response("Invalid installation.", { status: 400 });
  }
  const form = await request.formData();
  if (form.get("confirmation") !== installationId) {
    return new Response("Type the installation ID exactly to confirm rotation.", { status: 400 });
  }

  let row = await credentialForUser(env, user.id, installationId);
  if (!row) return new Response("Installation not found.", { status: 404 });
  if (row.credential_status === "revoked") {
    return new Response("A revoked installation cannot be rotated.", { status: 409 });
  }
  if (!row.credential_id) {
    return new Response("Installation has no managed storage credential.", { status: 409 });
  }

  let started = false;
  if (row.credential_status === "active") {
    const now = Date.now();
    const operationId = rotationOperationId(
      row.fleet_id,
      row.id,
      row.credential_version + 1,
    );
    const result = await env.DB.prepare(
      `UPDATE instances
          SET credential_status = 'rotating', rotation_operation_id = ?,
              rotation_started_at = ?, rotation_delivered_at = NULL,
              rotation_cleanup_started_at = NULL, pending_credential_id = NULL,
              pending_token_hash = NULL, credential_error = NULL
        WHERE id = ? AND fleet_id = ? AND credential_status = 'active'
          AND credential_id IS NOT NULL
          AND EXISTS (
            SELECT 1 FROM fleets
             WHERE fleets.id = instances.fleet_id
               AND fleets.storage_status != 'suspended'
          )`,
    ).bind(operationId, now, row.id, row.fleet_id).run();
    started = Boolean(result.meta.changes);
    row = await credentialForUser(env, user.id, installationId);
    if (!row) throw new Error("Installation disappeared during credential rotation");
    if (!started && row.credential_status === "active") {
      const fleet = await env.DB.prepare(
        "SELECT storage_status FROM fleets WHERE id = ?",
      ).bind(row.fleet_id).first<{ storage_status: string }>();
      if (fleet?.storage_status === "suspended") {
        return new Response(
          "Managed storage is soft-suspended; no replacement credential was created.",
          { status: 409 },
        );
      }
      return new Response("Credential rotation changed concurrently; retry.", {
        status: 409,
      });
    }
  }

  try {
    const prepared = await prepareRotation(env, row);
    if (started) {
      await env.DB.prepare(
        `INSERT INTO audit_events (
           id, fleet_id, installation_id, actor_user_id, event, details_json, created_at
         ) VALUES (?, ?, ?, ?, 'installation_credential_rotation_started', ?, ?)`,
      ).bind(
        crypto.randomUUID(),
        row.fleet_id,
        row.id,
        user.id,
        JSON.stringify({ credential_version: prepared.credentialVersion }),
        Date.now(),
      ).run();
    }
  } catch (error) {
    await recordCredentialError(env, row.id, error);
    throw error;
  }

  return Response.redirect(
    new URL("/control?view=installations&rotation=started", request.url).toString(),
    303,
  );
}

export async function nextCredentialRotation(
  env: Env,
  principal: { instanceId: string; fleetId: string; environmentId: string },
): Promise<Response> {
  const row = await env.DB.prepare(
    `SELECT id, fleet_id, environment_id, credential_id, credential_status,
            credential_version, pending_credential_id, pending_token_hash,
            rotation_operation_id, rotation_started_at,
            rotation_delivered_at, rotation_cleanup_started_at,
            last_credential_handoff_id
       FROM instances
      WHERE id = ? AND fleet_id = ? AND environment_id = ?`,
  ).bind(
    principal.instanceId,
    principal.fleetId,
    principal.environmentId,
  ).first<CredentialRow>();
  if (!row || row.credential_status === "revoked") {
    return json({ error: "credential_revoked" }, { status: 401 });
  }
  if (row.credential_status !== "rotating") {
    return new Response(null, { status: 204 });
  }
  const deliveredAt = row.rotation_delivered_at ?? Date.now();
  const delivery = await env.DB.prepare(
    `UPDATE instances
        SET rotation_delivered_at = COALESCE(rotation_delivered_at, ?)
      WHERE id = ? AND fleet_id = ? AND credential_status = 'rotating'
        AND rotation_operation_id = ?
        AND rotation_cleanup_started_at IS NULL`,
  ).bind(
    deliveredAt,
    row.id,
    row.fleet_id,
    row.rotation_operation_id,
  ).run();
  if (!delivery.meta.changes) {
    return json({ error: "credential_rotation_cleanup_in_progress" }, { status: 409 });
  }

  try {
    const prepared = await prepareRotation(env, row);
    return json({
      status: "rotation_pending",
      credential_handoff_id: prepared.handoffId,
      credential_version: prepared.credentialVersion,
      instance_token: prepared.installationToken,
      bucket: prepared.storage.bucket,
      endpoint: prepared.storage.endpoint,
      region: prepared.storage.region,
      access_key_id: prepared.storage.accessKeyId,
      secret_access_key: prepared.storage.secretAccessKey,
    });
  } catch (error) {
    await recordCredentialError(env, row.id, error);
    throw error;
  }
}

/**
 * Recover an already-enrolled managed installation through a newly approved
 * browser claim.
 *
 * Older celld releases implemented `connect --force` by clearing their local
 * token and asking for the same installation ID again. The initial R2
 * credential is deliberately disclose-once, so replaying initial provisioning
 * after its acknowledgement can only return a conflict. Treat the fresh
 * browser approval as authorization to rotate that installation instead. This
 * preserves the old credential until celld has durably saved and acknowledged
 * the replacement, exactly like an operator-initiated rotation.
 */
export async function reconnectManagedInstallation(
  env: Env,
  userId: string,
  installationId: string,
  fleetId: string,
  environmentId: string,
): Promise<ReconnectedManagedInstallation | null> {
  let row = await credentialForUser(env, userId, installationId);
  if (!row || row.fleet_id !== fleetId || row.storage_origin !== "managed_r2") {
    return null;
  }
  if (row.environment_id !== environmentId) {
    throw new ManagedInstallationReconnectError(
      "installation_environment_mismatch",
      `This installation is already enrolled in environment "${row.environment_slug}". ` +
        `Retry with \`celld connect --env ${row.environment_slug} --force\`, or revoke the ` +
        "installation in the control panel before enrolling it elsewhere.",
    );
  }
  if (row.credential_status === "revoked") {
    throw new ManagedInstallationReconnectError(
      "installation_revoked",
      "This installation was revoked. Remove its local celld configuration and start " +
        "celld again to create a new installation.",
    );
  }
  if (!row.credential_id) {
    throw new ManagedInstallationReconnectError(
      "installation_has_no_managed_credential",
      "This installation has no managed credential to recover. Revoke it in the control " +
        "panel, remove its local celld configuration, and start celld again.",
    );
  }

  let started = false;
  if (row.credential_status === "active") {
    const now = Date.now();
    const operationId = rotationOperationId(
      row.fleet_id,
      row.id,
      row.credential_version + 1,
    );
    const result = await env.DB.prepare(
      `UPDATE instances
          SET credential_status = 'rotating', rotation_operation_id = ?,
              rotation_started_at = ?, rotation_delivered_at = NULL,
              rotation_cleanup_started_at = NULL, pending_credential_id = NULL,
              pending_token_hash = NULL, credential_error = NULL
        WHERE id = ? AND fleet_id = ? AND environment_id = ?
          AND credential_status = 'active' AND credential_id IS NOT NULL
          AND EXISTS (
            SELECT 1 FROM fleets
             WHERE fleets.id = instances.fleet_id
               AND fleets.storage_status != 'suspended'
          )`,
    ).bind(
      operationId,
      now,
      row.id,
      row.fleet_id,
      row.environment_id,
    ).run();
    started = Boolean(result.meta.changes);
    row = await credentialForUser(env, userId, installationId);
    if (!row) throw new Error("Installation disappeared during re-enrollment");
    if (!started && row.credential_status === "active") {
      const fleet = await env.DB.prepare(
        "SELECT storage_status FROM fleets WHERE id = ?",
      ).bind(row.fleet_id).first<{ storage_status: string }>();
      if (fleet?.storage_status === "suspended") {
        throw new ManagedStorageSoftSuspendedError();
      }
      throw new Error("Installation credential recovery changed concurrently; retry.");
    }
  }

  try {
    const prepared = await prepareRotation(env, row);
    const deliveredAt = Date.now();
    const delivered = await env.DB.prepare(
      `UPDATE instances
          SET rotation_delivered_at = COALESCE(rotation_delivered_at, ?)
        WHERE id = ? AND fleet_id = ? AND credential_status = 'rotating'
          AND rotation_operation_id = ?
          AND rotation_cleanup_started_at IS NULL`,
    ).bind(
      deliveredAt,
      row.id,
      row.fleet_id,
      prepared.handoffId,
    ).run();
    if (!delivered.meta.changes) {
      throw new Error("Installation credential recovery cleanup is already in progress.");
    }
    if (started) {
      await env.DB.prepare(
        `INSERT OR IGNORE INTO audit_events (
           id, fleet_id, installation_id, actor_user_id, event, details_json, created_at
         ) VALUES (?, ?, ?, ?, 'installation_credential_reenrollment_started', ?, ?)`,
      ).bind(
        credentialAuditId("reenrollment", prepared.handoffId),
        row.fleet_id,
        row.id,
        userId,
        JSON.stringify({ credential_version: prepared.credentialVersion }),
        deliveredAt,
      ).run();
    }
    return prepared;
  } catch (error) {
    await recordCredentialError(env, row.id, error);
    throw error;
  }
}

export async function acknowledgeCredentialHandoff(
  env: Env,
  principal: { instanceId: string; fleetId: string; environmentId: string },
  handoffId: string,
): Promise<void> {
  const row = await env.DB.prepare(
    `SELECT id, fleet_id, environment_id, credential_id, credential_status,
            credential_version, pending_credential_id, pending_token_hash,
            rotation_operation_id, rotation_started_at,
            rotation_delivered_at, rotation_cleanup_started_at,
            last_credential_handoff_id
       FROM instances
      WHERE id = ? AND fleet_id = ? AND environment_id = ?`,
  ).bind(
    principal.instanceId,
    principal.fleetId,
    principal.environmentId,
  ).first<CredentialRow>();
  if (!row || row.credential_status === "revoked") {
    throw new Error("installation credential is revoked");
  }
  if (row.last_credential_handoff_id === handoffId) return;

  if (
    row.credential_status === "rotating" &&
    row.rotation_operation_id === handoffId
  ) {
    if (!row.pending_credential_id || !row.pending_token_hash) {
      throw new Error("credential rotation has no staged replacement");
    }
    await finalizeManagedStorageRotation(
      env,
      handoffId,
      row.fleet_id,
      row.id,
    );
    const now = Date.now();
    const results = await env.DB.batch([
      env.DB.prepare(
        `UPDATE instances
            SET credential_id = pending_credential_id,
                token_hash = pending_token_hash,
                credential_version = credential_version + 1,
                credential_status = 'active', rotated_at = ?,
                pending_credential_id = NULL, pending_token_hash = NULL,
                rotation_operation_id = NULL, rotation_started_at = NULL,
                rotation_delivered_at = NULL, rotation_cleanup_started_at = NULL,
                credential_error = NULL, last_credential_handoff_id = ?
          WHERE id = ? AND fleet_id = ? AND credential_status = 'rotating'
            AND rotation_operation_id = ?
            AND pending_credential_id IS NOT NULL
            AND pending_token_hash IS NOT NULL`,
      ).bind(now, handoffId, row.id, row.fleet_id, handoffId),
      env.DB.prepare(
        `INSERT OR IGNORE INTO audit_events (
           id, fleet_id, installation_id, event, details_json, created_at
         ) VALUES (?, ?, ?, 'installation_credential_rotated', ?, ?)`,
      ).bind(
        credentialAuditId("rotated", handoffId),
        row.fleet_id,
        row.id,
        JSON.stringify({ credential_version: row.credential_version + 1 }),
        now,
      ),
    ]);
    if (!results[0]?.meta.changes) {
      const current = await credentialById(env, row.id);
      if (current?.last_credential_handoff_id !== handoffId) {
        throw new Error("credential rotation could not be committed");
      }
    }
    return;
  }

  const expected = provisioningOperationId(row.fleet_id, row.id);
  if (handoffId !== expected) {
    throw new Error("credential handoff does not belong to this installation");
  }
  await acknowledgeManagedStorage(env, row.fleet_id, row.id, handoffId);
  await env.DB.prepare(
    `UPDATE instances
        SET last_credential_handoff_id = ?
      WHERE id = ? AND fleet_id = ?`,
  ).bind(handoffId, row.id, row.fleet_id).run();
}

export async function revokeInstallation(
  request: Request,
  env: Env,
  user: SessionUser,
  installationId: string,
): Promise<Response> {
  if (!sameOriginForm(request)) return new Response("Invalid request origin.", { status: 403 });
  if (!INSTALLATION_ID_PATTERN.test(installationId)) {
    return new Response("Invalid installation.", { status: 400 });
  }
  const form = await request.formData();
  if (form.get("confirmation") !== installationId) {
    return new Response("Type the installation ID exactly to confirm revocation.", { status: 400 });
  }
  const row = await credentialForUser(env, user.id, installationId);
  if (!row) return new Response("Installation not found.", { status: 404 });
  if (row.credential_status === "revoked") {
    return Response.redirect(
      new URL("/control?view=installations&revoked=1", request.url).toString(),
      303,
    );
  }

  await revokeCredentialRow(env, row, user.id);
  return Response.redirect(
    new URL("/control?view=installations&revoked=1", request.url).toString(),
    303,
  );
}

export async function revokeAgentInstallation(
  env: Env,
  principal: { instanceId: string; fleetId: string; environmentId: string },
): Promise<void> {
  const row = await credentialById(env, principal.instanceId);
  if (
    !row ||
    row.fleet_id !== principal.fleetId ||
    row.environment_id !== principal.environmentId
  ) {
    throw new Error("installation credential does not match its agent identity");
  }
  if (row.credential_status === "revoked") return;
  await revokeCredentialRow(env, row, null);
}

async function revokeCredentialRow(
  env: Env,
  row: InstallationCredentialRow,
  actorUserId: string | null,
): Promise<void> {
  const credentialIds = [
    ...new Set(
      [row.credential_id, row.pending_credential_id].filter(
        (value): value is string => value !== null,
      ),
    ),
  ];
  try {
    if (row.storage_origin === "managed_r2") {
      await cancelManagedStorageRotation(
        env,
        row.rotation_operation_id ?? provisioningOperationId(row.fleet_id, row.id),
        row.fleet_id,
        row.id,
      );
      for (const [index, credentialId] of credentialIds.entries()) {
        await revokeManagedStorageCredential(
          env,
          revocationOperationId(row.id, row.credential_version, index),
          row.fleet_id,
          row.id,
          credentialId,
        );
      }
    }
  } catch (error) {
    await recordCredentialError(env, row.id, error);
    throw error;
  }

  const now = Date.now();
  await env.DB.batch([
    env.DB.prepare(
      `UPDATE instances
          SET credential_status = 'revoked', revoked_at = ?,
              pending_credential_id = NULL,
              rotation_operation_id = NULL, rotation_started_at = NULL,
              rotation_delivered_at = NULL, rotation_cleanup_started_at = NULL,
              credential_error = NULL
        WHERE id = ? AND fleet_id = ?`,
    ).bind(now, row.id, row.fleet_id),
    env.DB.prepare(
      `INSERT OR IGNORE INTO audit_events (
         id, fleet_id, installation_id, actor_user_id, event, details_json, created_at
       ) VALUES (?, ?, ?, ?, 'installation_credential_revoked', ?, ?)`,
    ).bind(
      credentialAuditId("revoked", row.id),
      row.fleet_id,
      row.id,
      actorUserId,
      JSON.stringify({ credential_version: row.credential_version }),
      now,
    ),
  ]);
}

export async function cleanupAbandonedCredentialRotations(
  env: Env,
  now = Date.now(),
): Promise<{ cleaned: number; failed: number }> {
  const cutoff = now - ABANDONED_ROTATION_MS;
  const retryBefore = now - CLEANUP_RETRY_MS;
  const candidates = await env.DB.prepare(
    `SELECT id, fleet_id, rotation_operation_id
       FROM instances
      WHERE credential_status = 'rotating'
        AND rotation_operation_id IS NOT NULL
        AND rotation_delivered_at IS NULL
        AND rotation_started_at <= ?
        AND (
          rotation_cleanup_started_at IS NULL OR
          rotation_cleanup_started_at <= ?
        )
      ORDER BY rotation_started_at
      LIMIT 100`,
  ).bind(cutoff, retryBefore).all<{
    id: string;
    fleet_id: string;
    rotation_operation_id: string;
  }>();
  let cleaned = 0;
  let failed = 0;
  for (const candidate of candidates.results) {
    const claimed = await env.DB.prepare(
      `UPDATE instances
          SET rotation_cleanup_started_at = ?, credential_error = NULL
        WHERE id = ? AND fleet_id = ? AND credential_status = 'rotating'
          AND rotation_operation_id = ?
          AND rotation_delivered_at IS NULL
          AND (
            rotation_cleanup_started_at IS NULL OR
            rotation_cleanup_started_at <= ?
          )`,
    ).bind(
      now,
      candidate.id,
      candidate.fleet_id,
      candidate.rotation_operation_id,
      retryBefore,
    ).run();
    if (!claimed.meta.changes) continue;
    try {
      const cancellation = await cancelManagedStorageRotation(
        env,
        candidate.rotation_operation_id,
        candidate.fleet_id,
        candidate.id,
      );
      if (cancellation !== "cancelled") {
        throw new Error("delivered credential rotation cannot be abandoned automatically");
      }
      const reset = await env.DB.prepare(
        `UPDATE instances
            SET credential_status = 'active',
                pending_credential_id = NULL, pending_token_hash = NULL,
                rotation_operation_id = NULL, rotation_started_at = NULL,
                rotation_delivered_at = NULL,
                rotation_cleanup_started_at = NULL, credential_error = NULL
          WHERE id = ? AND fleet_id = ? AND credential_status = 'rotating'
            AND rotation_operation_id = ?
            AND rotation_delivered_at IS NULL
            AND rotation_cleanup_started_at = ?`,
      ).bind(
        candidate.id,
        candidate.fleet_id,
        candidate.rotation_operation_id,
        now,
      ).run();
      if (!reset.meta.changes) {
        throw new Error("credential rotation cleanup lost its D1 claim");
      }
      await env.DB.prepare(
        `INSERT OR IGNORE INTO audit_events (
           id, fleet_id, installation_id, event, details_json, created_at
         ) VALUES (?, ?, ?, 'installation_credential_rotation_abandoned', '{}', ?)`,
      ).bind(
        credentialAuditId("abandoned", candidate.rotation_operation_id),
        candidate.fleet_id,
        candidate.id,
        now,
      ).run();
      cleaned++;
    } catch (error) {
      failed++;
      await recordCredentialError(env, candidate.id, error);
    }
  }
  if (failed) {
    throw new Error(`credential rotation cleanup failed for ${failed} installation(s)`);
  }
  return { cleaned, failed };
}

async function prepareRotation(
  env: Env,
  row: CredentialRow,
): Promise<PreparedRotation> {
  if (
    row.credential_status !== "rotating" ||
    !row.credential_id ||
    !row.rotation_operation_id ||
    !row.rotation_started_at
  ) {
    throw new Error("installation has no pending credential rotation");
  }
  const storage = await rotateManagedStorage(
    env,
    row.rotation_operation_id,
    row.fleet_id,
    row.id,
    row.credential_id,
  );
  if (
    row.pending_credential_id &&
    row.pending_credential_id !== storage.credentialId
  ) {
    throw new Error("provisioner returned a different staged credential");
  }
  const credentialVersion = row.credential_version + 1;
  const installationToken = await signPayload<RotatedTokenPayload>({
    kind: "instance",
    exp: row.rotation_started_at + INSTALLATION_TOKEN_TTL_MS,
    instanceId: row.id,
    fleetId: row.fleet_id,
    environmentId: row.environment_id,
    credentialVersion,
  }, env.SESSION_SECRET);
  const tokenHash = await sha256(installationToken);
  const result = await env.DB.prepare(
    `UPDATE instances
        SET pending_credential_id = ?, pending_token_hash = ?,
            credential_error = NULL
      WHERE id = ? AND fleet_id = ? AND credential_status = 'rotating'
        AND rotation_operation_id = ?
        AND (pending_credential_id IS NULL OR pending_credential_id = ?)`,
  ).bind(
    storage.credentialId,
    tokenHash,
    row.id,
    row.fleet_id,
    row.rotation_operation_id,
    storage.credentialId,
  ).run();
  if (!result.meta.changes) {
    throw new Error("credential rotation changed while staging its replacement");
  }
  return {
    handoffId: row.rotation_operation_id,
    installationToken,
    credentialVersion,
    storage,
  };
}

function credentialForUser(
  env: Env,
  userId: string,
  installationId: string,
): Promise<InstallationCredentialRow | null> {
  return env.DB.prepare(
    `SELECT instances.id, instances.fleet_id, instances.environment_id,
            instances.credential_id, instances.credential_status,
            instances.credential_version, instances.pending_credential_id,
            instances.pending_token_hash, instances.rotation_operation_id,
            instances.rotation_started_at, instances.rotation_delivered_at,
            instances.rotation_cleanup_started_at,
            instances.last_credential_handoff_id, fleets.storage_origin,
            environments.slug AS environment_slug
       FROM instances
       JOIN fleets ON fleets.id = instances.fleet_id
       JOIN environments ON environments.id = instances.environment_id
      WHERE instances.id = ? AND fleets.owner_user_id = ?`,
  ).bind(installationId, userId).first<InstallationCredentialRow>();
}

function credentialById(
  env: Env,
  installationId: string,
): Promise<InstallationCredentialRow | null> {
  return env.DB.prepare(
    `SELECT instances.id, instances.fleet_id, instances.environment_id,
            instances.credential_id, instances.credential_status,
            instances.credential_version, instances.pending_credential_id,
            instances.pending_token_hash, instances.rotation_operation_id,
            instances.rotation_started_at, instances.rotation_delivered_at,
            instances.rotation_cleanup_started_at,
            instances.last_credential_handoff_id, fleets.storage_origin,
            environments.slug AS environment_slug
       FROM instances
       JOIN fleets ON fleets.id = instances.fleet_id
       JOIN environments ON environments.id = instances.environment_id
      WHERE instances.id = ?`,
  ).bind(installationId).first<InstallationCredentialRow>();
}

function rotationOperationId(
  fleetId: string,
  installationId: string,
  version: number,
): string {
  return `rotate_${compactId(fleetId)}_${compactId(installationId)}_v${version}`;
}

function revocationOperationId(
  installationId: string,
  version: number,
  index: number,
): string {
  return `revoke_${compactId(installationId)}_v${version}_${index}`;
}

function compactId(value: string): string {
  return value.replaceAll(/[^A-Za-z0-9]/g, "").slice(0, 40);
}

function credentialAuditId(event: string, value: string): string {
  return `credential_${event}_${compactId(value)}`;
}

async function recordCredentialError(
  env: Env,
  installationId: string,
  error: unknown,
): Promise<void> {
  const message = error instanceof Error ? error.message : String(error);
  await env.DB.prepare(
    "UPDATE instances SET credential_error = ? WHERE id = ?",
  ).bind(message.replace(/Bearer\s+\S+/gi, "Bearer [redacted]").slice(0, 500), installationId)
    .run();
}
