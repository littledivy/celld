/// <reference path="../worker-configuration.d.ts" />

import type { SessionUser } from "./auth.ts";
import { sameOriginForm } from "./http.ts";
import { revokeManagedStorageCredential } from "./provisioning.ts";

const FLEET_ID_PATTERN = /^[A-Za-z0-9_-]{8,100}$/;
const STALE_ATTEMPT_MS = 60_000;
const ADVANCE_BATCH_SIZE = 10;
const CONTAINMENT_REASONS = new Set([
  "confirmed_credential_compromise",
  "provider_security_incident",
  "approved_billing_containment",
]);
const SECURITY_OVERRIDE_REASONS = new Set([
  "confirmed_credential_compromise",
  "provider_security_incident",
]);

type ContainmentAction = "start" | "retry";

interface ContainmentRow {
  id: string;
  fleet_id: string;
  status: "pending" | "in_progress" | "partial" | "complete";
  credential_count: number;
}

interface TargetRow {
  id: string;
  installation_id: string;
  credential_id: string;
  operation_id: string | null;
  status: "pending" | "revoking" | "revoked" | "failed";
  attempts: number;
}

export interface ContainmentProgress {
  id: string;
  status: "pending" | "in_progress" | "partial" | "complete";
  credentialCount: number;
  revokedCount: number;
  failedCount: number;
}

export async function changeManagedStorageContainment(
  request: Request,
  env: Env,
  user: SessionUser,
  action: ContainmentAction,
): Promise<Response> {
  if (!sameOriginForm(request)) {
    return new Response("Invalid request origin.", { status: 403 });
  }
  const form = await request.formData();
  const fleetId = form.get("fleet_id");
  const confirmation = form.get("confirmation");
  const expectedCount = integer(form.get("credential_count"));
  if (
    typeof fleetId !== "string" ||
    !FLEET_ID_PATTERN.test(fleetId) ||
    confirmation !== fleetId ||
    expectedCount === null ||
    expectedCount < 1
  ) {
    return new Response(
      "Type the fleet ID and displayed credential count exactly to confirm containment.",
      { status: 400 },
    );
  }

  const existing = await containmentForFleet(env.DB, fleetId);
  if (action === "retry") {
    if (!existing) return new Response("Containment operation not found.", { status: 404 });
    if (existing.credential_count !== expectedCount) {
      return new Response("Credential count confirmation does not match the operation.", {
        status: 400,
      });
    }
    await advanceManagedStorageContainment(env, existing.id);
    return operatorRedirect(request);
  }
  if (existing) {
    if (existing.credential_count !== expectedCount) {
      return new Response("Credential count confirmation does not match the operation.", {
        status: 409,
      });
    }
    await advanceManagedStorageContainment(env, existing.id);
    return operatorRedirect(request);
  }

  const reason = form.get("reason");
  const exportDisposition = form.get("export_disposition");
  if (typeof reason !== "string" || !CONTAINMENT_REASONS.has(reason)) {
    return new Response("Select a valid containment reason.", { status: 400 });
  }
  if (
    exportDisposition !== "acknowledged_export" &&
    exportDisposition !== "immediate_security_override"
  ) {
    return new Response("Select a valid export disposition.", { status: 400 });
  }
  if (
    exportDisposition === "immediate_security_override" &&
    !SECURITY_OVERRIDE_REASONS.has(reason)
  ) {
    return new Response(
      "Only a confirmed security incident can override the read-only export handoff.",
      { status: 409 },
    );
  }

  const fleet = await env.DB.prepare(
    `SELECT storage_status, storage_containment_status, bucket_name,
            EXISTS (
              SELECT 1 FROM managed_storage_exports
               WHERE managed_storage_exports.fleet_id = fleets.id
                 AND managed_storage_exports.status = 'acknowledged'
            ) AS export_acknowledged
       FROM fleets
      WHERE id = ? AND storage_origin = 'managed_r2'`,
  ).bind(fleetId).first<{
    storage_status: string;
    storage_containment_status: string;
    bucket_name: string | null;
    export_acknowledged: number;
  }>();
  if (!fleet) return new Response("Fleet not found.", { status: 404 });
  if (
    fleet.storage_status !== "suspended" ||
    fleet.storage_containment_status !== "none" ||
    !fleet.bucket_name
  ) {
    return new Response(
      "Hard containment requires a soft-suspended managed bucket with no existing operation.",
      { status: 409 },
    );
  }
  if (exportDisposition === "acknowledged_export" && !fleet.export_acknowledged) {
    return new Response(
      "No acknowledged read-only export exists for this fleet.",
      { status: 409 },
    );
  }

  const counts = await providerCredentialCounts(env.DB, fleetId);
  if (counts.total !== counts.distinct) {
    return new Response(
      "Provider credential integrity check failed; duplicate credential IDs require investigation.",
      { status: 409 },
    );
  }
  if (counts.distinct !== expectedCount) {
    return new Response(
      "The live credential count changed; reload the operator page before containment.",
      { status: 409 },
    );
  }

  const now = Date.now();
  const containmentId = `contain_${crypto.randomUUID().replaceAll("-", "")}`;
  const results = await env.DB.batch([
    env.DB.prepare(
      `UPDATE fleets
          SET storage_containment_status = 'in_progress',
              storage_containment_id = ?
        WHERE id = ? AND storage_status = 'suspended'
          AND storage_containment_status = 'none'
          AND bucket_name IS NOT NULL
          AND NOT EXISTS (
            SELECT 1 FROM provisioning_attempts
             WHERE provisioning_attempts.fleet_id = fleets.id
               AND provisioning_attempts.status = 'started'
          )
          AND NOT EXISTS (
            SELECT 1 FROM instance_claims
             WHERE instance_claims.fleet_id = fleets.id
               AND instance_claims.status = 'approved'
               AND instance_claims.credential_delivery_started_at IS NOT NULL
          )
          AND NOT EXISTS (
            SELECT 1 FROM instances
             WHERE instances.fleet_id = fleets.id
               AND instances.credential_status = 'rotating'
          )
          AND ? = (
            SELECT COUNT(DISTINCT credential_id)
              FROM (
                SELECT credential_id
                  FROM instances
                 WHERE fleet_id = fleets.id
                   AND credential_status IN ('active', 'rotating')
                   AND credential_id IS NOT NULL
                UNION ALL
                SELECT pending_credential_id AS credential_id
                  FROM instances
                 WHERE fleet_id = fleets.id
                   AND credential_status != 'revoked'
                   AND pending_credential_id IS NOT NULL
              )
          )`,
    ).bind(containmentId, fleetId, expectedCount),
    env.DB.prepare(
      `INSERT INTO managed_storage_containments (
         id, fleet_id, requested_by_user_id, reason, export_disposition,
         status, credential_count, requested_at, updated_at
       )
       SELECT ?, id, ?, ?, ?, 'pending', ?, ?, ?
         FROM fleets
        WHERE id = ? AND storage_containment_id = ?`,
    ).bind(
      containmentId,
      user.id,
      reason,
      exportDisposition,
      expectedCount,
      now,
      now,
      fleetId,
      containmentId,
    ),
    env.DB.prepare(
      `INSERT INTO managed_storage_containment_credentials (
         id, containment_id, installation_id, credential_id, credential_kind, status
       )
       SELECT ? || ':active:' || instances.id, ?, instances.id,
              instances.credential_id, 'active', 'pending'
         FROM instances
         JOIN fleets ON fleets.id = instances.fleet_id
        WHERE instances.fleet_id = ?
          AND instances.credential_status IN ('active', 'rotating')
          AND instances.credential_id IS NOT NULL
          AND fleets.storage_containment_id = ?`,
    ).bind(containmentId, containmentId, fleetId, containmentId),
    env.DB.prepare(
      `INSERT INTO managed_storage_containment_credentials (
         id, containment_id, installation_id, credential_id, credential_kind, status
       )
       SELECT ? || ':pending:' || instances.id, ?, instances.id,
              instances.pending_credential_id, 'pending', 'pending'
         FROM instances
         JOIN fleets ON fleets.id = instances.fleet_id
        WHERE instances.fleet_id = ?
          AND instances.credential_status != 'revoked'
          AND instances.pending_credential_id IS NOT NULL
          AND fleets.storage_containment_id = ?`,
    ).bind(containmentId, containmentId, fleetId, containmentId),
    env.DB.prepare(
      `INSERT INTO audit_events (
         id, fleet_id, installation_id, actor_user_id, event, details_json, created_at
       )
       SELECT 'storage_containment_requested_' || id, fleet_id, NULL, ?,
              'managed_storage_containment_requested', ?, ?
         FROM managed_storage_containments WHERE id = ?`,
    ).bind(
      user.id,
      JSON.stringify({
        reason,
        export_disposition: exportDisposition,
        credential_count: expectedCount,
      }),
      now,
      containmentId,
    ),
  ]);
  if (!results[0]?.meta.changes || !results[1]?.meta.changes) {
    return new Response(
      "Managed storage policy or credential state changed concurrently; reload and retry.",
      { status: 409 },
    );
  }
  const created = await containmentForFleet(env.DB, fleetId);
  if (!created || created.credential_count !== expectedCount) {
    throw new Error("containment operation did not persist its credential snapshot");
  }
  const targets = await env.DB.prepare(
    `SELECT COUNT(*) AS count
       FROM managed_storage_containment_credentials
      WHERE containment_id = ?`,
  ).bind(containmentId).first<{ count: number }>();
  if (targets?.count !== expectedCount) {
    throw new Error("containment credential snapshot count is inconsistent");
  }

  await advanceManagedStorageContainment(env, containmentId, now);
  return operatorRedirect(request);
}

export async function advanceManagedStorageContainment(
  env: Env,
  containmentId: string,
  now = Date.now(),
): Promise<ContainmentProgress> {
  const containment = await env.DB.prepare(
    `SELECT id, fleet_id, status, credential_count
       FROM managed_storage_containments WHERE id = ?`,
  ).bind(containmentId).first<ContainmentRow>();
  if (!containment) throw new Error("containment operation not found");
  if (containment.status === "complete") return readProgress(env.DB, containmentId);

  await env.DB.prepare(
    `UPDATE managed_storage_containments
        SET status = 'in_progress', updated_at = ?
      WHERE id = ? AND status != 'complete'`,
  ).bind(now, containmentId).run();

  const candidates = await env.DB.prepare(
    `SELECT id, installation_id, credential_id, operation_id, status, attempts
       FROM managed_storage_containment_credentials
      WHERE containment_id = ?
        AND (
          status IN ('pending', 'failed') OR
          (status = 'revoking' AND attempt_started_at <= ?)
        )
      ORDER BY installation_id, credential_kind, id
      LIMIT ?`,
  ).bind(containmentId, now - STALE_ATTEMPT_MS, ADVANCE_BATCH_SIZE).all<TargetRow>();

  for (const candidate of candidates.results) {
    const operationId = candidate.operation_id ??
      `contain_revoke_${crypto.randomUUID().replaceAll("-", "")}`;
    const claimed = await env.DB.prepare(
      `UPDATE managed_storage_containment_credentials
          SET status = 'revoking', operation_id = COALESCE(operation_id, ?),
              attempts = attempts + 1, attempt_started_at = ?,
              completed_at = NULL, error = NULL
        WHERE id = ? AND containment_id = ?
          AND (
            status IN ('pending', 'failed') OR
            (status = 'revoking' AND attempt_started_at <= ?)
          )`,
    ).bind(
      operationId,
      now,
      candidate.id,
      containmentId,
      now - STALE_ATTEMPT_MS,
    ).run();
    if (!claimed.meta.changes) continue;

    const attempt = await env.DB.prepare(
      `SELECT operation_id, attempts
         FROM managed_storage_containment_credentials WHERE id = ?`,
    ).bind(candidate.id).first<{ operation_id: string; attempts: number }>();
    if (!attempt?.operation_id) {
      throw new Error("containment target claim omitted its provider operation ID");
    }
    try {
      await revokeManagedStorageCredential(
        env,
        attempt.operation_id,
        containment.fleet_id,
        candidate.installation_id,
        candidate.credential_id,
      );
      const completedAt = Date.now();
      await env.DB.batch([
        env.DB.prepare(
          `UPDATE managed_storage_containment_credentials
              SET status = 'revoked', completed_at = ?, error = NULL
            WHERE id = ? AND containment_id = ? AND status = 'revoking'
              AND operation_id = ?`,
        ).bind(completedAt, candidate.id, containmentId, attempt.operation_id),
        resultAudit(
          env.DB,
          containment,
          candidate,
          attempt.attempts,
          "managed_storage_containment_credential_revoked",
          {},
          completedAt,
        ),
      ]);
    } catch (error) {
      const message = safeError(error);
      const failedAt = Date.now();
      await env.DB.batch([
        env.DB.prepare(
          `UPDATE managed_storage_containment_credentials
              SET status = 'failed', completed_at = NULL, error = ?
            WHERE id = ? AND containment_id = ? AND status = 'revoking'
              AND operation_id = ?`,
        ).bind(message, candidate.id, containmentId, attempt.operation_id),
        resultAudit(
          env.DB,
          containment,
          candidate,
          attempt.attempts,
          "managed_storage_containment_credential_failed",
          { error: message },
          failedAt,
        ),
      ]);
    }
  }

  await reconcileContainment(env.DB, containment, Date.now());
  return readProgress(env.DB, containmentId);
}

async function reconcileContainment(
  db: D1Database,
  containment: ContainmentRow,
  now: number,
): Promise<void> {
  const counts = await db.prepare(
    `SELECT COUNT(*) AS total,
            SUM(CASE WHEN status = 'revoked' THEN 1 ELSE 0 END) AS revoked,
            SUM(CASE WHEN status = 'failed' THEN 1 ELSE 0 END) AS failed,
            MIN(CASE WHEN status = 'failed' THEN error END) AS last_error
       FROM managed_storage_containment_credentials
      WHERE containment_id = ?`,
  ).bind(containment.id).first<{
    total: number;
    revoked: number;
    failed: number;
    last_error: string | null;
  }>();
  if (!counts || counts.total !== containment.credential_count) {
    throw new Error("containment progress does not match its credential snapshot");
  }
  const complete = counts.revoked === counts.total;
  const status = complete
    ? "complete"
    : counts.failed > 0 || counts.revoked > 0
    ? "partial"
    : "in_progress";
  const statements: D1PreparedStatement[] = [
    db.prepare(
      `UPDATE instances
          SET credential_status = 'revoked',
              revoked_at = COALESCE(revoked_at, ?),
              pending_credential_id = NULL, pending_token_hash = NULL,
              rotation_operation_id = NULL, rotation_started_at = NULL,
              rotation_delivered_at = NULL, rotation_cleanup_started_at = NULL,
              credential_error = NULL
        WHERE fleet_id = ?
          AND EXISTS (
            SELECT 1 FROM managed_storage_containment_credentials AS target
             WHERE target.containment_id = ?
               AND target.installation_id = instances.id
          )
          AND NOT EXISTS (
            SELECT 1 FROM managed_storage_containment_credentials AS target
             WHERE target.containment_id = ?
               AND target.installation_id = instances.id
               AND target.status != 'revoked'
          )`,
    ).bind(now, containment.fleet_id, containment.id, containment.id),
    db.prepare(
      `UPDATE managed_storage_containments
          SET status = ?, revoked_count = ?, failed_count = ?,
              updated_at = ?, completed_at = ?, last_error = ?
        WHERE id = ?`,
    ).bind(
      status,
      counts.revoked,
      counts.failed,
      now,
      complete ? now : null,
      counts.last_error,
      containment.id,
    ),
  ];
  if (complete) {
    statements.push(
      db.prepare(
        `UPDATE fleets
            SET storage_containment_status = 'contained',
                storage_contained_at = ?
          WHERE id = ? AND storage_containment_id = ?
            AND storage_containment_status = 'in_progress'`,
      ).bind(now, containment.fleet_id, containment.id),
      db.prepare(
        `INSERT OR IGNORE INTO audit_events (
           id, fleet_id, installation_id, event, details_json, created_at
         ) VALUES (?, ?, NULL, 'managed_storage_containment_completed', ?, ?)`,
      ).bind(
        `storage_containment_completed_${containment.id}`,
        containment.fleet_id,
        JSON.stringify({ credential_count: counts.total }),
        now,
      ),
    );
  }
  await db.batch(statements);
}

function resultAudit(
  db: D1Database,
  containment: ContainmentRow,
  candidate: TargetRow,
  attempt: number,
  event: string,
  details: Record<string, unknown>,
  now: number,
): D1PreparedStatement {
  return db.prepare(
    `INSERT OR IGNORE INTO audit_events (
       id, fleet_id, installation_id, event, details_json, created_at
     ) VALUES (?, ?, ?, ?, ?, ?)`,
  ).bind(
    `storage_containment_result_${candidate.id}_a${attempt}`,
    containment.fleet_id,
    candidate.installation_id,
    event,
    JSON.stringify({
      containment_id: containment.id,
      target_id: candidate.id,
      attempt,
      ...details,
    }),
    now,
  );
}

async function readProgress(
  db: D1Database,
  containmentId: string,
): Promise<ContainmentProgress> {
  const row = await db.prepare(
    `SELECT id, status, credential_count, revoked_count, failed_count
       FROM managed_storage_containments WHERE id = ?`,
  ).bind(containmentId).first<{
    id: string;
    status: ContainmentProgress["status"];
    credential_count: number;
    revoked_count: number;
    failed_count: number;
  }>();
  if (!row) throw new Error("containment operation disappeared");
  return {
    id: row.id,
    status: row.status,
    credentialCount: row.credential_count,
    revokedCount: row.revoked_count,
    failedCount: row.failed_count,
  };
}

function containmentForFleet(
  db: D1Database,
  fleetId: string,
): Promise<ContainmentRow | null> {
  return db.prepare(
    `SELECT id, fleet_id, status, credential_count
       FROM managed_storage_containments WHERE fleet_id = ?`,
  ).bind(fleetId).first<ContainmentRow>();
}

async function providerCredentialCounts(
  db: D1Database,
  fleetId: string,
): Promise<{ total: number; distinct: number }> {
  const row = await db.prepare(
    `SELECT COUNT(*) AS total, COUNT(DISTINCT credential_id) AS distinct_count
       FROM (
         SELECT credential_id
           FROM instances
          WHERE fleet_id = ? AND credential_status IN ('active', 'rotating')
            AND credential_id IS NOT NULL
         UNION ALL
         SELECT pending_credential_id AS credential_id
           FROM instances
          WHERE fleet_id = ? AND credential_status != 'revoked'
            AND pending_credential_id IS NOT NULL
       )`,
  ).bind(fleetId, fleetId).first<{ total: number; distinct_count: number }>();
  return {
    total: row?.total ?? 0,
    distinct: row?.distinct_count ?? 0,
  };
}

function integer(value: FormDataEntryValue | null): number | null {
  if (typeof value !== "string" || !/^[0-9]+$/.test(value)) return null;
  const parsed = Number(value);
  return Number.isSafeInteger(parsed) ? parsed : null;
}

function safeError(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  return message.replace(/Bearer\s+\S+/gi, "Bearer [redacted]").slice(0, 500);
}

function operatorRedirect(request: Request): Response {
  return Response.redirect(new URL("/control/operator", request.url).toString(), 303);
}
