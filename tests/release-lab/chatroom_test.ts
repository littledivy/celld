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
