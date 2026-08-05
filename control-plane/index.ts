/// <reference path="../worker-configuration.d.ts" />

import { beginGoogleLogin, currentUser, finishGoogleLogin, logout } from "./auth.ts";
import {
  approveInstanceClaim,
  browserClaim,
  browserClaimCode,
  cleanupAbandonedProvisioning,
  createInstanceClaim,
  fleetForUser,
  pollInstanceClaim,
} from "./activation.ts";
import { handleAgentRequest } from "./agent.ts";
import { mintDeployToken } from "./deploy_auth.ts";
import {
  beginCredentialRotation,
  cleanupAbandonedCredentialRotations,
  revokeInstallation,
} from "./credentials.ts";
import { durableCellPage, inspectCell } from "./explorer.ts";
import {
  activeCellSummaries,
  type CellExplorerView,
  connectPage,
  consolePage,
  consoleView,
  durableCellSummaries,
} from "./html.ts";
import { html, json } from "./http.ts";
import { ingestRecentR2Usage } from "./metering.ts";
import { acknowledgeManagedStorageExport, startManagedStorageExport } from "./storage_export.ts";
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
    ctx.waitUntil(
      Promise.all([
        ingestRecentR2Usage(env, controller.scheduledTime),
        cleanupAbandonedProvisioning(env, controller.scheduledTime),
        cleanupAbandonedCredentialRotations(env, controller.scheduledTime),
      ]).then(() => undefined),
    );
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

  if (request.method === "GET" && url.pathname === "/healthz") {
    return json({ ok: true });
  }

  if (
    (request.method === "GET" || request.method === "HEAD") &&
    url.pathname === "/quickstart"
  ) {
    return Response.redirect(new URL("/docs", request.url).toString(), 308);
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
    const view = consoleView(url.searchParams.get("view"));
    const nodeFilter = url.searchParams.get("node");
    let cells = activeCellSummaries(fleet?.nodes ?? [], nodeFilter);
    let explorer: CellExplorerView | null = null;
    if (view === "cells" && fleet) {
      const cursor = boundedQueryValue(url.searchParams.get("cursor"), 2_048);
      const cursorTrail = boundedCursorTrail(url.searchParams.getAll("back"));
      const selectedCell = boundedQueryValue(url.searchParams.get("cell"), 200);
      const selectedTable = selectedCell
        ? boundedQueryValue(url.searchParams.get("table"), 200)
        : null;
      const selectedOwner = selectedCell
        ? fleet.nodes
          .filter((node) => node.cells?.some((cell) => cell.id === selectedCell))
          .sort((left, right) => right.updatedAt - left.updatedAt)[0] ?? null
        : null;
      const [pageResult, inspectionResult] = await Promise.all([
        !nodeFilter && !selectedCell
          ? durableCellPage(env, fleet.id, cursor)
          : Promise.resolve({ value: null, error: null }),
        selectedCell
          ? inspectCell(
            env,
            fleet.id,
            selectedCell,
            selectedTable,
            selectedOwner?.nodeSessionId ?? null,
          )
          : Promise.resolve({ value: null, error: null }),
      ]);
      if (pageResult.value) {
        cells = durableCellSummaries(
          fleet.nodes,
          pageResult.value.cells,
          cursor === null,
          cursor !== null,
        );
      }
      explorer = {
        page: pageResult.value,
        inspection: inspectionResult.value,
        selectedCell,
        selectedTable,
        nodeFilter,
        cursorTrail,
        inventoryError: pageResult.error,
        inspectionError: inspectionResult.error,
      };
    }
    return html(
      consolePage(
        user,
        fleet,
        deployToken,
        url.searchParams.get("connected") === "1",
        view,
        cells,
        Date.now(),
        explorer,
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
          `/auth/google?return_to=${encodeURIComponent("/control?view=system")}`,
          request.url,
        ).toString(),
        303,
      );
    }
    return url.pathname.endsWith("/start")
      ? await startManagedStorageExport(request, env, user)
      : await acknowledgeManagedStorageExport(request, env, user);
  }

  const installationAction = url.pathname.match(
    /^\/control\/installations\/([A-Za-z0-9_-]{8,100})\/(rotate|revoke)$/,
  );
  if (request.method === "POST" && installationAction) {
    const user = await currentUser(request, env);
    if (!user) {
      return Response.redirect(
        new URL(
          `/auth/google?return_to=${encodeURIComponent("/control?view=system")}`,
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

  // A person who mistypes a docs URL gets a page with a way back; API clients
  // keep the JSON error they parse.
  if (request.method === "GET" && request.headers.get("Accept")?.includes("text/html")) {
    const page = await env.ASSETS.fetch(new URL("/404.html", request.url));
    if (page.ok) {
      return new Response(page.body, {
        status: 404,
        headers: { "Content-Type": "text/html; charset=utf-8" },
      });
    }
  }
  return json({ error: "not_found" }, { status: 404 });
}

function boundedQueryValue(value: string | null, maxLength: number): string | null {
  return value && value.length <= maxLength ? value : null;
}

function boundedCursorTrail(values: string[]): Array<string | null> {
  if (values.length > 20 || values.some((value) => value.length > 2_048)) {
    return [];
  }
  return values.map((value) => value || null);
}
