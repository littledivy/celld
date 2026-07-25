/// <reference path="../worker-configuration.d.ts" />

import type { SessionUser } from "./auth.ts";
import { managedStorageExportPage } from "./html.ts";
import { html } from "./http.ts";

const ID_PATTERN = /^[A-Za-z0-9_-]{8,100}$/;
const EXPORT_TTL_MS = 7 * 24 * 60 * 60 * 1000;
const EXPORT_PRINCIPAL_ID = "storage_export";

interface FleetStorageRow {
  id: string;
  storage_origin: "managed_r2" | "byo";
  bucket_name: string;
  bucket_endpoint: string;
  storage_status: string;
}

interface ExportRow {
  id: string;
  fleet_id: string;
  status: "pending" | "delivered" | "acknowledged" | "expired" | "failed";
  expires_at: number;
}

interface ProvisionerExportResponse {
  handoff_id?: unknown;
  bucket?: unknown;
  endpoint?: unknown;
  region?: unknown;
  access_key_id?: unknown;
  secret_access_key?: unknown;
  session_token?: unknown;
  expires_at?: unknown;
  error?: unknown;
}

class ProvisionerHandoffError extends Error {
  constructor(
    readonly status: number,
    readonly code: string | null,
  ) {
    super(`provisioner returned HTTP ${status}`);
    this.name = "ProvisionerHandoffError";
  }
}

export interface ManagedStorageExportCredential {
  handoffId: string;
  fleetId: string;
  bucket: string;
  endpoint: string;
  region: string;
  accessKeyId: string;
  secretAccessKey: string;
  sessionToken: string;
  expiresAt: number;
}

export async function startManagedStorageExport(
  request: Request,
  env: Env,
  user: SessionUser,
  now = Date.now(),
): Promise<Response> {
  if (!sameOrigin(request)) {
    return new Response("Invalid request origin.", { status: 403 });
  }
  const form = await request.formData();
  const fleetId = form.get("fleet_id");
  if (
    typeof fleetId !== "string" ||
    !ID_PATTERN.test(fleetId) ||
    form.get("confirmation") !== fleetId
  ) {
    return new Response("Type the fleet ID exactly to create a read-only export.", {
      status: 400,
    });
  }

  const fleet = await env.DB.prepare(
    `SELECT id, storage_origin, bucket_name, bucket_endpoint, storage_status
       FROM fleets
      WHERE id = ? AND owner_user_id = ?`,
  ).bind(fleetId, user.id).first<FleetStorageRow>();
  if (!fleet) return new Response("Fleet not found.", { status: 404 });
  if (fleet.storage_origin !== "managed_r2") {
    return new Response("BYO buckets are exported with customer-owned credentials.", {
      status: 409,
    });
  }
  if (
    !fleet.bucket_name ||
    !fleet.bucket_endpoint ||
    !["ready", "suspended"].includes(fleet.storage_status)
  ) {
    return new Response("This fleet does not have an exportable managed bucket.", {
      status: 409,
    });
  }

  await env.DB.prepare(
    `UPDATE managed_storage_exports
        SET status = 'expired', error = NULL
      WHERE fleet_id = ?
        AND status IN ('pending', 'delivered', 'failed')
        AND expires_at <= ?`,
  ).bind(fleetId, now).run();

  const candidate: ExportRow = {
    id: `export_${crypto.randomUUID()}`,
    fleet_id: fleetId,
    status: "pending",
    expires_at: now + EXPORT_TTL_MS,
  };
  const inserted = await env.DB.prepare(
    `INSERT OR IGNORE INTO managed_storage_exports (
       id, fleet_id, requested_by_user_id, status, requested_at, expires_at
     ) VALUES (?, ?, ?, 'pending', ?, ?)`,
  ).bind(candidate.id, fleetId, user.id, now, candidate.expires_at).run();
  const operation = inserted.meta.changes ? candidate : await activeExport(env.DB, fleetId, now);
  if (!operation) {
    return new Response("Export state changed concurrently; retry.", { status: 409 });
  }

  let credential: ManagedStorageExportCredential;
  try {
    const response = await env.PROVISIONER.fetch("https://provisioner.internal/export", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        operation_id: operation.id,
        fleet_id: fleet.id,
        installation_id: EXPORT_PRINCIPAL_ID,
      }),
    });
    if (!response.ok) {
      throw new ProvisionerHandoffError(
        response.status,
        await provisionerErrorCode(response),
      );
    }
    credential = decodeExportCredential(
      await response.json<ProvisionerExportResponse>(),
      operation.id,
      fleet,
      now,
    );
  } catch (error) {
    if (
      error instanceof ProvisionerHandoffError &&
      error.code === "credential_handoff_expired"
    ) {
      await markExportExpired(env.DB, operation.id);
      return new Response("This read-only export has expired.", { status: 410 });
    }
    if (
      error instanceof ProvisionerHandoffError &&
      error.code === "credential_handoff_already_acknowledged"
    ) {
      await markExportAcknowledged(env.DB, operation.id, fleetId, user.id, now);
      return new Response("This read-only export is no longer retrievable.", {
        status: 409,
      });
    }
    if (
      error instanceof ProvisionerHandoffError &&
      error.code === "credential_handoff_cancelled"
    ) {
      await markExportExpired(env.DB, operation.id);
      return new Response("This read-only export was cancelled.", { status: 409 });
    }
    await env.DB.prepare(
      `UPDATE managed_storage_exports
          SET status = 'failed', error = ?
        WHERE id = ? AND status IN ('pending', 'failed')`,
    ).bind(safeError(error), operation.id).run();
    return new Response(
      "The read-only export could not be prepared. No serving state changed; retry this action.",
      { status: 502 },
    );
  }

  const deliveredAt = Date.now();
  const delivered = await env.DB.prepare(
    `UPDATE managed_storage_exports
        SET status = 'delivered', delivered_at = COALESCE(delivered_at, ?),
            expires_at = ?, error = NULL
      WHERE id = ? AND status IN ('pending', 'delivered', 'failed')`,
  ).bind(deliveredAt, credential.expiresAt, operation.id).run();
  if (!delivered.meta.changes) {
    const current = await exportById(env.DB, operation.id, fleetId);
    return new Response(
      current?.status === "expired"
        ? "This read-only export has expired."
        : "This read-only export is no longer retrievable.",
      { status: current?.status === "expired" ? 410 : 409 },
    );
  }
  await env.DB.prepare(
    `INSERT OR IGNORE INTO audit_events (
       id, fleet_id, installation_id, actor_user_id, event, details_json, created_at
     ) VALUES (?, ?, NULL, ?, 'managed_storage_export_delivered', ?, ?)`,
  ).bind(
    `storage_export_delivered_${compactId(operation.id)}`,
    fleetId,
    user.id,
    JSON.stringify({ export_id: operation.id, expires_at: credential.expiresAt }),
    deliveredAt,
  ).run();
  return html(managedStorageExportPage(user, credential));
}

export async function acknowledgeManagedStorageExport(
  request: Request,
  env: Env,
  user: SessionUser,
  now = Date.now(),
): Promise<Response> {
  if (!sameOrigin(request)) {
    return new Response("Invalid request origin.", { status: 403 });
  }
  const form = await request.formData();
  const exportId = form.get("export_id");
  const fleetId = form.get("fleet_id");
  if (
    typeof exportId !== "string" ||
    typeof fleetId !== "string" ||
    !ID_PATTERN.test(exportId) ||
    !ID_PATTERN.test(fleetId)
  ) {
    return new Response("Invalid export acknowledgement.", { status: 400 });
  }
  const operation = await env.DB.prepare(
    `SELECT managed_storage_exports.id, managed_storage_exports.fleet_id,
            managed_storage_exports.status, managed_storage_exports.expires_at
       FROM managed_storage_exports
       JOIN fleets ON fleets.id = managed_storage_exports.fleet_id
      WHERE managed_storage_exports.id = ?
        AND managed_storage_exports.fleet_id = ?
        AND fleets.owner_user_id = ?`,
  ).bind(exportId, fleetId, user.id).first<ExportRow>();
  if (!operation) return new Response("Export not found.", { status: 404 });
  if (operation.status === "acknowledged") return storageRedirect(request);
  if (operation.expires_at <= now || operation.status === "expired") {
    await env.DB.prepare(
      `UPDATE managed_storage_exports SET status = 'expired', error = NULL
        WHERE id = ? AND status != 'acknowledged'`,
    ).bind(exportId).run();
    return new Response("This read-only export has expired.", { status: 410 });
  }
  if (operation.status !== "delivered") {
    return new Response("This read-only export has not been delivered.", { status: 409 });
  }

  const response = await env.PROVISIONER.fetch("https://provisioner.internal/ack", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      operation_id: exportId,
      fleet_id: fleetId,
      installation_id: EXPORT_PRINCIPAL_ID,
    }),
  });
  if (!response.ok) {
    const code = await provisionerErrorCode(response);
    if (code === "credential_handoff_expired") {
      await markExportExpired(env.DB, exportId);
      return new Response("This read-only export has expired.", { status: 410 });
    }
    if (code === "credential_handoff_cancelled") {
      await markExportExpired(env.DB, exportId);
      return new Response("This read-only export was cancelled.", { status: 409 });
    }
    return new Response(
      "The acknowledgement could not be completed. Keep this page and retry.",
      { status: 502 },
    );
  }

  const results = await env.DB.batch([
    env.DB.prepare(
      `UPDATE managed_storage_exports
          SET status = 'acknowledged', acknowledged_at = ?, error = NULL
        WHERE id = ? AND status = 'delivered'`,
    ).bind(now, exportId),
    env.DB.prepare(
      `INSERT OR IGNORE INTO audit_events (
         id, fleet_id, installation_id, actor_user_id, event, details_json, created_at
       ) VALUES (?, ?, NULL, ?, 'managed_storage_export_acknowledged', ?, ?)`,
    ).bind(
      `storage_export_ack_${compactId(exportId)}`,
      fleetId,
      user.id,
      JSON.stringify({ export_id: exportId }),
      now,
    ),
  ]);
  if (!results[0]?.meta.changes) {
    const current = await exportById(env.DB, exportId, fleetId);
    if (current?.status !== "acknowledged") {
      return new Response("Export state changed concurrently; retry.", { status: 409 });
    }
  }
  return storageRedirect(request);
}

async function markExportAcknowledged(
  db: D1Database,
  exportId: string,
  fleetId: string,
  userId: string,
  now: number,
): Promise<void> {
  await db.batch([
    db.prepare(
      `UPDATE managed_storage_exports
          SET status = 'acknowledged', acknowledged_at = COALESCE(acknowledged_at, ?),
              error = NULL
        WHERE id = ? AND status IN ('pending', 'delivered', 'failed')`,
    ).bind(now, exportId),
    db.prepare(
      `INSERT OR IGNORE INTO audit_events (
         id, fleet_id, installation_id, actor_user_id, event, details_json, created_at
       ) VALUES (?, ?, NULL, ?, 'managed_storage_export_acknowledged', ?, ?)`,
    ).bind(
      `storage_export_ack_${compactId(exportId)}`,
      fleetId,
      userId,
      JSON.stringify({ export_id: exportId, reconciled: true }),
      now,
    ),
  ]);
}

async function markExportExpired(db: D1Database, exportId: string): Promise<void> {
  await db.prepare(
    `UPDATE managed_storage_exports
        SET status = 'expired', error = NULL
      WHERE id = ? AND status != 'acknowledged'`,
  ).bind(exportId).run();
}

async function activeExport(
  db: D1Database,
  fleetId: string,
  now: number,
): Promise<ExportRow | null> {
  return await db.prepare(
    `SELECT id, fleet_id, status, expires_at
       FROM managed_storage_exports
      WHERE fleet_id = ?
        AND status IN ('pending', 'delivered', 'failed')
        AND expires_at > ?
      ORDER BY requested_at DESC
      LIMIT 1`,
  ).bind(fleetId, now).first<ExportRow>();
}

async function exportById(
  db: D1Database,
  exportId: string,
  fleetId: string,
): Promise<ExportRow | null> {
  return await db.prepare(
    `SELECT id, fleet_id, status, expires_at
       FROM managed_storage_exports
      WHERE id = ? AND fleet_id = ?`,
  ).bind(exportId, fleetId).first<ExportRow>();
}

function decodeExportCredential(
  body: ProvisionerExportResponse,
  operationId: string,
  fleet: FleetStorageRow,
  now: number,
): ManagedStorageExportCredential {
  const handoffId = requiredString(body.handoff_id, "handoff_id");
  const bucket = requiredString(body.bucket, "bucket");
  const endpoint = requiredString(body.endpoint, "endpoint", 1_000);
  const region = requiredString(body.region, "region");
  const accessKeyId = requiredString(body.access_key_id, "access_key_id", 1_000);
  const secretAccessKey = requiredString(body.secret_access_key, "secret_access_key", 1_000);
  const sessionToken = requiredString(body.session_token, "session_token", 10_000);
  if (
    handoffId !== operationId ||
    bucket !== fleet.bucket_name ||
    endpoint !== fleet.bucket_endpoint
  ) {
    throw new Error("provisioner export identity did not match the fleet");
  }
  const expiresAt = body.expires_at;
  if (
    typeof expiresAt !== "number" ||
    !Number.isSafeInteger(expiresAt) ||
    expiresAt <= now ||
    expiresAt > now + EXPORT_TTL_MS + 5 * 60 * 1000
  ) {
    throw new Error("provisioner export expiry is invalid");
  }
  return {
    handoffId,
    fleetId: fleet.id,
    bucket,
    endpoint,
    region,
    accessKeyId,
    secretAccessKey,
    sessionToken,
    expiresAt,
  };
}

function requiredString(value: unknown, field: string, maxLength = 500): string {
  if (typeof value !== "string" || !value || value.length > maxLength) {
    throw new Error(`provisioner export response omitted ${field}`);
  }
  return value;
}

async function provisionerErrorCode(response: Response): Promise<string | null> {
  const body = await response.json<{ error?: unknown }>().catch(
    (): { error?: unknown } => ({}),
  );
  return typeof body.error === "string" && ID_PATTERN.test(body.error) ? body.error : null;
}

function sameOrigin(request: Request): boolean {
  return request.headers.get("Origin") === new URL(request.url).origin;
}

function storageRedirect(request: Request): Response {
  return Response.redirect(
    new URL("/control?view=storage&export=acknowledged", request.url).toString(),
    303,
  );
}

function compactId(value: string): string {
  return value.replaceAll(/[^A-Za-z0-9]/g, "").slice(0, 80);
}

function safeError(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  return message.replace(/Bearer\s+\S+/gi, "Bearer [redacted]").slice(0, 500);
}
