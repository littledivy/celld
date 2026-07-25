/// <reference path="../worker-configuration.d.ts" />

import { recordProductFunnelStage } from "./funnel.ts";

const GRAPHQL_URL = "https://api.cloudflare.com/client/v4/graphql";
const HOUR_MS = 60 * 60 * 1000;
const DEFAULT_LOOKBACK_HOURS = 12;
const MAX_LOOKBACK_HOURS = 24;
const MAX_BACKFILL_HOURS_PER_RUN = 12;
const GRAPHQL_GROUP_LIMIT = 10_000;
const CUSTOMER_USAGE_WINDOW_MS = 30 * 24 * HOUR_MS;

const CLASS_A = new Set([
  "listbuckets",
  "putbucket",
  "listobjects",
  "putobject",
  "copyobject",
  "completemultipartupload",
  "createmultipartupload",
  "lifecyclestoragetiertransition",
  "listmultipartuploads",
  "uploadpart",
  "uploadpartcopy",
  "listparts",
  "putbucketencryption",
  "putbucketcors",
  "putbucketlifecycleconfiguration",
]);

const CLASS_B = new Set([
  "headbucket",
  "headobject",
  "getobject",
  "usagesummary",
  "getbucketencryption",
  "getbucketlocation",
  "getbucketcors",
  "getbucketlifecycleconfiguration",
]);

const FREE = new Set([
  "deleteobject",
  "deletebucket",
  "abortmultipartupload",
]);

const ANALYTICS_QUERY = `query CellsR2Usage(
  $accountTag: string!
  $startDate: Time!
  $endDate: Time!
) {
  viewer {
    accounts(filter: { accountTag: $accountTag }) {
      operations: r2OperationsAdaptiveGroups(
        limit: ${GRAPHQL_GROUP_LIMIT}
        filter: {
          datetime_geq: $startDate
          datetime_lt: $endDate
        }
      ) {
        sum { requests }
        dimensions { bucketName actionType actionStatus }
      }
      storage: r2StorageAdaptiveGroups(
        limit: ${GRAPHQL_GROUP_LIMIT}
        filter: {
          datetime_geq: $startDate
          datetime_lt: $endDate
        }
      ) {
        max { objectCount uploadCount payloadSize metadataSize }
        dimensions { bucketName }
      }
    }
  }
}`;

export type OperationClass = "class_a" | "class_b" | "free" | "unclassified";

export interface AnalyticsAction {
  bucketName: string;
  actionType: string;
  actionStatus: string;
  requests: number;
}

export interface AnalyticsStorage {
  bucketName: string;
  payloadBytes: number;
  metadataBytes: number;
  objectCount: number;
  uploadCount: number;
}

export interface AnalyticsWindow {
  actions: AnalyticsAction[];
  storage: AnalyticsStorage[];
}

export interface FleetUsageWindow {
  fleetId: string;
  windowStart: number;
  windowEnd: number;
  classAOperations: number;
  classBOperations: number;
  freeOperations: number;
  unclassifiedOperations: number;
  payloadBytes: number;
  metadataBytes: number;
  objectCount: number;
  uploadCount: number;
  actions: AnalyticsAction[];
}

export interface FleetUsageSummary {
  periodStart: number;
  periodEnd: number;
  latestObservedAt: number;
  classAOperations: number;
  classBOperations: number;
  freeOperations: number;
  unclassifiedOperations: number;
  payloadBytes: number;
  metadataBytes: number;
  objectCount: number;
  uploadCount: number;
}

export interface UsageAlertPolicy {
  classAPerHour: number;
  classBPerHour: number;
  storedBytes: number;
}

export interface UsageAlertConfiguration {
  R2_BETA_ALERT_CLASS_A_PER_HOUR?: string;
  R2_BETA_ALERT_CLASS_B_PER_HOUR?: string;
  R2_BETA_ALERT_STORED_BYTES?: string;
}

export type UsageAlertKind =
  | "class_a_hourly"
  | "class_b_hourly"
  | "stored_bytes"
  | "unclassified";

export interface UsageAlert {
  id: string;
  fleetId: string;
  windowStart: number;
  kind: UsageAlertKind;
  observedValue: number;
  threshold: number;
}

interface FleetBucketRow {
  id: string;
  bucket_name: string;
}

interface MeteringCursorRow {
  next_window_start: number;
}

export interface MeteringSchedule {
  windows: Array<[number, number]>;
  cursorStart: number;
  latestClosedWindowEnd: number;
}

interface GraphqlResponse {
  data?: {
    viewer?: {
      accounts?: Array<{
        operations?: unknown;
        storage?: unknown;
      }>;
    };
  };
  errors?: unknown;
}

export function classifyR2Operation(actionType: string): OperationClass {
  const normalized = actionType.toLowerCase().replaceAll(/[^a-z0-9]/g, "");
  if (CLASS_A.has(normalized)) return "class_a";
  if (CLASS_B.has(normalized)) return "class_b";
  if (FREE.has(normalized)) return "free";
  return "unclassified";
}

export function configuredUsageAlertPolicy(
  env: UsageAlertConfiguration,
): UsageAlertPolicy | null {
  const values = [
    env.R2_BETA_ALERT_CLASS_A_PER_HOUR,
    env.R2_BETA_ALERT_CLASS_B_PER_HOUR,
    env.R2_BETA_ALERT_STORED_BYTES,
  ];
  if (values.every((value) => value === undefined)) return null;
  if (values.some((value) => value === undefined)) {
    throw new Error("R2 beta alert policy must configure every threshold");
  }
  return {
    classAPerHour: alertThreshold(values[0], "R2_BETA_ALERT_CLASS_A_PER_HOUR"),
    classBPerHour: alertThreshold(values[1], "R2_BETA_ALERT_CLASS_B_PER_HOUR"),
    storedBytes: alertThreshold(values[2], "R2_BETA_ALERT_STORED_BYTES"),
  };
}

export function usageAlerts(
  usage: FleetUsageWindow,
  policy: UsageAlertPolicy,
): UsageAlert[] {
  const candidates: Array<[UsageAlertKind, number, number]> = [
    ["class_a_hourly", usage.classAOperations, policy.classAPerHour],
    ["class_b_hourly", usage.classBOperations, policy.classBPerHour],
    ["stored_bytes", usage.payloadBytes + usage.metadataBytes, policy.storedBytes],
    ["unclassified", usage.unclassifiedOperations, 0],
  ];
  return candidates
    .filter(([, observedValue, threshold]) => observedValue > threshold)
    .map(([kind, observedValue, threshold]) => ({
      id: `${usage.fleetId}:${usage.windowStart}:${kind}`,
      fleetId: usage.fleetId,
      windowStart: usage.windowStart,
      kind,
      observedValue,
      threshold,
    }));
}

export async function recordUsageAlerts(
  db: D1Database,
  alerts: UsageAlert[],
  observedAt: number,
): Promise<void> {
  if (alerts.length === 0) return;
  await db.batch(
    alerts.map((alert) =>
      db.prepare(
        `INSERT INTO r2_usage_alerts (
           id, fleet_id, window_start, kind, observed_value, threshold,
           status, first_observed_at, last_observed_at
         ) VALUES (?, ?, ?, ?, ?, ?, 'open', ?, ?)
         ON CONFLICT(id) DO UPDATE SET
           observed_value = MAX(r2_usage_alerts.observed_value, excluded.observed_value),
           threshold = excluded.threshold,
           last_observed_at = excluded.last_observed_at`,
      ).bind(
        alert.id,
        alert.fleetId,
        alert.windowStart,
        alert.kind,
        alert.observedValue,
        alert.threshold,
        observedAt,
        observedAt,
      )
    ),
  );
  const firstAlertByFleet = new Map<string, UsageAlert>();
  for (const alert of alerts.filter((candidate) => candidate.kind !== "unclassified")) {
    if (!firstAlertByFleet.has(alert.fleetId)) {
      firstAlertByFleet.set(alert.fleetId, alert);
    }
  }
  await Promise.all(
    [...firstAlertByFleet.values()].map((alert) =>
      recordProductFunnelStage(db, {
        stage: "allowance_pressure",
        fleetId: alert.fleetId,
        source: "r2_usage_alert",
        sourceEventId: alert.id,
        occurredAt: observedAt,
      })
    ),
  );
}

export async function readFleetUsageSummary(
  db: D1Database,
  fleetId: string,
  now = Date.now(),
): Promise<FleetUsageSummary | null> {
  const periodStart = now - CUSTOMER_USAGE_WINDOW_MS;
  const [operations, latest] = await Promise.all([
    db.prepare(
      `SELECT
         COALESCE(SUM(class_a_operations), 0) AS class_a_operations,
         COALESCE(SUM(class_b_operations), 0) AS class_b_operations,
         COALESCE(SUM(free_operations), 0) AS free_operations,
         COALESCE(SUM(unclassified_operations), 0) AS unclassified_operations,
         MAX(window_end) AS latest_window_end
       FROM r2_usage_windows
       WHERE fleet_id = ? AND window_start >= ?`,
    ).bind(fleetId, periodStart).first<{
      class_a_operations: number;
      class_b_operations: number;
      free_operations: number;
      unclassified_operations: number;
      latest_window_end: number | null;
    }>(),
    db.prepare(
      `SELECT payload_bytes, metadata_bytes, object_count, upload_count, observed_at
       FROM r2_usage_windows
       WHERE fleet_id = ?
       ORDER BY window_end DESC
       LIMIT 1`,
    ).bind(fleetId).first<{
      payload_bytes: number;
      metadata_bytes: number;
      object_count: number;
      upload_count: number;
      observed_at: number;
    }>(),
  ]);
  if (!operations || operations.latest_window_end === null || !latest) return null;
  return {
    periodStart,
    periodEnd: usageCount(operations.latest_window_end, "latest_window_end"),
    latestObservedAt: usageCount(latest.observed_at, "observed_at"),
    classAOperations: usageCount(operations.class_a_operations, "class_a_operations"),
    classBOperations: usageCount(operations.class_b_operations, "class_b_operations"),
    freeOperations: usageCount(operations.free_operations, "free_operations"),
    unclassifiedOperations: usageCount(
      operations.unclassified_operations,
      "unclassified_operations",
    ),
    payloadBytes: usageCount(latest.payload_bytes, "payload_bytes"),
    metadataBytes: usageCount(latest.metadata_bytes, "metadata_bytes"),
    objectCount: usageCount(latest.object_count, "object_count"),
    uploadCount: usageCount(latest.upload_count, "upload_count"),
  };
}

function usageCount(value: number, field: string): number {
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new Error(`R2 usage ${field} is invalid`);
  }
  return value;
}

export function closedHourlyWindows(now: number, lookbackHours: number): Array<[number, number]> {
  if (
    !Number.isSafeInteger(now) ||
    !Number.isSafeInteger(lookbackHours) ||
    lookbackHours < 1 ||
    lookbackHours > MAX_LOOKBACK_HOURS
  ) {
    throw new Error(`lookback hours must be between 1 and ${MAX_LOOKBACK_HOURS}`);
  }
  const lastEnd = Math.floor(now / HOUR_MS) * HOUR_MS;
  return Array.from({ length: lookbackHours }, (_, index) => {
    const end = lastEnd - (lookbackHours - index - 1) * HOUR_MS;
    return [end - HOUR_MS, end];
  });
}

export function meteringSchedule(
  now: number,
  lookbackHours: number,
  nextWindowStart?: number,
): MeteringSchedule {
  const recent = closedHourlyWindows(now, lookbackHours);
  const latestClosedWindowEnd = recent.at(-1)![1];
  const cursorStart = nextWindowStart ?? recent[0][0];
  if (
    !Number.isSafeInteger(cursorStart) ||
    cursorStart < 0 ||
    cursorStart % HOUR_MS !== 0 ||
    cursorStart > latestClosedWindowEnd
  ) {
    throw new Error("R2 metering cursor is invalid");
  }

  const byStart = new Map<number, [number, number]>();
  const backlogEnd = Math.min(
    latestClosedWindowEnd,
    cursorStart + MAX_BACKFILL_HOURS_PER_RUN * HOUR_MS,
  );
  for (let start = cursorStart; start < backlogEnd; start += HOUR_MS) {
    byStart.set(start, [start, start + HOUR_MS]);
  }
  for (const window of recent) byStart.set(window[0], window);
  return {
    windows: [...byStart.values()].sort((left, right) => left[0] - right[0]),
    cursorStart,
    latestClosedWindowEnd,
  };
}

export function summarizeUsage(
  fleetBuckets: Map<string, string>,
  analytics: AnalyticsWindow,
  windowStart: number,
  windowEnd: number,
): FleetUsageWindow[] {
  const bucketToFleet = new Map<string, string>();
  for (const [fleetId, bucketName] of fleetBuckets) {
    if (bucketToFleet.has(bucketName)) {
      throw new Error(`R2 bucket ${bucketName} is assigned to multiple fleets`);
    }
    bucketToFleet.set(bucketName, fleetId);
  }
  const byFleet = new Map<string, FleetUsageWindow>();
  for (const [fleetId] of fleetBuckets) {
    byFleet.set(fleetId, {
      fleetId,
      windowStart,
      windowEnd,
      classAOperations: 0,
      classBOperations: 0,
      freeOperations: 0,
      unclassifiedOperations: 0,
      payloadBytes: 0,
      metadataBytes: 0,
      objectCount: 0,
      uploadCount: 0,
      actions: [],
    });
  }

  for (const action of analytics.actions) {
    const fleetId = bucketToFleet.get(action.bucketName);
    if (!fleetId) continue;
    const usage = byFleet.get(fleetId)!;
    usage.actions.push(action);
    switch (classifyR2Operation(action.actionType)) {
      case "class_a":
        usage.classAOperations += action.requests;
        break;
      case "class_b":
        usage.classBOperations += action.requests;
        break;
      case "free":
        usage.freeOperations += action.requests;
        break;
      case "unclassified":
        usage.unclassifiedOperations += action.requests;
        break;
    }
  }

  for (const storage of analytics.storage) {
    const fleetId = bucketToFleet.get(storage.bucketName);
    if (!fleetId) continue;
    const usage = byFleet.get(fleetId)!;
    usage.payloadBytes = Math.max(usage.payloadBytes, storage.payloadBytes);
    usage.metadataBytes = Math.max(usage.metadataBytes, storage.metadataBytes);
    usage.objectCount = Math.max(usage.objectCount, storage.objectCount);
    usage.uploadCount = Math.max(usage.uploadCount, storage.uploadCount);
  }

  return [...byFleet.values()];
}

export async function fetchR2AnalyticsWindow(
  accountId: string,
  token: string,
  windowStart: number,
  windowEnd: number,
  fetchImpl: typeof fetch = fetch,
): Promise<AnalyticsWindow> {
  requireAccountId(accountId);
  if (!token) throw new Error("CLOUDFLARE_ANALYTICS_TOKEN is required");
  const response = await fetchImpl(GRAPHQL_URL, {
    method: "POST",
    headers: {
      "Authorization": `Bearer ${token}`,
      "Content-Type": "application/json",
    },
    body: JSON.stringify({
      query: ANALYTICS_QUERY,
      variables: {
        accountTag: accountId,
        startDate: new Date(windowStart).toISOString(),
        endDate: new Date(windowEnd).toISOString(),
      },
    }),
  });
  if (!response.ok) {
    throw new Error(`R2 analytics returned HTTP ${response.status}`);
  }
  const body = await response.json<GraphqlResponse>();
  if (Array.isArray(body.errors) ? body.errors.length > 0 : body.errors !== undefined) {
    throw new Error("R2 analytics returned GraphQL errors");
  }
  const account = body.data?.viewer?.accounts?.[0];
  if (!account) throw new Error("R2 analytics response omitted the account");
  if (
    (Array.isArray(account.operations) && account.operations.length >= GRAPHQL_GROUP_LIMIT) ||
    (Array.isArray(account.storage) && account.storage.length >= GRAPHQL_GROUP_LIMIT)
  ) {
    throw new Error("R2 analytics reached the group limit; refusing a truncated window");
  }
  return {
    actions: decodeActions(account.operations),
    storage: decodeStorage(account.storage),
  };
}

export async function ingestRecentR2Usage(
  env: Env,
  scheduledTime = Date.now(),
  fetchImpl: typeof fetch = fetch,
): Promise<void> {
  const lookbackHours = parseLookback(env.R2_ANALYTICS_LOOKBACK_HOURS);
  const alertPolicy = configuredUsageAlertPolicy(env);
  const fleetRows = await env.DB.prepare(
    `SELECT id, bucket_name
       FROM fleets
      WHERE storage_origin = 'managed_r2'
        AND storage_status = 'ready' AND bucket_name IS NOT NULL`,
  ).all<FleetBucketRow>();
  const fleetBuckets = new Map(
    (fleetRows.results ?? []).map((row) => [row.id, row.bucket_name]),
  );
  if (fleetBuckets.size === 0) return;

  const cursor = await env.DB.prepare(
    `SELECT next_window_start
       FROM r2_metering_state
      WHERE singleton = 1`,
  ).first<MeteringCursorRow>();
  const schedule = meteringSchedule(
    scheduledTime,
    lookbackHours,
    cursor?.next_window_start,
  );
  const windows = schedule.windows;
  const runId = crypto.randomUUID();
  const startedAt = Date.now();
  await env.DB.prepare(
    `INSERT INTO r2_metering_runs (
       id, started_at, first_window_start, last_window_end,
       windows_attempted, status
     ) VALUES (?, ?, ?, ?, ?, 'running')`,
  ).bind(
    runId,
    startedAt,
    windows[0][0],
    windows.at(-1)![1],
    windows.length,
  ).run();

  let succeeded = 0;
  const successfulStarts = new Set<number>();
  const errors: string[] = [];
  for (const [windowStart, windowEnd] of windows) {
    try {
      const analytics = await fetchR2AnalyticsWindow(
        env.CLOUDFLARE_ACCOUNT_ID,
        env.CLOUDFLARE_ANALYTICS_TOKEN,
        windowStart,
        windowEnd,
        fetchImpl,
      );
      const usage = summarizeUsage(fleetBuckets, analytics, windowStart, windowEnd);
      for (const fleetUsage of usage) {
        const observedAt = Date.now();
        await replaceUsageWindow(env.DB, fleetUsage, observedAt);
        if (alertPolicy) {
          await recordUsageAlerts(
            env.DB,
            usageAlerts(fleetUsage, alertPolicy),
            observedAt,
          );
        }
      }
      succeeded++;
      successfulStarts.add(windowStart);
    } catch (error) {
      errors.push(
        `${new Date(windowStart).toISOString()}: ${safeError(error)}`,
      );
    }
  }

  const status = succeeded === windows.length
    ? "succeeded"
    : succeeded === 0
    ? "failed"
    : "partial";
  await env.DB.prepare(
    `UPDATE r2_metering_runs
        SET completed_at = ?, windows_succeeded = ?, status = ?, error = ?
      WHERE id = ?`,
  ).bind(
    Date.now(),
    succeeded,
    status,
    errors.length === 0 ? null : errors.join("; ").slice(0, 1000),
    runId,
  ).run();
  let nextWindowStart = schedule.cursorStart;
  while (successfulStarts.has(nextWindowStart)) {
    nextWindowStart += HOUR_MS;
  }
  await env.DB.prepare(
    `INSERT INTO r2_metering_state (
       singleton, next_window_start, latest_closed_window_end,
       last_run_id, last_status, updated_at
     ) VALUES (1, ?, ?, ?, ?, ?)
     ON CONFLICT(singleton) DO UPDATE SET
       next_window_start = MAX(
         r2_metering_state.next_window_start,
         excluded.next_window_start
       ),
       latest_closed_window_end = MAX(
         r2_metering_state.latest_closed_window_end,
         excluded.latest_closed_window_end
       ),
       last_run_id = excluded.last_run_id,
       last_status = excluded.last_status,
       updated_at = excluded.updated_at`,
  ).bind(
    nextWindowStart,
    schedule.latestClosedWindowEnd,
    runId,
    status,
    Date.now(),
  ).run();
  if (errors.length > 0) {
    throw new Error(
      `${errors.length} of ${windows.length} R2 analytics windows failed`,
    );
  }
}

export async function replaceUsageWindow(
  db: D1Database,
  usage: FleetUsageWindow,
  observedAt: number,
): Promise<void> {
  const statements = [
    db.prepare(
      `INSERT INTO r2_usage_windows (
         fleet_id, window_start, window_end,
         class_a_operations, class_b_operations, free_operations,
         unclassified_operations, payload_bytes, metadata_bytes,
         object_count, upload_count, observed_at
       ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
       ON CONFLICT(fleet_id, window_start) DO UPDATE SET
         window_end = excluded.window_end,
         class_a_operations = excluded.class_a_operations,
         class_b_operations = excluded.class_b_operations,
         free_operations = excluded.free_operations,
         unclassified_operations = excluded.unclassified_operations,
         payload_bytes = excluded.payload_bytes,
         metadata_bytes = excluded.metadata_bytes,
         object_count = excluded.object_count,
         upload_count = excluded.upload_count,
         observed_at = excluded.observed_at`,
    ).bind(
      usage.fleetId,
      usage.windowStart,
      usage.windowEnd,
      usage.classAOperations,
      usage.classBOperations,
      usage.freeOperations,
      usage.unclassifiedOperations,
      usage.payloadBytes,
      usage.metadataBytes,
      usage.objectCount,
      usage.uploadCount,
      observedAt,
    ),
    db.prepare(
      `DELETE FROM r2_usage_actions
        WHERE fleet_id = ? AND window_start = ?`,
    ).bind(usage.fleetId, usage.windowStart),
    ...usage.actions.map((action) =>
      db.prepare(
        `INSERT INTO r2_usage_actions (
           fleet_id, window_start, action_type, action_status, requests
         ) VALUES (?, ?, ?, ?, ?)`,
      ).bind(
        usage.fleetId,
        usage.windowStart,
        action.actionType,
        action.actionStatus,
        action.requests,
      )
    ),
  ];
  await db.batch(statements);
}

function decodeActions(value: unknown): AnalyticsAction[] {
  if (!Array.isArray(value)) throw new Error("R2 analytics operations are malformed");
  return value.map((row, index) => {
    const record = object(row, `operations[${index}]`);
    const dimensions = object(record.dimensions, `operations[${index}].dimensions`);
    const sum = object(record.sum, `operations[${index}].sum`);
    return {
      bucketName: string(dimensions.bucketName, "bucketName"),
      actionType: string(dimensions.actionType, "actionType"),
      actionStatus: string(dimensions.actionStatus, "actionStatus"),
      requests: count(sum.requests, "requests"),
    };
  });
}

function decodeStorage(value: unknown): AnalyticsStorage[] {
  if (!Array.isArray(value)) throw new Error("R2 analytics storage is malformed");
  return value.map((row, index) => {
    const record = object(row, `storage[${index}]`);
    const dimensions = object(record.dimensions, `storage[${index}].dimensions`);
    const max = object(record.max, `storage[${index}].max`);
    return {
      bucketName: string(dimensions.bucketName, "bucketName"),
      payloadBytes: count(max.payloadSize, "payloadSize"),
      metadataBytes: count(max.metadataSize, "metadataSize"),
      objectCount: count(max.objectCount, "objectCount"),
      uploadCount: count(max.uploadCount, "uploadCount"),
    };
  });
}

function parseLookback(value: string | undefined): number {
  if (!value) return DEFAULT_LOOKBACK_HOURS;
  const parsed = Number(value);
  if (!Number.isSafeInteger(parsed) || parsed < 1 || parsed > MAX_LOOKBACK_HOURS) {
    throw new Error(`R2_ANALYTICS_LOOKBACK_HOURS must be 1-${MAX_LOOKBACK_HOURS}`);
  }
  return parsed;
}

function alertThreshold(value: string | undefined, name: string): number {
  const parsed = Number(value);
  if (!Number.isSafeInteger(parsed) || parsed < 0) {
    throw new Error(`${name} must be a non-negative integer`);
  }
  return parsed;
}

function requireAccountId(value: string): void {
  if (!/^[a-f0-9]{32}$/i.test(value)) {
    throw new Error("CLOUDFLARE_ACCOUNT_ID must be a 32-character hex account ID");
  }
}

function object(value: unknown, field: string): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new Error(`${field} must be an object`);
  }
  return value as Record<string, unknown>;
}

function string(value: unknown, field: string): string {
  if (typeof value !== "string" || value.length === 0 || value.length > 500) {
    throw new Error(`${field} must be a non-empty string`);
  }
  return value;
}

function count(value: unknown, field: string): number {
  if (
    typeof value !== "number" ||
    !Number.isSafeInteger(value) ||
    value < 0
  ) {
    throw new Error(`${field} must be a non-negative integer`);
  }
  return value;
}

function safeError(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  return message.replace(/Bearer\s+\S+/gi, "Bearer [redacted]").slice(0, 500);
}
