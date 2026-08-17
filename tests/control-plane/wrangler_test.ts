import assert from "node:assert/strict";
import { Miniflare } from "npm:miniflare@4.20260721.0";
import { handleAgentRequest } from "../../control-plane/agent.ts";
import { sha256 } from "../../control-plane/crypto.ts";
import { mintDeployToken } from "../../control-plane/deploy_auth.ts";
import { handleWranglerRequest } from "../../control-plane/wrangler.ts";

Deno.test("accepted deployments are recorded once per request", async () => {
  const miniflare = await testDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    const token = await mintDeployToken(
      "user-wrangler",
      "fleet-wrangler",
      1,
      "wrangler-test-secret",
    );
    const artifacts = new Map<string, Uint8Array>();
    const env = {
      DB: db,
      SESSION_SECRET: "wrangler-test-secret",
      ARTIFACTS: {
        put(key: string, bytes: Uint8Array) {
          artifacts.set(key, bytes);
          return Promise.resolve({ size: bytes.byteLength } as R2Object);
        },
        delete(key: string) {
          artifacts.delete(key);
          return Promise.resolve();
        },
      },
      FLEET_PRESENCE: {
        idFromName: () => ({}) as DurableObjectId,
        get: () => ({
          async fetch(_input: RequestInfo | URL, init?: RequestInit) {
            const body = JSON.parse(String(init?.body)) as { deployment_id: string };
            await db.batch([
              db.prepare(
                `UPDATE deployments
                    SET status = 'deployed', completed_at = ?
                  WHERE id = ?`,
              ).bind(Date.now(), body.deployment_id),
              db.prepare(
                `UPDATE environments
                    SET current_deployment_id = ?
                  WHERE id = 'environment-wrangler'`,
              ).bind(body.deployment_id),
            ]);
            return Response.json({ ok: true });
          },
        }),
      },
    } as unknown as Env;
    const accounts = await handleWranglerRequest(
      new Request("https://celld.dev/client/v4/accounts", {
        headers: { Authorization: `Bearer ${token}` },
      }),
      env,
    );
    assert.equal(accounts?.status, 200);
    assert.deepEqual(
      (await accounts!.json<{ result: unknown[] }>()).result,
      [{ id: "environment-wrangler", name: "Wrangler fleet / prod" }],
    );

    const memberships = await handleWranglerRequest(
      new Request("https://celld.dev/client/v4/memberships", {
        headers: { Authorization: `Bearer ${token}` },
      }),
      env,
    );
    assert.equal(memberships?.status, 200);
    assert.deepEqual(
      (await memberships!.json<{ result: unknown[] }>()).result,
      [{
        id: "membership-environment-wrangler",
        account: {
          id: "environment-wrangler",
          name: "Wrangler fleet / prod",
        },
      }],
    );

    const response = await handleWranglerRequest(
      deploymentRequest(token),
      env,
    );
    assert.equal(response?.status, 200);
    assert.equal(artifacts.size, 1);

    const textModuleResponse = await handleWranglerRequest(
      deploymentWithTextModuleRequest(token),
      env,
    );
    assert.equal(textModuleResponse?.status, 200);
    const textManifest = await db.prepare(
      "SELECT manifest_json FROM deployments WHERE script_name = 'with-text-module'",
    ).first<{ manifest_json: string }>();
    assert.deepEqual(
      JSON.parse(textManifest!.manifest_json).modules.map(
        (module: { name: string }) => module.name,
      ),
      ["index.js", "generated-index.html"],
    );
    assert.equal(
      await db.prepare(
        `SELECT deployments.script_name
           FROM environments
           JOIN deployments ON deployments.id = environments.current_deployment_id
          WHERE environments.id = 'environment-wrangler'`,
      ).first<{ script_name: string }>()
        .then((row: { script_name: string } | null) => row?.script_name),
      "with-text-module",
    );

    for (
      const path of [
        "workers/scripts/with-text-module",
        "workers/services/with-text-module",
      ]
    ) {
      const metadataResponse = await handleWranglerRequest(
        new Request(
          `https://celld.dev/client/v4/accounts/environment-wrangler/${path}`,
          { headers: { Authorization: `Bearer ${token}` } },
        ),
        env,
      );
      assert.equal(metadataResponse?.status, 200);
      const body = await metadataResponse?.json() as {
        result: {
          last_deployed_from?: string;
          default_environment?: {
            script?: { last_deployed_from?: string };
          };
        };
      };
      assert.equal(
        body.result.last_deployed_from ??
          body.result.default_environment?.script?.last_deployed_from,
        "wrangler",
      );
    }

    const replay = await handleWranglerRequest(
      deploymentRequest(token),
      env,
    );
    assert.equal(replay?.status, 200);
    const counts = await db.prepare(
      `SELECT COUNT(*) AS deployments FROM deployments`,
    ).first<{ deployments: number }>();
    assert.deepEqual(counts, { deployments: 2 });

    const third = await handleWranglerRequest(
      deploymentRequest(token, "third-script", {
        main_module: "index.js",
        bindings: [{
          type: "durable_object_namespace",
          name: "COUNTER",
          class_name: "Counter",
        }],
        migrations: {
          old_tag: null,
          new_tag: "v1",
          steps: [{ new_sqlite_classes: ["Counter"] }],
        },
      }),
      env,
    );
    assert.equal(third?.status, 200);
    assert.equal(
      await db.prepare("SELECT COUNT(*) AS count FROM deployments")
        .first<{ count: number }>()
        .then((row: { count: number } | null) => row?.count),
      3,
    );
    const thirdManifest = await db.prepare(
      "SELECT manifest_json FROM deployments WHERE script_name = 'third-script'",
    ).first<{ manifest_json: string }>();
    assert.deepEqual(JSON.parse(thirdManifest!.manifest_json).sqlite_classes, ["Counter"]);

    const artifactCountBeforeRefusal = artifacts.size;
    const unsupportedMigration = await handleWranglerRequest(
      unsupportedMigrationRequest(token),
      env,
    );
    assert.equal(unsupportedMigration?.status, 400);
    assert.match(await unsupportedMigration!.text(), /renamed_classes/);
    assert.equal(artifacts.size, artifactCountBeforeRefusal);
    assert.equal(
      await db.prepare("SELECT COUNT(*) AS count FROM deployments")
        .first<{ count: number }>()
        .then((row: { count: number } | null) => row?.count),
      3,
    );
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("Wrangler asset session streams a body and attaches a canonical asset index", async () => {
  const miniflare = await testDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    const token = await mintDeployToken(
      "user-wrangler",
      "fleet-wrangler",
      1,
      "wrangler-test-secret",
    );
    const artifacts = new Map<string, Uint8Array>();
    const env = {
      DB: db,
      SESSION_SECRET: "wrangler-test-secret",
      ARTIFACTS: {
        async put(key: string, value: unknown) {
          const bytes = await r2PutBytes(value);
          artifacts.set(key, bytes);
          return { size: bytes.byteLength } as R2Object;
        },
        delete(key: string) {
          artifacts.delete(key);
          return Promise.resolve();
        },
      },
      FLEET_PRESENCE: {
        idFromName: () => ({}) as DurableObjectId,
        get: () => ({
          async fetch(_input: RequestInfo | URL, init?: RequestInit) {
            const body = JSON.parse(String(init?.body)) as { deployment_id: string };
            await db.prepare(
              `UPDATE deployments
                  SET status = 'deployed', completed_at = ?
                WHERE id = ?`,
            ).bind(Date.now(), body.deployment_id).run();
            return Response.json({ ok: true });
          },
        }),
      },
    } as unknown as Env;
    const assetBody = new TextEncoder().encode("<h1>chat</h1>");
    const wranglerHash = "a".repeat(32);

    const sessionResponse = await handleWranglerRequest(
      new Request(
        "https://celld.dev/client/v4/accounts/environment-wrangler/" +
          "workers/scripts/vite-chat/assets-upload-session",
        {
          method: "POST",
          headers: {
            Authorization: `Bearer ${token}`,
            "Content-Type": "application/json",
          },
          body: JSON.stringify({
            manifest: {
              "/index.html": {
                hash: wranglerHash,
                size: assetBody.byteLength,
              },
            },
          }),
        },
      ),
      env,
    );
    assert.equal(sessionResponse?.status, 200);
    const session = await sessionResponse!.json<{
      result: { jwt: string; buckets: string[][] };
    }>();
    assert.deepEqual(session.result.buckets, [[wranglerHash]]);
    assert.equal(session.result.jwt.split(".").length, 3);
    const uploadClaims = JSON.parse(
      atob(session.result.jwt.split(".")[1].replaceAll("-", "+").replaceAll("_", "/")),
    );
    assert.equal(uploadClaims.wrangler_single_asset_uploads, true);
    assert.equal(uploadClaims.edge_kv_upload_concurrency, 8);

    const uploadResponse = await handleWranglerRequest(
      new Request(
        "https://celld.dev/client/v4/accounts/environment-wrangler/" +
          `workers/assets/upload/${wranglerHash}`,
        {
          method: "POST",
          headers: {
            Authorization: `Bearer ${session.result.jwt}`,
            "Content-Type": "text/html; charset=utf-8",
            "Content-Length": String(assetBody.byteLength),
          },
          body: assetBody,
        },
      ),
      env,
    );
    assert.equal(uploadResponse?.status, 201);
    const uploaded = await uploadResponse!.json<{ result: { jwt: string } }>();
    assert.equal(uploaded.result.jwt.split(".").length, 3);

    const form = new FormData();
    form.set(
      "metadata",
      JSON.stringify({
        main_module: "index.js",
        compatibility_date: "2026-07-27",
        compatibility_flags: ["sqlite_vec"],
        bindings: [{ name: "ASSETS", type: "assets" }],
        assets: {
          jwt: uploaded.result.jwt,
          config: {
            not_found_handling: "single-page-application",
            run_worker_first: ["/api/*"],
          },
        },
      }),
    );
    form.set(
      "index.js",
      new File(
        ["export default { fetch() { return new Response('api'); } }"],
        "index.js",
        { type: "application/javascript" },
      ),
    );
    const deployResponse = await handleWranglerRequest(
      new Request(
        "https://celld.dev/client/v4/accounts/environment-wrangler/" +
          "workers/scripts/vite-chat",
        {
          method: "PUT",
          headers: { Authorization: `Bearer ${token}` },
          body: form,
        },
      ),
      env,
    );
    assert.equal(deployResponse?.status, 200);

    const deployment = await db.prepare(
      `SELECT manifest_json, asset_index_artifact_key, asset_index_sha256,
              asset_file_count, asset_total_bytes, artifact_state
         FROM deployments
        WHERE script_name = 'vite-chat'`,
    ).first<{
      manifest_json: string;
      asset_index_artifact_key: string;
      asset_index_sha256: string;
      asset_file_count: number;
      asset_total_bytes: number;
      artifact_state: string;
    }>();
    assert.ok(deployment);
    assert.equal(deployment.asset_file_count, 1);
    assert.equal(deployment.asset_total_bytes, assetBody.byteLength);
    assert.equal(deployment.artifact_state, "ready");
    const manifest = JSON.parse(deployment.manifest_json);
    assert.equal(manifest.schema_version, 2);
    assert.equal(manifest.assets.index, "assets.json");
    assert.equal(manifest.assets.sha256, deployment.asset_index_sha256);
    assert.deepEqual(manifest.required_features, ["assets-v1", "sqlite-vec-v1"]);
    assert.equal(manifest.raw_metadata.assets.jwt, undefined);

    const indexBytes = artifacts.get(deployment.asset_index_artifact_key);
    assert.ok(indexBytes);
    const index = JSON.parse(new TextDecoder().decode(indexBytes));
    assert.deepEqual(index.config, {
      binding: "ASSETS",
      html_handling: "auto-trailing-slash",
      not_found_handling: "single-page-application",
      run_worker_first: ["/api/*"],
      compatibility_date: "2026-07-27",
      compatibility_flags: ["sqlite_vec"],
    });
    assert.equal(index.entries["/index.html"].bytes, assetBody.byteLength);
    assert.equal(index.entries["/index.html"].content_type, "text/html; charset=utf-8");
    assert.match(index.entries["/index.html"].sha256, /^[0-9a-f]{64}$/);
    assert.equal(
      await db.prepare(
        "SELECT COUNT(*) AS count FROM deployment_asset_blobs",
      ).first<{ count: number }>().then((row: { count: number } | null) => row?.count),
      1,
    );
    assert.equal(
      await db.prepare(
        "SELECT status FROM asset_upload_sessions",
      ).first<{ status: string }>().then((row: { status: string } | null) => row?.status),
      "consumed",
    );
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("asset sessions gate old runtimes and retain bulk and asset-only compatibility", async () => {
  const miniflare = await testDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    const token = await mintDeployToken(
      "user-wrangler",
      "fleet-wrangler",
      1,
      "wrangler-test-secret",
    );
    await db.prepare(
      `INSERT INTO instances (
         id, fleet_id, environment_id, name, token_hash, credential_status,
         credential_version, capabilities_json, created_at, connected_at,
         last_seen_at
       ) VALUES (
         'instance-old-assets', 'fleet-wrangler', 'environment-wrangler',
         'old runtime', 'old-runtime-token-hash', 'active', 1, '[]', 1, 1, 1
       )`,
    ).run();
    const artifacts = new Map<string, Uint8Array>();
    const env = {
      DB: db,
      SESSION_SECRET: "wrangler-test-secret",
      ARTIFACTS: {
        async put(key: string, value: unknown) {
          const bytes = await r2PutBytes(value);
          artifacts.set(key, bytes);
          return { size: bytes.byteLength } as R2Object;
        },
        delete(key: string) {
          artifacts.delete(key);
          return Promise.resolve();
        },
      },
      FLEET_PRESENCE: {
        idFromName: () => ({}) as DurableObjectId,
        get: () => ({
          async fetch(_input: RequestInfo | URL, init?: RequestInit) {
            const body = JSON.parse(String(init?.body)) as { deployment_id: string };
            await db.prepare(
              "UPDATE deployments SET status = 'deployed', completed_at = ? WHERE id = ?",
            ).bind(Date.now(), body.deployment_id).run();
            return Response.json({ ok: true });
          },
        }),
      },
    } as unknown as Env;
    const body = new TextEncoder().encode("<h1>asset only</h1>");
    const wranglerHash = "b".repeat(32);
    const sessionRequest = () =>
      new Request(
        "https://celld.dev/client/v4/accounts/environment-wrangler/" +
          "workers/scripts/asset-only/assets-upload-session",
        {
          method: "POST",
          headers: {
            Authorization: `Bearer ${token}`,
            "Content-Type": "application/json",
          },
          body: JSON.stringify({
            manifest: {
              "/index.html": { hash: wranglerHash, size: body.byteLength },
            },
          }),
        },
      );

    const blocked = await handleWranglerRequest(sessionRequest(), env);
    assert.equal(blocked?.status, 409);
    assert.match(await blocked!.text(), /Upgrade or revoke: old runtime/);
    await db.prepare(
      `UPDATE instances
          SET capabilities_json = '["assets-v1"]'
        WHERE id = 'instance-old-assets'`,
    ).run();

    const created = await handleWranglerRequest(sessionRequest(), env);
    assert.equal(created?.status, 200);
    const session = await created!.json<{
      result: { jwt: string; buckets: string[][] };
    }>();
    const upload = new FormData();
    upload.set(
      wranglerHash,
      new File(
        [btoa(String.fromCharCode(...body))],
        wranglerHash,
        { type: "text/html; charset=utf-8" },
      ),
    );
    const uploaded = await handleWranglerRequest(
      new Request(
        "https://celld.dev/client/v4/accounts/environment-wrangler/" +
          "workers/assets/upload?base64=true",
        {
          method: "POST",
          headers: { Authorization: `Bearer ${session.result.jwt}` },
          body: upload,
        },
      ),
      env,
    );
    assert.equal(uploaded?.status, 201);
    const completion = await uploaded!.json<{ result: { jwt: string } }>();
    assert.ok(completion.result.jwt);

    const form = new FormData();
    form.set(
      "metadata",
      JSON.stringify({
        compatibility_date: "2026-07-27",
        assets: {
          jwt: completion.result.jwt,
          config: {
            not_found_handling: "single-page-application",
            _headers: "/*\n  X-Test: yes\n",
            _redirects: "/old / 302\n",
          },
        },
      }),
    );
    const deployed = await handleWranglerRequest(
      new Request(
        "https://celld.dev/client/v4/accounts/environment-wrangler/" +
          "workers/scripts/asset-only",
        {
          method: "PUT",
          headers: { Authorization: `Bearer ${token}` },
          body: form,
        },
      ),
      env,
    );
    assert.equal(deployed?.status, 200);
    const manifest = await db.prepare(
      "SELECT manifest_json FROM deployments WHERE script_name = 'asset-only'",
    ).first<{ manifest_json: string }>();
    assert.ok(manifest);
    const decoded = JSON.parse(manifest.manifest_json);
    assert.equal(decoded.main_module, null);
    assert.equal(decoded.modules.length, 0);
    assert.deepEqual(decoded.required_features, ["assets-v1"]);
    const indexKey = await db.prepare(
      "SELECT asset_index_artifact_key FROM deployments WHERE script_name = 'asset-only'",
    ).first<{ asset_index_artifact_key: string }>();
    const index = JSON.parse(
      new TextDecoder().decode(artifacts.get(indexKey!.asset_index_artifact_key)),
    );
    assert.equal(index.config.headers, "/*\n  X-Test: yes\n");
    assert.equal(index.config.redirects, "/old / 302\n");
  } finally {
    await miniflare.dispose();
  }
});

Deno.test({
  name: "real Wrangler deploy uploads assets through the CMCP protocol",
  sanitizeOps: false,
  sanitizeResources: false,
  async fn() {
    const miniflare = await testDatabase();
    const abort = new AbortController();
    let server: Deno.HttpServer | undefined;
    let temp = "";
    try {
      const db = await miniflare.getD1Database("DB");
      const token = await mintDeployToken(
        "user-wrangler",
        "fleet-wrangler",
        1,
        "wrangler-test-secret",
      );
      const installationToken = "real-wrangler-assets-agent-token";
      await db.prepare(
        `INSERT INTO instances (
           id, fleet_id, environment_id, name, token_hash, credential_status,
           credential_version, capabilities_json, created_at, connected_at,
           last_seen_at
         ) VALUES (
           'instance-real-assets', 'fleet-wrangler', 'environment-wrangler',
           'real assets node', ?, 'active', 1, '["assets-v1"]', ?, ?, ?
         )`,
      ).bind(
        await sha256(installationToken),
        Date.now(),
        Date.now(),
        Date.now(),
      ).run();
      const artifacts = new Map<string, Uint8Array>();
      const env: Env = {
        DB: db,
        SESSION_SECRET: "wrangler-test-secret",
        ARTIFACTS: {
          async put(key: string, value: unknown) {
            const bytes = await r2PutBytes(value);
            artifacts.set(key, bytes);
            return { size: bytes.byteLength } as R2Object;
          },
          get(key: string) {
            const bytes = artifacts.get(key);
            return Promise.resolve(
              bytes
                ? {
                  body: new Response(new Uint8Array(bytes)).body,
                  size: bytes.byteLength,
                } as R2ObjectBody
                : null,
            );
          },
          delete(key: string) {
            artifacts.delete(key);
            return Promise.resolve();
          },
        },
        FLEET_PRESENCE: {
          idFromName: () => ({}) as DurableObjectId,
          get: () => ({
            async fetch(_input: RequestInfo | URL, init?: RequestInit) {
              const pushed = JSON.parse(String(init?.body)) as { type?: string };
              if (pushed.type === "deployment_current") {
                return Response.json({ ok: true });
              }
              const authorization = {
                Authorization: `Bearer ${installationToken}`,
              };
              const next = await handleAgentRequest(
                new Request("https://celld.dev/api/agent/commands/next", {
                  method: "POST",
                  headers: authorization,
                }),
                env,
              );
              assert.equal(next?.status, 200);
              const command = await next!.json<{
                command: {
                  id: string;
                  deployment: {
                    assets: {
                      index_download_url: string;
                      blob_download_base_url: string;
                    };
                  };
                };
              }>();
              const indexResponse = await handleAgentRequest(
                new Request(command.command.deployment.assets.index_download_url, {
                  headers: authorization,
                }),
                env,
              );
              assert.equal(indexResponse?.status, 200);
              const index = await indexResponse!.json<{
                entries: Record<string, { sha256: string }>;
              }>();
              for (
                const digest of new Set(
                  Object.values(index.entries).map((entry) => entry.sha256),
                )
              ) {
                const blob = await handleAgentRequest(
                  new Request(
                    `${command.command.deployment.assets.blob_download_base_url}/${digest}`,
                    { headers: authorization },
                  ),
                  env,
                );
                assert.equal(blob?.status, 200);
                assert.ok((await blob!.arrayBuffer()).byteLength > 0);
              }
              const completed = await handleAgentRequest(
                new Request(
                  `https://celld.dev/api/agent/commands/${command.command.id}/complete`,
                  {
                    method: "POST",
                    headers: authorization,
                    body: JSON.stringify({ success: true }),
                  },
                ),
                env,
              );
              assert.equal(completed?.status, 200);
              return Response.json({ ok: true });
            },
          }),
        },
      } as unknown as Env;

      let listening!: (port: number) => void;
      const port = new Promise<number>((resolve) => listening = resolve);
      server = Deno.serve({
        hostname: "127.0.0.1",
        port: 0,
        signal: abort.signal,
        onListen: ({ port }) => listening(port),
      }, async (request) => {
        return await handleWranglerRequest(request, env) ??
          new Response("not found", { status: 404 });
      });
      const apiPort = await port;

      temp = await Deno.makeTempDir({ prefix: "celld-real-wrangler-assets-" });
      await Deno.mkdir(`${temp}/src`, { recursive: true });
      await Deno.mkdir(`${temp}/dist/assets`, { recursive: true });
      await Deno.writeTextFile(
        `${temp}/src/index.js`,
        `export default {
          fetch(request, env) {
            const path = new URL(request.url).pathname;
            if (path === "/api/health") return Response.json({ ok: true });
            return env.ASSETS.fetch(request);
          }
        };`,
      );
      await Deno.writeTextFile(
        `${temp}/dist/index.html`,
        "<!doctype html><main>real wrangler assets</main>",
      );
      await Deno.writeTextFile(
        `${temp}/dist/assets/app.js`,
        "document.querySelector('main').dataset.ready = 'yes';",
      );
      await Deno.writeTextFile(
        `${temp}/wrangler.jsonc`,
        JSON.stringify({
          name: "real-assets",
          main: "./src/index.js",
          compatibility_date: "2026-07-27",
          workers_dev: false,
          preview_urls: false,
          assets: {
            directory: "./dist",
            binding: "ASSETS",
            not_found_handling: "single-page-application",
            run_worker_first: ["/api/*"],
          },
        }),
      );

      const command = await new Deno.Command(Deno.execPath(), {
        cwd: new URL("..", import.meta.url),
        args: [
          "run",
          "-A",
          "npm:wrangler@4.113.0",
          "deploy",
          "--config",
          `${temp}/wrangler.jsonc`,
        ],
        env: {
          CLOUDFLARE_API_TOKEN: token,
          CLOUDFLARE_ACCOUNT_ID: "environment-wrangler",
          CLOUDFLARE_API_BASE_URL: `http://127.0.0.1:${apiPort}/client/v4`,
          WRANGLER_SEND_METRICS: "false",
          NO_COLOR: "1",
        },
        stdout: "piped",
        stderr: "piped",
      }).output();
      const stdout = new TextDecoder().decode(command.stdout);
      const stderr = new TextDecoder().decode(command.stderr);
      assert.equal(
        command.success,
        true,
        `real Wrangler failed\nstdout:\n${stdout}\nstderr:\n${stderr}`,
      );
      assert.match(stdout + stderr, /Uploaded 2 of 2 assets/);

      const replay = await new Deno.Command(Deno.execPath(), {
        cwd: new URL("..", import.meta.url),
        args: [
          "run",
          "-A",
          "npm:wrangler@4.113.0",
          "deploy",
          "--config",
          `${temp}/wrangler.jsonc`,
        ],
        env: {
          CLOUDFLARE_API_TOKEN: token,
          CLOUDFLARE_ACCOUNT_ID: "environment-wrangler",
          CLOUDFLARE_API_BASE_URL: `http://127.0.0.1:${apiPort}/client/v4`,
          WRANGLER_SEND_METRICS: "false",
          NO_COLOR: "1",
        },
        stdout: "piped",
        stderr: "piped",
      }).output();
      const replayOutput = new TextDecoder().decode(replay.stdout) +
        new TextDecoder().decode(replay.stderr);
      assert.equal(replay.success, true, replayOutput);
      assert.match(replayOutput, /No updated asset files to upload/);

      await db.batch([
        db.prepare("DELETE FROM asset_blobs WHERE fleet_id = 'fleet-wrangler'"),
        db.prepare(
          `UPDATE deployments
              SET status = 'failed', error = 'simulated missing durable blob'
            WHERE script_name = 'real-assets'`,
        ),
      ]);
      const repaired = await new Deno.Command(Deno.execPath(), {
        cwd: new URL("..", import.meta.url),
        args: [
          "run",
          "-A",
          "npm:wrangler@4.113.0",
          "deploy",
          "--config",
          `${temp}/wrangler.jsonc`,
        ],
        env: {
          CLOUDFLARE_API_TOKEN: token,
          CLOUDFLARE_ACCOUNT_ID: "environment-wrangler",
          CLOUDFLARE_API_BASE_URL: `http://127.0.0.1:${apiPort}/client/v4`,
          WRANGLER_SEND_METRICS: "false",
          NO_COLOR: "1",
        },
        stdout: "piped",
        stderr: "piped",
      }).output();
      const repairedOutput = new TextDecoder().decode(repaired.stdout) +
        new TextDecoder().decode(repaired.stderr);
      assert.equal(repaired.success, true, repairedOutput);
      assert.match(repairedOutput, /Uploaded 2 of 2 assets/);

      const deployment = await db.prepare(
        `SELECT manifest_json, asset_file_count, asset_total_bytes, status
           FROM deployments
          WHERE script_name = 'real-assets'`,
      ).first<{
        manifest_json: string;
        asset_file_count: number;
        asset_total_bytes: number;
        status: string;
      }>();
      assert.ok(deployment);
      assert.equal(deployment.status, "deployed");
      assert.equal(deployment.asset_file_count, 2);
      assert.ok(deployment.asset_total_bytes > 50);
      const manifest = JSON.parse(deployment.manifest_json);
      assert.equal(manifest.main_module, "index.js");
      assert.equal(manifest.raw_metadata.assets.jwt, undefined);
      assert.deepEqual(manifest.required_features, ["assets-v1"]);
      assert.equal(
        await db.prepare("SELECT COUNT(*) AS count FROM asset_blobs")
          .first<{ count: number }>()
          .then((row: { count: number } | null) => row?.count),
        2,
      );
      assert.equal(
        await db.prepare(
          `SELECT current_deployment_id
             FROM environments
            WHERE id = 'environment-wrangler'`,
        ).first<{ current_deployment_id: string }>()
          .then((row: { current_deployment_id: string } | null) => row?.current_deployment_id),
        await db.prepare(
          `SELECT id
             FROM deployments
            WHERE script_name = 'real-assets'`,
        ).first<{ id: string }>()
          .then((row: { id: string } | null) => row?.id),
      );
    } finally {
      abort.abort();
      await server?.finished.catch(() => {});
      if (temp) await Deno.remove(temp, { recursive: true });
      await miniflare.dispose();
    }
  },
});

function deploymentRequest(
  token: string,
  script = "hello",
  metadata: Record<string, unknown> = { main_module: "index.js" },
): Request {
  const form = new FormData();
  form.set("metadata", JSON.stringify(metadata));
  form.set(
    "index.js",
    new File(
      ["export default { fetch() { return new Response('ok'); } }"],
      "index.js",
      { type: "application/javascript" },
    ),
  );
  return new Request(
    `https://celld.dev/client/v4/accounts/environment-wrangler/workers/scripts/${script}`,
    {
      method: "PUT",
      headers: { Authorization: `Bearer ${token}` },
      body: form,
    },
  );
}

function deploymentWithTextModuleRequest(token: string): Request {
  const form = new FormData();
  form.set("metadata", JSON.stringify({ main_module: "./index.js" }));
  form.set(
    "index.js",
    new File(
      [
        'import html from "./generated-index.html"; export default { fetch() { ' +
        "return new Response(html); } }",
      ],
      "./index.js",
      { type: "application/javascript" },
    ),
  );
  form.set(
    "generated-index.html",
    new File(["<h1>chat</h1>"], "./generated-index.html", { type: "text/plain" }),
  );
  return new Request(
    "https://celld.dev/client/v4/accounts/environment-wrangler/" +
      "workers/scripts/with-text-module",
    {
      method: "PUT",
      headers: { Authorization: `Bearer ${token}` },
      body: form,
    },
  );
}

function unsupportedMigrationRequest(token: string): Request {
  const form = new FormData();
  form.set(
    "metadata",
    JSON.stringify({
      main_module: "index.js",
      migrations: {
        old_tag: "v1",
        new_tag: "v2",
        steps: [{
          renamed_classes: [{ from: "Counter", to: "RenamedCounter" }],
        }],
      },
    }),
  );
  form.set(
    "index.js",
    new File(
      ["export default { fetch() { return new Response('unsupported'); } }"],
      "index.js",
      { type: "application/javascript" },
    ),
  );
  return new Request(
    "https://celld.dev/client/v4/accounts/environment-wrangler/" +
      "workers/scripts/unsupported-migration",
    {
      method: "PUT",
      headers: { Authorization: `Bearer ${token}` },
      body: form,
    },
  );
}

async function testDatabase(): Promise<Miniflare> {
  const miniflare = new Miniflare({
    compatibilityDate: "2026-07-24",
    modules: true,
    script: "export default { fetch() { return new Response('ok'); } }",
    d1Databases: { DB: `wrangler-test-${crypto.randomUUID()}` },
  });
  const db = await miniflare.getD1Database("DB");
  for (
    const migration of [
      "0001_auth.sql",
      "0002_fleets.sql",
      "0003_deployments.sql",
      "0004_managed_storage.sql",
      "0006_credential_lifecycle.sql",
      "0017_static_assets.sql",
      "0019_single_current_deployment.sql",
    ]
  ) {
    const sql = await Deno.readTextFile(
      new URL(`../../migrations/${migration}`, import.meta.url),
    );
    for (const statement of sql.split(";").map((value) => value.trim()).filter(Boolean)) {
      await db.prepare(statement).run();
    }
  }
  await db.batch([
    db.prepare(
      `INSERT INTO users (
         id, google_sub, email, email_verified, created_at, updated_at
       ) VALUES (
         'user-wrangler', 'google-wrangler', 'wrangler@example.com', 1, 1, 1
       )`,
    ),
    db.prepare(
      `INSERT INTO fleets (id, owner_user_id, name, created_at)
       VALUES ('fleet-wrangler', 'user-wrangler', 'Wrangler fleet', 1)`,
    ),
    db.prepare(
      `INSERT INTO environments (id, fleet_id, slug, created_at)
       VALUES ('environment-wrangler', 'fleet-wrangler', 'prod', 1)`,
    ),
  ]);
  return miniflare;
}

async function r2PutBytes(value: unknown): Promise<Uint8Array> {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (value instanceof ReadableStream) {
    return new Uint8Array(await new Response(value).arrayBuffer());
  }
  if (typeof value === "string") return new TextEncoder().encode(value);
  throw new TypeError(`Unsupported test R2 body: ${typeof value}`);
}

Deno.test("an unclaimed deployment fails fast rather than inviting retries", async () => {
  const miniflare = await testDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    const token = await mintDeployToken(
      "user-wrangler",
      "fleet-wrangler",
      1,
      "wrangler-test-secret",
    );
    const env = {
      DB: db,
      SESSION_SECRET: "wrangler-test-secret",
      DEPLOY_APPLY_TIMEOUT_MS: "50",
      ARTIFACTS: {
        put: (_key: string, bytes: Uint8Array) =>
          Promise.resolve({ size: bytes.byteLength } as R2Object),
        delete: () => Promise.resolve(),
      },
      // No enrolled node: presence accepts the notification and nothing
      // ever marks the deployment applied.
      FLEET_PRESENCE: {
        idFromName: () => ({}) as DurableObjectId,
        get: () => ({ fetch: () => Promise.resolve(Response.json({ ok: true })) }),
      },
    } as unknown as Env;

    const response = await handleWranglerRequest(deploymentRequest(token), env);
    // Wrangler retries every 5xx three times, so a 5xx here turns one 20
    // second wait into a silent minute for a condition retrying cannot fix.
    assert.equal(response?.status, 409);
    const body = await response!.json<
      { success: boolean; errors: Array<{ code: number; message: string }> }
    >();
    assert.equal(body.success, false);
    assert.equal(body.errors[0].code, 1015);
    assert.match(body.errors[0].message, /no celld node applied it/);
  } finally {
    await miniflare.dispose();
  }
});

// Wrangler sets cron triggers with its own request after the script upload,
// because a schedule belongs to the script rather than to a code version.
// `wranglerUnknown` used to answer it with a success envelope, so a cron
// trigger reported as deployed and was then dropped.
Deno.test("cron triggers reach the manifest a node reads", async () => {
  const miniflare = await testDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    const token = await mintDeployToken(
      "user-wrangler",
      "fleet-wrangler",
      1,
      "wrangler-test-secret",
    );
    const notifiedAs: string[] = [];
    const env = {
      DB: db,
      SESSION_SECRET: "wrangler-test-secret",
      DEPLOY_APPLY_TIMEOUT_MS: "50",
      ARTIFACTS: {
        put: (_key: string, bytes: Uint8Array) =>
          Promise.resolve({ size: bytes.byteLength } as R2Object),
        delete: () => Promise.resolve(),
      },
      FLEET_PRESENCE: {
        idFromName: () => ({}) as DurableObjectId,
        get: () => ({
          async fetch(_input: RequestInfo | URL, init?: RequestInit) {
            const body = JSON.parse(String(init?.body)) as { deployment_id: string };
            // The status the agent's command feed would see, recorded before
            // this stand-in applies the deployment.
            const row = await db.prepare(
              `SELECT status FROM deployments WHERE id = ?`,
            ).bind(body.deployment_id).first<{ status: string }>();
            notifiedAs.push(row!.status);
            await db.prepare(
              `UPDATE deployments SET status = 'deployed', completed_at = ? WHERE id = ?`,
            ).bind(Date.now(), body.deployment_id).run();
            return Response.json({ ok: true });
          },
        }),
      },
    } as unknown as Env;

    await handleWranglerRequest(deploymentRequest(token), env);

    const schedules = (script: string, body: unknown, method = "PUT") =>
      new Request(
        `https://celld.dev/client/v4/accounts/environment-wrangler/workers/scripts/${script}/schedules`,
        {
          method,
          headers: { Authorization: `Bearer ${token}` },
          ...(method === "GET" ? {} : { body: JSON.stringify(body) }),
        },
      );

    const set = await handleWranglerRequest(
      schedules("hello", [{ cron: "*/5 * * * *" }, { cron: "0 0 * * MON" }]),
      env,
    );
    assert.equal(set?.status, 200);

    const manifest = async () => {
      const row = await db.prepare(
        `SELECT manifest_json FROM deployments
          WHERE script_name = 'hello' ORDER BY created_at DESC LIMIT 1`,
      ).first<{ manifest_json: string }>();
      return JSON.parse(row!.manifest_json) as {
        crons?: string[];
        required_features?: string[];
      };
    };

    const armed = await manifest();
    assert.deepEqual(armed.crons, ["*/5 * * * *", "0 0 * * MON"]);
    // The manifest a node reads lives in the fleet bucket, and only applying
    // the deployment puts it there. Wrangler PUTs schedules after the upload
    // was applied, so a row left `deployed` serves the agent no command and
    // the triggers never leave D1. The status at notify time is the proof.
    assert.deepEqual(notifiedAs, ["queued", "queued"]);
    // Without the gate an older node loads the manifest, ignores `crons`, and
    // silently never fires.
    assert.ok(armed.required_features?.includes("cron-v1"));

    const read = await handleWranglerRequest(schedules("hello", null, "GET"), env);
    assert.deepEqual(
      (await read!.json<{ result: Array<{ cron: string }> }>()).result,
      [{ cron: "*/5 * * * *" }, { cron: "0 0 * * MON" }],
    );

    // Removing every trigger has to retract the gate too, or the deployment
    // keeps demanding a capability it no longer uses.
    assert.equal((await handleWranglerRequest(schedules("hello", []), env))?.status, 200);
    const cleared = await manifest();
    assert.equal(cleared.crons, undefined);
    assert.ok(!(cleared.required_features ?? []).includes("cron-v1"));

    // The control plane checks the field count and nothing else, on purpose: a
    // second cron parser is a second set of answers. That catches the shape a
    // developer is most likely to get wrong, while the engine owns semantics.
    const bad = await handleWranglerRequest(
      schedules("hello", [{ cron: "not a cron" }]),
      env,
    );
    assert.equal(bad?.status, 400);
  } finally {
    await miniflare.dispose();
  }
});
