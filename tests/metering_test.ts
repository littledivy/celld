import assert from "node:assert/strict";
import {
  classifyR2Operation,
  closedHourlyWindows,
  configuredUsageAlertPolicy,
  fetchR2AnalyticsWindow,
  ingestRecentR2Usage,
  meteringSchedule,
  readFleetUsageSummary,
  recordUsageAlerts,
  replaceUsageWindow,
  summarizeUsage,
  usageAlerts,
} from "../control-plane/metering.ts";

class FakeStatement {
  values: unknown[] = [];

  constructor(readonly db: FakeDb, readonly sql: string) {}

  bind(...values: unknown[]): FakeStatement {
    this.values = values;
    return this;
  }

  all<T>(): Promise<D1Result<T>> {
    if (!this.sql.includes("FROM fleets")) {
      throw new Error(`unexpected all(): ${this.sql}`);
    }
    return Promise.resolve({
      success: true,
      results: this.db.fleets as T[],
      meta: {},
    } as D1Result<T>);
  }

  first<T>(): Promise<T | null> {
    if (!this.sql.includes("FROM r2_metering_state")) {
      throw new Error(`unexpected first(): ${this.sql}`);
    }
    return Promise.resolve(
      this.db.cursor === null ? null : { next_window_start: this.db.cursor } as T,
    );
  }

  run(): Promise<D1Result> {
    if (this.sql.includes("INTO r2_metering_state")) {
      this.db.cursorWrites.push(this);
      const next = this.values[0] as number;
      this.db.cursor = Math.max(this.db.cursor ?? 0, next);
    } else {
      this.db.runs.push(this);
    }
    return Promise.resolve({
      success: true,
      results: [],
      meta: {},
    } as unknown as D1Result);
  }
}

class FakeDb {
  readonly runs: FakeStatement[] = [];
  readonly batches: FakeStatement[][] = [];
  readonly cursorWrites: FakeStatement[] = [];

  constructor(
    readonly fleets: Array<{ id: string; bucket_name: string }> = [],
    public cursor: number | null = null,
  ) {}

  prepare(sql: string): FakeStatement {
    return new FakeStatement(this, sql);
  }

  batch(statements: FakeStatement[]): Promise<D1Result[]> {
    this.batches.push(statements);
    return Promise.resolve([]);
  }
}

class UsageStatement {
  values: unknown[] = [];

  constructor(readonly db: UsageDb, readonly sql: string) {}

  bind(...values: unknown[]): UsageStatement {
    this.values = values;
    this.db.statements.push(this);
    return this;
  }

  first<T>(): Promise<T | null> {
    return Promise.resolve(
      (this.sql.includes("SUM(class_a_operations)") ? this.db.operations : this.db.latest) as
        | T
        | null,
    );
  }
}

class UsageDb {
  readonly statements: UsageStatement[] = [];

  constructor(
    readonly operations: Record<string, number | null>,
    readonly latest: Record<string, number> | null,
  ) {}

  prepare(sql: string): UsageStatement {
    return new UsageStatement(this, sql);
  }
}

Deno.test("R2 operation classes follow the provider rate-card categories", () => {
  assert.equal(classifyR2Operation("PutObject"), "class_a");
  assert.equal(classifyR2Operation("ListObjects"), "class_a");
  assert.equal(classifyR2Operation("GetObject"), "class_b");
  assert.equal(classifyR2Operation("HeadObject"), "class_b");
  assert.equal(classifyR2Operation("DeleteObject"), "free");
  assert.equal(classifyR2Operation("FutureNewOperation"), "unclassified");
});

Deno.test("beta usage alerts are deterministic, strict, and replay-safe", async () => {
  const policy = configuredUsageAlertPolicy({
    R2_BETA_ALERT_CLASS_A_PER_HOUR: "10",
    R2_BETA_ALERT_CLASS_B_PER_HOUR: "20",
    R2_BETA_ALERT_STORED_BYTES: "30",
  });
  assert.deepEqual(policy, {
    classAPerHour: 10,
    classBPerHour: 20,
    storedBytes: 30,
  });
  const usage = {
    fleetId: "fleet-alert",
    windowStart: 1_000,
    windowEnd: 2_000,
    classAOperations: 11,
    classBOperations: 20,
    freeOperations: 0,
    unclassifiedOperations: 1,
    payloadBytes: 30,
    metadataBytes: 1,
    objectCount: 1,
    uploadCount: 0,
    actions: [],
  };
  const alerts = usageAlerts(usage, policy!);
  assert.deepEqual(
    alerts.map((alert) => [alert.kind, alert.observedValue, alert.threshold]),
    [
      ["class_a_hourly", 11, 10],
      ["stored_bytes", 31, 30],
      ["unclassified", 1, 0],
    ],
  );
  const db = new FakeDb();
  await recordUsageAlerts(db as unknown as D1Database, alerts, 3_000);
  await recordUsageAlerts(db as unknown as D1Database, alerts, 4_000);
  assert.equal(db.batches.length, 2);
  for (const batch of db.batches) {
    assert.equal(batch.length, 3);
    assert.match(batch[0].sql, /ON CONFLICT\(id\) DO UPDATE/);
    assert.match(batch[0].sql, /MAX\(r2_usage_alerts\.observed_value/);
  }
  assert.equal(db.runs.length, 2);
  for (const funnel of db.runs) {
    assert.match(funnel.sql, /INSERT OR IGNORE INTO product_funnel_events/);
    assert.deepEqual(funnel.values.slice(1, 6), [
      "allowance_pressure",
      "fleet",
      "fleet-alert",
      "fleet-alert",
      null,
    ]);
  }
  assert.throws(
    () =>
      configuredUsageAlertPolicy({
        R2_BETA_ALERT_CLASS_A_PER_HOUR: "10",
      }),
    /every threshold/,
  );
});

Deno.test("customer usage summary separates operation classes from latest storage", async () => {
  const now = Date.UTC(2026, 6, 24, 18);
  const db = new UsageDb(
    {
      class_a_operations: 12,
      class_b_operations: 34,
      free_operations: 5,
      unclassified_operations: 1,
      latest_window_end: now - 60 * 60 * 1_000,
    },
    {
      payload_bytes: 1_024,
      metadata_bytes: 64,
      object_count: 9,
      upload_count: 2,
      observed_at: now - 30 * 60 * 1_000,
    },
  );
  const summary = await readFleetUsageSummary(
    db as unknown as D1Database,
    "fleet-usage",
    now,
  );
  assert.deepEqual(summary, {
    periodStart: now - 30 * 24 * 60 * 60 * 1_000,
    periodEnd: now - 60 * 60 * 1_000,
    latestObservedAt: now - 30 * 60 * 1_000,
    classAOperations: 12,
    classBOperations: 34,
    freeOperations: 5,
    unclassifiedOperations: 1,
    payloadBytes: 1_024,
    metadataBytes: 64,
    objectCount: 9,
    uploadCount: 2,
  });
  assert.deepEqual(db.statements[0].values, [
    "fleet-usage",
    now - 30 * 24 * 60 * 60 * 1_000,
  ]);
  assert.deepEqual(db.statements[1].values, ["fleet-usage"]);
  assert.match(db.statements[0].sql, /window_start >= \?/);
  assert.match(db.statements[1].sql, /ORDER BY window_end DESC/);
});

Deno.test("customer usage waits for a complete provider window", async () => {
  const db = new UsageDb(
    {
      class_a_operations: 0,
      class_b_operations: 0,
      free_operations: 0,
      unclassified_operations: 0,
      latest_window_end: null,
    },
    null,
  );
  assert.equal(
    await readFleetUsageSummary(db as unknown as D1Database, "fleet-empty", 10),
    null,
  );
});

Deno.test("metering retries fixed closed windows instead of moving intervals", () => {
  const windows = closedHourlyWindows(Date.UTC(2026, 6, 24, 15, 42), 3);
  assert.deepEqual(windows, [
    [Date.UTC(2026, 6, 24, 12), Date.UTC(2026, 6, 24, 13)],
    [Date.UTC(2026, 6, 24, 13), Date.UTC(2026, 6, 24, 14)],
    [Date.UTC(2026, 6, 24, 14), Date.UTC(2026, 6, 24, 15)],
  ]);
});

Deno.test("metering preserves an old cursor while replaying recent provider data", () => {
  const cursor = Date.UTC(2026, 6, 22, 0);
  const schedule = meteringSchedule(
    Date.UTC(2026, 6, 24, 15, 42),
    2,
    cursor,
  );
  assert.equal(schedule.cursorStart, cursor);
  assert.equal(schedule.latestClosedWindowEnd, Date.UTC(2026, 6, 24, 15));
  assert.equal(schedule.windows.length, 14);
  assert.deepEqual(schedule.windows.slice(0, 2), [
    [Date.UTC(2026, 6, 22, 0), Date.UTC(2026, 6, 22, 1)],
    [Date.UTC(2026, 6, 22, 1), Date.UTC(2026, 6, 22, 2)],
  ]);
  assert.deepEqual(schedule.windows.slice(-2), [
    [Date.UTC(2026, 6, 24, 13), Date.UTC(2026, 6, 24, 14)],
    [Date.UTC(2026, 6, 24, 14), Date.UTC(2026, 6, 24, 15)],
  ]);
});

Deno.test("usage summaries preserve raw actions and expose unknown operations", () => {
  const usage = summarizeUsage(
    new Map([
      ["fleet-a", "cells-a"],
      ["fleet-b", "cells-b"],
    ]),
    {
      actions: [
        {
          bucketName: "cells-a",
          actionType: "PutObject",
          actionStatus: "success",
          requests: 7,
        },
        {
          bucketName: "cells-a",
          actionType: "GetObject",
          actionStatus: "userError",
          requests: 3,
        },
        {
          bucketName: "cells-a",
          actionType: "SomethingNew",
          actionStatus: "success",
          requests: 2,
        },
        {
          bucketName: "unmanaged-bucket",
          actionType: "PutObject",
          actionStatus: "success",
          requests: 999,
        },
      ],
      storage: [
        {
          bucketName: "cells-a",
          payloadBytes: 100,
          metadataBytes: 10,
          objectCount: 4,
          uploadCount: 1,
        },
        {
          bucketName: "cells-a",
          payloadBytes: 120,
          metadataBytes: 9,
          objectCount: 3,
          uploadCount: 0,
        },
      ],
    },
    1_000,
    2_000,
  );

  assert.deepEqual(usage[0], {
    fleetId: "fleet-a",
    windowStart: 1_000,
    windowEnd: 2_000,
    classAOperations: 7,
    classBOperations: 3,
    freeOperations: 0,
    unclassifiedOperations: 2,
    payloadBytes: 120,
    metadataBytes: 10,
    objectCount: 4,
    uploadCount: 1,
    actions: [
      {
        bucketName: "cells-a",
        actionType: "PutObject",
        actionStatus: "success",
        requests: 7,
      },
      {
        bucketName: "cells-a",
        actionType: "GetObject",
        actionStatus: "userError",
        requests: 3,
      },
      {
        bucketName: "cells-a",
        actionType: "SomethingNew",
        actionStatus: "success",
        requests: 2,
      },
    ],
  });
  assert.equal(usage[1].fleetId, "fleet-b");
  assert.equal(usage[1].classAOperations, 0);
});

Deno.test("usage summaries reject ambiguous bucket attribution", () => {
  assert.throws(
    () =>
      summarizeUsage(
        new Map([
          ["fleet-a", "same-bucket"],
          ["fleet-b", "same-bucket"],
        ]),
        { actions: [], storage: [] },
        1_000,
        2_000,
      ),
    /assigned to multiple fleets/,
  );
});

Deno.test("R2 analytics query is account-wide, bounded, and decoded strictly", async () => {
  let request: Request | undefined;
  const result = await fetchR2AnalyticsWindow(
    "0123456789abcdef0123456789abcdef",
    "analytics-secret",
    Date.UTC(2026, 6, 24, 12),
    Date.UTC(2026, 6, 24, 13),
    (input, init) => {
      request = new Request(input, init);
      return Promise.resolve(Response.json({
        data: {
          viewer: {
            accounts: [{
              operations: [{
                sum: { requests: 11 },
                dimensions: {
                  bucketName: "cells-a",
                  actionType: "PutObject",
                  actionStatus: "success",
                },
              }],
              storage: [{
                max: {
                  objectCount: 2,
                  uploadCount: 0,
                  payloadSize: 42,
                  metadataSize: 4,
                },
                dimensions: { bucketName: "cells-a" },
              }],
            }],
          },
        },
      }));
    },
  );

  assert.equal(request?.url, "https://api.cloudflare.com/client/v4/graphql");
  assert.equal(request?.headers.get("Authorization"), "Bearer analytics-secret");
  const body = JSON.parse(await request!.clone().text());
  assert.match(body.query, /r2OperationsAdaptiveGroups/);
  assert.match(body.query, /r2StorageAdaptiveGroups/);
  assert.doesNotMatch(body.query, /bucketName:\s*\$/);
  assert.deepEqual(body.variables, {
    accountTag: "0123456789abcdef0123456789abcdef",
    startDate: "2026-07-24T12:00:00.000Z",
    endDate: "2026-07-24T13:00:00.000Z",
  });
  assert.equal(result.actions[0].requests, 11);
  assert.equal(result.storage[0].payloadBytes, 42);
});

Deno.test("R2 analytics rejects malformed counts instead of undercounting", async () => {
  await assert.rejects(
    () =>
      fetchR2AnalyticsWindow(
        "0123456789abcdef0123456789abcdef",
        "analytics-secret",
        0,
        1,
        () =>
          Promise.resolve(Response.json({
            data: {
              viewer: {
                accounts: [{
                  operations: [{
                    sum: { requests: -1 },
                    dimensions: {
                      bucketName: "cells-a",
                      actionType: "PutObject",
                      actionStatus: "success",
                    },
                  }],
                  storage: [],
                }],
              },
            },
          })),
      ),
    /non-negative integer/,
  );
});

Deno.test("R2 analytics refuses a possibly truncated provider window", async () => {
  const operations = Array.from({ length: 10_000 }, () => ({
    sum: { requests: 1 },
    dimensions: {
      bucketName: "cells-a",
      actionType: "PutObject",
      actionStatus: "success",
    },
  }));
  await assert.rejects(
    () =>
      fetchR2AnalyticsWindow(
        "0123456789abcdef0123456789abcdef",
        "analytics-secret",
        0,
        1,
        () =>
          Promise.resolve(Response.json({
            data: {
              viewer: {
                accounts: [{ operations, storage: [] }],
              },
            },
          })),
      ),
    /group limit/,
  );
});

Deno.test("usage window writes replace both totals and raw actions on replay", async () => {
  const fake = new FakeDb();
  const db = fake as unknown as D1Database;
  const usage = summarizeUsage(
    new Map([["fleet-a", "cells-a"]]),
    {
      actions: [{
        bucketName: "cells-a",
        actionType: "PutObject",
        actionStatus: "success",
        requests: 4,
      }],
      storage: [],
    },
    1_000,
    2_000,
  )[0];

  await replaceUsageWindow(db, usage, 3_000);
  await replaceUsageWindow(db, usage, 4_000);

  assert.equal(fake.batches.length, 2);
  for (const batch of fake.batches) {
    assert.equal(batch.length, 3);
    assert.match(batch[0].sql, /ON CONFLICT\(fleet_id, window_start\) DO UPDATE/);
    assert.match(batch[1].sql, /DELETE FROM r2_usage_actions/);
    assert.match(batch[2].sql, /INSERT INTO r2_usage_actions/);
  }
  assert.deepEqual(
    fake.batches[0][0].values.slice(0, 11),
    fake.batches[1][0].values.slice(0, 11),
  );
  assert.equal(fake.batches[0][0].values.at(-1), 3_000);
  assert.equal(fake.batches[1][0].values.at(-1), 4_000);
});

Deno.test("scheduled metering replays closed windows for every managed fleet", async () => {
  const db = new FakeDb([
    { id: "fleet-a", bucket_name: "cells-a" },
    { id: "fleet-b", bucket_name: "cells-b" },
  ]);
  const requests: Array<Record<string, unknown>> = [];
  const fetchImpl: typeof fetch = (_input, init) => {
    requests.push(JSON.parse(String(init?.body)));
    return Promise.resolve(Response.json({
      data: {
        viewer: {
          accounts: [{
            operations: [{
              sum: { requests: 5 },
              dimensions: {
                bucketName: "cells-a",
                actionType: "PutObject",
                actionStatus: "success",
              },
            }],
            storage: [{
              max: {
                objectCount: 2,
                uploadCount: 0,
                payloadSize: 42,
                metadataSize: 4,
              },
              dimensions: { bucketName: "cells-a" },
            }],
          }],
        },
      },
    }));
  };
  const env = {
    DB: db as unknown as D1Database,
    R2_ANALYTICS_LOOKBACK_HOURS: "2",
    CLOUDFLARE_ACCOUNT_ID: "0123456789abcdef0123456789abcdef",
    CLOUDFLARE_ANALYTICS_TOKEN: "analytics-secret",
  } as unknown as Env;

  await ingestRecentR2Usage(
    env,
    Date.UTC(2026, 6, 24, 15, 42),
    fetchImpl,
  );

  assert.equal(requests.length, 2);
  assert.deepEqual(
    requests.map((request) => (request.variables as Record<string, unknown>).startDate),
    ["2026-07-24T13:00:00.000Z", "2026-07-24T14:00:00.000Z"],
  );
  assert.equal(db.batches.length, 4);
  assert.deepEqual(
    db.batches.map((batch) => batch[0].values[0]),
    ["fleet-a", "fleet-b", "fleet-a", "fleet-b"],
  );
  assert.equal(db.runs.length, 2);
  assert.match(db.runs[0].sql, /INSERT INTO r2_metering_runs/);
  assert.match(db.runs[1].sql, /UPDATE r2_metering_runs/);
  assert.equal(db.runs[1].values[2], "succeeded");
  assert.equal(db.cursor, Date.UTC(2026, 6, 24, 15));
  assert.equal(db.cursorWrites.length, 1);
  assert.match(
    db.cursorWrites[0].sql,
    /next_window_start = MAX\(/,
    "overlapping cron runs must never regress the durable cursor",
  );
});

Deno.test("scheduled metering advances a long-lived cursor in bounded batches", async () => {
  const cursor = Date.UTC(2026, 6, 22, 0);
  const db = new FakeDb(
    [{ id: "fleet-a", bucket_name: "cells-a" }],
    cursor,
  );
  const starts: string[] = [];
  const fetchImpl: typeof fetch = (_input, init) => {
    const body = JSON.parse(String(init?.body));
    starts.push(body.variables.startDate);
    return Promise.resolve(Response.json({
      data: {
        viewer: {
          accounts: [{ operations: [], storage: [] }],
        },
      },
    }));
  };
  const env = {
    DB: db as unknown as D1Database,
    R2_ANALYTICS_LOOKBACK_HOURS: "2",
    CLOUDFLARE_ACCOUNT_ID: "0123456789abcdef0123456789abcdef",
    CLOUDFLARE_ANALYTICS_TOKEN: "analytics-secret",
  } as unknown as Env;
  const now = Date.UTC(2026, 6, 24, 15, 42);

  await ingestRecentR2Usage(env, now, fetchImpl);
  assert.equal(starts.length, 14);
  assert.equal(starts[0], "2026-07-22T00:00:00.000Z");
  assert.equal(starts.at(-1), "2026-07-24T14:00:00.000Z");
  assert.equal(
    db.cursor,
    Date.UTC(2026, 6, 22, 12),
    "recent replay must not skip the historical gap",
  );

  starts.length = 0;
  await ingestRecentR2Usage(env, now, fetchImpl);
  assert.equal(starts[0], "2026-07-22T12:00:00.000Z");
  assert.equal(db.cursor, Date.UTC(2026, 6, 23, 0));
});

Deno.test("scheduled metering records partial windows and fails the cron visibly", async () => {
  const db = new FakeDb([{ id: "fleet-a", bucket_name: "cells-a" }]);
  let request = 0;
  const fetchImpl: typeof fetch = () => {
    request++;
    if (request === 1) {
      return Promise.resolve(new Response("provider unavailable", { status: 503 }));
    }
    return Promise.resolve(Response.json({
      data: {
        viewer: {
          accounts: [{ operations: [], storage: [] }],
        },
      },
    }));
  };
  const env = {
    DB: db as unknown as D1Database,
    R2_ANALYTICS_LOOKBACK_HOURS: "2",
    CLOUDFLARE_ACCOUNT_ID: "0123456789abcdef0123456789abcdef",
    CLOUDFLARE_ANALYTICS_TOKEN: "analytics-secret",
  } as unknown as Env;

  await assert.rejects(
    () =>
      ingestRecentR2Usage(
        env,
        Date.UTC(2026, 6, 24, 15, 42),
        fetchImpl,
      ),
    /1 of 2 R2 analytics windows failed/,
  );
  assert.equal(db.batches.length, 1);
  assert.equal(db.runs.at(-1)?.values[2], "partial");
  assert.match(String(db.runs.at(-1)?.values[3]), /HTTP 503/);
  assert.equal(
    db.cursor,
    Date.UTC(2026, 6, 24, 13),
    "a failed oldest window must pin the durable cursor",
  );
});
