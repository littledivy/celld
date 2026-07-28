/// <reference path="../worker-configuration.d.ts" />

import { signPayload, verifyPayload } from "./crypto.ts";
import { json } from "./http.ts";

const DEPLOY_TOKEN_TTL_MS = 365 * 24 * 60 * 60 * 1000;

interface DeployToken {
  kind: "deploy";
  exp: number;
  userId: string;
  fleetId: string;
  version: number;
}

export interface DeployPrincipal {
  userId: string;
  fleetId: string;
}

export function mintDeployToken(
  userId: string,
  fleetId: string,
  version: number,
  secret: string,
): Promise<string> {
  return signPayload<DeployToken>({
    kind: "deploy",
    exp: Date.now() + DEPLOY_TOKEN_TTL_MS,
    userId,
    fleetId,
    version,
  }, secret);
}

export async function deployPrincipal(
  request: Request,
  env: Env,
): Promise<DeployPrincipal | null> {
  const authorization = request.headers.get("Authorization");
  const token = authorization?.match(/^Bearer\s+(.+)$/i)?.[1];
  const payload = await verifyPayload<DeployToken>(
    token,
    env.SESSION_SECRET,
    "deploy",
  );
  if (!payload) return null;

  const fleet = await env.DB.prepare(
    `SELECT id, owner_user_id, api_token_version
       FROM fleets
      WHERE id = ?`,
  ).bind(payload.fleetId).first<{
    id: string;
    owner_user_id: string;
    api_token_version: number;
  }>();
  if (
    !fleet ||
    fleet.owner_user_id !== payload.userId ||
    fleet.api_token_version !== payload.version
  ) {
    return null;
  }
  return { userId: payload.userId, fleetId: payload.fleetId };
}

export function unauthorized(): Response {
  return json({
    success: false,
    errors: [{ code: 9109, message: "Invalid managed control-plane API token" }],
    messages: [],
    result: null,
  }, { status: 401 });
}
