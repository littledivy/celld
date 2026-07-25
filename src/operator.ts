/// <reference path="../worker-configuration.d.ts" />

import type { SessionUser } from "./auth.ts";
import { type ProductFunnelStageSummary, readProductFunnelSummary } from "./funnel.ts";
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

export interface OperatorFleetControl {
  id: string;
  name: string;
  storageOrigin: "managed_r2" | "byo";
  storageStatus: string;
  suspensionReason: string | null;
  storagePolicyVersion: number;
  activeCredentials: number;
  provisioningInProgress: boolean;
  rotationInProgress: boolean;
  containmentStatus: string;
  containmentId: string | null;
  containmentCredentialCount: number;
  containmentRevokedCount: number;
  containmentFailedCount: number;
  exportAcknowledged: boolean;
}

export interface OperatorContainmentTarget {
  fleetId: string;
  installationId: string;
  credentialKind: string;
  status: string;
  attempts: number;
  error: string | null;
}

export interface OperatorLazyShadowEvent {
  fleetId: string;
  fleetName: string;
  nodeSessionId: string;
  sequence: number;
  observedAt: number;
  snapshotJson: string;
  expectedJson: string;
}

export interface OperatorLazyShadowGap {
  fleetId: string;
  fleetName: string;
  nodeSessionId: string;
  droppedCount: number;
  firstObservedAt: number;
  lastObservedAt: number;
}

export interface OperatorSummary {
  betaLimit: number;
  admissions: number;
  fleets: number;
  buckets: number;
  readyBuckets: number;
  suspendedBuckets: number;
  failedProvisioning: number;
  activeCredentials: number;
  openAlerts: number;
  pendingLazyShadowEvents: number;
  lazyShadowGaps: number;
  latestWindowStart: number | null;
  classAOperations: number;
  classBOperations: number;
  unclassifiedOperations: number;
  storedBytes: number;
  marginalCostEstimateUsd: number;
  alertPolicy: UsageAlertPolicy;
  alerts: OperatorUsageAlert[];
  fleetControls: OperatorFleetControl[];
  containmentTargets: OperatorContainmentTarget[];
  lazyShadowEvents: OperatorLazyShadowEvent[];
  lazyShadowGapDetails: OperatorLazyShadowGap[];
  productFunnel: ProductFunnelStageSummary[];
}

interface CountsRow {
  admissions: number;
  fleets: number;
  buckets: number;
  ready_buckets: number;
  suspended_buckets: number;
  failed_provisioning: number;
  active_credentials: number;
  open_alerts: number;
  pending_lazy_shadow_events: number;
  lazy_shadow_gaps: number;
}

const FLEET_ID_PATTERN = /^[A-Za-z0-9_-]{8,100}$/;
const SUSPENSION_REASONS = new Set([
  "usage_review",
  "billing_review",
  "provider_incident",
  "manual_safety_hold",
]);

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
  const [
    counts,
    operations,
    storage,
    alerts,
    fleetControls,
    containmentTargets,
    lazyShadowEvents,
    lazyShadowGaps,
    productFunnel,
  ] = await Promise.all([
    db.prepare(
      `SELECT
         (SELECT COUNT(*) FROM managed_storage_beta_admissions) AS admissions,
         (SELECT COUNT(*) FROM fleets) AS fleets,
         (SELECT COUNT(*) FROM fleets
           WHERE storage_origin = 'managed_r2' AND bucket_name IS NOT NULL) AS buckets,
         (SELECT COUNT(*) FROM fleets
           WHERE storage_origin = 'managed_r2' AND storage_status = 'ready') AS ready_buckets,
         (SELECT COUNT(*) FROM fleets
           WHERE storage_origin = 'managed_r2' AND storage_status = 'suspended') AS suspended_buckets,
         (SELECT COUNT(*) FROM fleets
           WHERE storage_origin = 'managed_r2' AND storage_status = 'failed') AS failed_provisioning,
         (SELECT COALESCE(SUM(
             CASE
               WHEN credential_status IN ('active', 'rotating')
                AND credential_id IS NOT NULL THEN 1 ELSE 0
             END +
             CASE
               WHEN credential_status != 'revoked'
                AND pending_credential_id IS NOT NULL THEN 1 ELSE 0
             END
           ), 0) FROM instances) AS active_credentials,
         (SELECT COUNT(*) FROM r2_usage_alerts WHERE status = 'open') AS open_alerts,
         (SELECT COUNT(*) FROM lazy_lease_shadow_events
           WHERE status = 'pending') AS pending_lazy_shadow_events,
         (SELECT COUNT(*) FROM lazy_lease_shadow_gaps
           WHERE status = 'open') AS lazy_shadow_gaps`,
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
    db.prepare(
      `SELECT fleets.id, fleets.name, fleets.storage_origin, fleets.storage_status,
              fleets.storage_suspension_reason, fleets.storage_policy_version,
              fleets.storage_containment_status, fleets.storage_containment_id,
              COALESCE(containment.credential_count, 0) AS containment_credential_count,
              COALESCE(containment.revoked_count, 0) AS containment_revoked_count,
              COALESCE(containment.failed_count, 0) AS containment_failed_count,
              EXISTS (
                SELECT 1 FROM managed_storage_exports
                 WHERE managed_storage_exports.fleet_id = fleets.id
                   AND managed_storage_exports.status = 'acknowledged'
              ) AS export_acknowledged,
              COALESCE(SUM(
                CASE
                  WHEN instances.credential_status IN ('active', 'rotating')
                   AND instances.credential_id IS NOT NULL THEN 1 ELSE 0
                END +
                CASE
                  WHEN instances.credential_status != 'revoked'
                   AND instances.pending_credential_id IS NOT NULL THEN 1 ELSE 0
                END
              ), 0) AS active_credentials,
              EXISTS (
                SELECT 1 FROM provisioning_attempts
                 WHERE provisioning_attempts.fleet_id = fleets.id
                   AND provisioning_attempts.status = 'started'
              ) OR EXISTS (
                SELECT 1 FROM instance_claims
                 WHERE instance_claims.fleet_id = fleets.id
                   AND instance_claims.status = 'approved'
                   AND instance_claims.credential_delivery_started_at IS NOT NULL
              ) AS provisioning_in_progress,
              EXISTS (
                SELECT 1 FROM instances AS rotating
                 WHERE rotating.fleet_id = fleets.id
                   AND rotating.credential_status = 'rotating'
              ) AS rotation_in_progress
         FROM fleets
         LEFT JOIN instances ON instances.fleet_id = fleets.id
         LEFT JOIN managed_storage_containments AS containment
           ON containment.id = fleets.storage_containment_id
        GROUP BY fleets.id
        ORDER BY fleets.created_at, fleets.id`,
    ).all<{
      id: string;
      name: string;
      storage_origin: "managed_r2" | "byo";
      storage_status: string;
      storage_suspension_reason: string | null;
      storage_policy_version: number;
      storage_containment_status: string;
      storage_containment_id: string | null;
      containment_credential_count: number;
      containment_revoked_count: number;
      containment_failed_count: number;
      export_acknowledged: number;
      active_credentials: number;
      provisioning_in_progress: number;
      rotation_in_progress: number;
    }>(),
    db.prepare(
      `SELECT containment.fleet_id, target.installation_id,
              target.credential_kind, target.status, target.attempts, target.error
         FROM managed_storage_containment_credentials AS target
         JOIN managed_storage_containments AS containment
           ON containment.id = target.containment_id
        ORDER BY containment.fleet_id, target.installation_id,
                 target.credential_kind, target.id
        LIMIT 500`,
    ).all<{
      fleet_id: string;
      installation_id: string;
      credential_kind: string;
      status: string;
      attempts: number;
      error: string | null;
    }>(),
    db.prepare(
      `SELECT event.fleet_id, fleets.name AS fleet_name,
                event.node_session_id, event.sequence, event.observed_at,
                event.snapshot_json, event.expected_json
           FROM lazy_lease_shadow_events AS event
           JOIN fleets ON fleets.id = event.fleet_id
          WHERE event.status = 'pending'
          ORDER BY event.observed_at, event.fleet_id,
                   event.node_session_id, event.sequence
          LIMIT 100`,
    ).all<{
      fleet_id: string;
      fleet_name: string;
      node_session_id: string;
      sequence: number;
      observed_at: number;
      snapshot_json: string;
      expected_json: string;
    }>(),
    db.prepare(
      `SELECT gap.fleet_id, fleets.name AS fleet_name,
                gap.node_session_id, gap.dropped_count,
                gap.first_observed_at, gap.last_observed_at
           FROM lazy_lease_shadow_gaps AS gap
           JOIN fleets ON fleets.id = gap.fleet_id
          WHERE gap.status = 'open'
          ORDER BY gap.last_observed_at DESC, gap.fleet_id, gap.node_session_id
          LIMIT 100`,
    ).all<{
      fleet_id: string;
      fleet_name: string;
      node_session_id: string;
      dropped_count: number;
      first_observed_at: number;
      last_observed_at: number;
    }>(),
    readProductFunnelSummary(db),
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
    suspendedBuckets: count(counts.suspended_buckets, "suspended buckets"),
    failedProvisioning: count(counts.failed_provisioning, "failed provisioning"),
    activeCredentials: count(counts.active_credentials, "active credentials"),
    openAlerts: count(counts.open_alerts, "open alerts"),
    pendingLazyShadowEvents: count(
      counts.pending_lazy_shadow_events,
      "pending lazy shadow events",
    ),
    lazyShadowGaps: count(counts.lazy_shadow_gaps, "lazy shadow gaps"),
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
    fleetControls: (fleetControls.results ?? []).map((fleet) => ({
      id: fleet.id,
      name: fleet.name,
      storageOrigin: fleet.storage_origin,
      storageStatus: fleet.storage_status,
      suspensionReason: fleet.storage_suspension_reason,
      storagePolicyVersion: count(fleet.storage_policy_version, "storage policy version"),
      activeCredentials: count(fleet.active_credentials, "fleet active credentials"),
      provisioningInProgress: Boolean(fleet.provisioning_in_progress),
      rotationInProgress: Boolean(fleet.rotation_in_progress),
      containmentStatus: fleet.storage_containment_status,
      containmentId: fleet.storage_containment_id,
      containmentCredentialCount: count(
        fleet.containment_credential_count,
        "containment credential count",
      ),
      containmentRevokedCount: count(
        fleet.containment_revoked_count,
        "containment revoked count",
      ),
      containmentFailedCount: count(
        fleet.containment_failed_count,
        "containment failed count",
      ),
      exportAcknowledged: Boolean(fleet.export_acknowledged),
    })),
    containmentTargets: (containmentTargets.results ?? []).map((target) => ({
      fleetId: target.fleet_id,
      installationId: target.installation_id,
      credentialKind: target.credential_kind,
      status: target.status,
      attempts: count(target.attempts, "containment target attempts"),
      error: target.error,
    })),
    lazyShadowEvents: (lazyShadowEvents.results ?? []).map((event) => ({
      fleetId: event.fleet_id,
      fleetName: event.fleet_name,
      nodeSessionId: event.node_session_id,
      sequence: count(event.sequence, "lazy shadow sequence"),
      observedAt: count(event.observed_at, "lazy shadow observation time"),
      snapshotJson: event.snapshot_json,
      expectedJson: event.expected_json,
    })),
    lazyShadowGapDetails: (lazyShadowGaps.results ?? []).map((gap) => ({
      fleetId: gap.fleet_id,
      fleetName: gap.fleet_name,
      nodeSessionId: gap.node_session_id,
      droppedCount: count(gap.dropped_count, "lazy shadow dropped count"),
      firstObservedAt: count(
        gap.first_observed_at,
        "lazy shadow gap first observation",
      ),
      lastObservedAt: count(
        gap.last_observed_at,
        "lazy shadow gap last observation",
      ),
    })),
    productFunnel,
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

export async function markLazyShadowCorpusAdded(
  request: Request,
  env: Env,
  user: SessionUser,
): Promise<Response> {
  if (request.headers.get("Origin") !== new URL(request.url).origin) {
    return new Response("Invalid request origin.", { status: 403 });
  }
  const form = await request.formData();
  const fleetId = form.get("fleet_id");
  const nodeSessionId = form.get("node_session_id");
  const sequenceValue = form.get("sequence");
  const corpusCase = form.get("corpus_case");
  const sequence = typeof sequenceValue === "string" ? Number(sequenceValue) : NaN;
  if (
    typeof fleetId !== "string" ||
    !FLEET_ID_PATTERN.test(fleetId) ||
    typeof nodeSessionId !== "string" ||
    !/^[A-Za-z0-9_-]{1,100}$/.test(nodeSessionId) ||
    !Number.isSafeInteger(sequence) ||
    sequence <= 0 ||
    typeof corpusCase !== "string" ||
    !/^[A-Za-z0-9][A-Za-z0-9 ._-]{2,120}$/.test(corpusCase)
  ) {
    return new Response("Invalid lazy-lease shadow triage request.", { status: 400 });
  }

  const event = await env.DB.prepare(
    `SELECT status, corpus_case
       FROM lazy_lease_shadow_events
      WHERE fleet_id = ? AND node_session_id = ? AND sequence = ?`,
  ).bind(fleetId, nodeSessionId, sequence).first<{
    status: string;
    corpus_case: string | null;
  }>();
  if (!event) return new Response("Lazy-lease shadow event not found.", { status: 404 });
  if (event.status === "corpus_added") {
    return event.corpus_case === corpusCase
      ? operatorRedirect(request)
      : new Response("This event was already linked to another corpus case.", {
        status: 409,
      });
  }

  const now = Date.now();
  const auditId = `lazy_shadow_${fleetId}_${nodeSessionId}_${sequence}`;
  const results = await env.DB.batch([
    env.DB.prepare(
      `UPDATE lazy_lease_shadow_events
          SET status = 'corpus_added', corpus_case = ?,
              triaged_at = ?, triaged_by = ?
        WHERE fleet_id = ? AND node_session_id = ? AND sequence = ?
          AND status = 'pending'`,
    ).bind(corpusCase, now, user.id, fleetId, nodeSessionId, sequence),
    env.DB.prepare(
      `INSERT OR IGNORE INTO audit_events (
         id, fleet_id, installation_id, actor_user_id, event, details_json, created_at
       )
       SELECT ?, fleet_id, installation_id, ?,
              'lazy_lease_shadow_corpus_added', ?, ?
         FROM lazy_lease_shadow_events
        WHERE fleet_id = ? AND node_session_id = ? AND sequence = ?
          AND status = 'corpus_added' AND corpus_case = ?
          AND triaged_at = ? AND triaged_by = ?`,
    ).bind(
      auditId,
      user.id,
      JSON.stringify({
        node_session_id: nodeSessionId,
        sequence,
        corpus_case: corpusCase,
      }),
      now,
      fleetId,
      nodeSessionId,
      sequence,
      corpusCase,
      now,
      user.id,
    ),
  ]);
  if (!results[0]?.meta.changes) {
    return new Response("Lazy-lease shadow triage changed concurrently; retry.", {
      status: 409,
    });
  }
  return operatorRedirect(request);
}

export async function invalidateLazyShadowGapSession(
  request: Request,
  env: Env,
  user: SessionUser,
): Promise<Response> {
  if (request.headers.get("Origin") !== new URL(request.url).origin) {
    return new Response("Invalid request origin.", { status: 403 });
  }
  const form = await request.formData();
  const fleetId = form.get("fleet_id");
  const nodeSessionId = form.get("node_session_id");
  const replacementNodeSessionId = form.get("replacement_node_session_id");
  const confirmation = form.get("confirmation");
  const nodePattern = /^[A-Za-z0-9_-]{1,100}$/;
  if (
    typeof fleetId !== "string" ||
    !FLEET_ID_PATTERN.test(fleetId) ||
    typeof nodeSessionId !== "string" ||
    !nodePattern.test(nodeSessionId) ||
    typeof replacementNodeSessionId !== "string" ||
    !nodePattern.test(replacementNodeSessionId) ||
    replacementNodeSessionId === nodeSessionId ||
    confirmation !== nodeSessionId
  ) {
    return new Response("Invalid lazy-lease shadow gap resolution.", { status: 400 });
  }

  const gap = await env.DB.prepare(
    `SELECT status, replacement_node_session_id
       FROM lazy_lease_shadow_gaps
      WHERE fleet_id = ? AND node_session_id = ?`,
  ).bind(fleetId, nodeSessionId).first<{
    status: string;
    replacement_node_session_id: string | null;
  }>();
  if (!gap) return new Response("Lazy-lease shadow gap not found.", { status: 404 });
  if (gap.status === "session_invalidated") {
    return gap.replacement_node_session_id === replacementNodeSessionId
      ? operatorRedirect(request)
      : new Response("This gap was already linked to another replacement session.", {
        status: 409,
      });
  }

  const now = Date.now();
  const auditId = `lazy_shadow_gap_${fleetId}_${nodeSessionId}`;
  const results = await env.DB.batch([
    env.DB.prepare(
      `UPDATE lazy_lease_shadow_gaps
          SET status = 'session_invalidated',
              replacement_node_session_id = ?,
              resolved_at = ?, resolved_by = ?
        WHERE fleet_id = ? AND node_session_id = ? AND status = 'open'`,
    ).bind(replacementNodeSessionId, now, user.id, fleetId, nodeSessionId),
    env.DB.prepare(
      `INSERT OR IGNORE INTO audit_events (
         id, fleet_id, installation_id, actor_user_id, event, details_json, created_at
       )
       SELECT ?, fleet_id, installation_id, ?,
              'lazy_lease_shadow_gap_session_invalidated', ?, ?
         FROM lazy_lease_shadow_gaps
        WHERE fleet_id = ? AND node_session_id = ?
          AND status = 'session_invalidated'
          AND replacement_node_session_id = ?
          AND resolved_at = ? AND resolved_by = ?`,
    ).bind(
      auditId,
      user.id,
      JSON.stringify({
        node_session_id: nodeSessionId,
        replacement_node_session_id: replacementNodeSessionId,
      }),
      now,
      fleetId,
      nodeSessionId,
      replacementNodeSessionId,
      now,
      user.id,
    ),
  ]);
  if (!results[0]?.meta.changes) {
    return new Response("Lazy-lease shadow gap resolution changed concurrently; retry.", {
      status: 409,
    });
  }
  return operatorRedirect(request);
}

export async function changeManagedStorageSuspension(
  request: Request,
  env: Env,
  user: SessionUser,
  action: "suspend" | "resume",
): Promise<Response> {
  if (request.headers.get("Origin") !== new URL(request.url).origin) {
    return new Response("Invalid request origin.", { status: 403 });
  }
  const form = await request.formData();
  const fleetId = form.get("fleet_id");
  const confirmation = form.get("confirmation");
  if (
    typeof fleetId !== "string" ||
    !FLEET_ID_PATTERN.test(fleetId) ||
    confirmation !== fleetId
  ) {
    return new Response("Type the fleet ID exactly to confirm the policy change.", {
      status: 400,
    });
  }
  const reason = form.get("reason");
  if (
    action === "suspend" &&
    (typeof reason !== "string" || !SUSPENSION_REASONS.has(reason))
  ) {
    return new Response("Select a valid suspension reason.", { status: 400 });
  }

  const fleet = await env.DB.prepare(
    `SELECT storage_origin, storage_status, bucket_name, storage_suspension_reason,
            storage_containment_status
       FROM fleets
      WHERE id = ?`,
  ).bind(fleetId).first<{
    storage_origin: "managed_r2" | "byo";
    storage_status: string;
    bucket_name: string | null;
    storage_suspension_reason: string | null;
    storage_containment_status: string;
  }>();
  if (!fleet) return new Response("Fleet not found.", { status: 404 });
  if (fleet.storage_origin !== "managed_r2") {
    return new Response("BYO storage policy is controlled by the bucket owner.", {
      status: 409,
    });
  }

  if (action === "suspend") {
    if (fleet.storage_status === "suspended") {
      if (fleet.storage_suspension_reason !== reason) {
        return new Response(
          "Resume the existing suspension before changing its reason.",
          { status: 409 },
        );
      }
      return operatorRedirect(request);
    }
    if (fleet.storage_status !== "ready" || !fleet.bucket_name) {
      return new Response("Only a ready managed bucket can be soft-suspended.", {
        status: 409,
      });
    }
    const now = Date.now();
    const results = await env.DB.batch([
      env.DB.prepare(
        `UPDATE fleets
            SET storage_status = 'suspended',
                storage_suspended_at = ?,
                storage_suspension_reason = ?,
                storage_policy_version = storage_policy_version + 1
          WHERE id = ?
            AND storage_origin = 'managed_r2'
            AND storage_status = 'ready'
            AND bucket_name IS NOT NULL
            AND NOT EXISTS (
              SELECT 1 FROM provisioning_attempts
               WHERE provisioning_attempts.fleet_id = fleets.id
                 AND provisioning_attempts.status = 'started'
            )
            AND NOT EXISTS (
              SELECT 1 FROM instance_claims
               WHERE instance_claims.fleet_id = fleets.id
                 AND instance_claims.status = 'approved'
                 AND instance_claims.credential_delivery_started_at IS NOT NULL
            )
            AND NOT EXISTS (
              SELECT 1 FROM instances
               WHERE instances.fleet_id = fleets.id
                 AND instances.credential_status = 'rotating'
            )`,
      ).bind(now, reason, fleetId),
      env.DB.prepare(
        `INSERT OR IGNORE INTO audit_events (
           id, fleet_id, installation_id, actor_user_id, event, details_json, created_at
         )
         SELECT 'storage_policy_' || id || '_v' || storage_policy_version,
                id, NULL, ?, 'managed_storage_soft_suspended', ?, ?
           FROM fleets
          WHERE id = ? AND storage_status = 'suspended'
            AND storage_suspended_at = ?`,
      ).bind(
        user.id,
        JSON.stringify({ reason }),
        now,
        fleetId,
        now,
      ),
    ]);
    if (!results[0]?.meta.changes) {
      const current = await env.DB.prepare(
        `SELECT storage_status, storage_suspension_reason
           FROM fleets WHERE id = ?`,
      ).bind(fleetId).first<{
        storage_status: string;
        storage_suspension_reason: string | null;
      }>();
      if (
        current?.storage_status === "suspended" &&
        current.storage_suspension_reason === reason
      ) {
        return operatorRedirect(request);
      }
      return new Response(
        "Managed storage cannot be suspended while provisioning or credential rotation is active.",
        { status: 409 },
      );
    }
    return operatorRedirect(request);
  }

  if (fleet.storage_status === "ready" && fleet.storage_containment_status === "none") {
    return operatorRedirect(request);
  }
  if (fleet.storage_containment_status !== "none") {
    return new Response(
      "A fleet cannot resume managed provisioning after hard containment starts.",
      { status: 409 },
    );
  }
  if (fleet.storage_status !== "suspended" || !fleet.bucket_name) {
    return new Response("Only a soft-suspended managed bucket can be resumed.", {
      status: 409,
    });
  }
  const now = Date.now();
  const results = await env.DB.batch([
    env.DB.prepare(
      `UPDATE fleets
          SET storage_status = 'ready',
              storage_suspended_at = NULL,
              storage_suspension_reason = NULL,
              storage_policy_version = storage_policy_version + 1
        WHERE id = ? AND storage_origin = 'managed_r2'
          AND storage_status = 'suspended' AND bucket_name IS NOT NULL
          AND storage_containment_status = 'none'`,
    ).bind(fleetId),
    env.DB.prepare(
      `INSERT OR IGNORE INTO audit_events (
         id, fleet_id, installation_id, actor_user_id, event, details_json, created_at
       )
       SELECT 'storage_policy_' || id || '_v' || storage_policy_version,
              id, NULL, ?, 'managed_storage_soft_resumed', ?, ?
         FROM fleets
        WHERE id = ? AND storage_status = 'ready'
          AND storage_policy_version > 0`,
    ).bind(
      user.id,
      JSON.stringify({ previous_reason: fleet.storage_suspension_reason }),
      now,
      fleetId,
    ),
  ]);
  if (!results[0]?.meta.changes) {
    const current = await env.DB.prepare(
      "SELECT storage_status FROM fleets WHERE id = ?",
    ).bind(fleetId).first<{ storage_status: string }>();
    if (current?.storage_status === "ready") return operatorRedirect(request);
    return new Response("Managed storage policy changed concurrently; retry.", {
      status: 409,
    });
  }
  return operatorRedirect(request);
}

function operatorRedirect(request: Request): Response {
  return Response.redirect(new URL("/control/operator", request.url).toString(), 303);
}

function count(value: number, label: string): number {
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new Error(`operator ${label} is invalid`);
  }
  return value;
}
