// SPDX-License-Identifier: Apache-2.0
//
// Derived from the storage behaviors exercised by Cloudflare Workerd:
//   src/workerd/io/actor-sqlite-test.c++
//   src/workerd/api/actor-state-test.c++
//   src/workerd/api/actor-state-iocontext-test.c++
//   src/workerd/api/tests/actor-kv-test.js
//   src/workerd/api/tests/sync-kv-test.js
//   src/workerd/api/tests/sql-restrict-names-test.js
//   src/workerd/api/tests/sql-resizable-arraybuffer-test.js
//   src/workerd/api/tests/sql-test.js
//   src/workerd/api/sql-toarray-oom-test.c++
//   src/workerd/server/actor-id-impl-test.c++
//   src/workerd/api/api-rtti-test.c++
//   src/workerd/api/tests/actor-stub-test.js
//   src/workerd/api/tests/actor-alarms-name-test.js
//   src/workerd/api/tests/actor-block-concurrency-depth-test.js
//   src/workerd/api/tests/stub-storage-test.js
//   commit 191a27f941300dd8956f2afeb66c10a651108c0b

// importable-exports-test: the worker's own exports are reachable through
// `cloudflare:workers` `exports`; a plain export appears by value, a Durable
// Object class as its namespace.
import { exports } from "cloudflare:workers";
import { WorkerEntrypoint } from "cloudflare:workers";

export const marker = { hello: "world" };

// stub-storage-test: a service stub carrying props, revived from a
// stored row in a later isolate.
export class StoredStubGreeter extends WorkerEntrypoint {
  greet(name) {
    return `${this.ctx.props.greeting}, ${name}!`;
  }
}

let runtimeStorageInstanceCount = 0;

export class RuntimeStorageDO {
  constructor(ctx, env) {
    this.ctx = ctx;
    this.env = env;
    this.check = true;
    this.instanceGeneration = ++runtimeStorageInstanceCount;
  }

  exerciseIds() {
    const namespace = this.env.NS;
    const named = namespace.idFromName("foo");
    const roundTripped = namespace.idFromString(named.toString());
    const uniqueA = namespace.newUniqueId();
    const uniqueB = namespace.newUniqueId();
    let invalidLength = false;
    let invalidMac = false;
    let unsupportedJurisdiction = false;
    try {
      namespace.idFromString("not-an-id");
    } catch {
      invalidLength = true;
    }
    try {
      namespace.idFromString("00".repeat(32));
    } catch {
      invalidMac = true;
    }
    try {
      namespace.jurisdiction("eu");
    } catch {
      unsupportedJurisdiction = true;
    }
    const namedStub = namespace.get(named);

    return {
      id: named.toString(),
      name: named.name,
      jurisdiction: named.jurisdiction ?? null,
      roundTripName: roundTripped.name ?? null,
      roundTripEquals: roundTripped.equals(named),
      unique: !uniqueA.equals(uniqueB),
      invalidLength,
      invalidMac,
      unsupportedJurisdiction,
      nullJurisdiction: namespace.jurisdiction(null) === namespace,
      getByNameEquivalent:
        namespace.getByName("foo") !== namedStub &&
        namespace.getByName("foo").id.toString() === namedStub.id.toString(),
      stubName: namedStub.name,
      stubIdIdentity: namedStub.id === named,
    };
  }

  // api-rtti-test.c++ "ServiceWorkerGlobalScope": the generated API type
  // graph exposes DurableObjectId. Cells has no C++ RTTI graph; the
  // observable analog is the JS API surface — every id the runtime hands
  // out (newUniqueId, idFromName, idFromString, ctx.id) exposes the
  // DurableObjectId contract and shares one prototype, i.e. the type
  // exists and is what the DO surface returns.
  exerciseDurableObjectIdSurface() {
    const ns = this.env.NS;
    const unique = ns.newUniqueId();
    const named = ns.idFromName("rtti-probe");
    const parsed = ns.idFromString(named.toString());
    const ids = [unique, named, parsed, this.ctx.id];
    const proto = Object.getPrototypeOf(unique);
    return {
      surface: ids.every((id) =>
        typeof id.toString === "function" &&
        typeof id.equals === "function" &&
        "name" in id && "jurisdiction" in id),
      oneType: ids.every((id) => Object.getPrototypeOf(id) === proto),
      equalsAcrossOrigins: parsed.equals(named) && !parsed.equals(unique),
    };
  }

  namespaceIdentity(candidate) {
    const namespace = this.env.NS;
    const id = namespace.idFromName("foo").toString();
    let acceptsCandidate = true;
    try {
      namespace.idFromString(candidate);
    } catch {
      acceptsCandidate = false;
    }
    return { id, acceptsCandidate };
  }

  async exerciseStub() {
    const namespace = this.env.NS;
    const id = namespace.idFromName("stub-target");
    const stub = namespace.get(id, { locationHint: "wnam" });
    const byName = namespace.getByName("stub-target");
    const keys = Object.keys(stub).sort();
    const response = await stub.fetch("http://example.test/");
    let rejected = false;
    try {
      await stub.throw();
    } catch {
      rejected = true;
    }
    const jurisdictionNull = namespace.get(
      namespace.jurisdiction(null).newUniqueId(),
    );
    const optionNull = namespace.get(
      namespace.newUniqueId({ jurisdiction: null }),
    );
    stub.baz = () => "called baz";

    return {
      keys,
      name: stub.name,
      idIdentity: stub.id === id,
      freshEquivalentStub:
        stub !== byName &&
        stub.id.toString() === byName.id.toString() &&
        stub.name === byName.name,
      foo: await stub.foo(),
      thisCheck: await stub.thisCheck(),
      fetch: await response.text(),
      rejected,
      nullishJurisdiction:
        await jurisdictionNull.foo() === "foo from remote" &&
        await optionNull.foo() === "foo from remote",
      baz: stub.baz(),
      keysAfterExtension: Object.keys(stub).sort(),
    };
  }

  // stub-storage-test: a stored stub persists as durable identity — a
  // loopback service stub as entrypoint name + props, a Durable Object
  // stub as its HMAC'd id — never as a transient handle id. The pair of
  // methods below runs in two different isolates.
  async storeDurableStubs() {
    await this.ctx.storage.put(
      "stored-greeter",
      this.ctx.exports.StoredStubGreeter({ props: { greeting: "Yo" } }),
    );
    await this.ctx.storage.put(
      "stored-peer",
      this.env.NS.get(this.env.NS.idFromName("stub-store-peer")),
    );
    return true;
  }

  async useStoredStubs() {
    const greeter = await this.ctx.storage.get("stored-greeter");
    const peer = await this.ctx.storage.get("stored-peer");
    const expected = this.env.NS.idFromName("stub-store-peer");
    return {
      greeting: await greeter.greet("Alice"),
      peerIdMatches: peer.id.toString() === expected.toString(),
      peerName: peer.name,
    };
  }

  async exerciseBrokenStub() {
    const namespace = this.env.NS;
    const id = namespace.idFromName("broken-stub-target");
    const broken = namespace.get(id);
    const beforeAbort = await broken.incrementAbortCounter();
    let abortReason = "";
    try {
      await broken.abortActor();
    } catch (error) {
      abortReason = String(error && error.message || error);
    }
    let brokenReason = "";
    try {
      await broken.incrementAbortCounter();
    } catch (error) {
      brokenReason = String(error && error.message || error);
    }
    const replacement = namespace.get(id);
    const afterReplacement = await replacement.incrementAbortCounter();
    return {
      beforeAbort,
      abortReason,
      brokenReason,
      replacementIsFresh: replacement !== broken,
      afterReplacement,
    };
  }

  async exerciseProcessExitBrokenStub() {
    const namespace = this.env.NS;
    const id = namespace.idFromName("process-exit-stub-target");
    const broken = namespace.get(id);
    const beforeExit = await broken.incrementAbortCounter();
    let exitReason = "";
    try {
      await broken.processExitActor();
    } catch (error) {
      exitReason = String(error && error.message || error);
    }
    let brokenReason = "";
    try {
      await broken.incrementAbortCounter();
    } catch (error) {
      brokenReason = String(error && error.message || error);
    }
    const replacement = namespace.get(id);
    const afterReplacement = await replacement.incrementAbortCounter();
    return {
      beforeExit,
      exitReason,
      brokenReason,
      replacementIsFresh: replacement !== broken,
      afterReplacement,
    };
  }

  stubTargetId() {
    return this.env.NS.idFromName("stub-target").toString();
  }

  rpcEcho(value) {
    return value;
  }

  rpcNothing() {}

  rpcCloneTargetId(name) {
    return this.env.NS.idFromName(name).toString();
  }

  // js-rpc-test slice: stub arguments and returns cross by V8 structured
  // clone, so undefined, Date, Map, Set, BigInt, typed arrays, and cycles
  // survive. The Rust caller decides whether `name` routes through the
  // host RPC channel or the owned-scope in-isolate fast path.
  async exerciseRpcClone(name) {
    const stub = this.env.NS.get(this.env.NS.idFromName(name));
    const date = await stub.rpcEcho(new Date(1234567890123));
    const map = await stub.rpcEcho(new Map([["k", new Set([1n, 2n])]]));
    const bytes = await stub.rpcEcho(new Uint8Array([7, 8, 9]));
    const nested = await stub.rpcEcho({ list: [1, "two", null], u: undefined });
    const cyclic = { name: "loop" };
    cyclic.self = cyclic;
    const cycle = await stub.rpcEcho(cyclic);
    // Both transports carry a function as a callable stub marker: the
    // routed dispatch re-enters this isolate, where markers revive.
    let fnCrossing = "";
    try {
      const echoed = await stub.rpcEcho((n) => n * 7);
      fnCrossing = "stub:" + (await echoed(6));
    } catch (error) {
      fnCrossing = String(error && error.name);
    }
    return {
      date: date instanceof Date && date.getTime() === 1234567890123,
      undefinedSurvives: await stub.rpcEcho(undefined) === undefined,
      voidReturn: await stub.rpcNothing() === undefined,
      bigint: await stub.rpcEcho(123n) === 123n,
      mapSet: map instanceof Map && map.get("k") instanceof Set &&
        [...map.get("k")][1] === 2n,
      bytes: bytes instanceof Uint8Array && bytes.length === 3 &&
        bytes[2] === 9,
      nestedUndefined: "u" in nested && nested.u === undefined,
      cycle: cycle.self === cycle && cycle.name === "loop",
      fnCrossing,
    };
  }

  brokenStubTargetId() {
    return this.env.NS.idFromName("broken-stub-target").toString();
  }

  processExitStubTargetId() {
    return this.env.NS.idFromName("process-exit-stub-target").toString();
  }

  requestSignalTargetId() {
    return this.env.NS.idFromName("request-signal-target").toString();
  }

  requestSignalInlineTargetId() {
    return this.env.NS.idFromName("request-signal-inline-target").toString();
  }

  requestSignalSubrequestIds() {
    return {
      parent: this.env.NS.idFromName("request-signal-subrequest-parent")
        .toString(),
      child: this.env.NS.idFromName("request-signal-subrequest-child")
        .toString(),
    };
  }

  requestSignalStreamTargetId() {
    return this.env.NS.idFromName("request-signal-stream-target").toString();
  }

  requestSignalForwardedStreamIds() {
    return {
      forwarder: this.env.NS.idFromName(
        "request-signal-forwarded-stream-forwarder",
      )
        .toString(),
      target: this.env.NS.idFromName("request-signal-forwarded-stream-target")
        .toString(),
    };
  }

  requestSignalInlineForwardedStreamIds() {
    return {
      forwarder: this.env.NS.idFromName(
        "request-signal-inline-stream-forwarder",
      )
        .toString(),
      target: this.env.NS.idFromName("request-signal-inline-stream-target")
        .toString(),
    };
  }

  async _waitForRequestSignalState(stub, url, predicate) {
    const deadline = Date.now() + 1_000;
    let state;
    do {
      state = await (await stub.fetch(url)).json();
      if (predicate(state)) return state;
      await new Promise((resolve) => setTimeout(resolve, 10));
    } while (Date.now() < deadline);
    return state;
  }

  exerciseRequestSignalCancellation() {
    return this._exerciseRequestSignalCancellation("request-signal-target");
  }

  // Same contract over the owned-scope in-isolate fast path: the Rust
  // caller owns the target scope, so `target.fetch` never leaves the
  // isolate.
  exerciseRequestSignalInlineCancellation() {
    return this._exerciseRequestSignalCancellation(
      "request-signal-inline-target",
    );
  }

  async _exerciseRequestSignalCancellation(name) {
    const namespace = this.env.NS;
    const target = namespace.get(namespace.idFromName(name));

    const validController = new AbortController();
    const valid = await target.fetch("http://example.com/request-signal-valid", {
      signal: validController.signal,
    });
    const validState = await valid.json();
    const validAfterState = await (
      await target.fetch("http://example.com/request-signal-state")
    ).json();

    const errorController = new AbortController();
    let serverError = "";
    try {
      await target.fetch("http://example.com/request-signal-error", {
        signal: errorController.signal,
      });
    } catch (error) {
      serverError = String(error && error.message || error);
    }
    const errorState = await (
      await target.fetch("http://example.com/request-signal-state")
    ).json();

    const controller = new AbortController();
    const pending = target.fetch("http://example.com/request-signal-hang", {
      signal: controller.signal,
    });
    setTimeout(() => {
      controller.abort(
        new DOMException(
          "The operation was aborted due to timeout",
          "TimeoutError",
        ),
      );
    }, 5);

    let errorName = "";
    let errorMessage = "";
    try {
      await pending;
    } catch (error) {
      errorName = error && error.name || "";
      errorMessage = String(error && error.message || error);
    }

    await new Promise((resolve) => setTimeout(resolve, 30));
    const state = await (
      await target.fetch("http://example.com/request-signal-state")
    ).json();
    return {
      validState,
      validAfterState,
      serverError: serverError.includes("request signal test failure"),
      errorState,
      errorName,
      errorMessage,
      state,
    };
  }

  async exerciseRequestSignalSubrequestIsolation() {
    const namespace = this.env.NS;
    const parent = namespace.get(
      namespace.idFromName("request-signal-subrequest-parent"),
    );
    const child = namespace.get(
      namespace.idFromName("request-signal-subrequest-child"),
    );
    const controller = new AbortController();
    const pending = parent.fetch(
      "http://example.com/request-signal-parent-subrequest",
      { signal: controller.signal },
    );
    setTimeout(() => controller.abort(
      new DOMException(
        "The operation was aborted due to timeout",
        "TimeoutError",
      ),
    ), 5);

    let errorName = "";
    let errorMessage = "";
    try {
      await pending;
    } catch (error) {
      errorName = error && error.name || "";
      errorMessage = String(error && error.message || error);
    }

    const parentState = await this._waitForRequestSignalState(
      parent,
      "http://example.com/request-signal-parent-state",
      (state) => state.subrequestCompleted,
    );
    const childState = await this._waitForRequestSignalState(
      child,
      "http://example.com/request-signal-child-state",
      (state) => state.completed,
    );
    return { errorName, errorMessage, parentState, childState };
  }

  async exerciseRequestSignalResponseCancellation() {
    const target = this.env.NS.getByName("request-signal-stream-target");
    const completed = await (
      await target.fetch("http://example.com/request-signal-stream-complete")
    ).text();
    const completedState = await (
      await target.fetch("http://example.com/request-signal-stream-state")
    ).json();

    const response = await target.fetch(
      "http://example.com/request-signal-stream",
    );
    const reader = response.body.getReader();
    const first = await reader.read();
    await reader.cancel();
    const state = await this._waitForRequestSignalState(
      target,
      "http://example.com/request-signal-stream-state",
      (state) => state.aborted && state.bodyCancelled,
    );
    return {
      completed,
      completedState,
      first: new TextDecoder().decode(first.value),
      done: first.done,
      state,
    };
  }

  async _exerciseRequestSignalForwardedResponseCancellation(prefix) {
    const namespace = this.env.NS;
    const forwarder = namespace.getByName(`${prefix}-forwarder`);
    const target = namespace.getByName(`${prefix}-target`);
    const completed = await (
      await forwarder.fetch(
        "http://example.com/request-signal-forward-stream-complete",
      )
    ).text();
    const completedForwarderState = await (
      await forwarder.fetch(
        "http://example.com/request-signal-forward-stream-state",
      )
    ).json();
    const completedTargetState = await (
      await target.fetch("http://example.com/request-signal-stream-state")
    ).json();

    const response = await forwarder.fetch(
      "http://example.com/request-signal-forward-stream",
    );
    const reader = response.body.getReader();
    const first = await reader.read();
    await reader.cancel();
    const forwarderState = await this._waitForRequestSignalState(
      forwarder,
      "http://example.com/request-signal-forward-stream-state",
      (state) => state.aborted,
    );
    const targetState = await this._waitForRequestSignalState(
      target,
      "http://example.com/request-signal-stream-state",
      (state) => state.aborted && state.bodyCancelled,
    );
    return {
      completed,
      completedForwarderState,
      completedTargetState,
      first: new TextDecoder().decode(first.value),
      done: first.done,
      forwarderState,
      targetState,
    };
  }

  exerciseRequestSignalForwardedResponseCancellation() {
    return this._exerciseRequestSignalForwardedResponseCancellation(
      "request-signal-forwarded-stream",
    );
  }

  exerciseRequestSignalInlineForwardedResponseCancellation() {
    return this._exerciseRequestSignalForwardedResponseCancellation(
      "request-signal-inline-stream",
    );
  }

  async fetch(request) {
    if (this.ctx.id.name === "request-signal-subrequest-child") {
      if (request.url.endsWith("/request-signal-child-state")) {
        return Response.json({
          aborted: this.childRequestAborted === true,
          completed: this.childRequestCompleted === true,
          signalPresent: this.childSignalPresent === true,
        });
      }
      this.childRequestAborted = false;
      this.childRequestCompleted = false;
      this.childSignalPresent = request.signal instanceof AbortSignal;
      request.signal.onabort = () => {
        this.childRequestAborted = true;
      };
      await new Promise((resolve) => setTimeout(resolve, 20));
      this.childRequestCompleted = true;
      return new Response("completed");
    }
    if (request.url.endsWith("/request-signal-parent-subrequest")) {
      this.parentRequestAborted = false;
      this.parentRequestReason = null;
      this.subrequestCompleted = false;
      request.signal.onabort = () => {
        this.parentRequestAborted = true;
        this.parentRequestReason = request.signal.reason?.message;
      };
      const child = this.env.NS.getByName(
        "request-signal-subrequest-child",
      );
      const passedThroughRequest = new Request(request);
      this.ctx.waitUntil((async () => {
        const response = await child.fetch(passedThroughRequest);
        this.subrequestCompleted = await response.text() === "completed";
      })());
      await new Promise(() => {});
    }
    if (request.url.endsWith("/request-signal-parent-state")) {
      return Response.json({
        aborted: this.parentRequestAborted === true,
        reason: this.parentRequestReason,
        subrequestCompleted: this.subrequestCompleted === true,
      });
    }
    if (request.url.endsWith("/request-signal-stream")) {
      this.streamRequestAborted = false;
      this.streamRequestReason = null;
      this.streamBodyCancelled = false;
      request.signal.onabort = () => {
        this.streamRequestAborted = true;
        this.streamRequestReason = request.signal.reason?.message;
      };
      let sent = false;
      const actor = this;
      return new Response(new ReadableStream({
        pull(controller) {
          if (!sent) {
            sent = true;
            controller.enqueue(new TextEncoder().encode("hello world"));
            return;
          }
          return new Promise(() => {});
        },
        cancel() {
          actor.streamBodyCancelled = true;
        },
      }));
    }
    if (request.url.endsWith("/request-signal-stream-complete")) {
      this.streamRequestAborted = false;
      this.streamRequestReason = null;
      this.streamBodyCancelled = false;
      request.signal.onabort = () => {
        this.streamRequestAborted = true;
        this.streamRequestReason = request.signal.reason?.message;
      };
      let step = 0;
      const actor = this;
      return new Response(new ReadableStream({
        pull(controller) {
          if (step === 0) {
            step++;
            controller.enqueue(new TextEncoder().encode("hello "));
          } else if (step === 1) {
            step++;
            controller.enqueue(new TextEncoder().encode("world"));
          } else {
            controller.close();
          }
        },
        cancel() {
          actor.streamBodyCancelled = true;
        },
      }));
    }
    if (request.url.endsWith("/request-signal-stream-state")) {
      return Response.json({
        aborted: this.streamRequestAborted === true,
        bodyCancelled: this.streamBodyCancelled === true,
        reason: this.streamRequestReason,
      });
    }
    if (request.url.endsWith("/request-signal-forward-stream-complete")) {
      this.forwardStreamRequestAborted = false;
      this.forwardStreamRequestReason = null;
      request.signal.onabort = () => {
        this.forwardStreamRequestAborted = true;
        this.forwardStreamRequestReason = request.signal.reason?.message;
      };
      const targetName = this.ctx.id.name ===
          "request-signal-inline-stream-forwarder"
        ? "request-signal-inline-stream-target"
        : "request-signal-forwarded-stream-target";
      return this.env.NS.getByName(targetName).fetch(
        "http://example.com/request-signal-stream-complete",
      );
    }
    if (request.url.endsWith("/request-signal-forward-stream")) {
      this.forwardStreamRequestAborted = false;
      this.forwardStreamRequestReason = null;
      request.signal.onabort = () => {
        this.forwardStreamRequestAborted = true;
        this.forwardStreamRequestReason = request.signal.reason?.message;
      };
      const targetName = this.ctx.id.name ===
          "request-signal-inline-stream-forwarder"
        ? "request-signal-inline-stream-target"
        : "request-signal-forwarded-stream-target";
      return this.env.NS.getByName(targetName).fetch(
        "http://example.com/request-signal-stream",
      );
    }
    if (request.url.endsWith("/request-signal-forward-stream-state")) {
      return Response.json({
        aborted: this.forwardStreamRequestAborted === true,
        reason: this.forwardStreamRequestReason,
      });
    }
    if (request.url.endsWith("/request-signal-valid")) {
      this.requestSignalAborted = false;
      this.requestSignalReason = null;
      request.signal.onabort = () => {
        this.requestSignalAborted = true;
        this.requestSignalReason = request.signal.reason?.message;
      };
      return Response.json({
        aborted: this.requestSignalAborted,
        signalPresent: request.signal instanceof AbortSignal,
      });
    }
    if (request.url.endsWith("/request-signal-hang")) {
      this.requestSignalAborted = false;
      this.requestSignalReason = null;
      this.requestSignalHangStarted = true;
      const aborted = new Promise((resolve) => {
        request.signal.onabort = () => {
          const reason = request.signal.reason?.message;
          this.ctx.waitUntil(new Promise((resolve_) => {
            setTimeout(() => {
              this.requestSignalAborted = true;
              this.requestSignalReason = reason;
              resolve_();
            }, 1);
          }));
          resolve();
        };
      });
      // Hang until the abort lands rather than for a fixed interval: the
      // harness synchronizes on /request-signal-started before it
      // disconnects, and a fixed sleep races abort delivery. The timeout
      // only bounds a runtime that never delivers the abort at all.
      await Promise.race([
        aborted,
        new Promise((resolve) => setTimeout(resolve, 10_000)),
      ]);
      return new Response("completed");
    }
    if (request.url.endsWith("/request-signal-started")) {
      return Response.json({
        started: this.requestSignalHangStarted === true,
      });
    }
    if (request.url.endsWith("/request-signal-error")) {
      this.requestSignalAborted = false;
      this.requestSignalReason = null;
      request.signal.onabort = () => {
        this.requestSignalAborted = true;
        this.requestSignalReason = request.signal.reason?.message;
      };
      throw new Error("request signal test failure");
    }
    if (request.url.endsWith("/request-signal-state")) {
      return Response.json({
        aborted: this.requestSignalAborted === true,
        reason: this.requestSignalReason,
      });
    }
    if (request.url.endsWith("/streaming-ingestion")) {
      const storage = this.ctx.storage;
      const sql = storage.sql;
      sql.exec("CREATE TABLE sql_streaming_ingest(id INTEGER, value TEXT)");
      let buffer = "";
      let chunkCount = 0;
      let rowsWritten = 0;
      let statementCount = 0;
      await storage.transaction(async () => {
        const decoded = request.body.pipeThrough(new TextDecoderStream());
        for await (const chunk of decoded) {
          chunkCount++;
          buffer += chunk;
          const result = sql.ingest(buffer);
          buffer = result.remainder;
          rowsWritten += result.rowsWritten;
          statementCount += result.statementCount;
        }
        const final = sql.ingest(buffer);
        buffer = final.remainder;
        rowsWritten += final.rowsWritten;
        statementCount += final.statementCount;
      });
      return Response.json({
        chunkCount,
        rowsWritten,
        statementCount,
        remainder: buffer,
        count: sql.exec(
          "SELECT count(*) AS count FROM sql_streaming_ingest",
        ).one().count,
        first: sql.exec(
          "SELECT value FROM sql_streaming_ingest ORDER BY id LIMIT 1",
        ).one().value,
        last: sql.exec(
          "SELECT value FROM sql_streaming_ingest ORDER BY id DESC LIMIT 1",
        ).one().value,
        corrupted: sql.exec(
          "SELECT count(*) AS count FROM sql_streaming_ingest " +
          "WHERE instr(value, '�') > 0",
        ).one().count,
      });
    }
    return new Response("OK");
  }

  async foo() {
    return "foo from remote";
  }

  thisCheck() {
    return this.check === true;
  }

  async throw() {
    throw 1;
  }

  reportName() {
    return String(this.ctx.id.name);
  }

  // Deterministic scopes the harness must route before exerciseIdName. The
  // "unnamed" probe reuses a named hash via idFromString (which carries no
  // name), standing in for newUniqueId without a random scope.
  idNameTargets() {
    const ns = this.env.NS;
    return [
      ns.idFromName("id-name-unnamed-probe").toString(),
      ns.idFromName("retained-name-123").toString(),
      ns.idFromName("a".repeat(1025)).toString(),
    ];
  }

  async exerciseIdName() {
    const ns = this.env.NS;
    const longName = "a".repeat(1025);
    const unnamed = ns.idFromString(
      ns.idFromName("id-name-unnamed-probe").toString(),
    );
    return {
      unique: await ns.get(unnamed).reportName(),
      short: await ns.get(ns.idFromName("retained-name-123")).reportName(),
      long: await ns.get(ns.idFromName(longName)).reportName(),
      // The caller-side id keeps its name even when the actor drops it.
      callerLongName: ns.idFromName(longName).name.length,
      longRoutesStably:
        ns.idFromName(longName).toString() ===
          ns.idFromName(longName).toString(),
    };
  }

  async exerciseKv() {
    const storage = this.ctx.storage;

    await storage.put("single", "one");
    const single = await storage.get("single");
    const firstDelete = await storage.delete("single");
    const secondDelete = await storage.delete("single");

    await storage.put({ c: 3, a: 1, b: 2, pre1: 11, pre2: 12, z: 26 });
    const many = Array.from(await storage.get(["c", "missing", "a"]));
    const deleted = await storage.delete(["a", "missing"]);
    const forward = Array.from(await storage.list({
      start: "b",
      end: "z",
      limit: 2,
    }));
    const reverse = Array.from(await storage.list({
      start: "b",
      end: "z",
      reverse: true,
      limit: 2,
    }));
    const prefix = Array.from(await storage.list({ prefix: "pre" }));
    await storage.sync();

    return {
      single,
      firstDelete,
      secondDelete,
      many,
      deleted,
      forward,
      reverse,
      prefix,
    };
  }

  // importable-exports-test: `exports` exposes the module's own exports — DO
  // classes as namespaces (idFromName/get/RPC), other exports by value. RPC
  // through the namespace is covered by actor-stub-test; here we assert the
  // exports surface and that a DO class arrives as a working namespace. Also
  // exercises scheduler.wait() and that exports persist across the async gap.
  async exerciseExports() {
    const before = Object.keys(exports).sort();
    const ns = exports.RuntimeStorageDO;
    const id = ns.idFromName("test").toString();
    await scheduler.wait(1);
    const after = Object.keys(exports).sort();
    return {
      keys: before,
      persistedAfterWait: after,
      hasNamespace: typeof ns.idFromName === "function" &&
        typeof ns.get === "function",
      idIsHex64: /^[0-9a-f]{64}$/.test(id),
      idStable: ns.idFromName("test").toString() === id,
      marker: exports.marker,
      defaultOmitted: exports.default === undefined,
    };
  }

  // Mirrors actor-kv-test.js `testKvOperations`: run the whole async KV surface
  // in one actor. Upstream only smoke-checks that the calls succeed; here we
  // assert the results too — single/multi-key put, missing get, multi-key get
  // (present keys only), delete, list, deleteAll, alarm set/get/delete, a
  // value-returning transaction, and sync().
  async exerciseActorKv() {
    const storage = this.ctx.storage;
    await storage.put("testKey1", "testValue");
    await storage.put({ foo1: "bar1", foo2: "bar2", foo3: "bar3", foo4: "bar4" });
    const missing = await storage.get("testKey2");
    const many = await storage.get(["testKey1", "foo2", "testKey2"]);
    const deleted = await storage.delete("testKey1");
    const afterDelete = await storage.get("testKey1");
    const listedKeys = Array.from(await storage.list()).map(([key]) => key).sort();
    await storage.deleteAll();
    const remaining = Array.from(await storage.list()).length;
    await storage.setAlarm(Date.now() + 50);
    const hadAlarm = (await storage.getAlarm()) !== null;
    await storage.deleteAlarm();
    const alarmAfter = await storage.getAlarm();
    const txn = await storage.transaction(() => "test");
    await storage.sync();
    return {
      missing: missing ?? null,
      manyKeys: Array.from(many.keys()).sort(),
      manyFoo2: many.get("foo2"),
      deleted,
      afterDelete: afterDelete ?? null,
      listedKeys,
      remaining,
      hadAlarm,
      alarmAfter,
      txn,
    };
  }

  exerciseSyncKv() {
    const storage = this.ctx.storage;
    const kv = storage.kv;
    const missing = kv.get("foo");
    kv.put("foo", 123);
    kv.put("bar", "abc");
    const forward = [...kv.list()];
    const reverse = [...kv.list({ reverse: true })];

    const invalidated = kv.list();
    const current = kv.list();
    let invalidationMessage = "";
    try {
      [...invalidated];
    } catch (error) {
      invalidationMessage = error.message;
    }
    const currentEntries = [...current];

    kv.put("baz", false);
    const prefix = [...kv.list({ prefix: "ba" })];
    const limited = [...kv.list({ limit: 1 })];
    const reverseLimited = [...kv.list({ limit: 1, reverse: true })];
    const range = [...kv.list({ start: "b", end: "c" })];
    const exclusiveEnd = [...kv.list({ start: "b", end: "baz" })];
    const inclusiveStart = [...kv.list({ start: "bar", end: "c" })];
    const startAfter = [...kv.list({ startAfter: "bar", end: "c" })];
    const absentDelete = kv.delete("qux");
    const presentDelete = kv.delete("bar");

    try {
      storage.transactionSync((transaction) => {
        transaction.kv.put("rolled-back", { answer: 42 });
        throw new Error("roll back sync kv");
      });
    } catch (error) {
      if (error.message !== "roll back sync kv") throw error;
    }

    kv.put("clone", { map: new Map([["answer", 42]]) });
    const clone = kv.get("clone");
    clone.map.set("after-get", true);

    return {
      missing: missing ?? null,
      foo: kv.get("foo"),
      forward,
      reverse,
      invalidationMessage,
      current: currentEntries,
      prefix,
      limited,
      reverseLimited,
      range,
      exclusiveEnd,
      inclusiveStart,
      startAfter,
      absentDelete,
      presentDelete,
      final: [...kv.list()],
      rolledBack: kv.get("rolled-back") ?? null,
      cloneAnswer: kv.get("clone").map.get("answer"),
      cloneIsolated: !kv.get("clone").map.has("after-get"),
    };
  }

  exerciseSyncKvLazyList() {
    const kv = this.ctx.storage.kv;
    kv.put("lazy:a", "first");
    let created = false;
    let first = null;
    let secondError = "";
    let creationError = "";
    try {
      const iterator = kv.list({ prefix: "lazy:" });
      created = true;
      first = iterator.next().value;
      try {
        iterator.next();
      } catch (error) {
        secondError = error.message;
      }
    } catch (error) {
      creationError = error.message;
    }
    return { created, first, secondError, creationError };
  }

  exerciseSqlReservedNames() {
    const sql = this.ctx.storage.sql;
    const statements = [
      "CREATE TABLE _CF_test (name TEXT)",
      "CREATE TABLE _Cf_other (name TEXT)",
      "CREATE TABLE \"_cF_quoted\" (name TEXT)",
      "CREATE VIRTUAL TABLE _cf_fts_test USING fts5(content)",
      "CREATE VIRTUAL TABLE _CF_fts_other USING fts5(content)",
    ];
    const blocked = statements.map((statement) => {
      try {
        sql.exec(statement);
        return false;
      } catch (error) {
        return /not authorized/i.test(error.message);
      }
    });
    sql.exec("CREATE VIRTUAL TABLE my_fts USING fts5(content)");
    sql.exec("DROP TABLE my_fts");
    return { blocked, ordinaryVirtualTableWorked: true };
  }

  exerciseSqlResizableArrayBufferBindings() {
    const sql = this.ctx.storage.sql;

    const rab = new ArrayBuffer(64, { maxByteLength: 256 });
    const rabView = new Uint8Array(rab);
    for (let i = 0; i < rabView.length; i++) {
      rabView[i] = i & 0xff;
    }
    const rabCursor = sql.exec("SELECT ? AS x", rab);
    rab.resize(0);
    const rabBlob = new Uint8Array(rabCursor.one().x);

    const viewRab = new ArrayBuffer(128, { maxByteLength: 512 });
    const fullView = new Uint8Array(viewRab);
    for (let i = 0; i < fullView.length; i++) {
      fullView[i] = (i * 3) & 0xff;
    }
    const subView = new Uint8Array(viewRab, 16, 32);
    const viewCursor = sql.exec("SELECT ? AS x", subView);
    viewRab.resize(0);
    const viewBlob = new Uint8Array(viewCursor.one().x);

    const ordinary = new ArrayBuffer(8);
    new Uint8Array(ordinary).fill(0xaa);
    const ordinaryBlob = new Uint8Array(sql.exec("SELECT ? AS x", ordinary).one().x);

    return {
      rabLength: rabBlob.length,
      rabBytesMatch: rabBlob.every((byte, index) => byte === (index & 0xff)),
      viewLength: viewBlob.length,
      viewBytesMatch: viewBlob.every(
        (byte, index) => byte === (((index + 16) * 3) & 0xff),
      ),
      ordinaryLength: ordinaryBlob.length,
      ordinaryBytesMatch: ordinaryBlob.every((byte) => byte === 0xaa),
    };
  }

  exerciseSqlCursorBasics() {
    const sql = this.ctx.storage.sql;

    const numberRows = [...sql.exec("SELECT 123")];
    const rawCursor = sql.exec("SELECT 123");
    const rawRows = [...rawCursor.raw()];
    const singleBinding = sql.exec("SELECT ?", 456).one()["?"];
    const multipleBindings = sql.exec("SELECT ? + ?", 123, 456).one()["? + ?"];

    const blobCursor = sql.exec("SELECT x'ff' AS blob");
    const blobValue = blobCursor.one().blob;

    const manual = sql.exec(`
      SELECT 1 AS value
      UNION ALL SELECT 'foo' AS value
      UNION ALL SELECT 3 AS value
    `);
    const manualRows = [
      manual.next(),
      manual.next(),
      manual.next(),
      manual.next(),
    ];

    const arrayCursor = sql.exec(
      "SELECT 1 AS value UNION ALL SELECT 2 AS value",
    );
    const arrayRows = arrayCursor.toArray();
    const remainingAfterArray = [...arrayCursor].length;

    const oneCursor = sql.exec("SELECT 123 AS foo, 'abc' AS bar");
    const oneRow = oneCursor.one();
    const remainingAfterOne = [...oneCursor].length;

    let multipleError = "";
    try {
      sql.exec("SELECT 1 AS value UNION ALL SELECT 2 AS value").one();
    } catch (error) {
      multipleError = error.message;
    }
    sql.exec("CREATE TABLE sql_cursor_empty (value INTEGER)");
    let emptyError = "";
    try {
      sql.exec("SELECT * FROM sql_cursor_empty").one();
    } catch (error) {
      emptyError = error.message;
    }
    sql.exec("DROP TABLE sql_cursor_empty");

    return {
      numberRows,
      rawRows,
      rawRemaining: [...rawCursor].length,
      singleBinding,
      multipleBindings,
      blobIsArrayBuffer: blobValue instanceof ArrayBuffer,
      blobBytes: Array.from(new Uint8Array(blobValue)),
      manualRows,
      arrayRows,
      remainingAfterArray,
      oneRow,
      remainingAfterOne,
      multipleError,
      emptyError,
    };
  }

  exerciseSqlToArrayHeapLimit() {
    const sql = this.ctx.storage.sql;
    const fiveRows = sql.exec(
      "SELECT column1 AS v FROM (VALUES (1), (2), (3), (4), (5))",
    ).toArray();

    if (typeof __test_set_heap_limit_excessively_exceeded !== "function") {
      throw new Error("heap-limit test hook is unavailable");
    }
    __test_set_heap_limit_excessively_exceeded(true);

    let nonEmptyError = "";
    try {
      sql.exec(
        "SELECT column1 AS v FROM (VALUES (1), (2), (3), (4), (5))",
      ).toArray();
    } catch (error) {
      nonEmptyError = error.message;
    }
    const emptyRows = sql.exec(
      "SELECT column1 FROM (VALUES (1)) WHERE 0",
    ).toArray();

    return { fiveRows, nonEmptyError, emptyRows };
  }

  // A second turn on the same isolate: condemnation lifts before this runs,
  // because the heap that caused it has drained (celld#41).
  probeSqlToArrayAfterCondemnation() {
    return this.ctx.storage.sql.exec(
      "SELECT column1 AS v FROM (VALUES (1), (2), (3))",
    ).toArray();
  }

  // celld#41, the part a cleared flag alone does not cover: fill the heap
  // over the recovery share, drop the reference, and condemn the isolate, so
  // recovery has to collect before it can measure anything live.
  condemnWithADeadHeap() {
    for (
      const hook of [
        "__test_set_heap_limit_excessively_exceeded",
        "__test_heap_share",
      ]
    ) {
      if (typeof globalThis[hook] !== "function") {
        throw new Error(`${hook} is unavailable`);
      }
    }

    let garbage = [];
    // 0.8 sits over the 0.75 recovery share and under the 0.9 admission
    // share, so the heap is dead enough to matter and the isolate is not
    // near enough to the limit to condemn itself on the way there.
    for (let round = 0; round < 200 && __test_heap_share() < 0.8; round++) {
      const chunk = [];
      for (let i = 0; i < 20000; i++) chunk.push({ i, filler: "x".repeat(512) });
      garbage.push(chunk);
    }
    const share = __test_heap_share();
    garbage = null;
    __test_set_heap_limit_excessively_exceeded(true);
    return { share };
  }

  async probeBlockConcurrencyAtDepth(enterCount) {
    const recurse = async (remaining) => {
      if (remaining > 0) {
        return await this.ctx.blockConcurrencyWhile(() =>
          recurse(remaining - 1)
        );
      }
      try {
        await this.ctx.blockConcurrencyWhile(() => "ok");
        return { threw: false, message: "" };
      } catch (error) {
        return { threw: true, message: error.message };
      }
    };
    return await recurse(enterCount);
  }

  concurrencyBlockGeneration() {
    return {
      generation: this.instanceGeneration,
      marker: this.ctx.storage.kv.get("bcw-marker") ?? null,
    };
  }

  failConcurrencyBlock() {
    this.ctx.storage.kv.put("bcw-marker", "persisted");
    return this.ctx.blockConcurrencyWhile(() => {
      throw new Error("test broken critical section");
    });
  }

  async catchFailedConcurrencyBlock() {
    try {
      await this.ctx.blockConcurrencyWhile(async () => {
        throw new Error("caught broken critical section");
      });
    } catch {
      // Catching the returned rejection must not preserve the poisoned object.
    }
    return this.instanceGeneration;
  }

  configureConcurrencyBlockTimeoutForTest(milliseconds) {
    const timer = globalThis.__op_timer;
    globalThis.__op_timer = (id, delay) =>
      timer(id, Math.min(delay, milliseconds));
    return this.instanceGeneration;
  }

  timeoutConcurrencyBlock() {
    this.ctx.storage.kv.put("bcw-timeout-marker", "persisted");
    return this.ctx.blockConcurrencyWhile(() => new Promise(() => {}));
  }

  concurrencyBlockTimeoutGeneration() {
    return {
      generation: this.instanceGeneration,
      marker: this.ctx.storage.kv.get("bcw-timeout-marker") ?? null,
    };
  }

  async seedAbortState() {
    await this.ctx.storage.put("abort-committed", "persisted");
    await this.ctx.storage.sync();
    return this.instanceGeneration;
  }

  async seedProcessExitState() {
    await this.ctx.storage.put("process-exit-committed", "persisted");
    await this.ctx.storage.sync();
    return this.instanceGeneration;
  }

  processExitActor() {
    this.ctx.storage.put("process-exit-unflushed", "discard");
    try {
      process.exit(123);
    } finally {
      this.ctx.storage.kv.put("process-exit-finally", "must not run");
    }
    return "unreachable";
  }

  async readProcessExitState() {
    const values = await this.ctx.storage.get([
      "process-exit-committed",
      "process-exit-unflushed",
      "process-exit-finally",
    ]);
    return {
      generation: this.instanceGeneration,
      committed: values.get("process-exit-committed") ?? null,
      unflushed: values.get("process-exit-unflushed") ?? null,
      finallyRan: values.get("process-exit-finally") ?? null,
    };
  }

  abortActor() {
    this.ctx.storage.put("abort-unflushed", "discard");
    this.ctx.abort("test abort reason");
    return "unreachable";
  }

  catchActorAbort() {
    try {
      this.ctx.abort("test caught abort reason");
    } catch {
      return "caught";
    }
    return "unreachable";
  }

  incrementAbortCounter() {
    this.abortCounter ??= 0;
    return this.abortCounter++;
  }

  async readAbortState() {
    const values = await this.ctx.storage.get([
      "abort-committed",
      "abort-unflushed",
    ]);
    return {
      generation: this.instanceGeneration,
      committed: values.get("abort-committed") ?? null,
      unflushed: values.get("abort-unflushed") ?? null,
    };
  }

  exerciseSqlCursorCounters() {
    const sql = this.ctx.storage.sql;
    sql.exec("CREATE TABLE sql_cursor_counts (value INTEGER)");
    const insert = sql.exec(
      "INSERT INTO sql_cursor_counts VALUES (1), (2), (3)",
    );
    const select = sql.exec(
      "SELECT value FROM sql_cursor_counts ORDER BY value",
    );
    const rowsRead = [select.rowsRead];
    select.next();
    rowsRead.push(select.rowsRead);
    select.next();
    rowsRead.push(select.rowsRead);
    select.next();
    rowsRead.push(select.rowsRead);
    select.next();
    rowsRead.push(select.rowsRead);

    return {
      insertRowsWritten: insert.rowsWritten,
      selectRowsWritten: select.rowsWritten,
      rowsRead,
    };
  }

  exerciseSqlCursorLaziness() {
    const sql = this.ctx.storage.sql;
    let created = false;
    let first = null;
    let secondError = "";
    let creationError = "";
    try {
      const cursor = sql.exec(`
        SELECT 1 AS value
        UNION ALL
        SELECT json_extract('not-json', '$') AS value
      `);
      created = true;
      first = cursor.next().value;
      try {
        cursor.next();
      } catch (error) {
        secondError = error.message;
      }
    } catch (error) {
      creationError = error.message;
    }
    return { created, first, secondError, creationError };
  }

  exerciseSqlCursorInterleaving() {
    const sql = this.ctx.storage.sql;
    sql.exec("CREATE TABLE sql_outer (value INTEGER)");
    sql.exec("INSERT INTO sql_outer VALUES (1), (2)");
    sql.exec("CREATE TABLE sql_inner (value TEXT)");
    sql.exec("INSERT INTO sql_inner VALUES ('a'), ('b')");

    const joined = [];
    const outer = sql.exec("SELECT value FROM sql_outer ORDER BY value");
    for (const outerRow of outer) {
      const inner = sql.exec("SELECT value FROM sql_inner ORDER BY value");
      for (const innerRow of inner) {
        joined.push([outerRow.value, innerRow.value]);
      }
    }
    return { joined, outerRowsRead: outer.rowsRead };
  }

  exerciseSqlPreparedBasics() {
    const sql = this.ctx.storage.sql;
    const prepared = sql.prepare("SELECT 789");
    const first = prepared();
    const second = prepared();
    const secondRows = [...second];
    const firstRows = [...first];

    const withBinding = sql.prepare("SELECT ? AS value");
    const boundRows = [...withBinding(456)];
    let bindingError = "";
    try {
      withBinding();
    } catch (error) {
      bindingError = error.message;
    }

    const whitespaceRows = [
      ...sql.prepare("SELECT 1;\n")(),
    ];

    return {
      firstRows,
      secondRows,
      boundRows,
      bindingError,
      whitespaceRows,
    };
  }

  exerciseSqlMultiStatement() {
    const sql = this.ctx.storage.sql;
    const cursor = sql.exec(`
      CREATE TABLE sql_multi (value INTEGER, name TEXT);
      CREATE INDEX sql_multi_name ON sql_multi(name);
      INSERT INTO sql_multi VALUES (123, 'abc');
      INSERT INTO sql_multi VALUES (456, 'def');
      SELECT value FROM sql_multi WHERE name = 'abc';
    `);
    const preparedRows = [
      ...sql.prepare("SELECT 1 AS value; SELECT 2 AS value;")(),
    ];
    const boundRows = [
      ...sql.exec("SELECT 1; SELECT ? AS value", 9),
    ];
    let trailingCommentError = "";
    try {
      sql.exec("SELECT 1; SELECT 2; -- trailing comment");
    } catch (error) {
      trailingCommentError = error.message;
    }

    return {
      rows: [...cursor],
      rowsWritten: cursor.rowsWritten,
      preparedRows,
      boundRows,
      trailingCommentError,
    };
  }

  exerciseSqlIngest() {
    const sql = this.ctx.storage.sql;
    const inputs = [
      "SELECT 123; SELECT 456;    ",
      "SELECT 123; SELECT 456;",
      "SELECT 123; SELECT 456",
      "SELECT 123; SELECT 45",
      "SELECT 123; SELECT ",
      "SELECT 123; SELECT",
      "SELECT 123; SELEC",
      "SELECT 123; S",
      "SELECT 123; ",
      "SELECT 123;",
      "SELECT 123",
    ];
    const remainders = inputs.map((input) => sql.ingest(input).remainder);

    sql.exec("CREATE TABLE sql_ingest_rows(value INTEGER, label TEXT)");
    const partial = sql.ingest(
      "INSERT INTO sql_ingest_rows VALUES (1, 'one');" +
      " INSERT INTO sql_ingest_rows VALUES (2, 'two');" +
      " INSERT INTO sql_ingest_rows VALUES (3, 'three')",
    );

    const trailingComment = sql.ingest(
      "SELECT 123; SELECT 456; -- trailing comment",
    ).remainder;
    const syntaxErrors = [
      "SELECT * bunk;",
      "INSER INTO xyz VALUES ('a'),('b');",
      "INSERT INTO xyz VALUES ('a')('b');",
    ].map((input) => {
      try {
        sql.ingest(input);
        return "";
      } catch (error) {
        return error.message;
      }
    });

    const streamInput =
      "INSERT INTO sql_ingest_rows VALUES (4, '😳');" +
      "INSERT INTO sql_ingest_rows VALUES (5, '🫠');" +
      "INSERT INTO sql_ingest_rows VALUES (6, '🔥😎🔥');";
    const bytes = new TextEncoder().encode(streamInput);
    const decoder = new TextDecoder();
    let buffer = "";
    let streamRowsWritten = 0;
    let streamStatementCount = 0;
    for (let offset = 0; offset < bytes.length; offset += 3) {
      buffer += decoder.decode(bytes.slice(offset, offset + 3), { stream: true });
      const result = sql.ingest(buffer);
      buffer = result.remainder;
      streamRowsWritten += result.rowsWritten;
      streamStatementCount += result.statementCount;
    }
    buffer += decoder.decode();
    const final = sql.ingest(buffer);
    streamRowsWritten += final.rowsWritten;
    streamStatementCount += final.statementCount;

    return {
      remainders,
      partial,
      trailingComment,
      syntaxErrors,
      streamRemainder: final.remainder,
      streamRowsWritten,
      streamStatementCount,
      rows: sql.exec(
        "SELECT value, label FROM sql_ingest_rows ORDER BY value",
      ).toArray(),
    };
  }

  exerciseSqlDuplicateColumns() {
    const sql = this.ctx.storage.sql;
    sql.exec("CREATE TABLE sql_dup_abc(a INT, b INT, c INT)");
    sql.exec("CREATE TABLE sql_dup_cde(c INT, d INT, e INT)");
    sql.exec("INSERT INTO sql_dup_abc VALUES (1,2,3),(4,5,6)");
    sql.exec("INSERT INTO sql_dup_cde VALUES (7,8,9),(1,2,3)");

    const prepared = sql.prepare(
      "SELECT * FROM sql_dup_abc, sql_dup_cde",
    );
    const objectRows = prepared().toArray();
    const rawCursor = prepared();
    const columnsBefore = rawCursor.columnNames;
    const rawRows = Array.from(rawCursor.raw());
    const columnsAfter = rawCursor.columnNames;
    const execCursor = sql.exec(
      "SELECT * FROM sql_dup_abc, sql_dup_cde",
    );
    const execColumns = execCursor.columnNames;
    const execRawWidth = execCursor.raw().next().value.length;
    const emptyColumns = sql.exec(
      "UPDATE sql_dup_abc SET a = 1 WHERE b = 123542",
    ).columnNames;

    return {
      objectWidths: objectRows.map((row) => Object.values(row).length),
      duplicateValues: objectRows.map((row) => row.c),
      columnsBefore,
      columnsAfter,
      rawRows,
      execColumns,
      execRawWidth,
      emptyColumns,
    };
  }

  exerciseSqlCursorLifetime() {
    const storage = this.ctx.storage;
    let sql = storage.sql;
    const cursor = sql.exec(`
      SELECT 1 AS value
      UNION ALL SELECT 2 AS value
      UNION ALL SELECT 3 AS value
    `);
    let prepared = sql.prepare(`
      SELECT 4 AS value
      UNION ALL SELECT 5 AS value
    `);
    const preparedCursor = prepared();

    storage.sql = null;
    prepared = null;
    sql = null;
    for (let i = 0; i < 8; i++) {
      __test_gc();
      const junk = [];
      for (let j = 0; j < 256; j++)
        junk.push({ i, j, data: "x".repeat(64) });
    }

    return {
      rows: cursor.toArray(),
      columns: cursor.columnNames,
      preparedRows: preparedCursor.toArray(),
      preparedColumns: preparedCursor.columnNames,
    };
  }

  exerciseSqlCompoundSelectLimit() {
    const sql = this.ctx.storage.sql;
    const withinLimit = sql.exec(
      "SELECT 1 AS value " +
      "UNION ALL SELECT 2 " +
      "UNION ALL SELECT 3 " +
      "UNION ALL SELECT 4 " +
      "UNION ALL SELECT 5",
    ).toArray().map((row) => row.value);
    let overLimitError = "";
    try {
      sql.exec(
        "SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3 " +
        "UNION ALL SELECT 4 UNION ALL SELECT 5 UNION ALL SELECT 6",
      );
    } catch (error) {
      overLimitError = error.message;
    }
    return { withinLimit, overLimitError };
  }

  exerciseSqlResourceLimits() {
    const sql = this.ctx.storage.sql;
    const errorOf = (callback) => {
      try {
        callback();
        return "";
      } catch (error) {
        return error.message;
      }
    };
    const columns = (count) => Array.from(
      { length: count },
      (_, index) => `1 AS c${index}`,
    ).join(",");
    const variables = (count) => Array.from(
      { length: count },
      (_, index) => index + 1,
    );
    const statementOfLength = (length) => {
      const prefix = "SELECT 1 AS value /*";
      const suffix = "*/";
      return prefix + "x".repeat(length - prefix.length - suffix.length) + suffix;
    };

    return {
      columnsWithin: sql.exec(`SELECT ${columns(100)}`).one().c99,
      columnsOver: errorOf(() => sql.exec(`SELECT ${columns(101)}`)),
      functionArgsWithin: sql.exec(
        `SELECT json_array(${Array(127).fill("1").join(",")}) AS value`,
      ).one().value.length,
      functionArgsOver: errorOf(() => sql.exec(
        `SELECT json_array(${Array(128).fill("1").join(",")})`,
      )),
      variablesWithin: sql.exec(
        "SELECT ?100 AS value",
        ...variables(100),
      ).one().value,
      variablesOver: errorOf(() => sql.exec(
        "SELECT ?101 AS value",
        ...variables(101),
      )),
      likeWithin: sql.exec(
        "SELECT 'a' LIKE ? AS matched",
        "a".repeat(50),
      ).one().matched,
      likeOver: errorOf(() => sql.exec(
        "SELECT 'a' LIKE ? AS matched",
        "a".repeat(51),
      ).one()),
      sqlLengthWithin: sql.exec(statementOfLength(100000)).one().value,
      sqlLengthOver: errorOf(() => sql.exec(statementOfLength(100001))),
    };
  }

  exerciseSqlFts() {
    const sql = this.ctx.storage.sql;
    sql.exec(`
      CREATE TABLE sql_fts_documents(
        id INTEGER PRIMARY KEY,
        title TEXT NOT NULL,
        content TEXT NOT NULL
      );
      CREATE VIRTUAL TABLE sql_fts USING FtS5(
        id, title, content, tokenize = porter
      );
      CREATE VIRTUAL TABLE sql_fts_vocab_col USING fTs5VoCaB(sql_fts, col);
      CREATE VIRTUAL TABLE sql_fts_vocab_row USING FtS5vOcAb(sql_fts, row);
      CREATE VIRTUAL TABLE sql_fts_vocab_instance USING fTs5VoCaB(
        sql_fts, instance
      );
      CREATE TRIGGER sql_fts_insert
      AFTER INSERT ON sql_fts_documents
      BEGIN
        INSERT INTO sql_fts(id, title, content)
          VALUES(new.id, new.title, new.content);
      END;
      CREATE TRIGGER sql_fts_update
      AFTER UPDATE ON sql_fts_documents
      BEGIN
        UPDATE sql_fts
          SET title = new.title, content = new.content
          WHERE id = old.id;
      END;
      CREATE TRIGGER sql_fts_delete
      AFTER DELETE ON sql_fts_documents
      BEGIN
        DELETE FROM sql_fts WHERE id = old.id;
      END;
      INSERT INTO sql_fts_documents(title, content)
        VALUES ('Document 1', 'This is the contents of document 1 (of 2).');
      INSERT INTO sql_fts_documents(title, content)
        VALUES ('Document 2', 'This is the content of document 2 (of 2).');
    `);

    const stemmedIds = sql.exec(
      "SELECT id FROM sql_fts WHERE sql_fts MATCH 'content' ORDER BY rank",
    ).toArray().map((row) => row.id);
    const ranked = sql.exec(`
      SELECT id, bm25(sql_fts) AS score
      FROM sql_fts WHERE sql_fts MATCH '2' ORDER BY rank
    `).toArray();
    const highlights = sql.exec(`
      SELECT highlight(sql_fts, 2, '<b>', '</b>') AS output
      FROM sql_fts WHERE sql_fts MATCH '2' ORDER BY rank
    `).toArray().map((row) => row.output);
    const snippets = sql.exec(`
      SELECT snippet(sql_fts, 2, '<b>', '</b>', '...', 4) AS output
      FROM sql_fts WHERE sql_fts MATCH '2' ORDER BY rank
    `).toArray().map((row) => row.output);
    const vocab = {
      row: sql.exec(
        "SELECT doc, cnt FROM sql_fts_vocab_row WHERE term = 'content'",
      ).one(),
      col: sql.exec(`
        SELECT col, doc, cnt FROM sql_fts_vocab_col
        WHERE term = 'content'
      `).one(),
      instances: sql.exec(`
        SELECT count(*) AS count FROM sql_fts_vocab_instance
        WHERE term = 'content'
      `).one().count,
    };

    sql.exec(
      "UPDATE sql_fts_documents SET content = 'changed' WHERE id = 1",
    );
    const afterUpdate = sql.exec(
      "SELECT id FROM sql_fts WHERE sql_fts MATCH 'content'",
    ).toArray().map((row) => row.id);
    sql.exec("DELETE FROM sql_fts_documents WHERE id = 2");
    const afterDelete = sql.exec(
      "SELECT id FROM sql_fts WHERE sql_fts MATCH 'content'",
    ).toArray().map((row) => row.id);

    return {
      stemmedIds,
      rankedIds: ranked.map((row) => row.id),
      scoresOrdered: ranked[0].score < ranked[1].score,
      highlights,
      snippets,
      vocab,
      afterUpdate,
      afterDelete,
    };
  }

  exerciseSqlVec() {
    const sql = this.ctx.storage.sql;
    sql.exec(`
      CREATE VIRTUAL TABLE sql_vec_memories USING VeC0(
        embedding float[3]
      );
      INSERT INTO sql_vec_memories(rowid, embedding) VALUES
        (1, '[1,0,0]'),
        (2, '[0,1,0]'),
        (3, '[0,0,1]');
    `);

    const nearest = sql.exec(`
      SELECT rowid FROM sql_vec_memories
      WHERE embedding MATCH '[0.9,0.1,0]' AND k = 2
      ORDER BY distance
    `).toArray().map((row) => row.rowid);

    sql.exec(`
      UPDATE sql_vec_memories SET embedding = '[0,0.9,0.1]' WHERE rowid = 1;
      DELETE FROM sql_vec_memories WHERE rowid = 3;
    `);

    return {
      enabled: Cloudflare.compatibilityFlags.sqlite_vec,
      version: sql.exec("SELECT vec_version() AS version").one().version,
      nearest,
      afterMutation: this.inspectSqlVec(),
    };
  }

  inspectSqlVec() {
    const sql = this.ctx.storage.sql;
    return {
      count: sql.exec("SELECT count(*) AS count FROM sql_vec_memories").one().count,
      nearest: sql.exec(`
        SELECT rowid FROM sql_vec_memories
        WHERE embedding MATCH '[0,1,0]' AND k = 2
        ORDER BY distance
      `).toArray().map((row) => row.rowid),
      shadowTables: sql.exec(`
        SELECT name FROM sqlite_schema
        WHERE type = 'table' AND name LIKE 'sql_vec_memories_%'
        ORDER BY name
      `).toArray().map((row) => row.name),
    };
  }

  exerciseSqlConstraints() {
    const storage = this.ctx.storage;
    const sql = storage.sql;
    sql.exec(`
      CREATE TABLE sql_checks(
        metadata TEXT,
        checked_col TEXT CHECK(checked_col IN ('A','B'))
      )
    `);
    sql.exec("INSERT INTO sql_checks(checked_col) VALUES ('A')");
    let checkError = "";
    try {
      sql.exec("INSERT INTO sql_checks(checked_col) VALUES ('C')");
    } catch (error) {
      checkError = error.message;
    }

    sql.exec("PRAGMA ignore_check_constraints = ON");
    sql.exec("INSERT INTO sql_checks(checked_col) VALUES ('C')");
    sql.exec(`
      ALTER TABLE sql_checks
      ADD COLUMN required_col TEXT CHECK(required_col IS NOT NULL)
    `);
    sql.exec("PRAGMA ignore_check_constraints = OFF");
    let alterCheckError = "";
    try {
      sql.exec(`
        ALTER TABLE sql_checks
        ADD COLUMN valid_col TEXT DEFAULT 'E'
          CHECK(valid_col IN ('E','F'))
      `);
    } catch (error) {
      alterCheckError = error.message;
    }
    const quickCheck = sql.exec("PRAGMA quick_check").toArray();

    const foreignKeysEnabled = sql.exec(
      "PRAGMA foreign_keys",
    ).one().foreign_keys;
    sql.exec(`
      CREATE TABLE sql_fk_users(id INTEGER PRIMARY KEY, name TEXT);
      CREATE TABLE sql_fk_posts(
        id INTEGER PRIMARY KEY,
        user_id INTEGER REFERENCES sql_fk_users(id),
        content TEXT
      );
    `);
    let immediateForeignKeyError = "";
    try {
      sql.exec(
        "INSERT INTO sql_fk_posts VALUES (1, 1, 'immediate orphan')",
      );
    } catch (error) {
      immediateForeignKeyError = error.message;
    }

    storage.transactionSync(() => {
      sql.exec("PRAGMA defer_foreign_keys = ON");
      sql.exec("INSERT INTO sql_fk_posts VALUES (1, 1, 'valid deferred')");
      sql.exec("INSERT INTO sql_fk_users VALUES (1, 'Alice')");
    });

    let deferredCommitError = "";
    try {
      storage.transactionSync(() => {
        sql.exec("PRAGMA defer_foreign_keys = ON");
        sql.exec("INSERT INTO sql_fk_posts VALUES (2, 2, 'invalid deferred')");
      });
    } catch (error) {
      deferredCommitError = error.message;
    }
    const rowsAfterFailedCommit = sql.exec(
      "SELECT id FROM sql_fk_posts ORDER BY id",
    ).toArray().map((row) => row.id);

    sql.exec("PRAGMA foreign_keys = OFF");
    sql.exec("INSERT INTO sql_fk_posts VALUES (3, 3, 'temporarily orphaned')");
    const violations = sql.exec("PRAGMA foreign_key_check").toArray();
    sql.exec("INSERT INTO sql_fk_users VALUES (3, 'Carol')");
    const repairedViolations = sql.exec("PRAGMA foreign_key_check").toArray();
    sql.exec("PRAGMA foreign_keys = ON");

    return {
      checkError,
      alterCheckError,
      quickCheck,
      foreignKeysEnabled,
      immediateForeignKeyError,
      deferredCommitError,
      rowsAfterFailedCommit,
      violations,
      repairedViolations,
    };
  }

  exerciseSqlCriticalFull() {
    const storage = this.ctx.storage;
    const sql = storage.sql;
    sql.exec("CREATE TABLE sql_critical_full(id INTEGER, value TEXT)");
    sql.exec("INSERT INTO sql_critical_full VALUES (1, 'committed')");
    sql.setMaxPageCountForTest(10);

    let fullError = "";
    let subsequentError = "";
    let transactionError = "";
    try {
      storage.transactionSync(() => {
        sql.exec("INSERT INTO sql_critical_full VALUES (2, 'rolled back')");
        try {
          sql.exec(
            "INSERT INTO sql_critical_full VALUES (3, ?)",
            "x".repeat(1000000),
          );
        } catch (error) {
          fullError = error.message;
        }
        try {
          sql.exec("INSERT INTO sql_critical_full VALUES (4, 'must fail')");
        } catch (error) {
          subsequentError = error.message;
        }
      });
    } catch (error) {
      transactionError = error.message;
    }
    if (subsequentError !== fullError)
      throw new Error("critical SQL error was not cached");
    if (!transactionError.includes("earlier SQL critical error"))
      throw new Error("critical SQL transaction unexpectedly committed");
    return "caught";
  }

  sqlCriticalFullIds() {
    return this.ctx.storage.sql.exec(
      "SELECT id FROM sql_critical_full ORDER BY id",
    ).toArray().map((row) => row.id);
  }

  exerciseSqlCriticalFullRollback() {
    const storage = this.ctx.storage;
    const sql = storage.sql;
    sql.exec("CREATE TABLE sql_critical_rollback(id INTEGER, value TEXT)");
    sql.exec("INSERT INTO sql_critical_rollback VALUES (1, 'committed')");
    sql.setMaxPageCountForTest(10);

    let fullError = "";
    let transactionError = "";
    try {
      storage.transactionSync(() => {
        sql.exec("INSERT INTO sql_critical_rollback VALUES (2, 'rolled back')");
        try {
          sql.exec(
            "INSERT INTO sql_critical_rollback VALUES (3, ?)",
            "x".repeat(1000000),
          );
        } catch (error) {
          fullError = error.message;
        }
        throw new Error("escaping application error");
      });
    } catch (error) {
      transactionError = error.message;
    }
    if (!fullError.includes("database or disk is full"))
      throw new Error("SQLITE_FULL was not observed");
    if (transactionError !== "escaping application error")
      throw new Error("critical SQL error masked application rollback");
    return "caught";
  }

  sqlCriticalRollbackIds() {
    return this.ctx.storage.sql.exec(
      "SELECT id FROM sql_critical_rollback ORDER BY id",
    ).toArray().map((row) => row.id);
  }

  async exerciseSqlManualRollback() {
    const storage = this.ctx.storage;
    const sql = storage.sql;
    sql.exec("CREATE TABLE sql_manual_rollback(id INTEGER)");
    sql.exec("INSERT INTO sql_manual_rollback VALUES (1)");

    const result = await storage.transaction(async (transaction) => {
      sql.exec("INSERT INTO sql_manual_rollback VALUES (2)");
      await transaction.transaction(async () => {
        sql.exec("INSERT INTO sql_manual_rollback VALUES (3)");
      });
      transaction.rollback();
      return "rolled back";
    });
    const syncResult = storage.transactionSync((transaction) => {
      sql.exec("INSERT INTO sql_manual_rollback VALUES (4)");
      transaction.rollback();
      return "sync rolled back";
    });
    return {
      result,
      syncResult,
      ids: sql.exec(
        "SELECT id FROM sql_manual_rollback ORDER BY id",
      ).toArray().map((row) => row.id),
    };
  }

  async exerciseSqlCriticalFullAsyncRollback() {
    const storage = this.ctx.storage;
    const sql = storage.sql;
    sql.exec("CREATE TABLE sql_critical_async(id INTEGER, value TEXT)");
    sql.exec("INSERT INTO sql_critical_async VALUES (1, 'committed')");
    sql.setMaxPageCountForTest(10);

    let transactionError = "";
    try {
      await storage.transaction(async (transaction) => {
        sql.exec("INSERT INTO sql_critical_async VALUES (2, 'rolled back')");
        try {
          sql.exec(
            "INSERT INTO sql_critical_async VALUES (3, ?)",
            "x".repeat(1000000),
          );
        } catch {}
        transaction.rollback();
      });
    } catch (error) {
      transactionError = error.message;
    }
    if (!transactionError.includes("database or disk is full"))
      throw new Error("manual rollback did not preserve the critical error");
    return "caught";
  }

  sqlCriticalAsyncIds() {
    return this.ctx.storage.sql.exec(
      "SELECT id FROM sql_critical_async ORDER BY id",
    ).toArray().map((row) => row.id);
  }

  // Shared body for the injected statement-time critical errors: run a
  // transaction whose second write fails via `failingExec`, assert the error
  // matches, is cached, and blocks the commit. Mirrors Workerd's SQLITE_FULL
  // shape for the other auto-rollback codes.
  _exerciseInjectedCriticalError(table, expected, failingExec) {
    const storage = this.ctx.storage;
    const sql = storage.sql;
    sql.exec(`CREATE TABLE ${table}(id INTEGER, value TEXT)`);
    sql.exec(`INSERT INTO ${table} VALUES (1, 'committed')`);

    let injectedError = "";
    let subsequentError = "";
    let transactionError = "";
    try {
      storage.transactionSync(() => {
        sql.exec(`INSERT INTO ${table} VALUES (2, 'rolled back')`);
        try {
          failingExec();
        } catch (error) {
          injectedError = error.message;
        }
        try {
          sql.exec(`INSERT INTO ${table} VALUES (4, 'must fail')`);
        } catch (error) {
          subsequentError = error.message;
        }
      });
    } catch (error) {
      transactionError = error.message;
    }
    if (!injectedError.includes(expected))
      throw new Error(`"${expected}" was not observed: ${injectedError}`);
    if (subsequentError !== injectedError)
      throw new Error("critical SQL error was not cached");
    if (!transactionError.includes("earlier SQL critical error"))
      throw new Error("critical SQL transaction unexpectedly committed");
    return "caught";
  }

  exerciseSqlCriticalInterrupt() {
    const sql = this.ctx.storage.sql;
    return this._exerciseInjectedCriticalError(
      "sql_critical_interrupt",
      "interrupted",
      () => {
        sql.setInterruptFaultForTest(true);
        try {
          sql.exec("INSERT INTO sql_critical_interrupt VALUES (3, 'lost')");
        } finally {
          sql.setInterruptFaultForTest(false);
        }
      },
    );
  }

  sqlCriticalInterruptIds() {
    return this.ctx.storage.sql.exec(
      "SELECT id FROM sql_critical_interrupt ORDER BY id",
    ).toArray().map((row) => row.id);
  }

  exerciseSqlCriticalNomem() {
    const sql = this.ctx.storage.sql;
    sql.registerNomemFunctionForTest();
    return this._exerciseInjectedCriticalError(
      "sql_critical_nomem",
      "out of memory",
      () => {
        sql.exec(
          "INSERT INTO sql_critical_nomem VALUES (3, cells_nomem_for_test())",
        );
      },
    );
  }

  sqlCriticalNomemIds() {
    return this.ctx.storage.sql.exec(
      "SELECT id FROM sql_critical_nomem ORDER BY id",
    ).toArray().map((row) => row.id);
  }

  exerciseSqlCriticalIoerr() {
    const sql = this.ctx.storage.sql;
    // A one-page cache forces the large write to spill to disk mid-statement,
    // the same trick Workerd's SQLITE_IOERR test uses.
    sql.setCacheSizeForTest(1);
    return this._exerciseInjectedCriticalError(
      "sql_critical_ioerr",
      "disk I/O error",
      () => {
        sql.setWriteFaultForTest(true);
        try {
          sql.exec(
            "INSERT INTO sql_critical_ioerr VALUES (3, ?)",
            "x".repeat(1000000),
          );
        } finally {
          sql.setWriteFaultForTest(false);
        }
      },
    );
  }

  sqlCriticalIoerrIds() {
    return this.ctx.storage.sql.exec(
      "SELECT id FROM sql_critical_ioerr ORDER BY id",
    ).toArray().map((row) => row.id);
  }

  exerciseSqlCommitIoerr() {
    const storage = this.ctx.storage;
    const sql = storage.sql;
    sql.exec("CREATE TABLE sql_commit_ioerr(id INTEGER, value TEXT)");
    sql.exec("INSERT INTO sql_commit_ioerr VALUES (1, 'committed')");

    let transactionError = "";
    try {
      storage.transactionSync(() => {
        sql.exec("INSERT INTO sql_commit_ioerr VALUES (2, 'lost at commit')");
        // The write stays in the default page cache until COMMIT flushes it,
        // so the armed fault fires at commit time, not during the statement.
        sql.setWriteFaultForTest(true);
      });
    } catch (error) {
      transactionError = error.message;
    } finally {
      sql.setWriteFaultForTest(false);
    }
    let subsequentError = "";
    try {
      sql.exec("INSERT INTO sql_commit_ioerr VALUES (3, 'after break')");
    } catch (error) {
      subsequentError = error.message;
    }
    if (!transactionError.includes("disk I/O error"))
      throw new Error("commit-time SQLITE_IOERR was not observed: " +
        transactionError);
    if (!subsequentError.includes("disk I/O error"))
      throw new Error("commit failure did not poison the actor");
    return "caught";
  }

  sqlCommitIoerrIds() {
    return this.ctx.storage.sql.exec(
      "SELECT id FROM sql_commit_ioerr ORDER BY id",
    ).toArray().map((row) => row.id);
  }

  exerciseSqlStatementCache() {
    const sql = this.ctx.storage.sql;
    const cacheState = (query) => {
      const cursor = sql.exec(query);
      cursor.toArray();
      return cursor.reusedCachedQueryForTest;
    };

    const literal = [
      cacheState("SELECT 179321 AS value"),
      cacheState("SELECT 179321 AS value"),
      cacheState("SELECT 179321 AS value"),
    ];
    const computedQuery = "SELECT '" + "x".repeat(4) + "' AS value";
    const computed = [
      cacheState(computedQuery),
      cacheState(computedQuery),
    ];

    sql.exec("CREATE TABLE sql_cache_schema(a INTEGER)");
    sql.exec("INSERT INTO sql_cache_schema VALUES (1)");
    const beforeAlter = sql.exec(
      "SELECT * FROM sql_cache_schema",
    );
    const beforeAlterReused = beforeAlter.reusedCachedQueryForTest;
    const beforeAlterRows = beforeAlter.toArray();
    sql.exec("ALTER TABLE sql_cache_schema ADD COLUMN b INTEGER");
    const afterAlter = sql.exec(
      "SELECT * FROM sql_cache_schema",
    );
    const afterAlterReused = afterAlter.reusedCachedQueryForTest;
    const afterAlterRows = afterAlter.toArray();

    sql.exec("CREATE TABLE sql_cache_busy(value INTEGER)");
    sql.exec("INSERT INTO sql_cache_busy VALUES (1), (2), (3)");
    const first = sql.exec(
      "SELECT value FROM sql_cache_busy ORDER BY value",
    );
    const overlapping = sql.exec(
      "SELECT value FROM sql_cache_busy ORDER BY value",
    );
    const overlapReused = overlapping.reusedCachedQueryForTest;
    const overlapRows = overlapping.toArray();
    const firstRows = first.toArray();
    const afterBusy = sql.exec(
      "SELECT value FROM sql_cache_busy ORDER BY value",
    );
    const afterBusyReused = afterBusy.reusedCachedQueryForTest;
    const afterBusyRows = afterBusy.toArray();

    return {
      literal,
      computed,
      beforeAlterReused,
      beforeAlterRows,
      afterAlterReused,
      afterAlterRows,
      overlapReused,
      overlapRows,
      firstRows,
      afterBusyReused,
      afterBusyRows,
    };
  }

  exerciseSqlDatabaseSize() {
    const sql = this.ctx.storage.sql;
    const before = sql.databaseSize;
    sql.exec("CREATE TABLE sql_size_page (value TEXT)");
    const afterCreate = sql.databaseSize;
    sql.exec("DROP TABLE sql_size_page");
    const afterDrop = sql.databaseSize;
    return {
      beforePositive: before > 0,
      grewByPage: afterCreate > before,
      reclaimed: afterDrop === before,
      growth: afterCreate - before,
    };
  }

  exerciseSqlAuthorization() {
    const sql = this.ctx.storage.sql;
    const attempt = (statement, cleanup = null) => {
      try {
        sql.exec(statement).toArray();
        if (cleanup) sql.exec(cleanup).toArray();
        return { blocked: false, message: "" };
      } catch (error) {
        return { blocked: true, message: error.message };
      }
    };

    const transaction = attempt("BEGIN TRANSACTION", "ROLLBACK");
    const savepoint = attempt("SAVEPOINT user_savepoint", "RELEASE user_savepoint");
    const hardHeapLimit = attempt("PRAGMA hard_heap_limit = 1024");
    const pageSizeWrite = attempt("PRAGMA page_size = 8192");
    const invalidBoolean = attempt("PRAGMA defer_foreign_keys = abcd");
    const attach = attempt("ATTACH ':memory:' AS other", "DETACH other");
    // The replication-critical pragmas: each would perturb state celld-ltx
    // depends on (autocheckpoint ownership, WAL mode, the pinned durability
    // level, the second connection's ability to open the file, unreplicated
    // WAL truncation). All must stay behind the default-deny arm.
    const walAutocheckpoint = attempt("PRAGMA wal_autocheckpoint = 1000");
    const walCheckpoint = attempt("PRAGMA wal_checkpoint(TRUNCATE)");
    const journalMode = attempt("PRAGMA journal_mode = DELETE");
    const synchronous = attempt("PRAGMA synchronous = OFF");
    const lockingMode = attempt("PRAGMA locking_mode = EXCLUSIVE");
    // VACUUM has no authorizer action code of its own; the ATTACH deny is
    // what blocks it (SQLite implements VACUUM via an internal ATTACH).
    // VACUUM INTO would additionally be an arbitrary file write.
    const vacuum = attempt("VACUUM");
    const vacuumInto = attempt("VACUUM INTO '/tmp/vacuum-escape.db'");
    const tempTable = attempt(
      "CREATE TEMP TABLE user_temp(value INTEGER)",
      "DROP TABLE user_temp",
    );
    const invalidVtable = attempt(
      "CREATE VIRTUAL TABLE invalid_module USING fts5abcd(value)",
    );
    const sqliteVersion = attempt("SELECT sqlite_version()");

    sql.exec("CREATE TABLE sql_authorized_table(value INTEGER)");
    const dataVersion = sql.exec("PRAGMA data_version").one().data_version;
    const tableInfo = sql.exec(
      "PRAGMA table_info(sql_authorized_table)",
    ).toArray();
    const quickCheck = sql.exec("PRAGMA quick_check").one().quick_check;
    const abs = sql.exec("SELECT abs(-123) AS value").one().value;
    sql.exec("PRAGMA defer_foreign_keys = 'yes'");
    const validBoolean = sql.exec(
      "PRAGMA defer_foreign_keys",
    ).one().defer_foreign_keys;
    const optimizeAllowed = Array.isArray(
      sql.exec("PRAGMA optimize(0x7fffffff)").toArray(),
    );
    const analyzeAllowed = Array.isArray(sql.exec("ANALYZE").toArray());

    return {
      denied: [
        transaction,
        savepoint,
        hardHeapLimit,
        pageSizeWrite,
        invalidBoolean,
        attach,
        walAutocheckpoint,
        walCheckpoint,
        journalMode,
        synchronous,
        lockingMode,
        vacuum,
        vacuumInto,
        tempTable,
        invalidVtable,
        sqliteVersion,
      ].map(({ blocked }) => blocked),
      denialMessages: [
        transaction,
        savepoint,
        hardHeapLimit,
        pageSizeWrite,
        invalidBoolean,
        attach,
        walAutocheckpoint,
        walCheckpoint,
        journalMode,
        synchronous,
        lockingMode,
        vacuum,
        vacuumInto,
        tempTable,
        invalidVtable,
        sqliteVersion,
      ].map(({ message }) => message),
      dataVersionIsNumber: typeof dataVersion === "number",
      tableInfoName: tableInfo[0].name,
      quickCheck,
      abs,
      validBoolean,
      optimizeAllowed,
      analyzeAllowed,
    };
  }

  async exerciseNestedTransactions() {
    const storage = this.ctx.storage;

    await storage.transaction(async (outer) => {
      await outer.put("outer", 1);
      await outer.transaction(async (inner) => {
        await inner.put("nested", 2);
      });
      try {
        await outer.transaction(async (inner) => {
          await inner.put("rolledBack", 3);
          throw new Error("roll back child");
        });
      } catch (error) {
        if (error.message !== "roll back child") throw error;
      }
      await outer.put("after", 4);
    });

    return {
      outer: await storage.get("outer"),
      nested: await storage.get("nested"),
      rolledBack: await storage.get("rolledBack"),
      after: await storage.get("after"),
    };
  }

  async exerciseBatchAtomicityInsideTransaction() {
    const storage = this.ctx.storage;
    // This used to stage its abort with a trigger on celld's internal `kv`
    // table. celld's tables are `_cf_*` now and application SQL cannot reach
    // them (denoland/celld#122), which is also Cloudflare's rule -- so the
    // abort is staged on a table the application owns, and what this covers
    // is that a KV write and application SQL share one transaction: when a
    // statement aborts, the KV write made before it rolls back with it, and
    // a KV write after the failure still commits.
    storage.sql.exec("CREATE TABLE guard (k TEXT PRIMARY KEY)");
    storage.sql.exec(`
      CREATE TRIGGER reject_bad_runtime_key
      BEFORE INSERT ON guard WHEN NEW.k='bad'
      BEGIN SELECT RAISE(ABORT, 'rejected runtime test key'); END;
    `);
    await storage.put({
      goodDelete: "must stay",
      badDelete: "must stay",
    });
    // A statement that aborts inside a transaction fails that statement and
    // leaves the transaction usable, which is what the guard table shows.
    let threw = false;
    let reachedInternal = null;
    await storage.transaction(async (transaction) => {
      try {
        storage.sql.exec("INSERT INTO guard VALUES ('bad')");
      } catch {
        threw = true;
      }
      await transaction.put("after", "kept");
    });
    // The reservation itself: application SQL cannot read, write or hang a
    // trigger on celld's tables.
    try {
      // A column read, not count(*): SQLite authorizes those differently.
      storage.sql.exec("SELECT k FROM _cf_KV");
      reachedInternal = "read";
    } catch {
      try {
        storage.sql.exec(`
          CREATE TRIGGER reject_internal BEFORE INSERT ON _cf_KV
          BEGIN SELECT RAISE(ABORT, 'no'); END;
        `);
        reachedInternal = "trigger";
      } catch {
        reachedInternal = "denied";
      }
    }
    return {
      threw,
      reachedInternal,
      goodDelete: await storage.get("goodDelete"),
      badDelete: await storage.get("badDelete"),
      after: await storage.get("after"),
    };
  }

  async exerciseStructuredCloneValues() {
    const storage = this.ctx.storage;
    const value = {
      date: new Date("2026-07-23T12:34:56.789Z"),
      map: new Map([["answer", 42]]),
      set: new Set(["a", "b"]),
      bytes: new Uint8Array([0, 1, 127, 255]),
      big: 9007199254740993n,
      pattern: /cells/gi,
    };
    value.self = value;

    await storage.put("structured", value);
    value.map.set("mutatedAfterPut", true);
    value.bytes[0] = 99;

    const first = await storage.get("structured");
    first.map.set("mutatedAfterGet", true);
    first.bytes[1] = 99;
    const second = await storage.get("structured");

    return {
      date: second.date.toISOString(),
      map: second.map.get("answer"),
      mapWasCloned: !second.map.has("mutatedAfterPut") &&
        !second.map.has("mutatedAfterGet"),
      set: Array.from(second.set).join(","),
      bytes: Array.from(second.bytes).join(","),
      big: second.big.toString(),
      pattern: `${second.pattern.source}/${second.pattern.flags}`,
      cycle: second.self === second,
    };
  }

  async readHistoricalSerializedBooleans() {
    return Promise.all([
      this.ctx.storage.get("wire-v0"),
      this.ctx.storage.get("wire-v13"),
      this.ctx.storage.get("wire-v14"),
      this.ctx.storage.get("wire-v15"),
    ]);
  }

  async readLegacyJsonValue() {
    return this.ctx.storage.get("legacy-json");
  }

  async readCorruptValue() {
    try {
      await this.ctx.storage.get("corrupt");
      return { threw: false, message: "" };
    } catch (error) {
      return {
        threw: true,
        message: String(error && error.message || error),
      };
    }
  }

  readCorruptSyncValue() {
    try {
      this.ctx.storage.kv.get("corrupt");
      return { threw: false, message: "" };
    } catch (error) {
      return {
        threw: true,
        message: String(error && error.message || error),
      };
    }
  }

  async readContextId() {
    return {
      id: this.ctx.id.toString(),
      name: this.ctx.id.name,
    };
  }

  async exerciseDeleteAll() {
    // Mirrors delete-all-deletes-alarm-test.js: set an alarm and KV, confirm the
    // alarm is readable, deleteAll(), then observe that KV is always cleared and
    // the alarm is deleted or preserved per the delete_all_deletes_alarm compat
    // flag. `value` is dropped from the JSON when undefined, so its absence in
    // the asserted object confirms KV was deleted.
    const storage = this.ctx.storage;
    await storage.put("discarded", 1);
    await storage.setAlarm(123456);
    const alarmBefore = await storage.getAlarm();
    await storage.deleteAll();
    return {
      alarmBefore,
      value: await storage.get("discarded"),
      alarm: await storage.getAlarm(),
    };
  }

  async exerciseRepeatedDeleteAllWithoutAlarm() {
    const storage = this.ctx.storage;
    await storage.deleteAlarm();
    await storage.put("discarded", 1);
    await storage.deleteAll();
    await storage.deleteAll();
    return {
      value: await storage.get("discarded"),
      alarm: await storage.getAlarm(),
    };
  }

  async deleteAllDuringAlarm() {
    const storage = this.ctx.storage;
    await storage.put("discardedDuringAlarm", 1);
    await storage.deleteAll();
    return {
      value: await storage.get("discardedDuringAlarm"),
      alarm: await storage.getAlarm(),
    };
  }

  async exerciseAlarmTransactions() {
    const storage = this.ctx.storage;
    await storage.setAlarm(2000);
    try {
      await storage.transaction(async (transaction) => {
        await transaction.setAlarm(1000);
        throw new Error("roll back alarm");
      });
    } catch (error) {
      if (error.message !== "roll back alarm") throw error;
    }
    const rolledBack = await storage.getAlarm();

    let nestedRollback;
    await storage.transaction(async (outer) => {
      await outer.setAlarm(3000);
      try {
        await outer.transaction(async (inner) => {
          await inner.setAlarm(4000);
          throw new Error("roll back nested alarm");
        });
      } catch (error) {
        if (error.message !== "roll back nested alarm") throw error;
      }
      nestedRollback = await outer.getAlarm();
    });

    return {
      rolledBack,
      nestedRollback,
      committed: await storage.getAlarm(),
    };
  }

  async exerciseDeferredAlarmTransactions() {
    const storage = this.ctx.storage;
    const duringHandler = await storage.getAlarm();

    try {
      await storage.transaction(async (transaction) => {
        await transaction.setAlarm(2000);
        throw new Error("roll back deferred alarm");
      });
    } catch (error) {
      if (error.message !== "roll back deferred alarm") throw error;
    }
    const rootRollback = await storage.getAlarm();

    let nestedRollback;
    await storage.transaction(async (outer) => {
      try {
        await outer.transaction(async (inner) => {
          await inner.setAlarm(4000);
          throw new Error("roll back nested deferred alarm");
        });
      } catch (error) {
        if (error.message !== "roll back nested deferred alarm") throw error;
      }
      nestedRollback = await outer.getAlarm();
      await outer.setAlarm(3000);
    });

    return {
      duringHandler,
      rootRollback,
      nestedRollback,
      committed: await storage.getAlarm(),
    };
  }

  async configureAlarm(mode = "consume") {
    await this.ctx.storage.put("alarmMode", mode);
    await this.ctx.storage.setAlarm(123456);
  }

  async waitForScheduledAlarm() {
    const scheduledTime = Date.now() + 10;
    const signal = Promise.withResolvers();
    this.alarmSignal = signal;
    await this.ctx.storage.setAlarm(scheduledTime);
    await signal.promise;
    return {
      scheduledTime,
      observedScheduledTime: this.lastAlarmInfo?.scheduledTime,
      retryCount: this.lastAlarmInfo?.retryCount,
      isRetry: this.lastAlarmInfo?.isRetry,
      alarmAfterHandler: await this.ctx.storage.getAlarm(),
      firedAt: this.alarmFiredAt,
    };
  }

  async waitForScheduledAlarmAfterAsyncBoundary() {
    await new Promise((resolve) => setTimeout(resolve, 1));
    return this.waitForScheduledAlarm();
  }

  async waitForAlarmDeletion() {
    this.alarmsTriggered = 0;
    await this.ctx.storage.setAlarm(Date.now() + 60_000);
    await this.ctx.storage.deleteAlarm();
    const deletedBeforeRunning = await this.ctx.storage.getAlarm();

    const scheduledTime = Date.now() + 10;
    const signal = Promise.withResolvers();
    this.alarmDeleteSignal = signal;
    await this.ctx.storage.setAlarm(scheduledTime);
    await signal.promise;
    return {
      scheduledTime,
      deletedBeforeRunning,
      observedDuringHandler: this.alarmObservedDuringDelete,
      alarmsTriggered: this.alarmsTriggered,
      alarmAfterHandler: await this.ctx.storage.getAlarm(),
    };
  }

  async alarm(alarmInfo) {
    this.lastAlarmInfo = alarmInfo;
    this.alarmFiredAt = Date.now();
    if (this.alarmSignal) {
      this.alarmSignal.resolve();
      this.alarmSignal = undefined;
      return;
    }
    if (this.alarmDeleteSignal) {
      this.alarmsTriggered++;
      this.alarmObservedDuringDelete = await this.ctx.storage.getAlarm();
      // Deleting the currently-running alarm is harmless. A newly queued alarm,
      // however, is deleted and therefore must not trigger a second invocation.
      await this.ctx.storage.deleteAlarm();
      await this.ctx.storage.setAlarm(Date.now() + 60_000);
      await this.ctx.storage.deleteAlarm();
      this.alarmDeleteSignal.resolve();
      this.alarmDeleteSignal = undefined;
      return;
    }
    const storage = this.ctx.storage;
    const observed = await storage.getAlarm();
    const mode = await storage.get("alarmMode");
    if (mode === "fail") {
      throw new Error("user alarm failure");
    }
    if (mode === "rearm") {
      await storage.setAlarm(654321);
    }
    await storage.put("alarmObserved", observed === null ? "null" : observed);
    await storage.put("alarmIdName", this.ctx.id.name ?? "<undefined>");
  }

  async readAlarmObservation() {
    return {
      observed: await this.ctx.storage.get("alarmObserved"),
      alarm: await this.ctx.storage.getAlarm(),
    };
  }

  async readAlarmIdName() {
    return this.ctx.storage.get("alarmIdName");
  }
}

let failingInitializationAttempts = 0;

export class FailingInitializationDO {
  constructor(ctx) {
    this.attempt = ++failingInitializationAttempts;
    this.ready = false;
    ctx.blockConcurrencyWhile(async () => {
      if (this.attempt === 1) {
        throw new Error("test initialization failure");
      }
      this.ready = true;
    });
  }

  status() {
    return { attempt: this.attempt, ready: this.ready };
  }
}

// Derived from src/workerd/api/tests/websocket-hibernation.js.
export class WebSocketHibernationDO {
  constructor(state) {
    this.state = state;
  }

  // celld#41: stands in for a heap over the admission share, which a test
  // cannot reach by allocating.
  forceHeapAdmissionRefusal(force) {
    if (typeof __test_force_heap_admission_refusal !== "function") {
      throw new Error("heap-admission test hook is unavailable");
    }
    __test_force_heap_admission_refusal(force);
    return { forced: force };
  }

  async fetch(request) {
    const upgradeHeader = request.headers.get("Upgrade");
    if (!upgradeHeader || upgradeHeader !== "websocket") {
      return new Response("Expected Upgrade: websocket", { status: 426 });
    }

    const pair = new WebSocketPair();
    const server = pair[0];
    if (request.url.endsWith("/hibernation")) {
      this.state.acceptWebSocket(server, ["hibernation"]);
      // Date, Map and Set are structured-cloneable and JSON is not enough
      // for any of them: JSON turns the Date into a string and the Map and
      // Set into `{}`. denoland/celld#126.
      server.serializeAttachment({
        kind: "hibernation",
        at: new Date(86_400_000),
        counts: new Map([["a", 1]]),
        tags: new Set(["x"]),
        bin: new Uint8Array([1, 2, 3]),
      });
    } else {
      server.accept();
      server.addEventListener("message", () => {
        server.send("regular message from DO");
      });
      server.addEventListener("close", (event) => {
        this.lastClose = {
          kind: "regular",
          code: event.code,
          reason: event.reason,
          wasClean: event.wasClean,
        };
        server.close(1000, "regular close from DO");
      });
    }

    return new Response(null, {
      status: 101,
      webSocket: pair[1],
    });
  }

  socketInventory() {
    const sockets = this.state.getWebSockets("hibernation");
    const attachment = sockets[0]?.deserializeAttachment() ?? null;
    if (attachment === null) return { count: sockets.length, attachment: null };
    // Report the reconstructed types, not the values: a JSON round trip
    // answers "string"/"object"/"object" here instead.
    return {
      count: sockets.length,
      attachment: {
        kind: attachment.kind,
        atIsDate: attachment.at instanceof Date,
        atTime: attachment.at instanceof Date ? attachment.at.getTime() : null,
        countsIsMap: attachment.counts instanceof Map,
        countsA: attachment.counts instanceof Map
          ? attachment.counts.get("a")
          : null,
        tagsIsSet: attachment.tags instanceof Set,
        binIsU8: attachment.bin instanceof Uint8Array,
      },
    };
  }

  closeObservation() {
    return this.lastClose ?? null;
  }

  webSocketMessage(ws) {
    ws.send("Hibernatable message from DO.");
  }

  webSocketClose(ws, code, reason, wasClean) {
    this.lastClose = {
      kind: "hibernatable",
      code,
      reason,
      wasClean,
    };
    ws.close(1000, "Hibernatable close from DO");
  }
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname === "/__workerd-rpc") {
      const body = await request.json();
      if (
        typeof body !== "object" || body === null ||
        typeof body.name !== "string" ||
        typeof body.method !== "string" ||
        !Array.isArray(body.args) ||
        ![undefined, "NS", "WS", "FI"].includes(body.binding)
      ) {
        return Response.json({ error: "invalid_request" }, { status: 400 });
      }
      const namespace = body.binding === "WS"
        ? env.WS
        : body.binding === "FI"
        ? env.FI
        : env.NS;
      const stub = namespace.getByName(body.name);
      return Response.json(await stub[body.method](...body.args));
    }
    if (url.pathname === "/__workerd-fetch") {
      const name = url.searchParams.get("name");
      const path = url.searchParams.get("path");
      if (name === null || path === null || !path.startsWith("/")) {
        return Response.json({ error: "invalid_request" }, { status: 400 });
      }
      return env.NS.getByName(name).fetch(
        new Request(`http://actor.test${path}`, request),
      );
    }
    if (url.pathname.startsWith("/__workerd-ws/")) {
      const name = url.searchParams.get("name");
      if (name === null) {
        return Response.json({ error: "invalid_request" }, { status: 400 });
      }
      const path = url.pathname.endsWith("/hibernation")
        ? "/hibernation"
        : "/regular";
      return env.WS.getByName(name).fetch(
        new Request(`http://actor.test${path}`, request),
      );
    }
    return new Response("ok");
  },
};
