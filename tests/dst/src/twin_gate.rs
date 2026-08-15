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
/// `retire` came off this list when `Pool::reap` started running on a timer:
/// until then it was dead code hiding a pool that only grew. The whole input
/// gate came off it when `blockConcurrencyWhile` started calling the gate
/// instead of a JS promise chain — and shrank while doing so, because half of
/// what was listed here (`park`, `waiting`, `may_deliver`) turned out to be a
/// second copy of the cell job channel.
const ALLOWED: &[&str] = &[
    "is_fenced",
    "websocket_count",
    "activation_waiting",
    // The capacity-waiter list, next to `activation_waiting` above and the
    // same kind of thing. It shared the input gate's entry until the gate
    // grew a `waiting` of its own and then lost it again.
    "waiting",
    // Caught the moment the scan started counting calls rather than
    // mentions: production's only two "activating"s are prose ("without
    // claiming or activating it"). An accessor like the three above.
    "activating",
    // The tier is wired (2026-08-13): production calls create_record,
    // accept_append, seal, ack_fleet_allowed, start_recovery,
    // finish_recovery, takeover_gate, and the v1 decisions (ShipLedger,
    // bundle_credit_allowed, bundle_deletable, fragment_closed,
    // may_reconfigure, self_activation_gate), so those names came OFF this
    // list and the gate now catches any production copy of them. The two
    // below are the offset-era functions the v0 executor deliberately does
    // not use: v0 tiers per cell and keeps the record's tiered offset at
    // zero, so its reconfigure/reopen builds the record inline (no
    // tier_through to plan) and its recovery re-uploads per-cell keys (no
    // offset cut to certify). The spec and the protocol sim drive both;
    // they wire — and come off this list — when the record's tiered offset
    // becomes real.
    "plan_reconfigure",
    "certify",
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
        if mentions(&prod, &name, true) == 0 && mentions(&dst, &name, false) > 0 && internal <= defs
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
