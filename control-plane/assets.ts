/// <reference path="../worker-configuration.d.ts" />

import { type DeployPrincipal } from "./deploy_auth.ts";
import { sha256Hex, signJwt, verifyJwt } from "./crypto.ts";
import { logEvent } from "./http.ts";

const SESSION_TTL_MS = 60 * 60 * 1000;
const MAX_ASSET_FILES = 20_000;
const MAX_ASSET_BYTES = 25 * 1024 * 1024;
const MAX_ASSET_TOTAL_BYTES = 1024 * 1024 * 1024;
// D1 stores the session manifest in one row and currently caps a row at 2 MB.
// Leave room for row/index overhead instead of failing midway through inserts.
const MAX_MANIFEST_JSON_BYTES = 1_800_000;
const MAX_BULK_REQUEST_BYTES = 55 * 1024 * 1024;
const MAX_UPLOAD_BUCKET_BYTES = 50 * 1024 * 1024;
const MAX_UPLOAD_BUCKET_FILES = 1_000;
const SINGLE_UPLOAD_CONCURRENCY = 8;

export interface AssetEnvironment {
  id: string;
  fleet_id: string;
  slug: string;
}

interface AssetManifestEntry {
  hash: string;
  size: number;
}

interface AssetUploadToken {
  kind: "asset-upload";
  exp: number;
  sessionId: string;
  environmentId: string;
  fleetId: string;
  scriptName: string;
  manifestDigest: string;
  wrangler_single_asset_uploads: true;
  edge_kv_upload_concurrency: number;
}

interface AssetCompletionToken {
  kind: "asset-completion";
  exp: number;
  sessionId: string;
  environmentId: string;
  fleetId: string;
  scriptName: string;
  manifestDigest: string;
}

interface AssetSessionRow {
  id: string;
  environment_id: string;
  script_name: string;
  manifest_json: string;
  status: string;
  expires_at: number;
}

interface AssetBlobRow {
  wrangler_hash: string;
  bytes: number;
  content_type: string | null;
  sha256: string | null;
  artifact_key: string | null;
}

export interface PreparedAssetBlob {
  sha256: string;
  bytes: number;
  artifactKey: string | null;
}

export interface PreparedAssetDeployment {
  sessionId: string;
  index: Record<string, unknown>;
  indexBytes: Uint8Array;
  indexSha256: string;
  fileCount: number;
  totalBytes: number;
  blobs: PreparedAssetBlob[];
  normalizedMetadata: Record<string, unknown>;
}

export async function createAssetUploadSession(
  request: Request,
  env: Env,
  principal: DeployPrincipal,
  environment: AssetEnvironment,
  scriptName: string,
): Promise<Response> {
  if (!validScriptName(scriptName)) {
    return cloudflareError(1002, "Invalid script name", 400);
  }

  let input: { manifest?: unknown };
  try {
    input = await request.json();
  } catch {
    return cloudflareError(11000, "Invalid asset manifest JSON", 400);
  }
  const parsed = parseManifest(input.manifest);
  if (parsed instanceof Response) return parsed;

  const manifestJson = JSON.stringify(parsed.manifest);
  if (new TextEncoder().encode(manifestJson).byteLength > MAX_MANIFEST_JSON_BYTES) {
    return cloudflareError(
      11033,
      "Asset manifest paths exceed the deployment metadata limit",
      413,
    );
  }
  const unsupported = await unsupportedAssetInstallations(
    env.DB,
    environment.id,
  );
  if (unsupported.length > 0) {
    return cloudflareError(
      11034,
      "Asset deployment requires assets-v1 on every enrolled celld. " +
        `Upgrade or revoke: ${unsupported.join(", ")}`,
      409,
    );
  }
  const manifestDigest = await sha256Hex(manifestJson);
  const sessionId = crypto.randomUUID();
  const createdAt = Date.now();
  const expiresAt = createdAt + SESSION_TTL_MS;

  const reusable = await reusableBlobs(
    env.DB,
    principal.fleetId,
    parsed.unique,
  );
  await env.DB.prepare(
    `INSERT INTO asset_upload_sessions (
       id, environment_id, created_by_user_id, script_name, manifest_json,
       status, created_at, expires_at
     ) VALUES (?, ?, ?, ?, ?, 'open', ?, ?)`,
  ).bind(
    sessionId,
    environment.id,
    principal.userId,
    scriptName,
    manifestJson,
    createdAt,
    expiresAt,
  ).run();

  try {
    for (const chunk of chunks([...parsed.unique.entries()], 80)) {
      await env.DB.batch(chunk.map(([hash, size]) => {
        const known = reusable.get(hash);
        return env.DB.prepare(
          `INSERT INTO asset_upload_blobs (
             session_id, wrangler_hash, bytes, content_type, sha256, uploaded_at
           ) VALUES (?, ?, ?, ?, ?, ?)`,
        ).bind(
          sessionId,
          hash,
          size,
          known?.contentType ?? null,
          known?.sha256 ?? null,
          known ? createdAt : null,
        );
      }));
    }
  } catch (error) {
    await env.DB.prepare("DELETE FROM asset_upload_sessions WHERE id = ?")
      .bind(sessionId).run();
    throw error;
  }

  const missing = [...parsed.unique.entries()]
    .filter(([hash]) => !reusable.has(hash));
  const jwt = missing.length === 0
    ? await completeSession(
      env,
      {
        id: sessionId,
        environment_id: environment.id,
        script_name: scriptName,
        manifest_json: manifestJson,
        status: "open",
        expires_at: expiresAt,
      },
      principal.fleetId,
      manifestDigest,
    )
    : await signJwt<AssetUploadToken>({
      kind: "asset-upload",
      exp: Math.floor(expiresAt / 1000),
      sessionId,
      environmentId: environment.id,
      fleetId: principal.fleetId,
      scriptName,
      manifestDigest,
      wrangler_single_asset_uploads: true,
      edge_kv_upload_concurrency: SINGLE_UPLOAD_CONCURRENCY,
    }, env.SESSION_SECRET);

  logEvent("asset_upload_session_created", {
    session_id: sessionId,
    fleet_id: principal.fleetId,
    environment_id: environment.id,
    script_name: scriptName,
    files: parsed.fileCount,
    bytes: parsed.totalBytes,
    unique_blobs: parsed.unique.size,
    reused_blobs: reusable.size,
    missing_blobs: missing.length,
  });
  return envelope({
    jwt,
    buckets: bucketHashes(missing),
  });
}

/**
 * Asset-body requests use the short-lived upload JWT, not the fleet deploy
 * token. This must run before the normal `/client/v4` authentication path.
 */
export async function handleAssetBodyUpload(
  request: Request,
  env: Env,
): Promise<Response | null> {
  const url = new URL(request.url);
  const match = url.pathname.match(
    /^\/client\/v4\/accounts\/([^/]+)\/workers\/assets\/upload(?:\/([0-9a-f]{32}))?$/,
  );
  if (!match) return null;
  if (request.method !== "POST") {
    return cloudflareError(11001, "Asset upload requires POST", 405);
  }

  const token = request.headers.get("Authorization")?.match(/^Bearer\s+(.+)$/i)?.[1];
  const payload = await verifyJwt<AssetUploadToken>(
    token,
    env.SESSION_SECRET,
    "asset-upload",
  );
  if (!payload || decodeURIComponent(match[1]) !== payload.environmentId) {
    return cloudflareError(9109, "Invalid or expired asset upload token", 401);
  }
  const session = await env.DB.prepare(
    `SELECT id, environment_id, script_name, manifest_json, status, expires_at
       FROM asset_upload_sessions
      WHERE id = ? AND environment_id = ?`,
  ).bind(payload.sessionId, payload.environmentId).first<AssetSessionRow>();
  if (
    !session || session.script_name !== payload.scriptName ||
    session.expires_at <= Date.now() ||
    await sha256Hex(session.manifest_json) !== payload.manifestDigest
  ) {
    return cloudflareError(11002, "Asset upload session is invalid or expired", 401);
  }

  if (match[2]) {
    const response = await uploadSingleAsset(
      request,
      env,
      payload,
      session,
      match[2],
    );
    return response;
  }
  if (url.searchParams.get("base64") !== "true") {
    return cloudflareError(11003, "Bulk asset upload requires base64=true", 400);
  }
  return uploadBulkAssets(request, env, payload, session);
}

export async function prepareAssetDeployment(
  metadata: Record<string, unknown>,
  env: Env,
  principal: DeployPrincipal,
  environment: AssetEnvironment,
  scriptName: string,
): Promise<PreparedAssetDeployment | Response | null> {
  if (!metadata.assets || typeof metadata.assets !== "object") return null;
  const assets = metadata.assets as Record<string, unknown>;
  const completion = await verifyJwt<AssetCompletionToken>(
    typeof assets.jwt === "string" ? assets.jwt : undefined,
    env.SESSION_SECRET,
    "asset-completion",
  );
  if (
    !completion || completion.fleetId !== principal.fleetId ||
    completion.environmentId !== environment.id ||
    completion.scriptName !== scriptName
  ) {
    return cloudflareError(11004, "Invalid or expired asset completion token", 400);
  }

  const session = await env.DB.prepare(
    `SELECT id, environment_id, script_name, manifest_json, status, expires_at
       FROM asset_upload_sessions
      WHERE id = ? AND environment_id = ?`,
  ).bind(completion.sessionId, environment.id).first<AssetSessionRow>();
  if (
    !session || !["complete", "consumed"].includes(session.status) ||
    session.expires_at <= Date.now() ||
    await sha256Hex(session.manifest_json) !== completion.manifestDigest
  ) {
    return cloudflareError(11005, "Asset upload session is incomplete or expired", 400);
  }

  const manifest = JSON.parse(session.manifest_json) as Record<string, AssetManifestEntry>;
  const rows = await env.DB.prepare(
    `SELECT wrangler_hash, bytes, content_type, sha256, artifact_key
       FROM asset_upload_blobs
      WHERE session_id = ?`,
  ).bind(session.id).all<AssetBlobRow>();
  const blobsByWranglerHash = new Map(
    rows.results.map((row) => [row.wrangler_hash, row]),
  );
  if (
    rows.results.some((row) => !row.sha256) ||
    rows.results.length !== new Set(
        Object.values(manifest).map((entry) => entry.hash),
      ).size
  ) {
    return cloudflareError(11006, "Asset upload session is missing bodies", 400);
  }

  const config = parseAssetConfig(metadata, assets.config);
  if (config instanceof Response) return config;
  const entries: Record<string, unknown> = {};
  let totalBytes = 0;
  for (const [path, entry] of Object.entries(manifest)) {
    const blob = blobsByWranglerHash.get(entry.hash);
    if (!blob?.sha256 || blob.bytes !== entry.size) {
      return cloudflareError(11007, `Asset body is missing for ${path}`, 400);
    }
    entries[path] = {
      sha256: blob.sha256,
      bytes: entry.size,
      ...(blob.content_type ? { content_type: blob.content_type } : {}),
    };
    totalBytes += entry.size;
  }

  const index = {
    schema_version: 1,
    entries,
    config,
  };
  const indexBytes = new TextEncoder().encode(JSON.stringify(index));
  const indexSha256 = await sha256Hex(indexBytes);
  const uniqueBlobs = new Map<string, PreparedAssetBlob>();
  for (const row of rows.results) {
    const existing = uniqueBlobs.get(row.sha256!);
    if (!existing || (!existing.artifactKey && row.artifact_key)) {
      uniqueBlobs.set(row.sha256!, {
        sha256: row.sha256!,
        bytes: row.bytes,
        artifactKey: row.artifact_key,
      });
    }
  }

  const normalizedMetadata = structuredClone(metadata);
  const normalizedAssets = normalizedMetadata.assets as Record<string, unknown>;
  delete normalizedAssets.jwt;

  return {
    sessionId: session.id,
    index,
    indexBytes,
    indexSha256,
    fileCount: Object.keys(manifest).length,
    totalBytes,
    blobs: [...uniqueBlobs.values()].sort((left, right) => left.sha256.localeCompare(right.sha256)),
    normalizedMetadata,
  };
}

async function uploadSingleAsset(
  request: Request,
  env: Env,
  payload: AssetUploadToken,
  session: AssetSessionRow,
  wranglerHash: string,
): Promise<Response> {
  const row = await sessionBlob(env.DB, session.id, wranglerHash);
  if (!row) return cloudflareError(11008, "Asset was not requested by this session", 400);
  if (row.sha256) {
    return finishUpload(env, payload, session);
  }
  if (!request.body) return cloudflareError(11009, "Asset upload body is missing", 400);
  const declaredLength = request.headers.get("Content-Length");
  if (
    declaredLength !== null &&
    (!/^\d+$/.test(declaredLength) || Number(declaredLength) !== row.bytes)
  ) {
    return cloudflareError(11010, "Asset upload size does not match its manifest", 400);
  }
  const contentType = normalizedContentType(request.headers.get("Content-Type"));
  if (contentType instanceof Response) return contentType;

  const artifactKey = assetArtifactKey(payload, wranglerHash);
  let object: R2Object | null;
  let sha256: string;
  if (typeof DigestStream === "function") {
    const digestStream = new DigestStream("SHA-256");
    const [artifactBody, digestBody] = request.body.tee();
    try {
      [object] = await Promise.all([
        env.ARTIFACTS.put(artifactKey, artifactBody, {
          customMetadata: {
            sessionId: session.id,
            wranglerHash,
          },
        }),
        digestBody.pipeTo(digestStream),
      ]);
      sha256 = bytesToHex(new Uint8Array(await digestStream.digest));
    } catch (error) {
      await env.ARTIFACTS.delete(artifactKey);
      throw error;
    }
  } else {
    // Deno/Miniflare's host test runtime does not expose Cloudflare's
    // DigestStream. Production always takes the streaming branch above.
    const bytes = new Uint8Array(await new Response(request.body).arrayBuffer());
    sha256 = await sha256Hex(bytes);
    object = await env.ARTIFACTS.put(artifactKey, bytes, {
      customMetadata: {
        sessionId: session.id,
        wranglerHash,
      },
    });
  }
  if (!object || object.size !== row.bytes) {
    await env.ARTIFACTS.delete(artifactKey);
    return cloudflareError(11010, "Asset upload size does not match its manifest", 400);
  }
  const stored = await recordUploadedBlob(
    env.DB,
    session.id,
    wranglerHash,
    contentType,
    sha256,
    artifactKey,
  );
  if (!stored) await env.ARTIFACTS.delete(artifactKey);
  return finishUpload(env, payload, session);
}

async function uploadBulkAssets(
  request: Request,
  env: Env,
  payload: AssetUploadToken,
  session: AssetSessionRow,
): Promise<Response> {
  const contentLength = request.headers.get("Content-Length");
  if (
    contentLength && /^\d+$/.test(contentLength) &&
    Number(contentLength) > MAX_BULK_REQUEST_BYTES
  ) {
    return cloudflareError(11011, "Asset upload bucket is too large", 413);
  }
  let form: FormData;
  try {
    form = await request.formData();
  } catch {
    return cloudflareError(11012, "Invalid asset upload multipart body", 400);
  }
  let decodedBytes = 0;
  for (const [field, value] of form.entries()) {
    if (typeof value === "string") {
      return cloudflareError(11013, "Asset upload parts must be files", 400);
    }
    const wranglerHash = field;
    if (!/^[0-9a-f]{32}$/.test(wranglerHash)) {
      return cloudflareError(11014, "Invalid asset upload hash", 400);
    }
    const row = await sessionBlob(env.DB, session.id, wranglerHash);
    if (!row) return cloudflareError(11008, "Asset was not requested by this session", 400);
    if (row.sha256) continue;
    let bytes: Uint8Array<ArrayBuffer>;
    try {
      const encoded = await value.text();
      const binary = atob(encoded);
      bytes = Uint8Array.from(binary, (character) => character.charCodeAt(0));
    } catch {
      return cloudflareError(11015, "Asset body is not valid base64", 400);
    }
    decodedBytes += bytes.byteLength;
    if (decodedBytes > MAX_UPLOAD_BUCKET_BYTES || bytes.byteLength !== row.bytes) {
      return cloudflareError(11010, "Asset upload size does not match its manifest", 400);
    }
    const contentType = normalizedContentType(value.type);
    if (contentType instanceof Response) return contentType;
    const artifactKey = assetArtifactKey(payload, wranglerHash);
    const sha256 = await sha256Hex(bytes);
    const object = await env.ARTIFACTS.put(artifactKey, bytes, {
      customMetadata: {
        sessionId: session.id,
        wranglerHash,
      },
    });
    if (!object || object.size !== bytes.byteLength) {
      await env.ARTIFACTS.delete(artifactKey);
      return cloudflareError(11016, "Could not stage asset body", 502);
    }
    const stored = await recordUploadedBlob(
      env.DB,
      session.id,
      wranglerHash,
      contentType,
      sha256,
      artifactKey,
    );
    if (!stored) await env.ARTIFACTS.delete(artifactKey);
  }
  return finishUpload(env, payload, session);
}

async function finishUpload(
  env: Env,
  payload: AssetUploadToken,
  session: AssetSessionRow,
): Promise<Response> {
  const missing = await env.DB.prepare(
    `SELECT COUNT(*) AS count
       FROM asset_upload_blobs
      WHERE session_id = ? AND sha256 IS NULL`,
  ).bind(session.id).first<{ count: number }>();
  if ((missing?.count ?? 1) > 0) return envelope({}, 201);
  const jwt = await completeSession(
    env,
    session,
    payload.fleetId,
    payload.manifestDigest,
  );
  return envelope({ jwt }, 201);
}

async function completeSession(
  env: Env,
  session: AssetSessionRow,
  fleetId: string,
  manifestDigest: string,
): Promise<string> {
  await env.DB.prepare(
    `UPDATE asset_upload_sessions
        SET status = 'complete'
      WHERE id = ? AND status = 'open'`,
  ).bind(session.id).run();
  return signJwt<AssetCompletionToken>({
    kind: "asset-completion",
    exp: Math.floor(session.expires_at / 1000),
    sessionId: session.id,
    environmentId: session.environment_id,
    fleetId,
    scriptName: session.script_name,
    manifestDigest,
  }, env.SESSION_SECRET);
}

async function recordUploadedBlob(
  db: D1Database,
  sessionId: string,
  wranglerHash: string,
  contentType: string | null,
  sha256: string,
  artifactKey: string,
): Promise<boolean> {
  const result = await db.prepare(
    `UPDATE asset_upload_blobs
        SET content_type = ?, sha256 = ?, artifact_key = ?, uploaded_at = ?
      WHERE session_id = ? AND wrangler_hash = ? AND sha256 IS NULL`,
  ).bind(
    contentType,
    sha256,
    artifactKey,
    Date.now(),
    sessionId,
    wranglerHash,
  ).run();
  return result.meta.changes === 1;
}

async function sessionBlob(
  db: D1Database,
  sessionId: string,
  wranglerHash: string,
): Promise<AssetBlobRow | null> {
  return await db.prepare(
    `SELECT wrangler_hash, bytes, content_type, sha256, artifact_key
       FROM asset_upload_blobs
      WHERE session_id = ? AND wrangler_hash = ?`,
  ).bind(sessionId, wranglerHash).first<AssetBlobRow>();
}

function parseManifest(value: unknown): {
  manifest: Record<string, AssetManifestEntry>;
  unique: Map<string, number>;
  fileCount: number;
  totalBytes: number;
} | Response {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    return cloudflareError(11017, "Asset manifest must be an object", 400);
  }
  const entries = Object.entries(value as Record<string, unknown>)
    .sort(([left], [right]) => left.localeCompare(right));
  if (entries.length > MAX_ASSET_FILES) {
    return cloudflareError(11018, `Asset manifest exceeds ${MAX_ASSET_FILES} files`, 413);
  }
  const manifest: Record<string, AssetManifestEntry> = {};
  const unique = new Map<string, number>();
  let totalBytes = 0;
  for (const [path, raw] of entries) {
    if (!validAssetPath(path)) {
      return cloudflareError(11019, `Invalid asset path: ${path.slice(0, 200)}`, 400);
    }
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
      return cloudflareError(11020, `Invalid asset entry for ${path}`, 400);
    }
    const { hash, size } = raw as Record<string, unknown>;
    if (typeof hash !== "string" || !/^[0-9a-f]{32}$/.test(hash)) {
      return cloudflareError(11021, `Invalid asset hash for ${path}`, 400);
    }
    if (!Number.isSafeInteger(size) || (size as number) < 0 || (size as number) > MAX_ASSET_BYTES) {
      return cloudflareError(11022, `Invalid asset size for ${path}`, 400);
    }
    const previous = unique.get(hash);
    if (previous !== undefined && previous !== size) {
      return cloudflareError(11023, `Asset hash ${hash} has conflicting sizes`, 400);
    }
    unique.set(hash, size as number);
    manifest[path] = { hash, size: size as number };
    totalBytes += size as number;
    if (totalBytes > MAX_ASSET_TOTAL_BYTES) {
      return cloudflareError(11024, "Asset manifest exceeds the deployment byte limit", 413);
    }
  }
  return { manifest, unique, fileCount: entries.length, totalBytes };
}

async function reusableBlobs(
  db: D1Database,
  fleetId: string,
  unique: Map<string, number>,
): Promise<Map<string, { sha256: string; contentType: string | null }>> {
  const reusable = new Map<string, { sha256: string; contentType: string | null }>();
  for (const hashes of chunks([...unique.keys()], 80)) {
    if (hashes.length === 0) continue;
    const placeholders = hashes.map(() => "?").join(", ");
    const rows = await db.prepare(
      `SELECT wrangler_hash, bytes, content_type, sha256
         FROM asset_blobs
        WHERE fleet_id = ? AND wrangler_hash IN (${placeholders})`,
    ).bind(fleetId, ...hashes).all<{
      wrangler_hash: string;
      bytes: number;
      content_type: string | null;
      sha256: string;
    }>();
    for (const row of rows.results) {
      if (row.bytes === unique.get(row.wrangler_hash)) {
        reusable.set(row.wrangler_hash, {
          sha256: row.sha256,
          contentType: row.content_type,
        });
      }
    }
  }
  return reusable;
}

function parseAssetConfig(
  metadata: Record<string, unknown>,
  value: unknown,
): Record<string, unknown> | Response {
  const raw = value && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : {};
  const htmlHandling = raw.html_handling ?? "auto-trailing-slash";
  if (
    typeof htmlHandling !== "string" ||
    !["auto-trailing-slash", "force-trailing-slash", "drop-trailing-slash", "none"].includes(
      htmlHandling,
    )
  ) {
    return cloudflareError(11025, "Unsupported assets.html_handling value", 400);
  }
  const notFoundHandling = raw.not_found_handling ?? "none";
  if (
    typeof notFoundHandling !== "string" ||
    !["none", "single-page-application", "404-page"].includes(notFoundHandling)
  ) {
    return cloudflareError(11026, "Unsupported assets.not_found_handling value", 400);
  }
  const runWorkerFirst = raw.run_worker_first ?? false;
  if (
    typeof runWorkerFirst !== "boolean" &&
    !(Array.isArray(runWorkerFirst) && validRoutingRules(runWorkerFirst))
  ) {
    return cloudflareError(11027, "Unsupported assets.run_worker_first value", 400);
  }
  const headers = optionalBoundedString(raw._headers, 100 * 1024);
  if (headers === false) return cloudflareError(11028, "Invalid assets _headers", 400);
  const redirects = optionalBoundedString(raw._redirects, 100 * 1024);
  if (redirects === false) return cloudflareError(11029, "Invalid assets _redirects", 400);

  const bindings = Array.isArray(metadata.bindings) ? metadata.bindings : [];
  const assetBindings = bindings.filter((binding) =>
    binding && typeof binding === "object" &&
    (binding as Record<string, unknown>).type === "assets"
  );
  if (assetBindings.length > 1) {
    return cloudflareError(11030, "Only one assets binding is supported", 400);
  }
  const binding = assetBindings.length === 1
    ? (assetBindings[0] as Record<string, unknown>).name
    : undefined;
  if (
    binding !== undefined &&
    (typeof binding !== "string" || !/^[A-Za-z_$][A-Za-z0-9_$]{0,127}$/.test(binding))
  ) {
    return cloudflareError(11031, "Invalid assets binding name", 400);
  }
  const compatibilityDate = typeof metadata.compatibility_date === "string"
    ? metadata.compatibility_date
    : undefined;
  const compatibilityFlags = Array.isArray(metadata.compatibility_flags)
    ? metadata.compatibility_flags.filter((flag): flag is string => typeof flag === "string")
    : [];

  return {
    ...(binding ? { binding } : {}),
    html_handling: htmlHandling,
    not_found_handling: notFoundHandling,
    run_worker_first: runWorkerFirst,
    ...(headers === undefined ? {} : { headers }),
    ...(redirects === undefined ? {} : { redirects }),
    ...(compatibilityDate ? { compatibility_date: compatibilityDate } : {}),
    compatibility_flags: compatibilityFlags,
  };
}

function validRoutingRule(value: unknown): value is string {
  return typeof value === "string" && value.length > 1 && value.length <= 100 &&
    (value.startsWith("/") || value.startsWith("!/")) && !value.includes("\\") &&
    !value.includes("\0");
}

function validRoutingRules(values: unknown[]): values is string[] {
  if (
    values.length === 0 || values.length > 100 ||
    !values.every(validRoutingRule) ||
    !values.some((value) => value.startsWith("/"))
  ) {
    return false;
  }
  return new Set(values).size === values.length;
}

function optionalBoundedString(value: unknown, maxBytes: number): string | undefined | false {
  if (value === undefined) return undefined;
  if (typeof value !== "string" || new TextEncoder().encode(value).byteLength > maxBytes) {
    return false;
  }
  return value;
}

function normalizedContentType(value: string | null): string | null | Response {
  if (!value || value.toLowerCase() === "application/null") return null;
  if (value.length > 200 || value.includes("\r") || value.includes("\n")) {
    return cloudflareError(11032, "Invalid asset Content-Type", 400);
  }
  return value;
}

function validAssetPath(path: string): boolean {
  if (
    !path.startsWith("/") || path.length > 1_024 || path.includes("\\") ||
    path.includes("\0") || path.includes("//")
  ) {
    return false;
  }
  try {
    return path.slice(1).split("/").every((segment) => {
      if (!segment) return false;
      const decoded = decodeURIComponent(segment);
      return decoded !== "." && decoded !== ".." && !decoded.includes("/") &&
        !decoded.includes("\\") && !decoded.includes("\0");
    });
  } catch {
    return false;
  }
}

function validScriptName(value: string): boolean {
  return /^[a-z0-9][a-z0-9_-]{0,62}$/.test(value);
}

async function unsupportedAssetInstallations(
  db: D1Database,
  environmentId: string,
): Promise<string[]> {
  const rows = await db.prepare(
    `SELECT id, COALESCE(name, id) AS name, capabilities_json
       FROM instances
      WHERE environment_id = ? AND credential_status != 'revoked'
      ORDER BY created_at, id`,
  ).bind(environmentId).all<{
    id: string;
    name: string;
    capabilities_json: string;
  }>();
  return rows.results.flatMap((row) => {
    try {
      const capabilities = JSON.parse(row.capabilities_json);
      if (
        Array.isArray(capabilities) &&
        capabilities.every((value) => typeof value === "string") &&
        capabilities.includes("assets-v1")
      ) {
        return [];
      }
    } catch {
      // Malformed or legacy capability state is unsupported, not permissive.
    }
    return [row.name];
  });
}

function bucketHashes(entries: Array<[string, number]>): string[][] {
  const buckets: string[][] = [];
  let current: string[] = [];
  let currentBytes = 0;
  for (const [hash, bytes] of entries) {
    if (
      current.length > 0 &&
      (current.length >= MAX_UPLOAD_BUCKET_FILES ||
        currentBytes + bytes > MAX_UPLOAD_BUCKET_BYTES)
    ) {
      buckets.push(current);
      current = [];
      currentBytes = 0;
    }
    current.push(hash);
    currentBytes += bytes;
  }
  if (current.length > 0) buckets.push(current);
  return buckets;
}

function assetArtifactKey(payload: AssetUploadToken, wranglerHash: string): string {
  return `fleets/${payload.fleetId}/asset-sessions/${payload.sessionId}/${wranglerHash}/${crypto.randomUUID()}`;
}

function bytesToHex(bytes: Uint8Array): string {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function chunks<T>(values: T[], size: number): T[][] {
  const result: T[][] = [];
  for (let index = 0; index < values.length; index += size) {
    result.push(values.slice(index, index + size));
  }
  return result;
}

function envelope(result: unknown, status = 200): Response {
  return Response.json({
    success: true,
    errors: [],
    messages: [],
    result,
  }, { status });
}

function cloudflareError(code: number, message: string, status: number): Response {
  return Response.json({
    success: false,
    errors: [{ code, message }],
    messages: [],
    result: null,
  }, { status });
}
