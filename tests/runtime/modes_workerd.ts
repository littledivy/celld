// The workerd compatibility suite, extracted verbatim from runtime_modes.ts.
// One driver, `workerdCompatibilityRunsAcrossRuntimeModes`, and the
// assertions it runs. The harness lives in modes_shared.ts.
import assert from "node:assert/strict";
import {
  availableLoopbackPort,
  binary,
  installationStorageConfig,
  listeningDemoPorts,
  localServer,
  managedBucket,
  type ManagedStorageOrigin,
  origin,
  skipFlakyUnderLoad,
  stop,
  waitForBody,
  waitForNewDemoPort,
} from "./modes_shared.ts";

async function callWorkerdRpc(
  port: number,
  name: string,
  method: string,
  args: unknown[] = [],
  binding: "NS" | "WS" | "FI" = "NS",
): Promise<unknown> {
  const response = await fetch(`http://127.0.0.1:${port}/__workerd-rpc`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ name, method, args, binding }),
    signal: AbortSignal.timeout(10_000),
  });
  const text = await response.text();
  assert.equal(
    response.status,
    200,
    `${name}.${method} failed with ${response.status}: ${text}`,
  );
  return JSON.parse(text);
}

async function callWorkerdRpcFailure(
  port: number,
  name: string,
  method: string,
  args: unknown[] = [],
  binding: "NS" | "WS" | "FI" = "NS",
): Promise<string> {
  const response = await fetch(`http://127.0.0.1:${port}/__workerd-rpc`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ name, method, args, binding }),
    signal: AbortSignal.timeout(10_000),
  });
  const text = await response.text();
  assert.equal(
    response.status,
    500,
    `${name}.${method} unexpectedly returned ${response.status}: ${text}`,
  );
  return text;
}

function workerdFetchUrl(
  port: number,
  name: string,
  path: string,
): string {
  const query = new URLSearchParams({ name, path });
  return `http://127.0.0.1:${port}/__workerd-fetch?${query}`;
}

async function assertWorkerdStreamingIngestion(
  port: number,
  mode: string,
): Promise<void> {
  const rows = Array.from(
    { length: 64 },
    (_, id) =>
      `INSERT INTO sql_streaming_ingest VALUES (${id}, 'row-${id}-😳-${"x".repeat(1024)}');`,
  ).join("");
  const response = await fetch(
    workerdFetchUrl(port, `${mode}-streaming-ingestion`, "/streaming-ingestion"),
    {
      method: "POST",
      body: rows,
      signal: AbortSignal.timeout(10_000),
    },
  );
  const text = await response.text();
  assert.equal(
    response.status,
    200,
    `${mode} streaming ingestion failed: ${text}`,
  );
  const result = JSON.parse(text) as Record<string, unknown>;
  assert.ok(Number(result.chunkCount) >= 1);
  assert.equal(result.rowsWritten, 64);
  assert.equal(result.statementCount, 64);
  assert.equal(result.remainder, "");
  assert.equal(result.count, 64);
  assert.equal(result.corrupted, 0);
  assert.match(String(result.first), /^row-0-😳-/);
  assert.match(String(result.last), /^row-63-😳-/);
}

async function assertWorkerdRequestCancellation(
  port: number,
  mode: string,
): Promise<void> {
  const name = `${mode}-request-cancellation`;
  // Entry capacity: the hang below pins whichever isolate serves its entry
  // request for the whole test, and a busy cell refuses reentrant entry work
  // ("reentrant worker-fetch unsupported"). The prewarmed buddies keep the
  // hang off the target actor's own isolate, whose in-isolate fast path is
  // not under test. They no longer buy an entry lane: entries used to be
  // routed round-robin to resident cells, but the entry is stateless and now
  // always runs in the pool, so the lane comes from CELLD_WORKERS above.
  for (const buddy of ["-warm-a", "-warm-b"]) {
    const warm = await fetch(
      workerdFetchUrl(port, `${name}${buddy}`, "/request-signal-state"),
      { signal: AbortSignal.timeout(10_000) },
    );
    assert.equal(warm.status, 200, `${mode} buddy prewarm failed`);
    await warm.body?.cancel();
  }
  const controller = new AbortController();
  let settled = false;
  const request = fetch(
    workerdFetchUrl(port, name, "/request-signal-hang"),
    { signal: controller.signal },
  ).finally(() => {
    settled = true;
  });
  request.catch(() => {});
  // Abort only once the hang handler is provably in flight. An abort
  // that lands during actor cold start may legitimately cancel the
  // dispatch before the handler ever runs, and an abort delivered after
  // a fixed-length hang has returned is a no-op — both made the old
  // 5ms-abort/50ms-hang timing nondeterministic. The handler now hangs
  // until its signal aborts, so a synchronized abort must be observed.
  const startedDeadline = Date.now() + 10_000;
  while (true) {
    assert.ok(
      !settled,
      `${mode} hang handler settled before the client aborted`,
    );
    const response = await fetch(
      workerdFetchUrl(port, name, "/request-signal-started"),
      { signal: AbortSignal.timeout(1_000) },
    ).catch(() => null);
    if (response !== null) {
      const text = await response.text();
      if (response.status === 200 && JSON.parse(text).started === true) {
        break;
      }
    }
    assert.ok(
      Date.now() < startedDeadline,
      `${mode} hang handler never started`,
    );
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  controller.abort(new Error(`${mode} client disconnected`));
  await assert.rejects(request);

  const deadline = Date.now() + 5_000;
  let lastResponse = "no state response";
  while (Date.now() < deadline) {
    const response = await fetch(
      workerdFetchUrl(port, name, "/request-signal-state"),
      { signal: AbortSignal.timeout(1_000) },
    );
    const text = await response.text();
    lastResponse = `${response.status}: ${text}`;
    if (response.status !== 200) {
      await new Promise((resolve) => setTimeout(resolve, 25));
      continue;
    }
    const state = JSON.parse(text) as {
      aborted: boolean;
      reason: string | null;
    };
    if (state.aborted) {
      assert.ok(
        typeof state.reason === "string" && state.reason.length > 0,
        `${mode} cancellation must preserve an abort reason`,
      );
      return;
    }
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  throw new Error(
    `${mode} did not propagate client cancellation into the actor; last=${lastResponse}`,
  );
}

async function assertWorkerdRequestSignalSemantics(
  port: number,
  mode: string,
): Promise<void> {
  assert.deepEqual(
    await callWorkerdRpc(
      port,
      `${mode}-nested-request-cancellation`,
      "exerciseRequestSignalCancellation",
    ),
    {
      validState: {
        aborted: false,
        signalPresent: true,
      },
      validAfterState: {
        aborted: false,
        reason: null,
      },
      serverError: true,
      errorState: {
        aborted: false,
        reason: null,
      },
      errorName: "TimeoutError",
      errorMessage: "The operation was aborted due to timeout",
      state: {
        aborted: true,
        reason: "The client has disconnected",
      },
    },
  );
  assert.deepEqual(
    await callWorkerdRpc(
      port,
      `${mode}-subrequest-isolation`,
      "exerciseRequestSignalSubrequestIsolation",
    ),
    {
      errorName: "TimeoutError",
      errorMessage: "The operation was aborted due to timeout",
      parentState: {
        aborted: true,
        reason: "The client has disconnected",
        subrequestCompleted: true,
      },
      childState: {
        aborted: false,
        completed: true,
        signalPresent: true,
      },
    },
  );
  // The response/forwarded reader-cancellation scenarios below drive cross-cell
  // response-body cancellation, which races under load (a wrong body comes back).
  if (skipFlakyUnderLoad(`${mode}-request-signal-response/forwarded-cancellation`)) {
    return;
  }
  assert.deepEqual(
    await callWorkerdRpc(
      port,
      `${mode}-response-cancellation`,
      "exerciseRequestSignalResponseCancellation",
    ),
    {
      completed: "hello world",
      completedState: {
        aborted: false,
        bodyCancelled: false,
        reason: null,
      },
      first: "hello world",
      done: false,
      state: {
        aborted: true,
        bodyCancelled: true,
        reason: "The client has disconnected",
      },
    },
  );
  assert.deepEqual(
    await callWorkerdRpc(
      port,
      `${mode}-forwarded-response-cancellation`,
      "exerciseRequestSignalForwardedResponseCancellation",
    ),
    {
      completed: "hello world",
      completedForwarderState: {
        aborted: false,
        reason: null,
      },
      completedTargetState: {
        aborted: false,
        bodyCancelled: false,
        reason: null,
      },
      first: "hello world",
      done: false,
      forwarderState: {
        aborted: true,
        reason: "The client has disconnected",
      },
      targetState: {
        aborted: true,
        bodyCancelled: true,
        reason: "The client has disconnected",
      },
    },
  );
}

async function assertWorkerdAlarmSemantics(
  port: number,
  mode: string,
): Promise<void> {
  const scheduled = await callWorkerdRpc(
    port,
    `${mode}-scheduled-alarm`,
    "waitForScheduledAlarm",
  ) as Record<string, unknown>;
  assert.equal(scheduled.observedScheduledTime, scheduled.scheduledTime);
  assert.equal(scheduled.retryCount, 0);
  assert.equal(scheduled.isRetry, false);
  assert.equal(scheduled.alarmAfterHandler, null);
  assert.ok(
    Number(scheduled.firedAt) >= Number(scheduled.scheduledTime),
    `${mode} alarm fired before its scheduled time`,
  );

  const afterAsyncBoundary = await callWorkerdRpc(
    port,
    `${mode}-async-boundary-alarm`,
    "waitForScheduledAlarmAfterAsyncBoundary",
  ) as Record<string, unknown>;
  assert.equal(
    afterAsyncBoundary.observedScheduledTime,
    afterAsyncBoundary.scheduledTime,
  );
  assert.equal(afterAsyncBoundary.alarmAfterHandler, null);

  const deleted = await callWorkerdRpc(
    port,
    `${mode}-deleted-alarm`,
    "waitForAlarmDeletion",
  ) as Record<string, unknown>;
  assert.equal(deleted.observedDuringHandler, null);
  assert.equal(deleted.deletedBeforeRunning, null);
  assert.equal(deleted.alarmsTriggered, 1);
  assert.equal(deleted.alarmAfterHandler, null);
  assert.equal(typeof deleted.scheduledTime, "number");
}

async function assertWorkerdWebSocketPath(
  port: number,
  mode: string,
  hibernatable: boolean,
): Promise<void> {
  const kind = hibernatable ? "hibernation" : "regular";
  const actorName = `${mode}-${kind}-websocket`;
  const query = new URLSearchParams({ name: actorName });
  const socket = new WebSocket(
    `ws://127.0.0.1:${port}/__workerd-ws/${kind}?${query}`,
  );
  await new Promise<void>((resolve, reject) => {
    const timeout = setTimeout(
      () => reject(new Error(`${mode} ${kind} WebSocket did not open`)),
      5_000,
    );
    socket.addEventListener("open", () => {
      clearTimeout(timeout);
      resolve();
    }, { once: true });
    socket.addEventListener("error", () => {
      clearTimeout(timeout);
      reject(new Error(`${mode} ${kind} WebSocket failed to open`));
    }, { once: true });
  });
  const message = new Promise<string>((resolve, reject) => {
    const timeout = setTimeout(
      () => reject(new Error(`${mode} ${kind} WebSocket did not reply`)),
      5_000,
    );
    socket.addEventListener("message", (event) => {
      clearTimeout(timeout);
      resolve(String(event.data));
    }, { once: true });
  });
  socket.send("private process compatibility");
  assert.equal(
    await message,
    hibernatable ? "Hibernatable message from DO." : "regular message from DO",
  );
  if (hibernatable) {
    assert.deepEqual(
      await callWorkerdRpc(port, actorName, "socketInventory", [], "WS"),
      {
        count: 1,
        // denoland/celld#126: the attachment is structured-cloned, so these
        // come back as the types they went in as. Under the JSON encoding
        // this used to use, every one of these booleans is false.
        attachment: {
          kind: "hibernation",
          atIsDate: true,
          atTime: 86_400_000,
          countsIsMap: true,
          countsA: 1,
          tagsIsSet: true,
          binIsU8: true,
        },
      },
    );
  }
  const closed = new Promise<CloseEvent>((resolve, reject) => {
    const timeout = setTimeout(
      () => reject(new Error(`${mode} ${kind} WebSocket did not close`)),
      5_000,
    );
    socket.addEventListener("close", (event) => {
      clearTimeout(timeout);
      resolve(event);
    }, { once: true });
  });
  socket.close(1000, `${kind} process compatibility complete`);
  const close = await closed;
  assert.equal(close.code, 1000);
  assert.equal(
    close.reason,
    hibernatable ? "Hibernatable close from DO" : "regular close from DO",
  );

  const deadline = Date.now() + 5_000;
  let observation: unknown = null;
  while (Date.now() < deadline) {
    observation = await callWorkerdRpc(
      port,
      actorName,
      "closeObservation",
      [],
      "WS",
    );
    if (observation !== null) break;
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  assert.deepEqual(observation, {
    kind: hibernatable ? "hibernatable" : "regular",
    code: 1000,
    reason: `${kind} process compatibility complete`,
    wasClean: true,
  });
  if (hibernatable) {
    assert.deepEqual(
      await callWorkerdRpc(port, actorName, "socketInventory", [], "WS"),
      {
        count: 0,
        attachment: null,
      },
    );
  }
}

async function assertWorkerdProcessSemantics(
  port: number,
  mode: string,
): Promise<void> {
  const rpc = (caseName: string, method: string, args: unknown[] = []) =>
    callWorkerdRpc(port, `${mode}-${caseName}`, method, args);

  assert.deepEqual(await rpc("kv", "exerciseKv"), {
    single: "one",
    firstDelete: true,
    secondDelete: false,
    many: [["a", 1], ["c", 3]],
    deleted: 1,
    forward: [["b", 2], ["c", 3]],
    reverse: [["pre2", 12], ["pre1", 11]],
    prefix: [["pre1", 11], ["pre2", 12]],
  });
  assert.deepEqual(
    await rpc("batch-atomicity", "exerciseBatchAtomicityInsideTransaction"),
    {
      threw: true,
      // denoland/celld#122: celld's tables are `_cf_*` and application SQL
      // is refused, as it is on Cloudflare.
      reachedInternal: "denied",
      goodDelete: "must stay",
      badDelete: "must stay",
      after: "kept",
    },
  );
  assert.deepEqual(
    await rpc("nested-transactions", "exerciseNestedTransactions"),
    {
      outer: 1,
      nested: 2,
      after: 4,
    },
  );
  assert.deepEqual(await rpc("actor-kv", "exerciseActorKv"), {
    missing: null,
    manyKeys: ["foo2", "testKey1"],
    manyFoo2: "bar2",
    deleted: true,
    afterDelete: null,
    listedKeys: ["foo1", "foo2", "foo3", "foo4"],
    remaining: 0,
    hadAlarm: true,
    alarmAfter: null,
    txn: "test",
  });

  const syncKv = await rpc("sync-kv", "exerciseSyncKv") as Record<string, unknown>;
  assert.deepEqual(syncKv.forward, [["bar", "abc"], ["foo", 123]]);
  assert.deepEqual(syncKv.reverse, [["foo", 123], ["bar", "abc"]]);
  assert.deepEqual(syncKv.range, [["bar", "abc"], ["baz", false]]);
  assert.deepEqual(syncKv.startAfter, [["baz", false]]);
  assert.equal(syncKv.rolledBack, null);
  assert.equal(syncKv.cloneAnswer, 42);
  assert.equal(syncKv.cloneIsolated, true);
  assert.match(
    String(syncKv.invalidationMessage),
    /iterator was invalidated/,
  );

  assert.deepEqual(await rpc("sql-reserved", "exerciseSqlReservedNames"), {
    blocked: [true, true, true, true, true],
    ordinaryVirtualTableWorked: true,
  });
  const sqlCursor = await rpc(
    "sql-cursor",
    "exerciseSqlCursorBasics",
  ) as Record<string, unknown>;
  assert.deepEqual(sqlCursor.numberRows, [{ "123": 123 }]);
  assert.deepEqual(sqlCursor.rawRows, [[123]]);
  assert.equal(sqlCursor.singleBinding, 456);
  assert.equal(sqlCursor.multipleBindings, 579);
  assert.equal(sqlCursor.blobIsArrayBuffer, true);
  assert.deepEqual(sqlCursor.blobBytes, [255]);
  assert.deepEqual(sqlCursor.oneRow, { foo: 123, bar: "abc" });
  assert.match(String(sqlCursor.multipleError), /got multiple results/);
  assert.match(String(sqlCursor.emptyError), /got no results/);

  const sqlConstraints = await rpc(
    "sql-constraints",
    "exerciseSqlConstraints",
  ) as Record<string, unknown>;
  assert.match(String(sqlConstraints.checkError), /CHECK constraint failed/);
  assert.match(
    String(sqlConstraints.alterCheckError),
    /CHECK constraint failed/,
  );
  assert.deepEqual(sqlConstraints.quickCheck, [
    { quick_check: "CHECK constraint failed in sql_checks" },
    { quick_check: "CHECK constraint failed in sql_checks" },
  ]);
  assert.equal(sqlConstraints.foreignKeysEnabled, 1);
  assert.match(
    String(sqlConstraints.immediateForeignKeyError),
    /FOREIGN KEY constraint failed/,
  );
  assert.match(
    String(sqlConstraints.deferredCommitError),
    /FOREIGN KEY constraint failed/,
  );
  assert.deepEqual(sqlConstraints.rowsAfterFailedCommit, [1]);
  assert.deepEqual(sqlConstraints.violations, [{
    table: "sql_fk_posts",
    rowid: 3,
    parent: "sql_fk_users",
    fkid: 0,
  }]);
  assert.deepEqual(sqlConstraints.repairedViolations, []);

  assert.deepEqual(
    await rpc("structured-clone", "exerciseStructuredCloneValues"),
    {
      date: "2026-07-23T12:34:56.789Z",
      map: 42,
      mapWasCloned: true,
      set: "a,b",
      bytes: "0,1,127,255",
      big: "9007199254740993",
      pattern: "cells/gi",
      cycle: true,
    },
  );
  assert.deepEqual(await rpc("alarm-transaction", "exerciseAlarmTransactions"), {
    rolledBack: 2000,
    nestedRollback: 3000,
    committed: 3000,
  });

  const ids = await rpc("ids", "exerciseIds") as Record<string, unknown>;
  assert.equal(String(ids.id).length, 64);
  assert.match(String(ids.id), /^[0-9a-f]{64}$/);
  assert.equal(ids.name, "foo");
  assert.equal(ids.roundTripEquals, true);
  assert.equal(ids.unique, true);
  assert.equal(ids.invalidLength, true);
  assert.equal(ids.invalidMac, true);
  assert.equal(ids.unsupportedJurisdiction, true);
  assert.equal(ids.getByNameEquivalent, true);

  assert.deepEqual(await rpc("stub", "exerciseStub"), {
    keys: ["id", "name"],
    name: "stub-target",
    idIdentity: true,
    freshEquivalentStub: true,
    foo: "foo from remote",
    thisCheck: true,
    fetch: "OK",
    rejected: true,
    nullishJurisdiction: true,
    baz: "called baz",
    keysAfterExtension: ["baz", "id", "name"],
  });
  assert.deepEqual(
    await rpc("concurrency-depth", "probeBlockConcurrencyAtDepth", [63]),
    { threw: false, message: "" },
  );
  assert.deepEqual(
    await rpc("concurrency-depth", "probeBlockConcurrencyAtDepth", [64]),
    {
      threw: true,
      message: "blockConcurrencyWhile() calls are nested too deeply.",
    },
  );
}

async function assertWorkerdFailureSemantics(
  port: number,
  mode: string,
): Promise<void> {
  const rpc = (caseName: string, method: string, args: unknown[] = []) =>
    callWorkerdRpc(port, `${mode}-${caseName}`, method, args);
  const failure = (caseName: string, method: string, args: unknown[] = []) =>
    callWorkerdRpcFailure(port, `${mode}-${caseName}`, method, args);

  assert.deepEqual(
    await rpc("broken-stub", "exerciseBrokenStub"),
    {
      beforeAbort: 0,
      abortReason: "test abort reason",
      brokenReason: "test abort reason",
      replacementIsFresh: true,
      afterReplacement: 0,
    },
  );
  const processExitStub = await rpc(
    "process-exit-stub",
    "exerciseProcessExitBrokenStub",
  ) as Record<string, unknown>;
  assert.equal(processExitStub.beforeExit, 0);
  assert.match(
    String(processExitStub.exitReason),
    /The Node\.js process\.exit\(123\)/,
  );
  assert.equal(processExitStub.brokenReason, processExitStub.exitReason);
  assert.equal(processExitStub.replacementIsFresh, true);
  assert.equal(processExitStub.afterReplacement, 0);

  const concurrencyName = "failed-concurrency-block";
  const concurrencyBefore = await rpc(
    concurrencyName,
    "concurrencyBlockGeneration",
  ) as { generation: number; marker: unknown };
  assert.equal(concurrencyBefore.marker, null);
  assert.match(
    await failure(concurrencyName, "failConcurrencyBlock"),
    /test broken critical section/,
  );
  assert.deepEqual(
    await rpc(concurrencyName, "concurrencyBlockGeneration"),
    {
      generation: concurrencyBefore.generation + 1,
      marker: "persisted",
    },
  );
  assert.equal(
    await rpc(concurrencyName, "catchFailedConcurrencyBlock"),
    concurrencyBefore.generation + 1,
  );
  assert.deepEqual(
    await rpc(concurrencyName, "concurrencyBlockGeneration"),
    {
      generation: concurrencyBefore.generation + 2,
      marker: "persisted",
    },
  );

  const abortName = "actor-abort";
  const abortGeneration = Number(await rpc(abortName, "seedAbortState"));
  assert.match(await failure(abortName, "abortActor"), /test abort reason/);
  assert.deepEqual(await rpc(abortName, "readAbortState"), {
    generation: abortGeneration + 1,
    committed: "persisted",
    unflushed: null,
  });
  assert.match(
    await failure(abortName, "catchActorAbort"),
    /test caught abort reason/,
  );
  assert.deepEqual(await rpc(abortName, "readAbortState"), {
    generation: abortGeneration + 2,
    committed: "persisted",
    unflushed: null,
  });

  const exitName = "actor-process-exit";
  const exitGeneration = Number(await rpc(exitName, "seedProcessExitState"));
  assert.match(
    await failure(exitName, "processExitActor"),
    /The Node\.js process\.exit\(123\)/,
  );
  assert.deepEqual(await rpc(exitName, "readProcessExitState"), {
    generation: exitGeneration + 1,
    committed: "persisted",
    unflushed: null,
    finallyRan: null,
  });

  const initializationName = `${mode}-failed-initialization`;
  assert.match(
    await callWorkerdRpcFailure(
      port,
      initializationName,
      "status",
      [],
      "FI",
    ),
    /test initialization failure/,
  );
  assert.deepEqual(
    await callWorkerdRpc(
      port,
      initializationName,
      "status",
      [],
      "FI",
    ),
    { attempt: 2, ready: true },
  );
}

export async function workerdCompatibilityRunsAcrossRuntimeModes(
  storageOrigin: ManagedStorageOrigin,
): Promise<void> {
  const source = await Deno.readTextFile(
    new URL("../workerd/js/actor-sqlite-runtime.js", import.meta.url),
  );
  const bucket = managedBucket(source, {
    doClasses: [
      "RuntimeStorageDO",
      "FailingInitializationDO",
      "WebSocketHibernationDO",
    ],
    sqliteClasses: [
      "RuntimeStorageDO",
      "FailingInitializationDO",
      "WebSocketHibernationDO",
    ],
    rawMetadata: {
      // The fixture's classes do not extend DurableObject, exactly like
      // upstream actor-stub-test's DurableObjectExample, whose .wd-test
      // enables the js_rpc compat flag.
      compatibility_flags: ["js_rpc"],
      bindings: [{
        type: "durable_object_namespace",
        name: "NS",
        class_name: "RuntimeStorageDO",
      }, {
        type: "durable_object_namespace",
        name: "WS",
        class_name: "WebSocketHibernationDO",
      }, {
        type: "durable_object_namespace",
        name: "FI",
        class_name: "FailingInitializationDO",
      }],
    },
  });
  let onlinePresenceConnections = 0;
  const onlineControl = localServer((request) => {
    const pathname = new URL(request.url).pathname;
    assert.equal(
      request.headers.get("Authorization"),
      "Bearer compatibility-secret",
    );
    if (
      pathname === "/api/agent/presence" &&
      request.headers.get("Upgrade")?.toLowerCase() === "websocket"
    ) {
      const { socket, response } = Deno.upgradeWebSocket(request);
      socket.onopen = () => onlinePresenceConnections++;
      return response;
    }
    if (
      pathname === "/api/agent/commands/next" &&
      request.method === "POST"
    ) {
      return new Response(null, { status: 204 });
    }
    return Response.json({ error: "not_found" }, { status: 404 });
  });
  let offlineRequests = 0;
  const offlineControl = localServer(() => {
    offlineRequests++;
    return new Response(null, { status: 503 });
  });
  const onlineConfig = await Deno.makeTempDir({
    prefix: "cells-workerd-modes-online-config-",
  });
  const offlineConfig = await Deno.makeTempDir({
    prefix: "cells-workerd-modes-offline-config-",
  });
  const standaloneConfig = await Deno.makeTempDir({
    prefix: "cells-workerd-modes-standalone-config-",
  });
  const runtimeDirectories = await Promise.all(
    ["standalone", "managed-online", "managed-offline"].map((mode) =>
      Deno.makeTempDir({ prefix: `cells-workerd-modes-${mode}-runtime-` })
    ),
  );
  const writeManagedConfig = async (
    directory: string,
    installationId: string,
    controlUrl: string,
  ) => {
    await Deno.writeTextFile(
      `${directory}/cloud.json`,
      JSON.stringify({
        version: 1,
        credential_version: 1,
        installation_id: installationId,
        installation_token: "compatibility-secret",
        fleet_id: "fleet-workerd-compatibility",
        environment_id: "environment-workerd-compatibility",
        control_url: controlUrl,
        environment: "prod",
        script_name: "hello",
        ...installationStorageConfig(storageOrigin, origin(bucket.server)),
      }),
    );
  };
  await writeManagedConfig(
    onlineConfig,
    "inst_workerd_compatibility_online",
    origin(onlineControl),
  );
  await writeManagedConfig(
    offlineConfig,
    "inst_workerd_compatibility_offline",
    origin(offlineControl),
  );

  const children: Deno.ChildProcess[] = [];
  const commonEnvironment = {
    // Entry capacity, not a perf knob. The cancellation test below parks a
    // handler for up to 10s and then polls a second path to observe it, and
    // since the Worker entry always runs in the pool, one worker means the
    // parked entry holds the only lane and every poll times out at ingress
    // without ever reaching the actor.
    CELLD_WORKERS: "4",
    CELLD_TTL_MS: "1000",
    CELLD_PRESENCE_HEARTBEAT_MS: "100",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
    AWS_EC2_METADATA_DISABLED: "true",
    RUST_LOG: "error",
  };
  try {
    for (
      const [index, mode] of [
        {
          name: "standalone",
          config: undefined,
        },
        {
          name: "managed-online",
          config: onlineConfig,
        },
        {
          name: "managed-offline",
          config: offlineConfig,
        },
      ].entries()
    ) {
      const existingPorts = await listeningDemoPorts();
      const standalonePort = availableLoopbackPort();
      const child = new Deno.Command(binary, {
        args: mode.config === undefined
          ? [
            "--bucket",
            "s3://managed-test",
            "--endpoint",
            origin(bucket.server),
            "--listen",
            `127.0.0.1:${standalonePort}`,
          ]
          : ["--control-plane"],
        env: {
          ...commonEnvironment,
          CELLD_CONFIG_DIR: mode.config ?? standaloneConfig,
          TMPDIR: runtimeDirectories[index],
          CELLD_NODE: `workerd-compatibility-${mode.name}`,
          AWS_ACCESS_KEY_ID: "standalone-access",
          AWS_SECRET_ACCESS_KEY: "standalone-secret",
          AWS_REGION: "auto",
        },
        stdout: "null",
        stderr: "inherit",
      }).spawn();
      children.push(child);
      const port = mode.config === undefined
        ? standalonePort
        : await waitForNewDemoPort(existingPorts);
      await waitForBody(port, "ok");
      await assertWorkerdProcessSemantics(port, mode.name);
      await assertWorkerdStreamingIngestion(port, mode.name);
      await assertWorkerdRequestCancellation(port, mode.name);
      await assertWorkerdRequestSignalSemantics(port, mode.name);
      await assertWorkerdAlarmSemantics(port, mode.name);
      await assertWorkerdWebSocketPath(port, mode.name, false);
      await assertWorkerdWebSocketPath(port, mode.name, true);
      await assertWorkerdFailureSemantics(port, mode.name);
      child.kill("SIGTERM");
      await child.status;
      // The fixture's stub case intentionally targets one stable named actor.
      // Let the prior node lease expire before the next configuration mode
      // exercises that same identity from a new node session.
      await new Promise((resolve) => setTimeout(resolve, 1_200));
    }
    assert.ok(
      onlinePresenceConnections > 0,
      "managed-online compatibility must use authenticated CMCP presence",
    );
    assert.ok(
      offlineRequests > 0,
      "managed-offline compatibility must attempt CMCP while serving",
    );
  } finally {
    await stop(
      children,
      [onlineControl, offlineControl, bucket.server],
      [
        onlineConfig,
        offlineConfig,
        standaloneConfig,
        ...runtimeDirectories,
      ],
    );
  }
}
