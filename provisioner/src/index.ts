interface ProvisionerCredentials {
  CLOUDFLARE_ACCOUNT_ID: string;
  CLOUDFLARE_PROVISIONER_TOKEN: string;
  R2_BUCKET_WRITE_PERMISSION_ID: string;
}

interface ProvisionerEnv extends ProvisionerCredentials {
  PROVISIONING_OPERATIONS: DurableObjectNamespace;
}

interface ProvisionRequest {
  operation_id?: unknown;
  fleet_id?: unknown;
  installation_id?: unknown;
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
const HANDOFF_TTL_MS = 24 * 60 * 60 * 1000;

interface ProvisionedCredential {
  bucket: string;
  endpoint: string;
  region: string;
  credential_id: string;
  access_key_id: string;
  secret_access_key: string;
}

interface PendingHandoff {
  state: "pending";
  operationId: string;
  fleetId: string;
  installationId: string;
  createdAt: number;
  credential: ProvisionedCredential;
}

interface AcknowledgedHandoff {
  state: "acknowledged";
  operationId: string;
  fleetId: string;
  installationId: string;
  acknowledgedAt: number;
}

type Handoff = PendingHandoff | AcknowledgedHandoff;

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
    if (
      request.method !== "POST" ||
      (pathname !== "/provision" && pathname !== "/ack")
    ) {
      return Response.json({ error: "not_found" }, { status: 404 });
    }
    const body = await request.json().then((value) => value as ProvisionRequest).catch(() => null);
    const operationId = validId(body?.operation_id);
    const fleetId = validId(body?.fleet_id);
    const installationId = validId(body?.installation_id);
    if (!operationId || !fleetId || !installationId) {
      return Response.json({ error: "invalid_request" }, { status: 400 });
    }

    const operation = env.PROVISIONING_OPERATIONS.getByName(operationId);
    return operation.fetch(
      pathname === "/provision"
        ? "https://provisioner.internal/execute"
        : "https://provisioner.internal/ack",
      {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          operation_id: operationId,
          fleet_id: fleetId,
          installation_id: installationId,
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
    if (
      request.method !== "POST" ||
      (pathname !== "/execute" && pathname !== "/ack")
    ) {
      return Response.json({ error: "not_found" }, { status: 404 });
    }
    const body = await request.json().then((value) => value as ProvisionRequest).catch(() => null);
    const operationId = validId(body?.operation_id);
    const fleetId = validId(body?.fleet_id);
    const installationId = validId(body?.installation_id);
    if (!operationId || !fleetId || !installationId) {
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
      if (pathname === "/ack") {
        const result = await acknowledgeHandoff(this.state.storage, operation);
        return Response.json(result.body, { status: result.status });
      }
      const result = await provisionHandoff(
        this.state.storage,
        this.env,
        operation,
        fetch,
      );
      return Response.json(result.body, { status: result.status });
    } finally {
      release();
    }
  }

  async alarm(): Promise<void> {
    const expired = await expireHandoff(this.state.storage, this.env, fetch);
    if (expired) {
      console.log(JSON.stringify({
        event: "managed_storage_handoff_expired",
        operation_id: expired.operationId,
        fleet_id: expired.fleetId,
        installation_id: expired.installationId,
      }));
    }
  }
}

export async function provisionHandoff(
  storage: HandoffStorage,
  env: ProvisionerCredentials,
  request: { operationId: string; fleetId: string; installationId: string },
  requestFetch: typeof fetch,
): Promise<{ status: number; body: Record<string, unknown> }> {
  const existing = await storage.get<Handoff>("handoff");
  if (existing) {
    if (!sameOperation(existing, request)) {
      return { status: 409, body: { error: "operation_identity_mismatch" } };
    }
    if (existing.state === "acknowledged") {
      return { status: 409, body: { error: "credential_handoff_already_acknowledged" } };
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
  const handoff: PendingHandoff = {
    state: "pending",
    operationId: request.operationId,
    fleetId: request.fleetId,
    installationId: request.installationId,
    createdAt: Date.now(),
    credential,
  };
  await storage.put("handoff", handoff);
  await storage.setAlarm(handoff.createdAt + HANDOFF_TTL_MS);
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

export async function expireHandoff(
  storage: HandoffStorage,
  env: ProvisionerCredentials,
  requestFetch: typeof fetch,
): Promise<PendingHandoff | null> {
  const handoff = await storage.get<Handoff>("handoff");
  if (!handoff || handoff.state !== "pending") return null;
  // Delete the durable credential before forgetting its only revocation ID.
  // If the provider call fails, throwing leaves the handoff for alarm retry.
  await deleteToken(env, handoff.credential.credential_id, requestFetch);
  await storage.delete("handoff");
  return handoff;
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
