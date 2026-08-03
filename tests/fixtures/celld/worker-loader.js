export default {
  fetch(request, env) {
    if (typeof env.loader?.load !== "function") {
      return new Response("loader disabled", { status: 501 });
    }
    const worker = env.loader.load({
      mainModule: "loaded.js",
      modules: {
        "loaded.js": `export default {
          async fetch(request) {
            return new Response(
              "loaded:" + request.method + ":" + await request.text(),
              { headers: { "x-celld-loader": "dynamic-isolate" } },
            );
          }
        };`,
      },
    });
    return worker.getEntrypoint().fetch(request);
  },
};
