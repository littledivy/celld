import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";

Deno.test("release lab accepts only numeric boolean settings", async () => {
  const fleet = fileURLToPath(new URL("./fleet.sh", import.meta.url));
  for (
    const name of [
      "LAB_OTEL",
      "LAB_LTX_COMPACTION",
      "LAB_SSH_VIA_OVERLAY",
      "LAB_VULTR_REAPER_ARMED",
    ]
  ) {
    const state = await Deno.makeTempDir({ prefix: "celld-lab-flags-" });
    const config = `${state}/config.env`;
    try {
      await Deno.writeTextFile(
        config,
        [
          "LAB_PREFIX=flag-test",
          "LAB_BUCKET=flag-test",
          "LAB_R2_ACCOUNT_ID=account",
          "LAB_PROVIDER=exe",
          "LAB_NODE_COUNT=1",
          "LAB_LOADED_NODE_COUNT=1",
          "LAB_VM_CPU=1",
          "LAB_VM_MEMORY=2GB",
          "LAB_VM_DISK=10GB",
          "LAB_VM_IMAGE=default",
          `${name}=on`,
          "",
        ].join("\n"),
      );
      const result = await new Deno.Command(fleet, {
        args: ["status"],
        env: { LAB_STATE_DIR: state, LAB_CONFIG: config },
        stdout: "piped",
        stderr: "piped",
      }).output();
      assert.equal(result.code, 2, `${name}=on was accepted`);
      assert.match(
        new TextDecoder().decode(result.stderr),
        new RegExp(`${name} must be 0 or 1`),
      );
    } finally {
      await Deno.remove(state, { recursive: true });
    }
  }
});

Deno.test("celld lab stages remote builder artifacts without Docker", async () => {
  const state = await Deno.makeTempDir({ prefix: "celld-prebuilt-" });
  const script = fileURLToPath(
    new URL("./fast-binary-candidate.sh", import.meta.url),
  );
  const repo = fileURLToPath(new URL("../../", import.meta.url));
  const candidate = new TextDecoder().decode(
    (await new Deno.Command("git", {
      args: ["rev-parse", "HEAD"],
      cwd: repo,
      stdout: "piped",
    }).output()).stdout,
  ).trim();
  const fakeFile = `${state}/file`;
  const path = `${state}:${Deno.env.get("PATH")!}`;

  try {
    const incomplete = await new Deno.Command(script, {
      args: ["--build-only", "--from-binaries"],
      cwd: repo,
      env: { LAB_STATE_DIR: state },
      stdout: "piped",
      stderr: "piped",
    }).output();
    assert.equal(incomplete.code, 2);
    assert.match(
      new TextDecoder().decode(incomplete.stderr),
      /usage: \.\/fast-binary-candidate\.sh/,
    );

    await Deno.writeTextFile(
      fakeFile,
      "#!/bin/sh\nprintf '%s\\n' 'Mach-O 64-bit executable arm64'\n",
    );
    await Deno.chmod(fakeFile, 0o700);
    const wrongFormat = await new Deno.Command(script, {
      args: ["--build-only", "--from-binaries", Deno.execPath()],
      cwd: repo,
      env: { LAB_STATE_DIR: state, PATH: path },
      stdout: "piped",
      stderr: "piped",
    }).output();
    assert.equal(wrongFormat.code, 2);
    assert.match(
      new TextDecoder().decode(wrongFormat.stderr),
      /requires Linux x86_64 executables/,
    );

    await Deno.writeTextFile(
      fakeFile,
      "#!/bin/sh\nprintf '%s\\n' 'ELF 64-bit LSB executable, x86-64'\n",
    );

    const result = await new Deno.Command(script, {
      args: ["--build-only", "--from-binaries", Deno.execPath(), "HEAD"],
      cwd: repo,
      env: { LAB_STATE_DIR: state, PATH: path },
      stdout: "piped",
      stderr: "piped",
    }).output();
    assert.equal(result.code, 0, new TextDecoder().decode(result.stderr));

    const artifactDir = `${state}/celld-binary-artifacts/${candidate}`;
    const inventory = JSON.parse(
      await Deno.readTextFile(`${artifactDir}/inventory.json`),
    );
    assert.deepEqual(
      {
        schema: inventory.schema,
        mode: inventory.mode,
        candidate_commit: inventory.candidate_commit,
        target: inventory.target,
        image: inventory.image,
      },
      {
        schema: 1,
        mode: "celld-prebuilt-fast-loop",
        candidate_commit: candidate,
        target: "x86_64-unknown-linux-gnu",
        image: null,
      },
    );
    assert.match(inventory.celld.binary_sha256, /^[0-9a-f]{64}$/);
    for (const name of ["celld"]) {
      const info = await Deno.stat(`${artifactDir}/${name}`);
      assert.ok(info.isFile);
      assert.ok((info.mode! & 0o111) !== 0);
    }
  } finally {
    await Deno.remove(state, { recursive: true });
  }
});

Deno.test("release lab bounds every readiness diagnosis by the remaining deadline", async () => {
  const fleet = await Deno.readTextFile(
    new URL("./fleet.sh", import.meta.url),
  );
  assert.match(fleet, /remaining=\$\(\(deadline - SECONDS\)\)/);
  assert.match(
    fleet,
    /CELLD_DIAGNOSE_TIMEOUT_S=\$attempt_timeout diagnose/,
  );
  assert.match(
    fleet,
    /\/usr\/bin\/timeout --signal=TERM --kill-after=5s "\$\{timeout_s\}s"[\s\\]+\/usr\/local\/bin\/celld diagnose/,
  );
});

Deno.test("release lab requires stable cold readiness and one mutating controller", async () => {
  const fleet = await Deno.readTextFile(
    new URL("./fleet.sh", import.meta.url),
  );
  assert.match(
    fleet,
    /FLEET_OPERATION_LOCK="\$STATE\/fleet-operation-\$LAB_PREFIX\.lock"/,
  );
  assert.match(fleet, /command -v flock[\s\S]*command -v shlock/);
  assert.match(
    fleet,
    /restart-loaded \| reload-loaded \| kill-loaded[\s\S]*acquire_fleet_operation_lock "\$command"/,
  );
  assert.match(
    fleet,
    /wait_backlog_drained\(\)[\s\S]*ready_samples >= 2/,
  );
  assert.match(fleet, /restoring=\[1-9\]/);
});

Deno.test("release lab gives staged binaries an explicit serial restart path", async () => {
  const fleet = await Deno.readTextFile(
    new URL("./fleet.sh", import.meta.url),
  );
  assert.match(fleet, /restart-loaded\s+restart loaded nodes serially and wait ready/);
  assert.match(
    fleet,
    /restart_loaded\(\) \{[\s\S]*for node in "\$\{LOADED_NODES\[@\]\}"; do[\s\S]*systemctl restart celld[\s\S]*wait_ready 180 "\$\{#LOADED_NODES\[@\]\}"/,
  );
  assert.match(fleet, /restart-loaded\) restart_loaded ;;/);
});

Deno.test("release lab reloads stable logical nodes without ownership handoff", async () => {
  const fleet = await Deno.readTextFile(
    new URL("./fleet.sh", import.meta.url),
  );
  assert.match(fleet, /"CELLD_NODE=\$node"/);
  assert.match(
    fleet,
    /reload-loaded \[--from NODE \| --only NODE\][\s\S]*reload logical nodes without ownership handoff/,
  );
  assert.match(
    fleet,
    /reload_loaded\(\) \{[\s\S]*output=\$\(diagnose 2>&1\)[\s\S]*shutdown\?handoff=preserve[\s\S]*wait_reloaded_node/,
  );
  assert.match(
    fleet,
    /wait_reloaded_node\(\)[\s\S]*node_state_load "\$node"[\s\S]*ready_samples >= 2[\s\S]*diagnose 2>&1[\s\S]*restoring <= restore_ceiling/,
  );
  assert.match(
    fleet,
    /wait_mix_healthy\(\)[\s\S]*jq -Rsrc[\s\S]*\.\[-3:\][\s\S]*logical_failed == 0[\s\S]*attempts_failed == 0/,
  );
  assert.match(
    fleet,
    /wait_reloaded_node "\$node" "\$restore_ceiling" 180[\s\S]*wait_mix_healthy "\$step_started_us" 120/,
  );
  assert.doesNotMatch(fleet, /resident >= resident_floor/);
  assert.match(
    fleet,
    /node_state_load\(\)[\s\S]*\.shedding == null[\s\S]*\.occupied, \.restoring/,
  );
  assert.match(
    fleet,
    /usage: \.\/fleet\.sh reload-loaded \[--from NODE \| --only NODE\]/,
  );
  assert.match(fleet, /resuming reload at \$node/);
  assert.match(fleet, /\[\[ -n "\$only_node" && "\$node" != "\$only_node" \]\]/);
  assert.match(fleet, /reload-loaded\) reload_loaded "\$@" ;;/);
});

Deno.test("release lab faults loaded processes serially and waits for new authority", async () => {
  const fleet = await Deno.readTextFile(
    new URL("./fleet.sh", import.meta.url),
  );
  assert.match(fleet, /kill-loaded\s+SIGKILL loaded nodes serially and wait ready/);
  assert.match(
    fleet,
    /kill_loaded\(\) \{[\s\S]*for node in "\$\{LOADED_NODES\[@\]\}"; do[\s\S]*systemctl kill --kill-who=main --signal=SIGKILL celld[\s\S]*"\$new" != "\$old"[\s\S]*wait_ready 180 "\$\{#LOADED_NODES\[@\]\}"/,
  );
  assert.match(fleet, /kill-loaded\) kill_loaded ;;/);
});

Deno.test("release lab restores the OS resolver before enabling it", async () => {
  const fleet = await Deno.readTextFile(
    new URL("./fleet.sh", import.meta.url),
  );
  const fallback = fleet.indexOf("FallbackDNS=%s");
  const unmask = fleet.indexOf("systemctl unmask systemd-resolved");
  const enable = fleet.indexOf("systemctl enable --now systemd-resolved");
  const restart = fleet.indexOf("systemctl restart systemd-resolved");
  assert.notEqual(fallback, -1, "setup must retain a public DNS upstream");
  assert.notEqual(unmask, -1, "setup must handle provider images that mask resolved");
  assert.ok(fallback < unmask, "the DNS fallback must exist before resolved starts");
  assert.ok(unmask < enable, "resolved must be unmasked before it is enabled");
  assert.ok(enable < restart, "idempotent setup must reload resolver configuration");
});

Deno.test("paid release lab validates frozen intent and current R2 bucket credentials", async () => {
  const state = await Deno.makeTempDir({ prefix: "celld-paid-preregister-" });
  const candidate = "a".repeat(40);
  const config = `${state}/config.env`;
  const preregistration = {
    schema: 2,
    status: "paid-10k-proof-preregistered",
    candidate_commit: candidate,
    fleet: {
      provider: "digitalocean",
      region: "nyc3",
      size: "s-4vcpu-8gb",
      image: "ubuntu-24-04-x64",
      loaded_nodes: 10,
      spare_nodes: 1,
    },
    storage: {
      bucket: "fresh-release-bucket",
      endpoint: "https://account.r2.cloudflarestorage.com",
      clean_start_required: true,
    },
    runtime: {
      retained_heap_bytes_per_room: 102400,
      max_resident_cells_per_node: 1250,
      max_rss_mb_per_node: 6400,
    },
    workload: { room_steps: [1000, 2500, 5000, 7500, 10000] },
    healthy_step_gates: {
      driver_errors: 0,
      lost_acknowledged_messages: 0,
    },
  };
  const fleet = fileURLToPath(
    new URL("./fleet.sh", import.meta.url),
  );
  const run = (...args: string[]) =>
    new Deno.Command(fleet, {
      args,
      env: {
        LAB_STATE_DIR: state,
        LAB_CONFIG: config,
        PATH: `${state}:${Deno.env.get("PATH")}`,
      },
      stdout: "piped",
      stderr: "piped",
    }).output();

  try {
    await Deno.writeTextFile(
      config,
      [
        "LAB_PREFIX=paid-proof",
        "LAB_BUCKET=fresh-release-bucket",
        "LAB_R2_ACCOUNT_ID=account",
        "LAB_R2_REGION=auto",
        "LAB_PROVIDER=digitalocean",
        "LAB_NODE_COUNT=11",
        "LAB_LOADED_NODE_COUNT=10",
        "LAB_DO_REGION=nyc3",
        "LAB_DO_SIZE=s-4vcpu-8gb",
        "LAB_DO_IMAGE=ubuntu-24-04-x64",
        "LAB_VM_CPU=1",
        "LAB_VM_MEMORY=8GB",
        "LAB_VM_DISK=160GB",
        "LAB_VM_IMAGE=default",
        "LAB_HEAP_KB=100",
        "LAB_ACTIVATIONS=16",
        "LAB_MAX_RESIDENT_CELLS=1250",
        "LAB_MAX_RSS_MB=6400",
        "",
      ].join("\n"),
    );
    await Deno.writeTextFile(
      `${state}/preregister.json`,
      JSON.stringify(preregistration),
    );
    await Deno.mkdir(`${state}/artifacts/${candidate}`, { recursive: true });
    await Deno.writeTextFile(
      `${state}/artifacts/${candidate}/inventory.json`,
      JSON.stringify({ candidate_commit: candidate }),
    );

    const accepted = await run("preregister-check");
    assert.equal(
      accepted.code,
      0,
      new TextDecoder().decode(accepted.stderr),
    );
    assert.match(
      new TextDecoder().decode(accepted.stdout),
      /provider=digitalocean loaded=10 spare=1/,
    );

    preregistration.runtime.max_rss_mb_per_node = 6300;
    await Deno.writeTextFile(
      `${state}/preregister.json`,
      JSON.stringify(preregistration),
    );
    const wrongRssLimit = await run("preregister-check");
    assert.notEqual(wrongRssLimit.code, 0);
    assert.match(
      new TextDecoder().decode(wrongRssLimit.stderr),
      /preregistration does not match configured runtime/,
    );
    preregistration.runtime.max_rss_mb_per_node = 6400;

    preregistration.fleet.loaded_nodes = 9;
    await Deno.writeTextFile(
      `${state}/preregister.json`,
      JSON.stringify(preregistration),
    );
    const rejected = await run("provision");
    assert.notEqual(rejected.code, 0);
    assert.match(
      new TextDecoder().decode(rejected.stderr),
      /preregistration does not match configured fleet/,
    );
    await assert.rejects(
      () => Deno.stat(`${state}/storage-preflight.json`),
      Deno.errors.NotFound,
    );
    await assert.rejects(
      () => Deno.stat(`${state}/provider-quote-paid-proof.json`),
      Deno.errors.NotFound,
    );

    await Deno.writeTextFile(
      `${state}/r2-credentials.env`,
      [
        "AWS_ACCESS_KEY_ID=test-access-key",
        "AWS_SECRET_ACCESS_KEY=test-secret-key",
        "AWS_SESSION_TOKEN=test-session",
        "AWS_REGION=auto",
        "AWS_EC2_METADATA_DISABLED=true",
        "S3_ENDPOINT=https://account.r2.cloudflarestorage.com",
        "CELLD_BUCKET=fresh-release-bucket",
        "",
      ].join("\n"),
    );
    await Deno.writeTextFile(`${state}/aws`, "#!/bin/sh\nprintf '0\\n'\n");
    await Deno.chmod(`${state}/aws`, 0o700);
    const currentBucketName = await run("storage-check", "--require-empty");
    assert.equal(
      currentBucketName.code,
      0,
      new TextDecoder().decode(currentBucketName.stderr),
    );
    assert.match(
      new TextDecoder().decode(currentBucketName.stdout),
      /bucket=fresh-release-bucket empty=true/,
    );
  } finally {
    await Deno.remove(state, { recursive: true });
  }
});

Deno.test("Vultr preflight quotes the staircase and reaps only exact expired leases", async () => {
  const state = await Deno.makeTempDir({ prefix: "celld-vultr-provider-" });
  const config = `${state}/config.env`;
  const fleet = fileURLToPath(
    new URL("./fleet.sh", import.meta.url),
  );
  const reaper = fileURLToPath(
    new URL("./reap-vultr.sh", import.meta.url),
  );
  const deleted: string[] = [];
  const revokedKeys: string[] = [];
  const removedAllowlist: Record<string, unknown>[] = [];
  const addedAllowlist: Record<string, unknown>[] = [];
  const created: Record<string, unknown>[] = [];
  const apiKeys: Record<string, unknown>[] = [];
  let ipWhitelist: Record<string, unknown>[] = [];
  let instances: Record<string, unknown>[] = [];
  const server = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen: () => {} },
    async (request) => {
      const url = new URL(request.url);
      const json = (value: unknown) => Response.json(value);
      if (request.method === "DELETE" && url.pathname.startsWith("/v2/instances/")) {
        const id = url.pathname.split("/").at(-1)!;
        deleted.push(id);
        instances = instances.filter((instance) => instance.id !== id);
        return new Response(null, { status: 204 });
      }
      if (request.method === "DELETE" && url.pathname.startsWith("/v2/apikeys/")) {
        revokedKeys.push(url.pathname.split("/").at(-1)!);
        return new Response(null, { status: 204 });
      }
      if (
        request.method === "DELETE" &&
        url.pathname === "/v2/users/user-1/ip-whitelist"
      ) {
        const body = await request.json() as Record<string, unknown>;
        removedAllowlist.push(body);
        ipWhitelist = ipWhitelist.filter((entry) =>
          entry.subnet !== body.subnet ||
          entry.subnet_size !== body.subnet_size
        );
        return new Response(null, { status: 204 });
      }
      if (
        request.method === "POST" &&
        url.pathname === "/v2/users/user-1/ip-whitelist"
      ) {
        const body = await request.json() as Record<string, unknown>;
        addedAllowlist.push(body);
        ipWhitelist.push(body);
        return json({ ip_whitelist: body });
      }
      if (request.method === "POST" && url.pathname === "/v2/apikeys") {
        const body = await request.json() as Record<string, unknown>;
        const apiKey = {
          id: "reaper-key",
          name: body.name,
          date_expire: body.date_expire,
        };
        apiKeys.push(apiKey);
        return json({ api_key: { ...apiKey, api_key: "dedicated-token" } });
      }
      if (request.method === "POST" && url.pathname === "/v2/instances") {
        const body = await request.json() as Record<string, unknown>;
        created.push(body);
        const instance: Record<string, unknown> = {
          id: `instance-${created.length}`,
          label: body.label,
          main_ip: `192.0.2.${created.length}`,
          internal_ip: `10.0.0.${created.length}`,
          status: "active",
          server_status: "ok",
          power_status: "running",
          region: body.region,
          plan: body.plan,
          os_id: body.os_id,
          tags: body.tags,
        };
        instances.push(instance);
        return json({ instance });
      }
      if (request.method === "PATCH" && url.pathname.startsWith("/v2/instances/")) {
        const id = url.pathname.split("/").at(-1)!;
        const body = await request.json() as { tags: string[] };
        const instance = instances.find((candidate) => candidate.id === id);
        assert(instance);
        instance.tags = body.tags;
        return json({ instance });
      }
      if (
        request.method === "GET" &&
        url.pathname.startsWith("/v2/apikeys/")
      ) {
        const id = url.pathname.split("/").at(-1)!;
        const apiKey = apiKeys.find((candidate) => candidate.id === id);
        return apiKey ? json({ api_key: apiKey }) : new Response("not found", { status: 404 });
      }
      switch (url.pathname) {
        case "/v2/account":
          return json({ account: { email: "lab@example.com" } });
        case "/v2/plans":
          return json({
            plans: [
              {
                id: "vc2-4c-8gb",
                vcpu_count: 4,
                ram: 8192,
                disk: 160,
                bandwidth: 4096,
                monthly_cost: 40,
                hourly_cost: 0.055,
                locations: ["ewr"],
                deploy_ondemand: true,
                location_cost: {},
              },
              {
                id: "vc2-1c-1gb",
                vcpu_count: 1,
                ram: 1024,
                disk: 25,
                bandwidth: 1024,
                monthly_cost: 5,
                hourly_cost: 0.007,
                locations: ["ewr"],
                deploy_ondemand: true,
                location_cost: {},
              },
            ],
          });
        case "/v2/regions":
          return json({ regions: [{ id: "ewr" }] });
        case "/v2/regions/ewr/availability":
          return json({
            available_plans: ["vc2-4c-8gb", "vc2-1c-1gb"],
          });
        case "/v2/os":
          return json({
            os: [{
              id: 2284,
              name: "Ubuntu 24.04 LTS x64",
              arch: "x64",
              family: "ubuntu",
            }],
          });
        case "/v2/ssh-keys":
          return json({ ssh_keys: [{ id: "key-1", name: "release-lab" }] });
        case "/v2/instances":
          return json({
            instances,
            meta: { total: instances.length },
          });
        case "/v2/apikeys":
          return json({
            api_keys: apiKeys,
            meta: { total: apiKeys.length },
          });
        case "/v2/users":
          return json({
            users: [{ id: "user-1" }, { id: "user-2" }],
            meta: { total: 2 },
          });
        case "/v2/users/user-1/apikeys":
          return json({
            api_keys: apiKeys,
            meta: { total: apiKeys.length },
          });
        case "/v2/users/user-2/apikeys":
          return json({ api_keys: [], meta: { total: 0 } });
        case "/v2/users/user-1/ip-whitelist":
          return json({
            ip_whitelist: ipWhitelist,
            meta: { total: ipWhitelist.length },
          });
        default:
          return new Response("not found", { status: 404 });
      }
    },
  );
  const apiBase = `http://127.0.0.1:${(server.addr as Deno.NetAddr).port}/v2`;
  const run = (command: string, args: string[], env: Record<string, string>) =>
    new Deno.Command(command, {
      args,
      env: {
        PATH: `${state}:${Deno.env.get("PATH")!}`,
        LAB_VULTR_API_BASE_URL: apiBase,
        ...env,
      },
      stdout: "piped",
      stderr: "piped",
    }).output();

  try {
    await Deno.writeTextFile(
      config,
      [
        "LAB_PREFIX=celld-lab-20260730",
        "LAB_BUCKET=fresh-release-bucket",
        "LAB_R2_ACCOUNT_ID=account",
        "LAB_PROVIDER=vultr",
        "LAB_NODE_COUNT=11",
        "LAB_LOADED_NODE_COUNT=10",
        "LAB_VULTR_REGION=ewr",
        "LAB_VULTR_PLAN=vc2-4c-8gb",
        "LAB_VULTR_OS_ID=2284",
        "LAB_VULTR_SSH_KEY=key-1",
        "LAB_VULTR_REAPER_PREFIX=ry-celld-reaper-test",
        "LAB_VULTR_REAPER_ARMED=1",
        "LAB_VM_CPU=1",
        "LAB_VM_MEMORY=8GB",
        "LAB_VM_DISK=160GB",
        "LAB_VM_IMAGE=default",
        "",
      ].join("\n"),
    );
    await Deno.writeTextFile(
      `${state}/vultr.env`,
      "VULTR_API_KEY=test-token\n",
    );
    await Deno.chmod(`${state}/vultr.env`, 0o600);

    const preflight = await run(fleet, ["provider-check", "4"], {
      LAB_STATE_DIR: state,
      LAB_CONFIG: config,
    });
    assert.equal(
      preflight.code,
      0,
      new TextDecoder().decode(preflight.stderr),
    );
    assert.match(
      new TextDecoder().decode(preflight.stdout),
      /requested=4\/11.*new=4.*requested_monthly_cap_usd=160/,
    );
    const quote = JSON.parse(
      await Deno.readTextFile(`${state}/provider-quote-celld-lab-20260730.json`),
    );
    assert.equal(quote.provider, "vultr");
    assert.equal(quote.lease_hours, 6);
    assert.equal(quote.per_node_monthly_usd, 40);
    assert.equal(quote.requested_hourly_usd, 0.22);
    assert.equal(quote.loaded_monthly_cap_usd, 400);
    assert.equal(quote.fleet_monthly_cap_usd, 440);
    assert.deepEqual(quote.shape, {
      vcpus: 4,
      ram_mb: 8192,
      disk_gb: 160,
      bandwidth_gb: 4096,
    });

    await Deno.writeTextFile(
      `${state}/preregister.json`,
      JSON.stringify({
        schema: 1,
        status: "mock",
        candidate_commit: "b".repeat(40),
        fleet: {
          provider: "vultr",
          loaded_nodes: 10,
          spare_nodes: 1,
        },
        storage: {
          bucket: "fresh-release-bucket",
          endpoint: "https://account.r2.cloudflarestorage.com",
        },
        runtime: { retained_heap_bytes_per_room: 102400 },
      }),
    );
    await Deno.writeTextFile(
      `${state}/r2-credentials.env`,
      [
        "AWS_ACCESS_KEY_ID=test-access-key",
        "AWS_SECRET_ACCESS_KEY=test-secret-key",
        "AWS_SESSION_TOKEN=test-session",
        "AWS_REGION=auto",
        "AWS_EC2_METADATA_DISABLED=true",
        "S3_ENDPOINT=https://account.r2.cloudflarestorage.com",
        "CELLD_BUCKET=fresh-release-bucket",
        "",
      ].join("\n"),
    );
    await Deno.writeTextFile(`${state}/aws`, "#!/bin/sh\nprintf '1\\n'\n");
    await Deno.chmod(`${state}/aws`, 0o700);
    const cleanStorageRequired = await run(fleet, ["provision-step", "1"], {
      LAB_STATE_DIR: state,
      LAB_CONFIG: config,
    });
    assert.notEqual(cleanStorageRequired.code, 0);
    assert.match(
      new TextDecoder().decode(cleanStorageRequired.stderr),
      /is not empty/,
    );
    assert.equal(created.length, 0);

    const provisioned = await run(
      fleet,
      ["provision-step", "1", "--reuse-storage"],
      {
        LAB_STATE_DIR: state,
        LAB_CONFIG: config,
      },
    );
    assert.equal(
      provisioned.code,
      0,
      new TextDecoder().decode(provisioned.stderr),
    );
    assert.match(
      new TextDecoder().decode(provisioned.stderr),
      /development-only and cannot support release evidence/,
    );
    const reusedStorage = JSON.parse(
      await Deno.readTextFile(`${state}/storage-preflight.json`),
    );
    assert.deepEqual(reusedStorage, {
      schema: 1,
      captured_at: reusedStorage.captured_at,
      bucket: "fresh-release-bucket",
      endpoint: "https://account.r2.cloudflarestorage.com",
      empty: false,
      credential_minted_at: "",
      credential_ttl_seconds: "",
      reuse_approved: true,
      evidence_class: "development-only-used-storage",
    });
    assert.equal(created.length, 1);
    assert.deepEqual(created[0].sshkey_id, ["key-1"]);
    assert.deepEqual(
      (created[0].tags as string[]).slice(0, 3),
      [
        "cells-release-lab",
        "celld-lab-20260730",
        "cells-release-lab-auto-reap",
      ],
    );
    assert.match(
      (created[0].tags as string[])[3],
      /^cells-release-lab-expires-\d+$/,
    );
    assert.equal(
      JSON.parse(await Deno.readTextFile(`${state}/fleet-vms-celld-lab-20260730.json`)).length,
      1,
    );

    const remoteEnv = `${state}/remote-reaper.env`;
    const reaperFailureCount = `${state}/reaper-failures`;
    await Deno.writeTextFile(
      `${state}/ssh`,
      `#!/bin/sh
case "$*" in
  *"sudo test -f /etc/cells-release-lab-reaper.env"*)
    test -f ${JSON.stringify(remoteEnv)}
    ;;
  *"sudo install -o root -g root -m 600 /dev/stdin /etc/cells-release-lab-reaper.env"*)
    cat > ${JSON.stringify(remoteEnv)}
    ;;
  *"sudo sed -i"*)
    cat >> ${JSON.stringify(remoteEnv)}
    ;;
  *"cells-release-lab-reaper --dry-run"*)
    if [ "\${SSH_REAPER_FAIL:-0}" = 1 ]; then
      printf 'curl: (22) Unauthorized IP address\\n' >&2
      exit 22
    fi
    failures=0
    if [ -f ${JSON.stringify(reaperFailureCount)} ]; then
      failures=$(cat ${JSON.stringify(reaperFailureCount)})
    fi
    if [ "$failures" -lt "\${SSH_REAPER_FAIL_COUNT:-0}" ]; then
      failures=$((failures + 1))
      printf '%s\\n' "$failures" > ${JSON.stringify(reaperFailureCount)}
      printf 'curl: (22) The requested URL returned error: 401\\n' >&2
      exit 22
    fi
    printf 'enabled\\nactive\\nno expired Vultr release-lab instances\\n'
    ;;
  *"bash -s"*)
    cat >/dev/null
    ;;
esac
`,
    );
    await Deno.chmod(`${state}/ssh`, 0o700);
    await Deno.writeTextFile(`${state}/scp`, "#!/bin/sh\nexit 0\n");
    await Deno.chmod(`${state}/scp`, 0o700);

    const provisionedReaper = await run(fleet, ["provision-reaper"], {
      LAB_STATE_DIR: state,
      LAB_CONFIG: config,
    });
    assert.equal(
      provisionedReaper.code,
      0,
      new TextDecoder().decode(provisionedReaper.stderr),
    );
    assert.equal(apiKeys.length, 1);
    assert.deepEqual(addedAllowlist, [{
      subnet: "192.0.2.2",
      subnet_size: 32,
    }]);
    const reaperApiKey = JSON.parse(
      await Deno.readTextFile(`${state}/reaper-api-key.json`),
    );
    assert.equal(reaperApiKey.owner_user_id, "user-1");
    assert.equal(reaperApiKey.allowlist_subnet, "192.0.2.2");
    assert.equal(reaperApiKey.allowlist_managed, true);
    assert.equal(reaperApiKey.allowlist_created, true);
    assert.match(
      await Deno.readTextFile(remoteEnv),
      /LAB_REAPER_API_OWNER_USER_ID=user-1/,
    );
    assert.match(
      await Deno.readTextFile(remoteEnv),
      /LAB_REAPER_ALLOWLIST_SUBNET=192\.0\.2\.2/,
    );

    const reprovisionedReaper = await run(fleet, ["provision-reaper"], {
      LAB_STATE_DIR: state,
      LAB_CONFIG: config,
      LAB_VULTR_REAPER_API_READY_SECONDS: "5",
      LAB_VULTR_REAPER_API_RETRY_SECONDS: "0",
      SSH_REAPER_FAIL_COUNT: "1",
    });
    assert.equal(
      reprovisionedReaper.code,
      0,
      new TextDecoder().decode(reprovisionedReaper.stderr),
    );
    assert.equal(apiKeys.length, 1);
    assert.equal(addedAllowlist.length, 1);
    assert.match(
      new TextDecoder().decode(reprovisionedReaper.stderr),
      /waiting for Vultr to authorize the dedicated reaper source IP/,
    );

    const failedStatus = await run(fleet, ["reaper-status"], {
      LAB_STATE_DIR: state,
      LAB_CONFIG: config,
      SSH_REAPER_FAIL: "1",
    });
    assert.notEqual(failedStatus.code, 0);
    assert.match(
      new TextDecoder().decode(failedStatus.stderr),
      /Unauthorized IP address/,
    );

    const destroyedFleet = await run(
      fleet,
      ["destroy", "--confirm", "celld-lab-20260730"],
      {
        LAB_STATE_DIR: state,
        LAB_CONFIG: config,
      },
    );
    assert.equal(
      destroyedFleet.code,
      0,
      new TextDecoder().decode(destroyedFleet.stderr),
    );
    assert.deepEqual(deleted, ["instance-1", "instance-2"]);
    assert.deepEqual(revokedKeys, ["reaper-key"]);
    assert.deepEqual(removedAllowlist, [{
      subnet: "192.0.2.2",
      subnet_size: 32,
    }]);
    assert.deepEqual(
      JSON.parse(await Deno.readTextFile(`${state}/fleet-vms-celld-lab-20260730.json`)),
      [],
      "destroy must refresh and verify the authoritative workload inventory",
    );
    assert.equal(
      JSON.parse(await Deno.readTextFile(`${state}/reaper-vm.json`)),
      null,
      "destroy must refresh and verify the authoritative reaper inventory",
    );
    deleted.length = 0;
    revokedKeys.length = 0;
    removedAllowlist.length = 0;

    const now = 2_000_000_000;
    const leaseTags = (runTag: string, expires: number) => [
      "cells-release-lab",
      runTag,
      "cells-release-lab-auto-reap",
      `cells-release-lab-expires-${expires}`,
    ];
    instances = [
      {
        id: "expired",
        label: "celld-lab-20260730-n1",
        tags: leaseTags("celld-lab-20260730", now - 1),
      },
      {
        id: "live",
        label: "celld-lab-20260730-n2",
        tags: leaseTags("celld-lab-20260730", now + 1),
      },
      {
        id: "sentinel",
        label: "celld-reaper-20260730-n1",
        tags: leaseTags("celld-reaper-20260730", now - 1),
      },
      {
        id: "wrong-run",
        label: "somebody-elses-vm",
        tags: leaseTags("celld-lab-20260730", now - 1),
      },
      {
        id: "extra-tag",
        label: "celld-lab-20260730-n3",
        tags: [...leaseTags("celld-lab-20260730", now - 1), "keep"],
      },
    ];
    const reaperEnv = {
      VULTR_API_KEY: "test-token",
      LAB_REAPER_NOW: String(now),
      LAB_REAPER_INSTANCE_ID: "sentinel",
      LAB_REAPER_API_KEY_ID: "reaper-key",
      LAB_REAPER_API_OWNER_USER_ID: "user-1",
      LAB_REAPER_ALLOWLIST_SUBNET: "192.0.2.200",
    };
    ipWhitelist = [{ subnet: "192.0.2.200", subnet_size: 32 }];
    const dryRun = await run(reaper, ["--dry-run"], reaperEnv);
    assert.equal(dryRun.code, 0, new TextDecoder().decode(dryRun.stderr));
    assert.match(
      new TextDecoder().decode(dryRun.stdout),
      /would delete expired instance label=celld-lab-20260730-n1 id=expired/,
    );
    assert.deepEqual(deleted, []);

    const confirmed = await run(reaper, ["--confirm-expired"], reaperEnv);
    assert.equal(
      confirmed.code,
      0,
      new TextDecoder().decode(confirmed.stderr),
    );
    assert.deepEqual(deleted, ["expired", "sentinel"]);
    assert.deepEqual(revokedKeys, []);
    assert.deepEqual(removedAllowlist, [{
      subnet: "192.0.2.200",
      subnet_size: 32,
    }]);
  } finally {
    await server.shutdown();
    await Deno.remove(state, { recursive: true });
  }
});

Deno.test("release lab operations target only incrementally provisioned nodes", async () => {
  const state = await Deno.makeTempDir({ prefix: "celld-incremental-ops-" });
  const config = `${state}/config.env`;
  const fleet = fileURLToPath(
    new URL("./fleet.sh", import.meta.url),
  );
  const sshLog = `${state}/ssh.log`;
  const sshReadyAttempts = `${state}/ssh-ready-attempts`;
  const setupScript = `${state}/setup-script.sh`;

  try {
    await Deno.writeTextFile(
      config,
      [
        "LAB_PREFIX=celld-lab-incremental",
        "LAB_BUCKET=fresh-release-bucket",
        "LAB_R2_ACCOUNT_ID=account",
        "LAB_PROVIDER=vultr",
        "LAB_NODE_COUNT=11",
        "LAB_LOADED_NODE_COUNT=10",
        "LAB_VM_CPU=4",
        "LAB_VM_MEMORY=8GB",
        "LAB_VM_DISK=160GB",
        "LAB_VM_IMAGE=default",
        "",
      ].join("\n"),
    );
    await Deno.writeTextFile(
      `${state}/fleet-vms-celld-lab-incremental.json`,
      JSON.stringify([{
        provider: "vultr",
        vm_name: "celld-lab-incremental-n1",
        vm_id: "instance-1",
        ipv4: "192.0.2.1",
      }]),
    );
    await Deno.writeTextFile(
      `${state}/ssh`,
      `#!/bin/sh
case "$*" in
  *" true")
    attempts=0
    if [ -f ${JSON.stringify(sshReadyAttempts)} ]; then
      attempts=$(cat ${JSON.stringify(sshReadyAttempts)})
    fi
    attempts=$((attempts + 1))
    printf '%s\\n' "$attempts" > ${JSON.stringify(sshReadyAttempts)}
    [ "$attempts" -gt 1 ]
    exit
    ;;
esac
printf '%s\\n' "$*" >> ${JSON.stringify(sshLog)}
case "$*" in
  *"bash -s"*) cat > ${JSON.stringify(setupScript)} ;;
esac
`,
    );
    await Deno.chmod(`${state}/ssh`, 0o700);

    const result = await new Deno.Command(fleet, {
      args: ["setup"],
      env: {
        LAB_STATE_DIR: state,
        LAB_CONFIG: config,
        LAB_SSH_READY_SECONDS: "5",
        LAB_SSH_READY_RETRY_SECONDS: "0",
        PATH: `${state}:${Deno.env.get("PATH")!}`,
      },
      stdout: "piped",
      stderr: "piped",
    }).output();
    assert.equal(result.code, 0, new TextDecoder().decode(result.stderr));
    assert.match(
      new TextDecoder().decode(result.stdout),
      /setting up celld-lab-incremental-n1/,
    );
    const targets = (await Deno.readTextFile(sshLog)).trim().split("\n");
    assert.equal(targets.length, 1);
    assert.match(targets[0], /root@192\.0\.2\.1/);
    assert.doesNotMatch(targets[0], /incremental-n2/);
    assert.equal(await Deno.readTextFile(sshReadyAttempts), "2\n");
    const setup = await Deno.readTextFile(setupScript);
    assert.equal(
      setup.match(/DPkg::Lock::Timeout=300/g)?.length,
      2,
      "setup must wait for both apt locks instead of failing during unattended upgrades",
    );
    assert.match(
      setup,
      /systemctl mask --now apt-daily\.timer apt-daily-upgrade\.timer/,
      "setup must prevent automatic upgrades from restarting celld during a lab run",
    );
    assert.match(
      setup,
      /APT::Periodic::Unattended-Upgrade "0"/,
      "setup must disable periodic unattended upgrades even if a timer is re-enabled",
    );
    assert.match(
      setup,
      /systemctl is-active --quiet apt-daily-upgrade\.service/,
      "setup must wait for already-running automatic upgrades to finish",
    );
    assert.match(
      setup,
      /systemctl enable --now systemd-resolved/,
      "setup must retain a public DNS upstream after reboot",
    );
    assert.match(
      setup,
      /ln -sfn \/run\/systemd\/resolve\/stub-resolv\.conf \/etc\/resolv\.conf/,
      "Tailscale must configure systemd-resolved instead of replacing resolv.conf",
    );
  } finally {
    await Deno.remove(state, { recursive: true });
  }
});

Deno.test("release lab prepares provisioned nodes concurrently", async () => {
  const state = await Deno.makeTempDir({ prefix: "celld-parallel-setup-" });
  const config = `${state}/config.env`;
  const fleet = fileURLToPath(
    new URL("./fleet.sh", import.meta.url),
  );

  try {
    await Deno.writeTextFile(
      config,
      [
        "LAB_PREFIX=celld-lab-parallel",
        "LAB_BUCKET=fresh-release-bucket",
        "LAB_R2_ACCOUNT_ID=account",
        "LAB_PROVIDER=vultr",
        "LAB_NODE_COUNT=2",
        "LAB_LOADED_NODE_COUNT=2",
        "LAB_VM_CPU=4",
        "LAB_VM_MEMORY=8GB",
        "LAB_VM_DISK=160GB",
        "LAB_VM_IMAGE=default",
        "",
      ].join("\n"),
    );
    await Deno.writeTextFile(
      `${state}/fleet-vms-celld-lab-parallel.json`,
      JSON.stringify([
        {
          provider: "vultr",
          vm_name: "celld-lab-parallel-n1",
          vm_id: "instance-1",
          ipv4: "192.0.2.1",
        },
        {
          provider: "vultr",
          vm_name: "celld-lab-parallel-n2",
          vm_id: "instance-2",
          ipv4: "192.0.2.2",
        },
      ]),
    );
    await Deno.writeTextFile(
      `${state}/ssh`,
      `#!/bin/sh
case "$*" in
  *" true") exit 0 ;;
  *"bash -s"*)
    target=$(printf '%s\\n' "$*" | sed -n 's/.*root@\\([^ ]*\\).*/\\1/p')
    cat > ${JSON.stringify(state)}/setup-"$target".sh
    touch ${JSON.stringify(state)}/started-"$target"
    attempts=0
    while [ "$(find ${JSON.stringify(state)} -name 'started-*' | wc -l | tr -d ' ')" -lt 2 ]; do
      attempts=$((attempts + 1))
      [ "$attempts" -lt 100 ] || exit 42
      sleep 0.01
    done
    ;;
esac
`,
    );
    await Deno.chmod(`${state}/ssh`, 0o700);

    const result = await new Deno.Command(fleet, {
      args: ["setup"],
      env: {
        LAB_STATE_DIR: state,
        LAB_CONFIG: config,
        PATH: `${state}:${Deno.env.get("PATH")!}`,
      },
      stdout: "piped",
      stderr: "piped",
    }).output();
    assert.equal(result.code, 0, new TextDecoder().decode(result.stderr));
    const output = new TextDecoder().decode(result.stdout);
    assert.match(output, /setting up celld-lab-parallel-n1/);
    assert.match(output, /setting up celld-lab-parallel-n2/);
    for (const address of ["192.0.2.1", "192.0.2.2"]) {
      const setup = await Deno.readTextFile(`${state}/setup-${address}.sh`);
      assert.equal(setup.match(/DPkg::Lock::Timeout=300/g)?.length, 2);
    }
  } finally {
    await Deno.remove(state, { recursive: true });
  }
});

Deno.test("release lab upload selects the preregistered gated candidate", async () => {
  const state = await Deno.makeTempDir({ prefix: "celld-gated-upload-" });
  const config = `${state}/config.env`;
  const fleet = fileURLToPath(
    new URL("./fleet.sh", import.meta.url),
  );
  const repo = fileURLToPath(new URL("../../", import.meta.url));
  const candidate = new TextDecoder().decode(
    (await new Deno.Command("git", {
      args: ["rev-parse", "HEAD"],
      cwd: repo,
      stdout: "piped",
    }).output()).stdout,
  ).trim();
  const artifactDir = `${state}/artifacts/${candidate}`;

  try {
    await Deno.writeTextFile(
      config,
      [
        "LAB_PREFIX=celld-lab-upload",
        "LAB_BUCKET=fresh-release-bucket",
        "LAB_R2_ACCOUNT_ID=account",
        "LAB_PROVIDER=vultr",
        "LAB_NODE_COUNT=11",
        "LAB_LOADED_NODE_COUNT=10",
        "LAB_VM_CPU=4",
        "LAB_VM_MEMORY=8GB",
        "LAB_VM_DISK=160GB",
        "LAB_VM_IMAGE=default",
        "",
      ].join("\n"),
    );
    await Deno.writeTextFile(
      `${state}/fleet-vms-celld-lab-upload.json`,
      JSON.stringify([{
        provider: "vultr",
        vm_name: "celld-lab-upload-n1",
        vm_id: "instance-1",
        ipv4: "192.0.2.1",
      }]),
    );
    await Deno.writeTextFile(
      `${state}/preregister.json`,
      JSON.stringify({ candidate_commit: candidate }),
    );
    await Deno.mkdir(artifactDir, { recursive: true });
    await Deno.writeTextFile(
      `${artifactDir}/inventory.json`,
      JSON.stringify({
        candidate_commit: candidate,
        celld: { binary_sha256: "celld-hash" },
      }),
    );
    await Deno.writeTextFile(
      `${state}/ssh`,
      [
        "#!/bin/sh",
        'case "$*" in',
        "  *sha256sum*celld*) printf 'celld-hash\\n' ;;",
        // The fixture upload pipes `git archive` into ssh; a mock that
        // exits without draining stdin SIGPIPEs the archive under load.
        "  *tar\\ -xf*) cat >/dev/null ;;",
        "esac",
        "",
      ].join("\n"),
    );
    await Deno.writeTextFile(`${state}/scp`, "#!/bin/sh\nexit 0\n");
    await Deno.chmod(`${state}/ssh`, 0o700);
    await Deno.chmod(`${state}/scp`, 0o700);
    await Deno.writeTextFile(
      `${state}/runtime-image.env`,
      "LAB_RUNTIME_MODE=ungated-fast-loop\n",
    );

    const result = await new Deno.Command(fleet, {
      args: ["upload"],
      env: {
        LAB_STATE_DIR: state,
        LAB_CONFIG: config,
        PATH: `${state}:${Deno.env.get("PATH")!}`,
      },
      stdout: "piped",
      stderr: "piped",
    }).output();
    assert.equal(result.code, 0, new TextDecoder().decode(result.stderr));
    assert.match(
      new TextDecoder().decode(result.stdout),
      new RegExp(`installed gated runtime pair for ${candidate}`),
    );
    const runtimeState = await Deno.readTextFile(
      `${state}/runtime-image.env`,
    );
    assert.match(runtimeState, /LAB_RUNTIME_MODE=gated-binaries/);
    assert.match(runtimeState, new RegExp(candidate));
    assert.doesNotMatch(runtimeState, /ungated-fast-loop/);
  } finally {
    await Deno.remove(state, { recursive: true });
  }
});

Deno.test("release lab stages runtime candidates without stopping live services", async () => {
  const state = await Deno.makeTempDir({ prefix: "celld-runtime-staging-" });
  const config = `${state}/config.env`;
  const fleet = fileURLToPath(
    new URL("./fleet.sh", import.meta.url),
  );
  const commandLog = `${state}/ssh-commands.log`;
  const loadedEnv = `${state}/loaded.env`;
  const spareEnv = `${state}/spare.env`;
  const loadedUnit = `${state}/loaded-celld.service`;
  const spareUnit = `${state}/spare-celld.service`;

  try {
    await Deno.writeTextFile(
      config,
      [
        "LAB_PREFIX=celld-runtime-staging",
        "LAB_BUCKET=release-bucket",
        "LAB_R2_ACCOUNT_ID=account",
        "LAB_PROVIDER=vultr",
        "LAB_NODE_COUNT=2",
        "LAB_LOADED_NODE_COUNT=1",
        "LAB_VM_CPU=4",
        "LAB_VM_MEMORY=8GB",
        "LAB_VM_DISK=160GB",
        "LAB_VM_IMAGE=default",
        "LAB_ALARM_RESIDENT_MS=0",
        "LAB_OTEL=1",
        "LAB_LTX_COMPACTION_CANARY=celld-runtime-staging-n1",
        "",
      ].join("\n"),
    );
    await Deno.writeTextFile(
      `${state}/r2-credentials.env`,
      [
        "AWS_ACCESS_KEY_ID=test-access",
        "AWS_SECRET_ACCESS_KEY=test-secret",
        "AWS_SESSION_TOKEN=test-session",
        "AWS_REGION=auto",
        "AWS_EC2_METADATA_DISABLED=true",
        "S3_ENDPOINT=https://account.r2.cloudflarestorage.com",
        "CELLD_BUCKET=release-bucket",
        "",
      ].join("\n"),
    );
    await Deno.writeTextFile(
      `${state}/fleet-vms-celld-runtime-staging.json`,
      JSON.stringify([
        {
          provider: "vultr",
          vm_name: "celld-runtime-staging-n1",
          vm_id: "instance-1",
          ipv4: "192.0.2.1",
        },
        {
          provider: "vultr",
          vm_name: "celld-runtime-staging-n2",
          vm_id: "instance-2",
          ipv4: "192.0.2.2",
        },
      ]),
    );
    await Deno.writeTextFile(
      `${state}/overlay.json`,
      JSON.stringify([
        {
          node: "celld-runtime-staging-n1",
          dns: "celld-runtime-staging-n1.example.test",
          ip: "100.64.0.1",
        },
        {
          node: "celld-runtime-staging-n2",
          dns: "celld-runtime-staging-n2.example.test",
          ip: "100.64.0.2",
        },
      ]),
    );
    await Deno.writeTextFile(
      `${state}/runtime-image.env`,
      [
        `LAB_RUNTIME_IMAGE=celld-release-lab:${"a".repeat(40)}`,
        `LAB_RUNTIME_CANDIDATE_COMMIT=${"a".repeat(40)}`,
        "",
      ].join("\n"),
    );
    await Deno.writeTextFile(
      `${state}/ssh`,
      [
        "#!/bin/sh",
        `printf '%s\\n' "$*" >>${JSON.stringify(commandLog)}`,
        'case "$*" in',
        "  *'id -u celld'*) printf '1000\\n'; exit 0 ;;",
        "  *'id -g celld'*) printf '1000\\n'; exit 0 ;;",
        `  *'root@192.0.2.1'*/etc/cells-release-lab.env*) cat >${
          JSON.stringify(loadedEnv)
        }; exit 0 ;;`,
        `  *'root@192.0.2.2'*/etc/cells-release-lab.env*) cat >${
          JSON.stringify(spareEnv)
        }; exit 0 ;;`,
        `  *'root@192.0.2.1'*'tee /etc/systemd/system/celld.service'*) cat >${
          JSON.stringify(loadedUnit)
        }; exit 0 ;;`,
        `  *'root@192.0.2.2'*'tee /etc/systemd/system/celld.service'*) cat >${
          JSON.stringify(spareUnit)
        }; exit 0 ;;`,
        "esac",
        "cat >/dev/null",
        "",
      ].join("\n"),
    );
    await Deno.chmod(`${state}/ssh`, 0o700);

    const result = await new Deno.Command(fleet, {
      args: ["configure"],
      env: {
        LAB_STATE_DIR: state,
        LAB_CONFIG: config,
        PATH: `${state}:${Deno.env.get("PATH")!}`,
      },
      stdout: "piped",
      stderr: "piped",
    }).output();
    assert.equal(result.code, 0, new TextDecoder().decode(result.stderr));
    const commands = await Deno.readTextFile(commandLog);
    assert.match(commands, /systemctl daemon-reload/);
    assert.doesNotMatch(commands, /systemctl stop celld/);
    assert.match(commands, /root@192\.0\.2\.1.*systemctl enable celld/);
    assert.match(commands, /root@192\.0\.2\.2.*systemctl disable celld/);
    assert.match(
      await Deno.readTextFile(loadedUnit),
      new RegExp(`celld-release-lab:${"a".repeat(40)}`),
    );
    assert.match(
      await Deno.readTextFile(loadedUnit),
      /--internal-listen 100\.64\.0\.1:8081 --advertise 100\.64\.0\.1:8081/,
    );
    assert.doesNotMatch(await Deno.readTextFile(loadedUnit), /example\.test/);
    assert.match(await Deno.readTextFile(spareUnit), /celld-release-lab:/);
    assert.match(await Deno.readTextFile(loadedEnv), /AWS_ACCESS_KEY_ID=test-access/);
    assert.match(await Deno.readTextFile(loadedEnv), /CELLD_ALARM_RESIDENT_MS=0/);
    assert.match(await Deno.readTextFile(loadedEnv), /CELLD_CLOUD=0/);
    assert.match(await Deno.readTextFile(loadedEnv), /CELLD_OTEL=1/);
    assert.match(await Deno.readTextFile(loadedEnv), /CELLD_LTX_COMPACTION=1/);
    const spareEnvironment = await Deno.readTextFile(spareEnv);
    assert.match(spareEnvironment, /CELLD_LTX_COMPACTION=0/);
    assert.doesNotMatch(spareEnvironment, /AWS_ACCESS_KEY_ID/);

    const source = await Deno.readTextFile(fleet);
    assert.match(
      source,
      /ufw allow proto tcp from \$LAB_VPC_CIDR to any port \$LAB_PORT >\/dev\/null && sudo ufw allow proto tcp from \$LAB_VPC_CIDR to any port \$LAB_INTERNAL_PORT/,
    );
    const functionBody = (name: string) => {
      const start = source.indexOf(`\n${name}() {`);
      assert.notEqual(start, -1, `missing ${name}`);
      const next = source.slice(start + 1).search(/\n[a-z_]+\(\) \{/);
      return source.slice(start, next === -1 ? undefined : start + 1 + next);
    };
    for (const name of ["upload_celld", "upload_image", "pull_image"]) {
      assert.doesNotMatch(
        functionBody(name),
        /\bstop_all\b/,
        `${name} must stage without stopping the fleet`,
      );
    }
    assert.match(
      functionBody("upload_celld"),
      /npm install --global --prefix \/opt\/cells-lab.*esbuild/,
      "direct binary upload must make fixture deployment usable on a fresh node",
    );
    assert.match(
      functionBody("deploy_fixture"),
      /git -C "\$REPO" archive/,
      "fixture deployment must upload the exact current fixture commit",
    );
    assert.match(
      functionBody("deploy_fixture"),
      /sudo install -d -o.*id -un.*remote_source/,
      "fixture deployment must create its source directory on a fresh node",
    );
    assert.doesNotMatch(
      functionBody("deploy_fixture"),
      /runtime-image\.env|LAB_RUNTIME_CANDIDATE_COMMIT/,
      "fixture iteration must not be pinned to the installed runtime commit",
    );
    assert.match(
      functionBody("overlay"),
      /--accept-dns=false/,
      "the overlay must not create a systemd-resolved and MagicDNS upstream loop",
    );
  } finally {
    await Deno.remove(state, { recursive: true });
  }
});
