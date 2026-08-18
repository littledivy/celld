// The process-level half of the S1 injected-store conformance lane. It runs
// the shipping object_store S3 client and celld-ltx client suite through the
// same HTTP fixture that the black-box celld tests use.

import { S3Fixture } from "./s3_fixture.ts";

const repository = decodeURIComponent(new URL("../../", import.meta.url).pathname).replace(
  /\/$/,
  "",
);
const fixture = new S3Fixture();

try {
  const command = new Deno.Command("cargo", {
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
      CELLD_LTX_S3_ENDPOINT: fixture.origin(),
      CELLD_LTX_S3_BUCKET: "managed-test",
      CELLD_LTX_S3_REQUIRED: "1",
      AWS_ACCESS_KEY_ID: "fixture-access",
      AWS_SECRET_ACCESS_KEY: "fixture-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      AWS_MAX_ATTEMPTS: "1",
    },
    stdin: "inherit",
    stdout: "inherit",
    stderr: "inherit",
  });
  const status = await command.spawn().status;
  if (!status.success) Deno.exit(status.code);
} finally {
  await fixture.server.shutdown();
}
