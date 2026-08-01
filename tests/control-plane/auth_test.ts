import assert from "node:assert/strict";
import {
  browserClaimCode,
  browserClaimPath,
  managedStorageAllowed,
  managedStorageBetaLimit,
} from "../../control-plane/activation.ts";
import { signPayload, verifyPayload } from "../../control-plane/crypto.ts";
import { normalizeReturnTo, parseCookies, sameOriginForm } from "../../control-plane/http.ts";
import { normalizeEnvironment } from "../../control-plane/validation.ts";

Deno.test("signed OAuth payload round trips", async () => {
  const payload = {
    kind: "oauth",
    exp: 2_000,
    state: "state",
    verifier: "verifier",
    returnTo: "/fleets",
  } as const;
  const value = await signPayload(payload, "a".repeat(32));
  assert.deepEqual(
    await verifyPayload(value, "a".repeat(32), "oauth", 1_000),
    payload,
  );
  // The secret must actually key the HMAC. Signing and verifying with the
  // same call is satisfied by an implementation that ignores SESSION_SECRET
  // entirely — under which anyone who knows the algorithm forges any session
  // or OAuth state. Verified with a different secret, it must not.
  assert.equal(
    await verifyPayload(value, "b".repeat(32), "oauth", 1_000),
    null,
  );
});

Deno.test("form origin accepts browser same-origin evidence and rejects cross-site requests", () => {
  assert.equal(
    sameOriginForm(
      new Request("https://celld.dev/control", {
        method: "POST",
        headers: { Origin: "https://celld.dev" },
      }),
    ),
    true,
  );
  assert.equal(
    sameOriginForm(
      new Request("https://celld.dev/control", {
        method: "POST",
        headers: { "Sec-Fetch-Site": "same-origin" },
      }),
    ),
    true,
  );
  assert.equal(
    sameOriginForm(
      new Request("https://celld.dev/control", {
        method: "POST",
        headers: {
          Origin: "null",
          "Sec-Fetch-Site": "same-origin",
        },
      }),
    ),
    true,
  );
  assert.equal(
    sameOriginForm(
      new Request("https://celld.dev/control", {
        method: "POST",
        headers: {
          Origin: "https://attacker.example",
          "Sec-Fetch-Site": "same-origin",
        },
      }),
    ),
    false,
  );
  assert.equal(
    sameOriginForm(
      new Request("https://celld.dev/control", {
        method: "POST",
        headers: { "Sec-Fetch-Site": "cross-site" },
      }),
    ),
    false,
  );
  assert.equal(
    sameOriginForm(
      new Request("https://celld.dev/control", {
        method: "POST",
        headers: {
          Origin: "null",
          "Sec-Fetch-Site": "cross-site",
        },
      }),
    ),
    false,
  );
  assert.equal(
    sameOriginForm(new Request("https://celld.dev/control", { method: "POST" })),
    false,
  );
});

Deno.test("signed payload rejects tampering, wrong purpose, and expiry", async () => {
  const secret = "b".repeat(32);
  const value = await signPayload({ kind: "oauth", exp: 2_000 }, secret);

  assert.equal(await verifyPayload(`${value}x`, secret, "oauth", 1_000), null);
  assert.equal(await verifyPayload(value, secret, "session", 1_000), null);
  assert.equal(await verifyPayload(value, secret, "oauth", 2_000), null);
});

Deno.test("return paths cannot become open redirects", () => {
  assert.equal(normalizeReturnTo("/fleets/one"), "/fleets/one");
  assert.equal(normalizeReturnTo("//evil.example"), "/");
  assert.equal(normalizeReturnTo("/\\evil.example"), "/");
  assert.equal(normalizeReturnTo("https://evil.example"), "/");
  assert.equal(normalizeReturnTo(null), "/");
});

Deno.test("cookies retain equals signs in values", () => {
  const cookies = parseCookies("one=first; token=a=b=c; empty=");
  assert.equal(cookies.get("one"), "first");
  assert.equal(cookies.get("token"), "a=b=c");
  assert.equal(cookies.get("empty"), "");
});

Deno.test("activation environments default to prod and reject unsafe slugs", () => {
  assert.equal(normalizeEnvironment(undefined), "prod");
  assert.equal(normalizeEnvironment("staging-2"), "staging-2");
  assert.equal(normalizeEnvironment("Production"), null);
  assert.equal(normalizeEnvironment("../prod"), null);
  assert.equal(normalizeEnvironment("a".repeat(33)), null);
});

Deno.test("activation links use one-time path codes", () => {
  const code = "abcDEF_123456789";
  assert.equal(browserClaimPath(code), `/control/auth/${code}`);
  assert.equal(browserClaimCode(`/control/auth/${code}`), code);
  assert.equal(browserClaimCode("/control/auth/short"), null);
  assert.equal(browserClaimCode(`/control/auth/${code}/extra`), null);
  assert.equal(browserClaimCode("/control/connect"), null);
});

Deno.test("managed storage alpha requires an explicit account allowlist", () => {
  const user = { id: "user-123", email: "Person@Example.com" };
  assert.equal(managedStorageAllowed(user, undefined), false);
  assert.equal(managedStorageAllowed(user, "other@example.com"), false);
  assert.equal(managedStorageAllowed(user, "person@example.com"), true);
  assert.equal(managedStorageAllowed(user, "USER-123"), true);
  assert.equal(managedStorageAllowed(user, "*"), true);
});

Deno.test("managed storage beta cohort limit fails closed", () => {
  assert.equal(managedStorageBetaLimit("25"), 25);
  for (const value of [undefined, "", "0", "-1", "1.5", "10001", "many"]) {
    assert.throws(
      () => managedStorageBetaLimit(value),
      /MANAGED_STORAGE_BETA_MAX_FLEETS/,
    );
  }
});
