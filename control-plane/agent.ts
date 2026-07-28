/// <reference path="../worker-configuration.d.ts" />

import { sha256 } from "./crypto.ts";
import {
  acknowledgeCredentialHandoff,
  nextCredentialRotation,
  revokeAgentInstallation,
} from "./credentials.ts";
import { mintDeployToken } from "./deploy_auth.ts";
import { json, logEvent } from "./http.ts";

const COMMAND_LEASE_MS = 5 * 60 * 1000;

export interface AgentPrincipal {
  instanceId: string;
  fleetId: string;
  environmentId: string;
}

interface DeploymentCommandRow {
  id: string;
  script_name: string;
  version: string;
  manifest_json: string;
  pointer_json: string;
  lease_expires_at: number;
  asset_index_artifact_key: string | null;
  asset_index_sha256: string | null;
  asset_file_count: number | null;
  asset_total_bytes: number | null;
}

export async function handleAgentRequest(
  request: Request,
  env: Env,
): Promise<Response | null> {
  const url = new URL(request.url);
  if (!url.pathname.startsWith("/api/agent/")) return null;

  const revocationRequest = request.method === "POST" &&
    url.pathname === "/api/agent/credentials/revoke";
  // A revoked token remains usable only for an idempotent retry of the exact
  // revoke operation. This closes the lost-response window without restoring
  // access to presence, commands, deployment artifacts, or credential APIs.
  const principal = await agentPrincipal(request, env, revocationRequest);
  if (!principal) return json({ error: "unauthorized" }, { status: 401 });
  if (!revocationRequest) {
    await env.DB.prepare(
      "UPDATE instances SET last_seen_at = ? WHERE id = ?",
    ).bind(Date.now(), principal.instanceId).run();
  }

  if (request.method === "GET" && url.pathname === "/api/agent/presence") {
    return connectPresence(request, env, principal);
  }
  if (request.method === "POST" && url.pathname === "/api/agent/heartbeat") {
    return heartbeat(env, principal);
  }
  if (
    request.method === "POST" &&
    url.pathname === "/api/agent/credentials/ack"
  ) {
    return acknowledgeCredential(request, env, principal);
  }
  if (
    request.method === "POST" &&
    url.pathname === "/api/agent/credentials/next"
  ) {
    return nextCredentialRotation(env, principal);
  }
  if (
    request.method === "POST" &&
    url.pathname === "/api/agent/credentials/revoke"
  ) {
    return revokeCredential(request, env, principal);
  }
  if (request.method === "POST" && url.pathname === "/api/agent/commands/next") {
    return nextCommand(request, env, principal);
  }
  if (request.method === "POST" && url.pathname === "/api/agent/deploy-token") {
    return deployToken(request, env, principal);
  }

  const moduleMatch = url.pathname.match(
    /^\/api\/agent\/deployments\/([^/]+)\/modules\/([^/]+)$/,
  );
  if (request.method === "GET" && moduleMatch) {
    return deploymentModule(
      env,
      principal,
      decodeURIComponent(moduleMatch[1]),
      decodeURIComponent(moduleMatch[2]),
    );
  }

  const assetIndexMatch = url.pathname.match(
    /^\/api\/agent\/deployments\/([^/]+)\/assets\/index$/,
  );
  if (request.method === "GET" && assetIndexMatch) {
    return deploymentAssetIndex(
      env,
      principal,
      decodeURIComponent(assetIndexMatch[1]),
    );
  }

  const assetBlobMatch = url.pathname.match(
    /^\/api\/agent\/deployments\/([^/]+)\/assets\/blobs\/([0-9a-f]{64})$/,
  );
  if (request.method === "GET" && assetBlobMatch) {
    return deploymentAssetBlob(
      env,
      principal,
      decodeURIComponent(assetBlobMatch[1]),
      assetBlobMatch[2],
    );
  }

  const completeMatch = url.pathname.match(/^\/api\/agent\/commands\/([^/]+)\/complete$/);
  if (request.method === "POST" && completeMatch) {
    return completeCommand(
      request,
      env,
      principal,
      decodeURIComponent(completeMatch[1]),
    );
  }

  return json({ error: "not_found" }, { status: 404 });
}

async function revokeCredential(
  request: Request,
  env: Env,
  principal: AgentPrincipal,
): Promise<Response> {
  let body: { installation_id?: unknown };
  try {
    body = await request.json();
  } catch {
    return json({ error: "invalid_json" }, { status: 400 });
  }
  if (body.installation_id !== principal.instanceId) {
    return json({ error: "installation_confirmation_mismatch" }, { status: 400 });
  }
  try {
    await revokeAgentInstallation(env, principal);
  } catch (error) {
    console.error("Managed installation credential revocation failed", {
      installation_id: principal.instanceId,
      error: error instanceof Error ? error.message : String(error),
    });
    return json({ error: "credential_revocation_failed" }, { status: 502 });
  }
  return json({ ok: true });
}

async function acknowledgeCredential(
  request: Request,
  env: Env,
  principal: AgentPrincipal,
): Promise<Response> {
  let body: { handoff_id?: unknown };
  try {
    body = await request.json();
  } catch {
    return json({ error: "invalid_json" }, { status: 400 });
  }
  const handoffId = typeof body.handoff_id === "string" &&
      /^[A-Za-z0-9_-]{8,240}$/.test(body.handoff_id)
    ? body.handoff_id
    : null;
  if (!handoffId) return json({ error: "invalid_handoff_id" }, { status: 400 });
  try {
    await acknowledgeCredentialHandoff(env, principal, handoffId);
  } catch (error) {
    console.error("Managed storage credential acknowledgement failed", {
      installation_id: principal.instanceId,
      error: error instanceof Error ? error.message : String(error),
    });
    return json({ error: "credential_acknowledgement_failed" }, { status: 502 });
  }
  return json({ ok: true });
}

async function connectPresence(
  request: Request,
  env: Env,
  principal: AgentPrincipal,
): Promise<Response> {
  if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
    return json({ error: "upgrade_required" }, { status: 426 });
  }
  const nodeSessionId = new URL(request.url).searchParams.get("node_session_id");
  const advertise = new URL(request.url).searchParams.get("advertise");
  const listen = new URL(request.url).searchParams.get("listen");
  if (
    !nodeSessionId || !/^[A-Za-z0-9_-]{8,100}$/.test(nodeSessionId) ||
    !advertise || advertise.length > 200 ||
    !listen || listen.length > 200
  ) {
    return json({ error: "invalid_node_session" }, { status: 400 });
  }
  const capabilities = parseCapabilities(
    request.headers.get("X-Cells-Capabilities"),
  );
  await env.DB.prepare(
    `UPDATE instances
        SET version = ?, capabilities_json = ?, last_seen_at = ?
      WHERE id = ?`,
  ).bind(
    request.headers.get("X-Cells-Version")?.slice(0, 80) ?? "unknown",
    JSON.stringify(capabilities),
    Date.now(),
    principal.instanceId,
  ).run();
  const stub = env.FLEET_PRESENCE.get(env.FLEET_PRESENCE.idFromName(principal.fleetId));
  const headers = presenceHeaders(
    request.headers,
    principal,
    nodeSessionId,
    advertise,
    listen,
  );
  return await stub.fetch("https://presence.internal/connect", { headers });
}

export function presenceHeaders(
  source: Headers,
  principal: AgentPrincipal,
  nodeSessionId: string,
  advertise: string,
  listen: string,
): Headers {
  const headers = new Headers(source);
  headers.delete("Authorization");
  headers.set("X-Cells-Fleet", principal.fleetId);
  headers.set("X-Cells-Node-Session", nodeSessionId);
  headers.set("X-Cells-Installation", principal.instanceId);
  headers.set("X-Cells-Environment", principal.environmentId);
  headers.set("X-Cells-Advertise", advertise);
  headers.set("X-Cells-Listen", listen);
  headers.set("X-Cells-Version", source.get("X-Cells-Version") ?? "unknown");
  headers.set(
    "X-Cells-Capabilities",
    parseCapabilities(source.get("X-Cells-Capabilities")).join(","),
  );
  copyBoundedPresenceHeader(headers, source, "X-Cells-Hostname", 100);
  copyBoundedPresenceHeader(headers, source, "X-Cells-OS", 40);
  copyBoundedPresenceHeader(headers, source, "X-Cells-Arch", 40);
  return headers;
}

function copyBoundedPresenceHeader(
  target: Headers,
  source: Headers,
  name: string,
  maximum: number,
): void {
  const value = source.get(name)?.trim();
  if (value && value.length <= maximum) {
    target.set(name, value);
  } else {
    target.delete(name);
  }
}

function parseCapabilities(value: string | null): string[] {
  if (!value || value.length > 1_000) return [];
  return [
    ...new Set(
      value.split(",")
        .map((capability) => capability.trim())
        .filter((capability) => /^[a-z0-9](?:[a-z0-9-]{0,62}[a-z0-9])?$/.test(capability)),
    ),
  ].sort();
}

export async function agentPrincipal(
  request: Request,
  env: Env,
  includeRevoked = false,
): Promise<AgentPrincipal | null> {
  const token = request.headers.get("Authorization")?.match(/^Bearer\s+(.+)$/i)?.[1];
  if (!token) return null;
  const tokenHash = await sha256(token);
  return await env.DB.prepare(
    `SELECT id AS instanceId, fleet_id AS fleetId, environment_id AS environmentId
       FROM instances
      WHERE (? = 1 OR credential_status != 'revoked')
        AND (token_hash = ? OR pending_token_hash = ?)`,
  ).bind(includeRevoked ? 1 : 0, tokenHash, tokenHash).first<AgentPrincipal>();
}

/// Vend a deploy token to an already-enrolled node.
///
/// Until this existed the token could only be read off the /control page
/// after a Google sign-in, so an agent that had got a fleet running still
/// could not ship to it: `wrangler deploy` demands a CLOUDFLARE_API_TOKEN
/// and nothing could produce one. That was the second, unexitable auth wall
/// in wiki/agent-setup-friction-2026-07-27.md.
///
/// This grants no new capability. An enrolled node already holds the fleet's
/// bucket credential and already writes deployment objects into the bucket
/// itself (see apply_deployment in celld's control_plane.rs), so it can
/// deploy with or without this token. What the token buys is doing it
/// through wrangler, the way the docs describe.
async function deployToken(
  request: Request,
  env: Env,
  principal: AgentPrincipal,
): Promise<Response> {
  const fleet = await env.DB.prepare(
    "SELECT owner_user_id, api_token_version FROM fleets WHERE id = ?",
  ).bind(principal.fleetId).first<
    { owner_user_id: string; api_token_version: number }
  >();
  if (!fleet) return json({ error: "fleet not found" }, { status: 404 });
  const token = await mintDeployToken(
    fleet.owner_user_id,
    principal.fleetId,
    fleet.api_token_version,
    env.SESSION_SECRET,
  );
  logEvent("agent_deploy_token_issued", {
    instance_id: principal.instanceId,
    fleet_id: principal.fleetId,
  });
  return json({
    token,
    account_id: principal.environmentId,
    api_base_url: new URL(request.url).origin + "/client/v4",
  });
}

async function heartbeat(env: Env, principal: AgentPrincipal): Promise<Response> {
  const peers = await env.DB.prepare(
    `SELECT id, name, platform, version, last_seen_at
       FROM instances
      WHERE environment_id = ? AND id != ? AND last_seen_at > ?
      ORDER BY name, id`,
  ).bind(
    principal.environmentId,
    principal.instanceId,
    Date.now() - 90_000,
  ).all<{
    id: string;
    name: string | null;
    platform: string | null;
    version: string | null;
    last_seen_at: number;
  }>();
  const queued = await env.DB.prepare(
    `SELECT COUNT(*) AS count
       FROM deployments
      WHERE environment_id = ? AND (
        status = 'queued' OR (status = 'applying' AND lease_expires_at < ?)
      )`,
  ).bind(principal.environmentId, Date.now()).first<{ count: number }>();
  return json({
    ok: true,
    instance_id: principal.instanceId,
    fleet_id: principal.fleetId,
    environment_id: principal.environmentId,
    peers: peers.results,
    queued_commands: queued?.count ?? 0,
  });
}

async function nextCommand(
  request: Request,
  env: Env,
  principal: AgentPrincipal,
): Promise<Response> {
  const now = Date.now();
  for (let attempt = 0; attempt < 3; attempt++) {
    const candidate = await env.DB.prepare(
      `SELECT id
         FROM deployments
        WHERE environment_id = ? AND (
          status = 'queued' OR (status = 'applying' AND lease_expires_at < ?)
        ) AND artifact_state = 'ready'
        ORDER BY created_at
        LIMIT 1`,
    ).bind(principal.environmentId, now).first<{ id: string }>();
    if (!candidate) return new Response(null, { status: 204 });

    const leaseExpiresAt = now + COMMAND_LEASE_MS;
    const claimed = await env.DB.prepare(
      `UPDATE deployments
          SET status = 'applying', claimed_by_instance_id = ?, started_at = COALESCE(started_at, ?),
              lease_expires_at = ?, error = NULL
        WHERE id = ? AND environment_id = ? AND (
          status = 'queued' OR (status = 'applying' AND lease_expires_at < ?)
        ) AND artifact_state = 'ready'`,
    ).bind(
      principal.instanceId,
      now,
      leaseExpiresAt,
      candidate.id,
      principal.environmentId,
      now,
    ).run();
    if (!claimed.meta.changes) continue;

    const deployment = await env.DB.prepare(
      `SELECT id, script_name, version, manifest_json, pointer_json, lease_expires_at,
              asset_index_artifact_key, asset_index_sha256, asset_file_count,
              asset_total_bytes
         FROM deployments
        WHERE id = ?`,
    ).bind(candidate.id).first<DeploymentCommandRow>();
    if (!deployment) throw new Error(`Claimed deployment ${candidate.id} disappeared`);
    const modules = await env.DB.prepare(
      `SELECT id, name, content_type, bytes, sha256
         FROM deployment_modules
        WHERE deployment_id = ?
        ORDER BY name`,
    ).bind(deployment.id).all<{
      id: string;
      name: string;
      content_type: string | null;
      bytes: number;
      sha256: string;
    }>();
    const base = new URL(request.url).origin;

    logEvent("deployment_claimed", {
      deployment_id: deployment.id,
      instance_id: principal.instanceId,
      environment_id: principal.environmentId,
      script_name: deployment.script_name,
      version: deployment.version,
      lease_expires_at: deployment.lease_expires_at,
    });
    return json({
      command: {
        id: deployment.id,
        type: "deploy",
        lease_expires_at: deployment.lease_expires_at,
        deployment: {
          script_name: deployment.script_name,
          version: deployment.version,
          manifest: JSON.parse(deployment.manifest_json),
          pointer: JSON.parse(deployment.pointer_json),
          modules: modules.results.map((module) => ({
            ...module,
            download_url: `${base}/api/agent/deployments/${
              encodeURIComponent(deployment.id)
            }/modules/${encodeURIComponent(module.id)}`,
          })),
          ...(deployment.asset_index_artifact_key
            ? {
              assets: {
                index_download_url: `${base}/api/agent/deployments/${
                  encodeURIComponent(deployment.id)
                }/assets/index`,
                blob_download_base_url: `${base}/api/agent/deployments/${
                  encodeURIComponent(deployment.id)
                }/assets/blobs`,
                sha256: deployment.asset_index_sha256,
                file_count: deployment.asset_file_count,
                total_bytes: deployment.asset_total_bytes,
              },
            }
            : {}),
        },
      },
    });
  }
  return new Response(null, { status: 204 });
}

async function deploymentModule(
  env: Env,
  principal: AgentPrincipal,
  deploymentId: string,
  moduleId: string,
): Promise<Response> {
  const module = await env.DB.prepare(
    `SELECT deployment_modules.artifact_key, deployment_modules.content_type,
            deployment_modules.sha256, deployment_modules.bytes
       FROM deployment_modules
       JOIN deployments ON deployments.id = deployment_modules.deployment_id
      WHERE deployment_modules.id = ? AND deployments.id = ?
        AND deployments.environment_id = ?`,
  ).bind(moduleId, deploymentId, principal.environmentId).first<{
    artifact_key: string;
    content_type: string | null;
    sha256: string;
    bytes: number;
  }>();
  if (!module) return json({ error: "not_found" }, { status: 404 });
  const object = await env.ARTIFACTS.get(module.artifact_key);
  if (!object) return json({ error: "artifact_missing" }, { status: 502 });
  const headers = new Headers({
    "Cache-Control": "private, max-age=60",
    "Content-Length": String(module.bytes),
    "ETag": `"${module.sha256}"`,
  });
  headers.set("Content-Type", module.content_type ?? "application/octet-stream");
  return new Response(object.body, { headers });
}

async function deploymentAssetIndex(
  env: Env,
  principal: AgentPrincipal,
  deploymentId: string,
): Promise<Response> {
  const deployment = await env.DB.prepare(
    `SELECT asset_index_artifact_key, asset_index_sha256
       FROM deployments
      WHERE id = ? AND environment_id = ?`,
  ).bind(deploymentId, principal.environmentId).first<{
    asset_index_artifact_key: string | null;
    asset_index_sha256: string | null;
  }>();
  if (!deployment?.asset_index_artifact_key || !deployment.asset_index_sha256) {
    return json({ error: "not_found" }, { status: 404 });
  }
  const object = await env.ARTIFACTS.get(deployment.asset_index_artifact_key);
  if (!object) return json({ error: "asset_index_missing" }, { status: 502 });
  return new Response(object.body, {
    headers: {
      "Cache-Control": "private, max-age=60",
      "Content-Type": "application/json",
      "ETag": `"${deployment.asset_index_sha256}"`,
    },
  });
}

async function deploymentAssetBlob(
  env: Env,
  principal: AgentPrincipal,
  deploymentId: string,
  sha256: string,
): Promise<Response> {
  const blob = await env.DB.prepare(
    `SELECT deployment_asset_blobs.artifact_key, deployment_asset_blobs.bytes
       FROM deployment_asset_blobs
       JOIN deployments ON deployments.id = deployment_asset_blobs.deployment_id
      WHERE deployment_asset_blobs.deployment_id = ?
        AND deployment_asset_blobs.sha256 = ?
        AND deployments.environment_id = ?`,
  ).bind(deploymentId, sha256, principal.environmentId).first<{
    artifact_key: string | null;
    bytes: number;
  }>();
  if (!blob) return json({ error: "not_found" }, { status: 404 });
  if (!blob.artifact_key) {
    return json({ error: "asset_blob_expected_in_fleet_bucket" }, { status: 409 });
  }
  const object = await env.ARTIFACTS.get(blob.artifact_key);
  if (!object) return json({ error: "asset_blob_missing" }, { status: 502 });
  return new Response(object.body, {
    headers: {
      "Cache-Control": "private, max-age=60",
      "Content-Length": String(blob.bytes),
      "Content-Type": "application/octet-stream",
      "ETag": `"${sha256}"`,
    },
  });
}

async function completeCommand(
  request: Request,
  env: Env,
  principal: AgentPrincipal,
  deploymentId: string,
): Promise<Response> {
  let body: { success?: unknown; error?: unknown };
  try {
    body = await request.json();
  } catch {
    return json({ error: "invalid_json" }, { status: 400 });
  }
  if (typeof body.success !== "boolean") {
    return json({ error: "invalid_result" }, { status: 400 });
  }
  const error = typeof body.error === "string" ? body.error.slice(0, 2_000) : null;
  const now = Date.now();
  const deployment = await env.DB.prepare(
    `SELECT deployments.asset_session_id, deployments.asset_index_artifact_key,
            environments.fleet_id
       FROM deployments
       JOIN environments ON environments.id = deployments.environment_id
      WHERE deployments.id = ? AND deployments.environment_id = ?`,
  ).bind(deploymentId, principal.environmentId).first<{
    asset_session_id: string | null;
    asset_index_artifact_key: string | null;
    fleet_id: string;
  }>();
  const completion = env.DB.prepare(
    `UPDATE deployments
        SET status = ?, completed_at = ?, lease_expires_at = NULL, error = ?
      WHERE id = ? AND environment_id = ? AND claimed_by_instance_id = ?
        AND status = 'applying'`,
  ).bind(
    body.success ? "deployed" : "failed",
    now,
    body.success ? null : error ?? "celld reported deployment failure",
    deploymentId,
    principal.environmentId,
    principal.instanceId,
  );
  const activate = env.DB.prepare(
    `UPDATE environments
        SET current_deployment_id = ?
      WHERE id = ? AND EXISTS (
        SELECT 1
          FROM deployments
         WHERE id = ? AND environment_id = ?
           AND claimed_by_instance_id = ? AND status = 'deployed'
      )`,
  ).bind(
    deploymentId,
    principal.environmentId,
    deploymentId,
    principal.environmentId,
    principal.instanceId,
  );
  let result: D1Result;
  if (body.success && deployment?.asset_session_id) {
    // D1 batch is transactional. Never make "deployed" visible before its
    // Wrangler aliases are durable-reuse eligible, or an alias write failure
    // would turn the agent's retry into an unrepairable 409.
    const completed = await env.DB.batch([
      env.DB.prepare(
        `INSERT INTO asset_blobs (
           fleet_id, wrangler_hash, bytes, content_type, sha256,
           durable_at, last_used_at
         )
         SELECT ?, wrangler_hash, bytes, content_type, sha256, ?, ?
           FROM asset_upload_blobs
          WHERE session_id = ? AND sha256 IS NOT NULL
          ON CONFLICT (fleet_id, wrangler_hash) DO UPDATE SET
            bytes = excluded.bytes,
            content_type = excluded.content_type,
            sha256 = excluded.sha256,
            durable_at = excluded.durable_at,
            last_used_at = excluded.last_used_at`,
      ).bind(
        deployment.fleet_id,
        now,
        now,
        deployment.asset_session_id,
      ),
      completion,
      activate,
    ]);
    result = completed[1];
  } else if (body.success) {
    const completed = await env.DB.batch([completion, activate]);
    result = completed[0];
  } else {
    result = await completion.run();
  }
  if (!result.meta.changes) {
    return json({ error: "command_not_claimed" }, { status: 409 });
  }
  if (body.success && deployment) {
    try {
      const presence = env.FLEET_PRESENCE.get(
        env.FLEET_PRESENCE.idFromName(deployment.fleet_id),
      );
      await presence.fetch("https://presence.internal/deployment", {
        method: "POST",
        body: JSON.stringify({
          type: "deployment_current",
          deployment_id: deploymentId,
          environment_id: principal.environmentId,
        }),
      });
    } catch (pushError) {
      // The pointer is already durable in the fleet bucket. A missed push
      // only delays convergence until restart; it cannot roll back current.
      logEvent("deployment_current_push_unavailable", {
        deployment_id: deploymentId,
        error: pushError instanceof Error ? pushError.message.slice(0, 200) : "unknown",
      });
    }
  }
  if (deployment?.asset_session_id) {
    if (body.success) {
      const staged = await env.DB.prepare(
        `SELECT artifact_key
           FROM asset_upload_blobs
          WHERE session_id = ? AND artifact_key IS NOT NULL`,
      ).bind(deployment.asset_session_id).all<{ artifact_key: string }>();
      const keys = [
        ...staged.results.map((row) => row.artifact_key),
        ...(deployment.asset_index_artifact_key ? [deployment.asset_index_artifact_key] : []),
      ];
      const deleted = await Promise.allSettled(keys.map((key) => env.ARTIFACTS.delete(key)));
      const failures = deleted.filter((item) => item.status === "rejected").length;
      if (failures > 0) {
        logEvent("deployment_asset_staging_cleanup_failed", {
          deployment_id: deploymentId,
          failures,
          attempted: keys.length,
        });
      }
    } else {
      // A failed apply may mean a supposedly durable BYO object was removed.
      // Re-requesting every hash in the failed session is conservative and
      // keeps the next Wrangler retry self-healing.
      await env.DB.prepare(
        `DELETE FROM asset_blobs
          WHERE fleet_id = ? AND wrangler_hash IN (
            SELECT wrangler_hash FROM asset_upload_blobs WHERE session_id = ?
          )`,
      ).bind(deployment.fleet_id, deployment.asset_session_id).run();
    }
  }
  logEvent("deployment_completed", {
    deployment_id: deploymentId,
    instance_id: principal.instanceId,
    environment_id: principal.environmentId,
    success: body.success,
    error: body.success ? null : error,
    completed_at: now,
  });
  return json({ ok: true, status: body.success ? "deployed" : "failed" });
}
