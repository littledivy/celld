/// <reference path="../worker-configuration.d.ts" />

import { beginGoogleLogin, currentUser, finishGoogleLogin, logout } from "./auth.ts";
import {
  approveInstanceClaim,
  browserClaim,
  browserClaimCode,
  cleanupAbandonedProvisioning,
  createInstanceClaim,
  fleetForUser,
  managedStorageBetaLimit,
  pollInstanceClaim,
} from "./activation.ts";
import { handleAgentRequest } from "./agent.ts";
import { mintDeployToken } from "./deploy_auth.ts";
import {
  beginCredentialRotation,
  cleanupAbandonedCredentialRotations,
  revokeInstallation,
} from "./credentials.ts";
import { changeManagedStorageContainment } from "./containment.ts";
import { connectPage, consolePage, consoleView, docsPage, operatorPage } from "./html.ts";
import { html, json } from "./http.ts";
import { configuredUsageAlertPolicy, ingestRecentR2Usage } from "./metering.ts";
import {
  acknowledgeUsageAlert,
  changeManagedStorageSuspension,
  invalidateLazyShadowGapSession,
  markLazyShadowCorpusAdded,
  operatorAllowed,
  readOperatorSummary,
} from "./operator.ts";
import { handleReleaseRequest } from "./releases.ts";
import { acknowledgeManagedStorageExport, startManagedStorageExport } from "./storage_export.ts";
import { handleWranglerRequest } from "./wrangler.ts";
export { FleetPresence } from "./presence.ts";

export default {
  async fetch(
    request: Request,
    env: Env,
    ctx?: ExecutionContext,
  ): Promise<Response> {
    try {
      return await route(request, env, ctx);
    } catch (error) {
      console.error(error);
      return json({ error: "internal_error" }, { status: 500 });
    }
  },
  scheduled(controller: ScheduledController, env: Env, ctx: ExecutionContext) {
    ctx.waitUntil(
      Promise.all([
        ingestRecentR2Usage(env, controller.scheduledTime),
        cleanupAbandonedProvisioning(env, controller.scheduledTime),
        cleanupAbandonedCredentialRotations(env, controller.scheduledTime),
      ]).then(() => undefined),
    );
  },
};

async function route(
  request: Request,
  env: Env,
  ctx?: ExecutionContext,
): Promise<Response> {
  const url = new URL(request.url);
  const pathClaimCode = browserClaimCode(url.pathname);
  const legacyClaimCode = url.pathname === "/control/connect" ? url.searchParams.get("code") : null;
  const claimCode = pathClaimCode ?? legacyClaimCode;
  const wranglerResponse = await handleWranglerRequest(request, env, ctx);
  if (wranglerResponse) return wranglerResponse;
  const agentResponse = await handleAgentRequest(request, env);
  if (agentResponse) return agentResponse;
  const releaseResponse = await handleReleaseRequest(request, env);
  if (releaseResponse) return releaseResponse;

  if (request.method === "GET" && url.pathname === "/healthz") {
    return json({ ok: true });
  }

  if (
    (request.method === "GET" || request.method === "HEAD") &&
    (url.pathname === "/docs" || url.pathname === "/quickstart")
  ) {
    const response = html(docsPage());
    return request.method === "HEAD"
      ? new Response(null, {
        status: response.status,
        statusText: response.statusText,
        headers: response.headers,
      })
      : response;
  }

  if (request.method === "GET" && url.pathname === "/auth/google") {
    return await beginGoogleLogin(request, env);
  }

  if (request.method === "GET" && url.pathname === "/control/google/callback") {
    return await finishGoogleLogin(request, env);
  }

  if (request.method === "POST" && url.pathname === "/auth/logout") {
    return await logout(request, env);
  }

  if (request.method === "GET" && url.pathname === "/api/session") {
    const user = await currentUser(request, env);
    return json({ user });
  }

  if (request.method === "POST" && url.pathname === "/api/instances/claims") {
    return await createInstanceClaim(request, env, ctx);
  }

  if (request.method === "POST" && url.pathname === "/api/instances/claims/token") {
    return await pollInstanceClaim(request, env, ctx);
  }

  if (request.method === "GET" && claimCode) {
    const [user, claim] = await Promise.all([
      currentUser(request, env),
      browserClaim(claimCode, env),
    ]);
    return html(connectPage(user, claim));
  }

  if (
    request.method === "POST" &&
    (pathClaimCode !== null || url.pathname === "/control/connect")
  ) {
    const user = await currentUser(request, env);
    if (!user) {
      const returnTo = `${url.pathname}${url.search}`;
      return Response.redirect(
        new URL(`/auth/google?return_to=${encodeURIComponent(returnTo)}`, request.url).toString(),
        303,
      );
    }
    return await approveInstanceClaim(request, env, user);
  }

  if (request.method === "GET" && url.pathname === "/control") {
    const user = await currentUser(request, env);
    const fleet = user ? await fleetForUser(env, user.id) : null;
    const deployToken = user && fleet
      ? await mintDeployToken(user.id, fleet.id, fleet.apiTokenVersion, env.SESSION_SECRET)
      : null;
    return html(
      consolePage(
        user,
        fleet,
        deployToken,
        url.searchParams.get("connected") === "1",
        consoleView(url.searchParams.get("view")),
      ),
    );
  }

  if (
    request.method === "POST" &&
    (url.pathname === "/control/storage/export/start" ||
      url.pathname === "/control/storage/export/ack")
  ) {
    const user = await currentUser(request, env);
    if (!user) {
      return Response.redirect(
        new URL(
          `/auth/google?return_to=${encodeURIComponent("/control?view=storage")}`,
          request.url,
        ).toString(),
        303,
      );
    }
    return url.pathname.endsWith("/start")
      ? await startManagedStorageExport(request, env, user)
      : await acknowledgeManagedStorageExport(request, env, user);
  }

  if (
    (request.method === "GET" && url.pathname === "/control/operator") ||
    (request.method === "POST" && url.pathname === "/control/operator/alerts/ack") ||
    (request.method === "POST" && url.pathname === "/control/operator/fleets/suspend") ||
    (request.method === "POST" && url.pathname === "/control/operator/fleets/resume") ||
    (request.method === "POST" && url.pathname === "/control/operator/fleets/contain") ||
    (request.method === "POST" && url.pathname === "/control/operator/fleets/contain/retry") ||
    (request.method === "POST" && url.pathname === "/control/operator/lazy-shadow/corpus") ||
    (request.method === "POST" && url.pathname === "/control/operator/lazy-shadow/gap")
  ) {
    const user = await currentUser(request, env);
    if (!user) {
      return Response.redirect(
        new URL(
          `/auth/google?return_to=${encodeURIComponent("/control/operator")}`,
          request.url,
        ).toString(),
        303,
      );
    }
    if (!operatorAllowed(user, env.CMCP_OPERATOR_ALLOWLIST)) {
      return json({ error: "not_found" }, { status: 404 });
    }
    if (request.method === "POST") {
      if (url.pathname === "/control/operator/fleets/suspend") {
        return await changeManagedStorageSuspension(request, env, user, "suspend");
      }
      if (url.pathname === "/control/operator/fleets/resume") {
        return await changeManagedStorageSuspension(request, env, user, "resume");
      }
      if (url.pathname === "/control/operator/fleets/contain") {
        return await changeManagedStorageContainment(request, env, user, "start");
      }
      if (url.pathname === "/control/operator/fleets/contain/retry") {
        return await changeManagedStorageContainment(request, env, user, "retry");
      }
      if (url.pathname === "/control/operator/lazy-shadow/corpus") {
        return await markLazyShadowCorpusAdded(request, env, user);
      }
      if (url.pathname === "/control/operator/lazy-shadow/gap") {
        return await invalidateLazyShadowGapSession(request, env, user);
      }
      return await acknowledgeUsageAlert(request, env, user);
    }
    const alertPolicy = configuredUsageAlertPolicy(env);
    if (!alertPolicy) throw new Error("managed storage alert policy is not configured");
    return html(
      operatorPage(
        user,
        await readOperatorSummary(
          env.DB,
          managedStorageBetaLimit(env.MANAGED_STORAGE_BETA_MAX_FLEETS),
          alertPolicy,
        ),
      ),
    );
  }

  const installationAction = url.pathname.match(
    /^\/control\/installations\/([A-Za-z0-9_-]{8,100})\/(rotate|revoke)$/,
  );
  if (request.method === "POST" && installationAction) {
    const user = await currentUser(request, env);
    if (!user) {
      return Response.redirect(
        new URL(
          `/auth/google?return_to=${encodeURIComponent("/control?view=installations")}`,
          request.url,
        ).toString(),
        303,
      );
    }
    const installationId = installationAction[1];
    return installationAction[2] === "rotate"
      ? await beginCredentialRotation(request, env, user, installationId)
      : await revokeInstallation(request, env, user, installationId);
  }

  return json({ error: "not_found" }, { status: 404 });
}
