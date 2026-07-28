/// <reference path="../worker-configuration.d.ts" />

import { deferProductFunnelStage, type ProductFunnelEvent } from "./funnel.ts";

export interface NodeSession {
  fleetId: string;
  nodeSessionId: string;
  installationId: string;
  environmentId: string;
  advertise: string;
  listen: string;
  version: string;
  connectedAt: number;
  updatedAt: number;
  serving: boolean;
  ownedCells: number;
  leaseActive: boolean;
  leaseActiveCells: number;
  leaseActiveMs: number;
  leaseClassAWrites: number;
  leaseClassBReads: number;
  leaseShadow: LeaseShadowComparison | null;
  activity: ActivityCounters;
}

export interface ActivityCounters {
  acquired: number;
  proxied: number;
  expiredOwnerLeases: number;
  restored: number;
  advancedEpochs: number;
}

export type ActivityKind =
  | "acquire"
  | "proxy"
  | "lease_expiry"
  | "restore"
  | "epoch"
  | "presence_disagreement"
  | "disconnect";

export interface ActivityEvent {
  nodeSessionId: string;
  installationId: string;
  environmentId: string;
  kind: ActivityKind;
  count: number;
  observedAt: number;
}

export type LeaseShadowAgreement = "agree" | "disagree" | "indeterminate";

export type LeaseShadowReason =
  | "active_matches_live_bucket"
  | "inactive_matches_no_live_bucket"
  | "presence_active_bucket_not_live"
  | "presence_inactive_bucket_live"
  | "node_identity_mismatch"
  | "advertise_mismatch"
  | "bucket_unavailable";

export interface LeaseShadowComparison {
  bucketStatus: "live" | "expired" | "missing" | "unavailable";
  bucketNodeSessionId: string | null;
  bucketAdvertise: string | null;
  bucketExpiresAt: number | null;
  checkedAt: number;
  agreement: LeaseShadowAgreement;
  reason: LeaseShadowReason;
}

interface PresenceMessage {
  serving?: unknown;
  owned_cells?: unknown;
  lease?: {
    active?: unknown;
    active_cells?: unknown;
    active_ms?: unknown;
    class_a_writes?: unknown;
    class_b_reads?: unknown;
  };
  activity?: {
    acquired?: unknown;
    proxied?: unknown;
    expired_owner_leases?: unknown;
    restored?: unknown;
    advanced_epochs?: unknown;
  };
  lease_shadow?: null | {
    bucket_status?: unknown;
    node?: unknown;
    advertise?: unknown;
    expires_ms?: unknown;
    checked_at_ms?: unknown;
  };
  lazy_lease_shadow?: unknown;
}

const LEASE_SAMPLE_WINDOW_MS = 5 * 60 * 1000;
const MAX_ACTIVITY_EVENTS = 100;
const MAX_LAZY_SHADOW_DECISIONS = 8;
const MAX_PRESENCE_MESSAGE_BYTES = 16 * 1024;
const EMPTY_ACTIVITY: ActivityCounters = {
  acquired: 0,
  proxied: 0,
  expiredOwnerLeases: 0,
  restored: 0,
  advancedEpochs: 0,
};

export class FleetPresence {
  private lastPersistedWindowStart: number | null = null;
  private readonly activity: ActivityEvent[] = [];
  private readonly persistedShadowSequence = new Map<string, number>();
  private readonly persistedShadowDropped = new Map<string, number>();
  private secondLocalNodeFunnelPending = false;
  private firstDurableCellFunnelPending = false;

  constructor(
    private readonly state: DurableObjectState,
    private readonly env: Env,
    private readonly clock: () => number = Date.now,
  ) {}

  async fetch(request: Request): Promise<Response> {
    const url = new URL(request.url);
    if (request.method === "GET" && url.pathname === "/snapshot") {
      return Response.json({
        nodes: this.snapshot(),
        activity: this.activity,
      });
    }
    if (request.method === "POST" && url.pathname === "/deployment") {
      const body = await request.text();
      this.broadcast(body || JSON.stringify({ type: "deployment" }));
      return Response.json({ ok: true });
    }
    if (
      request.method !== "GET" ||
      url.pathname !== "/connect" ||
      request.headers.get("Upgrade")?.toLowerCase() !== "websocket"
    ) {
      return Response.json({ error: "not_found" }, { status: 404 });
    }

    const node = decodeNode(request.headers);
    const pair = new WebSocketPair();
    const [client, server] = Object.values(pair);
    server.serializeAttachment(node);
    this.state.acceptWebSocket(server);
    this.broadcastSnapshot();
    if (hasSecondLocalNode(this.snapshot(), node.installationId)) {
      this.deferFunnelStage({
        stage: "second_local_node",
        fleetId: node.fleetId,
        source: "presence_same_installation_concurrency",
        sourceEventId: node.nodeSessionId,
        occurredAt: this.clock(),
      });
    }
    return new Response(null, { status: 101, webSocket: client });
  }

  async webSocketMessage(socket: WebSocket, message: string | ArrayBuffer): Promise<void> {
    if (typeof message !== "string" || message.length > MAX_PRESENCE_MESSAGE_BYTES) return;
    const current = socket.deserializeAttachment() as NodeSession | null;
    if (!current) return;
    let update: PresenceMessage;
    try {
      update = JSON.parse(message) as PresenceMessage;
    } catch {
      return;
    }
    const serving = typeof update.serving === "boolean" ? update.serving : current.serving;
    const ownedCells = boundedCounter(update.owned_cells, current.ownedCells, 1_000_000);
    const lease = update.lease ?? {};
    const previousActivity = current.activity ?? EMPTY_ACTIVITY;
    const nextActivity = decodeActivity(update.activity, previousActivity);
    this.recordActivityDeltas(current, previousActivity, nextActivity);
    if (nextActivity.acquired > previousActivity.acquired) {
      this.deferFunnelStage({
        stage: "first_durable_cell",
        fleetId: current.fleetId,
        source: "presence_ownership_acquired",
        sourceEventId: current.nodeSessionId,
        occurredAt: this.clock(),
      });
    }
    const leaseActive = typeof lease.active === "boolean"
      ? lease.active
      : current.leaseActive ?? false;
    const leaseShadow = update.lease_shadow === null ? null : decodeLeaseShadow(
      update.lease_shadow,
      leaseActive,
      current.nodeSessionId,
      current.advertise,
    ) ?? current.leaseShadow ?? null;
    if (
      leaseShadow?.agreement === "disagree" &&
      current.leaseShadow?.agreement !== "disagree"
    ) {
      console.warn("Presence shadow disagrees with bucket lease", {
        fleet_id: current.fleetId,
        installation_id: current.installationId,
        node_session_id: current.nodeSessionId,
        reason: leaseShadow.reason,
        bucket_status: leaseShadow.bucketStatus,
      });
      this.recordActivity(current, "presence_disagreement", 1);
    }
    await this.persistLazyLeaseShadow(current, update.lazy_lease_shadow);
    socket.serializeAttachment(
      {
        ...current,
        serving,
        ownedCells,
        leaseActive,
        leaseActiveCells: boundedCounter(
          lease.active_cells,
          current.leaseActiveCells ?? 0,
          1_000_000,
        ),
        leaseActiveMs: boundedCounter(
          lease.active_ms,
          current.leaseActiveMs ?? 0,
          Number.MAX_SAFE_INTEGER,
        ),
        leaseClassAWrites: boundedCounter(
          lease.class_a_writes,
          current.leaseClassAWrites ?? 0,
          Number.MAX_SAFE_INTEGER,
        ),
        leaseClassBReads: boundedCounter(
          lease.class_b_reads,
          current.leaseClassBReads ?? 0,
          Number.MAX_SAFE_INTEGER,
        ),
        leaseShadow,
        activity: nextActivity,
        updatedAt: this.clock(),
      } satisfies NodeSession,
    );
    this.broadcastSnapshot();
    await this.persistCurrentWindow();
  }

  async webSocketClose(socket: WebSocket): Promise<void> {
    const node = socket.deserializeAttachment() as NodeSession | null;
    await this.persistLeaseSamples(node ? [node] : []);
    if (node) this.recordActivity(node, "disconnect", 1);
    socket.close();
    this.broadcastSnapshot();
  }

  async webSocketError(socket: WebSocket): Promise<void> {
    const node = socket.deserializeAttachment() as NodeSession | null;
    await this.persistLeaseSamples(node ? [node] : []);
    if (node) this.recordActivity(node, "disconnect", 1);
    socket.close(1011, "presence transport error");
    this.broadcastSnapshot();
  }

  private snapshot(): NodeSession[] {
    return this.state.getWebSockets()
      .map((socket) => socket.deserializeAttachment() as NodeSession | null)
      .filter((node): node is NodeSession => node !== null)
      .map((node) => ({
        ...node,
        leaseActive: node.leaseActive ?? false,
        leaseActiveCells: node.leaseActiveCells ?? 0,
        leaseActiveMs: node.leaseActiveMs ?? 0,
        leaseClassAWrites: node.leaseClassAWrites ?? 0,
        leaseClassBReads: node.leaseClassBReads ?? 0,
        leaseShadow: node.leaseShadow ?? null,
        activity: node.activity ?? { ...EMPTY_ACTIVITY },
      }))
      .sort((left, right) => left.nodeSessionId.localeCompare(right.nodeSessionId));
  }

  private broadcastSnapshot(): void {
    this.broadcast(JSON.stringify({ type: "presence", nodes: this.snapshot() }));
  }

  private broadcast(message: string): void {
    for (const socket of this.state.getWebSockets()) {
      try {
        socket.send(message);
      } catch {
        // A close/error callback removes stale sockets. Presence is advisory;
        // one broken dashboard update must not affect another node.
      }
    }
  }

  private recordActivityDeltas(
    node: NodeSession,
    previous: ActivityCounters,
    next: ActivityCounters,
  ): void {
    const observations: Array<[ActivityKind, number]> = [
      ["acquire", next.acquired - previous.acquired],
      ["proxy", next.proxied - previous.proxied],
      ["lease_expiry", next.expiredOwnerLeases - previous.expiredOwnerLeases],
      ["restore", next.restored - previous.restored],
      ["epoch", next.advancedEpochs - previous.advancedEpochs],
    ];
    const events = observations
      .filter(([, count]) => count > 0)
      .map(([kind, count]) => this.appendActivity(node, kind, count));
    if (events.length) {
      this.broadcast(JSON.stringify({ type: "activity", events }));
    }
  }

  private recordActivity(
    node: NodeSession,
    kind: ActivityKind,
    count: number,
  ): void {
    const event = this.appendActivity(node, kind, count);
    this.broadcast(JSON.stringify({ type: "activity", events: [event] }));
  }

  private appendActivity(
    node: NodeSession,
    kind: ActivityKind,
    count: number,
  ): ActivityEvent {
    const event = {
      nodeSessionId: node.nodeSessionId,
      installationId: node.installationId,
      environmentId: node.environmentId,
      kind,
      count,
      observedAt: this.clock(),
    } satisfies ActivityEvent;
    this.activity.push(event);
    if (this.activity.length > MAX_ACTIVITY_EVENTS) {
      this.activity.splice(0, this.activity.length - MAX_ACTIVITY_EVENTS);
    }
    return event;
  }

  private async persistCurrentWindow(): Promise<void> {
    const now = this.clock();
    const windowStart = leaseSampleWindowStart(now);
    if (this.lastPersistedWindowStart === windowStart) return;
    this.lastPersistedWindowStart = windowStart;
    try {
      await persistLeaseSamples(this.env.DB, this.snapshot(), now);
    } catch (error) {
      if (this.lastPersistedWindowStart === windowStart) {
        this.lastPersistedWindowStart = null;
      }
      console.error("Could not persist advisory lease metrics", {
        error: error instanceof Error ? error.message : String(error),
      });
    }
  }

  private async persistLeaseSamples(nodes: NodeSession[]): Promise<void> {
    try {
      await persistLeaseSamples(this.env.DB, nodes, this.clock());
    } catch (error) {
      console.error("Could not persist final advisory lease metrics", {
        error: error instanceof Error ? error.message : String(error),
      });
    }
  }

  private async persistLazyLeaseShadow(
    node: NodeSession,
    value: PresenceMessage["lazy_lease_shadow"],
  ): Promise<void> {
    const batch = decodeLazyLeaseShadow(value);
    if (!batch) return;
    const priorSequence = this.persistedShadowSequence.get(node.nodeSessionId) ?? 0;
    const priorDropped = this.persistedShadowDropped.get(node.nodeSessionId) ?? 0;
    const decisions = batch.decisions.filter((decision) => decision.sequence > priorSequence);
    const dropped = batch.dropped > priorDropped ? batch.dropped : null;
    if (decisions.length === 0 && dropped === null) return;
    try {
      await persistLazyLeaseShadow(this.env.DB, node, decisions, dropped, this.clock());
      if (decisions.length) {
        this.persistedShadowSequence.set(
          node.nodeSessionId,
          decisions[decisions.length - 1].sequence,
        );
      }
      if (dropped !== null) {
        this.persistedShadowDropped.set(node.nodeSessionId, dropped);
      }
    } catch (error) {
      console.error("Could not persist advisory lazy-lease shadow evidence", {
        error: error instanceof Error ? error.message : String(error),
      });
    }
  }

  private deferFunnelStage(
    event: ProductFunnelEvent & {
      stage: "second_local_node" | "first_durable_cell";
    },
  ): void {
    const pending = event.stage === "second_local_node"
      ? this.secondLocalNodeFunnelPending
      : this.firstDurableCellFunnelPending;
    if (pending) return;
    if (event.stage === "second_local_node") {
      this.secondLocalNodeFunnelPending = true;
    } else {
      this.firstDurableCellFunnelPending = true;
    }
    const task = deferProductFunnelStage(this.state, this.env.DB, event);
    void task.then((result) => {
      if (result !== "failed") return;
      if (event.stage === "second_local_node") {
        this.secondLocalNodeFunnelPending = false;
      } else {
        this.firstDurableCellFunnelPending = false;
      }
    });
  }
}

export function hasSecondLocalNode(
  nodes: NodeSession[],
  installationId: string,
): boolean {
  return nodes.filter((node) => node.installationId === installationId).length >= 2;
}

function decodeNode(headers: Headers): NodeSession {
  const fleetId = requiredHeader(headers, "X-Cells-Fleet", 100);
  const nodeSessionId = requiredHeader(headers, "X-Cells-Node-Session", 100);
  const installationId = requiredHeader(headers, "X-Cells-Installation", 100);
  const environmentId = requiredHeader(headers, "X-Cells-Environment", 100);
  const advertise = requiredHeader(headers, "X-Cells-Advertise", 200);
  const listen = requiredHeader(headers, "X-Cells-Listen", 200);
  const version = requiredHeader(headers, "X-Cells-Version", 80);
  const now = Date.now();
  return {
    fleetId,
    nodeSessionId,
    installationId,
    environmentId,
    advertise,
    listen,
    version,
    connectedAt: now,
    updatedAt: now,
    serving: false,
    ownedCells: 0,
    leaseActive: false,
    leaseActiveCells: 0,
    leaseActiveMs: 0,
    leaseClassAWrites: 0,
    leaseClassBReads: 0,
    leaseShadow: null,
    activity: { ...EMPTY_ACTIVITY },
  };
}

function decodeLeaseShadow(
  value: PresenceMessage["lease_shadow"],
  leaseActive: boolean,
  nodeSessionId: string,
  advertise: string,
): LeaseShadowComparison | null {
  if (!value) return null;
  const bucketStatus = value.bucket_status;
  if (
    bucketStatus !== "live" &&
    bucketStatus !== "expired" &&
    bucketStatus !== "missing" &&
    bucketStatus !== "unavailable"
  ) {
    return null;
  }
  const checkedAt = boundedCounter(value.checked_at_ms, -1, Number.MAX_SAFE_INTEGER);
  if (checkedAt < 0) return null;
  const bucketNodeSessionId = optionalBoundedString(value.node, 100);
  const bucketAdvertise = optionalBoundedString(value.advertise, 200);
  const bucketExpiresAt = value.expires_ms === null || value.expires_ms === undefined
    ? null
    : boundedCounter(value.expires_ms, -1, Number.MAX_SAFE_INTEGER);
  if (bucketExpiresAt !== null && bucketExpiresAt < 0) return null;

  let agreement: LeaseShadowAgreement;
  let reason: LeaseShadowReason;
  if (bucketStatus === "unavailable") {
    agreement = "indeterminate";
    reason = "bucket_unavailable";
  } else if (!leaseActive) {
    agreement = bucketStatus === "live" ? "disagree" : "agree";
    reason = bucketStatus === "live"
      ? "presence_inactive_bucket_live"
      : "inactive_matches_no_live_bucket";
  } else if (bucketStatus !== "live") {
    agreement = "disagree";
    reason = "presence_active_bucket_not_live";
  } else if (bucketNodeSessionId !== nodeSessionId) {
    agreement = "disagree";
    reason = "node_identity_mismatch";
  } else if (bucketAdvertise !== advertise) {
    agreement = "disagree";
    reason = "advertise_mismatch";
  } else {
    agreement = "agree";
    reason = "active_matches_live_bucket";
  }

  return {
    bucketStatus,
    bucketNodeSessionId,
    bucketAdvertise,
    bucketExpiresAt,
    checkedAt,
    agreement,
    reason,
  };
}

function decodeActivity(
  value: PresenceMessage["activity"],
  previous: ActivityCounters,
): ActivityCounters {
  const monotonic = (candidate: unknown, fallback: number): number => {
    const decoded = boundedCounter(candidate, fallback, Number.MAX_SAFE_INTEGER);
    return decoded >= fallback ? decoded : fallback;
  };
  return {
    acquired: monotonic(value?.acquired, previous.acquired),
    proxied: monotonic(value?.proxied, previous.proxied),
    expiredOwnerLeases: monotonic(
      value?.expired_owner_leases,
      previous.expiredOwnerLeases,
    ),
    restored: monotonic(value?.restored, previous.restored),
    advancedEpochs: monotonic(
      value?.advanced_epochs,
      previous.advancedEpochs,
    ),
  };
}

export interface LazyLeaseShadowDecision {
  sequence: number;
  observedAt: number;
  snapshot: {
    mode: "shadow";
    activeCells: number;
    servingCells: number;
    idleMs: number;
    lingerMs: number;
    leaseActive: boolean;
    elapsedSinceOkMs: number;
    elapsedSinceRenewMs: number;
    ttlMs: number;
    shadowReleaseReported: boolean;
  };
  expected: {
    shadowRelease: true;
    authorityAction: "hold" | "renew" | "fence" | "no_lease";
  };
}

interface LazyLeaseShadowBatch {
  dropped: number;
  decisions: LazyLeaseShadowDecision[];
}

function decodeLazyLeaseShadow(value: unknown): LazyLeaseShadowBatch | null {
  if (!isRecord(value)) return null;
  const dropped = boundedCounter(value.dropped, -1, Number.MAX_SAFE_INTEGER);
  if (dropped < 0 || !Array.isArray(value.decisions)) return null;
  if (value.decisions.length > MAX_LAZY_SHADOW_DECISIONS) return null;
  const decisions: LazyLeaseShadowDecision[] = [];
  let priorSequence = 0;
  for (const candidate of value.decisions) {
    if (!isRecord(candidate) || !isRecord(candidate.snapshot) || !isRecord(candidate.expected)) {
      return null;
    }
    const sequence = boundedCounter(candidate.sequence, -1, Number.MAX_SAFE_INTEGER);
    const observedAt = boundedCounter(candidate.observed_at_ms, -1, Number.MAX_SAFE_INTEGER);
    const snapshot = candidate.snapshot;
    const expected = candidate.expected;
    const activeCells = boundedCounter(snapshot.active_cells, -1, 1_000_000);
    const servingCells = boundedCounter(snapshot.serving_cells, -1, 1_000_000);
    const idleMs = boundedCounter(snapshot.idle_ms, -1, Number.MAX_SAFE_INTEGER);
    const lingerMs = boundedCounter(snapshot.linger_ms, -1, Number.MAX_SAFE_INTEGER);
    const elapsedSinceOkMs = boundedCounter(
      snapshot.elapsed_since_ok_ms,
      -1,
      Number.MAX_SAFE_INTEGER,
    );
    const elapsedSinceRenewMs = boundedCounter(
      snapshot.elapsed_since_renew_ms,
      -1,
      Number.MAX_SAFE_INTEGER,
    );
    const ttlMs = boundedCounter(snapshot.ttl_ms, -1, Number.MAX_SAFE_INTEGER);
    const authorityAction = expected.authority_action;
    if (
      sequence <= priorSequence ||
      observedAt < 0 ||
      snapshot.mode !== "shadow" ||
      activeCells < 0 ||
      servingCells < 0 ||
      idleMs < 0 ||
      lingerMs < 0 ||
      typeof snapshot.lease_active !== "boolean" ||
      elapsedSinceOkMs < 0 ||
      elapsedSinceRenewMs < 0 ||
      ttlMs <= 0 ||
      typeof snapshot.shadow_release_reported !== "boolean" ||
      expected.shadow_release !== true ||
      (
        authorityAction !== "hold" &&
        authorityAction !== "renew" &&
        authorityAction !== "fence" &&
        authorityAction !== "no_lease"
      )
    ) {
      return null;
    }
    priorSequence = sequence;
    decisions.push({
      sequence,
      observedAt,
      snapshot: {
        mode: "shadow",
        activeCells,
        servingCells,
        idleMs,
        lingerMs,
        leaseActive: snapshot.lease_active,
        elapsedSinceOkMs,
        elapsedSinceRenewMs,
        ttlMs,
        shadowReleaseReported: snapshot.shadow_release_reported,
      },
      expected: {
        shadowRelease: true,
        authorityAction,
      },
    });
  }
  return { dropped, decisions };
}

export async function persistLazyLeaseShadow(
  db: D1Database,
  node: NodeSession,
  decisions: LazyLeaseShadowDecision[],
  dropped: number | null,
  receivedAt: number,
): Promise<void> {
  const statements = decisions.map((decision) =>
    db.prepare(
      `INSERT OR IGNORE INTO lazy_lease_shadow_events (
         fleet_id, environment_id, installation_id, node_session_id,
         sequence, observed_at, snapshot_json, expected_json
       ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
    ).bind(
      node.fleetId,
      node.environmentId,
      node.installationId,
      node.nodeSessionId,
      decision.sequence,
      decision.observedAt,
      JSON.stringify({
        mode: decision.snapshot.mode,
        active_cells: decision.snapshot.activeCells,
        serving_cells: decision.snapshot.servingCells,
        idle_ms: decision.snapshot.idleMs,
        linger_ms: decision.snapshot.lingerMs,
        lease_active: decision.snapshot.leaseActive,
        elapsed_since_ok_ms: decision.snapshot.elapsedSinceOkMs,
        elapsed_since_renew_ms: decision.snapshot.elapsedSinceRenewMs,
        ttl_ms: decision.snapshot.ttlMs,
        shadow_release_reported: decision.snapshot.shadowReleaseReported,
      }),
      JSON.stringify({
        shadow_release: decision.expected.shadowRelease,
        authority_action: decision.expected.authorityAction,
      }),
    )
  );
  if (dropped !== null && dropped > 0) {
    statements.push(
      db.prepare(
        `INSERT INTO lazy_lease_shadow_gaps (
           fleet_id, environment_id, installation_id, node_session_id,
           dropped_count, first_observed_at, last_observed_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(fleet_id, node_session_id) DO UPDATE SET
           environment_id = excluded.environment_id,
           installation_id = excluded.installation_id,
           dropped_count = MAX(
             lazy_lease_shadow_gaps.dropped_count,
             excluded.dropped_count
           ),
           last_observed_at = MAX(
             lazy_lease_shadow_gaps.last_observed_at,
             excluded.last_observed_at
           ),
           status = CASE
             WHEN excluded.dropped_count > lazy_lease_shadow_gaps.dropped_count
               THEN 'open'
             ELSE lazy_lease_shadow_gaps.status
           END,
           replacement_node_session_id = CASE
             WHEN excluded.dropped_count > lazy_lease_shadow_gaps.dropped_count
               THEN NULL
             ELSE lazy_lease_shadow_gaps.replacement_node_session_id
           END,
           resolved_at = CASE
             WHEN excluded.dropped_count > lazy_lease_shadow_gaps.dropped_count
               THEN NULL
             ELSE lazy_lease_shadow_gaps.resolved_at
           END,
           resolved_by = CASE
             WHEN excluded.dropped_count > lazy_lease_shadow_gaps.dropped_count
               THEN NULL
             ELSE lazy_lease_shadow_gaps.resolved_by
           END`,
      ).bind(
        node.fleetId,
        node.environmentId,
        node.installationId,
        node.nodeSessionId,
        dropped,
        receivedAt,
        receivedAt,
      ),
    );
  }
  if (statements.length) await db.batch(statements);
}

export function leaseSampleWindowStart(now: number): number {
  if (!Number.isSafeInteger(now) || now < 0) {
    throw new Error("lease sample time must be a non-negative integer");
  }
  return Math.floor(now / LEASE_SAMPLE_WINDOW_MS) * LEASE_SAMPLE_WINDOW_MS;
}

export async function persistLeaseSamples(
  db: D1Database,
  nodes: NodeSession[],
  observedAt: number,
): Promise<void> {
  if (nodes.length === 0) return;
  const windowStart = leaseSampleWindowStart(observedAt);
  const windowEnd = windowStart + LEASE_SAMPLE_WINDOW_MS;
  await db.batch(nodes.map((node) =>
    db.prepare(
      `INSERT INTO node_lease_samples (
         fleet_id, environment_id, installation_id, node_session_id,
         window_start, window_end, reported_active, reported_active_cells,
         lease_active_ms, class_a_writes, class_b_reads, observed_at
       ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
       ON CONFLICT(fleet_id, node_session_id, window_start) DO UPDATE SET
         environment_id = excluded.environment_id,
         installation_id = excluded.installation_id,
         window_end = excluded.window_end,
         reported_active = CASE
           WHEN excluded.observed_at >= node_lease_samples.observed_at
             THEN excluded.reported_active
           ELSE node_lease_samples.reported_active
         END,
         reported_active_cells = CASE
           WHEN excluded.observed_at >= node_lease_samples.observed_at
             THEN excluded.reported_active_cells
           ELSE node_lease_samples.reported_active_cells
         END,
         lease_active_ms = MAX(
           node_lease_samples.lease_active_ms,
           excluded.lease_active_ms
         ),
         class_a_writes = MAX(
           node_lease_samples.class_a_writes,
           excluded.class_a_writes
         ),
         class_b_reads = MAX(
           node_lease_samples.class_b_reads,
           excluded.class_b_reads
         ),
         observed_at = MAX(
           node_lease_samples.observed_at,
           excluded.observed_at
         )`,
    ).bind(
      node.fleetId,
      node.environmentId,
      node.installationId,
      node.nodeSessionId,
      windowStart,
      windowEnd,
      node.leaseActive ? 1 : 0,
      node.leaseActiveCells,
      node.leaseActiveMs,
      node.leaseClassAWrites,
      node.leaseClassBReads,
      observedAt,
    )
  ));
}

function boundedCounter(value: unknown, fallback: number, maximum: number): number {
  return Number.isSafeInteger(value) &&
      Number(value) >= 0 &&
      Number(value) <= maximum
    ? Number(value)
    : fallback;
}

function optionalBoundedString(value: unknown, maximum: number): string | null {
  return typeof value === "string" &&
      value.length > 0 &&
      value.length <= maximum &&
      !/[\r\n]/.test(value)
    ? value
    : null;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function requiredHeader(headers: Headers, name: string, max: number): string {
  const value = headers.get(name)?.trim();
  if (!value || value.length > max || /[\r\n]/.test(value)) {
    throw new Error(`invalid ${name}`);
  }
  return value;
}
