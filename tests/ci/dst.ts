const repoRoot = decodeURIComponent(new URL("../../", import.meta.url).pathname).replace(/\/$/, "");
const manifestPath = new URL("./tooth-manifest.json", import.meta.url);

export interface ToothManifest {
  private: string[];
  logic: string[];
}

export function parseListedTests(output: string): Set<string> {
  return new Set(
    output.split("\n").flatMap((line) => {
      const match = line.match(/^(.+): test$/);
      return match ? [match[1]] : [];
    }),
  );
}

export function excludeIgnoredTests(
  all: Set<string>,
  ignored: Set<string>,
): Set<string> {
  return new Set([...all].filter((name) => !ignored.has(name)));
}

export function requireExactRustTest(name: string, available: Set<string>): void {
  if (!available.has(name)) {
    throw new Error(`exact private test is not executable: ${name}`);
  }
}

export function validateToothManifest(
  manifest: ToothManifest,
  available: { private: Set<string>; logic: Set<string> },
): void {
  for (const lane of ["private", "logic"] as const) {
    const entries = manifest[lane];
    const duplicates = entries.filter((entry, index) => entries.indexOf(entry) !== index);
    if (duplicates.length > 0) {
      throw new Error(`${lane} tooth manifest contains duplicates: ${duplicates.join(", ")}`);
    }
    const missing = entries.filter((entry) => !available[lane].has(entry));
    if (missing.length > 0) {
      throw new Error(
        `${lane} tooth manifest is missing executable teeth:\n${missing.join("\n")}`,
      );
    }
  }
}

export function validateToothResults(
  expected: string[],
  results: Map<string, boolean>,
): void {
  const absent = expected.filter((name) => !results.has(name));
  const failed = expected.filter((name) => results.get(name) === false);
  if (absent.length > 0 || failed.length > 0) {
    throw new Error(
      [
        absent.length > 0 ? `teeth not executed: ${absent.join(", ")}` : "",
        failed.length > 0 ? `teeth that did not redden: ${failed.join(", ")}` : "",
      ].filter(Boolean).join("\n"),
    );
  }
}

export interface OfflineFinding {
  predicate: string;
  engineSha: string;
  seed: string;
  originalSteps: number;
  minimizedSteps: number;
  traceHash: string;
  tapePath: string;
}

function shellQuote(value: string): string {
  return `'${value.replaceAll("'", `'"'"'`)}'`;
}

export function renderOfflineIssue(finding: OfflineFinding): {
  title: string;
  body: string;
  labels: string[];
} {
  return {
    title: `DST finding: ${finding.predicate}`,
    body: [
      `Engine: \`${finding.engineSha}\``,
      `Seed: \`${finding.seed}\``,
      `Shrink: ${finding.originalSteps} -> ${finding.minimizedSteps} steps`,
      `Trace: \`${finding.traceHash}\``,
      "",
      "Replay:",
      "```sh",
      `CELLD_DST_TAPE=${shellQuote(finding.tapePath)} deno run -A tests/run.ts rust-filter ` +
      "conformance_world_s1_tests::s4::replay_named_or_failure_tape --exact --nocapture",
      "```",
    ].join("\n"),
    labels: ["dst-finding", "needs-triage"],
  };
}

async function command(
  executable: string,
  args: string[],
  options: { env?: Record<string, string>; capture?: boolean; dryRun?: boolean } = {},
): Promise<string> {
  const rendered = [executable, ...args].join(" ");
  if (options.dryRun) {
    console.log(rendered);
    return "";
  }
  const child = new Deno.Command(executable, {
    args,
    cwd: repoRoot,
    env: options.env,
    stdin: "null",
    stdout: options.capture ? "piped" : "inherit",
    stderr: options.capture ? "piped" : "inherit",
  });
  const output = await child.output();
  const stdout = options.capture ? new TextDecoder().decode(output.stdout) : "";
  const stderr = options.capture ? new TextDecoder().decode(output.stderr) : "";
  if (!output.success) {
    throw new Error(`${rendered} failed (${output.code})\n${stdout}${stderr}`);
  }
  if (options.capture) return `${stdout}${stderr}`;
  return "";
}

export interface PrivateTestInventory {
  runnable: Set<string>;
  ignored: Set<string>;
}

const privateTestListings = new Map<string, Promise<PrivateTestInventory>>();

export async function listPrivateTests(
  env: Record<string, string> = {},
): Promise<PrivateTestInventory> {
  const cacheKey = JSON.stringify(
    Object.entries(env).sort(([left], [right]) => left.localeCompare(right)),
  );
  let listing = privateTestListings.get(cacheKey);
  if (listing === undefined) {
    const args = [
      "run",
      "-A",
      "tests/run.ts",
      "rust-filter",
      "conformance_",
      "--list",
    ];
    listing = Promise.all([
      command("deno", args, { capture: true, env }).then(parseListedTests),
      command("deno", [...args, "--ignored"], { capture: true, env }).then(parseListedTests),
    ]).then(([all, ignored]) => ({
      runnable: excludeIgnoredTests(all, ignored),
      ignored,
    }));
    privateTestListings.set(cacheKey, listing);
  }
  return await listing;
}

async function rustFilter(
  filter: string,
  libtestArgs: string[],
  env: Record<string, string> = {},
  dryRun = false,
): Promise<void> {
  if (!dryRun && libtestArgs.includes("--exact")) {
    const inventory = await listPrivateTests(env);
    requireExactRustTest(
      filter,
      libtestArgs.includes("--ignored") ? inventory.ignored : inventory.runnable,
    );
  }
  await command(
    "deno",
    ["run", "-A", "tests/run.ts", "rust-filter", filter, ...libtestArgs],
    { env, dryRun },
  );
}

async function readManifest(): Promise<ToothManifest> {
  return JSON.parse(await Deno.readTextFile(manifestPath));
}

async function listTests(): Promise<{ private: Set<string>; logic: Set<string> }> {
  const logicArgs = [
    "test",
    "--locked",
    "--manifest-path",
    "tests/dst/Cargo.toml",
    "--",
    "--list",
  ];
  const [privateTests, logicOutput, ignoredLogicOutput] = await Promise.all([
    listPrivateTests(),
    command("cargo", logicArgs, { capture: true }),
    command("cargo", [...logicArgs, "--ignored"], { capture: true }),
  ]);
  return {
    private: privateTests.runnable,
    logic: excludeIgnoredTests(
      parseListedTests(logicOutput),
      parseListedTests(ignoredLogicOutput),
    ),
  };
}

async function toothSweep(dryRun: boolean): Promise<void> {
  const manifest = await readManifest();
  if (dryRun) {
    if (manifest.private.length === 0 || manifest.logic.length === 0) {
      throw new Error("the tooth manifest must cover both private and logic lanes");
    }
  } else {
    validateToothManifest(manifest, await listTests());
  }
  for (const name of manifest.private) {
    await rustFilter(name, ["--exact", "--nocapture"], {}, dryRun);
  }
  for (const name of manifest.logic) {
    await command(
      "cargo",
      [
        "test",
        "--locked",
        "--manifest-path",
        "tests/dst/Cargo.toml",
        name,
        "--",
        "--exact",
        "--nocapture",
      ],
      { dryRun },
    );
  }
  console.log(
    `tooth sweep: ${manifest.private.length} private + ${manifest.logic.length} logic teeth`,
  );
}

async function t0(dryRun: boolean): Promise<void> {
  await rustFilter(
    "conformance_world_tests::smoke_world_records_round_trips_replays_and_double_runs",
    ["--exact", "--nocapture"],
    {},
    dryRun,
  );
  await rustFilter(
    "conformance_world_s1_tests::s4::replay_named_or_failure_tape",
    ["--exact", "--nocapture"],
    {},
    dryRun,
  );
  await rustFilter(
    "conformance_world_s1_tests::s1_shipping_policy_seed_sweep",
    ["--exact", "--nocapture"],
    {
      CELLD_S1_SEEDS: "8",
      CELLD_S1_ALLOW_SHORT_SWEEP: "1",
      CELLD_S1_SWEEP_WORKERS: "1",
    },
    dryRun,
  );
  await rustFilter(
    "conformance_world_s2_tests::s2_whole_node_seed_sweep",
    ["--exact", "--nocapture"],
    { CELLD_S2_SEEDS: "8", CELLD_S2_ALLOW_SHORT_SWEEP: "1" },
    dryRun,
  );
  await rustFilter(
    "conformance_world_s3_tests::s3_t0_seed_sweep_double_runs_every_fleet_tape",
    ["--exact", "--ignored", "--nocapture", "--test-threads=1"],
    { CELLD_S3_SEEDS: "30" },
    dryRun,
  );
  for (
    const name of [
      "conformance_world_s5a_tests::s5a_clean_capture_snapshot_restore_is_byte_identical",
      "conformance_world_s5a_tests::s5a_seeded_torn_wal_and_ioerr_corpus_is_replayable",
      "conformance_world_s5a_tests::s5a_legal_image_checker_qualifies_small_histories_and_teeth",
      "conformance_world_s5a_tests::s5a_checker_rejects_vfs_and_common_mode_bypasses",
      "conformance_world_s5a_tests::s5a_callback_ownership_tooth_detects_ambient_entropy",
      "conformance_world_s5a_tests::s5a_busy_timeout_sleep_and_truncate_ioerr_are_scheduled",
      "conformance_world_s5a_tests::s5a_trace_hash_covers_every_sqlite_and_ltx_object",
      "conformance_world_s5a_tests::s5a_visible_bytes_wait_for_a_persistence_choice",
      "conformance_world_s5b_tests::s5b_file_surface_tracks_visible_and_durable_namespaces",
      "conformance_world_s5b_tests::s5b_every_operation_class_is_required_by_the_persistence_log",
      "conformance_world_s5b_tests::s5b_checker_quantifies_over_outstanding_lane_order",
      "conformance_world_s5b_tests::s5b_clean_reload_marker_is_kill_visible_and_power_loss_legal",
      "conformance_world_s5b_tests::s5b_file_and_directory_barrier_teeth_redden",
      "conformance_world_s5b_tests::s5b_torn_atomic_write_and_rename_loss_repeat_exactly",
      "conformance_world_s5b_tests::s5b_kill_quantifies_over_sixty_four_outstanding_lanes",
      "conformance_world_s5b_tests::s5b_single_outstanding_assumption_tooth_is_detected_by_the_log",
      "conformance_world_s5b_tests::s5b_checker_quantifies_over_synthetic_mixed_operation_lanes",
      "conformance_world_s5b_tests::s5b_ltx_capture_images_pass_sqlite_and_ltx_subjects",
      "conformance_world_s5b_tests::s5b_shipping_world_exercises_staging_compaction_eviction_and_restore",
      "conformance_world_s5b_tests::s5b_follower_append_seal_truncate_and_disk_amnesia",
      "conformance_world_s5b_tests::s5b_handle_operations_require_a_matching_open_handle",
      "conformance_world_s5b_tests::s5b_large_lane_shortcut_rejects_extra_paths_and_unsafe_power_baselines",
      "conformance_world_s5b_tests::s5b_failed_call_noop_boundary_rejects_side_effects",
    ]
  ) {
    await rustFilter(name, ["--exact", "--nocapture"], {}, dryRun);
  }
}

async function t1(dryRun: boolean): Promise<void> {
  await rustFilter(
    "conformance_world_s1_tests::s1_shipping_policy_seed_sweep",
    ["--exact", "--nocapture"],
    { CELLD_S1_SEEDS: "1000", CELLD_S1_SWEEP_WORKERS: "4" },
    dryRun,
  );
  await rustFilter(
    "conformance_world_s2_tests::s2_whole_node_seed_sweep",
    ["--exact", "--nocapture"],
    { CELLD_S2_SEEDS: "1000" },
    dryRun,
  );
  await rustFilter(
    "conformance_world_s3_tests::s3_t0_seed_sweep_double_runs_every_fleet_tape",
    ["--exact", "--ignored", "--nocapture", "--test-threads=1"],
    { CELLD_S3_SEEDS: "300" },
    dryRun,
  );
  await toothSweep(dryRun);
}

function positiveInteger(name: string, fallback: number): string {
  const value = Deno.env.get(name) ?? String(fallback);
  if (!/^\d+$/.test(value) || Number(value) < 1) {
    throw new Error(`${name} must be a positive integer`);
  }
  return value;
}

async function swarm(dryRun: boolean): Promise<void> {
  const common = { CELLD_S1_SWEEP_WORKERS: positiveInteger("CELLD_DST_SWARM_WORKERS", 8) };
  await rustFilter(
    "conformance_world_s1_tests::s1_shipping_policy_seed_sweep",
    ["--exact", "--nocapture"],
    { ...common, CELLD_S1_SEEDS: positiveInteger("CELLD_DST_SWARM_S1_SEEDS", 10000) },
    dryRun,
  );
  await rustFilter(
    "conformance_world_s2_tests::s2_whole_node_seed_sweep",
    ["--exact", "--nocapture"],
    { CELLD_S2_SEEDS: positiveInteger("CELLD_DST_SWARM_S2_SEEDS", 10000) },
    dryRun,
  );
  await rustFilter(
    "conformance_world_s3_tests::s3_t0_seed_sweep_double_runs_every_fleet_tape",
    ["--exact", "--ignored", "--nocapture", "--test-threads=1"],
    { CELLD_S3_SEEDS: positiveInteger("CELLD_DST_SWARM_S3_SEEDS", 1000) },
    dryRun,
  );
}

async function main(): Promise<void> {
  const mode = Deno.args[0];
  const dryRun = Deno.args.includes("--dry-run");
  switch (mode) {
    case "t0":
      await t0(dryRun);
      break;
    case "t1":
      await t1(dryRun);
      break;
    case "tooth-sweep":
      await toothSweep(dryRun);
      break;
    case "swarm":
      await swarm(dryRun);
      break;
    case "issue":
      if (!dryRun) {
        throw new Error("issue rendering is offline-only; pass --dry-run");
      }
      console.log(JSON.stringify(
        renderOfflineIssue({
          predicate: Deno.env.get("CELLD_DST_PREDICATE") ?? "INV-EXAMPLE",
          engineSha: Deno.env.get("CELLD_DST_ENGINE_SHA") ?? "0123456789abcdef",
          seed: Deno.env.get("CELLD_DST_SEED") ?? "0x5eed",
          originalSteps: Number(Deno.env.get("CELLD_DST_ORIGINAL_STEPS") ?? "100"),
          minimizedSteps: Number(Deno.env.get("CELLD_DST_MINIMIZED_STEPS") ?? "12"),
          traceHash: Deno.env.get("CELLD_DST_TRACE_HASH") ?? "example-trace-hash",
          tapePath: Deno.env.get("CELLD_DST_TAPE_PATH") ?? "artifacts/dst/failure.json",
        }),
        null,
        2,
      ));
      break;
    default:
      throw new Error("usage: dst.ts (t0|t1|tooth-sweep|swarm|issue) [--dry-run]");
  }
}

if (import.meta.main) await main();
