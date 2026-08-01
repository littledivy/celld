const MAX_BODY_BYTES = 16 * 1024;
const MAX_HISTORY_LIMIT = 1000;
const INITIAL_CHECKSUM = "cbf29ce484222325";
export const RETAINED_HEAP_BYTES = 100 * 1024;
export const DEPLOYMENT_MARKER = "release-lab-v3";
const textEncoder = new TextEncoder();

export class ChatRoom {
  constructor(state) {
    this.state = state;
    this.sql = state.storage.sql;
    this.retainedHeap = new Uint8Array(RETAINED_HEAP_BYTES);
    this.retainedHeap.fill(0xa5);
    this.ensureSchema();
  }

  async fetch(request) {
    try {
      const url = new URL(request.url);
      if (url.pathname.endsWith("/messages")) {
        return this.history(url);
      }
      if (url.pathname.endsWith("/verify")) {
        return Response.json(this.verify());
      }
      if (url.pathname.endsWith("/alarms")) {
        return await this.alarmStatus(url);
      }
      if (url.pathname.endsWith("/alarm")) {
        return await this.scheduleAlarm(request);
      }
      if (request.headers.get("Upgrade")?.toLowerCase() === "websocket") {
        return this.connect(request, url);
      }
      return Response.json({ error: "not_found" }, { status: 404 });
    } catch (error) {
      const body = clientErrorBody(error);
      return Response.json(body, { status: body.status });
    }
  }

  connect(_request, url) {
    const clientId = requiredIdentifier(url.searchParams.get("client_id"), "client_id");
    const after = boundedInteger(url.searchParams.get("after"), 0, Number.MAX_SAFE_INTEGER);
    const pair = new WebSocketPair();
    const server = pair[0];
    this.state.acceptWebSocket(server, [`client:${clientId}`]);
    server.serializeAttachment({ clientId });

    for (const message of this.messagesAfter(after, MAX_HISTORY_LIMIT)) {
      server.send(JSON.stringify({ type: "message", ...message, replay: true }));
    }
    const finalSequence = this.finalSequence();
    server.send(JSON.stringify({
      type: "ready",
      final_sequence: finalSequence,
      has_more: finalSequence > after + MAX_HISTORY_LIMIT,
    }));

    return new Response(null, { status: 101, webSocket: pair[1] });
  }

  webSocketMessage(socket, rawMessage) {
    let phase = "decode_message";
    try {
      if (typeof rawMessage !== "string") {
        throw new ClientError("binary messages are not supported", 400);
      }
      const input = parseClientMessage(rawMessage);
      phase = "deserialize_attachment";
      const attachment = socket.deserializeAttachment();
      const clientId = requiredIdentifier(attachment?.clientId, "client_id");
      phase = "append";
      const result = this.append(input.message_id, clientId, input.body);

      if (result.inserted) {
        phase = "encode_broadcast";
        const payload = JSON.stringify({ type: "message", ...result.message, replay: false });
        phase = "list_websockets";
        for (const peer of this.state.getWebSockets()) {
          phase = "send_broadcast";
          peer.send(payload);
        }
      } else {
        phase = "send_duplicate_ack";
        socket.send(JSON.stringify({
          type: "ack",
          duplicate: true,
          message: result.message,
        }));
      }
    } catch (error) {
      socket.send(JSON.stringify(clientErrorBody(error, phase)));
    }
  }

  async alarm() {
    const pending = await this.state.storage.get("scheduled_message");
    if (pending === undefined) return;
    if (pending.kind === "recurring") {
      await this.fireRecurringAlarm(pending);
      return;
    }
    const result = this.append(pending.message_id, "system", pending.body);
    await this.state.storage.delete("scheduled_message");
    if (result.inserted) {
      const payload = JSON.stringify({
        type: "message",
        ...result.message,
        replay: false,
        alarm: true,
      });
      for (const peer of this.state.getWebSockets()) {
        peer.send(payload);
      }
    }
  }

  history(url) {
    const after = boundedInteger(url.searchParams.get("after"), 0, Number.MAX_SAFE_INTEGER);
    const limit = boundedInteger(
      url.searchParams.get("limit"),
      100,
      MAX_HISTORY_LIMIT,
      1,
    );
    const messages = this.messagesAfter(after, limit);
    const finalSequence = this.finalSequence();
    return Response.json({
      messages,
      after,
      next_after: messages.at(-1)?.sequence ?? after,
      final_sequence: finalSequence,
      has_more: (messages.at(-1)?.sequence ?? after) < finalSequence,
    });
  }

  verify() {
    const row = this.sql.exec(
      `SELECT COUNT(*) AS count,
              COALESCE(MAX(sequence), 0) AS final_sequence
         FROM messages`,
    ).one();
    const final = this.sql.exec(
      `SELECT checksum
         FROM messages
        ORDER BY sequence DESC
        LIMIT 1`,
    ).toArray()[0];
    return {
      count: Number(row.count),
      final_sequence: Number(row.final_sequence),
      rolling_checksum: final?.checksum ?? INITIAL_CHECKSUM,
      retained_heap_bytes: this.retainedHeap.byteLength,
    };
  }

  async scheduleAlarm(request) {
    if (request.method !== "POST") {
      return Response.json({ error: "method_not_allowed" }, {
        status: 405,
        headers: { allow: "POST" },
      });
    }
    try {
      const input = await request.json().catch(() => {
        throw new ClientError("request body must be valid JSON", 400);
      });
      if (input.run_id !== undefined) {
        return await this.scheduleRecurringAlarm(input);
      }
      const messageId = requiredIdentifier(input.message_id, "message_id");
      const body = requiredBody(input.body);
      const now = Date.now();
      const scheduledAt = boundedInteger(
        input.scheduled_at_ms,
        now,
        Number.MAX_SAFE_INTEGER,
        now,
      );
      await this.state.storage.put("scheduled_message", {
        message_id: messageId,
        body,
      });
      await this.state.storage.setAlarm(scheduledAt);
      return Response.json({
        scheduled: true,
        message_id: messageId,
        scheduled_at_ms: scheduledAt,
      }, { status: 202 });
    } catch (error) {
      const body = clientErrorBody(error);
      return Response.json(body, { status: body.status });
    }
  }

  async scheduleRecurringAlarm(input) {
    const runId = requiredIdentifier(input.run_id, "run_id");
    const generations = boundedInteger(input.generations, 1, 10_000, 1);
    const intervalMs = boundedInteger(input.interval_ms, 1_000, 86_400_000, 100);
    const now = Date.now();
    const scheduledAt = boundedInteger(
      input.scheduled_at_ms,
      now,
      Number.MAX_SAFE_INTEGER,
      now,
    );
    await this.state.storage.put("scheduled_message", {
      kind: "recurring",
      run_id: runId,
      generation: 1,
      generations,
      interval_ms: intervalMs,
      scheduled_at_ms: scheduledAt,
    });
    await this.state.storage.setAlarm(scheduledAt);
    return Response.json({
      scheduled: true,
      run_id: runId,
      generations,
      interval_ms: intervalMs,
      scheduled_at_ms: scheduledAt,
    }, { status: 202 });
  }

  async fireRecurringAlarm(pending) {
    const firedAt = Date.now();
    const messageId = `${pending.run_id}:alarm:${pending.generation}`;
    const body = `${pending.run_id}:${pending.generation}:${pending.scheduled_at_ms}`;
    const result = this.append(messageId, "system", body);
    this.sql.exec(
      `INSERT OR IGNORE INTO alarm_firings
         (run_id, generation, scheduled_at_ms, fired_at_ms, message_id)
       VALUES (?, ?, ?, ?, ?)`,
      pending.run_id,
      pending.generation,
      pending.scheduled_at_ms,
      firedAt,
      messageId,
    );

    if (pending.generation < pending.generations) {
      const next = {
        ...pending,
        generation: pending.generation + 1,
        scheduled_at_ms: pending.scheduled_at_ms + pending.interval_ms,
      };
      await this.state.storage.put("scheduled_message", next);
      await this.state.storage.setAlarm(next.scheduled_at_ms);
    } else {
      await this.state.storage.delete("scheduled_message");
    }

    if (result.inserted) {
      const payload = JSON.stringify({
        type: "message",
        ...result.message,
        replay: false,
        alarm: true,
        alarm_run_id: pending.run_id,
        alarm_generation: pending.generation,
        alarm_scheduled_at_ms: pending.scheduled_at_ms,
        alarm_fired_at_ms: firedAt,
      });
      for (const peer of this.state.getWebSockets()) {
        peer.send(payload);
      }
    }
  }

  async alarmStatus(url) {
    const runId = requiredIdentifier(url.searchParams.get("run_id"), "run_id");
    const firings = this.sql.exec(
      `SELECT run_id, generation, scheduled_at_ms, fired_at_ms, message_id
         FROM alarm_firings
        WHERE run_id = ?
        ORDER BY generation`,
      runId,
    ).toArray().map((row) => ({
      run_id: String(row.run_id),
      generation: Number(row.generation),
      scheduled_at_ms: Number(row.scheduled_at_ms),
      fired_at_ms: Number(row.fired_at_ms),
      message_id: String(row.message_id),
    }));
    const pending = await this.state.storage.get("scheduled_message");
    return Response.json({
      run_id: runId,
      firings,
      pending: pending?.kind === "recurring" && pending.run_id === runId ? pending : null,
    });
  }

  append(messageId, clientId, body) {
    const existing = internalPhase("append_lookup", () =>
      this.sql.exec(
        `SELECT sequence, message_id, client_id, body, checksum
           FROM messages
          WHERE message_id = ?`,
        messageId,
      ).toArray()[0]);
    if (existing !== undefined) {
      if (existing.client_id !== clientId || existing.body !== body) {
        throw new ClientError("message_id was already used with different content", 409);
      }
      return { inserted: false, message: normalizeRow(existing) };
    }

    const previous = internalPhase("append_tail", () =>
      this.sql.exec(
        `SELECT sequence, checksum
           FROM messages
          ORDER BY sequence DESC
          LIMIT 1`,
      ).toArray()[0]);
    const sequence = previous === undefined ? 1 : Number(previous.sequence) + 1;
    const checksum = rollingChecksum(
      previous?.checksum ?? INITIAL_CHECKSUM,
      sequence,
      messageId,
      clientId,
      body,
    );
    internalPhase(
      "append_insert",
      () =>
        this.sql.exec(
          `INSERT INTO messages (sequence, message_id, client_id, body, checksum)
           VALUES (?, ?, ?, ?, ?)`,
          sequence,
          messageId,
          clientId,
          body,
          checksum,
        ),
    );
    return {
      inserted: true,
      message: { sequence, message_id: messageId, client_id: clientId, body, checksum },
    };
  }

  messagesAfter(after, limit) {
    return this.sql.exec(
      `SELECT sequence, message_id, client_id, body, checksum
         FROM messages
        WHERE sequence > ?
        ORDER BY sequence
        LIMIT ?`,
      after,
      limit,
    ).toArray().map(normalizeRow);
  }

  finalSequence() {
    return Number(
      this.sql.exec("SELECT COALESCE(MAX(sequence), 0) AS value FROM messages").one().value,
    );
  }

  ensureSchema() {
    this.sql.exec(
      `CREATE TABLE IF NOT EXISTS messages (
         sequence INTEGER PRIMARY KEY,
         message_id TEXT NOT NULL UNIQUE,
         client_id TEXT NOT NULL,
         body TEXT NOT NULL,
         checksum TEXT NOT NULL
       )`,
    );
    this.sql.exec(
      `CREATE TABLE IF NOT EXISTS alarm_firings (
         run_id TEXT NOT NULL,
         generation INTEGER NOT NULL,
         scheduled_at_ms INTEGER NOT NULL,
         fired_at_ms INTEGER NOT NULL,
         message_id TEXT NOT NULL,
         PRIMARY KEY (run_id, generation)
       )`,
    );
  }
}

export default {
  fetch(request, env) {
    try {
      const url = new URL(request.url);
      if (url.pathname === "/__version") {
        return Response.json({ deployment: DEPLOYMENT_MARKER });
      }
      const match = /^\/rooms\/([^/]+)(?:\/(messages|verify|alarm|alarms))?$/.exec(
        url.pathname,
      );
      if (match === null) {
        if (url.pathname === "/") return new Response(chatPage(), htmlHeaders());
        return Response.json({ error: "not_found" }, { status: 404 });
      }
      const room = decodeURIComponent(match[1]);
      requiredIdentifier(room, "room");
      return env.CHATROOM.get(env.CHATROOM.idFromName(room)).fetch(request);
    } catch (error) {
      const body = clientErrorBody(error);
      return Response.json(body, { status: body.status });
    }
  },
};

export function rollingChecksum(previous, sequence, messageId, clientId, body) {
  const input = JSON.stringify([previous, sequence, messageId, clientId, body]);
  let hash = 0xcbf29ce484222325n;
  for (const byte of textEncoder.encode(input)) {
    hash ^= BigInt(byte);
    hash = BigInt.asUintN(64, hash * 0x100000001b3n);
  }
  return hash.toString(16).padStart(16, "0");
}

function parseClientMessage(raw) {
  let value;
  try {
    value = JSON.parse(raw);
  } catch {
    throw new ClientError("message must be valid JSON", 400);
  }
  if (value?.type !== "message") {
    throw new ClientError("message type must be 'message'", 400);
  }
  return {
    message_id: requiredIdentifier(value.message_id, "message_id"),
    body: requiredBody(value.body),
  };
}

function requiredIdentifier(value, name) {
  if (
    typeof value !== "string" ||
    value.length < 1 ||
    value.length > 200 ||
    !/^[A-Za-z0-9._:@-]+$/.test(value)
  ) {
    throw new ClientError(`${name} is invalid`, 400);
  }
  return value;
}

function requiredBody(value) {
  if (typeof value !== "string" || textEncoder.encode(value).byteLength > MAX_BODY_BYTES) {
    throw new ClientError(`body must be a string of at most ${MAX_BODY_BYTES} bytes`, 400);
  }
  return value;
}

function boundedInteger(value, fallback, maximum, minimum = 0) {
  if (value === null || value === undefined) return fallback;
  const number = Number(value);
  if (!Number.isSafeInteger(number) || number < minimum || number > maximum) {
    throw new ClientError(`integer must be between ${minimum} and ${maximum}`, 400);
  }
  return number;
}

function normalizeRow(row) {
  return {
    sequence: Number(row.sequence),
    message_id: String(row.message_id),
    client_id: String(row.client_id),
    body: String(row.body),
    checksum: String(row.checksum),
  };
}

function clientErrorBody(error, fallbackPhase = "request") {
  if (error instanceof ClientError) {
    return { type: "error", error: error.message, status: error.status };
  }
  const failure = error instanceof InternalFailure
    ? error
    : new InternalFailure(fallbackPhase, error);
  return {
    type: "error",
    error: "internal_error",
    status: 500,
    phase: failure.phase,
    error_name: failure.errorName,
    detail: failure.detail,
  };
}

function internalPhase(phase, operation) {
  try {
    return operation();
  } catch (error) {
    if (error instanceof ClientError || error instanceof InternalFailure) throw error;
    throw new InternalFailure(phase, error);
  }
}

class ClientError extends Error {
  constructor(message, status) {
    super(message);
    this.status = status;
  }
}

class InternalFailure {
  constructor(phase, error) {
    this.phase = phase;
    this.errorName = error instanceof Error ? error.name : typeof error;
    this.detail = boundedErrorDetail(error);
  }
}

function boundedErrorDetail(error) {
  const detail = error instanceof Error ? error.message : String(error);
  return detail.replaceAll(/\s+/g, " ").slice(0, 256);
}

function htmlHeaders() {
  return { headers: { "content-type": "text/html; charset=utf-8" } };
}

function chatPage() {
  return `<!doctype html>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width">
<title>Cells chatroom</title>
<style>
  body { font: 16px system-ui; max-width: 46rem; margin: 3rem auto; padding: 0 1rem; }
  form { display: flex; gap: .5rem; } input { flex: 1; padding: .6rem; }
  button { padding: .6rem 1rem; } ol { padding-left: 2.5rem; }
  #status { color: #666; }
</style>
<h1>Cells chatroom</h1>
<p id="status">connecting…</p>
<ol id="messages"></ol>
<form><input id="body" maxlength="16384" autocomplete="off"><button>Send</button></form>
<script>
  const params = new URLSearchParams(location.search);
  const room = params.get("room") || "lobby";
  const client = crypto.randomUUID();
  const statusElement = document.querySelector("#status");
  const messagesElement = document.querySelector("#messages");
  const bodyInput = document.querySelector("#body");
  let cursor = Number(localStorage.getItem("cells-chat:" + room) || 0);
  const scheme = location.protocol === "https:" ? "wss:" : "ws:";
  const socket = new WebSocket(scheme + "//" + location.host + "/rooms/" +
    encodeURIComponent(room) + "?client_id=" + encodeURIComponent(client) + "&after=" + cursor);
  socket.onopen = () => statusElement.textContent = "connected to " + room;
  socket.onclose = () => statusElement.textContent = "disconnected";
  socket.onmessage = event => {
    const value = JSON.parse(event.data);
    if (value.type !== "message") return;
    cursor = value.sequence;
    localStorage.setItem("cells-chat:" + room, cursor);
    const item = document.createElement("li");
    item.textContent = value.client_id + ": " + value.body;
    messagesElement.append(item);
  };
  document.querySelector("form").onsubmit = event => {
    event.preventDefault();
    socket.send(JSON.stringify({
      type: "message",
      message_id: crypto.randomUUID(),
      body: bodyInput.value
    }));
    bodyInput.value = "";
  };
</script>`;
}
