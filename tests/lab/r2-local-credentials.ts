// Cloudflare documents this local signing flow as an alternative to its
// Temporary Credentials API. Keep the parent credential in the process
// environment; only the derived, expiring credential is written by the caller.
if (import.meta.main) {
  const result = await createLocalCredentials({
    accountId: requiredEnv("LAB_R2_ACCOUNT_ID"),
    bucket: requiredEnv("LAB_BUCKET"),
    accessKeyId: requiredEnv("R2_PARENT_ACCESS_KEY_ID"),
    apiToken: optionalEnv("R2_PARENT_API_TOKEN"),
    parentSecretAccessKey: optionalEnv("R2_PARENT_SECRET_ACCESS_KEY"),
    ttlSeconds: Number(requiredEnv("LAB_R2_TTL_SECONDS")),
  });
  console.log(JSON.stringify({
    success: true,
    errors: [],
    messages: [],
    result,
  }));
}

export async function createLocalCredentials(options: {
  accountId: string;
  bucket: string;
  accessKeyId: string;
  apiToken?: string;
  parentSecretAccessKey?: string;
  ttlSeconds: number;
  nowSeconds?: number;
}) {
  if (
    !Number.isSafeInteger(options.ttlSeconds) ||
    options.ttlSeconds < 900 ||
    options.ttlSeconds > 604800
  ) {
    throw new Error("ttlSeconds must be between 900 and 604800");
  }
  const parentSecret = options.parentSecretAccessKey ??
    (options.apiToken === undefined ? undefined : await sha256Hex(options.apiToken));
  if (parentSecret === undefined || parentSecret.length === 0) {
    throw new Error(
      "R2_PARENT_SECRET_ACCESS_KEY or R2_PARENT_API_TOKEN is required",
    );
  }
  const endpointHost = `${options.accountId}.r2.cloudflarestorage.com`;
  const issuedAt = options.nowSeconds ?? Math.floor(Date.now() / 1000);
  const header = base64Url(JSON.stringify({ alg: "HS256", typ: "JWT" }));
  const claims = base64Url(JSON.stringify({
    bucket: options.bucket,
    scope: "object-read-write",
    sub: options.accountId,
    iss: options.accessKeyId,
    aud: endpointHost,
    iat: issuedAt,
    exp: issuedAt + options.ttlSeconds,
  }));
  const unsigned = `${header}.${claims}`;
  const signature = await hmacSha256(parentSecret, unsigned);
  const jwt = `${unsigned}.${base64Url(signature)}`;
  return {
    accessKeyId: options.accessKeyId,
    secretAccessKey: await sha256Hex(jwt),
    sessionToken: encodeBase64(`jwt/${jwt}`),
  };
}

function requiredEnv(name: string) {
  const value = Deno.env.get(name);
  if (value === undefined || value.length === 0) throw new Error(`${name} is required`);
  return value;
}

function optionalEnv(name: string) {
  const value = Deno.env.get(name);
  return value === undefined || value.length === 0 ? undefined : value;
}

async function sha256Hex(value: string) {
  const digest = new Uint8Array(
    await crypto.subtle.digest("SHA-256", new TextEncoder().encode(value)),
  );
  return Array.from(digest, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

async function hmacSha256(key: string, value: string) {
  const cryptoKey = await crypto.subtle.importKey(
    "raw",
    new TextEncoder().encode(key),
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign"],
  );
  return new Uint8Array(
    await crypto.subtle.sign("HMAC", cryptoKey, new TextEncoder().encode(value)),
  );
}

function base64Url(value: string | Uint8Array) {
  return encodeBase64(value).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
}

function encodeBase64(value: string | Uint8Array) {
  const bytes = typeof value === "string" ? new TextEncoder().encode(value) : value;
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary);
}
