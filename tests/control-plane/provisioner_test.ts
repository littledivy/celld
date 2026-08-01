import assert from "node:assert/strict";
import provisioner, {
  acknowledgeHandoff,
  cancelHandoff,
  createTemporaryExportCredential,
  exportHandoff,
  finalizeHandoff,
  provision,
  provisionHandoff,
  ProvisioningOperation,
  revokeCredential,
} from "../../provisioner/src/index.ts";

const env = {
  CLOUDFLARE_ACCOUNT_ID: "0123456789abcdef0123456789abcdef",
  CLOUDFLARE_PROVISIONER_TOKEN: "provisioner-secret",
  R2_BUCKET_WRITE_PERMISSION_ID: "bucket-write",
  R2_EXPORT_PARENT_ACCESS_KEY_ID: "export-parent-key",
};

function memoryHandoffStorage(initial?: unknown) {
  const values = new Map<string, unknown>();
  if (initial !== undefined) values.set("handoff", initial);
  let alarm: number | null = null;
  return {
    values,
    get alarm(): number | null {
      return alarm;
    },
    storage: {
      get<T>(key: string): Promise<T | undefined> {
        return Promise.resolve(values.get(key) as T | undefined);
      },
      put(key: string, value: unknown): Promise<void> {
        values.set(key, value);
        return Promise.resolve();
      },
      delete(key: string): Promise<boolean> {
        return Promise.resolve(values.delete(key));
      },
      setAlarm(scheduledTime: number): Promise<void> {
        alarm = scheduledTime;
        return Promise.resolve();
      },
      deleteAlarm(): Promise<void> {
        alarm = null;
        return Promise.resolve();
      },
    },
  };
}

Deno.test("provisioner routes each operation through its deterministic serializer", async () => {
  const calls: Array<{ name: string; request: Request }> = [];
  const response = await provisioner.fetch(
    new Request("https://provisioner.internal/provision", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        operation_id: "operation_12345678",
        fleet_id: "12345678-1234-1234-1234-1234567890ab",
        installation_id: "inst_1234567890abcdef",
      }),
    }),
    {
      ...env,
      PROVISIONING_OPERATIONS: {
        getByName(name: string) {
          return {
            fetch(input: RequestInfo | URL, init?: RequestInit) {
              const request = new Request(input, init);
              calls.push({ name, request });
              return Promise.resolve(Response.json({ serialized: true }));
            },
          };
        },
      } as unknown as DurableObjectNamespace,
    },
  );

  assert.deepEqual(await response.json(), { serialized: true });
  assert.equal(calls.length, 1);
  assert.equal(calls[0].name, "operation_12345678");
  assert.equal(new URL(calls[0].request.url).pathname, "/execute");

  const rotate = await provisioner.fetch(
    new Request("https://provisioner.internal/rotate", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        operation_id: "rotation_12345678",
        fleet_id: "12345678-1234-1234-1234-1234567890ab",
        installation_id: "inst_1234567890abcdef",
        credential_id: "old_credential_123",
      }),
    }),
    {
      ...env,
      PROVISIONING_OPERATIONS: {
        getByName(name: string) {
          return {
            fetch(input: RequestInfo | URL, init?: RequestInit) {
              const request = new Request(input, init);
              calls.push({ name, request });
              return Promise.resolve(Response.json({ serialized: true }));
            },
          };
        },
      } as unknown as DurableObjectNamespace,
    },
  );
  assert.deepEqual(await rotate.json(), { serialized: true });
  assert.equal(calls[1].name, "rotation_12345678");
  assert.equal(new URL(calls[1].request.url).pathname, "/rotate");
  const rotateBody = await calls[1].request.json() as { credential_id: string };
  assert.equal(rotateBody.credential_id, "old_credential_123");

  const exportResponse = await provisioner.fetch(
    new Request("https://provisioner.internal/export", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        operation_id: "export_12345678",
        fleet_id: "12345678-1234-1234-1234-1234567890ab",
        installation_id: "inst_1234567890abcdef",
      }),
    }),
    {
      ...env,
      PROVISIONING_OPERATIONS: {
        getByName(name: string) {
          return {
            fetch(input: RequestInfo | URL, init?: RequestInit) {
              const request = new Request(input, init);
              calls.push({ name, request });
              return Promise.resolve(Response.json({ serialized: true }));
            },
          };
        },
      } as unknown as DurableObjectNamespace,
    },
  );
  assert.deepEqual(await exportResponse.json(), { serialized: true });
  assert.equal(calls[2].name, "export_12345678");
  assert.equal(new URL(calls[2].request.url).pathname, "/export");
});

Deno.test("provisioner creates a deterministic bucket and scoped credential", async () => {
  const requests: Array<{ url: string; init: RequestInit }> = [];
  const mockFetch = (input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    requests.push({ url, init: init ?? {} });
    if (url.endsWith("/r2/buckets/cells-123456781234123412341234567890ab")) {
      return Promise.resolve(Response.json({ success: false, errors: [] }, { status: 404 }));
    }
    if (url.endsWith("/r2/buckets")) {
      return Promise.resolve(Response.json({ success: true, result: { name: "bucket" } }));
    }
    if (url.includes("/tokens?name=")) {
      return Promise.resolve(Response.json({ success: true, result: [] }));
    }
    if (url.endsWith("/tokens")) {
      return Promise.resolve(Response.json({
        success: true,
        result: { id: "access-key", value: "one-time-token-value" },
      }));
    }
    throw new Error(`unexpected request ${url}`);
  };

  const result = await provision(
    env,
    {
      operationId: "provision_123456781234123412341234567890ab",
      fleetId: "12345678-1234-1234-1234-1234567890ab",
      installationId: "inst_1234567890abcdef",
    },
    mockFetch as typeof fetch,
  );

  assert.equal(result.bucket, "cells-123456781234123412341234567890ab");
  assert.equal(
    result.endpoint,
    "https://0123456789abcdef0123456789abcdef.r2.cloudflarestorage.com",
  );
  assert.equal(result.access_key_id, "access-key");
  assert.equal(
    result.secret_access_key,
    "e874b25a3962d319148b87c9e4b5c4505c7434721898b3b34c757838e6f28503",
  );
  assert.ok(
    requests.every((request) =>
      new Headers(request.init.headers).get("Authorization") === "Bearer provisioner-secret"
    ),
  );
  const tokenBody = JSON.parse(String(requests.at(-1)?.init.body));
  assert.deepEqual(
    Object.keys(tokenBody.policies[0].resources),
    [
      "com.cloudflare.edge.r2.bucket.0123456789abcdef0123456789abcdef_default_cells-123456781234123412341234567890ab",
    ],
  );
});

Deno.test("provision retry revokes the prior same-operation credential", async () => {
  const methods: string[] = [];
  const mockFetch = (input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    methods.push(`${init?.method ?? "GET"} ${new URL(url).pathname}`);
    if (url.includes("/r2/buckets/")) {
      return Promise.resolve(Response.json({ success: true, result: { name: "bucket" } }));
    }
    if (url.includes("/tokens?name=")) {
      return Promise.resolve(Response.json({
        success: true,
        result: [{ id: "old-token", name: "cells-operation_12345678" }],
      }));
    }
    if (url.endsWith("/tokens/old-token")) {
      return Promise.resolve(Response.json({ success: true, result: {} }));
    }
    if (url.endsWith("/tokens")) {
      return Promise.resolve(Response.json({
        success: true,
        result: { id: "new-token", value: "replacement" },
      }));
    }
    throw new Error(`unexpected request ${url}`);
  };

  const result = await provision(
    env,
    {
      operationId: "operation_12345678",
      fleetId: "12345678-1234-1234-1234-1234567890ab",
      installationId: "inst_1234567890abcdef",
    },
    mockFetch as typeof fetch,
  );
  assert.equal(result.credential_id, "new-token");
  assert.ok(
    methods.some((request) =>
      request === "DELETE /client/v4/accounts/0123456789abcdef0123456789abcdef/tokens/old-token"
    ),
  );
});

Deno.test("provisioner rejects malformed account configuration before network access", async () => {
  await assert.rejects(
    () =>
      provision(
        { ...env, CLOUDFLARE_ACCOUNT_ID: "bad" },
        {
          operationId: "operation_12345678",
          fleetId: "12345678-1234-1234-1234-1234567890ab",
          installationId: "inst_1234567890abcdef",
        },
        (() => {
          throw new Error("network should not be called");
        }) as typeof fetch,
      ),
    /CLOUDFLARE_ACCOUNT_ID/,
  );
});

Deno.test("temporary export credential is bucket-scoped, read-only, and expires in seven days", async () => {
  const now = Date.UTC(2026, 6, 24, 12);
  const requests: Array<{ url: string; init: RequestInit }> = [];
  const result = await createTemporaryExportCredential(
    env,
    "12345678-1234-1234-1234-1234567890ab",
    ((input: string | URL | Request, init?: RequestInit) => {
      requests.push({ url: String(input), init: init ?? {} });
      return Promise.resolve(Response.json({
        success: true,
        result: {
          accessKeyId: "temporary-access-key",
          secretAccessKey: "temporary-secret-key",
          sessionToken: "temporary-session-token",
        },
      }));
    }) as typeof fetch,
    now,
  );

  assert.equal(requests.length, 1);
  assert.equal(
    requests[0].url,
    "https://api.cloudflare.com/client/v4/accounts/" +
      "0123456789abcdef0123456789abcdef/r2/temp-access-credentials",
  );
  assert.equal(
    new Headers(requests[0].init.headers).get("Authorization"),
    "Bearer provisioner-secret",
  );
  assert.deepEqual(JSON.parse(String(requests[0].init.body)), {
    bucket: "cells-123456781234123412341234567890ab",
    parentAccessKeyId: "export-parent-key",
    permission: "object-read-only",
    ttlSeconds: 604800,
  });
  assert.deepEqual(result, {
    bucket: "cells-123456781234123412341234567890ab",
    endpoint: "https://0123456789abcdef0123456789abcdef.r2.cloudflarestorage.com",
    region: "auto",
    access_key_id: "temporary-access-key",
    secret_access_key: "temporary-secret-key",
    session_token: "temporary-session-token",
    expires_at: now + 604800000,
  });
});

Deno.test("temporary export configuration fails closed before provider access", async () => {
  for (
    const invalid of [
      { ...env, CLOUDFLARE_PROVISIONER_TOKEN: "" },
      { ...env, R2_EXPORT_PARENT_ACCESS_KEY_ID: "bad" },
      { ...env, CLOUDFLARE_ACCOUNT_ID: "bad" },
    ]
  ) {
    await assert.rejects(
      () =>
        createTemporaryExportCredential(
          invalid,
          "12345678-1234-1234-1234-1234567890ab",
          (() => {
            throw new Error("network should not be called");
          }) as typeof fetch,
        ),
      /configuration|CLOUDFLARE_ACCOUNT_ID/,
    );
  }
});

Deno.test("malformed temporary credential response is never staged", async () => {
  const fixture = memoryHandoffStorage();
  await assert.rejects(
    () =>
      exportHandoff(
        fixture.storage,
        env,
        {
          operationId: "export_12345678",
          fleetId: "12345678-1234-1234-1234-1234567890ab",
          installationId: "inst_1234567890abcdef",
        },
        (() =>
          Promise.resolve(Response.json({
            success: true,
            result: {
              accessKeyId: "temporary-access-key",
              secretAccessKey: "temporary-secret-key",
            },
          }))) as typeof fetch,
      ),
    /sessionToken/,
  );
  assert.equal(fixture.values.has("handoff"), false);
  assert.equal(fixture.alarm, null);
});

Deno.test("temporary export handoff retries without minting another credential", async () => {
  const fixture = memoryHandoffStorage();
  const now = Date.UTC(2026, 6, 24, 12);
  let createCalls = 0;
  const mockFetch = ((_input: string | URL | Request, init?: RequestInit) => {
    assert.equal(init?.method, "POST");
    createCalls++;
    return Promise.resolve(Response.json({
      success: true,
      result: {
        accessKeyId: "temporary-access-key",
        secretAccessKey: "temporary-secret-key",
        sessionToken: "temporary-session-token",
      },
    }));
  }) as typeof fetch;
  const operation = {
    operationId: "export_12345678",
    fleetId: "12345678-1234-1234-1234-1234567890ab",
    installationId: "inst_1234567890abcdef",
  };

  const first = await exportHandoff(fixture.storage, env, operation, mockFetch, now);
  const retry = await exportHandoff(fixture.storage, env, operation, mockFetch, now + 1);
  assert.equal(first.status, 200);
  assert.deepEqual(retry, first);
  assert.equal(createCalls, 1);
  assert.equal(fixture.alarm, now + 604800000);
  assert.match(JSON.stringify(fixture.values.get("handoff")), /temporary-session-token/);

  assert.deepEqual(
    await acknowledgeHandoff(fixture.storage, operation),
    { status: 200, body: { ok: true } },
  );
  assert.equal(fixture.alarm, null);
  assert.doesNotMatch(
    JSON.stringify(fixture.values.get("handoff")),
    /temporary-(access|secret|session)/,
  );
  assert.deepEqual(
    await exportHandoff(fixture.storage, env, operation, mockFetch, now + 2),
    {
      status: 409,
      body: { error: "credential_handoff_already_acknowledged" },
    },
  );
  assert.equal(createCalls, 1);
});

Deno.test("persistent and temporary handoffs cannot reuse one operation", async () => {
  const operation = {
    operationId: "export_12345678",
    fleetId: "12345678-1234-1234-1234-1234567890ab",
    installationId: "inst_1234567890abcdef",
  };
  const fixture = memoryHandoffStorage({
    state: "pending",
    operationId: operation.operationId,
    fleetId: operation.fleetId,
    installationId: operation.installationId,
    createdAt: 1,
    credential: {
      bucket: "bucket",
      endpoint: "https://example.invalid",
      region: "auto",
      credential_id: "credential-id",
      access_key_id: "access-key",
      secret_access_key: "secret",
    },
  });
  const noProvider = (() => {
    throw new Error("provider should not be called");
  }) as typeof fetch;
  assert.deepEqual(
    await exportHandoff(fixture.storage, env, operation, noProvider),
    { status: 409, body: { error: "operation_kind_mismatch" } },
  );

  fixture.values.set("handoff", {
    state: "pending",
    kind: "temporary_export",
    operationId: operation.operationId,
    fleetId: operation.fleetId,
    installationId: operation.installationId,
    createdAt: 1,
    expiresAt: Date.now() + 60_000,
    credential: {
      bucket: "bucket",
      endpoint: "https://example.invalid",
      region: "auto",
      access_key_id: "temporary-access",
      secret_access_key: "temporary-secret",
      session_token: "temporary-session",
      expires_at: Date.now() + 60_000,
    },
  });
  assert.deepEqual(
    await provisionHandoff(fixture.storage, env, operation, noProvider),
    { status: 409, body: { error: "operation_kind_mismatch" } },
  );
});

Deno.test("expired temporary export is erased and cannot be reminted", async () => {
  const now = Date.UTC(2026, 6, 24, 12);
  const operation = {
    operationId: "export_12345678",
    fleetId: "12345678-1234-1234-1234-1234567890ab",
    installationId: "inst_1234567890abcdef",
  };
  const fixture = memoryHandoffStorage({
    state: "pending",
    kind: "temporary_export",
    operationId: operation.operationId,
    fleetId: operation.fleetId,
    installationId: operation.installationId,
    createdAt: now - 604800001,
    expiresAt: now - 1,
    credential: {
      bucket: "cells-123456781234123412341234567890ab",
      endpoint: "https://example.invalid",
      region: "auto",
      access_key_id: "must-be-erased",
      secret_access_key: "must-be-erased",
      session_token: "must-be-erased",
      expires_at: now - 1,
    },
  });
  await fixture.storage.setAlarm(now - 1);
  let providerCalls = 0;
  const noProvider = (() => {
    providerCalls++;
    throw new Error("provider should not be called");
  }) as typeof fetch;

  const first = await exportHandoff(fixture.storage, env, operation, noProvider, now);
  const retry = await exportHandoff(fixture.storage, env, operation, noProvider, now + 1);
  assert.deepEqual(first, {
    status: 410,
    body: { error: "credential_handoff_expired" },
  });
  assert.deepEqual(retry, first);
  assert.equal(providerCalls, 0);
  assert.equal(fixture.alarm, null);
  assert.deepEqual(fixture.values.get("handoff"), {
    state: "expired",
    kind: "temporary_export",
    operationId: operation.operationId,
    fleetId: operation.fleetId,
    installationId: operation.installationId,
    expiredAt: now,
  });
});

Deno.test("temporary export alarm erases staged material and keeps an expiry tombstone", async () => {
  const operation = {
    operationId: "export_alarm_12345678",
    fleetId: "12345678-1234-1234-1234-1234567890ab",
    installationId: "inst_1234567890abcdef",
  };
  const fixture = memoryHandoffStorage({
    state: "pending",
    kind: "temporary_export",
    operationId: operation.operationId,
    fleetId: operation.fleetId,
    installationId: operation.installationId,
    createdAt: 0,
    expiresAt: 1,
    credential: {
      bucket: "cells-123456781234123412341234567890ab",
      endpoint: "https://example.invalid",
      region: "auto",
      access_key_id: "must-be-erased",
      secret_access_key: "must-be-erased",
      session_token: "must-be-erased",
      expires_at: 1,
    },
  });
  await fixture.storage.setAlarm(1);
  const durableObject = new ProvisioningOperation(
    { storage: fixture.storage } as unknown as DurableObjectState,
    {
      ...env,
      PROVISIONING_OPERATIONS: {} as DurableObjectNamespace,
    },
  );

  await durableObject.alarm();

  assert.equal(fixture.alarm, null);
  const stored = fixture.values.get("handoff") as Record<string, unknown>;
  assert.equal(stored.state, "expired");
  assert.equal(stored.kind, "temporary_export");
  assert.equal(stored.operationId, operation.operationId);
  assert.doesNotMatch(JSON.stringify(stored), /must-be-erased/);
});

Deno.test("cancelling a temporary export erases it without touching the parent token", async () => {
  const fixture = memoryHandoffStorage();
  const now = Date.UTC(2026, 6, 24, 12);
  let providerCalls = 0;
  const mockFetch = ((_input: string | URL | Request, init?: RequestInit) => {
    assert.equal(init?.method, "POST");
    providerCalls++;
    return Promise.resolve(Response.json({
      success: true,
      result: {
        accessKeyId: "temporary-access-key",
        secretAccessKey: "temporary-secret-key",
        sessionToken: "temporary-session-token",
      },
    }));
  }) as typeof fetch;
  const operation = {
    operationId: "export_12345678",
    fleetId: "12345678-1234-1234-1234-1234567890ab",
    installationId: "inst_1234567890abcdef",
  };

  await exportHandoff(fixture.storage, env, operation, mockFetch, now);
  assert.deepEqual(
    await cancelHandoff(fixture.storage, env, operation, mockFetch),
    { status: 200, body: { ok: true } },
  );
  assert.equal(providerCalls, 1);
  assert.equal(fixture.alarm, null);
  assert.doesNotMatch(JSON.stringify(fixture.values.get("handoff")), /temporary-(access|secret)/);
  assert.deepEqual(
    await cancelHandoff(fixture.storage, env, operation, mockFetch),
    { status: 200, body: { ok: true, already_cancelled: true } },
  );
  assert.deepEqual(
    await exportHandoff(fixture.storage, env, operation, mockFetch, now + 1),
    {
      status: 409,
      body: { error: "credential_handoff_cancelled" },
    },
  );
  assert.equal(providerCalls, 1);
});

Deno.test("credential handoff survives an ambiguous response and is erased after acknowledgement", async () => {
  const values = new Map<string, unknown>();
  let alarm: number | null = null;
  const storage = {
    get<T>(key: string): Promise<T | undefined> {
      return Promise.resolve(values.get(key) as T | undefined);
    },
    put(key: string, value: unknown): Promise<void> {
      values.set(key, value);
      return Promise.resolve();
    },
    delete(key: string): Promise<boolean> {
      return Promise.resolve(values.delete(key));
    },
    setAlarm(scheduledTime: number): Promise<void> {
      alarm = scheduledTime;
      return Promise.resolve();
    },
    deleteAlarm(): Promise<void> {
      alarm = null;
      return Promise.resolve();
    },
  };
  let createCalls = 0;
  const mockFetch = (input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url.includes("/r2/buckets/")) {
      return Promise.resolve(Response.json({ success: true, result: { name: "bucket" } }));
    }
    if (url.includes("/tokens?name=")) {
      return Promise.resolve(Response.json({ success: true, result: [] }));
    }
    if (url.endsWith("/tokens") && init?.method === "POST") {
      createCalls++;
      return Promise.resolve(Response.json({
        success: true,
        result: { id: "one-access-key", value: "one-time-value" },
      }));
    }
    throw new Error(`unexpected request ${url}`);
  };
  const operation = {
    operationId: "operation_12345678",
    fleetId: "12345678-1234-1234-1234-1234567890ab",
    installationId: "inst_1234567890abcdef",
  };

  const first = await provisionHandoff(storage, env, operation, mockFetch as typeof fetch);
  const retry = await provisionHandoff(storage, env, operation, mockFetch as typeof fetch);
  assert.equal(first.status, 200);
  assert.deepEqual(retry.body, first.body);
  assert.equal(createCalls, 1);
  assert.equal(alarm, null);

  const acknowledged = await acknowledgeHandoff(storage, operation);
  assert.deepEqual(acknowledged, { status: 200, body: { ok: true } });
  assert.equal(alarm, null);
  assert.doesNotMatch(JSON.stringify(values.get("handoff")), /secret_access_key/);
  assert.deepEqual(
    await acknowledgeHandoff(storage, operation),
    { status: 200, body: { ok: true, already_acknowledged: true } },
  );
  assert.deepEqual(
    await provisionHandoff(storage, env, operation, mockFetch as typeof fetch),
    {
      status: 409,
      body: { error: "credential_handoff_already_acknowledged" },
    },
  );
  assert.equal(createCalls, 1);
});

Deno.test("rotation keeps the old credential until replacement acknowledgement", async () => {
  const values = new Map<string, unknown>();
  let alarm: number | null = null;
  const storage = {
    get<T>(key: string): Promise<T | undefined> {
      return Promise.resolve(values.get(key) as T | undefined);
    },
    put(key: string, value: unknown): Promise<void> {
      values.set(key, value);
      return Promise.resolve();
    },
    delete(key: string): Promise<boolean> {
      return Promise.resolve(values.delete(key));
    },
    setAlarm(scheduledTime: number): Promise<void> {
      alarm = scheduledTime;
      return Promise.resolve();
    },
    deleteAlarm(): Promise<void> {
      alarm = null;
      return Promise.resolve();
    },
  };
  const deleted: string[] = [];
  const mockFetch = (input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url.includes("/r2/buckets/")) {
      return Promise.resolve(Response.json({ success: true, result: { name: "bucket" } }));
    }
    if (url.includes("/tokens?name=")) {
      return Promise.resolve(Response.json({ success: true, result: [] }));
    }
    if (url.endsWith("/tokens") && init?.method === "POST") {
      return Promise.resolve(Response.json({
        success: true,
        result: { id: "replacement-key", value: "replacement-secret" },
      }));
    }
    if (init?.method === "DELETE") {
      deleted.push(new URL(url).pathname);
      return Promise.resolve(Response.json({ success: true, result: {} }));
    }
    throw new Error(`unexpected request ${url}`);
  };
  const operation = {
    operationId: "rotation_12345678",
    fleetId: "12345678-1234-1234-1234-1234567890ab",
    installationId: "inst_1234567890abcdef",
  };

  const replacement = await provisionHandoff(
    storage,
    env,
    operation,
    mockFetch as typeof fetch,
    "old-credential",
  );
  assert.equal(replacement.status, 200);
  assert.equal(replacement.body.credential_id, "replacement-key");
  assert.deepEqual(deleted, []);
  assert.equal(alarm, null);

  const finalized = await finalizeHandoff(
    storage,
    env,
    operation,
    mockFetch as typeof fetch,
  );
  assert.deepEqual(finalized, { status: 200, body: { ok: true } });
  assert.deepEqual(deleted, [
    "/client/v4/accounts/0123456789abcdef0123456789abcdef/tokens/old-credential",
  ]);
  assert.equal(alarm, null);
  assert.doesNotMatch(JSON.stringify(values.get("handoff")), /secret_access_key/);

  assert.deepEqual(
    await finalizeHandoff(storage, env, operation, mockFetch as typeof fetch),
    { status: 200, body: { ok: true, already_acknowledged: true } },
  );
  assert.equal(deleted.length, 1);
  assert.deepEqual(
    await cancelHandoff(storage, env, operation, mockFetch as typeof fetch),
    {
      status: 409,
      body: { error: "credential_handoff_already_acknowledged" },
    },
  );
  assert.equal(deleted.length, 1);
});

Deno.test("explicit cancellation revokes only the unacknowledged replacement", async () => {
  const values = new Map<string, unknown>([[
    "handoff",
    {
      state: "pending",
      operationId: "operation_12345678",
      fleetId: "12345678-1234-1234-1234-1234567890ab",
      installationId: "inst_1234567890abcdef",
      createdAt: 1,
      previousCredentialId: "old-credential-must-survive",
      credential: {
        bucket: "bucket",
        endpoint: "https://example.invalid",
        region: "auto",
        credential_id: "credential-to-revoke",
        access_key_id: "credential-to-revoke",
        secret_access_key: "must-not-survive",
      },
    },
  ]]);
  const storage = {
    get<T>(key: string): Promise<T | undefined> {
      return Promise.resolve(values.get(key) as T | undefined);
    },
    put(key: string, value: unknown): Promise<void> {
      values.set(key, value);
      return Promise.resolve();
    },
    delete(key: string): Promise<boolean> {
      return Promise.resolve(values.delete(key));
    },
    setAlarm(_scheduledTime: number): Promise<void> {
      return Promise.resolve();
    },
    deleteAlarm(): Promise<void> {
      return Promise.resolve();
    },
  };
  let revoked = false;
  const mockFetch = (input: string | URL | Request, init?: RequestInit) => {
    assert.equal(init?.method, "DELETE");
    assert.match(String(input), /\/tokens\/credential-to-revoke$/);
    assert.doesNotMatch(String(input), /old-credential-must-survive/);
    revoked = true;
    return Promise.resolve(Response.json({ success: true, result: {} }));
  };

  const result = await cancelHandoff(
    storage,
    env,
    {
      operationId: "operation_12345678",
      fleetId: "12345678-1234-1234-1234-1234567890ab",
      installationId: "inst_1234567890abcdef",
    },
    mockFetch as typeof fetch,
  );
  assert.deepEqual(result, { status: 200, body: { ok: true } });
  assert.equal(revoked, true);
  const tombstone = values.get("handoff") as Record<string, unknown>;
  assert.equal(tombstone.state, "cancelled");
  assert.equal(tombstone.kind, "persistent");
  assert.equal(tombstone.operationId, "operation_12345678");
  assert.equal(tombstone.fleetId, "12345678-1234-1234-1234-1234567890ab");
  assert.equal(tombstone.installationId, "inst_1234567890abcdef");
  assert.equal(typeof tombstone.cancelledAt, "number");
  assert.deepEqual(
    Object.keys(tombstone).sort(),
    [
      "cancelledAt",
      "fleetId",
      "installationId",
      "kind",
      "operationId",
      "state",
    ],
  );
  assert.doesNotMatch(
    JSON.stringify(tombstone),
    /credential-to-revoke|must-not-survive|old-credential-must-survive/,
  );
  assert.deepEqual(
    await cancelHandoff(
      storage,
      env,
      {
        operationId: "operation_12345678",
        fleetId: "12345678-1234-1234-1234-1234567890ab",
        installationId: "inst_1234567890abcdef",
      },
      mockFetch as typeof fetch,
    ),
    { status: 200, body: { ok: true, already_cancelled: true } },
  );
  assert.deepEqual(
    await provisionHandoff(
      storage,
      env,
      {
        operationId: "operation_12345678",
        fleetId: "12345678-1234-1234-1234-1234567890ab",
        installationId: "inst_1234567890abcdef",
      },
      mockFetch as typeof fetch,
      "old-credential-must-survive",
    ),
    {
      status: 409,
      body: { error: "credential_handoff_cancelled" },
    },
  );
  assert.deepEqual(
    await provisionHandoff(
      storage,
      env,
      {
        operationId: "operation_12345678",
        fleetId: "12345678-1234-1234-1234-1234567890ab",
        installationId: "inst_1234567890abcdef",
      },
      mockFetch as typeof fetch,
    ),
    {
      status: 409,
      body: { error: "credential_handoff_cancelled" },
    },
  );
  assert.deepEqual(
    await finalizeHandoff(
      storage,
      env,
      {
        operationId: "operation_12345678",
        fleetId: "12345678-1234-1234-1234-1234567890ab",
        installationId: "inst_1234567890abcdef",
      },
      mockFetch as typeof fetch,
    ),
    {
      status: 409,
      body: { error: "credential_handoff_cancelled" },
    },
  );
});

Deno.test("credential revocation treats a provider 404 as an idempotent success", async () => {
  await revokeCredential(
    env,
    "already-deleted-token",
    (() =>
      Promise.resolve(
        Response.json({ success: false, errors: [{ code: 1000 }] }, { status: 404 }),
      )) as typeof fetch,
  );
});
