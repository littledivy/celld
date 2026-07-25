const port = Number(
  globalThis.Deno?.env.get("PORT") ??
    globalThis.process?.env.PORT ??
    "18090",
);

if (globalThis.Deno) {
  Deno.serve({ hostname: "127.0.0.1", port, onListen() {} }, () => {
    return new Response("ok");
  });
} else {
  Bun.serve({
    hostname: "127.0.0.1",
    port,
    fetch() {
      return new Response("ok");
    },
  });
}
