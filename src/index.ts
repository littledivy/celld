/// <reference path="../worker-configuration.d.ts" />

import { beginGoogleLogin, currentUser, finishGoogleLogin, logout } from "./auth.ts";
import {
  approveInstanceClaim,
  browserClaim,
  browserClaimCode,
  createInstanceClaim,
  fleetForUser,
  pollInstanceClaim,
} from "./activation.ts";
import { handleAgentRequest } from "./agent.ts";
import { mintDeployToken } from "./deploy_auth.ts";
import { connectPage, consolePage, consoleView } from "./html.ts";
import { json } from "./http.ts";
import { ingestRecentR2Usage } from "./metering.ts";
import { handleReleaseRequest } from "./releases.ts";
import { handleWranglerRequest } from "./wrangler.ts";
export { FleetPresence } from "./presence.ts";

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    try {
      return await route(request, env);
    } catch (error) {
      console.error(error);
      return json({ error: "internal_error" }, { status: 500 });
    }
  },
  scheduled(controller: ScheduledController, env: Env, ctx: ExecutionContext) {
    ctx.waitUntil(ingestRecentR2Usage(env, controller.scheduledTime));
  },
};

async function route(request: Request, env: Env): Promise<Response> {
  const url = new URL(request.url);
  const pathClaimCode = browserClaimCode(url.pathname);
  const legacyClaimCode = url.pathname === "/control/connect" ? url.searchParams.get("code") : null;
  const claimCode = pathClaimCode ?? legacyClaimCode;
  const wranglerResponse = await handleWranglerRequest(request, env);
  if (wranglerResponse) return wranglerResponse;
  const agentResponse = await handleAgentRequest(request, env);
  if (agentResponse) return agentResponse;
  const releaseResponse = await handleReleaseRequest(request, env);
  if (releaseResponse) return releaseResponse;

  if (request.method === "GET" && url.pathname === "/healthz") {
    return json({ ok: true });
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
    return await createInstanceClaim(request, env);
  }

  if (request.method === "POST" && url.pathname === "/api/instances/claims/token") {
    return await pollInstanceClaim(request, env);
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

  return json({ error: "not_found" }, { status: 404 });
}

function html(body: string): Response {
  return new Response(body, {
    headers: {
      "Content-Type": "text/html; charset=utf-8",
      "Cache-Control": "no-store",
      "Content-Security-Policy": "default-src 'none'; img-src https://lh3.googleusercontent.com; " +
        "style-src 'unsafe-inline'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
      "Referrer-Policy": "no-referrer",
      "X-Content-Type-Options": "nosniff",
    },
  });
}
