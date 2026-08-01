import assert from "node:assert/strict";
import { Miniflare } from "npm:miniflare@4.20260721.0";
import { handleAgentRequest } from "../../control-plane/agent.ts";
import { sha256 } from "../../control-plane/crypto.ts";
import { deployPrincipal } from "../../control-plane/deploy_auth.ts";

Deno.test("an enrolled agent can mint a working fleet deploy token", async () => {
  const miniflare = new Miniflare({
    compatibilityDate: "2026-07-24",
    modules: true,
    script: "export default { fetch() { return new Response('ok'); } }",
    d1Databases: { DB: `agent-deploy-token-${crypto.randomUUID()}` },
  });
  try {
    const db = await miniflare.getD1Database("DB");
    await applyMigrations(db);
    const installationToken = "enrolled-installation-token";
    const userId = "user-agent-deploy";
    const fleetId = "fleet-agent-deploy";
    const environmentId = "environment-agent-deploy";
    const instanceId = "instance-agent-deploy";
    const now = Date.now();
    await db.batch([
      db.prepare(
        `INSERT INTO users (
           id, google_sub, email, email_verified, name, created_at, updated_at
         ) VALUES (?, ?, ?, 1, ?, ?, ?)`,
      ).bind(
        userId,
        "google-agent-deploy",
        "agent-deploy@example.com",
        "Agent Deploy",
        now,
        now,
      ),
      db.prepare(
        `INSERT INTO fleets (
           id, owner_user_id, name, api_token_version, created_at
         ) VALUES (?, ?, ?, 3, ?)`,
      ).bind(fleetId, userId, "Agent deploy fleet", now),
      db.prepare(
        "INSERT INTO environments (id, fleet_id, slug, created_at) VALUES (?, ?, 'prod', ?)",
      ).bind(environmentId, fleetId, now),
      db.prepare(
        `INSERT INTO instances (
           id, fleet_id, environment_id, name, token_hash, credential_status,
           credential_version, created_at, connected_at, last_seen_at
         ) VALUES (?, ?, ?, 'Agent deploy node', ?, 'active', 1, ?, ?, ?)`,
      ).bind(
        instanceId,
        fleetId,
        environmentId,
        await sha256(installationToken),
        now,
        now,
        now - 60_000,
      ),
    ]);
    const env = {
      DB: db,
      SESSION_SECRET: "agent-deploy-test-session-secret-at-least-32-bytes",
    } as unknown as Env;

    const unauthorized = await handleAgentRequest(
      new Request("https://celld.dev/api/agent/deploy-token", { method: "POST" }),
      env,
    );
    assert.equal(unauthorized?.status, 401);

    const response = await handleAgentRequest(
      new Request("https://celld.dev/api/agent/deploy-token", {
        method: "POST",
        headers: { Authorization: `Bearer ${installationToken}` },
      }),
      env,
    );
    assert.equal(response?.status, 200);
    const issued = await response!.json<{
      token: string;
      account_id: string;
      api_base_url: string;
    }>();
    assert.equal(issued.account_id, environmentId);
    assert.equal(issued.api_base_url, "https://celld.dev/client/v4");
    assert.ok(issued.token.length > 32);

    const principal = await deployPrincipal(
      new Request("https://celld.dev/client/v4/accounts", {
        headers: { Authorization: `Bearer ${issued.token}` },
      }),
      env,
    );
    assert.deepEqual(principal, { userId, fleetId });

    const instance = await db.prepare(
      "SELECT last_seen_at FROM instances WHERE id = ?",
    ).bind(instanceId).first<{ last_seen_at: number }>();
    assert.ok((instance?.last_seen_at ?? 0) >= now);
  } finally {
    await miniflare.dispose();
  }
});

async function applyMigrations(db: D1Database): Promise<void> {
  for (
    const file of [
      "0001_auth.sql",
      "0002_fleets.sql",
      "0003_deployments.sql",
      "0004_managed_storage.sql",
      "0005_r2_usage.sql",
      "0006_credential_lifecycle.sql",
    ]
  ) {
    const sql = await Deno.readTextFile(new URL(`../../migrations/${file}`, import.meta.url));
    for (
      const statement of sql.split(";").map((value) => value.trim()).filter(Boolean)
    ) {
      await db.prepare(statement).run();
    }
  }
}
