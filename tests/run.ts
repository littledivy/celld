const runtimeRoot = decodeURIComponent(new URL(".", import.meta.url).pathname).replace(/\/$/, "");
const celldRepo = Deno.env.get("CELLD_REPO") ??
  decodeURIComponent(new URL("../celld/", import.meta.url).pathname).replace(/\/$/, "");

const celld2Repo = decodeURIComponent(new URL("../celld2/", import.meta.url).pathname)
  .replace(/\/$/, "");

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

// One corpus case is built on celld's own cross-node proxy internals, so it
// compiles only where they exist. Everything else in the corpus is shared.
const celldConformanceBuildEnv = {
  ...conformanceBuildEnv,
  RUSTFLAGS: `${conformanceBuildEnv.RUSTFLAGS} --cfg celld_proxy_internals`,
};

async function conformance() {
  await run(
    "cargo",
    ["test", "-p", "celld", "--locked"],
    { cwd: celldRepo, env: celldConformanceBuildEnv },
  );
  // The same Web-platform corpus, unchanged, against celld2. Its JavaScript
  // layer is a fork of celld's, so a suite that passes there and fails here is
  // naming a real divergence rather than a difference in how each engine was
  // asked. One case is the exception -- it drives celld's own cross-node proxy
  // -- and it compiles only under the cfg celld alone is built with.
  await run(
    "cargo",
    ["test", "-p", "celld2", "--locked"],
    { cwd: celld2Repo, env: conformanceBuildEnv },
  );
  // The DST harness drives the real sans-IO core (`celld-logic`) as an ordinary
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
  const fakeLitestreamManifest = `${runtimeRoot}/runtime/fake_litestream/Cargo.toml`;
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
      `${runtimeRoot}/runtime/assets_runtime.ts`,
      `${celldRepo}/target/debug/celld`,
    ],
    {
      cwd: celldRepo,
      env: {
        ...privateTestEnv,
        CELLD_TEST_LITESTREAM_BIN:
          `${runtimeRoot}/runtime/fake_litestream/target/debug/cells-fake-litestream`,
      },
    },
  );
  await run(
    "deno",
    [
      "run",
      "-A",
      `${runtimeRoot}/runtime/runtime_modes.ts`,
      `${celldRepo}/target/debug/celld`,
    ],
    {
      cwd: celldRepo,
      env: {
        ...privateTestEnv,
        CELLD_TEST_LITESTREAM_BIN:
          `${runtimeRoot}/runtime/fake_litestream/target/debug/cells-fake-litestream`,
      },
    },
  );
  await run(
    "deno",
    [
      "run",
      "-A",
      `${runtimeRoot}/runtime/native_deploy.ts`,
      `${celldRepo}/target/debug/celld`,
    ],
    {
      cwd: celldRepo,
      env: {
        ...privateTestEnv,
        CELLD_TEST_LITESTREAM_BIN:
          `${runtimeRoot}/runtime/fake_litestream/target/debug/cells-fake-litestream`,
      },
    },
  );
}

// The real-Litestream suite is a separate mode, not part of `conformance`: it
// drives real subprocesses (litestream) against a fake S3 and is timing-
// sensitive, so the gate runs it in a reported-but-non-blocking lane while the
// deterministic core stays blocking. See wiki/designs/dst.md.
async function realLitestream() {
  const bin = Deno.env.get("CELLD_REAL_LITESTREAM_BIN");
  if (!bin) {
    throw new Error("CELLD_REAL_LITESTREAM_BIN is required for the real-litestream suite");
  }
  await run("cargo", ["build", "-p", "celld", "--locked"], {
    cwd: celldRepo,
    env: privateTestEnv,
  });
  await run("cargo", ["build", "-p", "celld2", "--locked"], {
    cwd: celld2Repo,
    env: privateTestEnv,
  });
  await run(
    "deno",
    [
      "run",
      "-A",
      `${runtimeRoot}/runtime/real_litestream.ts`,
      `${celldRepo}/target/debug/celld`,
      bin,
    ],
    { cwd: celldRepo, env: privateTestEnv },
  );
  // The replication subprocess and fake S3 corpus are engine-neutral. Running
  // it unchanged against both binaries makes stale-epoch rejection and
  // corrupt-LTX failure part of parity rather than historical celld2 evidence.
  await run(
    "deno",
    [
      "run",
      "-A",
      `${runtimeRoot}/runtime/real_litestream.ts`,
      `${celld2Repo}/target/debug/celld2`,
      bin,
    ],
    { cwd: celld2Repo, env: privateTestEnv },
  );
}

const mode = Deno.args[0] ?? "all";
if (mode === "real-litestream") {
  await realLitestream();
} else if (mode === "conformance" || mode === "all") {
  // The DST harness (run inside `conformance`) subsumed the p0f simulator: it
  // drives the real `celld-logic` core under the same fault model, reproduces
  // every anti-vacuity tooth (`mnexec`), and holds the lazy-lease-shadow oracle
  // (`lazy_shadow`). `tests/p0/p0f` was deleted; nothing was lost.
  await conformance();
} else {
  console.error(`unknown runtime-test mode: ${mode}`);
  Deno.exit(2);
}
