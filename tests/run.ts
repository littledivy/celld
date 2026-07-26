const runtimeRoot = decodeURIComponent(new URL(".", import.meta.url).pathname).replace(/\/$/, "");
const cellsRepo = Deno.env.get("CELLS_REPO") ??
  decodeURIComponent(new URL("../cells/", import.meta.url).pathname).replace(/\/$/, "");

const privateTestEnv = {
  ...Deno.env.toObject(),
  CELLS_PRIVATE_ACTOR_CACHE_TESTS: `${runtimeRoot}/workerd/cpp-ports/actor_cache.rs`,
  CELLS_PRIVATE_ACTOR_SQLITE_TESTS: `${runtimeRoot}/workerd/cpp-ports/actor_sqlite.rs`,
  CELLS_PRIVATE_SQLITE_KV_TESTS: `${runtimeRoot}/workerd/cpp-ports/sqlite_kv.rs`,
  CELLS_PRIVATE_JS_RUNTIME_TESTS: `${runtimeRoot}/workerd/js/actor_sqlite_runtime.rs`,
  CELLS_PRIVATE_WEB_PLATFORM_TESTS: `${runtimeRoot}/workerd/js/web_platform.rs`,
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
    ["test", "-p", "celld", "--features", "private-tests", "--locked"],
    { cwd: cellsRepo, env: privateTestEnv },
  );
  await run(
    "cargo",
    [
      "clippy",
      "-p",
      "celld",
      "--all-targets",
      "--features",
      "private-tests",
      "--locked",
      "--",
      "-D",
      "warnings",
      "-A",
      "dead-code",
      "-A",
      "clippy::too_many_arguments",
    ],
    { cwd: cellsRepo, env: privateTestEnv },
  );
  await run("cargo", ["build", "-p", "celld", "--locked"], {
    cwd: cellsRepo,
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
      `${runtimeRoot}/cmcp/runtime_modes.ts`,
      `${cellsRepo}/target/debug/celld`,
    ],
    {
      cwd: cellsRepo,
      env: {
        ...privateTestEnv,
        CELLS_TEST_LITESTREAM_BIN:
          `${runtimeRoot}/cmcp/fake_litestream/target/debug/cells-fake-litestream`,
      },
    },
  );
  const realLitestream = Deno.env.get("CELLS_REAL_LITESTREAM_BIN");
  if (realLitestream) {
    await run(
      "deno",
      [
        "run",
        "-A",
        `${runtimeRoot}/cmcp/real_litestream.ts`,
        `${cellsRepo}/target/debug/celld`,
        realLitestream,
      ],
      { cwd: cellsRepo, env: privateTestEnv },
    );
  } else if (Deno.env.get("CELLS_REQUIRE_REAL_LITESTREAM") === "1") {
    throw new Error("CELLS_REAL_LITESTREAM_BIN is required by this release gate");
  }
}

async function simulator(deep: boolean) {
  const parameters = deep ? ["100000", "5", "300"] : ["1000", "5", "300"];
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
// no_fail_closed is deliberately absent: it produces no violation at 20k
// seeds, and the reason is NOT the I6 exemption (that hypothesis was tested
// and disproved). The model writes the wake entry atomically with the arm
// commit, so the entry the fail-closed gate guarantees already exists by the
// time any cell hibernates — the gate is decorative in the model and the
// sabotage costs nothing. Until the model has a realistic sweep lag, this
// mechanism is asserted by nothing. See wiki/test-vacuity-2026-07-25.md.
const SABOTAGE_SEEDS = 2000;

async function teeth(manifest: string) {
  for (const feature of ["v1_alarm", "no_entry_with_truth", "eager_entry_delete"]) {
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
