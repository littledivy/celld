import { dirname } from "node:path";
import { RETAINED_HEAP_BYTES, rollingChecksum } from "./chatroom/index.js";

const INITIAL_CHECKSUM = "cbf29ce484222325";

interface LoadSocket {
  readyState: number;
  send(value: string): void;
  close(code?: number, reason?: string): void;
  terminate(): void;
  pause(): void;
  resume(): void;
  on(event: "message", listener: (data: { toString(): string }) => void): void;
  on(
    event: "close",
    listener: (code: number, reason: { toString(): string }) => void,
  ): void;
  on(event: "error", listener: (error: Error) => void): void;
  once(event: "open", listener: () => void): void;
  once(event: "error", listener: (error: Error) => void): void;
}

interface LoadSocketConstructor {
  new (url: string, options: { handshakeTimeout: number }): LoadSocket;
  CONNECTING: number;
  OPEN: number;
}

export interface SwarmOptions {
  ingresses: string[];
  rooms: number;
  clientsPerRoom: number;
  durationMs: number;
  connectRampMs: number;
  messageRate: number;
  payloadBytes: number;
  churnFraction: number;
  abruptFraction: number;
  duplicateFraction: number;
  idleRoomFraction: number;
  idleMs: number;
  slowClientFraction: number;
  slowPauseMs: number;
  alarmRoomFraction: number;
  seed: number;
  runPrefix: string;
  requestTimeoutMs: number;
  verifyConcurrency: number;
  shardIndex: number;
  shardCount: number;
  skipVerify: boolean;
  verificationDelayMs: number;
  manifestPath: string;
  manifestInputPath: string | null;
  resultsPath: string;
  generateOnly: boolean;
  startAtMs: number | null;
  startToleranceMs: number;
}

export interface TraceClient {
  index: number;
  id: string;
  room: string;
  slow: boolean;
}

export type TraceEvent =
  | {
    index: number;
    offset_ms: number;
    kind: "connect";
    client: number;
    ingress: number;
  }
  | {
    index: number;
    offset_ms: number;
    kind: "reconnect";
    client: number;
    ingress: number;
  }
  | {
    index: number;
    offset_ms: number;
    kind: "close";
    client: number;
  }
  | {
    index: number;
    offset_ms: number;
    kind: "drop";
    client: number;
  }
  | {
    index: number;
    offset_ms: number;
    kind: "send";
    client: number;
    message_id: string;
    body: string;
  }
  | {
    index: number;
    offset_ms: number;
    kind: "duplicate";
    client: number;
    message_id: string;
    body: string;
  }
  | {
    index: number;
    offset_ms: number;
    kind: "alarm";
    room: string;
    ingress: number;
    message_id: string;
    body: string;
    due_offset_ms: number;
  };

type DraftTraceEvent<T = TraceEvent> = T extends TraceEvent ? Omit<T, "index"> : never;

export interface TraceManifest {
  schema: 1;
  seed: number;
  generated_at: string;
  trace_checksum: string;
  shape: {
    rooms: number;
    clients_per_room: number;
    clients: number;
    duration_ms: number;
    connect_ramp_ms: number;
    message_rate_per_second: number;
    payload_bytes: number;
    churn_fraction: number;
    abrupt_fraction: number;
    duplicate_fraction: number;
    idle_room_fraction: number;
    idle_ms: number;
    slow_client_fraction: number;
    slow_pause_ms: number;
    alarm_room_fraction: number;
    retained_heap_bytes: number;
    run_prefix: string;
  };
  ingresses: string[];
  clients: TraceClient[];
  events: TraceEvent[];
}

interface ClientState {
  socket: LoadSocket | null;
  opening: Promise<void> | null;
  generation: number;
  cursor: number;
  checksum: string;
  connectedAt: number | null;
}

interface LedgerMessage {
  sequence: number;
  message_id: string;
  client_id: string;
  body: string;
  checksum: string;
}

interface HistoryPage {
  messages: LedgerMessage[];
  has_more: boolean;
}

interface VerifyPayload {
  count: number;
  final_sequence: number;
  rolling_checksum: string;
  retained_heap_bytes: number;
}

if (import.meta.main) {
  const options = parseOptions(Deno.args);
  const manifest = options.manifestInputPath === null
    ? generateManifest(options)
    : await readManifest(options.manifestInputPath, options.ingresses);
  if (options.manifestInputPath === null) {
    await writeJson(options.manifestPath, manifest);
  }
  if (options.generateOnly) {
    console.log(JSON.stringify({
      type: "generated",
      manifest: options.manifestPath,
      clients: manifest.clients.length,
      events: manifest.events.length,
      trace_checksum: manifest.trace_checksum,
    }));
  } else {
    const result = await runSwarm(manifest, options);
    if (!result.ok) Deno.exitCode = 3;
  }
}

export function generateManifest(
  options: SwarmOptions,
  generatedAt = new Date().toISOString(),
): TraceManifest {
  const random = xorshift32(options.seed);
  const clients: TraceClient[] = [];
  for (let room = 0; room < options.rooms; room++) {
    for (let position = 0; position < options.clientsPerRoom; position++) {
      const index = clients.length;
      clients.push({
        index,
        id: `client-${index}`,
        room: `${options.runPrefix}-room-${room}`,
        slow: random() < options.slowClientFraction,
      });
    }
  }

  const events: DraftTraceEvent[] = [];
  const initialIngress: number[] = [];
  for (const client of clients) {
    const ingress = Math.floor(random() * options.ingresses.length);
    initialIngress[client.index] = ingress;
    events.push({
      offset_ms: Math.floor(random() * options.connectRampMs),
      kind: "connect",
      client: client.index,
      ingress,
    });
  }

  const idleRooms = new Set<number>();
  const roomOrder = Array.from({ length: options.rooms }, (_, index) => index);
  shuffle(roomOrder, random);
  for (
    let index = 0;
    index < Math.floor(options.rooms * options.idleRoomFraction);
    index++
  ) {
    idleRooms.add(roomOrder[index]);
  }
  const idleStart = Math.max(
    options.connectRampMs + 100,
    Math.floor((options.durationMs - options.idleMs) / 2),
  );
  const idleEnd = Math.min(options.durationMs - 100, idleStart + options.idleMs);
  for (const client of clients) {
    const roomIndex = Math.floor(client.index / options.clientsPerRoom);
    if (idleRooms.has(roomIndex)) {
      events.push({ offset_ms: idleStart, kind: "close", client: client.index });
      events.push({
        offset_ms: idleEnd,
        kind: "reconnect",
        client: client.index,
        ingress: differentIngress(
          initialIngress[client.index],
          options.ingresses.length,
          random,
        ),
      });
      continue;
    }
    if (random() >= options.churnFraction) continue;
    const earliest = Math.min(options.durationMs - 200, options.connectRampMs + 100);
    const available = Math.max(1, options.durationMs - earliest - 200);
    const disconnectAt = earliest + Math.floor(random() * available * 0.7);
    const reconnectAt = Math.min(
      options.durationMs - 100,
      disconnectAt + 100 + Math.floor(random() * Math.min(5000, available * 0.3)),
    );
    events.push({
      offset_ms: disconnectAt,
      kind: random() < options.abruptFraction ? "drop" : "close",
      client: client.index,
    });
    events.push({
      offset_ms: reconnectAt,
      kind: "reconnect",
      client: client.index,
      ingress: differentIngress(
        initialIngress[client.index],
        options.ingresses.length,
        random,
      ),
    });
  }

  const alarmRooms = Array.from({ length: options.rooms }, (_, index) => index);
  shuffle(alarmRooms, random);
  const alarmAt = Math.max(options.connectRampMs, Math.floor(options.durationMs * 0.4));
  const alarmDue = Math.min(
    options.durationMs - 250,
    Math.max(alarmAt + 100, Math.floor(options.durationMs * 0.65)),
  );
  for (
    let index = 0;
    index < Math.floor(options.rooms * options.alarmRoomFraction);
    index++
  ) {
    const room = alarmRooms[index];
    const messageId = `s${options.seed}-alarm-r${room}`;
    events.push({
      offset_ms: alarmAt,
      kind: "alarm",
      room: `${options.runPrefix}-room-${room}`,
      ingress: Math.floor(random() * options.ingresses.length),
      message_id: messageId,
      body: `${messageId}:system`,
      due_offset_ms: alarmDue,
    });
  }

  const transitions = clients.map(() => [] as Array<{ offset: number; connected: boolean }>);
  for (const event of events) {
    if (event.kind === "connect" || event.kind === "reconnect") {
      transitions[event.client].push({ offset: event.offset_ms, connected: true });
    } else if (event.kind === "close" || event.kind === "drop") {
      transitions[event.client].push({ offset: event.offset_ms, connected: false });
    }
  }
  for (const clientTransitions of transitions) {
    clientTransitions.sort((a, b) => a.offset - b.offset);
  }

  let message = 0;
  let offset = options.connectRampMs;
  while (options.messageRate > 0) {
    offset += Math.max(1, Math.floor(exponential(random, options.messageRate) * 1000));
    if (offset >= options.durationMs) break;
    let client = -1;
    for (let attempt = 0; attempt < 64; attempt++) {
      const candidate = Math.floor(random() * clients.length);
      if (scheduledConnected(transitions[candidate], offset)) {
        client = candidate;
        break;
      }
    }
    if (client < 0) continue;
    const messageId = `s${options.seed}-c${client}-m${message}`;
    const body = fixedPayload(messageId, options.payloadBytes);
    events.push({
      offset_ms: offset,
      kind: "send",
      client,
      message_id: messageId,
      body,
    });
    if (random() < options.duplicateFraction) {
      const duplicateAt = Math.min(
        options.durationMs - 1,
        offset + 25 + Math.floor(random() * 225),
      );
      if (scheduledConnected(transitions[client], duplicateAt)) {
        events.push({
          offset_ms: duplicateAt,
          kind: "duplicate",
          client,
          message_id: messageId,
          body,
        });
      }
    }
    message++;
  }

  const ordered = events
    .sort((a, b) => a.offset_ms - b.offset_ms || eventOrder(a.kind) - eventOrder(b.kind))
    .map((event, index) => ({ ...event, index } as TraceEvent));
  const traceChecksum = fnv64(JSON.stringify({ clients, events: ordered }));
  return {
    schema: 1,
    seed: options.seed,
    generated_at: generatedAt,
    trace_checksum: traceChecksum,
    shape: {
      rooms: options.rooms,
      clients_per_room: options.clientsPerRoom,
      clients: clients.length,
      duration_ms: options.durationMs,
      connect_ramp_ms: options.connectRampMs,
      message_rate_per_second: options.messageRate,
      payload_bytes: options.payloadBytes,
      churn_fraction: options.churnFraction,
      abrupt_fraction: options.abruptFraction,
      duplicate_fraction: options.duplicateFraction,
      idle_room_fraction: options.idleRoomFraction,
      idle_ms: options.idleMs,
      slow_client_fraction: options.slowClientFraction,
      slow_pause_ms: options.slowPauseMs,
      alarm_room_fraction: options.alarmRoomFraction,
      retained_heap_bytes: RETAINED_HEAP_BYTES,
      run_prefix: options.runPrefix,
    },
    ingresses: options.ingresses,
    clients,
    events: ordered,
  };
}

async function runSwarm(manifest: TraceManifest, options: SwarmOptions) {
  const { default: webSocketPackage } = await import("npm:ws@8.18.3");
  const WebSocketClient = webSocketPackage as unknown as LoadSocketConstructor;
  await Deno.mkdir(dirname(options.resultsPath), { recursive: true });
  const output = await Deno.open(options.resultsPath, {
    create: true,
    write: true,
    truncate: true,
    mode: 0o600,
  });
  const encoder = new TextEncoder();
  const emit = (value: unknown) => output.writeSync(encoder.encode(`${JSON.stringify(value)}\n`));
  const states: ClientState[] = manifest.clients.map(() => ({
    socket: null,
    opening: null,
    generation: 0,
    cursor: 0,
    checksum: INITIAL_CHECKSUM,
    connectedAt: null,
  }));
  const errors: Record<string, number> = {};
  const durableObserved = new Set<string>();
  const transportSent = new Set<string>();
  const connectionLatenciesMs: number[] = [];
  let sendsWaitedForOpen = 0;
  const inFlight = new Set<Promise<void>>();
  let interrupted = false;
  const onSignal = () => interrupted = true;
  Deno.addSignalListener("SIGINT", onSignal);
  let startedWall = 0;
  let started = 0;

  const recordError = (name: string, detail: Record<string, unknown> = {}) => {
    errors[name] = (errors[name] ?? 0) + 1;
    emit({ type: "error", at_ms: Date.now() - startedWall, name, ...detail });
  };

  const clientContext = (clientIndex: number, ingressIndex?: number) => {
    const client = manifest.clients[clientIndex];
    return {
      client: clientIndex,
      room: client.room,
      ...(ingressIndex === undefined ? {} : {
        ingress: ingressIndex,
        ingress_url: manifest.ingresses[ingressIndex],
      }),
    };
  };

  const eventContext = (event: TraceEvent) =>
    "client" in event
      ? clientContext(
        event.client,
        "ingress" in event ? event.ingress : undefined,
      )
      : {
        room: event.room,
        ingress: event.ingress,
        ingress_url: manifest.ingresses[event.ingress],
      };

  const execute = async (event: TraceEvent) => {
    const launched = performance.now() - started;
    const base = {
      type: "event",
      event: event.index,
      kind: event.kind,
      ...eventContext(event),
      scheduled_ms: event.offset_ms,
      launched_ms: Math.round(launched),
      lateness_ms: Math.max(0, Math.round(launched - event.offset_ms)),
    };
    try {
      if (event.kind === "connect" || event.kind === "reconnect") {
        await connectClient(event.client, event.ingress, base);
      } else if (event.kind === "close" || event.kind === "drop") {
        disconnectClient(event.client, event.kind === "drop");
        emit({ ...base, ok: true });
      } else if (event.kind === "send" || event.kind === "duplicate") {
        const state = states[event.client];
        const waitStarted = performance.now();
        if (
          state.socket?.readyState === WebSocketClient.CONNECTING &&
          state.opening !== null
        ) {
          sendsWaitedForOpen++;
          await state.opening.catch(() => {});
        }
        const waitedForOpenMs = Math.round(performance.now() - waitStarted);
        const socket = state.socket;
        if (socket === null || socket.readyState !== WebSocketClient.OPEN) {
          recordError("send_without_open_socket", {
            event: event.index,
            ...eventContext(event),
          });
          emit({
            ...base,
            ok: false,
            outcome: "socket_not_open",
            waited_for_open_ms: waitedForOpenMs,
          });
          return;
        }
        socket.send(JSON.stringify({
          type: "message",
          message_id: event.message_id,
          body: event.body,
        }));
        transportSent.add(event.message_id);
        emit({
          ...base,
          ok: true,
          message_id: event.message_id,
          ...(waitedForOpenMs > 0 ? { waited_for_open_ms: waitedForOpenMs } : {}),
        });
      } else if (event.kind === "alarm") {
        const url = new URL(
          `/rooms/${encodeURIComponent(event.room)}/alarm`,
          withTrailingSlash(manifest.ingresses[event.ingress]),
        );
        const response = await fetch(url, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            message_id: event.message_id,
            body: event.body,
            scheduled_at_ms: startedWall + event.due_offset_ms,
          }),
          signal: AbortSignal.timeout(options.requestTimeoutMs),
        });
        if (!response.ok) {
          recordError("alarm_http_error", {
            room: event.room,
            status: response.status,
          });
        }
        emit({
          ...base,
          ok: response.ok,
          status: response.status,
          message_id: event.message_id,
          due_offset_ms: event.due_offset_ms,
        });
      }
    } catch (error) {
      recordError("event_exception", {
        event: event.index,
        ...eventContext(event),
        message: error instanceof Error ? error.message : String(error),
      });
      emit({ ...base, ok: false, outcome: "exception" });
    }
  };

  const connectClient = async (
    clientIndex: number,
    ingressIndex: number,
    base: Record<string, unknown>,
  ) => {
    const client = manifest.clients[clientIndex];
    const state = states[clientIndex];
    const context = clientContext(clientIndex, ingressIndex);
    disconnectClient(clientIndex, true);
    const generation = ++state.generation;
    const url = roomUrl(
      manifest.ingresses[ingressIndex],
      client.room,
      client.id,
      state.cursor,
    );
    const socket = new WebSocketClient(url, { handshakeTimeout: options.requestTimeoutMs });
    state.socket = socket;
    const connectStarted = performance.now();

    socket.on("message", (data: { toString(): string }) => {
      if (generation !== state.generation) return;
      try {
        const value = JSON.parse(data.toString());
        if (value.type === "message") {
          const sequence = Number(value.sequence);
          if (sequence !== state.cursor + 1) {
            recordError("sequence_gap", {
              ...context,
              expected: state.cursor + 1,
              received: sequence,
            });
            return;
          }
          const expected = rollingChecksum(
            state.checksum,
            sequence,
            String(value.message_id),
            String(value.client_id),
            String(value.body),
          );
          if (expected !== value.checksum) {
            recordError("message_checksum_mismatch", {
              ...context,
              sequence,
            });
            return;
          }
          state.cursor = sequence;
          state.checksum = expected;
          durableObserved.add(String(value.message_id));
        } else if (value.type === "ready" && value.has_more) {
          recordError("replay_truncated", {
            ...context,
            cursor: state.cursor,
            final_sequence: value.final_sequence,
          });
        } else if (value.type === "error") {
          recordError("server_error", {
            ...context,
            status: value.status,
            message: value.error,
            phase: value.phase,
            error_name: value.error_name,
            detail: value.detail,
          });
        }
      } catch (error) {
        recordError("invalid_server_message", {
          ...context,
          message: error instanceof Error ? error.message : String(error),
        });
      }
    });
    socket.on("close", (code: number, reason: { toString(): string }) => {
      if (generation !== state.generation) return;
      state.connectedAt = null;
      recordError("socket_closed", {
        ...context,
        code,
        reason: reason.toString(),
      });
    });
    socket.on("error", (error: Error) => {
      if (generation === state.generation) {
        recordError("socket_error", { ...context, message: error.message });
      }
    });
    const opening = new Promise<void>((resolve, reject) => {
      const timeout = setTimeout(
        () => reject(new Error("websocket open timeout")),
        options.requestTimeoutMs,
      );
      socket.once("open", () => {
        clearTimeout(timeout);
        state.connectedAt = Date.now();
        const connectMs = Math.round(performance.now() - connectStarted);
        connectionLatenciesMs.push(connectMs);
        if (client.slow) {
          socket.pause();
          setTimeout(() => {
            if (generation === state.generation && state.socket === socket) socket.resume();
          }, options.slowPauseMs);
        }
        emit({ ...base, ok: true, ingress: ingressIndex, connect_ms: connectMs });
        resolve();
      });
      socket.once("error", (error: Error) => {
        clearTimeout(timeout);
        reject(error);
      });
    });
    state.opening = opening;
    try {
      await opening;
    } catch (error) {
      if (generation !== state.generation) {
        emit({ ...base, ok: true, outcome: "superseded" });
        return;
      }
      if (state.socket === socket) state.socket = null;
      socket.terminate();
      throw error;
    } finally {
      if (state.opening === opening) state.opening = null;
    }
  };

  const disconnectClient = (clientIndex: number, abrupt: boolean) => {
    const state = states[clientIndex];
    const socket = state.socket;
    state.socket = null;
    state.opening = null;
    state.connectedAt = null;
    state.generation++;
    if (socket === null) return;
    if (abrupt) socket.terminate();
    else socket.close(1000, "trace");
  };

  const shardEvents = manifest.events.filter((event) =>
    eventShard(event, options.shardCount) === options.shardIndex
  );
  emit({
    type: "shard_ready",
    events: shardEvents.length,
    start_at: options.startAtMs === null ? null : new Date(options.startAtMs).toISOString(),
  });
  if (options.startAtMs !== null) {
    const wait = options.startAtMs - Date.now();
    if (wait > 0) await delay(wait);
  }
  const clockNow = Date.now();
  startedWall = options.startAtMs ?? clockNow;
  started = performance.now() - (clockNow - startedWall);
  const startLatenessMs = Math.max(0, clockNow - startedWall);
  emit({
    type: "run_start",
    at: new Date(startedWall).toISOString(),
    actual_start_at: new Date(clockNow).toISOString(),
    start_lateness_ms: startLatenessMs,
    trace_checksum: manifest.trace_checksum,
    clients: manifest.clients.length,
    total_events: manifest.events.length,
    shard_index: options.shardIndex,
    shard_count: options.shardCount,
  });
  if (
    options.startAtMs !== null &&
    startLatenessMs > options.startToleranceMs
  ) {
    recordError("late_shard_start", {
      start_lateness_ms: startLatenessMs,
      tolerance_ms: options.startToleranceMs,
    });
  }
  for (const event of shardEvents) {
    if (interrupted) break;
    const wait = started + event.offset_ms - performance.now();
    if (wait > 0) await delay(wait);
    const task = execute(event).finally(() => inFlight.delete(task));
    inFlight.add(task);
  }
  await Promise.allSettled(inFlight);
  const holdWait = remainingWorkloadMs(
    started,
    manifest.shape.duration_ms,
    performance.now(),
  );
  if (!interrupted && holdWait > 0) await delay(holdWait);
  const openSocketsAtHoldEnd =
    states.filter((state) => state.socket?.readyState === WebSocketClient.OPEN).length;
  emit({
    type: "hold_complete",
    at_ms: Date.now() - startedWall,
    open_sockets: openSocketsAtHoldEnd,
    expected_sockets: shardEvents.filter((event) => event.kind === "connect").length,
  });
  await delay(options.verificationDelayMs);
  for (let index = 0; index < states.length; index++) disconnectClient(index, true);

  const verification = options.skipVerify
    ? { ok: true, rooms: 0, messages: 0 }
    : await verifyRooms(manifest, options, durableObserved, recordError);
  const summary = {
    type: "summary",
    ok: !interrupted && Object.keys(errors).length === 0 && verification.ok,
    interrupted,
    duration_ms: Date.now() - startedWall,
    trace_checksum: manifest.trace_checksum,
    shard_index: options.shardIndex,
    shard_count: options.shardCount,
    transport_sent_message_ids: transportSent.size,
    observed_durable_message_ids: durableObserved.size,
    connection_opens: connectionLatenciesMs.length,
    open_sockets_at_hold_end: openSocketsAtHoldEnd,
    connection_latency_ms: distribution(connectionLatenciesMs),
    sends_waited_for_open: sendsWaitedForOpen,
    rooms_verified: verification.rooms,
    durable_messages: verification.messages,
    retained_heap_bytes: RETAINED_HEAP_BYTES,
    errors,
  };
  emit(summary);
  output.close();
  Deno.removeSignalListener("SIGINT", onSignal);
  console.log(JSON.stringify(summary));
  return summary;
}

async function verifyRooms(
  manifest: TraceManifest,
  options: SwarmOptions,
  durableObserved: Set<string>,
  recordError: (name: string, detail?: Record<string, unknown>) => void,
) {
  const manifestIds = durableMessageIds(manifest);
  const verifiedIds = new Set<string>();
  const roomNames = [...new Set(manifest.clients.map((client) => client.room))];
  let messageCount = 0;
  let verified = 0;
  await mapLimit(roomNames, options.verifyConcurrency, async (room, index) => {
    let cursor = 0;
    let checksum = INITIAL_CHECKSUM;
    let count = 0;
    const ingress = manifest.ingresses[index % manifest.ingresses.length];
    while (true) {
      const url = new URL(
        `/rooms/${encodeURIComponent(room)}/messages`,
        withTrailingSlash(ingress),
      );
      url.searchParams.set("after", String(cursor));
      url.searchParams.set("limit", "1000");
      const response = await fetch(url, {
        signal: AbortSignal.timeout(options.requestTimeoutMs),
      });
      if (!response.ok) throw new Error(`history ${room}: HTTP ${response.status}`);
      const page = await response.json() as HistoryPage;
      for (const raw of page.messages) {
        if (raw.sequence !== cursor + 1) {
          recordError("verify_sequence_gap", { room, expected: cursor + 1, got: raw.sequence });
        }
        const expected = rollingChecksum(
          checksum,
          raw.sequence,
          raw.message_id,
          raw.client_id,
          raw.body,
        );
        if (expected !== raw.checksum) {
          recordError("verify_checksum_mismatch", { room, sequence: raw.sequence });
        }
        if (!manifestIds.has(raw.message_id)) {
          recordError("untraced_durable_message", { room, message_id: raw.message_id });
        }
        if (verifiedIds.has(raw.message_id)) {
          recordError("duplicate_durable_message_id", { room, message_id: raw.message_id });
        }
        verifiedIds.add(raw.message_id);
        cursor = raw.sequence;
        checksum = raw.checksum;
        count++;
      }
      if (!page.has_more) break;
      if (page.messages.length === 0) {
        recordError("empty_history_page", { room, cursor });
        break;
      }
    }
    const verifyUrl = new URL(
      `/rooms/${encodeURIComponent(room)}/verify`,
      withTrailingSlash(ingress),
    );
    const response = await fetch(verifyUrl, {
      signal: AbortSignal.timeout(options.requestTimeoutMs),
    });
    if (!response.ok) throw new Error(`verify ${room}: HTTP ${response.status}`);
    const endpoint = await response.json() as VerifyPayload;
    if (
      endpoint.count !== count ||
      endpoint.final_sequence !== cursor ||
      endpoint.rolling_checksum !== checksum ||
      endpoint.retained_heap_bytes !== RETAINED_HEAP_BYTES
    ) {
      recordError("verify_endpoint_mismatch", { room, cursor, count, checksum, endpoint });
    }
    messageCount += count;
    verified++;
  }).then((failures) => {
    for (const { error, value: room } of failures) {
      recordError("verification_exception", {
        room,
        message: error instanceof Error ? error.message : String(error),
      });
    }
  });
  for (const messageId of durableObserved) {
    if (!manifestIds.has(messageId)) {
      recordError("observed_untraced_message", { message_id: messageId });
    }
    if (!verifiedIds.has(messageId)) {
      recordError("observed_not_durable", { message_id: messageId });
    }
  }
  for (const messageId of missingDurableMessageIds(manifestIds, verifiedIds)) {
    recordError("traced_message_not_durable", { message_id: messageId });
  }
  return {
    ok: verified === roomNames.length,
    rooms: verified,
    messages: messageCount,
  };
}

export function durableMessageIds(manifest: TraceManifest): Set<string> {
  return new Set(
    manifest.events.flatMap((event) =>
      event.kind === "send" || event.kind === "duplicate" || event.kind === "alarm"
        ? [event.message_id]
        : []
    ),
  );
}

export function missingDurableMessageIds(
  expected: ReadonlySet<string>,
  verified: ReadonlySet<string>,
): string[] {
  return [...expected].filter((messageId) => !verified.has(messageId)).sort();
}

function distribution(values: number[]) {
  if (values.length === 0) return null;
  const sorted = [...values].sort((left, right) => left - right);
  const percentile = (fraction: number) =>
    sorted[Math.max(0, Math.ceil(sorted.length * fraction) - 1)];
  return {
    p50: percentile(0.50),
    p95: percentile(0.95),
    p99: percentile(0.99),
    max: sorted[sorted.length - 1],
  };
}

export function parseOptions(args: string[]): SwarmOptions {
  const options: SwarmOptions = {
    ingresses: [],
    rooms: 100,
    clientsPerRoom: 2,
    durationMs: 60_000,
    connectRampMs: 10_000,
    messageRate: 20,
    payloadBytes: 128,
    churnFraction: 0.1,
    abruptFraction: 0.25,
    duplicateFraction: 0.05,
    idleRoomFraction: 0.1,
    idleMs: 10_000,
    slowClientFraction: 0.02,
    slowPauseMs: 2_000,
    alarmRoomFraction: 0.01,
    seed: 1,
    runPrefix: "run-1",
    requestTimeoutMs: 10_000,
    verifyConcurrency: 16,
    shardIndex: 0,
    shardCount: 1,
    skipVerify: false,
    verificationDelayMs: 2_000,
    manifestPath: ".state/swarm-manifest.json",
    manifestInputPath: null,
    resultsPath: ".state/swarm-results.jsonl",
    generateOnly: false,
    startAtMs: null,
    startToleranceMs: 1_000,
  };
  let runPrefixExplicit = false;
  for (let index = 0; index < args.length; index++) {
    const flag = args[index];
    const value = () => {
      const result = args[++index];
      if (result === undefined) throw new Error(`${flag} requires a value`);
      return result;
    };
    switch (flag) {
      case "--ingress":
        options.ingresses.push(value());
        break;
      case "--rooms":
        options.rooms = positiveInteger(value(), flag);
        break;
      case "--clients-per-room":
        options.clientsPerRoom = positiveInteger(value(), flag);
        break;
      case "--duration-seconds":
        options.durationMs = positiveNumber(value(), flag) * 1000;
        break;
      case "--connect-ramp-seconds":
        options.connectRampMs = nonnegativeNumber(value(), flag) * 1000;
        break;
      case "--message-rate":
        options.messageRate = nonnegativeNumber(value(), flag);
        break;
      case "--payload-bytes":
        options.payloadBytes = positiveInteger(value(), flag);
        break;
      case "--churn-fraction":
        options.churnFraction = fraction(value(), flag);
        break;
      case "--abrupt-fraction":
        options.abruptFraction = fraction(value(), flag);
        break;
      case "--duplicate-fraction":
        options.duplicateFraction = fraction(value(), flag);
        break;
      case "--idle-room-fraction":
        options.idleRoomFraction = fraction(value(), flag);
        break;
      case "--idle-seconds":
        options.idleMs = nonnegativeNumber(value(), flag) * 1000;
        break;
      case "--slow-client-fraction":
        options.slowClientFraction = fraction(value(), flag);
        break;
      case "--slow-pause-ms":
        options.slowPauseMs = positiveInteger(value(), flag);
        break;
      case "--alarm-room-fraction":
        options.alarmRoomFraction = fraction(value(), flag);
        break;
      case "--seed":
        options.seed = positiveInteger(value(), flag);
        break;
      case "--run-prefix":
        options.runPrefix = value();
        runPrefixExplicit = true;
        break;
      case "--request-timeout-ms":
        options.requestTimeoutMs = positiveInteger(value(), flag);
        break;
      case "--verify-concurrency":
        options.verifyConcurrency = positiveInteger(value(), flag);
        break;
      case "--shard-index":
        options.shardIndex = nonnegativeInteger(value(), flag);
        break;
      case "--shard-count":
        options.shardCount = positiveInteger(value(), flag);
        break;
      case "--skip-verify":
        options.skipVerify = true;
        break;
      case "--verification-delay-seconds":
        options.verificationDelayMs = nonnegativeNumber(value(), flag) * 1000;
        break;
      case "--manifest":
        options.manifestPath = value();
        break;
      case "--manifest-input":
        options.manifestInputPath = value();
        break;
      case "--results":
        options.resultsPath = value();
        break;
      case "--generate-only":
        options.generateOnly = true;
        break;
      case "--start-at": {
        const raw = value();
        const parsed = Date.parse(raw);
        if (!Number.isFinite(parsed)) {
          throw new Error("--start-at must be an ISO-8601 timestamp");
        }
        options.startAtMs = parsed;
        break;
      }
      case "--start-tolerance-ms":
        options.startToleranceMs = nonnegativeInteger(value(), flag);
        break;
      default:
        throw new Error(`unknown option: ${flag}`);
    }
  }
  if (options.ingresses.length === 0 && options.manifestInputPath === null) {
    throw new Error("at least one --ingress is required");
  }
  if (options.generateOnly && options.manifestInputPath !== null) {
    throw new Error("--generate-only cannot be used with --manifest-input");
  }
  if (options.connectRampMs >= options.durationMs) {
    throw new Error("--connect-ramp-seconds must be less than --duration-seconds");
  }
  if (options.idleMs >= options.durationMs - options.connectRampMs) {
    throw new Error("--idle-seconds leaves no connected measurement interval");
  }
  if (options.slowPauseMs >= options.durationMs) {
    throw new Error("--slow-pause-ms must be less than --duration-seconds");
  }
  if (options.payloadBytes > 16 * 1024) throw new Error("--payload-bytes must be <= 16384");
  if (options.shardIndex >= options.shardCount) {
    throw new Error("--shard-index must be less than --shard-count");
  }
  if (!runPrefixExplicit) options.runPrefix = `run-${options.seed}`;
  if (!/^[a-zA-Z0-9][a-zA-Z0-9_-]{0,95}$/.test(options.runPrefix)) {
    throw new Error(
      "--run-prefix must be 1-96 alphanumeric, underscore, or hyphen characters",
    );
  }
  return options;
}

export function remainingWorkloadMs(
  startedMs: number,
  durationMs: number,
  nowMs: number,
): number {
  if (
    !Number.isFinite(startedMs) ||
    !Number.isFinite(durationMs) ||
    durationMs < 0 ||
    !Number.isFinite(nowMs)
  ) {
    throw new Error("invalid workload timing");
  }
  return Math.max(0, startedMs + durationMs - nowMs);
}

export async function mapLimit<T>(
  values: T[],
  concurrency: number,
  operation: (value: T, index: number) => Promise<void>,
) {
  let next = 0;
  const failures: Array<{ error: unknown; value: T; index: number }> = [];
  await Promise.all(
    Array.from({ length: Math.min(concurrency, values.length) }, async () => {
      while (true) {
        const index = next++;
        if (index >= values.length) return;
        try {
          await operation(values[index], index);
        } catch (error) {
          failures.push({ error, value: values[index], index });
        }
      }
    }),
  );
  return failures.sort((left, right) => left.index - right.index);
}

function roomUrl(ingress: string, room: string, client: string, after: number) {
  const url = new URL(`/rooms/${encodeURIComponent(room)}`, withTrailingSlash(ingress));
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  url.searchParams.set("client_id", client);
  url.searchParams.set("after", String(after));
  return url.href;
}

function differentIngress(
  current: number,
  count: number,
  random: () => number,
) {
  if (count < 2) return current;
  return (current + 1 + Math.floor(random() * (count - 1))) % count;
}

function scheduledConnected(
  transitions: Array<{ offset: number; connected: boolean }>,
  offset: number,
) {
  let connected = false;
  for (const transition of transitions) {
    if (transition.offset > offset) break;
    connected = transition.connected;
  }
  return connected;
}

function eventOrder(kind: TraceEvent["kind"]) {
  if (kind === "close" || kind === "drop") return 0;
  if (kind === "connect" || kind === "reconnect") return 1;
  if (kind === "send") return 2;
  if (kind === "alarm") return 3;
  return 4;
}

function eventShard(event: TraceEvent, count: number) {
  if ("client" in event) return event.client % count;
  return Number(BigInt(`0x${fnv64(event.room)}`) % BigInt(count));
}

function xorshift32(seed: number) {
  let state = seed >>> 0;
  return () => {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    return (state >>> 0) / 0x1_0000_0000;
  };
}

function shuffle<T>(values: T[], random: () => number) {
  for (let index = values.length - 1; index > 0; index--) {
    const other = Math.floor(random() * (index + 1));
    [values[index], values[other]] = [values[other], values[index]];
  }
}

function exponential(random: () => number, rate: number) {
  return -Math.log(1 - random()) / rate;
}

function fixedPayload(seed: string, bytes: number) {
  const chunk = `${seed}|`;
  return chunk.repeat(Math.ceil(bytes / chunk.length)).slice(0, bytes);
}

function fnv64(value: string) {
  let hash = 0xcbf29ce484222325n;
  for (const byte of new TextEncoder().encode(value)) {
    hash ^= BigInt(byte);
    hash = BigInt.asUintN(64, hash * 0x100000001b3n);
  }
  return hash.toString(16).padStart(16, "0");
}

function positiveInteger(value: string, flag: string) {
  const result = Number(value);
  if (!Number.isSafeInteger(result) || result <= 0) throw new Error(`${flag} must be > 0`);
  return result;
}

function nonnegativeInteger(value: string, flag: string) {
  const result = Number(value);
  if (!Number.isSafeInteger(result) || result < 0) throw new Error(`${flag} must be >= 0`);
  return result;
}

function positiveNumber(value: string, flag: string) {
  const result = Number(value);
  if (!Number.isFinite(result) || result <= 0) throw new Error(`${flag} must be > 0`);
  return result;
}

function nonnegativeNumber(value: string, flag: string) {
  const result = Number(value);
  if (!Number.isFinite(result) || result < 0) throw new Error(`${flag} must be >= 0`);
  return result;
}

function fraction(value: string, flag: string) {
  const result = Number(value);
  if (!Number.isFinite(result) || result < 0 || result > 1) {
    throw new Error(`${flag} must be between 0 and 1`);
  }
  return result;
}

function withTrailingSlash(value: string) {
  return value.endsWith("/") ? value : `${value}/`;
}

function delay(milliseconds: number) {
  return new Promise((resolve) => setTimeout(resolve, milliseconds));
}

export async function readManifest(
  path: string,
  requestedIngresses: string[],
): Promise<TraceManifest> {
  const value = JSON.parse(await Deno.readTextFile(path)) as unknown;
  if (
    typeof value !== "object" || value === null ||
    (value as { schema?: unknown }).schema !== 1
  ) {
    throw new Error(`invalid trace manifest schema: ${path}`);
  }
  const manifest = value as TraceManifest;
  if (
    !Array.isArray(manifest.clients) ||
    !Array.isArray(manifest.events) ||
    !Array.isArray(manifest.ingresses) ||
    manifest.ingresses.length === 0 ||
    !manifest.ingresses.every((ingress) => typeof ingress === "string") ||
    typeof manifest.shape !== "object" ||
    manifest.shape === null ||
    !Number.isSafeInteger(manifest.shape.duration_ms) ||
    manifest.shape.duration_ms <= 0
  ) {
    throw new Error(`invalid trace manifest shape: ${path}`);
  }
  if (
    requestedIngresses.length > 0 &&
    JSON.stringify(requestedIngresses) !== JSON.stringify(manifest.ingresses)
  ) {
    throw new Error("--ingress values do not match --manifest-input");
  }
  for (let index = 0; index < manifest.clients.length; index++) {
    const client = manifest.clients[index];
    if (
      client.index !== index ||
      typeof client.id !== "string" ||
      typeof client.room !== "string" ||
      typeof client.slow !== "boolean"
    ) {
      throw new Error(`invalid trace client ${index}: ${path}`);
    }
  }
  for (let index = 0; index < manifest.events.length; index++) {
    const event = manifest.events[index];
    if (
      event.index !== index ||
      !Number.isSafeInteger(event.offset_ms) ||
      event.offset_ms < 0 ||
      event.offset_ms >= manifest.shape.duration_ms ||
      (index > 0 && manifest.events[index - 1].offset_ms > event.offset_ms)
    ) {
      throw new Error(`invalid trace event ${index}: ${path}`);
    }
    if (
      "client" in event &&
      (!Number.isSafeInteger(event.client) ||
        event.client < 0 ||
        event.client >= manifest.clients.length)
    ) {
      throw new Error(`invalid trace event client ${index}: ${path}`);
    }
    if (
      "ingress" in event &&
      (!Number.isSafeInteger(event.ingress) ||
        event.ingress < 0 ||
        event.ingress >= manifest.ingresses.length)
    ) {
      throw new Error(`invalid trace event ingress ${index}: ${path}`);
    }
  }
  const checksum = fnv64(JSON.stringify({
    clients: manifest.clients,
    events: manifest.events,
  }));
  if (manifest.trace_checksum !== checksum) {
    throw new Error(
      `trace manifest checksum mismatch: expected ${manifest.trace_checksum}, got ${checksum}`,
    );
  }
  return manifest;
}

async function writeJson(path: string, value: unknown) {
  await Deno.mkdir(dirname(path), { recursive: true });
  await Deno.writeTextFile(path, `${JSON.stringify(value, null, 2)}\n`, { mode: 0o600 });
}
