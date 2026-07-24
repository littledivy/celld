import assert from "node:assert/strict";
import provisioner, {
  acknowledgeHandoff,
  cancelHandoff,
  finalizeHandoff,
  provision,
  provisionHandoff,
  revokeCredential,
} from "../provisioner/src/index.ts";

const env = {
  CLOUDFLARE_ACCOUNT_ID: "0123456789abcdef0123456789abcdef",
  CLOUDFLARE_PROVISIONER_TOKEN: "provisioner-secret",
  R2_BUCKET_WRITE_PERMISSION_ID: "bucket-write",
};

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
  assert.equal(values.has("handoff"), false);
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
