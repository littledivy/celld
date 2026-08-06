//! The parallel-implementation detector from
//! wiki/finding-parallel-implementations.md, as a gate.
//!
//! A `pub fn` in `celld-logic` that neither production (`crates/celld`)
//! nor `celld-logic` itself calls, while this suite does, is a decision
//! production is supposed to be running and is not — so production has
//! its own copy, tested never. The shell version of this scan found
//! `wake::sweep_cell` (the retyped flush loop) and `pressure::admit`
//! (FIFO admission, reimplemented as a `VecDeque` pop); both are gone.
//! A name lands on the allowlist only with a reason next to it.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

/// `&self` accessors the DST uses to inspect state. They decide nothing,
/// so production has nothing to twin.
///
/// The production scan counts **call sites**, not mentions. It used to count
/// any word-boundary occurrence, which meant `place` and `retire` passed
/// without being wired at all: they are ordinary English words and appear in
/// production prose. A gate that a comment can satisfy is not a gate.
///
/// `place_cell` and `shed_from` are isolate-pool decisions landed ahead of the
/// shell that calls them (wiki/designs/isolate-threading.md, D1).
/// `crates/celld/pool.rs` calls both, but the pool methods that do —
/// `for_cell` and `shed_target` — are themselves unreachable, so the chain is
/// dead from the top. Both need cells to share isolates before they mean
/// anything. `retire` came off this list when `Pool::reap` started running
/// on a timer: until then it was dead code hiding a pool that only grew.
const ALLOWED: &[&str] =
    &[
    "is_fenced",
    "websocket_count",
    "activation_waiting",
    // Caught the moment the scan started counting calls rather than
    // mentions: production's only two "activating"s are prose ("without
    // claiming or activating it"). An accessor like the three above.
    "activating",
    "place_cell",
    "shed_from",
    // The input gate, landed ahead of the shell that will call it. Cells
    // cannot interleave safely without it and D1 is what makes them
    // interleave, so it exists before step 5 rather than after.
    "may_deliver",
    "park",
    "acquire",
    "release",
    "forget",
    "is_held",
    "waiting",
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn read_all(dir: &Path) -> String {
    let mut files = Vec::new();
    rust_files(dir, &mut files);
    files.sort();
    files
        .iter()
        .map(|p| fs::read_to_string(p).unwrap())
        .collect()
}

fn pub_fns(src: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for line in src.lines() {
        let line = line.trim_start();
        let Some(rest) = line
            .strip_prefix("pub fn ")
            .or_else(|| line.strip_prefix("pub async fn "))
        else {
            continue;
        };
        let name: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() {
            names.insert(name);
        }
    }
    names
}

fn word_char(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || c == '_')
}

/// Word-boundary occurrences of `name`; with `calls_only`, just those
/// followed by `(` — call or definition sites, not doc mentions.
fn mentions(src: &str, name: &str, calls_only: bool) -> usize {
    let mut count = 0;
    let mut from = 0;
    while let Some(i) = src[from..].find(name) {
        let at = from + i;
        from = at + name.len();
        if word_char(src[..at].chars().next_back()) || word_char(src[from..].chars().next()) {
            continue;
        }
        if calls_only && !src[from..].trim_start().starts_with('(') {
            continue;
        }
        count += 1;
    }
    count
}

// The detector: prod never names it, the DST does, and inside the logic
// crate its only `name(`-sites are its definitions.
#[test]
fn every_logic_decision_the_dst_drives_is_production_code() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let logic = read_all(&root.join("../../celld/crates/logic"));
    let prod = read_all(&root.join("../../celld/crates/celld"));
    let dst = read_all(&root.join("src"));

    let mut twins = Vec::new();
    for name in pub_fns(&logic) {
        if ALLOWED.contains(&name.as_str()) {
            continue;
        }
        let defs = mentions(&logic, &format!("fn {name}"), false);
        let internal = mentions(&logic, &name, true);
        if mentions(&prod, &name, true) == 0
            && mentions(&dst, &name, false) > 0
            && internal <= defs
        {
            twins.push(name);
        }
    }
    assert!(
        twins.is_empty(),
        "tested by the DST, run by nobody — production has its own copy \
         (or the API is dead): {twins:?}. Wire production to it, delete \
         it, or allowlist it with a reason."
    );
}
