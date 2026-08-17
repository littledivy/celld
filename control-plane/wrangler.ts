/// <reference path="../worker-configuration.d.ts" />

import { type DeployPrincipal, deployPrincipal, unauthorized } from "./deploy_auth.ts";
import {
  createAssetUploadSession,
  handleAssetBodyUpload,
  prepareAssetDeployment,
  type PreparedAssetDeployment,
} from "./assets.ts";
import { json, logEvent } from "./http.ts";

const MAX_MODULES = 64;
const MAX_MODULE_BYTES = 25 * 1024 * 1024;
const DEPLOYMENT_APPLY_TIMEOUT_MS = 20_000;

// How long an upload waits for a node to claim it. Overridable so tests can
// exercise the timeout without spending twenty seconds on it.
function applyTimeoutMs(env: Env): number {
  const override = Number(
    (env as { DEPLOY_APPLY_TIMEOUT_MS?: string }).DEPLOY_APPLY_TIMEOUT_MS,
  );
  return Number.isFinite(override) && override > 0 ? override : DEPLOYMENT_APPLY_TIMEOUT_MS;
}

interface UploadModule {
  name: string;
  contentType: string | null;
  bytes: Uint8Array<ArrayBuffer>;
  sha256: string;
}

interface EnvironmentRow {
  id: string;
  fleet_id: string;
  slug: string;
}

interface DeploymentRow {
  id: string;
  script_name?: string;
  version: string;
  status: string;
  created_at: number;
  is_current?: number;
}

export async function handleWranglerRequest(
  request: Request,
  env: Env,
): Promise<Response | null> {
  const url = new URL(request.url);
  if (!url.pathname.startsWith("/client/v4/")) return null;

  const assetUpload = await handleAssetBodyUpload(request, env);
  if (assetUpload) return assetUpload;

  const principal = await deployPrincipal(request, env);
  if (!principal) return unauthorized();

  if (request.method === "GET" && url.pathname === "/client/v4/memberships") {
    return memberships(env, principal);
  }
  if (request.method === "GET" && url.pathname === "/client/v4/accounts") {
    return accounts(env, principal);
  }

  const accountMatch = url.pathname.match(/^\/client\/v4\/accounts\/([^/]+)(\/.*)?$/);
  if (!accountMatch) return wranglerUnknown(request);
  const environment = await environmentForAccount(
    decodeURIComponent(accountMatch[1]),
    principal,
    env,
  );
  if (!environment) return cloudflareError(1001, "Environment not found", 404);
  const suffix = accountMatch[2] ?? "/";

  if (
    request.method === "POST" &&
    /^\/workers\/scripts\/[^/]+\/assets-upload-session$/.test(suffix)
  ) {
    const scriptName = suffix.match(/^\/workers\/scripts\/([^/]+)/)?.[1];
    return createAssetUploadSession(
      request,
      env,
      principal,
      environment,
      decodeURIComponent(scriptName!),
    );
  }

  const uploadMatch = suffix.match(/^\/workers\/scripts\/([^/]+)(?:\/versions)?$/);
  if (
    uploadMatch &&
    (request.method === "PUT" || request.method === "POST")
  ) {
    return uploadScript(
      request,
      env,
      principal,
      environment,
      decodeURIComponent(uploadMatch[1]),
    );
  }

  const schedulesMatch = suffix.match(/^\/workers\/scripts\/([^/]+)\/schedules$/);
  if (schedulesMatch && (request.method === "PUT" || request.method === "POST")) {
    return putSchedules(
      request,
      env,
      principal,
      environment,
      decodeURIComponent(schedulesMatch[1]),
    );
  }
  if (schedulesMatch && request.method === "GET") {
    return getSchedules(env, environment.id, decodeURIComponent(schedulesMatch[1]));
  }

  const scriptMatch = suffix.match(/^\/workers\/scripts\/([^/]+)$/);
  if (scriptMatch && request.method === "GET") {
    return getScript(env, environment.id, decodeURIComponent(scriptMatch[1]));
  }

  const serviceMatch = suffix.match(/^\/workers\/services\/([^/]+)$/);
  if (serviceMatch && request.method === "GET") {
    return getService(env, environment.id, decodeURIComponent(serviceMatch[1]));
  }

  const deploymentsMatch = suffix.match(/^\/workers\/scripts\/([^/]+)\/deployments$/);
  if (deploymentsMatch && request.method === "GET") {
    return listDeployments(env, environment.id);
  }
  if (deploymentsMatch && request.method === "POST") {
    const scriptName = decodeURIComponent(deploymentsMatch[1]);
    const deployment = await currentDeployment(env, environment.id);
    return envelope(
      deployment?.script_name === scriptName
        ? {
          id: deployment.id,
          source: "api",
          strategy: "percentage",
          versions: [{ version_id: deployment.id, percentage: 100 }],
          annotations: { "cells/status": deployment.status },
        }
        : {},
    );
  }

  if (request.method === "GET" && suffix === "/workers/scripts") {
    return envelope([]);
  }
  if (
    request.method === "GET" &&
    /^\/workers\/scripts\/[^/]+\/(?:secrets|settings)$/.test(suffix)
  ) {
    return envelope(suffix.endsWith("/secrets") ? [] : {});
  }
  if (
    request.method === "GET" &&
    (suffix === "/workers/subdomain" || /^\/workers\/scripts\/[^/]+\/subdomain$/.test(suffix))
  ) {
    return envelope({ subdomain: "celld" });
  }
  if (
    request.method === "POST" &&
    /^\/workers\/scripts\/[^/]+\/subdomain$/.test(suffix)
  ) {
    return envelope({ subdomain: "celld" });
  }
  if (
    request.method === "PATCH" &&
    /^\/workers\/scripts\/[^/]+\/script-settings$/.test(suffix)
  ) {
    return envelope({});
  }

  return wranglerUnknown(request);
}

async function memberships(env: Env, principal: DeployPrincipal): Promise<Response> {
  const rows = await fleetEnvironments(env, principal);
  return envelope(rows.map((row) => ({
    id: `membership-${row.id}`,
    account: {
      id: row.id,
      name: `${row.fleet_name} / ${row.slug}`,
    },
  })));
}

async function accounts(env: Env, principal: DeployPrincipal): Promise<Response> {
  const rows = await fleetEnvironments(env, principal);
  return envelope(rows.map((row) => ({
    id: row.id,
    name: `${row.fleet_name} / ${row.slug}`,
  })));
}

async function fleetEnvironments(
  env: Env,
  principal: DeployPrincipal,
): Promise<Array<{ id: string; slug: string; fleet_name: string }>> {
  const rows = await env.DB.prepare(
    `SELECT environments.id, environments.slug, fleets.name AS fleet_name
       FROM environments
       JOIN fleets ON fleets.id = environments.fleet_id
      WHERE environments.fleet_id = ?
      ORDER BY environments.slug`,
  ).bind(principal.fleetId).all<{
    id: string;
    slug: string;
    fleet_name: string;
  }>();
  return rows.results;
}

async function uploadScript(
  request: Request,
  env: Env,
  principal: DeployPrincipal,
  environment: EnvironmentRow,
  scriptName: string,
): Promise<Response> {
  if (!validScriptName(scriptName)) {
    return cloudflareError(1002, "Invalid script name", 400);
  }
  const parsed = await parseUpload(request);
  if (parsed instanceof Response) return parsed;
  const { metadata, modules } = parsed;
  const migrationClasses = sqliteObjectClasses(metadata);
  if (!migrationClasses.ok) {
    return cloudflareError(1012, migrationClasses.error, 400);
  }
  const sqliteClasses = migrationClasses.classes;
  const preparedAssets = await prepareAssetDeployment(
    metadata,
    env,
    principal,
    environment,
    scriptName,
  );
  if (preparedAssets instanceof Response) return preparedAssets;
  if (!modules.length && !preparedAssets) {
    return cloudflareError(1003, "No modules or assets uploaded", 400);
  }
  const mainModule = typeof metadata.main_module === "string"
    ? canonicalModuleName(metadata.main_module)
    : null;
  if (
    modules.length > 0 &&
    (!mainModule || !modules.some((module) => module.name === mainModule))
  ) {
    return cloudflareError(1010, "Main module is missing from the upload", 400);
  }

  const normalizedMetadata = preparedAssets?.normalizedMetadata ?? metadata;
  const version = await deploymentVersion(
    normalizedMetadata,
    modules,
    preparedAssets?.indexBytes,
  );
  const existing = await env.DB.prepare(
    `SELECT deployments.id, deployments.script_name, deployments.version,
            deployments.status, deployments.created_at,
            environments.current_deployment_id = deployments.id
              AND deployments.status = 'deployed' AS is_current
       FROM deployments
       JOIN environments ON environments.id = deployments.environment_id
      WHERE deployments.environment_id = ?
        AND deployments.script_name = ?
        AND deployments.version = ?`,
  ).bind(environment.id, scriptName, version).first<DeploymentRow>();
  if (existing) {
    if (existing.is_current) {
      if (preparedAssets) {
        await discardUnusedAssetSession(env, preparedAssets);
      }
    } else if (preparedAssets) {
      await restageAssetDeployment(
        env,
        principal,
        environment,
        existing.id,
        preparedAssets,
      );
      existing.status = "queued";
    } else {
      const requeued = await env.DB.prepare(
        `UPDATE deployments
            SET status = 'queued', claimed_by_instance_id = NULL, started_at = NULL,
                completed_at = NULL, lease_expires_at = NULL, error = NULL
          WHERE id = ? AND status IN ('failed', 'deployed')`,
      ).bind(existing.id).run();
      if (requeued.meta.changes) existing.status = "queued";
    }
    if (existing.status === "queued") {
      await notifyDeployment(
        env,
        principal.fleetId,
        existing.id,
        environment.id,
        scriptName,
        version,
      );
    }
    const completed = await waitForDeployment(env, existing);
    return completed instanceof Response ? completed : uploadEnvelope(completed, metadata);
  }

  const deploymentId = crypto.randomUUID();
  const prefix = `deploy/${scriptName}/${version}`;
  const doClasses = durableObjectClasses(metadata);
  const requiredFeatures = [
    ...(preparedAssets ? ["assets-v1"] : []),
    ...(Array.isArray(normalizedMetadata.compatibility_flags) &&
        normalizedMetadata.compatibility_flags.includes("sqlite_vec")
      ? ["sqlite-vec-v1"]
      : []),
  ];
  const manifest = {
    schema_version: preparedAssets ? 2 : 1,
    version,
    script_name: scriptName,
    main_module: mainModule,
    do_classes: doClasses,
    sqlite_classes: sqliteClasses,
    modules: modules.map((module) => ({
      name: module.name,
      bytes: module.bytes.byteLength,
      sha256: module.sha256.slice(0, 16),
    })),
    ...(preparedAssets
      ? {
        assets: {
          index: "assets.json",
          sha256: preparedAssets.indexSha256,
          file_count: preparedAssets.fileCount,
          total_bytes: preparedAssets.totalBytes,
        },
      }
      : {}),
    ...(requiredFeatures.length ? { required_features: requiredFeatures } : {}),
    raw_metadata: normalizedMetadata,
  };
  const pointer = {
    script_name: scriptName,
    version,
    prefix,
    rollout: { percent: 100 },
  };
  const now = Date.now();
  const moduleRows: Array<{
    id: string;
    artifactKey: string;
    module: UploadModule;
  }> = [];
  const assetIndexArtifactKey = preparedAssets
    ? `fleets/${principal.fleetId}/environments/${environment.id}/deployments/${deploymentId}/assets-index`
    : null;

  if (preparedAssets && assetIndexArtifactKey) {
    await env.ARTIFACTS.put(assetIndexArtifactKey, preparedAssets.indexBytes, {
      httpMetadata: { contentType: "application/json" },
      customMetadata: {
        deploymentId,
        sha256: preparedAssets.indexSha256,
      },
    });
  }

  for (const module of modules) {
    const id = crypto.randomUUID();
    const artifactKey =
      `fleets/${principal.fleetId}/environments/${environment.id}/deployments/${deploymentId}/${id}`;
    await env.ARTIFACTS.put(artifactKey, module.bytes, {
      httpMetadata: module.contentType ? { contentType: module.contentType } : undefined,
      customMetadata: {
        deploymentId,
        moduleName: module.name,
        sha256: module.sha256,
      },
    });
    moduleRows.push({ id, artifactKey, module });
  }

  try {
    await env.DB.batch([
      env.DB.prepare(
        `INSERT INTO deployments (
           id, environment_id, created_by_user_id, script_name, version, status,
           manifest_json, pointer_json, wrangler_metadata_json, created_at,
           asset_session_id, asset_index_artifact_key, asset_index_sha256,
           asset_file_count, asset_total_bytes, artifact_state
         ) VALUES (?, ?, ?, ?, ?, 'queued', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      ).bind(
        deploymentId,
        environment.id,
        principal.userId,
        scriptName,
        version,
        JSON.stringify(manifest),
        JSON.stringify(pointer),
        JSON.stringify(normalizedMetadata),
        now,
        preparedAssets?.sessionId ?? null,
        assetIndexArtifactKey,
        preparedAssets?.indexSha256 ?? null,
        preparedAssets?.fileCount ?? null,
        preparedAssets?.totalBytes ?? null,
        preparedAssets ? "preparing" : "ready",
      ),
      ...moduleRows.map(({ id, artifactKey, module }) =>
        env.DB.prepare(
          `INSERT INTO deployment_modules (
             id, deployment_id, name, content_type, artifact_key, bytes, sha256
           ) VALUES (?, ?, ?, ?, ?, ?, ?)`,
        ).bind(
          id,
          deploymentId,
          module.name,
          module.contentType,
          artifactKey,
          module.bytes.byteLength,
          module.sha256,
        )
      ),
    ]);
    if (preparedAssets) {
      for (const chunk of chunkValues(preparedAssets.blobs, 80)) {
        await env.DB.batch(chunk.map((blob) =>
          env.DB.prepare(
            `INSERT INTO deployment_asset_blobs (
               deployment_id, sha256, bytes, artifact_key
             ) VALUES (?, ?, ?, ?)`,
          ).bind(
            deploymentId,
            blob.sha256,
            blob.bytes,
            blob.artifactKey,
          )
        ));
      }
      await env.DB.batch([
        env.DB.prepare(
          `UPDATE asset_upload_sessions
              SET status = 'consumed'
            WHERE id = ? AND status IN ('complete', 'consumed')`,
        ).bind(preparedAssets.sessionId),
        env.DB.prepare(
          `UPDATE deployments SET artifact_state = 'ready'
            WHERE id = ? AND artifact_state = 'preparing'`,
        ).bind(deploymentId),
      ]);
    }
  } catch (error) {
    await env.DB.prepare("DELETE FROM deployments WHERE id = ?").bind(deploymentId).run();
    await Promise.all(moduleRows.map(({ artifactKey }) => env.ARTIFACTS.delete(artifactKey)));
    if (assetIndexArtifactKey) await env.ARTIFACTS.delete(assetIndexArtifactKey);
    throw error;
  }

  logEvent("deployment_queued", {
    deployment_id: deploymentId,
    fleet_id: principal.fleetId,
    environment_id: environment.id,
    environment: environment.slug,
    script_name: scriptName,
    version,
    modules: modules.length,
    bytes: modules.reduce((sum, module) => sum + module.bytes.byteLength, 0),
    asset_files: preparedAssets?.fileCount ?? 0,
    asset_bytes: preparedAssets?.totalBytes ?? 0,
    asset_blobs: preparedAssets?.blobs.length ?? 0,
  });
  await notifyDeployment(
    env,
    principal.fleetId,
    deploymentId,
    environment.id,
    scriptName,
    version,
  );

  const completed = await waitForDeployment(env, {
    id: deploymentId,
    version,
    status: "queued",
    created_at: now,
  });
  return completed instanceof Response ? completed : uploadEnvelope(completed, metadata);
}

async function restageAssetDeployment(
  env: Env,
  principal: DeployPrincipal,
  environment: EnvironmentRow,
  deploymentId: string,
  assets: PreparedAssetDeployment,
): Promise<void> {
  const old = await env.DB.prepare(
    `SELECT artifact_key
       FROM deployment_asset_blobs
      WHERE deployment_id = ? AND artifact_key IS NOT NULL`,
  ).bind(deploymentId).all<{ artifact_key: string }>();
  const indexArtifactKey =
    `fleets/${principal.fleetId}/environments/${environment.id}/deployments/${deploymentId}/assets-index`;
  await env.ARTIFACTS.put(indexArtifactKey, assets.indexBytes, {
    httpMetadata: { contentType: "application/json" },
    customMetadata: {
      deploymentId,
      sha256: assets.indexSha256,
    },
  });
  const claimed = await env.DB.prepare(
    `UPDATE deployments
        SET artifact_state = 'preparing', asset_session_id = ?,
            asset_index_artifact_key = ?, asset_index_sha256 = ?,
            asset_file_count = ?, asset_total_bytes = ?
      WHERE id = ? AND status IN ('failed', 'deployed')`,
  ).bind(
    assets.sessionId,
    indexArtifactKey,
    assets.indexSha256,
    assets.fileCount,
    assets.totalBytes,
    deploymentId,
  ).run();
  if (!claimed.meta.changes) {
    await discardUnusedAssetSession(env, assets);
    return;
  }
  await env.DB.prepare(
    "DELETE FROM deployment_asset_blobs WHERE deployment_id = ?",
  ).bind(deploymentId).run();
  for (const chunk of chunkValues(assets.blobs, 80)) {
    await env.DB.batch(chunk.map((blob) =>
      env.DB.prepare(
        `INSERT INTO deployment_asset_blobs (
           deployment_id, sha256, bytes, artifact_key
         ) VALUES (?, ?, ?, ?)`,
      ).bind(deploymentId, blob.sha256, blob.bytes, blob.artifactKey)
    ));
  }
  await env.DB.batch([
    env.DB.prepare(
      `UPDATE asset_upload_sessions
          SET status = 'consumed'
        WHERE id = ? AND status IN ('complete', 'consumed')`,
    ).bind(assets.sessionId),
    env.DB.prepare(
      `UPDATE deployments
          SET status = 'queued', artifact_state = 'ready',
              claimed_by_instance_id = NULL, started_at = NULL,
              completed_at = NULL, lease_expires_at = NULL, error = NULL
          WHERE id = ? AND status IN ('failed', 'deployed')
            AND artifact_state = 'preparing'`,
    ).bind(deploymentId),
  ]);
  await Promise.allSettled(
    old.results.map((row) => env.ARTIFACTS.delete(row.artifact_key)),
  );
}

async function discardUnusedAssetSession(
  env: Env,
  assets: PreparedAssetDeployment,
): Promise<void> {
  await env.DB.prepare(
    `UPDATE asset_upload_sessions
        SET status = 'consumed'
      WHERE id = ? AND status IN ('complete', 'consumed')`,
  ).bind(assets.sessionId).run();
  await Promise.allSettled(
    assets.blobs.flatMap((blob) =>
      blob.artifactKey ? [env.ARTIFACTS.delete(blob.artifactKey)] : []
    ),
  );
}

async function notifyDeployment(
  env: Env,
  fleetId: string,
  deploymentId: string,
  environmentId: string,
  scriptName: string,
  version: string,
): Promise<void> {
  try {
    const presence = env.FLEET_PRESENCE.get(env.FLEET_PRESENCE.idFromName(fleetId));
    await presence.fetch("https://presence.internal/deployment", {
      method: "POST",
      body: JSON.stringify({
        type: "deployment",
        deployment_id: deploymentId,
        environment_id: environmentId,
        script_name: scriptName,
        version,
      }),
    });
  } catch (error) {
    // The D1 command is durable. Push only reduces latency and must never make
    // deployment acceptance depend on the advisory Durable Object.
    logEvent("deployment_push_unavailable", {
      deployment_id: deploymentId,
      error: error instanceof Error ? error.message.slice(0, 200) : "unknown",
    });
  }
}

async function waitForDeployment(
  env: Env,
  deployment: DeploymentRow,
): Promise<DeploymentRow | Response> {
  const deadline = Date.now() + applyTimeoutMs(env);
  while (true) {
    const row = await env.DB.prepare(
      "SELECT status, error FROM deployments WHERE id = ?",
    ).bind(deployment.id).first<{ status: string; error: string | null }>();
    if (!row) return cloudflareError(1013, "Deployment disappeared before it was applied.", 500);
    if (row.status === "deployed") return { ...deployment, status: row.status };
    if (row.status === "failed") {
      return cloudflareError(
        1014,
        `celld could not apply the deployment: ${row.error ?? "unknown runtime error"}`,
        502,
      );
    }
    if (Date.now() >= deadline) {
      // 409, not 503: Wrangler retries any 5xx three times, so a service-
      // unavailable status turns one 20-second wait into a silent minute.
      // Retrying cannot help — a node does not appear because we asked again.
      return cloudflareError(
        1015,
        "Deployment is queued, but no celld node applied it within 20 seconds. " +
          "Keep an enrolled `celld` process running, then rerun `wrangler deploy`.",
        409,
      );
    }
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
}

async function parseUpload(
  request: Request,
): Promise<{ metadata: Record<string, unknown>; modules: UploadModule[] } | Response> {
  if (!request.headers.get("Content-Type")?.toLowerCase().startsWith("multipart/form-data")) {
    return cloudflareError(1004, "Expected multipart/form-data", 400);
  }
  let form: FormData;
  try {
    form = await request.formData();
  } catch {
    return cloudflareError(1005, "Invalid multipart upload", 400);
  }

  const metadataPart = form.get("metadata");
  if (metadataPart === null) return cloudflareError(1006, "Missing metadata", 400);
  let metadataText: string;
  if (typeof metadataPart === "string") {
    metadataText = metadataPart;
  } else {
    metadataText = await metadataPart.text();
  }
  let metadata: Record<string, unknown>;
  try {
    const value = JSON.parse(metadataText);
    if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error();
    metadata = value;
  } catch {
    return cloudflareError(1007, "Invalid metadata JSON", 400);
  }

  const modules: UploadModule[] = [];
  const moduleNames = new Set<string>();
  let totalBytes = 0;
  for (const [field, value] of form.entries()) {
    if (field === "metadata" || typeof value === "string") continue;
    const name = canonicalModuleName(value.name || field);
    if (!name) return cloudflareError(1008, "Invalid module name", 400);
    if (moduleNames.has(name)) return cloudflareError(1011, "Duplicate module name", 400);
    moduleNames.add(name);
    const bytes = new Uint8Array(await value.arrayBuffer());
    totalBytes += bytes.byteLength;
    if (modules.length >= MAX_MODULES || totalBytes > MAX_MODULE_BYTES) {
      return cloudflareError(1009, "Deployment is too large", 413);
    }
    modules.push({
      name,
      contentType: value.type || null,
      bytes,
      sha256: await sha256Hex(bytes),
    });
  }
  return { metadata, modules };
}

async function getScript(
  env: Env,
  environmentId: string,
  scriptName: string,
): Promise<Response> {
  const deployment = await currentDeployment(env, environmentId);
  if (!deployment || deployment.script_name !== scriptName) {
    return cloudflareError(10090, "Worker not found", 404);
  }
  return envelope({
    id: scriptName,
    etag: deployment.version,
    handlers: ["fetch"],
    last_deployed_from: "wrangler",
  });
}

async function getService(
  env: Env,
  environmentId: string,
  scriptName: string,
): Promise<Response> {
  const deployment = await currentDeployment(env, environmentId);
  const current = deployment?.script_name === scriptName ? deployment : null;
  return envelope({
    id: scriptName,
    default_environment: {
      environment: "production",
      script: {
        id: scriptName,
        tag: current?.version ?? "",
        etag: current?.version ?? "",
        handlers: ["fetch"],
        migration_tag: "",
        last_deployed_from: "wrangler",
      },
    },
  });
}

async function listDeployments(
  env: Env,
  environmentId: string,
): Promise<Response> {
  const rows = await env.DB.prepare(
    `SELECT id, script_name, version, status, created_at
       FROM deployments
      WHERE environment_id = ?
      ORDER BY created_at DESC
      LIMIT 20`,
  ).bind(environmentId).all<DeploymentRow>();
  return envelope({
    deployments: rows.results.map((row) => ({
      id: row.id,
      source: "api",
      strategy: "percentage",
      created_on: new Date(row.created_at).toISOString(),
      versions: [{ version_id: row.id, percentage: 100 }],
      annotations: { "cells/status": row.status },
    })),
  });
}

// Cron triggers arrive on their own request, after the script upload, because
// that is how Wrangler models them: schedules belong to the script, not to a
// code version. Before this route existed `wranglerUnknown` answered it with a
// success envelope, so `wrangler deploy` reported cron triggers as deployed
// and celld never saw them.
//
// The schedule is written into the newest deployment's manifest, which is what
// a node reads. It does not mint a new version: the code is unchanged, and a
// version names the code.
async function putSchedules(
  request: Request,
  env: Env,
  principal: DeployPrincipal,
  environment: EnvironmentRow,
  scriptName: string,
): Promise<Response> {
  let body: unknown;
  try {
    body = await request.json();
  } catch {
    return cloudflareError(1013, "Schedules body is not JSON", 400);
  }
  if (!Array.isArray(body)) {
    return cloudflareError(1013, "Schedules body must be an array", 400);
  }
  // Wrangler sends `[{ "cron": "..." }]`; accept a bare string array too.
  const entries = body;
  const crons: string[] = [];
  for (const entry of entries) {
    const cron = typeof entry === "string"
      ? entry
      : typeof (entry as { cron?: unknown })?.cron === "string"
      ? (entry as { cron: string }).cron
      : null;
    if (cron === null) {
      return cloudflareError(1013, "Each schedule needs a `cron` string", 400);
    }
    // A shape check only. The engine owns cron semantics (celld_logic::cron)
    // and refusing to duplicate the parser here is deliberate: a second
    // implementation is a second set of answers.
    const trimmed = cron.trim();
    if (trimmed.split(/\s+/).length !== 5) {
      return cloudflareError(
        1013,
        `Cron expression ${JSON.stringify(cron)} must have 5 fields`,
        400,
      );
    }
    crons.push(trimmed);
  }

  const deployment = await env.DB.prepare(
    `SELECT id, script_name, version, status, created_at, manifest_json
       FROM deployments
      WHERE environment_id = ? AND script_name = ?
      ORDER BY created_at DESC
      LIMIT 1`,
  ).bind(environment.id, scriptName).first<DeploymentRow & { manifest_json: string }>();
  if (!deployment) {
    return cloudflareError(1001, "Script not found", 404);
  }

  const manifest = JSON.parse(deployment.manifest_json) as Record<string, unknown>;
  const features = new Set<string>(
    Array.isArray(manifest.required_features) ? manifest.required_features as string[] : [],
  );
  if (crons.length) {
    manifest.crons = crons;
    // Without the gate an older node loads the manifest, ignores `crons`, and
    // silently never fires — the quiet failure the feature list exists for.
    features.add("cron-v1");
  } else {
    delete manifest.crons;
    features.delete("cron-v1");
  }
  if (features.size) manifest.required_features = [...features].sort();
  else delete manifest.required_features;

  // Queued, not just rewritten. A node reads its schedule from the manifest in
  // the fleet bucket, and only applying the deployment puts it there. Wrangler
  // PUTs schedules after the upload has already been applied, so leaving the
  // row `deployed` leaves the agent's command feed empty and the crons in D1
  // alone: `wrangler deploy` reports the triggers and nothing ever fires them.
  // Requeuing also settles the race with an agent that is mid-`applying` and
  // holds the manifest without them.
  await env.DB.prepare(
    `UPDATE deployments
        SET manifest_json = ?, status = 'queued', claimed_by_instance_id = NULL,
            started_at = NULL, completed_at = NULL, lease_expires_at = NULL, error = NULL
      WHERE id = ?`,
  ).bind(JSON.stringify(manifest), deployment.id).run();

  logEvent("wrangler_schedules_set", {
    script_name: scriptName,
    deployment_id: deployment.id,
    cron_count: crons.length,
  });
  await notifyDeployment(
    env,
    principal.fleetId,
    deployment.id,
    environment.id,
    scriptName,
    deployment.version,
  );
  return envelope(crons.map((cron) => ({ cron })));
}

async function getSchedules(
  env: Env,
  environmentId: string,
  scriptName: string,
): Promise<Response> {
  const deployment = await env.DB.prepare(
    `SELECT manifest_json FROM deployments
      WHERE environment_id = ? AND script_name = ?
      ORDER BY created_at DESC
      LIMIT 1`,
  ).bind(environmentId, scriptName).first<{ manifest_json: string }>();
  if (!deployment) return cloudflareError(1001, "Script not found", 404);
  const manifest = JSON.parse(deployment.manifest_json) as { crons?: string[] };
  return envelope((manifest.crons ?? []).map((cron) => ({ cron })));
}

async function currentDeployment(
  env: Env,
  environmentId: string,
): Promise<DeploymentRow | null> {
  return await env.DB.prepare(
    `SELECT deployments.id, deployments.script_name, deployments.version,
            deployments.status, deployments.created_at
       FROM environments
       JOIN deployments ON deployments.id = COALESCE(
         environments.current_deployment_id,
         (
           SELECT fallback.id
             FROM deployments AS fallback
            WHERE fallback.environment_id = environments.id
              AND fallback.status = 'deployed'
            ORDER BY fallback.completed_at DESC, fallback.created_at DESC
            LIMIT 1
         )
       )
      WHERE environments.id = ? AND deployments.status = 'deployed'`,
  ).bind(environmentId).first<DeploymentRow>();
}

async function environmentForAccount(
  id: string,
  principal: DeployPrincipal,
  env: Env,
): Promise<EnvironmentRow | null> {
  return await env.DB.prepare(
    `SELECT id, fleet_id, slug
       FROM environments
      WHERE id = ? AND fleet_id = ?`,
  ).bind(id, principal.fleetId).first<EnvironmentRow>();
}

function durableObjectClasses(metadata: Record<string, unknown>): string[] {
  const bindings = Array.isArray(metadata.bindings) ? metadata.bindings : [];
  return bindings.flatMap((binding) => {
    if (
      binding && typeof binding === "object" &&
      (binding as Record<string, unknown>).type === "durable_object_namespace" &&
      typeof (binding as Record<string, unknown>).class_name === "string"
    ) {
      return [(binding as Record<string, unknown>).class_name as string];
    }
    return [];
  });
}

type SqliteObjectClasses =
  | { ok: true; classes: string[] }
  | { ok: false; error: string };

function sqliteObjectClasses(metadata: Record<string, unknown>): SqliteObjectClasses {
  const migrations = metadata.migrations;
  if (migrations === undefined) return { ok: true, classes: [] };
  if (!migrations || typeof migrations !== "object" || Array.isArray(migrations)) {
    return { ok: false, error: "Deployment migrations must be an object." };
  }
  const migration = migrations as Record<string, unknown>;
  const unsupported = Object.keys(migration).filter((key) =>
    key !== "old_tag" && key !== "new_tag" && key !== "steps"
  );
  if (unsupported.length) return unsupportedMigration(unsupported);
  for (const tag of ["old_tag", "new_tag"] as const) {
    const value = migration[tag];
    if (
      value !== undefined && value !== null &&
      (typeof value !== "string" || value.length === 0)
    ) {
      return {
        ok: false,
        error: `Deployment migrations.${tag} must be null or a non-empty string.`,
      };
    }
  }
  if (!Array.isArray(migration.steps)) {
    return { ok: false, error: "Deployment migrations.steps must be an array." };
  }
  const classes: string[] = [];
  const seen = new Set<string>();
  for (let index = 0; index < migration.steps.length; index++) {
    const value = migration.steps[index];
    if (!value || typeof value !== "object" || Array.isArray(value)) {
      return {
        ok: false,
        error: `Deployment migrations.steps[${index}] must be an object.`,
      };
    }
    const step = value as Record<string, unknown>;
    const unsupported = Object.keys(step).filter((key) => key !== "new_sqlite_classes");
    if (unsupported.length) return unsupportedMigration(unsupported);
    if (!Array.isArray(step.new_sqlite_classes)) {
      return {
        ok: false,
        error: `Deployment migrations.steps[${index}].new_sqlite_classes must be an array.`,
      };
    }
    for (let classIndex = 0; classIndex < step.new_sqlite_classes.length; classIndex++) {
      const className = step.new_sqlite_classes[classIndex];
      if (typeof className !== "string" || className.length === 0) {
        return {
          ok: false,
          error:
            `Deployment migrations.steps[${index}].new_sqlite_classes[${classIndex}] must be a non-empty string.`,
        };
      }
      if (seen.has(className)) {
        return {
          ok: false,
          error: `SQLite class ${JSON.stringify(className)} is introduced more than once.`,
        };
      }
      seen.add(className);
      classes.push(className);
    }
  }
  return { ok: true, classes };
}

function unsupportedMigration(keys: string[]): SqliteObjectClasses {
  return {
    ok: false,
    error: `Unsupported migration keys: ${keys.join(", ")}. ` +
      "Class rename, delete, transfer, and non-SQLite migration semantics need " +
      "an explicit persisted-state contract before deployment.",
  };
}

async function deploymentVersion(
  metadata: Record<string, unknown>,
  modules: UploadModule[],
  assetIndex?: Uint8Array,
): Promise<string> {
  const encoder = new TextEncoder();
  const chunks: Uint8Array[] = [];
  for (const module of [...modules].sort((left, right) => left.name.localeCompare(right.name))) {
    chunks.push(encoder.encode(module.name), new Uint8Array([0]), module.bytes);
  }
  chunks.push(encoder.encode(JSON.stringify(metadata)));
  if (assetIndex) {
    chunks.push(
      new Uint8Array([0]),
      encoder.encode("assets.json"),
      new Uint8Array([0]),
      assetIndex,
    );
  }
  const length = chunks.reduce((sum, chunk) => sum + chunk.byteLength, 0);
  const combined = new Uint8Array(length);
  let offset = 0;
  for (const chunk of chunks) {
    combined.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return (await sha256Hex(combined)).slice(0, 16);
}

async function sha256Hex(bytes: Uint8Array<ArrayBuffer>): Promise<string> {
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  return [...digest].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

function uploadEnvelope(deployment: DeploymentRow, metadata: Record<string, unknown>): Response {
  return envelope({
    id: deployment.id,
    number: 1,
    etag: deployment.version,
    deployment_id: deployment.id,
    metadata: { has_preview: false, cells_status: deployment.status },
    resources: { script: { etag: deployment.version }, bindings: [] },
    tag: metadata.migrations && typeof metadata.migrations === "object"
      ? (metadata.migrations as Record<string, unknown>).new_tag ?? null
      : null,
    startup_time_ms: 1,
    available_on_subdomain: false,
    handlers: ["fetch"],
  });
}

function validScriptName(value: string): boolean {
  return /^[a-z0-9][a-z0-9_-]{0,62}$/.test(value);
}

function validModuleName(value: string): boolean {
  return value.length > 0 && value.length <= 240 && !value.includes("\\") &&
    !value.startsWith("/") &&
    value.split("/").every((segment) => segment !== "" && segment !== "." && segment !== "..");
}

function canonicalModuleName(value: string): string | null {
  while (value.startsWith("./")) value = value.slice(2);
  return validModuleName(value) ? value : null;
}

function chunkValues<T>(values: T[], size: number): T[][] {
  const chunks: T[][] = [];
  for (let index = 0; index < values.length; index += size) {
    chunks.push(values.slice(index, index + size));
  }
  return chunks;
}

function wranglerUnknown(request: Request): Response {
  const url = new URL(request.url);
  logEvent("wrangler_unknown_request", {
    method: request.method,
    pathname: url.pathname,
    user_agent: request.headers.get("User-Agent"),
  });
  return envelope({});
}

function envelope(result: unknown, init: ResponseInit = {}): Response {
  return json({ success: true, errors: [], messages: [], result }, init);
}

function cloudflareError(code: number, message: string, status: number): Response {
  return json({
    success: false,
    errors: [{ code, message }],
    messages: [],
    result: null,
  }, { status });
}
