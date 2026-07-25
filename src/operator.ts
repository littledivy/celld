/// <reference path="../worker-configuration.d.ts" />

import type { SessionUser } from "./auth.ts";
import type { UsageAlertPolicy } from "./metering.ts";

const HOURS_PER_STANDARD_MONTH = 365.25 / 12 * 24;

export interface OperatorUsageAlert {
  id: string;
  fleetId: string;
  fleetName: string;
  kind: string;
  observedValue: number;
  threshold: number;
  firstObservedAt: number;
  lastObservedAt: number;
}

export interface OperatorSummary {
  betaLimit: number;
  admissions: number;
  fleets: number;
  buckets: number;
  readyBuckets: number;
  failedProvisioning: number;
  activeCredentials: number;
  openAlerts: number;
  latestWindowStart: number | null;
  classAOperations: number;
  classBOperations: number;
  unclassifiedOperations: number;
  storedBytes: number;
  marginalCostEstimateUsd: number;
  alertPolicy: UsageAlertPolicy;
  alerts: OperatorUsageAlert[];
}

interface CountsRow {
  admissions: number;
  fleets: number;
  buckets: number;
  ready_buckets: number;
  failed_provisioning: number;
  active_credentials: number;
  open_alerts: number;
}

interface OperationsRow {
  window_start: number | null;
  class_a_operations: number;
  class_b_operations: number;
  unclassified_operations: number;
}

interface StorageRow {
  stored_bytes: number;
}

export function operatorAllowed(
  user: Pick<SessionUser, "id" | "email">,
  allowlist: string | undefined,
): boolean {
  const entries = new Set(
    (allowlist ?? "")
      .split(",")
      .map((entry) => entry.trim().toLowerCase())
      .filter((entry) => entry && entry !== "*"),
  );
  return entries.has(user.id.toLowerCase()) ||
    entries.has(user.email.toLowerCase());
}

export async function readOperatorSummary(
  db: D1Database,
  betaLimit: number,
  alertPolicy: UsageAlertPolicy,
): Promise<OperatorSummary> {
  const [counts, operations, storage, alerts] = await Promise.all([
    db.prepare(
      `SELECT
         (SELECT COUNT(*) FROM managed_storage_beta_admissions) AS admissions,
         (SELECT COUNT(*) FROM fleets) AS fleets,
         (SELECT COUNT(*) FROM fleets WHERE bucket_name IS NOT NULL) AS buckets,
         (SELECT COUNT(*) FROM fleets WHERE storage_status = 'ready') AS ready_buckets,
         (SELECT COUNT(*) FROM fleets WHERE storage_status = 'failed') AS failed_provisioning,
         (SELECT COALESCE(SUM(
             CASE
               WHEN credential_status IN ('active', 'rotating')
                AND credential_id IS NOT NULL THEN 1 ELSE 0
             END +
             CASE
               WHEN credential_status = 'rotating'
                AND pending_credential_id IS NOT NULL THEN 1 ELSE 0
             END
           ), 0) FROM instances) AS active_credentials,
         (SELECT COUNT(*) FROM r2_usage_alerts WHERE status = 'open') AS open_alerts`,
    ).first<CountsRow>(),
    db.prepare(
      `SELECT
         MAX(window_start) AS window_start,
         COALESCE(SUM(class_a_operations), 0) AS class_a_operations,
         COALESCE(SUM(class_b_operations), 0) AS class_b_operations,
         COALESCE(SUM(unclassified_operations), 0) AS unclassified_operations
       FROM r2_usage_windows
       WHERE window_start = (SELECT MAX(window_start) FROM r2_usage_windows)`,
    ).first<OperationsRow>(),
    db.prepare(
      `SELECT COALESCE(SUM(payload_bytes + metadata_bytes), 0) AS stored_bytes
       FROM r2_usage_windows AS usage
       WHERE window_end = (
         SELECT MAX(latest.window_end)
           FROM r2_usage_windows AS latest
          WHERE latest.fleet_id = usage.fleet_id
       )`,
    ).first<StorageRow>(),
    db.prepare(
      `SELECT alerts.id, alerts.fleet_id, fleets.name AS fleet_name,
              alerts.kind, alerts.observed_value, alerts.threshold,
              alerts.first_observed_at, alerts.last_observed_at
         FROM r2_usage_alerts AS alerts
         JOIN fleets ON fleets.id = alerts.fleet_id
        WHERE alerts.status = 'open'
        ORDER BY alerts.last_observed_at DESC
        LIMIT 100`,
    ).all<{
      id: string;
      fleet_id: string;
      fleet_name: string;
      kind: string;
      observed_value: number;
      threshold: number;
      first_observed_at: number;
      last_observed_at: number;
    }>(),
  ]);
  if (!counts || !operations || !storage) {
    throw new Error("operator storage summary query returned no row");
  }
  const classAOperations = count(operations.class_a_operations, "class A operations");
  const classBOperations = count(operations.class_b_operations, "class B operations");
  const storedBytes = count(storage.stored_bytes, "stored bytes");
  return {
    betaLimit,
    admissions: count(counts.admissions, "admissions"),
    fleets: count(counts.fleets, "fleets"),
    buckets: count(counts.buckets, "buckets"),
    readyBuckets: count(counts.ready_buckets, "ready buckets"),
    failedProvisioning: count(counts.failed_provisioning, "failed provisioning"),
    activeCredentials: count(counts.active_credentials, "active credentials"),
    openAlerts: count(counts.open_alerts, "open alerts"),
    latestWindowStart: operations.window_start === null
      ? null
      : count(operations.window_start, "latest window"),
    classAOperations,
    classBOperations,
    unclassifiedOperations: count(
      operations.unclassified_operations,
      "unclassified operations",
    ),
    storedBytes,
    marginalCostEstimateUsd: classAOperations * 4.5 / 1_000_000 +
      classBOperations * 0.36 / 1_000_000 +
      storedBytes / 1_000_000_000 * 0.015 / HOURS_PER_STANDARD_MONTH,
    alertPolicy,
    alerts: (alerts.results ?? []).map((alert) => ({
      id: alert.id,
      fleetId: alert.fleet_id,
      fleetName: alert.fleet_name,
      kind: alert.kind,
      observedValue: count(alert.observed_value, "alert observed value"),
      threshold: count(alert.threshold, "alert threshold"),
      firstObservedAt: count(alert.first_observed_at, "alert first observed"),
      lastObservedAt: count(alert.last_observed_at, "alert last observed"),
    })),
  };
}

export async function acknowledgeUsageAlert(
  request: Request,
  env: Env,
  user: SessionUser,
): Promise<Response> {
  if (request.headers.get("Origin") !== new URL(request.url).origin) {
    return new Response("Invalid request origin.", { status: 403 });
  }
  const alertId = await request.formData().then((form) => form.get("alert_id"));
  if (typeof alertId !== "string" || alertId.length < 8 || alertId.length > 300) {
    return new Response("Invalid alert.", { status: 400 });
  }
  const alert = await env.DB.prepare(
    "SELECT fleet_id FROM r2_usage_alerts WHERE id = ?",
  ).bind(alertId).first<{ fleet_id: string }>();
  if (alert) {
    const now = Date.now();
    await env.DB.batch([
      env.DB.prepare(
        `UPDATE r2_usage_alerts
            SET status = 'acknowledged'
          WHERE id = ? AND status = 'open'`,
      ).bind(alertId),
      env.DB.prepare(
        `INSERT OR IGNORE INTO audit_events (
           id, fleet_id, installation_id, actor_user_id, event, details_json, created_at
         ) VALUES (?, ?, NULL, ?, 'managed_storage_alert_acknowledged', ?, ?)`,
      ).bind(
        `storage_alert_ack_${alertId}`,
        alert.fleet_id,
        user.id,
        JSON.stringify({ alert_id: alertId }),
        now,
      ),
    ]);
  }
  return Response.redirect(new URL("/control/operator", request.url).toString(), 303);
}

function count(value: number, label: string): number {
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new Error(`operator ${label} is invalid`);
  }
  return value;
}
