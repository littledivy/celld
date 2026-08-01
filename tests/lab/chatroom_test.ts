import { ChatRoom, RETAINED_HEAP_BYTES } from "./chatroom/index.js";

Deno.test("chatroom commits the preregistered retained heap", () => {
  const room = new ChatRoom({
    storage: {
      sql: {
        exec() {},
      },
    },
  });
  if (room.retainedHeap.byteLength !== RETAINED_HEAP_BYTES) {
    throw new Error(
      `expected ${RETAINED_HEAP_BYTES} retained bytes, got ${room.retainedHeap.byteLength}`,
    );
  }
  if (!room.retainedHeap.every((value) => value === 0xa5)) {
    throw new Error("retained heap pages were not initialized");
  }
});

Deno.test("chatroom reports the exact internal append phase", () => {
  const sent: string[] = [];
  const room = new ChatRoom({
    storage: {
      sql: {
        exec(query: string) {
          if (query.includes("CREATE TABLE")) return {};
          if (query.includes("WHERE message_id")) return rows([]);
          if (query.includes("ORDER BY sequence DESC")) return rows([]);
          if (query.includes("INSERT INTO messages")) {
            throw new Error("synthetic insert failure\nwith a second line");
          }
          throw new Error(`unexpected query: ${query}`);
        },
      },
    },
    getWebSockets() {
      return [];
    },
  });
  room.webSocketMessage(
    socket(sent),
    JSON.stringify({ type: "message", message_id: "m1", body: "hello" }),
  );

  const error = JSON.parse(sent.at(-1)!);
  assertEquals(error, {
    type: "error",
    error: "internal_error",
    status: 500,
    phase: "append_insert",
    error_name: "Error",
    detail: "synthetic insert failure with a second line",
  });
});

Deno.test("chatroom reports a stale peer send without losing the error phase", () => {
  const sent: string[] = [];
  const room = new ChatRoom({
    storage: {
      sql: {
        exec(query: string) {
          if (query.includes("CREATE TABLE") || query.includes("INSERT INTO messages")) return {};
          if (query.includes("WHERE message_id") || query.includes("ORDER BY sequence DESC")) {
            return rows([]);
          }
          throw new Error(`unexpected query: ${query}`);
        },
      },
    },
    getWebSockets() {
      return [{
        send() {
          throw new DOMException("WebSocket is not open", "InvalidStateError");
        },
      }];
    },
  });
  room.webSocketMessage(
    socket(sent),
    JSON.stringify({ type: "message", message_id: "m1", body: "hello" }),
  );

  const error = JSON.parse(sent.at(-1)!);
  assertEquals(error, {
    type: "error",
    error: "internal_error",
    status: 500,
    phase: "send_broadcast",
    error_name: "InvalidStateError",
    detail: "WebSocket is not open",
  });
});

function rows(values: unknown[]) {
  return {
    toArray() {
      return values;
    },
  };
}

function socket(sent: string[]) {
  return {
    deserializeAttachment() {
      return { clientId: "client-1" };
    },
    send(value: string) {
      sent.push(value);
    },
  };
}

function assertEquals(actual: unknown, expected: unknown) {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new Error(`expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
  }
}
