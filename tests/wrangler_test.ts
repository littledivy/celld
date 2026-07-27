import assert from "node:assert/strict";
import { Miniflare } from "npm:miniflare@4.20260721.0";
import { mintDeployToken } from "../src/deploy_auth.ts";
import { handleWranglerRequest } from "../src/wrangler.ts";

Deno.test("first accepted deployment records one advisory fleet milestone", async () => {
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
          return Promise.resolve();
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
    const tasks: Promise<unknown>[] = [];
    const background = { waitUntil: (task: Promise<unknown>) => tasks.push(task) };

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

    const assets = await handleWranglerRequest(
      new Request(
        "https://celld.dev/client/v4/accounts/environment-wrangler/" +
          "workers/scripts/hello/assets-upload-session",
        {
          method: "POST",
          headers: { Authorization: `Bearer ${token}` },
          body: JSON.stringify({ manifest: {} }),
        },
      ),
      env,
    );
    assert.equal(assets?.status, 400);
    assert.match(await assets!.text(), /Static asset uploads are not supported/);

    const response = await handleWranglerRequest(
      deploymentRequest(token),
      env,
      background,
    );
    assert.equal(response?.status, 200);
    await Promise.all(tasks);
    assert.equal(artifacts.size, 1);

    const textModuleResponse = await handleWranglerRequest(
      deploymentWithTextModuleRequest(token),
      env,
      background,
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

    for (
      const path of [
        "workers/scripts/hello",
        "workers/services/hello",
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

    const event = await db.prepare(
      `SELECT stage, subject_kind, subject_id, fleet_id, source
         FROM product_funnel_events`,
    ).first<Record<string, unknown>>();
    assert.deepEqual(event, {
      stage: "first_deploy",
      subject_kind: "fleet",
      subject_id: "fleet-wrangler",
      fleet_id: "fleet-wrangler",
      source: "deployment_queued",
    });

    tasks.length = 0;
    const replay = await handleWranglerRequest(
      deploymentRequest(token),
      env,
      background,
    );
    assert.equal(replay?.status, 200);
    await Promise.all(tasks);
    const counts = await db.prepare(
      `SELECT
         (SELECT COUNT(*) FROM deployments) AS deployments,
         (SELECT COUNT(*) FROM product_funnel_events) AS funnel_events`,
    ).first<{ deployments: number; funnel_events: number }>();
    assert.deepEqual(counts, { deployments: 2, funnel_events: 1 });

    await db.prepare("DROP TABLE product_funnel_events").run();
    tasks.length = 0;
    const errors: string[] = [];
    const original = console.error;
    console.error = (value: unknown) => errors.push(String(value));
    try {
      const withoutAnalytics = await handleWranglerRequest(
        deploymentRequest(token, "without-analytics"),
        env,
        background,
      );
      assert.equal(withoutAnalytics?.status, 200);
      await Promise.all(tasks);
    } finally {
      console.error = original;
    }
    assert.equal(
      await db.prepare("SELECT COUNT(*) AS count FROM deployments")
        .first<{ count: number }>()
        .then((row: { count: number } | null) => row?.count),
      3,
    );
    assert.equal(errors.length, 1);
    assert.match(errors[0], /product_funnel_stage_record_failed/);
  } finally {
    await miniflare.dispose();
  }
});

function deploymentRequest(token: string, script = "hello"): Request {
  const form = new FormData();
  form.set("metadata", JSON.stringify({ main_module: "index.js" }));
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
      "0010_r2_usage_alerts.sql",
      "0015_product_funnel.sql",
    ]
  ) {
    const sql = await Deno.readTextFile(
      new URL(`../migrations/${migration}`, import.meta.url),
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
