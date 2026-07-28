import assert from "node:assert/strict";
import { Miniflare } from "npm:miniflare@4.20260721.0";
import { createInstanceClaim, pollInstanceClaim } from "../control-plane/activation.ts";
import { sha256 } from "../control-plane/crypto.ts";
import { readProductFunnelSummary, recordProductFunnelStage } from "../control-plane/funnel.ts";
import { provisioningOperationId } from "../control-plane/provisioning.ts";

Deno.test("funnel migration backfills only durable historical facts", async () => {
  const miniflare = await emptyDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await applyMigrations(db, [
      "0001_auth.sql",
      "0002_fleets.sql",
      "0003_deployments.sql",
      "0010_r2_usage_alerts.sql",
    ]);
    await seedHistoricalFacts(db);
    await applyMigrations(db, ["0015_product_funnel.sql"]);

    assert.deepEqual(
      (await readProductFunnelSummary(db)).map((stage) => [
        stage.stage,
        stage.subjectKind,
        stage.subjects,
        stage.firstOccurredAt,
      ]),
      [
        ["managed_start", "installation", 1, 20],
        ["enrollment", "installation", 1, 40],
        ["second_local_node", "fleet", 0, null],
        ["first_deploy", "fleet", 1, 50],
        ["first_durable_cell", "fleet", 0, null],
        ["allowance_pressure", "fleet", 1, 60],
        ["paid", "fleet", 0, null],
      ],
    );
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("funnel stages are replay-safe and retain the first observation", async () => {
  const miniflare = await databaseWithFunnel();
  try {
    const db = await miniflare.getD1Database("DB");
    assert.equal(
      await recordProductFunnelStage(db, {
        stage: "second_local_node",
        fleetId: "fleet-funnel",
        source: "presence_same_installation_concurrency",
        sourceEventId: "node-two",
        occurredAt: 100,
      }),
      "recorded",
    );
    assert.equal(
      await recordProductFunnelStage(db, {
        stage: "second_local_node",
        fleetId: "fleet-funnel",
        source: "presence_same_installation_concurrency",
        sourceEventId: "node-three",
        occurredAt: 200,
      }),
      "duplicate",
    );
    assert.equal(
      await recordProductFunnelStage(db, {
        stage: "first_durable_cell",
        fleetId: "fleet-funnel",
        source: "presence_ownership_acquired",
        sourceEventId: "node-two",
        occurredAt: 300,
      }),
      "recorded",
    );

    const rows = await db.prepare(
      `SELECT stage, source_event_id, occurred_at
         FROM product_funnel_events
        ORDER BY occurred_at`,
    ).all<Record<string, unknown>>();
    assert.deepEqual(rows.results, [
      {
        stage: "second_local_node",
        source_event_id: "node-two",
        occurred_at: 100,
      },
      {
        stage: "first_durable_cell",
        source_event_id: "node-two",
        occurred_at: 300,
      },
    ]);
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("activation records the first managed start out of band", async () => {
  const miniflare = await databaseWithFunnel();
  try {
    const db = await miniflare.getD1Database("DB");
    const tasks: Promise<unknown>[] = [];
    const response = await createInstanceClaim(
      new Request("https://celld.dev/api/instances/claims", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          instance_id: "installation-funnel",
          environment: "prod",
          version: "test",
          platform: "test",
        }),
      }),
      { DB: db } as unknown as Env,
      { waitUntil: (task) => tasks.push(task) },
    );
    assert.equal(response.status, 201);
    await Promise.all(tasks);

    const event = await db.prepare(
      `SELECT stage, subject_kind, subject_id, fleet_id, source
         FROM product_funnel_events`,
    ).first<Record<string, unknown>>();
    assert.deepEqual(event, {
      stage: "managed_start",
      subject_kind: "installation",
      subject_id: "installation-funnel",
      fleet_id: null,
      source: "instance_claim_created",
    });
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("successful credential handoff records enrollment out of band", async () => {
  const miniflare = await emptyDatabase();
  try {
    const db = await miniflare.getD1Database("DB");
    await applyMigrations(db, [
      "0001_auth.sql",
      "0002_fleets.sql",
      "0003_deployments.sql",
      "0004_managed_storage.sql",
      "0006_credential_lifecycle.sql",
      "0010_r2_usage_alerts.sql",
      "0015_product_funnel.sql",
      "0016_byo_storage.sql",
    ]);
    const deviceCode = "funnel-device-code";
    await db.batch([
      db.prepare(
        `INSERT INTO users (
           id, google_sub, email, email_verified, created_at, updated_at
         ) VALUES ('user-enrollment', 'google-enrollment', 'enroll@example.com', 1, 1, 1)`,
      ),
      db.prepare(
        `INSERT INTO fleets (id, owner_user_id, name, created_at)
         VALUES ('fleet-enrollment', 'user-enrollment', 'Enrollment fleet', 1)`,
      ),
      db.prepare(
        `INSERT INTO environments (id, fleet_id, slug, created_at)
         VALUES ('environment-enrollment', 'fleet-enrollment', 'prod', 1)`,
      ),
      db.prepare(
        `INSERT INTO instance_claims (
           id, device_code_hash, browser_code_hash, instance_id,
           requested_environment, status, user_id, fleet_id, environment_id,
           created_at, expires_at, approved_at
         ) VALUES (
           'claim-enrollment', ?, 'browser-enrollment', 'installation-enrollment',
           'prod', 'approved', 'user-enrollment', 'fleet-enrollment',
           'environment-enrollment', 1, ?, 2
         )`,
      ).bind(await sha256(deviceCode), Date.now() + 60_000),
    ]);
    const tasks: Promise<unknown>[] = [];
    const response = await pollInstanceClaim(
      new Request("https://celld.dev/api/instances/claims/token", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ device_code: deviceCode }),
      }),
      {
        DB: db,
        SESSION_SECRET: "funnel-enrollment-secret",
        PROVISIONER: {
          fetch: () =>
            Promise.resolve(Response.json({
              handoff_id: provisioningOperationId(
                "fleet-enrollment",
                "installation-enrollment",
              ),
              bucket: "bucket-enrollment",
              endpoint: "https://r2.example",
              region: "auto",
              credential_id: "credential-enrollment",
              access_key_id: "access-enrollment",
              secret_access_key: "secret-enrollment",
            })),
        },
      } as unknown as Env,
      { waitUntil: (task) => tasks.push(task) },
    );
    assert.equal(response.status, 200);
    await Promise.all(tasks);

    const event = await db.prepare(
      `SELECT stage, subject_kind, subject_id, fleet_id, installation_id, source
         FROM product_funnel_events`,
    ).first<Record<string, unknown>>();
    assert.deepEqual(event, {
      stage: "enrollment",
      subject_kind: "installation",
      subject_id: "installation-enrollment",
      fleet_id: "fleet-enrollment",
      installation_id: "installation-enrollment",
      source: "instance_claim_consumed",
    });
  } finally {
    await miniflare.dispose();
  }
});

Deno.test("funnel storage failure is observable but advisory", async () => {
  const errors: string[] = [];
  const original = console.error;
  console.error = (value: unknown) => errors.push(String(value));
  try {
    const result = await recordProductFunnelStage(
      {
        prepare() {
          throw new Error("D1 unavailable");
        },
      } as unknown as D1Database,
      {
        stage: "first_deploy",
        fleetId: "fleet-funnel",
        source: "deployment_queued",
        sourceEventId: "deployment-one",
        occurredAt: 100,
      },
    );
    assert.equal(result, "failed");
    assert.equal(errors.length, 1);
    assert.match(errors[0], /product_funnel_stage_record_failed/);
    assert.match(errors[0], /D1 unavailable/);
  } finally {
    console.error = original;
  }
});

async function databaseWithFunnel(): Promise<Miniflare> {
  const miniflare = await emptyDatabase();
  const db = await miniflare.getD1Database("DB");
  await applyMigrations(db, [
    "0001_auth.sql",
    "0002_fleets.sql",
    "0003_deployments.sql",
    "0010_r2_usage_alerts.sql",
  ]);
  await db.prepare(
    `INSERT INTO users (
       id, google_sub, email, email_verified, created_at, updated_at
     ) VALUES ('user-funnel', 'google-funnel', 'funnel@example.com', 1, 1, 1)`,
  ).run();
  await db.prepare(
    `INSERT INTO fleets (id, owner_user_id, name, created_at)
     VALUES ('fleet-funnel', 'user-funnel', 'Funnel fleet', 1)`,
  ).run();
  await applyMigrations(db, ["0015_product_funnel.sql", "0016_byo_storage.sql"]);
  return miniflare;
}

function emptyDatabase(): Promise<Miniflare> {
  return Promise.resolve(
    new Miniflare({
      compatibilityDate: "2026-07-24",
      modules: true,
      script: "export default { fetch() { return new Response('ok'); } }",
      d1Databases: { DB: `funnel-test-${crypto.randomUUID()}` },
    }),
  );
}

async function applyMigrations(db: D1Database, migrations: string[]): Promise<void> {
  for (const migration of migrations) {
    const sql = await Deno.readTextFile(
      new URL(`../migrations/${migration}`, import.meta.url),
    );
    for (const statement of sql.split(";").map((value) => value.trim()).filter(Boolean)) {
      await db.prepare(statement).run();
    }
  }
}

async function seedHistoricalFacts(db: D1Database): Promise<void> {
  await db.batch([
    db.prepare(
      `INSERT INTO users (
         id, google_sub, email, email_verified, created_at, updated_at
       ) VALUES ('user-funnel', 'google-funnel', 'funnel@example.com', 1, 1, 1)`,
    ),
    db.prepare(
      `INSERT INTO fleets (id, owner_user_id, name, created_at)
       VALUES ('fleet-funnel', 'user-funnel', 'Funnel fleet', 10)`,
    ),
    db.prepare(
      `INSERT INTO environments (id, fleet_id, slug, created_at)
       VALUES ('environment-funnel', 'fleet-funnel', 'prod', 10)`,
    ),
    db.prepare(
      `INSERT INTO instance_claims (
         id, device_code_hash, browser_code_hash, instance_id,
         requested_environment, status, fleet_id, environment_id,
         created_at, expires_at, approved_at, consumed_at
       ) VALUES (
         'claim-funnel', 'device-funnel', 'browser-funnel',
         'installation-funnel', 'prod', 'consumed', 'fleet-funnel',
         'environment-funnel', 20, 1000, 30, 40
       )`,
    ),
    db.prepare(
      `INSERT INTO instances (
         id, fleet_id, environment_id, token_hash, created_at,
         connected_at, last_seen_at
       ) VALUES (
         'installation-funnel', 'fleet-funnel', 'environment-funnel',
         'token-funnel', 30, 40, 40
       )`,
    ),
    db.prepare(
      `INSERT INTO deployments (
         id, environment_id, created_by_user_id, script_name, version,
         status, manifest_json, pointer_json, wrangler_metadata_json, created_at
       ) VALUES (
         'deployment-funnel', 'environment-funnel', 'user-funnel',
         'hello', 'v1', 'deployed', '{}', '{}', '{}', 50
       )`,
    ),
    db.prepare(
      `INSERT INTO r2_usage_alerts (
         id, fleet_id, window_start, kind, observed_value, threshold,
         first_observed_at, last_observed_at
       ) VALUES (
         'alert-funnel', 'fleet-funnel', 50, 'class_a_hourly',
         11, 10, 60, 60
       )`,
    ),
  ]);
}
