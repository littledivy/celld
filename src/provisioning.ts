/// <reference path="../worker-configuration.d.ts" />

export interface ManagedStorageCredential {
  handoffId: string;
  bucket: string;
  endpoint: string;
  region: string;
  credentialId: string;
  accessKeyId: string;
  secretAccessKey: string;
}

export class ManagedStorageSoftSuspendedError extends Error {
  constructor() {
    super("managed storage provisioning is soft-suspended");
    this.name = "ManagedStorageSoftSuspendedError";
  }
}

interface ProvisionerResponse {
  handoff_id?: unknown;
  bucket?: unknown;
  endpoint?: unknown;
  region?: unknown;
  credential_id?: unknown;
  access_key_id?: unknown;
  secret_access_key?: unknown;
  error?: unknown;
}

export async function provisionManagedStorage(
  env: Env,
  fleetId: string,
  installationId: string,
): Promise<ManagedStorageCredential> {
  const operationId = provisioningOperationId(fleetId, installationId);
  const now = Date.now();
  const started = await env.DB.batch([
    env.DB.prepare(
      `UPDATE fleets
          SET storage_status = CASE
                WHEN bucket_name IS NULL THEN 'provisioning'
                ELSE storage_status
              END,
              provisioning_operation_id = COALESCE(provisioning_operation_id, ?),
              provisioning_attempts = provisioning_attempts + 1,
              provisioning_error = NULL
        WHERE id = ? AND storage_origin = 'managed_r2'
          AND storage_status != 'suspended'`,
    ).bind(operationId, fleetId),
    env.DB.prepare(
      `INSERT INTO provisioning_attempts (
         id, fleet_id, installation_id, operation_id, status, created_at
       )
       SELECT ?, id, NULL, ?, 'started', ?
         FROM fleets
        WHERE id = ? AND storage_origin = 'managed_r2'
          AND storage_status != 'suspended'
       ON CONFLICT(operation_id) DO UPDATE SET
         status = 'started', error = NULL, completed_at = NULL`,
    ).bind(crypto.randomUUID(), operationId, now, fleetId),
  ]);
  if (!started[0]?.meta.changes) {
    const fleet = await env.DB.prepare(
      "SELECT storage_status FROM fleets WHERE id = ?",
    ).bind(fleetId).first<{ storage_status: string }>();
    if (fleet?.storage_status === "suspended") {
      throw new ManagedStorageSoftSuspendedError();
    }
    throw new Error("managed storage fleet does not exist");
  }

  try {
    const response = await env.PROVISIONER.fetch("https://provisioner.internal/provision", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        operation_id: operationId,
        fleet_id: fleetId,
        installation_id: installationId,
      }),
    });
    if (!response.ok) {
      throw new Error(`provisioner returned HTTP ${response.status}`);
    }
    const body = await response.json<ProvisionerResponse>();
    const result = decodeCredential(body);
    const completedAt = Date.now();
    await env.DB.batch([
      env.DB.prepare(
        `UPDATE fleets
            SET storage_status = 'ready', bucket_name = ?, bucket_endpoint = ?,
                bucket_region = ?, provisioning_error = NULL,
                provisioned_at = COALESCE(provisioned_at, ?)
          WHERE id = ? AND storage_status != 'suspended'`,
      ).bind(result.bucket, result.endpoint, result.region, completedAt, fleetId),
      env.DB.prepare(
        `UPDATE provisioning_attempts
            SET status = 'succeeded', completed_at = ?, error = NULL
          WHERE operation_id = ?`,
      ).bind(completedAt, operationId),
      env.DB.prepare(
        `INSERT INTO audit_events (
           id, fleet_id, installation_id, event, details_json, created_at
         ) VALUES (?, ?, NULL, 'managed_storage_provisioned', ?, ?)`,
      ).bind(
        crypto.randomUUID(),
        fleetId,
        JSON.stringify({ bucket: result.bucket, installation_id: installationId }),
        completedAt,
      ),
    ]);
    return result;
  } catch (error) {
    const message = safeError(error);
    const completedAt = Date.now();
    await env.DB.batch([
      env.DB.prepare(
        `UPDATE fleets
            SET storage_status = CASE
                  WHEN bucket_name IS NULL THEN 'failed'
                  ELSE storage_status
                END,
                provisioning_error = ?
          WHERE id = ?`,
      ).bind(message, fleetId),
      env.DB.prepare(
        `UPDATE provisioning_attempts
            SET status = 'failed', completed_at = ?, error = ?
          WHERE operation_id = ?`,
      ).bind(completedAt, message, operationId),
    ]);
    throw error;
  }
}

function decodeCredential(body: ProvisionerResponse): ManagedStorageCredential {
  const handoffId = requiredString(body.handoff_id, "handoff_id");
  const bucket = requiredString(body.bucket, "bucket");
  const endpoint = requiredString(body.endpoint, "endpoint");
  const region = requiredString(body.region, "region");
  const credentialId = requiredString(body.credential_id, "credential_id");
  const accessKeyId = requiredString(body.access_key_id, "access_key_id");
  const secretAccessKey = requiredString(body.secret_access_key, "secret_access_key");
  return {
    handoffId,
    bucket,
    endpoint,
    region,
    credentialId,
    accessKeyId,
    secretAccessKey,
  };
}

export async function acknowledgeManagedStorage(
  env: Env,
  fleetId: string,
  installationId: string,
  handoffId: string,
): Promise<void> {
  const expected = provisioningOperationId(fleetId, installationId);
  if (handoffId !== expected) {
    throw new Error("credential handoff does not belong to this installation");
  }
  const response = await env.PROVISIONER.fetch("https://provisioner.internal/ack", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      operation_id: handoffId,
      fleet_id: fleetId,
      installation_id: installationId,
    }),
  });
  if (!response.ok) {
    throw new Error(`credential handoff acknowledgement returned HTTP ${response.status}`);
  }
  await env.DB.prepare(
    `INSERT INTO audit_events (
       id, fleet_id, installation_id, event, details_json, created_at
     ) VALUES (?, ?, ?, 'managed_storage_credential_delivered', '{}', ?)`,
  ).bind(crypto.randomUUID(), fleetId, installationId, Date.now()).run();
}

export async function rotateManagedStorage(
  env: Env,
  operationId: string,
  fleetId: string,
  installationId: string,
  previousCredentialId: string,
): Promise<ManagedStorageCredential> {
  const response = await env.PROVISIONER.fetch("https://provisioner.internal/rotate", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      operation_id: operationId,
      fleet_id: fleetId,
      installation_id: installationId,
      credential_id: previousCredentialId,
    }),
  });
  if (!response.ok) {
    throw new Error(`credential rotation returned HTTP ${response.status}`);
  }
  return decodeCredential(await response.json<ProvisionerResponse>());
}

export async function finalizeManagedStorageRotation(
  env: Env,
  operationId: string,
  fleetId: string,
  installationId: string,
): Promise<void> {
  const response = await env.PROVISIONER.fetch("https://provisioner.internal/finalize", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      operation_id: operationId,
      fleet_id: fleetId,
      installation_id: installationId,
    }),
  });
  if (!response.ok) {
    throw new Error(`credential rotation finalization returned HTTP ${response.status}`);
  }
}

export async function cancelManagedStorageRotation(
  env: Env,
  operationId: string,
  fleetId: string,
  installationId: string,
): Promise<"cancelled" | "already_acknowledged"> {
  const response = await env.PROVISIONER.fetch("https://provisioner.internal/cancel", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      operation_id: operationId,
      fleet_id: fleetId,
      installation_id: installationId,
    }),
  });
  if (response.ok) return "cancelled";
  if (response.status === 409) {
    const body = await response.json<{ error?: unknown }>().catch(
      (): { error?: unknown } => ({}),
    );
    if (body.error === "credential_handoff_already_acknowledged") {
      return "already_acknowledged";
    }
  }
  throw new Error(`credential rotation cancellation returned HTTP ${response.status}`);
}

export async function revokeManagedStorageCredential(
  env: Env,
  operationId: string,
  fleetId: string,
  installationId: string,
  credentialId: string,
): Promise<void> {
  const response = await env.PROVISIONER.fetch("https://provisioner.internal/revoke", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      operation_id: operationId,
      fleet_id: fleetId,
      installation_id: installationId,
      credential_id: credentialId,
    }),
  });
  if (!response.ok) {
    throw new Error(`credential revocation returned HTTP ${response.status}`);
  }
}

export function provisioningOperationId(fleetId: string, installationId: string): string {
  return `provision_${fleetId.replaceAll("-", "")}_${installationId.replaceAll("-", "")}`;
}

function requiredString(value: unknown, field: string): string {
  if (typeof value !== "string" || !value || value.length > 500) {
    throw new Error(`provisioner response omitted ${field}`);
  }
  return value;
}

function safeError(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  return message.replace(/Bearer\s+\S+/gi, "Bearer [redacted]").slice(0, 500);
}
