/// <reference path="../../worker-configuration.d.ts" />

interface ProvisionerCredentials {
  CLOUDFLARE_ACCOUNT_ID: string;
  CLOUDFLARE_PROVISIONER_TOKEN: string;
  R2_BUCKET_WRITE_PERMISSION_ID: string;
  R2_EXPORT_PARENT_ACCESS_KEY_ID: string;
}

interface ProvisionerEnv extends ProvisionerCredentials {
  PROVISIONING_OPERATIONS: DurableObjectNamespace;
}

interface ProvisionRequest {
  operation_id?: unknown;
  fleet_id?: unknown;
  installation_id?: unknown;
  credential_id?: unknown;
}

interface CloudflareEnvelope<T> {
  success: boolean;
  result?: T;
  errors?: Array<{ code?: number; message?: string }>;
}

interface AccountToken {
  id?: string;
  name?: string;
  value?: string;
}

const ID_PATTERN = /^[A-Za-z0-9_-]{8,100}$/;
const API_ROOT = "https://api.cloudflare.com/client/v4";
interface ProvisionedCredential {
  bucket: string;
  endpoint: string;
  region: string;
  credential_id: string;
  access_key_id: string;
  secret_access_key: string;
}

interface TemporaryExportCredential {
  bucket: string;
  endpoint: string;
  region: string;
  access_key_id: string;
  secret_access_key: string;
  session_token: string;
  expires_at: number;
}

interface PendingPersistentHandoff {
  state: "pending";
  kind?: "persistent";
  operationId: string;
  fleetId: string;
  installationId: string;
  createdAt: number;
  credential: ProvisionedCredential;
  previousCredentialId?: string;
}

interface PendingExportHandoff {
  state: "pending";
  kind: "temporary_export";
  operationId: string;
  fleetId: string;
  installationId: string;
  createdAt: number;
  expiresAt: number;
  credential: TemporaryExportCredential;
}

interface AcknowledgedHandoff {
  state: "acknowledged";
  operationId: string;
  fleetId: string;
  installationId: string;
  acknowledgedAt: number;
}

interface ExpiredExportHandoff {
  state: "expired";
  kind: "temporary_export";
  operationId: string;
  fleetId: string;
  installationId: string;
  expiredAt: number;
}

interface CancelledExportHandoff {
  state: "cancelled";
  kind: "temporary_export";
  operationId: string;
  fleetId: string;
  installationId: string;
  cancelledAt: number;
}

interface CancelledPersistentHandoff {
  state: "cancelled";
  kind: "persistent";
  operationId: string;
  fleetId: string;
  installationId: string;
  cancelledAt: number;
}

type PendingHandoff = PendingPersistentHandoff | PendingExportHandoff;
type TerminalHandoff =
  | ExpiredExportHandoff
  | CancelledExportHandoff
  | CancelledPersistentHandoff;
type Handoff = PendingHandoff | AcknowledgedHandoff | TerminalHandoff;

interface HandoffStorage {
  get<T>(key: string): Promise<T | undefined>;
  put(key: string, value: unknown): Promise<void>;
  delete(key: string): Promise<boolean>;
  setAlarm(scheduledTime: number): Promise<void>;
  deleteAlarm(): Promise<void>;
}

export default {
  async fetch(request: Request, env: ProvisionerEnv): Promise<Response> {
    const pathname = new URL(request.url).pathname;
    const routes = new Map([
      ["/provision", "/execute"],
      ["/rotate", "/rotate"],
      ["/ack", "/ack"],
      ["/finalize", "/finalize"],
      ["/cancel", "/cancel"],
      ["/revoke", "/revoke"],
      ["/export", "/export"],
    ]);
    const target = routes.get(pathname);
    if (
      request.method !== "POST" ||
      !target
    ) {
      return Response.json({ error: "not_found" }, { status: 404 });
    }
    const body = await request.json().then((value) => value as ProvisionRequest).catch(() => null);
    const operationId = validId(body?.operation_id);
    const fleetId = validId(body?.fleet_id);
    const installationId = validId(body?.installation_id);
    const credentialId = validId(body?.credential_id);
    if (
      !operationId || !fleetId || !installationId ||
      ((pathname === "/rotate" || pathname === "/revoke") && !credentialId)
    ) {
      return Response.json({ error: "invalid_request" }, { status: 400 });
    }

    const operation = env.PROVISIONING_OPERATIONS.getByName(operationId);
    return operation.fetch(
      `https://provisioner.internal${target}`,
      {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          operation_id: operationId,
          fleet_id: fleetId,
          installation_id: installationId,
          credential_id: credentialId,
        }),
      },
    );
  },
};

export class ProvisioningOperation {
  private tail: Promise<void> = Promise.resolve();

  constructor(
    private readonly state: DurableObjectState,
    private readonly env: ProvisionerEnv,
  ) {}

  async fetch(request: Request): Promise<Response> {
    const pathname = new URL(request.url).pathname;
    const paths = new Set([
      "/execute",
      "/rotate",
      "/ack",
      "/finalize",
      "/cancel",
      "/revoke",
      "/export",
    ]);
    if (
      request.method !== "POST" ||
      !paths.has(pathname)
    ) {
      return Response.json({ error: "not_found" }, { status: 404 });
    }
    const body = await request.json().then((value) => value as ProvisionRequest).catch(() => null);
    const operationId = validId(body?.operation_id);
    const fleetId = validId(body?.fleet_id);
    const installationId = validId(body?.installation_id);
    const credentialId = validId(body?.credential_id);
    if (
      !operationId || !fleetId || !installationId ||
      ((pathname === "/rotate" || pathname === "/revoke") && !credentialId)
    ) {
      return Response.json({ error: "invalid_request" }, { status: 400 });
    }

    // Durable Object requests can interleave at awaits. Queue the entire
    // Cloudflare API reconciliation so two concurrent claim polls cannot both
    // list an empty token set and create distinct live credentials.
    const previous = this.tail;
    let release = () => {};
    this.tail = new Promise<void>((resolve) => {
      release = resolve;
    });
    await previous;
    try {
      const operation = { operationId, fleetId, installationId };
      if (pathname === "/revoke") {
        await revokeCredential(this.env, credentialId!, fetch);
        return Response.json({ ok: true });
      }
      if (pathname === "/finalize") {
        const result = await finalizeHandoff(
          this.state.storage,
          this.env,
          operation,
          fetch,
        );
        return Response.json(result.body, { status: result.status });
      }
      if (pathname === "/cancel") {
        const result = await cancelHandoff(
          this.state.storage,
          this.env,
          operation,
          fetch,
        );
        return Response.json(result.body, { status: result.status });
      }
      if (pathname === "/ack") {
        const result = await acknowledgeHandoff(this.state.storage, operation);
        return Response.json(result.body, { status: result.status });
      }
      if (pathname === "/export") {
        const result = await exportHandoff(
          this.state.storage,
          this.env,
          operation,
          fetch,
        );
        return Response.json(result.body, { status: result.status });
      }
      const result = await provisionHandoff(
        this.state.storage,
        this.env,
        operation,
        fetch,
        pathname === "/rotate" ? credentialId! : undefined,
      );
      return Response.json(result.body, { status: result.status });
    } finally {
      release();
    }
  }

  async alarm(): Promise<void> {
    // Older deployments armed a 24-hour alarm. A handoff response may already
    // have been durably saved by celld even when its ACK was lost, so time
    // alone is not proof that revocation is safe. D1 now claims cleanup only
    // for rotations the agent endpoint has never delivered.
    const pending = await this.state.storage.get<Handoff>("handoff");
    await this.state.storage.deleteAlarm();
    if (
      pending?.state === "pending" &&
      pending.kind === "temporary_export" &&
      pending.expiresAt <= Date.now()
    ) {
      await expireExportHandoff(this.state.storage, pending, Date.now());
      console.log(JSON.stringify({
        event: "managed_storage_export_handoff_expired",
        operation_id: pending.operationId,
        fleet_id: pending.fleetId,
      }));
    } else if (pending?.state === "pending") {
      console.log(JSON.stringify({
        event: "managed_storage_handoff_still_pending",
        operation_id: pending.operationId,
        fleet_id: pending.fleetId,
        installation_id: pending.installationId,
      }));
    }
  }
}

export async function provisionHandoff(
  storage: HandoffStorage,
  env: ProvisionerCredentials,
  request: { operationId: string; fleetId: string; installationId: string },
  requestFetch: typeof fetch,
  previousCredentialId?: string,
): Promise<{ status: number; body: Record<string, unknown> }> {
  const existing = await storage.get<Handoff>("handoff");
  if (existing) {
    if (!sameOperation(existing, request)) {
      return { status: 409, body: { error: "operation_identity_mismatch" } };
    }
    if (existing.state === "acknowledged") {
      return { status: 409, body: { error: "credential_handoff_already_acknowledged" } };
    }
    if (existing.state === "cancelled") {
      return { status: 409, body: { error: "credential_handoff_cancelled" } };
    }
    if (existing.state !== "pending" || existing.kind === "temporary_export") {
      return { status: 409, body: { error: "operation_kind_mismatch" } };
    }
    if (existing.previousCredentialId !== previousCredentialId) {
      return { status: 409, body: { error: "previous_credential_mismatch" } };
    }
    return {
      status: 200,
      body: {
        ...existing.credential,
        handoff_id: existing.operationId,
      },
    };
  }

  const credential = await provision(env, request, requestFetch);
  const handoff: PendingPersistentHandoff = {
    state: "pending",
    kind: "persistent",
    operationId: request.operationId,
    fleetId: request.fleetId,
    installationId: request.installationId,
    createdAt: Date.now(),
    credential,
    previousCredentialId,
  };
  await storage.put("handoff", handoff);
  return {
    status: 200,
    body: { ...credential, handoff_id: request.operationId },
  };
}

export async function exportHandoff(
  storage: HandoffStorage,
  env: ProvisionerCredentials,
  request: { operationId: string; fleetId: string; installationId: string },
  requestFetch: typeof fetch,
  now = Date.now(),
): Promise<{ status: number; body: Record<string, unknown> }> {
  const existing = await storage.get<Handoff>("handoff");
  if (existing) {
    if (!sameOperation(existing, request)) {
      return { status: 409, body: { error: "operation_identity_mismatch" } };
    }
    if (existing.state === "acknowledged") {
      return { status: 409, body: { error: "credential_handoff_already_acknowledged" } };
    }
    if (existing.state === "expired") {
      return { status: 410, body: { error: "credential_handoff_expired" } };
    }
    if (existing.state === "cancelled") {
      return { status: 409, body: { error: "credential_handoff_cancelled" } };
    }
    if (existing.kind !== "temporary_export") {
      return { status: 409, body: { error: "operation_kind_mismatch" } };
    }
    if (existing.expiresAt <= now) {
      await expireExportHandoff(storage, existing, now);
      return { status: 410, body: { error: "credential_handoff_expired" } };
    }
    return {
      status: 200,
      body: {
        ...existing.credential,
        handoff_id: existing.operationId,
      },
    };
  }

  const credential = await createTemporaryExportCredential(
    env,
    request.fleetId,
    requestFetch,
    now,
  );
  const handoff: PendingExportHandoff = {
    state: "pending",
    kind: "temporary_export",
    operationId: request.operationId,
    fleetId: request.fleetId,
    installationId: request.installationId,
    createdAt: now,
    expiresAt: credential.expires_at,
    credential,
  };
  await storage.put("handoff", handoff);
  await storage.setAlarm(credential.expires_at);
  return {
    status: 200,
    body: { ...credential, handoff_id: request.operationId },
  };
}

export async function acknowledgeHandoff(
  storage: HandoffStorage,
  request: { operationId: string; fleetId: string; installationId: string },
): Promise<{ status: number; body: Record<string, unknown> }> {
  const existing = await storage.get<Handoff>("handoff");
  if (!existing) {
    return { status: 404, body: { error: "credential_handoff_not_found" } };
  }
  if (!sameOperation(existing, request)) {
    return { status: 409, body: { error: "operation_identity_mismatch" } };
  }
  if (existing.state === "acknowledged") {
    return { status: 200, body: { ok: true, already_acknowledged: true } };
  }
  if (existing.state === "expired") {
    return { status: 410, body: { error: "credential_handoff_expired" } };
  }
  if (existing.state === "cancelled") {
    return { status: 409, body: { error: "credential_handoff_cancelled" } };
  }
  const acknowledged: AcknowledgedHandoff = {
    state: "acknowledged",
    operationId: existing.operationId,
    fleetId: existing.fleetId,
    installationId: existing.installationId,
    acknowledgedAt: Date.now(),
  };
  await storage.put("handoff", acknowledged);
  await storage.deleteAlarm();
  return { status: 200, body: { ok: true } };
}

export async function finalizeHandoff(
  storage: HandoffStorage,
  env: ProvisionerCredentials,
  request: { operationId: string; fleetId: string; installationId: string },
  requestFetch: typeof fetch,
): Promise<{ status: number; body: Record<string, unknown> }> {
  const existing = await storage.get<Handoff>("handoff");
  if (!existing) {
    return { status: 404, body: { error: "credential_handoff_not_found" } };
  }
  if (!sameOperation(existing, request)) {
    return { status: 409, body: { error: "operation_identity_mismatch" } };
  }
  if (existing.state === "acknowledged") {
    return { status: 200, body: { ok: true, already_acknowledged: true } };
  }
  if (existing.state === "cancelled") {
    return { status: 409, body: { error: "credential_handoff_cancelled" } };
  }
  if (existing.state !== "pending" || existing.kind === "temporary_export") {
    return { status: 409, body: { error: "operation_kind_mismatch" } };
  }
  if (existing.previousCredentialId) {
    await deleteTokenIfPresent(env, existing.previousCredentialId, requestFetch);
  }
  return acknowledgeHandoff(storage, request);
}

export async function cancelHandoff(
  storage: HandoffStorage,
  env: ProvisionerCredentials,
  request: { operationId: string; fleetId: string; installationId: string },
  requestFetch: typeof fetch,
): Promise<{ status: number; body: Record<string, unknown> }> {
  const handoff = await storage.get<Handoff>("handoff");
  if (!handoff) {
    // Cancellation is idempotent after an ambiguous response.
    return { status: 200, body: { ok: true, already_cancelled: true } };
  }
  if (!sameOperation(handoff, request)) {
    return { status: 409, body: { error: "operation_identity_mismatch" } };
  }
  if (handoff.state === "acknowledged") {
    return { status: 409, body: { error: "credential_handoff_already_acknowledged" } };
  }
  if (handoff.state === "cancelled") {
    return { status: 200, body: { ok: true, already_cancelled: true } };
  }
  if (handoff.state === "expired") {
    return { status: 200, body: { ok: true, already_expired: true } };
  }
  if (handoff.kind !== "temporary_export") {
    // Delete the durable credential before forgetting its only revocation ID.
    // If the provider call fails, throwing leaves the handoff for caller retry.
    await deleteTokenIfPresent(env, handoff.credential.credential_id, requestFetch);
  }
  const cancelled: CancelledExportHandoff | CancelledPersistentHandoff = {
    state: "cancelled",
    kind: handoff.kind === "temporary_export" ? "temporary_export" : "persistent",
    operationId: handoff.operationId,
    fleetId: handoff.fleetId,
    installationId: handoff.installationId,
    cancelledAt: Date.now(),
  };
  // Retain a secret-free terminal record. Deleting persistent handoff state
  // would let a delayed retry with the same operation ID mint a new token
  // after cancellation had already revoked the original.
  await storage.put("handoff", cancelled);
  await storage.deleteAlarm();
  return { status: 200, body: { ok: true } };
}

async function expireExportHandoff(
  storage: HandoffStorage,
  handoff: PendingExportHandoff,
  now: number,
): Promise<void> {
  const expired: ExpiredExportHandoff = {
    state: "expired",
    kind: "temporary_export",
    operationId: handoff.operationId,
    fleetId: handoff.fleetId,
    installationId: handoff.installationId,
    expiredAt: now,
  };
  await storage.put("handoff", expired);
  await storage.deleteAlarm();
}

export async function createTemporaryExportCredential(
  env: ProvisionerCredentials,
  fleetId: string,
  requestFetch: typeof fetch,
  now = Date.now(),
): Promise<TemporaryExportCredential> {
  validateExportEnv(env);
  const bucket = bucketName(fleetId);
  const ttlSeconds = 7 * 24 * 60 * 60;
  const response = await requestFetch(
    `${API_ROOT}/accounts/${env.CLOUDFLARE_ACCOUNT_ID}/r2/temp-access-credentials`,
    {
      method: "POST",
      headers: {
        Authorization: `Bearer ${env.CLOUDFLARE_PROVISIONER_TOKEN}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({
        bucket,
        parentAccessKeyId: env.R2_EXPORT_PARENT_ACCESS_KEY_ID,
        permission: "object-read-only",
        ttlSeconds,
      }),
    },
  );
  if (!response.ok) {
    await throwCloudflare(response, "create temporary R2 export credential");
  }
  const envelope = await response.json() as CloudflareEnvelope<{
    accessKeyId?: unknown;
    secretAccessKey?: unknown;
    sessionToken?: unknown;
  }>;
  if (!envelope.success || !envelope.result) {
    throw new Error(
      `Cloudflare API rejected temporary R2 export credential: ${formatErrors(envelope.errors)}`,
    );
  }
  const accessKeyId = credentialString(envelope.result.accessKeyId, "accessKeyId");
  const secretAccessKey = credentialString(
    envelope.result.secretAccessKey,
    "secretAccessKey",
  );
  const sessionToken = credentialString(envelope.result.sessionToken, "sessionToken", 10_000);
  return {
    bucket,
    endpoint: `https://${env.CLOUDFLARE_ACCOUNT_ID}.r2.cloudflarestorage.com`,
    region: "auto",
    access_key_id: accessKeyId,
    secret_access_key: secretAccessKey,
    session_token: sessionToken,
    expires_at: now + ttlSeconds * 1000,
  };
}

export function revokeCredential(
  env: ProvisionerCredentials,
  credentialId: string,
  requestFetch: typeof fetch,
): Promise<void> {
  return deleteTokenIfPresent(env, credentialId, requestFetch);
}

function sameOperation(
  handoff: Handoff,
  request: { operationId: string; fleetId: string; installationId: string },
): boolean {
  return handoff.operationId === request.operationId &&
    handoff.fleetId === request.fleetId &&
    handoff.installationId === request.installationId;
}

export async function provision(
  env: ProvisionerCredentials,
  request: { operationId: string; fleetId: string; installationId: string },
  requestFetch: typeof fetch,
): Promise<ProvisionedCredential> {
  validateEnv(env);
  const bucket = bucketName(request.fleetId);
  const endpoint = `https://${env.CLOUDFLARE_ACCOUNT_ID}.r2.cloudflarestorage.com`;
  const tokenName = `cells-${request.operationId}`;

  await ensureBucket(env, bucket, requestFetch);

  // Cloudflare's token-create API has no idempotency key and returns the token
  // value only once. Reconciliation deletes a same-operation token before
  // retrying, so an ambiguous response cannot leave two live credentials.
  const existing = await listTokens(env, tokenName, requestFetch);
  for (const token of existing) {
    if (token.id) await deleteToken(env, token.id, requestFetch);
  }

  const token = await cloudflare<AccountToken>(
    env,
    `/accounts/${env.CLOUDFLARE_ACCOUNT_ID}/tokens`,
    {
      method: "POST",
      body: JSON.stringify({
        name: tokenName,
        policies: [{
          effect: "allow",
          resources: {
            [`com.cloudflare.edge.r2.bucket.${env.CLOUDFLARE_ACCOUNT_ID}_default_${bucket}`]: "*",
          },
          permission_groups: [{ id: env.R2_BUCKET_WRITE_PERMISSION_ID }],
        }],
      }),
    },
    requestFetch,
  );
  if (!token.id || !token.value) {
    throw new Error("Cloudflare token response omitted its one-time credential");
  }

  return {
    bucket,
    endpoint,
    region: "auto",
    credential_id: token.id,
    access_key_id: token.id,
    secret_access_key: await sha256(token.value),
  };
}

async function ensureBucket(
  env: ProvisionerCredentials,
  bucket: string,
  requestFetch: typeof fetch,
): Promise<void> {
  const response = await cfFetch(
    env,
    `/accounts/${env.CLOUDFLARE_ACCOUNT_ID}/r2/buckets/${encodeURIComponent(bucket)}`,
    {},
    requestFetch,
  );
  if (response.ok) return;
  if (response.status !== 404) await throwCloudflare(response, "inspect R2 bucket");
  const create = await cfFetch(
    env,
    `/accounts/${env.CLOUDFLARE_ACCOUNT_ID}/r2/buckets`,
    { method: "POST", body: JSON.stringify({ name: bucket }) },
    requestFetch,
  );
  if (create.ok) {
    const envelope = await create.json() as CloudflareEnvelope<unknown>;
    if (envelope.success) return;
  }
  // A concurrent installation may have won the deterministic bucket-create
  // race. Confirm the bucket now exists before treating create as a failure.
  const confirm = await cfFetch(
    env,
    `/accounts/${env.CLOUDFLARE_ACCOUNT_ID}/r2/buckets/${encodeURIComponent(bucket)}`,
    {},
    requestFetch,
  );
  if (!confirm.ok) await throwCloudflare(create, "create R2 bucket");
}

async function listTokens(
  env: ProvisionerCredentials,
  name: string,
  requestFetch: typeof fetch,
): Promise<AccountToken[]> {
  const result = await cloudflare<AccountToken[]>(
    env,
    `/accounts/${env.CLOUDFLARE_ACCOUNT_ID}/tokens?name=${encodeURIComponent(name)}`,
    {},
    requestFetch,
  );
  return result.filter((token) => token.name === name);
}

async function deleteToken(
  env: ProvisionerCredentials,
  tokenId: string,
  requestFetch: typeof fetch,
): Promise<void> {
  await cloudflare(
    env,
    `/accounts/${env.CLOUDFLARE_ACCOUNT_ID}/tokens/${encodeURIComponent(tokenId)}`,
    { method: "DELETE" },
    requestFetch,
  );
}

async function deleteTokenIfPresent(
  env: ProvisionerCredentials,
  tokenId: string,
  requestFetch: typeof fetch,
): Promise<void> {
  const path = `/accounts/${env.CLOUDFLARE_ACCOUNT_ID}/tokens/${encodeURIComponent(tokenId)}`;
  const response = await cfFetch(env, path, { method: "DELETE" }, requestFetch);
  if (response.status === 404) return;
  if (!response.ok) await throwCloudflare(response, path);
  const envelope = await response.json() as CloudflareEnvelope<unknown>;
  if (!envelope.success) {
    throw new Error(`Cloudflare API rejected ${path}: ${formatErrors(envelope.errors)}`);
  }
}

async function cloudflare<T>(
  env: ProvisionerCredentials,
  path: string,
  init: RequestInit,
  requestFetch: typeof fetch,
): Promise<T> {
  const response = await cfFetch(env, path, init, requestFetch);
  if (!response.ok) await throwCloudflare(response, path);
  const envelope = await response.json() as CloudflareEnvelope<T>;
  if (!envelope.success || envelope.result === undefined) {
    throw new Error(`Cloudflare API rejected ${path}: ${formatErrors(envelope.errors)}`);
  }
  return envelope.result;
}

function cfFetch(
  env: ProvisionerCredentials,
  path: string,
  init: RequestInit,
  requestFetch: typeof fetch,
): Promise<Response> {
  const headers = new Headers(init.headers);
  headers.set("Authorization", `Bearer ${env.CLOUDFLARE_PROVISIONER_TOKEN}`);
  headers.set("Content-Type", "application/json");
  return requestFetch(`${API_ROOT}${path}`, { ...init, headers });
}

async function throwCloudflare(response: Response, operation: string): Promise<never> {
  const body = await response.text();
  throw new Error(`Cloudflare API ${operation} returned ${response.status}: ${body.slice(0, 500)}`);
}

function bucketName(fleetId: string): string {
  const suffix = fleetId.toLowerCase().replace(/[^a-z0-9]/g, "").slice(0, 40);
  if (suffix.length < 8) throw new Error("fleet ID cannot form an R2 bucket name");
  return `cells-${suffix}`;
}

function validId(value: unknown): string | null {
  return typeof value === "string" && ID_PATTERN.test(value) ? value : null;
}

function validateEnv(env: ProvisionerCredentials): void {
  if (!/^[a-f0-9]{32}$/.test(env.CLOUDFLARE_ACCOUNT_ID)) {
    throw new Error("CLOUDFLARE_ACCOUNT_ID must be a 32-character lowercase hex ID");
  }
  if (!env.CLOUDFLARE_PROVISIONER_TOKEN || !env.R2_BUCKET_WRITE_PERMISSION_ID) {
    throw new Error("provisioner credentials are incomplete");
  }
}

function validateExportEnv(env: ProvisionerCredentials): void {
  if (!/^[a-f0-9]{32}$/.test(env.CLOUDFLARE_ACCOUNT_ID)) {
    throw new Error("CLOUDFLARE_ACCOUNT_ID must be a 32-character lowercase hex ID");
  }
  if (
    !env.CLOUDFLARE_PROVISIONER_TOKEN ||
    !/^[A-Za-z0-9_-]{8,100}$/.test(env.R2_EXPORT_PARENT_ACCESS_KEY_ID)
  ) {
    throw new Error("temporary export credential configuration is incomplete");
  }
}

function credentialString(value: unknown, field: string, maxLength = 500): string {
  if (typeof value !== "string" || !value || value.length > maxLength) {
    throw new Error(`Cloudflare temporary credential response omitted ${field}`);
  }
  return value;
}

function formatErrors(errors: CloudflareEnvelope<unknown>["errors"]): string {
  return errors?.map((error) => `${error.code ?? "?"}: ${error.message ?? "unknown"}`).join(", ") ??
    "unknown error";
}

async function sha256(value: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(value));
  return [...new Uint8Array(digest)]
    .map((byte) => byte.toString(16).padStart(2, "0"))
    .join("");
}
