const runtimeRoot = decodeURIComponent(new URL(".", import.meta.url).pathname).replace(/\/$/, "");
const celldRepo = Deno.env.get("CELLD_REPO") ??
  decodeURIComponent(new URL("../celld/", import.meta.url).pathname).replace(/\/$/, "");

const privateTestEnv = {
  ...Deno.env.toObject(),
  CELLD_CONFORMANCE_ACTOR_CACHE_TESTS: `${runtimeRoot}/workerd/cpp-ports/actor_cache.rs`,
  CELLD_CONFORMANCE_ACTOR_SQLITE_TESTS: `${runtimeRoot}/workerd/cpp-ports/actor_sqlite.rs`,
  CELLD_CONFORMANCE_SQLITE_KV_TESTS: `${runtimeRoot}/workerd/cpp-ports/sqlite_kv.rs`,
  CELLD_CONFORMANCE_JS_RUNTIME_TESTS: `${runtimeRoot}/workerd/js/actor_sqlite_runtime.rs`,
  CELLD_CONFORMANCE_WEB_PLATFORM_TESTS: `${runtimeRoot}/workerd/js/web_platform.rs`,
  CELLD_CONFORMANCE_STARTUP_TESTS: `${runtimeRoot}/p0/perf/listen_backlog.rs`,
  CELLD_CONFORMANCE_MAIN_TESTS: `${runtimeRoot}/p0/perf/pressure_hysteresis.rs`,
  CELLD_CONFORMANCE_OWNERSHIP_TESTS: `${runtimeRoot}/p0/perf/capacity_lookup.rs`,
  CELLD_CONFORMANCE_WEBSOCKET_REGISTRY_TESTS: `${runtimeRoot}/p0/runtime/websocket_registration.rs`,
};

// The corpus gate is a private --cfg, not a Cargo feature, so the public
// tree advertises no feature and `--all-features` cannot reach the
// include!(env!(…)) sites. RUSTFLAGS changes the flag fingerprint, so these
// builds cache separately from plain `cargo build` in the same target dir.
const conformanceBuildEnv = {
  ...privateTestEnv,
  RUSTFLAGS: `${Deno.env.get("RUSTFLAGS") ?? ""} --cfg celld_internal_tests`
    .trim(),
};

async function run(
  command: string,
  args: string[],
  options: { cwd?: string; env?: Record<string, string> } = {},
) {
  const child = new Deno.Command(command, {
    args,
    cwd: options.cwd,
    env: options.env,
    stdin: "inherit",
    stdout: "inherit",
    stderr: "inherit",
  });
  const status = await child.spawn().status;
  if (!status.success) Deno.exit(status.code);
}

async function conformance() {
  await run(
    "cargo",
    ["test", "-p", "celld", "--locked"],
    { cwd: celldRepo, env: conformanceBuildEnv },
  );
  // The DST harness drives the real sans-IO core (`celld-coord`) as an ordinary
  // crate dependency — no corpus cfg, private to tests/.
  const dstManifest = `${runtimeRoot}/dst/Cargo.toml`;
  await run("cargo", ["test", "--manifest-path", dstManifest, "--locked"]);
  await run("cargo", [
    "clippy",
    "--manifest-path",
    dstManifest,
    "--all-targets",
    "--locked",
    "--",
    "-D",
    "warnings",
  ]);
  await run(
    "cargo",
    [
      "clippy",
      "-p",
      "celld",
      "--all-targets",
      "--locked",
      // No -A: the crate is clippy-clean and uses Clippy's standard thresholds.
      "--",
      "-D",
      "warnings",
    ],
    { cwd: celldRepo, env: conformanceBuildEnv },
  );
  await run("cargo", ["build", "-p", "celld", "--locked"], {
    cwd: celldRepo,
    env: privateTestEnv,
  });
  const fakeLitestreamManifest = `${runtimeRoot}/cmcp/fake_litestream/Cargo.toml`;
  await run("cargo", [
    "clippy",
    "--manifest-path",
    fakeLitestreamManifest,
    "--locked",
    "--",
    "-D",
    "warnings",
  ]);
  await run("cargo", [
    "build",
    "--manifest-path",
    fakeLitestreamManifest,
    "--locked",
  ]);
  await run(
    "deno",
    [
      "run",
      "-A",
      `${runtimeRoot}/cmcp/assets_runtime.ts`,
      `${celldRepo}/target/debug/celld`,
    ],
    {
      cwd: celldRepo,
      env: {
        ...privateTestEnv,
        CELLD_TEST_LITESTREAM_BIN:
          `${runtimeRoot}/cmcp/fake_litestream/target/debug/cells-fake-litestream`,
      },
    },
  );
  await run(
    "deno",
    [
      "run",
      "-A",
      `${runtimeRoot}/cmcp/runtime_modes.ts`,
      `${celldRepo}/target/debug/celld`,
    ],
    {
      cwd: celldRepo,
      env: {
        ...privateTestEnv,
        CELLD_TEST_LITESTREAM_BIN:
          `${runtimeRoot}/cmcp/fake_litestream/target/debug/cells-fake-litestream`,
      },
    },
  );
  await run(
    "deno",
    [
      "run",
      "-A",
      `${runtimeRoot}/cmcp/native_deploy.ts`,
      `${celldRepo}/target/debug/celld`,
    ],
    {
      cwd: celldRepo,
      env: {
        ...privateTestEnv,
        CELLD_TEST_LITESTREAM_BIN:
          `${runtimeRoot}/cmcp/fake_litestream/target/debug/cells-fake-litestream`,
      },
    },
  );
  const realLitestream = Deno.env.get("CELLD_REAL_LITESTREAM_BIN");
  if (realLitestream) {
    await run(
      "deno",
      [
        "run",
        "-A",
        `${runtimeRoot}/cmcp/real_litestream.ts`,
        `${celldRepo}/target/debug/celld`,
        realLitestream,
      ],
      { cwd: celldRepo, env: privateTestEnv },
    );
  } else if (Deno.env.get("CELLD_REQUIRE_REAL_LITESTREAM") === "1") {
    throw new Error("CELLD_REAL_LITESTREAM_BIN is required by this release gate");
  }
}

async function simulator(deep: boolean) {
  // 40k, not 100k: the faithful entry model needs a cooldown long enough for
  // recovery to complete (~2,050 steps per seed against the old ~850), so 40k
  // seeds explore about the same number of total schedules as 100k did before
  // — at 3.6 min instead of 8.7, which keeps the release gate under its cron
  // interval. Depth per seed went up; the count came down to pay for it.
  const parameters = deep ? ["40000", "5", "300"] : ["1000", "5", "300"];
  const manifest = `${runtimeRoot}/p0/p0f/Cargo.toml`;
  await run("cargo", [
    "test",
    "--manifest-path",
    manifest,
    "--locked",
  ]);
  await run("cargo", [
    "clippy",
    "--manifest-path",
    manifest,
    "--all-targets",
    "--locked",
    "--",
    "-D",
    "warnings",
  ]);
  await run("cargo", [
    "run",
    "--manifest-path",
    manifest,
    "--release",
    "--locked",
    "--",
    ...parameters,
  ]);
  await teeth(manifest);
}

// Meta-test: sabotage the runtime model and require the simulator to notice.
// An invariant that cannot fail is worse than no invariant, and the failure is
// invisible — the suite stays green either way. Each feature below breaks a
// specific rule, so a green run here means the checks still bite.
//
// no_fail_closed earns its place here as of 2026-07-26: the model now writes
// the wake entry on the reconcile sweep rather than atomically with the arm,
// so the gate is load-bearing and removing it loses wakes.
//
// no_entry_with_truth is deliberately ABSENT, and the reason is a result
// rather than a gap: with the owner-death sweep in place, a fleet that never
// writes an entry still fires every alarm. Cells fail closed and stay
// resident, and an owner that dies is swept. Entries buy hibernation, not
// correctness — so that sabotage no longer violates anything, and asserting
// it would be asserting a property the system does not claim.
const SABOTAGE_SEEDS = 2000;

async function teeth(manifest: string) {
  const SABOTAGE = [
    "v1_alarm",
    "no_fail_closed",
    "no_death_sweep",
    "eager_entry_delete",
  ];
  for (const feature of SABOTAGE) {
    const child = new Deno.Command("cargo", {
      args: [
        "run",
        "--manifest-path",
        manifest,
        "--release",
        "--locked",
        "--features",
        feature,
        "--",
        String(SABOTAGE_SEEDS),
        "5",
        "300",
      ],
      stdin: "null",
      stdout: "piped",
      stderr: "piped",
    });
    const out = await child.output();
    const stdout = new TextDecoder().decode(out.stdout);
    const stderr = new TextDecoder().decode(out.stderr);
    // A non-zero exit is NOT proof: a compile error, a renamed feature, or a
    // cfg block that stopped building also exits non-zero, and would have
    // printed "correctly violated" — the meta-test that exists to prove the
    // invariants can fail must itself fail for the right reason only.
    const violations = stdout.match(/"VIOLATION"/g)?.length ?? 0;
    if (violations === 0) {
      console.error(
        `teeth: sabotage "${feature}" produced no VIOLATION line ` +
          `(exit ${out.code}). Either the simulator's checks have gone ` +
          `vacuous, or the sabotage build is broken:\n${stderr.slice(-2000)}`,
      );
      Deno.exit(1);
    }
    if (out.code === 0) {
      console.error(
        `teeth: sabotage "${feature}" printed ${violations} violation(s) ` +
          `but exited 0 — the gate is not wired to the checks`,
      );
      Deno.exit(1);
    }
    console.log(`teeth: ${feature} correctly violated (${violations})`);
  }
}

const mode = Deno.args[0] ?? "all";
if (mode === "conformance") {
  await conformance();
} else if (mode === "sim") {
  await simulator(false);
} else if (mode === "sim:deep") {
  await simulator(true);
} else if (mode === "all") {
  await conformance();
  await simulator(false);
} else {
  console.error(`unknown runtime-test mode: ${mode}`);
  Deno.exit(2);
}
