/// <reference path="../worker-configuration.d.ts" />

export const PRODUCT_FUNNEL_STAGES = [
  "managed_start",
  "enrollment",
  "second_local_node",
  "first_deploy",
  "first_durable_cell",
  "allowance_pressure",
  "paid",
] as const;

export type ProductFunnelStage = typeof PRODUCT_FUNNEL_STAGES[number];
export type ProductFunnelSubjectKind = "installation" | "fleet";

export type ProductFunnelEvent =
  | {
    stage: "managed_start";
    installationId: string;
    fleetId?: string | null;
    source: string;
    sourceEventId?: string | null;
    occurredAt: number;
  }
  | {
    stage: "enrollment";
    installationId: string;
    fleetId: string;
    source: string;
    sourceEventId?: string | null;
    occurredAt: number;
  }
  | {
    stage:
      | "second_local_node"
      | "first_deploy"
      | "first_durable_cell"
      | "allowance_pressure"
      | "paid";
    fleetId: string;
    source: string;
    sourceEventId?: string | null;
    occurredAt: number;
  };

export type ProductFunnelRecordResult = "recorded" | "duplicate" | "failed";

export interface ProductFunnelStageSummary {
  stage: ProductFunnelStage;
  subjectKind: ProductFunnelSubjectKind;
  subjects: number;
  firstOccurredAt: number | null;
  latestOccurredAt: number | null;
}

export interface BackgroundTasks {
  waitUntil(promise: Promise<unknown>): void;
}

export function deferProductFunnelStage(
  background: BackgroundTasks | undefined,
  db: D1Database,
  event: ProductFunnelEvent,
): Promise<ProductFunnelRecordResult> {
  const task = recordProductFunnelStage(db, event);
  if (background && typeof background.waitUntil === "function") {
    background.waitUntil(task);
  }
  return task;
}

export async function recordProductFunnelStage(
  db: D1Database,
  event: ProductFunnelEvent,
): Promise<ProductFunnelRecordResult> {
  let subjectKind: ProductFunnelSubjectKind;
  let subjectId: string;
  let fleetId: string | null;
  let installationId: string | null;
  if (event.stage === "managed_start" || event.stage === "enrollment") {
    subjectKind = "installation";
    subjectId = event.installationId;
    fleetId = event.fleetId ?? null;
    installationId = event.installationId;
  } else {
    subjectKind = "fleet";
    subjectId = event.fleetId;
    fleetId = event.fleetId;
    installationId = null;
  }
  const recordedAt = Date.now();

  try {
    const safeSubjectId = boundedString(subjectId, 160);
    const safeFleetId = fleetId === null ? null : boundedString(fleetId, 160);
    const safeInstallationId = installationId === null ? null : boundedString(installationId, 160);
    const safeSource = boundedString(event.source, 80);
    const safeSourceEventId = event.sourceEventId ? boundedString(event.sourceEventId, 160) : null;
    const occurredAt = safeTimestamp(event.occurredAt);
    const result = await db.prepare(
      `INSERT OR IGNORE INTO product_funnel_events (
         id, stage, subject_kind, subject_id, fleet_id, installation_id,
         source, source_event_id, occurred_at, recorded_at
       ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    ).bind(
      `${event.stage}:${subjectKind}:${safeSubjectId}`,
      event.stage,
      subjectKind,
      safeSubjectId,
      safeFleetId,
      safeInstallationId,
      safeSource,
      safeSourceEventId,
      occurredAt,
      recordedAt,
    ).run();
    const outcome = Number(result.meta.changes ?? 0) > 0 ? "recorded" : "duplicate";
    if (outcome === "recorded") {
      console.log(JSON.stringify({
        event: "product_funnel_stage_recorded",
        stage: event.stage,
        subject_kind: subjectKind,
        subject_id: safeSubjectId,
        fleet_id: safeFleetId,
        installation_id: safeInstallationId,
        source: safeSource,
        occurred_at: occurredAt,
        recorded_at: recordedAt,
      }));
    }
    return outcome;
  } catch (error) {
    console.error(JSON.stringify({
      event: "product_funnel_stage_record_failed",
      stage: event.stage,
      subject_kind: subjectKind,
      subject_id: logString(subjectId, 160),
      fleet_id: fleetId === null ? null : logString(fleetId, 160),
      installation_id: installationId === null ? null : logString(installationId, 160),
      source: logString(event.source, 80),
      occurred_at: Number.isSafeInteger(event.occurredAt) && event.occurredAt >= 0
        ? event.occurredAt
        : null,
      error: error instanceof Error ? error.message.slice(0, 200) : "unknown",
    }));
    return "failed";
  }
}

export async function readProductFunnelSummary(
  db: D1Database,
): Promise<ProductFunnelStageSummary[]> {
  const rows = await db.prepare(
    `SELECT stage, subject_kind, COUNT(*) AS subjects,
            MIN(occurred_at) AS first_occurred_at,
            MAX(occurred_at) AS latest_occurred_at
       FROM product_funnel_events
      GROUP BY stage, subject_kind`,
  ).all<{
    stage: string;
    subject_kind: string;
    subjects: number;
    first_occurred_at: number;
    latest_occurred_at: number;
  }>();
  const byStage = new Map(
    (rows.results ?? []).map((row) => [row.stage, row]),
  );
  return PRODUCT_FUNNEL_STAGES.map((stage) => {
    const row = byStage.get(stage);
    const subjectKind: ProductFunnelSubjectKind = stage === "managed_start" ||
        stage === "enrollment"
      ? "installation"
      : "fleet";
    if (!row) {
      return {
        stage,
        subjectKind,
        subjects: 0,
        firstOccurredAt: null,
        latestOccurredAt: null,
      };
    }
    if (row.subject_kind !== subjectKind) {
      throw new Error(`product funnel stage ${stage} has the wrong subject kind`);
    }
    return {
      stage,
      subjectKind,
      subjects: safeCount(row.subjects, `${stage} subjects`),
      firstOccurredAt: safeCount(row.first_occurred_at, `${stage} first occurrence`),
      latestOccurredAt: safeCount(row.latest_occurred_at, `${stage} latest occurrence`),
    };
  });
}

function logString(value: string, maxLength: number): string {
  return value.trim().slice(0, maxLength);
}

function boundedString(value: string, maxLength: number): string {
  const result = value.trim();
  if (!result || result.length > maxLength) {
    throw new Error(`product funnel field must contain 1-${maxLength} characters`);
  }
  return result;
}

function safeTimestamp(value: number): number {
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new Error("product funnel timestamp must be a nonnegative safe integer");
  }
  return value;
}

function safeCount(value: number, field: string): number {
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new Error(`product funnel ${field} is invalid`);
  }
  return value;
}
