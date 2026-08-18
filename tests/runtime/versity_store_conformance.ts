// Optional real-backend differential for the S1 store contract. The lane uses
// a pinned public VersityGW image when Docker and that image are available.

const repository = decodeURIComponent(new URL("../../", import.meta.url).pathname).replace(
  /\/$/,
  "",
);
const image = "ghcr.io/versity/versitygw:v1.7.0";
const required = Deno.env.get("CELLD_VERSITY_REQUIRED") === "1";

async function output(command: string, args: string[], env?: Record<string, string>) {
  return await new Deno.Command(command, {
    args,
    env: env ? { ...Deno.env.toObject(), ...env } : undefined,
    stdout: "piped",
    stderr: "piped",
  }).output();
}

const docker = await output("docker", ["version", "--format", "{{.Server.Version}}"]).catch(
  () => null,
);
const present = docker?.success
  ? await output("docker", ["image", "inspect", image, "--format", "{{.Id}}"])
  : null;
if (!docker?.success || !present?.success) {
  const reason = !docker?.success ? "Docker is unavailable" : `${image} is not installed`;
  if (required) throw new Error(`required VersityGW lane cannot start: ${reason}`);
  console.error(`SKIP VersityGW differential: ${reason}`);
  Deno.exit(0);
}

const decoder = new TextDecoder();
const uid = decoder.decode((await output("id", ["-u"])).stdout).trim();
const gid = decoder.decode((await output("id", ["-g"])).stdout).trim();
if (!/^\d+$/.test(uid) || !/^\d+$/.test(gid)) {
  throw new Error(`cannot resolve the local uid/gid: ${uid}:${gid}`);
}

const root = await Deno.makeTempDir({ prefix: "celld-versity-" });
const expectedPrefix = `${Deno.env.get("TMPDIR") ?? "/tmp"}/celld-versity-`;
if (!root.startsWith(expectedPrefix)) {
  throw new Error(`refusing an unvalidated VersityGW temporary root: ${root}`);
}
for (const directory of ["s3", "iam", "versioning"]) {
  const path = `${root}/${directory}`;
  await Deno.mkdir(path);
  await Deno.chmod(path, 0o777);
}

const name = `celld-versity-${Deno.pid}-${crypto.randomUUID().slice(0, 8)}`;
const credentials = {
  AWS_ACCESS_KEY_ID: "celld-versity-access",
  AWS_SECRET_ACCESS_KEY: "celld-versity-secret",
  AWS_REGION: "us-east-1",
  AWS_EC2_METADATA_DISABLED: "true",
  AWS_MAX_ATTEMPTS: "1",
};
let started = false;
let runFailed = false;
let runFailure: unknown;

try {
  const run = await output("docker", [
    "run",
    "--detach",
    "--rm",
    "--name",
    name,
    "--user",
    `${uid}:${gid}`,
    "--publish",
    "127.0.0.1::7070",
    "--env",
    `ROOT_ACCESS_KEY=${credentials.AWS_ACCESS_KEY_ID}`,
    "--env",
    `ROOT_SECRET_KEY=${credentials.AWS_SECRET_ACCESS_KEY}`,
    "--env",
    "VGW_PORT=:7070",
    "--env",
    "VGW_BACKEND=posix",
    "--env",
    "VGW_BACKEND_ARGS=/data/s3",
    "--env",
    "VGW_IAM_DIR=/data/iam",
    "--env",
    "VGW_VERSIONING_DIR=/data/versioning",
    "--volume",
    `${root}:/data`,
    image,
  ]);
  if (!run.success) {
    throw new Error(`start VersityGW: ${new TextDecoder().decode(run.stderr)}`);
  }
  started = true;

  const port = await output("docker", ["port", name, "7070/tcp"]);
  if (!port.success) throw new Error(new TextDecoder().decode(port.stderr));
  const address = new TextDecoder().decode(port.stdout).trim();
  const matched = /^127\.0\.0\.1:(\d+)$/.exec(address);
  if (!matched) throw new Error(`unexpected VersityGW port mapping: ${address}`);
  const endpoint = `http://127.0.0.1:${matched[1]}`;

  let created = false;
  let lastError = "gateway did not answer";
  for (let attempt = 0; attempt < 40; attempt++) {
    const create = await output(
      "aws",
      ["--endpoint-url", endpoint, "s3api", "create-bucket", "--bucket", "managed-test"],
      credentials,
    );
    if (create.success) {
      created = true;
      break;
    }
    lastError = new TextDecoder().decode(create.stderr).trim();
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  if (!created) throw new Error(`create the VersityGW test bucket: ${lastError}`);

  const cargo = new Deno.Command("cargo", {
    args: [
      "test",
      "--manifest-path",
      `${repository}/celld/Cargo.toml`,
      "-p",
      "celld-ltx",
      "--test",
      "integration_s3",
      "--locked",
      "--",
      "--nocapture",
      "--test-threads=1",
    ],
    cwd: repository,
    env: {
      ...Deno.env.toObject(),
      ...credentials,
      CELLD_LTX_S3_ENDPOINT: endpoint,
      CELLD_LTX_S3_BUCKET: "managed-test",
      CELLD_LTX_S3_REQUIRED: "1",
    },
    stdin: "inherit",
    stdout: "inherit",
    stderr: "inherit",
  });
  const status = await cargo.spawn().status;
  if (!status.success) throw new Error(`VersityGW conformance exited ${status.code}`);
} catch (error) {
  runFailed = true;
  runFailure = error;
}

let cleanupFailed = false;
let cleanupFailure: unknown;
try {
  if (started) await output("docker", ["stop", name]);
  try {
    await Deno.remove(root, { recursive: true });
  } catch (error) {
    const ownership = await output("docker", [
      "run",
      "--rm",
      "--volume",
      `${root}:/data`,
      "--entrypoint",
      "chown",
      image,
      "-R",
      `${uid}:${gid}`,
      "/data",
    ]);
    if (!ownership.success) throw error;
    await Deno.remove(root, { recursive: true });
  }
} catch (error) {
  cleanupFailed = true;
  cleanupFailure = error;
}

if (runFailed) throw runFailure;
if (cleanupFailed) throw cleanupFailure;
