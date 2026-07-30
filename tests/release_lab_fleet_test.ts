import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";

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
      workers_per_node: 16,
      max_resident_cells_per_node: 1250,
      resident_low_water_per_node: 1000,
    },
    workload: { room_steps: [1000, 2500, 5000, 7500, 10000] },
    healthy_step_gates: {
      driver_errors: 0,
      lost_acknowledged_messages: 0,
    },
  };
  const fleet = fileURLToPath(
    new URL("./release-lab/fleet.sh", import.meta.url),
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
        "LAB_WORKERS=16",
        "LAB_MAX_RESIDENT_CELLS=1250",
        "LAB_RESIDENT_LOW_WATER=1000",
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
      () => Deno.stat(`${state}/provider-quote.json`),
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
