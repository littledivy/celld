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

/// Appended to each vendored suite. `exports` omits `default`, and the
/// harness namespace itself has no `test`, so only upstream groups run.
const RUNNER: &str = r#"
import { exports as __selfExports } from "cloudflare:workers";
export class SuiteDO {
  constructor(ctx) { this.ctx = ctx; }
  async run() {
    const out = {};
    for (const name of Object.keys(__selfExports)) {
      const group = __selfExports[name];
      if (!group || typeof group.test !== "function") continue;
      try {
        await group.test(null, {}, {});
        out[name] = "pass";
      } catch (error) {
        const message = (error && error.message) || String(error);
        out[name] = "FAIL: " + message;
      }
    }
    return out;
  }
}
export default { fetch() { return new Response("ok"); } };
"#;

/// Load one vendored suite and run every exported group.
fn run_suite(source: &str) -> serde_json::Map<String, serde_json::Value> {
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

    let script = format!("{source}\n{RUNNER}");
    let mut worker = Worker::load(
        &script,
        "web-platform-suite",
        &["SuiteDO".to_string()],
        &[("NS".to_string(), "SuiteDO".to_string())],
        &[],
        None,
        &[],
        std::slice::from_ref(&scope),
        "test-node",
        &[],
        false,
    )
    .expect("load web-platform suite");
    let (_sender, receiver) = std::sync::mpsc::channel();
    let raw = worker
        .dispatch_rpc(&scope, "run", "[]", &receiver)
        .expect("run web-platform suite");
    let value: serde_json::Value =
        serde_json::from_str(&raw).expect("suite result is JSON");

    drop(worker);
    storage::close(&scope);
    let _ = std::fs::remove_file(&path);
    let path = path.to_string_lossy();
    let _ = std::fs::remove_file(format!("{path}-wal"));
    let _ = std::fs::remove_file(format!("{path}-shm"));

    value.as_object().expect("suite result is an object").clone()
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
        results.len() > 1,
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
