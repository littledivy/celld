/// <reference path="../worker-configuration.d.ts" />

import { randomToken, sha256, signPayload, verifyPayload } from "./crypto.ts";
import { cookie, normalizeReturnTo, parseCookies } from "./http.ts";

const OAUTH_COOKIE = "cells_oauth";
const SESSION_COOKIE = "cells_session";
const OAUTH_TTL_MS = 10 * 60 * 1000;
const SESSION_TTL_MS = 30 * 24 * 60 * 60 * 1000;

interface OAuthState {
  kind: "oauth";
  exp: number;
  state: string;
  verifier: string;
  returnTo: string;
}

interface GoogleTokenResponse {
  access_token?: string;
  error?: string;
  error_description?: string;
}

interface GoogleUserInfo {
  sub?: string;
  email?: string;
  email_verified?: boolean;
  name?: string;
  picture?: string;
}

export interface SessionUser {
  id: string;
  email: string;
  name: string | null;
  pictureUrl: string | null;
  expiresAt: number;
}

interface SessionRow {
  id: string;
  email: string;
  name: string | null;
  picture_url: string | null;
  expires_at: number;
}

export async function beginGoogleLogin(request: Request, env: Env): Promise<Response> {
  requireAuthConfiguration(env);

  const requestUrl = new URL(request.url);
  const verifier = randomToken(48);
  const payload: OAuthState = {
    kind: "oauth",
    exp: Date.now() + OAUTH_TTL_MS,
    state: randomToken(),
    verifier,
    returnTo: normalizeReturnTo(requestUrl.searchParams.get("return_to")),
  };
  const signedState = await signPayload(payload, env.SESSION_SECRET);
  const redirectUri = new URL("/control/google/callback", appOrigin(request, env)).toString();

  const authorize = new URL("https://accounts.google.com/o/oauth2/v2/auth");
  authorize.searchParams.set("client_id", env.GOOGLE_CLIENT_ID);
  authorize.searchParams.set("redirect_uri", redirectUri);
  authorize.searchParams.set("response_type", "code");
  authorize.searchParams.set("scope", "openid email profile");
  authorize.searchParams.set("state", payload.state);
  authorize.searchParams.set("code_challenge", await sha256(verifier));
  authorize.searchParams.set("code_challenge_method", "S256");
  authorize.searchParams.set("include_granted_scopes", "true");

  return redirect(authorize.toString(), [
    cookie(OAUTH_COOKIE, signedState, {
      maxAge: OAUTH_TTL_MS / 1000,
      secure: requestUrl.protocol === "https:",
    }),
  ]);
}

export async function finishGoogleLogin(request: Request, env: Env): Promise<Response> {
  requireAuthConfiguration(env);

  const requestUrl = new URL(request.url);
  const cookies = parseCookies(request.headers.get("Cookie"));
  const oauth = await verifyPayload<OAuthState>(
    cookies.get(OAUTH_COOKIE),
    env.SESSION_SECRET,
    "oauth",
  );
  const code = requestUrl.searchParams.get("code");
  const state = requestUrl.searchParams.get("state");
  const secure = requestUrl.protocol === "https:";

  if (!oauth || !code || !state || state !== oauth.state) {
    return new Response("Invalid or expired OAuth flow.", {
      status: 400,
      headers: { "Set-Cookie": cookie(OAUTH_COOKIE, "", { maxAge: 0, secure }) },
    });
  }

  const redirectUri = new URL("/control/google/callback", appOrigin(request, env)).toString();
  const tokenResponse = await fetch("https://oauth2.googleapis.com/token", {
    method: "POST",
    headers: { "Content-Type": "application/x-www-form-urlencoded" },
    body: new URLSearchParams({
      code,
      client_id: env.GOOGLE_CLIENT_ID,
      client_secret: env.GOOGLE_CLIENT_SECRET,
      redirect_uri: redirectUri,
      grant_type: "authorization_code",
      code_verifier: oauth.verifier,
    }),
  });
  const token = await tokenResponse.json<GoogleTokenResponse>();
  if (!tokenResponse.ok || !token.access_token) {
    console.error("Google token exchange failed", token.error, token.error_description);
    return new Response("Google login failed.", { status: 502 });
  }

  const userResponse = await fetch("https://openidconnect.googleapis.com/v1/userinfo", {
    headers: { Authorization: `Bearer ${token.access_token}` },
  });
  const profile = await userResponse.json<GoogleUserInfo>();
  if (
    !userResponse.ok ||
    !profile.sub ||
    !profile.email ||
    profile.email_verified !== true
  ) {
    console.error("Google userinfo rejected", userResponse.status);
    return new Response("Google account does not have a verified email.", { status: 403 });
  }

  const now = Date.now();
  const candidateUserId = crypto.randomUUID();
  const user = await env.DB.prepare(
    `INSERT INTO users (
       id, google_sub, email, email_verified, name, picture_url, created_at, updated_at
     ) VALUES (?, ?, ?, 1, ?, ?, ?, ?)
     ON CONFLICT(google_sub) DO UPDATE SET
       email = excluded.email,
       email_verified = excluded.email_verified,
       name = excluded.name,
       picture_url = excluded.picture_url,
       updated_at = excluded.updated_at
     RETURNING id`,
  ).bind(
    candidateUserId,
    profile.sub,
    profile.email,
    profile.name ?? null,
    profile.picture ?? null,
    now,
    now,
  ).first<{ id: string }>();

  if (!user) throw new Error("Google user upsert returned no user");

  const sessionToken = randomToken(48);
  const expiresAt = now + SESSION_TTL_MS;
  await env.DB.prepare(
    `INSERT INTO sessions (id, user_id, token_hash, created_at, expires_at)
     VALUES (?, ?, ?, ?, ?)`,
  ).bind(
    crypto.randomUUID(),
    user.id,
    await sha256(sessionToken),
    now,
    expiresAt,
  ).run();

  return redirect(new URL(oauth.returnTo, appOrigin(request, env)).toString(), [
    cookie(OAUTH_COOKIE, "", { maxAge: 0, secure }),
    cookie(SESSION_COOKIE, sessionToken, {
      maxAge: SESSION_TTL_MS / 1000,
      secure,
    }),
  ]);
}

export async function currentUser(request: Request, env: Env): Promise<SessionUser | null> {
  const token = parseCookies(request.headers.get("Cookie")).get(SESSION_COOKIE);
  if (!token) return null;

  const row = await env.DB.prepare(
    `SELECT
       users.id,
       users.email,
       users.name,
       users.picture_url,
       sessions.expires_at
     FROM sessions
     JOIN users ON users.id = sessions.user_id
     WHERE sessions.token_hash = ? AND sessions.expires_at > ?`,
  ).bind(await sha256(token), Date.now()).first<SessionRow>();

  if (!row) return null;
  return {
    id: row.id,
    email: row.email,
    name: row.name,
    pictureUrl: row.picture_url,
    expiresAt: row.expires_at,
  };
}

export async function logout(request: Request, env: Env): Promise<Response> {
  const requestUrl = new URL(request.url);
  const token = parseCookies(request.headers.get("Cookie")).get(SESSION_COOKIE);
  if (token) {
    await env.DB.prepare("DELETE FROM sessions WHERE token_hash = ?")
      .bind(await sha256(token))
      .run();
  }

  return redirect(new URL("/control", appOrigin(request, env)).toString(), [
    cookie(SESSION_COOKIE, "", {
      maxAge: 0,
      secure: requestUrl.protocol === "https:",
    }),
  ]);
}

function appOrigin(request: Request, env: Env): string {
  const requestUrl = new URL(request.url);
  if (requestUrl.hostname === "localhost" || requestUrl.hostname === "127.0.0.1") {
    return requestUrl.origin;
  }
  return env.APP_ORIGIN.replace(/\/+$/, "");
}

function redirect(location: string, cookies: string[]): Response {
  const headers = new Headers({ Location: location, "Cache-Control": "no-store" });
  for (const value of cookies) headers.append("Set-Cookie", value);
  return new Response(null, { status: 302, headers });
}

function requireAuthConfiguration(env: Env): void {
  if (
    !env.GOOGLE_CLIENT_ID ||
    !env.GOOGLE_CLIENT_SECRET ||
    !env.SESSION_SECRET ||
    env.SESSION_SECRET.length < 32
  ) {
    throw new Error("Google OAuth is not configured");
  }
}
