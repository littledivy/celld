/// <reference path="../worker-configuration.d.ts" />

export interface NodeSession {
  fleetId: string;
  nodeSessionId: string;
  installationId: string;
  environmentId: string;
  advertise: string;
  listen: string;
  version: string;
  capabilities?: string[];
  hostname?: string | null;
  os?: string | null;
  arch?: string | null;
  connectedAt: number;
  updatedAt: number;
  serving: boolean;
  ownedCells: number;
  cells?: ActiveCell[];
  cellsAvailable?: boolean;
  cellsTruncated?: boolean;
  leaseActive: boolean;
  leaseActiveCells: number;
  leaseActiveMs: number;
  leaseClassAWrites: number;
  leaseClassBReads: number;
  leaseShadow: LeaseShadowComparison | null;
  activity: ActivityCounters;
}

export interface ActiveCell {
  id: string;
  epoch: number;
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
  type?: unknown;
  request_id?: unknown;
  ok?: unknown;
  result?: unknown;
  error?: unknown;
  serving?: unknown;
  owned_cells?: unknown;
  cells?: unknown;
  cells_truncated?: unknown;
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
}

type ExplorerOperation = "list_cells" | "inspect_cell";

interface ExplorerRequest {
  operation?: ExplorerOperation;
  cursor?: string | null;
  cell_id?: string;
  table?: string | null;
  target_node_session_id?: string;
}

interface ExplorerResponse {
  ok: boolean;
  result?: unknown;
  error?: string;
}

const LEASE_SAMPLE_WINDOW_MS = 5 * 60 * 1000;
const MAX_ACTIVITY_EVENTS = 100;
const MAX_PRESENCE_MESSAGE_BYTES = 16 * 1024;
const MAX_EXPLORER_MESSAGE_BYTES = 128 * 1024;
const EXPLORER_TIMEOUT_MS = 8_000;
const MAX_EXPLORER_ATTEMPTS = 3;
const MAX_ACTIVE_CELLS = 50;
const MAX_ACTIVE_CELL_ID_LENGTH = 200;
const EMPTY_ACTIVITY: ActivityCounters = {
  acquired: 0,
  proxied: 0,
  expiredOwnerLeases: 0,
  restored: 0,
  advancedEpochs: 0,
};

function validExplorerRequest(request: ExplorerRequest): boolean {
  if (request.operation === "list_cells") {
    return (request.cursor === undefined || request.cursor === null ||
      (typeof request.cursor === "string" && request.cursor.length <= 2_048)) &&
      request.cell_id === undefined &&
      request.table === undefined &&
      request.target_node_session_id === undefined;
  }
  if (request.operation === "inspect_cell") {
    return typeof request.cell_id === "string" &&
      request.cell_id.length > 0 &&
      request.cell_id.length <= MAX_ACTIVE_CELL_ID_LENGTH &&
      (request.table === undefined || request.table === null ||
        (typeof request.table === "string" && request.table.length <= 200)) &&
      (request.target_node_session_id === undefined ||
        (typeof request.target_node_session_id === "string" &&
          request.target_node_session_id.length >= 8 &&
          request.target_node_session_id.length <= 100)) &&
      request.cursor === undefined;
  }
  return false;
}

function explorerErrorStatus(error: string | undefined): number {
  if (error === "cell_not_found" || error === "snapshot_not_found" || error === "table_not_found") {
    return 404;
  }
  if (error === "invalid_request") return 400;
  if (
    error === "no_connected_node" ||
    error === "no_compatible_node" ||
    error === "active_node_unavailable" ||
    error === "active_snapshot_unavailable" ||
    error === "node_transport_unavailable" ||
    error === "inspection_timed_out" ||
    error?.includes("disconnected") ||
    error?.includes("transport")
  ) {
    return 503;
  }
  return 502;
}

function retryableExplorerError(error: string | undefined): boolean {
  return error === "inspection_failed" ||
    error === "node_transport_unavailable" ||
    error === "inspection_timed_out" ||
    error?.includes("disconnected") === true ||
    error?.includes("transport") === true;
}

export class FleetPresence {
  private lastPersistedWindowStart: number | null = null;
  private readonly activity: ActivityEvent[] = [];
  private readonly explorerRequests = new Map<string, {
    socket: WebSocket;
    resolve: (response: ExplorerResponse) => void;
    timer: ReturnType<typeof setTimeout>;
  }>();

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
    if (request.method === "POST" && url.pathname === "/explorer") {
      return await this.explorer(request);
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
    return new Response(null, { status: 101, webSocket: client });
  }

  async webSocketMessage(socket: WebSocket, message: string | ArrayBuffer): Promise<void> {
    if (typeof message !== "string" || message.length > MAX_EXPLORER_MESSAGE_BYTES) return;
    const current = socket.deserializeAttachment() as NodeSession | null;
    if (!current) return;
    let update: PresenceMessage;
    try {
      update = JSON.parse(message) as PresenceMessage;
    } catch {
      return;
    }
    if (update.type === "explorer_response") {
      this.resolveExplorer(socket, update);
      return;
    }
    if (message.length > MAX_PRESENCE_MESSAGE_BYTES) return;
    const serving = typeof update.serving === "boolean" ? update.serving : current.serving;
    const ownedCells = boundedCounter(update.owned_cells, current.ownedCells, 1_000_000);
    const cells = update.cells === undefined
      ? current.cells ?? []
      : decodeActiveCells(update.cells);
    const cellsAvailable = update.cells === undefined
      ? current.cellsAvailable ?? false
      : Array.isArray(update.cells);
    const cellsTruncated = typeof update.cells_truncated === "boolean"
      ? update.cells_truncated
      : current.cellsTruncated ?? false;
    const lease = update.lease ?? {};
    const previousActivity = current.activity ?? EMPTY_ACTIVITY;
    const nextActivity = decodeActivity(update.activity, previousActivity);
    this.recordActivityDeltas(current, previousActivity, nextActivity);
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
    socket.serializeAttachment(
      {
        ...current,
        serving,
        ownedCells,
        cells,
        cellsAvailable,
        cellsTruncated,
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
    this.rejectExplorerRequests(socket, "celld disconnected during inspection");
    const node = socket.deserializeAttachment() as NodeSession | null;
    await this.persistLeaseSamples(node ? [node] : []);
    if (node) this.recordActivity(node, "disconnect", 1);
    socket.close();
    this.broadcastSnapshot();
  }

  async webSocketError(socket: WebSocket): Promise<void> {
    this.rejectExplorerRequests(socket, "celld transport failed during inspection");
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
        cells: node.cells ?? [],
        cellsAvailable: node.cellsAvailable ?? false,
        cellsTruncated: node.cellsTruncated ?? false,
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

  private async explorer(request: Request): Promise<Response> {
    let body: ExplorerRequest;
    try {
      body = await request.json() as ExplorerRequest;
    } catch {
      return Response.json({ error: "invalid_request" }, { status: 400 });
    }
    if (!validExplorerRequest(body)) {
      return Response.json({ error: "invalid_request" }, { status: 400 });
    }
    const targetNodeSessionId = body.target_node_session_id;
    const requiredCapability = targetNodeSessionId ? "sqlite-explorer-v2" : "sqlite-explorer-v1";
    const candidates = this.state.getWebSockets()
      .map((socket) => ({
        socket,
        node: socket.deserializeAttachment() as NodeSession | null,
      }))
      .filter((candidate): candidate is { socket: WebSocket; node: NodeSession } =>
        candidate.node !== null && candidate.node.serving &&
        candidate.node.capabilities?.includes(requiredCapability) === true &&
        (!targetNodeSessionId || candidate.node.nodeSessionId === targetNodeSessionId)
      )
      .sort((left, right) => right.node.updatedAt - left.node.updatedAt)
      .slice(0, MAX_EXPLORER_ATTEMPTS);
    if (!candidates.length) {
      return Response.json(
        { error: targetNodeSessionId ? "active_node_unavailable" : "no_compatible_node" },
        { status: 503 },
      );
    }
    let result: ExplorerResponse = { ok: false, error: "inspection_failed" };
    for (const candidate of candidates) {
      result = await this.requestExplorer(candidate.socket, body);
      if (result.ok || !retryableExplorerError(result.error)) break;
    }
    return Response.json(
      result,
      result.ok ? { status: 200 } : { status: explorerErrorStatus(result.error) },
    );
  }

  private async requestExplorer(
    socket: WebSocket,
    body: ExplorerRequest,
  ): Promise<ExplorerResponse> {
    const requestId = crypto.randomUUID();
    const response = new Promise<ExplorerResponse>((resolve) => {
      const timer = setTimeout(() => {
        this.explorerRequests.delete(requestId);
        resolve({ ok: false, error: "inspection_timed_out" });
      }, EXPLORER_TIMEOUT_MS);
      this.explorerRequests.set(requestId, {
        socket,
        resolve,
        timer,
      });
    });
    try {
      socket.send(JSON.stringify({
        type: "explorer_request",
        request_id: requestId,
        ...body,
      }));
    } catch {
      const pending = this.explorerRequests.get(requestId);
      if (pending) {
        clearTimeout(pending.timer);
        this.explorerRequests.delete(requestId);
      }
      return { ok: false, error: "node_transport_unavailable" };
    }
    return await response;
  }

  private resolveExplorer(socket: WebSocket, message: PresenceMessage): void {
    if (typeof message.request_id !== "string") return;
    const pending = this.explorerRequests.get(message.request_id);
    if (!pending || pending.socket !== socket) return;
    clearTimeout(pending.timer);
    this.explorerRequests.delete(message.request_id);
    if (message.ok === true) {
      pending.resolve({ ok: true, result: message.result });
      return;
    }
    pending.resolve({
      ok: false,
      error: typeof message.error === "string" ? message.error.slice(0, 200) : "inspection_failed",
    });
  }

  private rejectExplorerRequests(socket: WebSocket, error: string): void {
    for (const [requestId, pending] of this.explorerRequests) {
      if (pending.socket !== socket) continue;
      clearTimeout(pending.timer);
      this.explorerRequests.delete(requestId);
      pending.resolve({ ok: false, error });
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
    capabilities: decodeCapabilities(headers.get("X-Cells-Capabilities")),
    hostname: optionalBoundedString(headers.get("X-Cells-Hostname"), 100),
    os: optionalBoundedString(headers.get("X-Cells-OS"), 40),
    arch: optionalBoundedString(headers.get("X-Cells-Arch"), 40),
    connectedAt: now,
    updatedAt: now,
    serving: false,
    ownedCells: 0,
    cells: [],
    cellsAvailable: false,
    cellsTruncated: false,
    leaseActive: false,
    leaseActiveCells: 0,
    leaseActiveMs: 0,
    leaseClassAWrites: 0,
    leaseClassBReads: 0,
    leaseShadow: null,
    activity: { ...EMPTY_ACTIVITY },
  };
}

function decodeCapabilities(value: string | null): string[] {
  if (!value) return [];
  return [
    ...new Set(
      value.split(",")
        .map((capability) => capability.trim())
        .filter((capability) => /^[a-z0-9](?:[a-z0-9-]{0,62}[a-z0-9])?$/.test(capability)),
    ),
  ].sort().slice(0, 20);
}

export function decodeActiveCells(value: unknown): ActiveCell[] {
  if (!Array.isArray(value)) return [];
  const cells = new Map<string, ActiveCell>();
  for (const item of value.slice(0, MAX_ACTIVE_CELLS * 4)) {
    if (cells.size >= MAX_ACTIVE_CELLS) break;
    if (!item || typeof item !== "object") continue;
    const candidate = item as { id?: unknown; epoch?: unknown };
    const id = typeof candidate.id === "string" &&
        candidate.id.length > 0 &&
        candidate.id.length <= MAX_ACTIVE_CELL_ID_LENGTH &&
        ![...candidate.id].some((character) => {
          const code = character.codePointAt(0)!;
          return code < 32 || code === 127;
        })
      ? candidate.id
      : null;
    const epoch = boundedCounter(candidate.epoch, 0, Number.MAX_SAFE_INTEGER);
    if (!id || epoch < 1 || cells.has(id)) continue;
    cells.set(id, { id, epoch });
  }
  return [...cells.values()].sort((left, right) => left.id.localeCompare(right.id));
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

function requiredHeader(headers: Headers, name: string, max: number): string {
  const value = headers.get(name)?.trim();
  if (!value || value.length > max || /[\r\n]/.test(value)) {
    throw new Error(`invalid ${name}`);
  }
  return value;
}
