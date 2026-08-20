const runtimeRoot = decodeURIComponent(new URL(".", import.meta.url).pathname).replace(/\/$/, "");
const celldRepo = Deno.env.get("CELLD_REPO") ??
  decodeURIComponent(new URL("../celld/", import.meta.url).pathname).replace(/\/$/, "");

const privateTestEnv = {
  ...Deno.env.toObject(),
  CELLD_INTERNAL_SQLITE_FAULT: `${runtimeRoot}/p0/runtime/fault.rs`,
  CELLD_INTERNAL_ASYNCRT: `${runtimeRoot}/p0/runtime/asyncrt_simulation.rs`,
  CELLD_CONFORMANCE_ACTOR_CACHE_TESTS: `${runtimeRoot}/workerd/cpp-ports/actor_cache.rs`,
  CELLD_CONFORMANCE_ACTOR_SQLITE_TESTS: `${runtimeRoot}/workerd/cpp-ports/actor_sqlite.rs`,
  CELLD_CONFORMANCE_SQLITE_KV_TESTS: `${runtimeRoot}/workerd/cpp-ports/sqlite_kv.rs`,
  CELLD_CONFORMANCE_JS_RUNTIME_TESTS: `${runtimeRoot}/workerd/js/actor_sqlite_runtime.rs`,
  CELLD_CONFORMANCE_WEB_PLATFORM_TESTS: `${runtimeRoot}/workerd/js/web_platform.rs`,
  CELLD_CONFORMANCE_STARTUP_TESTS: `${runtimeRoot}/p0/perf/listen_backlog.rs`,
  CELLD_CONFORMANCE_MAIN_TESTS: `${runtimeRoot}/p0/perf/pressure_hysteresis.rs`,
  CELLD_CONFORMANCE_NODE_LOG_TESTS: `${runtimeRoot}/p0/runtime/follower_directory_durability.rs`,
  CELLD_CONFORMANCE_BUCKET_TESTS: `${runtimeRoot}/p0/runtime/bucket_backend.rs`,
  CELLD_CONFORMANCE_LTX_EVICTION_TESTS: `${runtimeRoot}/p0/runtime/ltx_eviction.rs`,
  CELLD_CONFORMANCE_OWNERSHIP_TESTS: `${runtimeRoot}/p0/perf/capacity_lookup.rs`,
  CELLD_CONFORMANCE_WEBSOCKET_REGISTRY_TESTS: `${runtimeRoot}/p0/runtime/websocket_registration.rs`,
  CELLD_CONFORMANCE_CALL_ORDER_TESTS: `${runtimeRoot}/p0/runtime/call_order.rs`,
  CELLD_CONFORMANCE_REMOTE_REQUESTS_TESTS: `${runtimeRoot}/p0/runtime/remote_requests.rs`,
  CELLD_CONFORMANCE_TUNNEL_CANCEL_TESTS: `${runtimeRoot}/p0/runtime/tunnel_cancel.rs`,
  CELLD_CONFORMANCE_SOCKET_CANCEL_TESTS: `${runtimeRoot}/p0/runtime/socket_cancel.rs`,
  CELLD_CONFORMANCE_PRESENCE_CANCEL_TESTS: `${runtimeRoot}/p0/runtime/presence_cancel.rs`,
  CELLD_CONFORMANCE_WAKE_GATE_TESTS: `${runtimeRoot}/p0/runtime/wake_gate.rs`,
  CELLD_CONFORMANCE_WORLD_TESTS: `${runtimeRoot}/p0/runtime/world_s0.rs`,
  CELLD_CONFORMANCE_SIM_STORE_TESTS: `${runtimeRoot}/p0/runtime/sim_store.rs`,
  CELLD_CONFORMANCE_SIM_CELL_HOST_TESTS: `${runtimeRoot}/p0/runtime/sim_cell_host.rs`,
  CELLD_CONFORMANCE_O3_ORACLE_TESTS: `${runtimeRoot}/p0/runtime/o3_oracle.rs`,
  CELLD_CONFORMANCE_WORLD_S1_TESTS: `${runtimeRoot}/p0/runtime/world_s1.rs`,
  CELLD_CONFORMANCE_WORLD_S2_TESTS: `${runtimeRoot}/p0/runtime/world_s2.rs`,
  CELLD_CONFORMANCE_WORLD_S3_TESTS: `${runtimeRoot}/p0/runtime/world_s3.rs`,
  CELLD_CONFORMANCE_WORLD_S4_TESTS: `${runtimeRoot}/p0/runtime/world_s4.rs`,
  CELLD_CONFORMANCE_WORLD_S5A_TESTS: `${runtimeRoot}/p0/runtime/world_s5a.rs`,
  CELLD_CONFORMANCE_WORLD_S5B_TESTS: `${runtimeRoot}/p0/runtime/world_s5b.rs`,
  CELLD_INTERNAL_ACTOR_OBSERVERS: `${runtimeRoot}/p0/runtime/engine_observers/actor.rs`,
  CELLD_INTERNAL_JS_OBSERVERS: `${runtimeRoot}/p0/runtime/engine_observers/js.rs`,
  CELLD_INTERNAL_WAKE_OBSERVERS: `${runtimeRoot}/p0/runtime/engine_observers/wake.rs`,
  CELLD_INTERNAL_NODE_LOG_OBSERVERS: `${runtimeRoot}/p0/runtime/engine_observers/node_log.rs`,
  CELLD_INTERNAL_STORAGE_OBSERVERS: `${runtimeRoot}/p0/runtime/engine_observers/storage.rs`,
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

const dstManifest = `${runtimeRoot}/dst/Cargo.toml`;
const celld = `${celldRepo}/target/debug/celld`;

/** Run one of the private runtime harnesses against the built binary. */
const harness = (name: string) =>
  run("deno", ["run", "-A", `${runtimeRoot}/runtime/${name}.ts`, celld], {
    cwd: celldRepo,
    env: privateTestEnv,
  });

// The DST harness subsumed the p0f simulator: it drives the real `celld-logic`
// core under the same fault model and reproduces every anti-vacuity tooth
// (`mnexec`). `tests/p0/p0f` was deleted; nothing was lost.
//
// The stages run in this order under `all`, and each one also runs alone by
// name, because the whole gate takes longer than some callers can wait.
const stages: Record<string, () => Promise<void>> = {
  async test() {
    await run("cargo", ["test", "-p", "celld", "--locked"], {
      cwd: celldRepo,
      env: conformanceBuildEnv,
    });
    // The DST harness takes `celld-logic` as an ordinary crate dependency —
    // no corpus cfg, private to tests/.
    await run("cargo", ["test", "--manifest-path", dstManifest, "--locked"]);
  },
  "s3-sweep": () =>
    run(
      "cargo",
      [
        "test",
        "-p",
        "celld",
        "--locked",
        "conformance_world_s3_tests::s3_t0_seed_sweep_double_runs_every_fleet_tape",
        "--",
        "--exact",
        "--ignored",
        "--nocapture",
        "--test-threads=1",
      ],
      {
        cwd: celldRepo,
        env: {
          ...conformanceBuildEnv,
          CELLD_S3_SEEDS: Deno.env.get("CELLD_S3_SEEDS") ?? "64",
        },
      },
    ),
  async lint() {
    const flags = ["--all-targets", "--locked", "--", "-D", "warnings"];
    await run("cargo", ["clippy", "--manifest-path", dstManifest, ...flags]);
    // No -A: the crate is clippy-clean and uses Clippy's standard thresholds.
    await run("cargo", ["clippy", "-p", "celld", ...flags], {
      cwd: celldRepo,
      env: conformanceBuildEnv,
    });
  },
  build: () =>
    run("cargo", ["build", "-p", "celld", "--locked"], {
      cwd: celldRepo,
      env: privateTestEnv,
    }),
  celld: () =>
    run("deno", ["test", "-A", `${runtimeRoot}/runtime/celld.ts`, "--", celld], {
      cwd: celldRepo,
      env: privateTestEnv,
    }),
  // The D1 differential oracle: the same matrix Worker under celld and under
  // workerd's D1 client over Miniflare's local simulator, reports
  // deep-compared. First run
  // downloads miniflare and workerd into Deno's global cache.
  d1: () =>
    run("deno", ["test", "-A", `${runtimeRoot}/runtime/d1_differential.ts`, "--", celld], {
      cwd: celldRepo,
      env: privateTestEnv,
    }),
  assets: () => harness("assets_runtime"),
  modes: () => harness("runtime_modes"),
  // Real-consumer gates for both telemetry exports: DuckDB reads the
  // Parquet, a pinned otelcol decodes the OTLP. The consumers are
  // external binaries, cached under tests/.cache/tools.
  telemetry: () => harness("telemetry_export"),
  store: () =>
    run("deno", ["run", "-A", `${runtimeRoot}/runtime/sim_store_backend_conformance.ts`], {
      cwd: celldRepo,
      env: privateTestEnv,
    }),
  versity: () =>
    run("deno", ["run", "-A", `${runtimeRoot}/runtime/versity_store_conformance.ts`], {
      cwd: celldRepo,
      env: privateTestEnv,
    }),
  deploy: () => harness("native_deploy"),
};

const mode = Deno.args[0] ?? "all";
if (mode === "rust-filter") {
  const filter = Deno.args[1];
  if (!filter) throw new Error("rust-filter requires a libtest filter");
  await run(
    "cargo",
    ["test", "-p", "celld", "--locked", filter, "--", ...Deno.args.slice(2)],
    { cwd: celldRepo, env: conformanceBuildEnv },
  );
  Deno.exit(0);
}
const wanted = mode === "all" || mode === "conformance" ? Object.keys(stages) : [mode];
for (const name of wanted) {
  const stage = stages[name];
  if (!stage) {
    console.error(`unknown stage: ${name}`);
    console.error(`stages: ${Object.keys(stages).join(", ")}, all`);
    Deno.exit(2);
  }
  await stage();
}
