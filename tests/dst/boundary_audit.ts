// Copyright 2026 Deno Land Inc. All rights reserved. MIT license.

/**
 * The S0 execution-boundary inventory.
 *
 * Clippy rejects ambient runtime APIs in boundary modules. This audit adds the
 * other half of that rule: it inventories every remaining raw site in both
 * Rust crates and fails when a site has no documented route. It also freezes
 * the reviewed unordered-container sites and the extracted process globals.
 */

type Status = "migrated" | "replaced" | "outside-with-reason";

interface Site {
  category: string;
  path: string;
  line: number;
  status: Status;
  reason: string;
  source: string;
}

interface RawRoute {
  matches: (path: string) => boolean;
  status: Exclude<Status, "migrated">;
  reason: string;
}

const repository = decodeURIComponent(new URL("../../", import.meta.url).pathname).replace(
  /\/$/,
  "",
);
const rustRoots = ["celld/crates/celld", "celld/crates/ltx"];

const rawRuntimePatterns = [
  { category: "spawn/blocking", pattern: /\btokio::(?:task::)?spawn(?:_blocking)?\s*\(/g },
  { category: "spawn/blocking", pattern: /\.spawn\s*\(/g },
  { category: "spawn/blocking", pattern: /\.spawn_blocking\s*\(/g },
  { category: "spawn/blocking", pattern: /\bstd::thread::spawn\s*\(/g },
  { category: "spawn/blocking", pattern: /\.block_on\s*\(/g },
  { category: "spawn/blocking", pattern: /\b(?:tokio::runtime::)?Handle::current\s*\(/g },
  {
    category: "time",
    pattern: /\btokio::time::(?:sleep|sleep_until|timeout|timeout_at|interval|interval_at)\s*\(/g,
  },
  {
    category: "time",
    pattern: /\b(?:(?:std|tokio)::time::)?(?:SystemTime|Instant)::now\s*\(/g,
  },
  { category: "rng", pattern: /\brand::random(?:\s*::<[^>]+>)?\s*\(/g },
  { category: "rng", pattern: /\brand::rngs::OsRng\b/g },
  { category: "process identity", pattern: /\b(?:std::)?process::id\s*\(/g },
  { category: "select", pattern: /\btokio::select!\s*/g },
];

const migratedPatterns = [
  {
    category: "spawn/blocking",
    pattern: /\b(?:(?:crate|celld)::)?asyncrt::(?:spawn|blocking|block_on)\s*\(/g,
  },
  { category: "spawn/blocking", pattern: /\.(?:run_blocking|read_file)\s*\(/g },
  {
    category: "time",
    pattern:
      /\b(?:(?:crate|celld)::)?asyncrt::(?:sleep|sleep_until|timeout|timeout_at|interval|interval_at|wall_ms|mono_ms)\s*\(/g,
  },
  { category: "rng", pattern: /\b(?:(?:crate|celld)::)?asyncrt::rng\s*\(/g },
  {
    category: "process identity",
    pattern: /\b(?:(?:crate|celld)::)?asyncrt::(?:process_tag|next_core_request)\s*\(/g,
  },
  { category: "process globals", pattern: /\b(?:(?:crate|celld)::)?asyncrt::services\s*\(/g },
  { category: "select", pattern: /\b(?:(?:crate|celld)::)?asyncrt::select!\s*/g },
];

const rawRoutes: RawRoute[] = [
  {
    matches: (path) => path === "celld/crates/celld/actor/production.rs",
    status: "replaced",
    reason: "Actor::step replaces the production selector in the World",
  },
  {
    matches: (path) => path === "celld/crates/celld/asyncrt.rs",
    status: "outside-with-reason",
    reason: "the production arm of the execution-domain backend owns the ambient primitive",
  },
  {
    matches: (path) => path === "celld/crates/celld/host_services.rs",
    status: "outside-with-reason",
    reason: "the production metrics arm samples the host and scripted services replace it",
  },
  {
    matches: (path) => path === "celld/crates/ltx/src/host.rs",
    status: "outside-with-reason",
    reason: "the lower crate keeps a stand-alone production/test backend and celld injects LtxHost",
  },
  {
    matches: (path) => path.startsWith("celld/crates/ltx/tests/"),
    status: "outside-with-reason",
    reason: "the upstream-format integration test owns its host runtime and identity",
  },
  {
    matches: (path) =>
      path === "celld/crates/celld/main.rs" || path.startsWith("celld/crates/celld/main/"),
    status: "outside-with-reason",
    reason: "the process and connection shell is replaced by World client drivers",
  },
  {
    matches: (path) =>
      path === "celld/crates/celld/js.rs" || path.startsWith("celld/crates/celld/js/"),
    status: "outside-with-reason",
    reason: "the V8 and web-platform arm stays outside the World",
  },
  {
    matches: (path) =>
      ["pool.rs", "runtime.rs", "storage.rs"].some((name) => path.endsWith(`/celld/${name}`)),
    status: "outside-with-reason",
    reason: "the V8 CellHost arm stays outside the World",
  },
  {
    matches: (path) => path.endsWith("/celld/assets.rs"),
    status: "outside-with-reason",
    reason: "the asset filesystem and cache executor stay outside the World",
  },
  {
    matches: (path) =>
      ["control_plane.rs", "deploy.rs", "fleet.rs"].some((name) => path.endsWith(`/celld/${name}`)),
    status: "outside-with-reason",
    reason: "the management and deployment plane stays outside the World",
  },
  {
    matches: (path) =>
      ["peer_auth.rs", "peer_probe.rs", "ws_client.rs"].some((name) =>
        path.endsWith(`/celld/${name}`)
      ),
    status: "outside-with-reason",
    reason: "the authenticated peer and WebSocket transport stays outside the World",
  },
  {
    matches: (path) => path.endsWith("/celld/telemetry.rs"),
    status: "outside-with-reason",
    reason: "observability identifiers, clocks, and pumps do not affect World decisions",
  },
  {
    matches: (path) => path.endsWith("/celld/memory.rs"),
    status: "outside-with-reason",
    reason: "the production process-memory sampler is behind HostServices metrics",
  },
];

const filesystemRoutes: RawRoute[] = [
  {
    matches: (path) => path === "celld/crates/ltx/src/host.rs",
    status: "outside-with-reason",
    reason: "DirectFileSystem is the shipping backend behind the injected filesystem",
  },
  {
    matches: (path) => path === "celld/crates/ltx/src/client/file.rs",
    status: "outside-with-reason",
    reason:
      "the stand-alone file ReplicaClient is an external replica backend, not celld node storage",
  },
  {
    matches: (path) => path === "celld/crates/celld/d1_cli.rs",
    status: "outside-with-reason",
    reason: "the operator CLI reads input and migration files outside node storage",
  },
  {
    matches: (path) => path === "celld/crates/celld/assets.rs",
    status: "outside-with-reason",
    reason: "the V8 asset cache stays outside the local cell and LTX storage surface",
  },
  {
    matches: (path) =>
      ["control_plane.rs", "deploy.rs", "fleet.rs", "main.rs"].some((name) =>
        path.endsWith(`/celld/${name}`)
      ),
    status: "outside-with-reason",
    reason: "the management, deployment, and process shell files stay outside node storage",
  },
  {
    matches: (path) =>
      ["host_services.rs", "machine.rs", "memory.rs", "ownership_store.rs"].some((name) =>
        path.endsWith(`/celld/${name}`)
      ),
    status: "outside-with-reason",
    reason: "the call reads host process or machine state and does not read node storage",
  },
];

const filesystemConsumers = [
  "celld/crates/ltx/src/db.rs",
  "celld/crates/ltx/src/replica.rs",
  "celld/crates/celld/ltx_repl.rs",
  "celld/crates/celld/runtime.rs",
  "celld/crates/celld/node_log.rs",
  "celld/crates/celld/replication.rs",
];

const requiredFilesystemClippyMethods = [
  "std::fs::read",
  "std::fs::read_to_string",
  "std::fs::read_dir",
  "std::fs::metadata",
  "std::fs::symlink_metadata",
  "std::fs::canonicalize",
  "std::fs::copy",
  "std::fs::exists",
  "std::fs::hard_link",
  "std::fs::read_link",
  "std::fs::File::create",
  "std::fs::File::open",
  "std::fs::File::options",
  "std::fs::File::sync_all",
  "std::fs::File::sync_data",
  "std::fs::OpenOptions::new",
  "std::fs::OpenOptions::open",
  "std::fs::write",
  "std::fs::rename",
  "std::fs::remove_file",
  "std::fs::remove_dir",
  "std::fs::remove_dir_all",
  "std::fs::create_dir",
  "std::fs::create_dir_all",
  "std::fs::set_permissions",
  "std::path::Path::exists",
  "std::path::Path::try_exists",
  "std::path::Path::is_file",
  "std::path::Path::is_dir",
  "std::path::Path::is_symlink",
  "std::path::Path::metadata",
  "std::path::Path::symlink_metadata",
  "std::path::Path::canonicalize",
  "std::path::Path::read_link",
  "std::path::Path::read_dir",
  "tokio::fs::read",
  "tokio::fs::read_dir",
  "tokio::fs::read_to_string",
  "tokio::fs::metadata",
  "tokio::fs::symlink_metadata",
  "tokio::fs::canonicalize",
  "tokio::fs::copy",
  "tokio::fs::try_exists",
  "tokio::fs::hard_link",
  "tokio::fs::read_link",
  "tokio::fs::File::create",
  "tokio::fs::File::open",
  "tokio::fs::File::sync_all",
  "tokio::fs::File::sync_data",
  "tokio::fs::OpenOptions::new",
  "tokio::fs::OpenOptions::open",
  "tokio::fs::write",
  "tokio::fs::rename",
  "tokio::fs::remove_file",
  "tokio::fs::remove_dir",
  "tokio::fs::remove_dir_all",
  "tokio::fs::create_dir",
  "tokio::fs::create_dir_all",
  "tokio::fs::set_permissions",
];

const boundaryUnorderedExpected = new Map<string, number>([
  ["celld/crates/celld/actor.rs", 2],
  ["celld/crates/celld/ltx_repl.rs", 0],
  ["celld/crates/celld/node_log.rs", 11],
  ["celld/crates/celld/dead_node_gc.rs", 0],
  ["celld/crates/celld/ownership_store.rs", 0],
  ["celld/crates/celld/wake.rs", 0],
  ["celld/crates/celld/bucket.rs", 0],
  ["celld/crates/celld/machine.rs", 0],
  ["celld/crates/ltx/src/db.rs", 4],
  ["celld/crates/ltx/src/ltx.rs", 2],
  ["celld/crates/ltx/src/replica.rs", 3],
  ["celld/crates/ltx/src/wal.rs", 9],
]);

const removedGlobals = [
  "static NODE_LOAD",
  "static ARM_GATE",
  "static PENDING_ARM_GATES",
  "static WS_REGISTRY",
  "static REGULAR_WS_COUNTS",
  "static NEXT_WS_ID",
  "static WS_AUTO_RESPONSE",
];

const requiredServiceState = [
  "pub struct HostServices",
  "node_load: OnceLock<Arc<LiveLoad>>",
  "wake_entry: crate::js::WakeEntryService",
  "websockets: crate::js::WebSocketService",
  "metrics: MetricsBackend",
  "pub(crate) struct WebSocketService",
  "next_id: AtomicU64",
];

const sites: Site[] = [];
const failures: string[] = [];
const files = await rustFiles();
const contents = new Map<string, string>();
const clippyConfiguration = await Deno.readTextFile(`${repository}/celld/clippy.toml`);

for (const path of files) {
  const source = await Deno.readTextFile(`${repository}/${path}`);
  contents.set(path, source);
  const cleaned = stripComments(source);

  for (const { category, pattern } of migratedPatterns) {
    for (const match of cleaned.matchAll(pattern)) {
      sites.push({
        category,
        path,
        line: lineOf(cleaned, match.index ?? 0),
        status: "migrated",
        reason: "the call uses the per-incarnation execution domain",
        source: match[0].trim(),
      });
    }
  }

  for (const { category, pattern } of rawRuntimePatterns) {
    for (const match of cleaned.matchAll(pattern)) {
      const route = rawRoutes.find((candidate) => candidate.matches(path));
      if (!route) {
        failures.push(
          `${path}:${lineOf(cleaned, match.index ?? 0)} unclassified ${category}: ${
            match[0].trim()
          }`,
        );
        continue;
      }
      sites.push({
        category,
        path,
        line: lineOf(cleaned, match.index ?? 0),
        status: route.status,
        reason: route.reason,
        source: match[0].trim(),
      });
    }
  }
}

auditUnorderedContainers();
auditProcessGlobals();
auditSqliteCallbacks();
auditExtractedGlobals();
auditPrioritySelects();
auditFleetTransportSeam();
auditFilesystemBoundary();
auditFilesystemClippyGate();
auditPrivateObserverBoundary();

const counts = new Map<string, number>();
for (const site of sites) {
  const key = `${site.category}\t${site.status}`;
  counts.set(key, (counts.get(key) ?? 0) + 1);
}
for (const [key, count] of [...counts].sort(([left], [right]) => left.localeCompare(right))) {
  const [category, status] = key.split("\t");
  console.log(`${category}: ${status}=${count}`);
}
console.log(`boundary audit: classified=${sites.length} unclassified=${failures.length}`);

if (failures.length > 0) {
  for (const failure of failures) console.error(failure);
  Deno.exit(1);
}

function auditUnorderedContainers(): void {
  for (const [path, expected] of boundaryUnorderedExpected) {
    const source = stripComments(contents.get(path) ?? "");
    const matches = [...source.matchAll(/\b(?:HashMap|HashSet)\b/g)];
    if (matches.length !== expected) {
      failures.push(
        `${path}: unordered-container inventory changed: expected ${expected}, found ${matches.length}`,
      );
    }
    for (const match of matches) {
      const reason = path.endsWith("/actor.rs")
        ? "the immutable asset resolver table is a keyed shell input and Actor never iterates it"
        : path.endsWith("/node_log.rs")
        ? "follower maps use keyed lookup and covered maps are memo caches; no iteration schedules work"
        : path.endsWith("/db.rs")
        ? "page maps use keyed membership and lookup only"
        : path.endsWith("/ltx.rs") || path.endsWith("/replica.rs")
        ? "page maps are materialized in numeric page order"
        : "WAL maps use keyed lookup or commutative max, and the salt set uses membership semantics";
      sites.push({
        category: "iterated containers",
        path,
        line: lineOf(source, match.index ?? 0),
        status: "outside-with-reason",
        reason,
        source: match[0],
      });
    }
  }
}

function auditFleetTransportSeam(): void {
  const path = "celld/crates/celld/node_log.rs";
  const source = contents.get(path) ?? "";
  const required = [
    "pub(crate) trait LogTransport: Send + Sync + 'static",
    "struct SignedPeerTransport",
    "impl LogTransport for SignedPeerTransport",
    "Arc::new(SignedPeerTransport::new(auth))",
    "#[cfg(all(test, celld_internal_tests))]\n    pub(crate) fn new_with_transport",
    "fn new_with_log_transport",
  ];
  for (const marker of required) {
    const index = source.indexOf(marker);
    if (index < 0) {
      failures.push(`${path}: frozen S3 member-transport seam lost ${JSON.stringify(marker)}`);
      continue;
    }
    sites.push({
      category: "member transport",
      path,
      line: lineOf(source, index),
      status: marker.includes("new_with_transport") ? "replaced" : "migrated",
      reason: marker.includes("new_with_transport")
        ? "the private World injects its scheduler only through the cfg-gated constructor"
        : "the shipping node-log executor uses the frozen signed member-POST boundary",
      source: marker.split("\n").at(-1) ?? marker,
    });
  }
}

function auditPrivateObserverBoundary(): void {
  const observers = [
    {
      path: "celld/crates/celld/actor.rs",
      env: "CELLD_INTERNAL_ACTOR_OBSERVERS",
      source: "tests/p0/runtime/engine_observers/actor.rs",
      symbols: [
        "presence_snapshot_for_test",
        "phase_for_test",
        "response_held_for_test",
      ],
    },
    {
      path: "celld/crates/celld/js.rs",
      env: "CELLD_INTERNAL_JS_OBSERVERS",
      source: "tests/p0/runtime/engine_observers/js.rs",
      symbols: [
        "tracked_wake_due_ms",
        "wake_covered_for_test",
        "op_loader_count",
        "op_test_heap_share",
      ],
    },
    {
      path: "celld/crates/celld/wake.rs",
      env: "CELLD_INTERNAL_WAKE_OBSERVERS",
      source: "tests/p0/runtime/engine_observers/wake.rs",
      symbols: ["tracked_due_ms"],
    },
    {
      path: "celld/crates/celld/node_log.rs",
      env: "CELLD_INTERNAL_NODE_LOG_OBSERVERS",
      source: "tests/p0/runtime/engine_observers/node_log.rs",
      symbols: ["batch_in_flight_for_world"],
    },
    {
      path: "celld/crates/celld/storage.rs",
      env: "CELLD_INTERNAL_STORAGE_OBSERVERS",
      source: "tests/p0/runtime/engine_observers/storage.rs",
      symbols: ["sql_limit_for_test", "sql_statement_cache_stats", "due_alarm"],
    },
  ];

  for (const observer of observers) {
    const publicSource = contents.get(observer.path) ?? "";
    const privateSource = Deno.readTextFileSync(`${repository}/${observer.source}`);
    const marker = `include!(env!("${observer.env}"));`;
    if (!publicSource.includes(marker)) {
      failures.push(`${observer.path}: private observer include lost ${observer.env}`);
    }
    for (const symbol of observer.symbols) {
      const definition = new RegExp(`\\bfn\\s+${symbol}\\b`);
      if (definition.test(publicSource)) {
        failures.push(`${observer.path}: private observer leaked into the public tree: ${symbol}`);
      }
      if (!definition.test(privateSource)) {
        failures.push(`${observer.source}: private observer definition lost: ${symbol}`);
      }
    }
    sites.push({
      category: "private observers",
      path: observer.path,
      line: lineOf(publicSource, publicSource.indexOf(marker)),
      status: "replaced",
      reason:
        "the private corpus supplies assertion-only engine probes through a cfg-gated include",
      source: marker,
    });
  }
}

function auditFilesystemBoundary(): void {
  const bypasses = [
    /\b(?:std|tokio)::fs\b/g,
    /\.(?:is_file|is_dir|exists)\s*\(/g,
  ];
  for (const [path, contentsForPath] of contents) {
    if (
      !path.startsWith("celld/crates/celld/") &&
      !path.startsWith("celld/crates/ltx/src/")
    ) {
      continue;
    }
    // Production precedes each unit-test module in these crates. Clippy also
    // checks the compiled non-test target, so this syntax audit and the
    // semantic compiler lint fail closed through different mechanisms.
    const source = contentsForPath.split("\n#[cfg(test)]", 1)[0];
    const cleaned = stripComments(source);
    for (const pattern of bypasses) {
      for (const match of cleaned.matchAll(pattern)) {
        if (
          path === "celld/crates/celld/runtime.rs" &&
          cleaned.slice(Math.max(0, (match.index ?? 0) - 180), match.index).includes(
            "CELLD_TEST_CELL_STARTUP_BARRIER",
          )
        ) {
          sites.push({
            category: "filesystem",
            path,
            line: lineOf(cleaned, match.index ?? 0),
            status: "outside-with-reason",
            reason: "the debug-only V8 startup barrier is a process harness, not node storage",
            source: match[0],
          });
          continue;
        }
        const route = filesystemRoutes.find((candidate) => candidate.matches(path));
        if (route) {
          sites.push({
            category: "filesystem",
            path,
            line: lineOf(cleaned, match.index ?? 0),
            status: route.status,
            reason: route.reason,
            source: match[0],
          });
          continue;
        }
        failures.push(
          `${path}:${lineOf(cleaned, match.index ?? 0)} direct filesystem bypass: ${match[0]}`,
        );
      }
    }
  }

  // Keep a positive inventory for the reviewed node-storage consumers. The
  // raw-call rejection above scans every production source file, including a
  // newly added module that is not present in this reporting list.
  for (const path of filesystemConsumers) {
    const source = (contents.get(path) ?? "").split("\n#[cfg(test)]", 1)[0];
    const cleaned = stripComments(source);
    for (
      const match of cleaned.matchAll(
        /\b(?:asyncrt::fs\s*\(\)|(?:self|db|host|filesystem|ltx_host)\.(?:read|read_dir|metadata|create|open|write|sync_all|rename|remove_file|remove_dir_all|create_dir_all)\s*\(|file\.(?:write_all|read_exact_at|sync_all)\s*\()/g,
      )
    ) {
      sites.push({
        category: "filesystem",
        path,
        line: lineOf(cleaned, match.index ?? 0),
        status: "migrated",
        reason: "the node-storage operation uses the injected whole-node filesystem",
        source: match[0].trim(),
      });
    }
  }

  const hostPath = "celld/crates/ltx/src/host.rs";
  const host = contents.get(hostPath) ?? "";
  const interfaces = [
    {
      traitMarker: "pub trait FileSystem",
      implementationMarker: "impl FileSystem for DirectFileSystem",
      methods: [
        "read",
        "read_dir",
        "metadata",
        "create",
        "open",
        "write",
        "sync_all",
        "rename",
        "remove_file",
        "remove_dir_all",
        "create_dir_all",
      ],
    },
    {
      traitMarker: "pub trait HostFileIo",
      implementationMarker: "impl HostFileIo for DirectFile",
      methods: ["write_all", "read_exact_at", "sync_all"],
    },
  ];
  for (const inventory of interfaces) {
    const traitMethods = methodsInBlock(host, inventory.traitMarker, hostPath);
    const implementationMethods = methodsInBlock(
      host,
      inventory.implementationMarker,
      hostPath,
    );
    assertExactMethods(hostPath, inventory.traitMarker, traitMethods, inventory.methods);
    assertExactMethods(
      hostPath,
      inventory.implementationMarker,
      implementationMethods,
      inventory.methods,
    );
    for (const method of traitMethods) {
      sites.push({
        category: "filesystem surface",
        path: hostPath,
        line: lineOf(host, method.index),
        status: "migrated",
        reason: "LtxHost and the celld domain share the exact frozen S5b operation surface",
        source: `fn ${method.name}(`,
      });
    }
  }
}

function auditFilesystemClippyGate(): void {
  for (const method of requiredFilesystemClippyMethods) {
    const marker = `{ path = "${method}",`;
    const index = clippyConfiguration.indexOf(marker);
    if (index < 0) {
      failures.push(`celld/clippy.toml: filesystem method is not denied: ${method}`);
      continue;
    }
    sites.push({
      category: "filesystem compiler gate",
      path: "celld/clippy.toml",
      line: lineOf(clippyConfiguration, index),
      status: "migrated",
      reason: "Clippy rejects an imported or aliased direct filesystem method",
      source: method,
    });
  }
}

function methodsInBlock(
  source: string,
  marker: string,
  path: string,
): Array<{ name: string; index: number }> {
  const markerIndex = source.indexOf(marker);
  if (markerIndex < 0) {
    failures.push(`${path}: filesystem inventory lost ${marker}`);
    return [];
  }
  const open = source.indexOf("{", markerIndex + marker.length);
  if (open < 0) {
    failures.push(`${path}: filesystem inventory has no body for ${marker}`);
    return [];
  }
  let depth = 0;
  let close = -1;
  for (let index = open; index < source.length; index++) {
    if (source[index] === "{") depth++;
    else if (source[index] === "}") {
      depth--;
      if (depth === 0) {
        close = index;
        break;
      }
    }
  }
  if (close < 0) {
    failures.push(`${path}: filesystem inventory has an unclosed body for ${marker}`);
    return [];
  }
  const body = source.slice(open + 1, close);
  return [...body.matchAll(/\bfn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(/g)].map((match) => ({
    name: match[1],
    index: open + 1 + (match.index ?? 0),
  }));
}

function assertExactMethods(
  path: string,
  marker: string,
  actual: Array<{ name: string; index: number }>,
  expected: string[],
): void {
  const actualNames = actual.map((method) => method.name).sort();
  const expectedNames = [...expected].sort();
  if (JSON.stringify(actualNames) !== JSON.stringify(expectedNames)) {
    failures.push(
      `${path}: ${marker} methods changed: expected ${expectedNames.join(", ")}; found ${
        actualNames.join(", ")
      }`,
    );
  }
}

function auditProcessGlobals(): void {
  const globalPattern =
    /\bstatic\s+[A-Z][A-Z0-9_]*\s*:\s*[^;=]*(?:OnceLock|Atomic[A-Za-z0-9_]*|Mutex)[^;=]*=/gs;
  for (const [path, source] of contents) {
    const cleaned = stripComments(source);
    const matches = [
      ...cleaned.matchAll(globalPattern),
      ...cleaned.matchAll(/\bthread_local!\s*\{/g),
    ];
    for (const match of matches) {
      const route = classifyGlobal(path);
      if (!route) {
        failures.push(`${path}:${lineOf(cleaned, match.index ?? 0)} unclassified process global`);
        continue;
      }
      sites.push({
        category: "process globals",
        path,
        line: lineOf(cleaned, match.index ?? 0),
        status: route.status,
        reason: route.reason,
        source: match[0].replace(/\s+/g, " ").slice(0, 100),
      });
    }
  }
}

function classifyGlobal(
  path: string,
): Omit<Site, "category" | "path" | "line" | "source"> | undefined {
  if (path === "celld/crates/celld/asyncrt.rs") {
    return {
      status: "replaced",
      reason:
        "the production set-once domain and scoped task context select per-incarnation state in the World",
    };
  }
  if (path === "celld/crates/celld/wake.rs") {
    return {
      status: "outside-with-reason",
      reason: "the value is immutable startup configuration shared by all incarnations",
    };
  }
  const route = rawRoutes.find((candidate) => candidate.matches(path));
  return route && { status: route.status, reason: route.reason };
}

function auditSqliteCallbacks(): void {
  for (const [path, source] of contents) {
    const cleaned = stripComments(source);
    for (const match of cleaned.matchAll(/\bx(?:Randomness|Sleep|CurrentTime(?:Int64)?)\b/g)) {
      if (path !== "celld/crates/celld/fault.rs") {
        failures.push(
          `${path}:${lineOf(cleaned, match.index ?? 0)} unclassified SQLite callback ${match[0]}`,
        );
        continue;
      }
      sites.push({
        category: "SQLite callbacks",
        path,
        line: lineOf(cleaned, match.index ?? 0),
        status: "outside-with-reason",
        reason: "S0 keeps the default VFS; the domain-backed callback shim is an S1 change",
        source: match[0],
      });
    }
  }
}

function auditExtractedGlobals(): void {
  const allSource = [...contents.values()].join("\n");
  for (const removed of removedGlobals) {
    if (allSource.includes(removed)) failures.push(`removed process global returned: ${removed}`);
  }
  for (const required of requiredServiceState) {
    if (!allSource.includes(required)) {
      failures.push(`HostServices extraction is missing: ${required}`);
    }
  }
  for (const required of requiredServiceState) {
    sites.push({
      category: "process globals",
      path: required.includes("WebSocket") || required.includes("next_id")
        ? "celld/crates/celld/js/websocket.rs"
        : "celld/crates/celld/host_services.rs",
      line: 0,
      status: "migrated",
      reason: "the former process global is owned by one HostServices instance per domain",
      source: required,
    });
  }
}

function auditPrioritySelects(): void {
  const expected = new Map<string, number>([
    ["celld/crates/celld/main.rs", 2],
    ["celld/crates/celld/ltx_repl.rs", 3],
    ["celld/crates/celld/dead_node_gc.rs", 1],
  ]);
  for (const [path, count] of expected) {
    const source = stripComments(contents.get(path) ?? "");
    const actual = [...source.matchAll(/\b(?:(?:crate|celld)::)?asyncrt::select!\s*/g)].length;
    if (actual !== count) {
      failures.push(`${path}: expected ${count} declared-priority selects, found ${actual}`);
    }
  }
  const production = stripComments(contents.get("celld/crates/celld/actor/production.rs") ?? "");
  const actorSelects = [...production.matchAll(/\btokio::select!\s*/g)].length;
  if (actorSelects !== 1) {
    failures.push(`actor production selector inventory changed: expected 1, found ${actorSelects}`);
  }
}

async function rustFiles(): Promise<string[]> {
  const result: string[] = [];
  for (const root of rustRoots) await walk(root, result);
  return result.sort();
}

async function walk(relative: string, result: string[]): Promise<void> {
  for await (const entry of Deno.readDir(`${repository}/${relative}`)) {
    const path = `${relative}/${entry.name}`;
    if (entry.isDirectory) await walk(path, result);
    else if (entry.isFile && entry.name.endsWith(".rs")) result.push(path);
  }
}

function lineOf(source: string, index: number): number {
  return source.slice(0, index).split("\n").length;
}

function stripComments(source: string): string {
  let block = false;
  return source.split("\n").map((line) => {
    let output = "";
    for (let index = 0; index < line.length; index++) {
      if (block) {
        if (line[index] === "*" && line[index + 1] === "/") {
          block = false;
          index++;
        }
        continue;
      }
      if (line[index] === "/" && line[index + 1] === "*") {
        block = true;
        index++;
        continue;
      }
      if (line[index] === "/" && line[index + 1] === "/") break;
      output += line[index];
    }
    return output;
  }).join("\n");
}
