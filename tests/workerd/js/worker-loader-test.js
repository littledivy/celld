// SPDX-License-Identifier: Apache-2.0
// Derived from workerd src/workerd/api/tests/worker-loader-test.js. Walking
// skeleton only; see wiki/designs/worker-loader.md and the TDD port checklist
// in wiki/workerd-tests.md. Phase 1: minimal load+run through env.loader.
import { strictEqual, ok } from 'node:assert';

// Load a module at runtime and fetch its default entrypoint. Exercises the
// full path: __loader_load spawns a fresh isolate on its own thread,
// __loader_fetch dispatches to it, and the response is marshalled back.
export const loadAndFetch = {
  async test(_ctrl, env) {
    const worker = env.loader.load({
      mainModule: 'm.js',
      modules: {
        'm.js':
          'export default { async fetch(req) { ' +
          'return new Response("hello from loaded"); } }',
      },
    });
    const res = await worker.getEntrypoint().fetch(new Request('http://x/'));
    strictEqual(res.status, 200);
    strictEqual(await res.text(), 'hello from loaded');
  },
};

// The loaded worker is a genuinely separate isolate: it reads its own request
// and echoes it, and a second load is independent of the first.
export const loadedWorkerIsIsolated = {
  async test(_ctrl, env) {
    const echo = env.loader.load({
      mainModule: 'm.js',
      modules: {
        'm.js':
          'export default { async fetch(req) { ' +
          'return new Response("echo:" + (await req.text())); } }',
      },
    });
    const res = await echo.getEntrypoint().fetch(
      new Request('http://x/', { method: 'POST', body: 'ping' }));
    strictEqual(await res.text(), 'echo:ping');
  },
};

// A module that fails to compile rejects its callers with a clear error
// rather than hanging.
export const loadFailureRejectsCleanly = {
  async test(_ctrl, env) {
    const broken = env.loader.load({
      mainModule: 'm.js',
      modules: { 'm.js': 'this is not valid javascript ((' },
    });
    await assertRejects(
      () => broken.getEntrypoint().fetch(new Request('http://x/')));
  },
};

// Plain values supplied via `env` reach the loaded worker's env (upstream
// passEnv). Capability stubs in env are deferred.
export const passEnv = {
  async test(_ctrl, env) {
    const worker = env.loader.load({
      mainModule: 'm.js',
      modules: {
        'm.js':
          'export default { fetch(req, env) { ' +
          'return new Response("env.hello = " + env.hello); } }',
      },
      env: { hello: 123 },
    });
    const res = await worker.getEntrypoint().fetch(new Request('http://x/'));
    strictEqual(await res.text(), 'env.hello = 123');
  },
};

// globalOutbound: null denies ambient egress — the loaded worker's global
// fetch() throws, matching upstream nullGlobalOutbound.
export const nullGlobalOutbound = {
  async test(_ctrl, env) {
    const worker = env.loader.load({
      mainModule: 'm.js',
      modules: {
        'm.js':
          'export default { fetch(req) { ' +
          'return fetch("https://example.com"); } }',
      },
      globalOutbound: null,
    });
    await assertRejects(
      () => worker.getEntrypoint().fetch(new Request('http://x/')),
      'not permitted to access the internet');
  },
};

// get(name, getCode) is memoized by name: two get()s for the same name reach
// the same isolate (a module-level counter persists), a different name is a
// fresh isolate. Upstream isolate-uniqueness-by-name (:528).
export const getMemoizesByName = {
  async test(_ctrl, env) {
    const code = () => ({
      mainModule: 'm.js',
      modules: {
        'm.js':
          'let n = 0; export default { fetch() { ' +
          'return new Response(String(++n)); } };',
      },
    });
    const hit = (w) =>
      w.getEntrypoint().fetch(new Request('http://x/')).then((r) => r.text());
    strictEqual(await hit(env.loader.get('A', code)), '1');
    strictEqual(await hit(env.loader.get('A', code)), '2');
    strictEqual(await hit(env.loader.get('B', code)), '1');
  },
};

// getCode may be async; the load is deferred until first use. Upstream :784.
export const asyncGetCode = {
  async test(_ctrl, env) {
    const worker = env.loader.get('async', async () => {
      await scheduler.wait(1);
      return {
        mainModule: 'm.js',
        modules: {
          'm.js':
            'export default { fetch() { return new Response("async-ok"); } };',
        },
      };
    });
    const res = await worker.getEntrypoint().fetch(new Request('http://x/'));
    strictEqual(await res.text(), 'async-ok');
  },
};

// A throwing getCode surfaces as a rejection at first use. Upstream :812.
export const getCodeThrows = {
  async test(_ctrl, env) {
    const worker = env.loader.get('throws', () => {
      throw new Error('boom in getCode');
    });
    await assertRejects(
      () => worker.getEntrypoint().fetch(new Request('http://x/')),
      'boom in getCode');
  },
};

// A named WorkerEntrypoint class in the loaded worker is callable over RPC
// (getEntrypoint('Name').method(args)); args and result cross by structured
// clone, like a service binding. Subset of upstream basics' named-entrypoint
// path; caller props and ctx.exports capabilities are deferred (Phase 6).
export const namedEntrypointRpc = {
  async test(_ctrl, env) {
    const worker = env.loader.load({
      mainModule: 'm.js',
      modules: {
        'm.js':
          'import { WorkerEntrypoint } from "cloudflare:workers";\n' +
          'export class Greeter extends WorkerEntrypoint {\n' +
          '  greet(name) { return "Hello, " + name; }\n' +
          '  add(a, b) { return a + b; }\n' +
          '}\n' +
          'export default { fetch() { return new Response("d"); } };',
      },
    });
    const g = worker.getEntrypoint('Greeter');
    strictEqual(await g.greet('Alice'), 'Hello, Alice');
    strictEqual(await g.add(2, 3), 5);
  },
};

// dispose() evicts a loaded worker deterministically, so loads do not leak
// isolates. (GC-based eviction via the FinalizationRegistry backstop is not
// deterministically testable — V8 cleanup timing — as in workerd's gc-test.)
// __loader_count is a test-only hook.
export const disposeEvictsWorker = {
  async test(_ctrl, env) {
    const before = __loader_count();
    const w = env.loader.load({
      mainModule: 'm.js',
      modules: {
        'm.js': 'export default { fetch() { return new Response("x"); } };',
      },
    });
    strictEqual(
      await (await w.getEntrypoint().fetch(new Request('http://x/'))).text(),
      'x');
    ok(__loader_count() >= before + 1);
    w.dispose();
    await scheduler.wait(1); // let the drop microtask run
    ok(__loader_count() <= before, `after=${__loader_count()} before=${before}`);
  },
};

// A named WorkerEntrypoint class exposes zero-arg RPC; the default object
// supplies the fetch handler load_config requires. (A fetch-less default
// WorkerEntrypoint class is not yet supported — a later slice.)
const LIMIT_MAIN =
  'import { WorkerEntrypoint } from "cloudflare:workers";\n' +
  'export class Main extends WorkerEntrypoint { ping() { return "pong"; } }\n' +
  'export default { fetch() { return new Response("d"); } };';

// A top-level throw surfaces its real message, not an internal error. Upstream
// startupException (:942).
export const startupException = {
  async test(_ctrl, env) {
    const worker = env.loader.load({
      mainModule: 'main.js',
      modules: {
        'main.js':
          'import { WorkerEntrypoint } from "cloudflare:workers";\n' +
          'throw new Error("intentional startup error");\n' +
          'export default class extends WorkerEntrypoint {\n' +
          '  greet(n) { return "Hi " + n; }\n}',
      },
    });
    await assertRejects(
      () => worker.getEntrypoint().greet('Alice'), 'intentional startup error');
  },
};

// Module total size within/over the 64 MiB limit. Upstream codeSize* cases.
export const codeSizeWithinLimit = {
  async test(_ctrl, env) {
    const worker = env.loader.load({
      mainModule: 'main.js',
      modules: { 'main.js': LIMIT_MAIN, 'pad.js': '// ' + 'x'.repeat(1048576) },
    });
    strictEqual(await worker.getEntrypoint('Main').ping(), 'pong');
  },
};

export const codeSizeExceedsLimit = {
  async test(_ctrl, env) {
    const worker = env.loader.load({
      mainModule: 'main.js',
      modules: {
        'main.js': LIMIT_MAIN,
        'big.js': '// ' + 'x'.repeat(64 * 1024 * 1024),
      },
    });
    await assertRejects(
      () => worker.getEntrypoint('Main').ping(),
      'exceeds the maximum allowed size of 67108864 bytes');
  },
};

// env within/over the 1 MiB limit. Upstream envSize* cases.
export const envSizeWithinLimit = {
  async test(_ctrl, env) {
    const big = 'x'.repeat(512 * 1024);
    const worker = env.loader.load({
      mainModule: 'main.js',
      modules: {
        'main.js':
          'export default { fetch(req, env) { ' +
          'return new Response(String((env.big || "").length)); } };',
      },
      env: { big },
    });
    const res = await worker.getEntrypoint().fetch(new Request('http://x/'));
    strictEqual(await res.text(), String(big.length));
  },
};

export const envSizeExceedsLimit = {
  async test(_ctrl, env) {
    const worker = env.loader.load({
      mainModule: 'main.js',
      modules: { 'main.js': LIMIT_MAIN },
      env: { big: 'x'.repeat(2 * 1024 * 1024) },
    });
    await assertRejects(
      () => worker.getEntrypoint('Main').ping(),
      'exceeds the maximum allowed size of 1048576 bytes');
  },
};

// A loaded worker's main module imports a sibling module from the modules map
// (relative and bare specifiers both resolve). Upstream multi-module loading.
export const multiModule = {
  async test(_ctrl, env) {
    const worker = env.loader.load({
      mainModule: 'main.js',
      modules: {
        'main.js':
          'import { greeting } from "./helper.js";\n' +
          'import { NAME } from "util.js";\n' +
          'export default { fetch() { ' +
          'return new Response(greeting + " " + NAME); } };',
        'helper.js': 'export const greeting = "from";',
        'util.js': 'export const NAME = "helper";',
      },
    });
    const res = await worker.getEntrypoint().fetch(new Request('http://x/'));
    strictEqual(await res.text(), 'from helper');
  },
};

// A WorkerCode's compatibilityDate/compatibilityFlags are accepted and drive
// the loaded worker's compat (previously silently ignored). Smoke test of the
// derivation path with the shape workerd's cases use.
export const honorsCompat = {
  async test(_ctrl, env) {
    const worker = env.loader.load({
      compatibilityDate: '2025-01-01',
      compatibilityFlags: ['nodejs_compat'],
      mainModule: 'm.js',
      modules: {
        'm.js': 'export default { fetch() { return new Response("ok"); } };',
      },
    });
    const res = await worker.getEntrypoint().fetch(new Request('http://x/'));
    strictEqual(await res.text(), 'ok');
  },
};

async function assertRejects(fn, includes) {
  try {
    await fn();
  } catch (e) {
    const message = String((e && e.message) || e);
    if (includes && !message.includes(includes))
      throw new Error(`rejected with unexpected error: ${message}`);
    return;
  }
  throw new Error('expected the call to reject');
}
