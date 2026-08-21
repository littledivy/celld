import { listPrivateTests, type PrivateTestInventory, requireExactRustTest } from "./dst.ts";

const repoRoot = decodeURIComponent(new URL("../../", import.meta.url).pathname).replace(/\/$/, "");

export type MutationCheck =
  & { test: string; ignored?: boolean }
  & ({ outcome: "fail"; failure: string } | { outcome: "pass" });

export interface SourceMutation {
  file: string;
  find: string;
  replace: string;
}

export interface EngineMutation extends SourceMutation {
  id: string;
  additional?: SourceMutation[];
  checks: MutationCheck[];
}

const s1Smoke =
  "conformance_world_s1_tests::s1_world_records_replays_and_double_runs_the_real_single_node_path";
const s3 = "conformance_world_s3_tests::";
const checkTimeoutMs = 10 * 60 * 1_000;

/**
 * Private source mutations for the former engine fault switches.
 *
 * Each entry changes one correct shipping transition in a temporary engine
 * copy. The checked invariant must then fail, so the public source needs no
 * runtime mutation type, state, or branch.
 */
export const ENGINE_MUTATIONS: EngineMutation[] = [
  {
    id: "suppress_reset_stop",
    file: "crates/celld/actor.rs",
    find: `            } => {
                if self.handoff_timings.contains_key(&cell) {
                    self.handoff_phase_ops.insert(
                        op,
                        (cell.clone(), HandoffPhase::Stop, crate::asyncrt::mono_ms()),
                    );
                }
                self.stops += 1;
                let evicting = matches!(cause, StopCause::Evict { .. });`,
    replace: `            } => {
                if self.handoff_timings.contains_key(&cell) {
                    self.handoff_phase_ops.insert(
                        op,
                        (cell.clone(), HandoffPhase::Stop, crate::asyncrt::mono_ms()),
                    );
                }
                if matches!(cause, StopCause::Reset) {
                    return;
                }
                self.stops += 1;
                let evicting = matches!(cause, StopCause::Evict { .. });`,
    checks: [{
      test:
        "conformance_world_s1_tests::r1_timeout_reset_late_commit_and_restore_partial_order_runs_end_to_end",
      outcome: "fail",
      failure: "R1 ",
    }],
  },
  {
    id: "cover_ticket_early",
    file: "crates/celld/ltx_repl.rs",
    find: `        let ticket = handle.req_seq.fetch_add(1, Ordering::SeqCst) + 1;
        self.dirty.notify_one();`,
    replace: `        let ticket = handle.req_seq.fetch_add(1, Ordering::SeqCst) + 1;
        return Ok((position, celld_logic::ProofSource::Bucket));
        self.dirty.notify_one();`,
    checks: [{
      test: s1Smoke,
      outcome: "fail",
      failure: "no non-empty LTX epoch for Counter:alpha",
    }],
  },
  {
    id: "misreport_gate_position",
    file: "crates/celld/actor.rs",
    find: "                                Ok((durable, source)) => (Ok(durable), source),",
    replace:
      "                                Ok((durable, source)) => (Ok(durable.saturating_sub(1)), source),",
    checks: [
      { test: s1Smoke, outcome: "fail", failure: "DurabilityUnproven" },
      {
        test:
          "conformance_world_s1_tests::hibernatable_websocket_failure_closes_1011_in_the_real_actor",
        outcome: "pass",
        ignored: true,
      },
    ],
  },
  {
    id: "restore_superseded_epoch",
    file: "crates/celld/ltx_repl.rs",
    find: "                best = Some(best.map_or(epoch, |current| current.max(epoch)));",
    replace: "                best = Some(best.map_or(epoch, |current| current.min(epoch)));",
    checks: [{
      test: "conformance_world_s1_tests::newest_durable_epoch_is_monotone",
      outcome: "fail",
      failure: "restore the newest epoch",
    }],
  },
  {
    id: "fresh_create_overwrites",
    file: "crates/celld/bucket.rs",
    find: "            None => PutMode::Create,",
    replace: "            None => PutMode::Overwrite,",
    checks: [{
      test: "conformance_world_s1_tests::shipping_cas_probe_preserves_fresh_create_semantics",
      outcome: "fail",
      failure: "shipping CAS probe",
    }],
  },
  {
    id: "drop_compaction_input",
    file: "crates/ltx/src/replica_compactor.rs",
    find: `            .run_blocking(move || {
                let mut compactor = Compactor::new(Vec::new(), readers);
                compactor.header_flags = HEADER_FLAG_NO_CHECKSUM;
                compactor.compact()?;`,
    replace: `            .run_blocking(move || {
                let mut readers = readers;
                if readers.len() >= 3 {
                    let interior = readers.len() / 2;
                    readers.remove(interior);
                }
                let mut compactor = Compactor::new(Vec::new(), readers);
                compactor.header_flags = HEADER_FLAG_NO_CHECKSUM;
                compactor.allow_non_contiguous_txids = true;
                compactor.compact()?;`,
    checks: [{
      test: "conformance_world_s1_tests::production_default_compaction_is_equivalent",
      outcome: "fail",
      failure: "production-default additive compaction",
    }],
  },
  {
    id: "hide_dirty_cell",
    file: "crates/celld/ltx_repl.rs",
    find:
      "                    c.req_seq.load(Ordering::SeqCst) > c.synced_seq.load(Ordering::SeqCst)",
    replace:
      "                    false && c.req_seq.load(Ordering::SeqCst) > c.synced_seq.load(Ordering::SeqCst)",
    checks: [{ test: s1Smoke, outcome: "fail", failure: "S1 World stalled" }],
  },
  {
    id: "drop_timer_arm",
    file: "crates/celld/actor.rs",
    find: `            Effect::ScheduleTimer { timer, at_mono_ms } => {
                let (arm, _) = self.timer_slots.arm(timer, at_mono_ms, ());`,
    replace: `            Effect::ScheduleTimer { timer, at_mono_ms } => {
                if matches!(timer, Timer::NodeLeaseFence { .. } | Timer::CellAlarm { .. }) {
                    return;
                }
                let (arm, _) = self.timer_slots.arm(timer, at_mono_ms, ());`,
    checks: [{
      test: "conformance_world_s2_tests::actor_arms_the_fence_and_alarm_timers",
      outcome: "fail",
      failure: "liveness: timer arms are missing",
    }],
  },
  {
    id: "ignore_took_over",
    file: "crates/celld/ltx_repl.rs",
    find: "celld_logic::restore::previous_epoch_reusable(epoch, took_over)",
    replace: "celld_logic::restore::previous_epoch_reusable(epoch, false)",
    checks: [{
      test: "conformance_world_s2_tests::a_takeover_does_not_reuse_an_evicted_previous_epoch",
      outcome: "fail",
      failure: "R6: a takeover reused the previous epoch",
    }],
  },
  {
    id: "skip_arm_time_wake_put",
    file: "crates/celld/js.rs",
    find: `fn spawn_arm_gate(cell: &str, at_ms: i64) {
    let services = asyncrt::services();`,
    replace: `fn spawn_arm_gate(cell: &str, at_ms: i64) {
    return;
    let services = asyncrt::services();`,
    checks: [{
      test: "conformance_world_s2_tests::arm_time_put_keeps_a_durable_wake_entry",
      outcome: "fail",
      failure: "INV-NO-STRANDED-ALARM",
    }],
  },
  {
    id: "ignore_alarm_consume_on_restore",
    file: "crates/celld/runtime.rs",
    find: `    if at_ms < 0 {
        // The durable truth this activation just restored has NO alarm —`,
    replace: `    if at_ms < 0 {
        if let Some(stale_at_ms) = crate::js::tracked_wake_due_ms(cell) {
            crate::js::adopt_wake_entry(cell, stale_at_ms);
            return Some(celld_logic::RestoredAlarm {
                at_ms: stale_at_ms,
                covered: covered(stale_at_ms),
            });
        }
        // The durable truth this activation just restored has NO alarm —`,
    additional: [
      {
        file: "crates/logic/wake.rs",
        find: `    pub fn tracks(&self, cell: &str) -> bool {
        self.flushed.contains_key(cell)
    }`,
        replace: `    pub fn tracks(&self, cell: &str) -> bool {
        self.flushed.contains_key(cell)
    }

    pub fn tracked_due_ms(&self, cell: &str) -> Option<Ms> {
        self.flushed.get(cell).map(|entry| entry.due_ms)
    }`,
      },
      {
        file: "crates/celld/wake.rs",
        find: `    pub fn tracks(&self, cell: &str) -> bool {
        self.core.lock().unwrap().tracks(cell)
    }`,
        replace: `    pub fn tracks(&self, cell: &str) -> bool {
        self.core.lock().unwrap().tracks(cell)
    }

    pub fn tracked_due_ms(&self, cell: &str) -> Option<i64> {
        self.core.lock().unwrap().tracked_due_ms(cell)
    }`,
      },
      {
        file: "crates/celld/js.rs",
        find: `pub fn wake_entry_tracked(cell: &str) -> bool {
    asyncrt::services()
        .wake_entry()
        .gate
        .get()
        .is_some_and(|gate| gate.flusher.tracks(cell))
}`,
        replace: `pub fn wake_entry_tracked(cell: &str) -> bool {
    asyncrt::services()
        .wake_entry()
        .gate
        .get()
        .is_some_and(|gate| gate.flusher.tracks(cell))
}

pub fn tracked_wake_due_ms(cell: &str) -> Option<i64> {
    asyncrt::services()
        .wake_entry()
        .gate
        .get()
        .and_then(|gate| gate.flusher.tracked_due_ms(cell))
}`,
      },
    ],
    checks: [{
      test: "conformance_world_s2_tests::a_consumed_alarm_does_not_refire_after_restore",
      outcome: "fail",
      failure: "INV-ALARM-CONSUME-MONO",
    }],
  },
  {
    id: "suppress_releasing_decrement",
    file: "crates/celld/actor.rs",
    find: `            ActorInput::Completed(completed) => {
                let route_cell = completed.timing.as_ref().map(|timing| timing.cell.clone());`,
    replace: `            ActorInput::Completed(completed) => {
                if matches!(&completed.event, Event::OwnerReleased { .. }) {
                    return;
                }
                let route_cell = completed.timing.as_ref().map(|timing| timing.cell.clone());`,
    checks: [{
      test: `${s3}s3_release_all_waits_for_releasing_accounting_to_reach_zero`,
      outcome: "fail",
      failure: "release-all left releasing accounting nonzero",
    }],
  },
  {
    id: "skip_bucket_proof_ownership_read",
    file: "crates/celld/actor.rs",
    find: `                out.effects.push(Box::pin(async move {
                    let result = match ownership.read_owner(&cell).await {`,
    replace: `                out.effects.push(Box::pin(async move {
                    return CompletedEffect::plain(Event::OwnershipVerified {
                        op,
                        result: Ok(()),
                    });
                    let result = match ownership.read_owner(&cell).await {`,
    checks: [{
      test: `${s3}s3_bucket_proof_requires_c1_after_a_takeover`,
      outcome: "fail",
      failure: "an orphaned bucket proof crossed the C1 ownership fence",
    }],
  },
  {
    id: "skip_takeover_interlock",
    file: "crates/celld/actor.rs",
    find: "                let interlock = self.node_log.lock().unwrap().clone();",
    replace:
      "                let interlock: Option<std::sync::Arc<crate::node_log::NodeLogManager>> = None;",
    checks: [{
      test: `${s3}s3_takeover_interlock_recovers_the_prior_log_before_restore`,
      outcome: "fail",
      failure: "restore ran before prior-log recovery",
    }],
  },
  {
    id: "skip_bundle_credit_record_read",
    file: "crates/celld/node_log.rs",
    find: `                    let credit = log_tier::bundle_credit_allowed(
                        read_record(&self.bucket, &self.session)
                            .await
                            .ok()
                            .flatten()
                            .as_ref()
                            .map(|folded| &folded.record),
                        epoch,
                    );`,
    replace: "                    let credit = true;",
    checks: [{
      test: `${s3}s3_bundle_credit_reread_is_load_bearing`,
      outcome: "fail",
      failure: "a sealed record credited a bundle",
    }],
  },
  {
    id: "skip_observe_log_epoch",
    file: "crates/celld/ltx_repl.rs",
    find: "        ledger.observe_epoch(active.epoch());",
    replace: "        let _ = active.epoch();",
    checks: [{
      test: `${s3}s3_log_epoch_observation_resets_the_follower_truncation_ledger`,
      outcome: "fail",
      failure: "the new epoch kept the prior truncation ledger",
    }],
  },
  {
    id: "clear_ship_in_flight_early",
    file: "crates/celld/node_log.rs",
    find: "            std::mem::forget(in_flight);",
    replace: "            drop(in_flight);",
    checks: [{
      test: `${s3}s3_capture_to_credit_flag_is_load_bearing`,
      outcome: "fail",
      failure: "a successful uncredited batch must remain in flight",
    }],
  },
  {
    id: "delete_uncovered_bundle",
    file: "crates/celld/node_log.rs",
    find: "            if !log_tier::bundle_deletable(paired) {",
    replace: "            if false && !log_tier::bundle_deletable(paired) {",
    checks: [{
      test: `${s3}s3_bundle_gc_keeps_every_uncovered_row`,
      outcome: "fail",
      failure: "the GC deleted an uncovered bundle",
    }],
  },
  {
    id: "collect_open_fragment",
    file: "crates/celld/node_log.rs",
    find: "            let closed = log_tier::fragment_closed(&record, state.fragment_epoch);",
    replace:
      "            let closed = true || log_tier::fragment_closed(&record, state.fragment_epoch);",
    checks: [{
      test: `${s3}s3_fragment_gc_never_collects_the_open_current_epoch`,
      outcome: "fail",
      failure: "the GC collected an open current-epoch fragment",
    }],
  },
  {
    id: "graceful_seal_uses_credited_coverage",
    file: "crates/celld/node_log.rs",
    find: `        let per_cell_complete = self.ltx.all_shipped_tiered()
            && (!self.bundle_mode
                || match self.uncovered_bundle_rows().await {
                    Ok(uncovered) => uncovered.is_empty(),
                    Err(_) => false,
                });`,
    replace: "        let per_cell_complete = self.ltx.all_shipped_tiered();",
    checks: [{
      test: `${s3}s3_graceful_seal_requires_per_cell_coverage`,
      outcome: "fail",
      failure: "graceful seal ignored uncovered per-cell rows",
    }],
  },
  {
    id: "accept_append_past_seal",
    file: "crates/celld/node_log.rs",
    find: "            let accept = log.accept_append(req.epoch, entry.seq);",
    replace:
      `            let accept = if req.epoch == log.fragment_epoch && entry.seq == log.end + 1 {
                log.end = entry.seq;
                true
            } else {
                log.accept_append(req.epoch, entry.seq)
            };`,
    checks: [{
      test: `${s3}s3_follower_seal_rejection_is_load_bearing`,
      outcome: "fail",
      failure: "a sealed follower accepted an append",
    }],
  },
  {
    id: "filter_recovery_bundles_by_record_epoch",
    file: "crates/celld/node_log.rs",
    find: `            let bundle_metas = self
                .bucket
                .list(&format!("log/{dead}/bundle/"))
                .await
                .unwrap_or_default();`,
    replace: `            let bundle_metas = self
                .bucket
                .list(&format!("log/{dead}/bundle/"))
                .await
                .unwrap_or_default()
                .into_iter()
                .filter(|meta| {
                    meta.location
                        .as_ref()
                        .rsplit('/')
                        .next()
                        .is_some_and(|name| name.starts_with(&format!("e{}-", record.epoch)))
                })
                .collect::<Vec<_>>();`,
    checks: [{
      test: `${s3}s3_recovery_gathers_retained_bundles_across_record_epochs`,
      outcome: "fail",
      failure: "recovery ignored a retained bundle from an older record epoch",
    }],
  },
  {
    id: "seal_amnesiac_without_loss_record",
    file: "crates/celld/node_log.rs",
    find: `                self.bucket
                    .put(
                        &format!("log/{dead}.e{}.loss.json", record.epoch),
                        serde_json::to_vec(&loss)?,
                    )
                    .await?;`,
    replace: "                let _ = loss;",
    checks: [{
      test: `${s3}s3_amnesiac_active_ensemble_writes_a_loss_record_before_sealing`,
      outcome: "fail",
      failure: "the amnesiac seal omitted its loss record",
    }],
  },
  {
    id: "skip_activation_fence_cas",
    file: "crates/celld/node_log.rs",
    find: "                let active = self.mark_active().await;",
    replace: `                self.activated.store(true, Ordering::SeqCst);
                let active = true;`,
    checks: [{
      test: `${s3}s3_activation_fence_cas_is_load_bearing`,
      outcome: "fail",
      failure: "the activation fence admitted a conflicting active record",
    }],
  },
  {
    id: "skip_alarm_write_gate",
    file: "crates/celld/actor.rs",
    find: `                        let result = runtime
                            .fire_alarm(cell.clone(), scheduled_ms)
                            .await
                            .map_err(|error| {
                                eprintln!("celld alarm dispatch failed: {error:#}");
                                Failure::Definite
                            });
                        CompletedEffect::plain(Event::AlarmFinished {`,
    replace: `                        let result = runtime
                            .fire_alarm(cell.clone(), scheduled_ms)
                            .await
                            .map_err(|error| {
                                eprintln!("celld alarm dispatch failed: {error:#}");
                                Failure::Definite
                            });
                        if let Ok((_, _, Some(position))) = result {
                            let _ = runtime.await_durable(&cell, epoch, position).await;
                        }
                        let result = result.map(|(at_ms, covered, _)| (at_ms, covered, None));
                        CompletedEffect::plain(Event::AlarmFinished {`,
    checks: [{
      test:
        "conformance_world_s1_tests::an_alarm_only_write_holds_a_concurrent_reader_until_its_frame_lands",
      outcome: "fail",
      failure: "O2/#159",
    }],
  },
];

function occurrenceCount(source: string, needle: string): number {
  return source.split(needle).length - 1;
}

function sourceMutations(mutation: EngineMutation): SourceMutation[] {
  return [
    { file: mutation.file, find: mutation.find, replace: mutation.replace },
    ...(mutation.additional ?? []),
  ];
}

function applySourceMutation(
  source: string,
  mutation: EngineMutation,
  change: SourceMutation,
): string {
  const count = occurrenceCount(source, change.find);
  if (count !== 1) {
    throw new Error(
      `${mutation.id}: expected one source anchor in ${change.file}, found ${count}`,
    );
  }
  return source.replace(change.find, change.replace);
}

export function applyEngineMutation(source: string, mutation: EngineMutation): string {
  return applySourceMutation(source, mutation, mutation);
}

function validateSourcePath(mutation: EngineMutation, change: SourceMutation): void {
  const allowed = ["crates/celld/", "crates/logic/", "crates/ltx/"].some((prefix) =>
    change.file.startsWith(prefix)
  );
  const segments = change.file.split("/");
  if (
    !allowed || change.file.includes("\\") ||
    segments.some((segment) => segment === "" || segment === "." || segment === "..")
  ) {
    throw new Error(`${mutation.id}: source path escapes the public engine: ${change.file}`);
  }
}

export function validateEngineMutations(mutations = ENGINE_MUTATIONS): void {
  const ids = new Set<string>();
  for (const mutation of mutations) {
    if (ids.has(mutation.id)) throw new Error(`duplicate engine mutation: ${mutation.id}`);
    ids.add(mutation.id);
    for (const change of sourceMutations(mutation)) {
      validateSourcePath(mutation, change);
      if (change.find.length === 0 || change.find === change.replace) {
        throw new Error(`${mutation.id}: source transformation is empty`);
      }
    }
    if (
      mutation.checks.length === 0 || !mutation.checks.some((check) => check.outcome === "fail")
    ) {
      throw new Error(`${mutation.id}: each mutation needs a failing invariant`);
    }
    for (const check of mutation.checks) {
      if (check.outcome === "fail" && check.failure.length === 0) {
        throw new Error(`${mutation.id}: each failing invariant needs an output marker`);
      }
    }
  }
}

export function requireMutationChecksAvailable(
  mutations: EngineMutation[],
  inventory: PrivateTestInventory,
): void {
  for (const mutation of mutations) {
    for (const check of mutation.checks) {
      requireExactRustTest(check.test, check.ignored ? inventory.ignored : inventory.runnable);
    }
  }
}

export interface CommandResult {
  success: boolean;
  code: number;
  output: string;
}

export interface CapturedCommandOutput {
  success: boolean;
  code: number;
  stdout: Uint8Array;
  stderr: Uint8Array;
}

export async function collectCommandOutput(
  executable: string,
  output: Promise<CapturedCommandOutput>,
  timeoutMs: number | undefined,
  terminate: () => void,
): Promise<CommandResult> {
  const timeout = Symbol("command timeout");
  let timeoutId: ReturnType<typeof setTimeout> | undefined;
  const result = timeoutMs === undefined ? await output : await Promise.race([
    output,
    new Promise<typeof timeout>((resolve) => {
      timeoutId = setTimeout(() => resolve(timeout), timeoutMs);
    }),
  ]);
  if (timeoutId !== undefined) clearTimeout(timeoutId);
  const decoder = new TextDecoder();
  if (result === timeout) {
    terminate();
    let killedOutput = "";
    try {
      const killed = await output;
      killedOutput = decoder.decode(killed.stdout) + decoder.decode(killed.stderr);
    } catch {
      // A process killed before exec can close its pipes without an output status.
    }
    throw new Error(`${executable} timed out after ${timeoutMs} ms\n${killedOutput}`);
  }
  return {
    success: result.success,
    code: result.code,
    output: decoder.decode(result.stdout) + decoder.decode(result.stderr),
  };
}

export async function command(
  executable: string,
  args: string[],
  options: { cwd?: string; env?: Record<string, string>; timeoutMs?: number } = {},
): Promise<CommandResult> {
  const child = new Deno.Command(executable, {
    args,
    cwd: options.cwd ?? repoRoot,
    env: options.env,
    stdin: "null",
    stdout: "piped",
    stderr: "piped",
    detached: options.timeoutMs !== undefined && Deno.build.os !== "windows",
  }).spawn();
  const output = child.output();
  return await collectCommandOutput(executable, output, options.timeoutMs, () => {
    try {
      if (Deno.build.os === "windows") {
        child.kill("SIGKILL");
      } else {
        Deno.kill(-child.pid, "SIGKILL");
      }
    } catch {
      try {
        child.kill("SIGKILL");
      } catch {
        // The command exited at the timeout boundary.
      }
    }
  });
}

async function trackedEngineFiles(): Promise<string[]> {
  const result = await command("git", ["ls-files", "-z", "--", "celld"]);
  if (!result.success) throw new Error(`git ls-files failed (${result.code})\n${result.output}`);
  return result.output.split("\0").filter(Boolean);
}

async function copyEngine(destination: string): Promise<void> {
  for (const relative of await trackedEngineFiles()) {
    const source = `${repoRoot}/${relative}`;
    const target = `${destination}/${relative.slice("celld/".length)}`;
    await Deno.mkdir(target.slice(0, target.lastIndexOf("/")), { recursive: true });
    await Deno.copyFile(source, target);
  }
}

async function initializeIdentityRepository(root: string): Promise<void> {
  for (
    const [args, label] of [
      [["init", "--quiet", root], "git init"],
      [
        [
          "-C",
          root,
          "-c",
          "user.name=celld mutation runner",
          "-c",
          "user.email=mutation-runner@invalid",
          "-c",
          "commit.gpgSign=false",
          "commit",
          "--quiet",
          "--allow-empty",
          "-m",
          "private engine mutation workspace",
        ],
        "git commit",
      ],
    ] as const
  ) {
    const result = await command("git", [...args]);
    if (!result.success) throw new Error(`${label} failed (${result.code})\n${result.output}`);
  }
}

async function auditPublicMutationBoundary(engineRoot: string): Promise<void> {
  const forbidden = [
    "EngineSabotage",
    "sabotage_active",
    "arm_sabotage",
    "drop_compaction_input",
    "with_compaction_input_drop",
  ];
  const failures: string[] = [];
  for (const relative of await trackedEngineFiles()) {
    if (!relative.endsWith(".rs")) continue;
    const path = relative.slice("celld/".length);
    const source = await Deno.readTextFile(`${engineRoot}/${path}`);
    for (const marker of forbidden) {
      if (source.includes(marker)) failures.push(`${path}: contains ${marker}`);
    }
  }
  if (failures.length > 0) {
    throw new Error(`public engine mutation controls remain:\n${failures.join("\n")}`);
  }
}

async function runCheck(
  engineRoot: string,
  targetDir: string,
  check: MutationCheck,
): Promise<CommandResult> {
  const args = [
    "run",
    "-A",
    "tests/run.ts",
    "rust-filter",
    check.test,
    "--exact",
  ];
  if (check.ignored) args.push("--ignored");
  args.push("--nocapture");
  return await command("deno", args, {
    env: mutationEnvironment(engineRoot, targetDir),
    timeoutMs: checkTimeoutMs,
  });
}

function mutationEnvironment(engineRoot: string, targetDir: string): Record<string, string> {
  return {
    CELLD_REPO: engineRoot,
    CARGO_TARGET_DIR: targetDir,
    CARGO_INCREMENTAL: "0",
  };
}

export function requireCheckOutcome(
  mutation: EngineMutation,
  check: MutationCheck,
  result: CommandResult,
) {
  if (check.outcome === "pass") {
    if (!result.success) {
      throw new Error(
        `${mutation.id}: mutation behavior check did not pass (${result.code})\n${result.output}`,
      );
    }
    return;
  }
  const namedFailure = result.output.includes(`test ${check.test} ... FAILED`) &&
    result.output.includes("test result: FAILED");
  if (result.success) {
    throw new Error(`${mutation.id}: invariant stayed green: ${check.test}`);
  }
  if (!namedFailure) {
    throw new Error(
      `${mutation.id}: build or harness failed before the invariant (${result.code})\n${result.output}`,
    );
  }
  if (!result.output.includes(check.failure)) {
    throw new Error(
      `${mutation.id}: invariant failed for an unexpected reason; expected ${check.failure}\n` +
        result.output,
    );
  }
}

interface TransformedSource {
  original: string;
  mutated: string;
}

async function transformedSources(
  engineRoot: string,
  mutation: EngineMutation,
): Promise<Map<string, TransformedSource>> {
  const sources = new Map<string, TransformedSource>();
  for (const change of sourceMutations(mutation)) {
    const path = `${engineRoot}/${change.file}`;
    let source = sources.get(path);
    if (source === undefined) {
      const original = await Deno.readTextFile(path);
      source = { original, mutated: original };
      sources.set(path, source);
    }
    source.mutated = applySourceMutation(source.mutated, mutation, change);
  }
  return sources;
}

async function sweep(selectedId?: string, dryRun = false): Promise<void> {
  validateEngineMutations();
  const mutations = selectedId
    ? ENGINE_MUTATIONS.filter((mutation) => mutation.id === selectedId)
    : ENGINE_MUTATIONS;
  if (mutations.length === 0) throw new Error(`unknown engine mutation: ${selectedId}`);

  const temporary = await Deno.makeTempDir({ prefix: "celld-engine-mutations-" });
  const engineRoot = `${temporary}/celld`;
  const targetDir = `${temporary}/target`;
  try {
    await copyEngine(engineRoot);
    await initializeIdentityRepository(temporary);
    await auditPublicMutationBoundary(engineRoot);

    const baseline = new Map<string, MutationCheck>();
    for (const mutation of mutations) {
      await transformedSources(engineRoot, mutation);
      for (const check of mutation.checks) {
        if (check.outcome === "fail") baseline.set(check.test, check);
      }
    }
    if (dryRun) {
      console.log(
        `engine mutation dry run: ${mutations.length} mutations, ${baseline.size} baseline invariants`,
      );
      return;
    }

    const inventory = await listPrivateTests(mutationEnvironment(engineRoot, targetDir));
    requireMutationChecksAvailable(mutations, inventory);

    for (const check of baseline.values()) {
      const result = await runCheck(engineRoot, targetDir, check);
      if (!result.success) {
        throw new Error(`baseline invariant is red: ${check.test}\n${result.output}`);
      }
    }

    for (const mutation of mutations) {
      const sources = await transformedSources(engineRoot, mutation);
      for (const [path, source] of sources) {
        await Deno.writeTextFile(path, source.mutated);
      }
      try {
        for (const check of mutation.checks) {
          requireCheckOutcome(mutation, check, await runCheck(engineRoot, targetDir, check));
        }
      } finally {
        for (const [path, source] of sources) {
          await Deno.writeTextFile(path, source.original);
        }
      }
      console.log(`engine mutation killed: ${mutation.id}`);
    }
    console.log(`engine mutation sweep: ${mutations.length}/${mutations.length} killed`);
  } finally {
    await Deno.remove(temporary, { recursive: true });
  }
}

async function main(): Promise<void> {
  const mode = Deno.args[0];
  const dryRun = Deno.args.includes("--dry-run");
  const selected = Deno.args.slice(1).find((argument) => !argument.startsWith("--"));
  switch (mode) {
    case "sweep":
      await sweep(selected, dryRun);
      break;
    case "list":
      for (const mutation of ENGINE_MUTATIONS) console.log(mutation.id);
      break;
    default:
      throw new Error("usage: engine_mutations.ts (sweep [id] [--dry-run]|list)");
  }
}

if (import.meta.main) await main();
