// (module (func (export "add") (param i32 i32) (result i32)
//   local.get 0 local.get 1 i32.add)) — hand-assembled, 41 bytes.
const ADD_WASM = Uint8Array.from([
  0,
  97,
  115,
  109,
  1,
  0,
  0,
  0,
  1,
  7,
  1,
  96,
  2,
  127,
  127,
  1,
  127,
  3,
  2,
  1,
  0,
  7,
  7,
  1,
  3,
  97,
  100,
  100,
  0,
  0,
  10,
  9,
  1,
  7,
  0,
  32,
  0,
  32,
  1,
  106,
  11,
]);

export default {
  fetch(request, env) {
    if (typeof env.loader?.load !== "function") {
      return new Response("loader disabled", { status: 501 });
    }
    if (new URL(request.url).pathname === "/wasm") {
      // Wasm rides the loader as raw bytes in `modules`; the harness lifts
      // them out of the JSON into the side-band the op reads directly.
      const worker = env.loader.load({
        mainModule: "main.js",
        modules: {
          "main.js": `import m from "./add.wasm";
            const { exports } = new WebAssembly.Instance(m);
            export default {
              fetch() { return new Response("wadd:" + exports.add(20, 22)); },
            };`,
          "add.wasm": ADD_WASM,
        },
      });
      return worker.getEntrypoint().fetch(request);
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
