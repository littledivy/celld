// SPDX-License-Identifier: Apache-2.0
//
// Cells harness for Workerd's Web-platform (non-Durable-Object) test suites.
//
// Each upstream suite is a module of named `{ test() }` exports and imports
// `node:assert`. The runner appended below enumerates those exports through
// `cloudflare:workers` `exports` — so the vendored file is used verbatim,
// with no edits to keep it diffable against upstream — and reports one status
// per exported group.
//
// A group that Cells does not implement is recorded as a FAIL string and
// listed in the suite's case ledger rather than silently skipped.

use super::{init_engine_for_tests, Worker};
use crate::{asyncrt, storage};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_SUITE: AtomicU64 = AtomicU64::new(1);

/// Suites bind services to themselves, so they need a stable script name.
const SUITE_SCRIPT: &str = "web-platform-suite";

/// Appended to each vendored suite. `exports` omits `default`, and the
/// harness namespace itself has no `test`, so only upstream groups run.
const RUNNER: &str = r#"
import { exports as __selfExports } from "cloudflare:workers";
const __groups = () => Object.keys(__selfExports).filter((name) => {
  const group = __selfExports[name];
  return group && typeof group.test === "function";
});
export class SuiteDO {
  constructor(ctx) { this.ctx = ctx; }
  groups() { return __groups(); }
  // The actor scope a binding+name resolves to, so the harness can open that
  // Durable Object's database on the isolate's own thread (the registry is
  // thread-local, so opening it anywhere else is invisible).
  doScope(binding, name) {
    return __cell.env[binding].idFromName(name)._scope();
  }
  async runGroup(name) {
    try {
      // The real env and an execution context: suites reach for bindings and
      // ctx.waitUntil, and an empty object makes those undefined rather than
      // failing loudly.
      await __selfExports[name].test(null, __cell.env, {
        waitUntil: globalThis.__registerWaitUntil,
        passThroughOnException() {},
      });
      return "pass";
    } catch (error) {
      return "FAIL: " + ((error && error.message) || String(error));
    }
  }
}
// A suite's own default export (hoisted to __defaultSuite) may be a fetch
// handler its service bindings target; delegate so those bindings work.
export default {
  fetch(request, env, ctx) {
    const suite = __selfExports.__defaultSuite;
    if (suite && typeof suite.fetch === "function")
      return suite.fetch(request, env, ctx);
    return new Response("ok");
  },
};
"#;

/// Modules Cells really implements, so a suite importing one is meaningfully
/// tested. Everything else resolves to the `__nodeStub` pass-through proxy,
/// under which assertions silently succeed — a suite importing such a module
/// would report green while testing nothing, which is how `node:assert`
/// itself hid before it was implemented. Extend this as modules land.
const REAL_MODULES: &[&str] = &[
    "assert",
    "assert/strict",
    "timers/promises",
    "test",
    "events",
    "util",
];

/// Refuse to run a suite that imports a module Cells only stubs. Bare and
/// `node:`-prefixed specifiers are both checked: Workerd suites use each form,
/// and a bare `util` would otherwise slip past.
fn reject_stubbed_imports(source: &str) {
    for line in source.lines() {
        let line = line.trim_start();
        if !line.starts_with("import") {
            continue;
        }
        let Some(rest) = line.split(" from ").nth(1) else { continue };
        let spec = rest.trim().trim_matches(|c| c == '\'' || c == '"' || c == ';');
        // Relative imports and cloudflare: builtins are not node modules.
        if spec.starts_with('.') || spec.starts_with("cloudflare:") {
            continue;
        }
        let bare = spec.strip_prefix("node:").unwrap_or(spec);
        if REAL_MODULES.contains(&bare) {
            continue;
        }
        panic!(
            "suite imports {spec}, which Cells only stubs — assertions from a \
             stubbed module silently succeed. Implement it before porting.",
        );
    }
}

/// Some suites are shaped `export default { test() {…} }` rather than named
/// groups. `exports` deliberately omits `default`, and the appended runner
/// declares its own, so rename it to a named export. The vendored file on
/// disk is untouched; this is an in-memory transform.
fn hoist_default_export(source: &str) -> String {
    const PREFIX: &str = "export default {";
    let mut out = String::with_capacity(source.len() + 32);
    for line in source.lines() {
        match line.strip_prefix(PREFIX) {
            Some(rest) => {
                out.push_str("export const __defaultSuite = {");
                out.push_str(rest);
            }
            None => out.push_str(line),
        }
        out.push('\n');
    }
    out
}

/// Extra bindings a suite needs, mirroring its upstream `.wd-test` config.
#[derive(Default)]
struct SuiteBindings {
    /// Durable Object classes the suite exports, and their `env` names.
    do_classes: Vec<String>,
    do_bindings: Vec<(String, String)>,
    /// `[[services]]` as (binding, target script, entrypoint). Suites bind
    /// themselves, so the target script is always the suite's own.
    services: Vec<(String, String, Option<String>)>,
    /// (binding, id name) pairs the suite instantiates, so their databases can
    /// be opened before the groups run.
    do_instances: Vec<(String, String)>,
}

/// Load one vendored suite and run every exported group.
fn run_suite(source: &str) -> serde_json::Map<String, serde_json::Value> {
    run_suite_with(source, SuiteBindings::default())
}

fn run_suite_with(
    source: &str,
    extra: SuiteBindings,
) -> serde_json::Map<String, serde_json::Value> {
    reject_stubbed_imports(source);
    init_engine_for_tests();
    asyncrt::init();
    let sequence = NEXT_SUITE.fetch_add(1, Ordering::Relaxed);
    let scope = format!("SuiteDO:{sequence}");
    let path = std::env::temp_dir().join(format!(
        "cells-web-platform-{}-{sequence}.sqlite",
        std::process::id(),
    ));
    storage::open(&scope, path.to_str().expect("temporary path is UTF-8"))
        .expect("open suite database");

    let script = format!("{}\n{RUNNER}", hoist_default_export(source));
    let mut do_classes = vec!["SuiteDO".to_string()];
    do_classes.extend(extra.do_classes.iter().cloned());
    let mut bindings = vec![("NS".to_string(), "SuiteDO".to_string())];
    bindings.extend(extra.do_bindings.iter().cloned());
    let services = extra.services.clone();
    let load = || {
        let config = std::sync::Arc::new(
            crate::js::WorkerConfig::new(
                script.clone(),
                SUITE_SCRIPT.to_string(),
                do_classes.clone(),
                bindings.clone(),
                Vec::new(),
                None,
                Vec::new(),
                "test-node".to_string(),
                Vec::new(),
                false,
            )
            .with_services(services.clone()),
        );
        Worker::load_config(config, std::slice::from_ref(&scope))
            .expect("load web-platform suite")
    };
    // Held in an Option so a failed group can drop its isolate *before* the
    // replacement is created: V8 requires isolates to be dropped in reverse
    // order of creation.
    // Durable Object calls from a suite go through the host `__do_call` seam,
    // which needs a route. The router is a process-wide OnceLock, so this
    // shares the one the actor-sqlite harness installs rather than racing it.
    let mut worker = Some(load());
    let (route_sender, route_receiver) = std::sync::mpsc::channel();
    if !extra.do_classes.is_empty() {
        super::private_runtime_tests::install_test_routes();
        let mut routes = super::private_runtime_tests::test_routes()
            .lock()
            .unwrap();
        for class in &extra.do_classes {
            // The id is a hash, so route the whole class.
            routes.insert(format!("{class}:*"), route_sender.clone());
        }
    }
    let receiver = route_receiver;
    let mut suite_databases: Vec<(String, std::path::PathBuf)> = Vec::new();
    for (binding, id_name) in &extra.do_instances {
        let args = serde_json::to_string(&[binding, id_name]).unwrap();
        let raw = worker
            .as_mut()
            .unwrap()
            .dispatch_rpc(&scope, "doScope", &args, &receiver)
            .expect("resolve suite actor scope");
        let actor_scope: String =
            serde_json::from_str(&raw).expect("actor scope is JSON");
        let actor_path = std::env::temp_dir().join(format!(
            "cells-suite-do-{}-{sequence}-{binding}.sqlite",
            std::process::id(),
        ));
        storage::open(
            &actor_scope,
            actor_path.to_str().expect("temporary path is UTF-8"),
        )
        .expect("open suite actor database");
        suite_databases.push((actor_scope, actor_path));
    }

    let names: Vec<String> = serde_json::from_str(
        &worker
            .as_mut()
            .unwrap()
            .dispatch_rpc(&scope, "groups", "[]", &receiver)
            .expect("list suite groups"),
    )
    .expect("group list is JSON");

    // One dispatch per group. A group that stalls or aborts the actor would
    // otherwise take the whole suite with it and hide which one failed; on
    // failure the worker is reloaded so later groups still run.
    let mut results = serde_json::Map::new();
    for name in names {
        let args = serde_json::to_string(&[&name]).unwrap();
        let dispatched = worker
            .as_mut()
            .unwrap()
            .dispatch_rpc(&scope, "runGroup", &args, &receiver);
        let status = match dispatched {
            Ok(raw) => serde_json::from_str(&raw)
                .unwrap_or(serde_json::Value::String(raw)),
            Err(error) => {
                worker.take();
                worker = Some(load());
                serde_json::Value::String(format!("FAIL: {error:#}"))
            }
        };
        results.insert(name, status);
    }

    drop(worker);
    if !extra.do_classes.is_empty() {
        let mut routes = super::private_runtime_tests::test_routes()
            .lock()
            .unwrap();
        for class in &extra.do_classes {
            routes.remove(&format!("{class}:*"));
        }
    }
    for (actor_scope, actor_path) in &suite_databases {
        storage::close(actor_scope);
        let _ = std::fs::remove_file(actor_path);
    }
    storage::close(&scope);
    let _ = std::fs::remove_file(&path);
    let path = path.to_string_lossy();
    let _ = std::fs::remove_file(format!("{path}-wal"));
    let _ = std::fs::remove_file(format!("{path}-shm"));

    results
}

/// Assert every group in `expected_pass` passed, and that the groups Cells is
/// known not to implement still fail. A newly passing known-failure is a
/// success that must be promoted, so it fails the test too.
fn check_suite(
    results: &serde_json::Map<String, serde_json::Value>,
    known_failures: &[&str],
) {
    let mut unexpected = Vec::new();
    let mut fixed = Vec::new();
    for (name, status) in results {
        let passed = status == "pass";
        let known = known_failures.contains(&name.as_str());
        if !passed && !known {
            unexpected.push(format!("{name}: {status}"));
        }
        if passed && known {
            fixed.push(name.clone());
        }
    }
    assert!(
        !results.is_empty(),
        "suite ran no groups — the runner did not see any exports",
    );
    assert!(
        unexpected.is_empty(),
        "unexpected failures ({}):\n  {}",
        unexpected.len(),
        unexpected.join("\n  "),
    );
    assert!(
        fixed.is_empty(),
        "these known failures now pass — promote them in the ledger: {}",
        fixed.join(", "),
    );
}

#[test]
fn workerd_encoding_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("encoding-test.js"));
    check_suite(&results, ENCODING_KNOWN_FAILURES);
}

#[test]
fn workerd_url_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("url-test.js"));
    check_suite(&results, URL_KNOWN_FAILURES);
}

#[test]
fn workerd_form_data_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("form-data-test.js"));
    check_suite(&results, FORM_DATA_KNOWN_FAILURES);
}

/// See `form-data-cases.md`. `testFormDataSerializer` needs the write
/// direction (serializing a FormData into a multipart request body), which is
/// a separate feature from parsing. The other two need stricter
/// Content-Disposition validation.
const FORM_DATA_KNOWN_FAILURES: &[&str] =
    &["invalidFormData", "testFormDataParser", "testFormDataSerializer"];

#[test]
fn workerd_navigator_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("navigator-test.js"));
    check_suite(&results, &[]);
}

#[test]
fn workerd_no_to_string_tag_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("no-to-string-tag-test.js"));
    check_suite(&results, &[]);
}

#[test]
fn workerd_response_json_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("response-json.js"));
    check_suite(&results, RESPONSE_JSON_KNOWN_FAILURES);
}

const RESPONSE_JSON_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_request_clone_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("request-clone-test.js"));
    check_suite(&results, &[]);
}

#[test]
fn workerd_events_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("events-test.js"));
    check_suite(&results, EVENTS_KNOWN_FAILURES);
}

const EVENTS_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_settimeout_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("settimeout-test.js"));
    check_suite(&results, SETTIMEOUT_KNOWN_FAILURES);
}

const SETTIMEOUT_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_blob_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("blob-test.js"));
    check_suite(&results, BLOB_KNOWN_FAILURES);
}

/// `test2` fetches through `env.subrequest`; the harness runs suites with
/// no service bindings. See `blob-cases.md`.
const BLOB_KNOWN_FAILURES: &[&str] = &["test2"];

#[test]
fn workerd_fetch_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("fetch-test.js"));
    // `fetchGen` needs Request/Response bodies built from (async) iterables,
    // arrays of views and boxed strings; Cells stringifies them today.
    check_suite(&results, &["fetchGen"]);
}

#[test]
fn workerd_transform_streams_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("transform-streams-test.js"));
    check_suite(&results, TRANSFORM_STREAMS_KNOWN_FAILURES);
}

const TRANSFORM_STREAMS_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_compression_streams_suite_runs_through_raw_v8() {
    // Mirrors compression-streams-test.wd-test: SERVICE bound to the suite
    // itself, whose default fetch handler serves the compressed fixtures.
    let results = run_suite_with(
        include_str!("compression-streams-test.js"),
        SuiteBindings {
            services: vec![
                ("SERVICE".to_string(), SUITE_SCRIPT.to_string(), None),
            ],
            ..Default::default()
        },
    );
    check_suite(&results, COMPRESSION_STREAMS_KNOWN_FAILURES);
}

/// Expects a pending `read()` to reject when the writer aborts or the
/// reader cancels. That is the same cancel/abort semantics cluster already
/// tracked as `readableStreamCancelReads` and the `writableStreamAbort*`
/// groups in `STREAMS_JS_KNOWN_FAILURES`, not a compression gap. See
/// `compression-streams-cases.md`.
const COMPRESSION_STREAMS_KNOWN_FAILURES: &[&str] =
    &["compressionCancelAbort"];

#[test]
fn workerd_streams_js_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("streams-js-test.js"));
    check_suite(&results, STREAMS_JS_KNOWN_FAILURES);
}

/// Cells has no BYOB/byte-stream support (no `ReadableByteStreamController`,
/// reader mode 'byob' rejected), plus a set of real spec bugs in default
/// stream and WritableStream semantics. See `streams-cases.md`.
const STREAMS_JS_KNOWN_FAILURES: &[&str] = &[
    "asyncIteratorGc",
    "byobreaderRegression",
    "highWaterMarkValidated",
    "hwmDefault",
    "jsStreamsObjectsNotConstructable",
    "newReadableStreamControllerType",
    "newReadableStreamSyncAlgorithmErrorsHandled",
    "newWritableStreamAbortError",
    "newWritableStreamCloseError",
    "newWritableStreamStartError",
    "queuingStrategies",
    "readableGetDesiredSize",
    "readableStreamAutoAllocateChunkSize",
    "readableStreamByteRespond",
    "readableStreamByteRespondWithNewView",
    "readableStreamBytesEnqueueSubarray",
    "readableStreamBytesMismatchedSizes",
    "readableStreamBytesMismatchedViewTypes",
    "readableStreamCancelReads",
    "readableStreamDefaultClosePromise",
    "readableStreamDefaultNoByob",
    "readableStreamDefaultTee",
    "readableStreamReferencesHold",
    "readableStreamReleaseLock",
    "sizeAlgorithmCalled",
    "userStreamsGlobalsExist",
    "writableStreamAbortedTwice",
    "writableStreamAbortTiming",
    "writableStreamAbortWhileWriting",
    "writableStreamAbortWriteClosePending",
    "writableStreamCloseThrowRejectsPromises",
    "writableStreamPromisesResolvedInOrder",
    "writableStreamReleaseLockWhileAborting",
    "writableStreamWriterWithPendingAbort",
    "writerDoubleClose",
];

#[test]
#[ignore = "hangs: see request-signal-cases.md"]
fn workerd_request_signal_suite_runs_through_raw_v8() {
    // Mirrors request-signal-enabled.wd-test: an AbortTracker Durable Object
    // plus Server/OtherServer bound as service bindings with entrypoints, and
    // defaultExport bound to the module's own default handler. All targets are
    // the suite itself, so they exercise the same-script path.
    let results = run_suite_with(
        include_str!("request-signal-enabled.js"),
        SuiteBindings {
            do_classes: vec!["AbortTracker".to_string()],
            do_bindings: vec![
                ("AbortTracker".to_string(), "AbortTracker".to_string()),
            ],
            services: vec![
                ("Server".to_string(), SUITE_SCRIPT.to_string(),
                    Some("Server".to_string())),
                ("OtherServer".to_string(), SUITE_SCRIPT.to_string(),
                    Some("OtherServer".to_string())),
                ("defaultExport".to_string(), SUITE_SCRIPT.to_string(), None),
            ],
            do_instances: vec![
                ("AbortTracker".to_string(), "AbortTracker".to_string()),
            ],
        },
    );
    check_suite(&results, REQUEST_SIGNAL_KNOWN_FAILURES);
}

const REQUEST_SIGNAL_KNOWN_FAILURES: &[&str] = &[];

/// `urlPattern*` need the `URLPattern` global, which Cells does not implement.
/// `urlConstructorTests` runs the whole WPT URL corpus and stops at the first
/// mismatch: input `C|/` against base `file://host/dir/file` should keep the
/// host (`file://host/C:/`) but the Rust `url` crate drops it to
/// `file:///C:/`. That is parser-level, not the JS layer, and Windows drive
/// letters are not meaningful to a server-side Workers runtime. See
/// `url-cases.md`.
const URL_KNOWN_FAILURES: &[&str] = &[
    "urlConstructorTests",
    "urlPatternBasics",
    "urlPatternExecWithNestedRegexGroups",
    "urlPatternFun",
];

/// Cells implements only utf-8/utf-16le/utf-16be. Every group below needs a
/// WHATWG *legacy* decoder (windows-1252, big5, gbk/gb18030, iso-2022-jp,
/// x-user-defined, ibm866, …), which is a decoder-table feature rather than a
/// bug. See `encoding-cases.md`; delete an entry when its decoder lands.
const ENCODING_KNOWN_FAILURES: &[&str] = &[
    "allTheDecoders",
    "big5",
    "big5OrphanedLeadOnFlush",
    "decodeStreamingTest",
    "fatalStreamGb18030Gbk",
    "gb18030OverridesEmbedded",
    "gb18030VersionAndRanges",
    "gbkDecoderIsGb18030Decoder",
    "gbkVersionAndRanges",
    "legacyStreamEmptyInput",
    "replacementPushbackAsciiCharactersLoose",
    "stickyMultibyteStateIso2022JpLoose",
    "windows1252Decode",
    "xUserDefinedDecode",
    "xUserDefinedFatal",
];
