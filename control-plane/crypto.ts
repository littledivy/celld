const encoder = new TextEncoder();
const decoder = new TextDecoder();

export interface SignedPayload {
  kind: string;
  exp: number;
}

export interface JwtPayload {
  kind: string;
  /** Unix time in seconds, as required by JWT consumers such as Wrangler. */
  exp: number;
}

export function randomToken(bytes = 32): string {
  const value = new Uint8Array(bytes);
  crypto.getRandomValues(value);
  return base64UrlEncode(value);
}

export async function sha256(value: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", encoder.encode(value));
  return base64UrlEncode(new Uint8Array(digest));
}

export async function sha256Hex(value: string | BufferSource): Promise<string> {
  const bytes = typeof value === "string" ? encoder.encode(value) : value;
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  return Array.from(digest, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

export async function signPayload<T extends SignedPayload>(
  payload: T,
  secret: string,
): Promise<string> {
  const body = base64UrlEncode(encoder.encode(JSON.stringify(payload)));
  const signature = await hmac(body, secret);
  return `${body}.${signature}`;
}

export async function signJwt<T extends JwtPayload>(
  payload: T,
  secret: string,
): Promise<string> {
  const header = base64UrlEncode(encoder.encode(JSON.stringify({
    alg: "HS256",
    typ: "JWT",
  })));
  const body = base64UrlEncode(encoder.encode(JSON.stringify(payload)));
  const signature = await hmac(`${header}.${body}`, secret);
  return `${header}.${body}.${signature}`;
}

export async function verifyJwt<T extends JwtPayload>(
  value: string | undefined,
  secret: string,
  kind: T["kind"],
  now = Date.now(),
): Promise<T | null> {
  if (!value) return null;
  const [header, body, signature, extra] = value.split(".");
  if (!header || !body || !signature || extra) return null;
  const expected = await hmac(`${header}.${body}`, secret);
  if (!constantTimeEqual(signature, expected)) return null;

  try {
    const decodedHeader = JSON.parse(decoder.decode(base64UrlDecode(header))) as {
      alg?: unknown;
      typ?: unknown;
    };
    if (decodedHeader.alg !== "HS256" || decodedHeader.typ !== "JWT") return null;
    const payload = JSON.parse(decoder.decode(base64UrlDecode(body))) as T;
    if (
      payload.kind !== kind || !Number.isFinite(payload.exp) ||
      payload.exp <= Math.floor(now / 1000)
    ) {
      return null;
    }
    return payload;
  } catch {
    return null;
  }
}

export async function verifyPayload<T extends SignedPayload>(
  value: string | undefined,
  secret: string,
  kind: T["kind"],
  now = Date.now(),
): Promise<T | null> {
  if (!value) return null;

  const [body, signature, extra] = value.split(".");
  if (!body || !signature || extra) return null;

  const expected = await hmac(body, secret);
  if (!constantTimeEqual(signature, expected)) return null;

  try {
    const payload = JSON.parse(decoder.decode(base64UrlDecode(body))) as T;
    if (payload.kind !== kind || !Number.isFinite(payload.exp) || payload.exp <= now) {
      return null;
    }
    return payload;
  } catch {
    return null;
  }
}

async function hmac(value: string, secret: string): Promise<string> {
  const key = await crypto.subtle.importKey(
    "raw",
    encoder.encode(secret),
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign"],
  );
  const signature = await crypto.subtle.sign("HMAC", key, encoder.encode(value));
  return base64UrlEncode(new Uint8Array(signature));
}

function constantTimeEqual(left: string, right: string): boolean {
  const length = Math.max(left.length, right.length);
  let difference = left.length ^ right.length;
  for (let index = 0; index < length; index++) {
    difference |= (left.charCodeAt(index) || 0) ^ (right.charCodeAt(index) || 0);
  }
  return difference === 0;
}

function base64UrlEncode(value: Uint8Array): string {
  let binary = "";
  for (const byte of value) binary += String.fromCharCode(byte);
  return btoa(binary).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
}

function base64UrlDecode(value: string): Uint8Array {
  const base64 = value.replaceAll("-", "+").replaceAll("_", "/");
  const padded = base64.padEnd(Math.ceil(base64.length / 4) * 4, "=");
  const binary = atob(padded);
  return Uint8Array.from(binary, (character) => character.charCodeAt(0));
}
