// SPDX-License-Identifier: Apache-2.0
//
// celld-authored, not vendored from workerd: the upstream crypto-keys suite
// binds ~50 PEM fixtures onto `env` from its `.wd-test`, and those are not
// vendored yet. This covers the asymmetric key surface celld does implement,
// with its own fixtures.
//
// The keys below are throwaway test material generated with `openssl` for
// this file. They protect nothing and are checked in deliberately, so the
// suite needs no key-generation step and no environment binding.
//
// Run by `node_crypto_asymmetric_keys_import_and_export` in web_platform.rs.

import {
  createPrivateKey,
  createPublicKey,
  generateKeyPairSync,
  KeyObject,
  sign,
  verify,
} from "node:crypto";
import { strictEqual, deepStrictEqual, ok, throws } from "node:assert";
const RSA = "-----BEGIN PRIVATE KEY-----\nMIIEvgIBADANBgkqhkiG9w0BAQEFAASCBKgwggSkAgEAAoIBAQDE5dOv04NiRVRL\nObJyVgIv7M3F50qyif+1uBPGjup4MYSemtjqilAgsgoU1ULPz1a3Rv+ving9FejK\n8jgD6Tziquo26S8NMJNbZ+CQb4t9Xhp5PWlANScS4cxphA9Kwdpl8ihH1ziXcB/X\nmF0nMDypLG8/DRC7eFFI81icUCAOaKliwBri3NJhpoFPZ7wQ3AmHIuE9dnrsb16U\nO7yIUOCO4Kn/AO+aRUwD/CYba+UV7UhdRxSOd8bFyIfJUr3GR6Zrv5a2B8x92UnJ\nVp6TdZ2s1NaQEo2S8PsymT3/HLgF9L9mllBSYyzMjU+vK/jQT4R7OijTm0GSxZ2w\nqVMfxskZAgMBAAECggEAA1Zu7eIThq9iyaRFgaTQNZnqydAtHki8kWOMWGw62Aep\n7sR+bg3UUKhWad9ggXqGbj5yoKZe3FVMvkyQ0eZOZl7FyLAyTME+z3KeQUXCyAW3\n4cfIQRyvZGpkrW5xpcM57tR3QMuUZYpQQlQYPuqVVUW53GqsvhbyCJA7I9ZDj+wq\nplOmgeIY9j00GPKFoei9SAzLrZTXYl4pMhASxS/r5Jppc7EdTFQXPKoY+YTbBOfH\n6VmXWy6Ruvn9hp7TBwTLRdCqSHYkedkb74p3F16MVeyYRtbZx5bcLBHkzFVYqfz/\nLgl3ssGxSpVq6103udkd8r4NsFpXTJ7AYukViVoWqQKBgQDgsy87dceyyTd/QkQk\nPvcLgjFIqjyeSVmsu5jrbAWpx6GqWB6Lc5mblaCT1knEZxfh3c4oLM1vnjvbeEFo\nHnKT6MGPmTUSp4bbTbneDDoDdVLLKZiKRyQu5neLVWUFgY/KFJULxxVaF3xY1XX5\nCsOIw0B6ras20lrlDBY7duTZlwKBgQDgUzb8kaLX+bYwdXlKAmnpYas3GeU6Tn6O\ncuo8/AzaVwppEAv2DwXooEAbszdGY2Jh8pf+dhFLxc0mstW/8R4bhJoZ2vYalpqO\nPXF2C8PgqGLM4wIl+SfJrB7x/8MYhkfUv+9Imt22WlKYJ6N9c73gPXzcNpfhuYcH\nP02uMgbozwKBgEnKTk6GhUgvUCxYhKwqiVKcNLcaQMHycKKLENLvLITu7CZWveEp\n213+qzchfiQjfvJLtvH2lJh9LEcMnN4mcZYlL7uKoqU3os/OHKXQ+hQ8qS3SwSdX\n6YgFY2i8aGqAe8nvLGsru9VUNR+vKgjZAhGdnUUsVzevqO3jJEHu74SNAoGBANQp\n4DfBBmN+qfHrKWv2HHW/ClBzDXq4Arp3tVM4kG9xI0d7BdUTIGOELR4FwqGwHbzF\n1Tu2L2WbDw0q1z9SrUcZgyYxEdLT3hnpwwYC2qAAonFlwwJnRFpZkGsRm1P2rLlr\nTsU8s7Vkd/mwg9CDR3JutUkR2VSERFF2beHzLtXBAoGBAI1ZLPNKR/5SOk7yBJ5h\nVgVVB/HIgOvec0s9gt2sZdNA5J0PPAr27rSG4jk6/Rraf22RA1vfK0cqJ5giwm2l\nu2u5UKQg8Gj79ZNail5f/uoKwgj8wxzpGmWaiuR8MNMo+hsYj3EJXj+adUEDQEju\n2HGY/sQeHVh3owyYr97tojqC\n-----END PRIVATE KEY-----\n";
const RSA_PUB = "-----BEGIN PUBLIC KEY-----\nMIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAxOXTr9ODYkVUSzmyclYC\nL+zNxedKson/tbgTxo7qeDGEnprY6opQILIKFNVCz89Wt0b/r4p4PRXoyvI4A+k8\n4qrqNukvDTCTW2fgkG+LfV4aeT1pQDUnEuHMaYQPSsHaZfIoR9c4l3Af15hdJzA8\nqSxvPw0Qu3hRSPNYnFAgDmipYsAa4tzSYaaBT2e8ENwJhyLhPXZ67G9elDu8iFDg\njuCp/wDvmkVMA/wmG2vlFe1IXUcUjnfGxciHyVK9xkema7+WtgfMfdlJyVaek3Wd\nrNTWkBKNkvD7Mpk9/xy4BfS/ZpZQUmMszI1Pryv40E+Eezoo05tBksWdsKlTH8bJ\nGQIDAQAB\n-----END PUBLIC KEY-----\n";
const EC = "-----BEGIN PRIVATE KEY-----\nMIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgPj3DaMmA23fdh3XK\nIUnIhRb+y/oZdpZouJCum4+b+iGhRANCAASVfyMYrYClzWFor1rPaYO44K2X2wyH\n5rVogt7gc6TS+EwoEO9+wtX3vJgu4mVU3HC/2/RIDNZdeFoJYbJfUghV\n-----END PRIVATE KEY-----\n";
const EC_SEC1 = "-----BEGIN EC PRIVATE KEY-----\nMHcCAQEEID49w2jJgNt33Yd1yiFJyIUW/sv6GXaWaLiQrpuPm/ohoAoGCCqGSM49\nAwEHoUQDQgAElX8jGK2Apc1haK9az2mDuOCtl9sMh+a1aILe4HOk0vhMKBDvfsLV\n97yYLuJlVNxwv9v0SAzWXXhaCWGyX1IIVQ==\n-----END EC PRIVATE KEY-----\n";
const EC_PUB = "-----BEGIN PUBLIC KEY-----\nMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAElX8jGK2Apc1haK9az2mDuOCtl9sM\nh+a1aILe4HOk0vhMKBDvfsLV97yYLuJlVNxwv9v0SAzWXXhaCWGyX1IIVQ==\n-----END PUBLIC KEY-----\n";
const ED = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIFqew/lSAIgNL/pS5Cf549AFy+L0yZw/nFfES2T+E6TB\n-----END PRIVATE KEY-----\n";
const ED_PUB = "-----BEGIN PUBLIC KEY-----\nMCowBQYDK2VwAyEAPUw1mf0LpRrpgzsWlT6LrmMVaE16XTnJpXsFG0+eE40=\n-----END PUBLIC KEY-----\n";

export const rsaImport = { test() {
  const k = createPrivateKey(RSA);
  strictEqual(k.type, "private");
  strictEqual(k.asymmetricKeyType, "rsa");
  strictEqual(k.asymmetricKeyDetails.modulusLength, 2048);
  // A BigInt, as Node reports it -- JSON cannot carry one, so the host
  // sends a decimal string and node:crypto widens it back.
  strictEqual(k.asymmetricKeyDetails.publicExponent, 65537n);
  const p = createPublicKey(RSA_PUB);
  strictEqual(p.type, "public");
  strictEqual(p.asymmetricKeyType, "rsa");
} };

export const rsaPublicFromPrivate = { test() {
  const derived = createPublicKey(createPrivateKey(RSA));
  strictEqual(derived.type, "public");
  strictEqual(derived.asymmetricKeyType, "rsa");
  const direct = createPublicKey(RSA_PUB);
  deepStrictEqual(
    Array.from(derived.export({ format: "der", type: "spki" })),
    Array.from(direct.export({ format: "der", type: "spki" })));
} };

export const ecImport = { test() {
  for (const pem of [EC, EC_SEC1]) {
    const k = createPrivateKey(pem);
    strictEqual(k.type, "private");
    strictEqual(k.asymmetricKeyType, "ec");
    strictEqual(k.asymmetricKeyDetails.namedCurve, "prime256v1");
  }
  strictEqual(createPublicKey(EC_PUB).asymmetricKeyType, "ec");
} };

export const edImport = { test() {
  const k = createPrivateKey(ED);
  strictEqual(k.asymmetricKeyType, "ed25519");
  strictEqual(createPublicKey(ED_PUB).asymmetricKeyType, "ed25519");
  deepStrictEqual(
    Array.from(createPublicKey(createPrivateKey(ED)).export({format:"der",type:"spki"})),
    Array.from(createPublicKey(ED_PUB).export({format:"der",type:"spki"})));
} };

export const jwkExportImport = { test() {
  const rsaJwk = createPublicKey(RSA_PUB).export({ format: "jwk" });
  strictEqual(rsaJwk.kty, "RSA");
  strictEqual(rsaJwk.e, "AQAB");
  const rsaBack = createPrivateKey({ key: createPrivateKey(RSA).export({format:"jwk"}), format: "jwk" });
  strictEqual(rsaBack.asymmetricKeyDetails.modulusLength, 2048);

  const ecJwk = createPrivateKey(EC).export({ format: "jwk" });
  strictEqual(ecJwk.kty, "EC");
  strictEqual(ecJwk.crv, "P-256");
  strictEqual(createPrivateKey({ key: ecJwk, format: "jwk" }).asymmetricKeyType, "ec");

  const edJwk = createPrivateKey(ED).export({ format: "jwk" });
  strictEqual(edJwk.kty, "OKP");
  strictEqual(edJwk.crv, "Ed25519");
  strictEqual(createPrivateKey({ key: edJwk, format: "jwk" }).asymmetricKeyType, "ed25519");
} };

export const toCryptoKeySurface = { test() {
  const ec = createPrivateKey(EC).toCryptoKey();
  strictEqual(ec.type, "private");
  strictEqual(ec.algorithm.name, "ECDSA");
  strictEqual(ec.algorithm.namedCurve, "P-256");
  const rsa = createPublicKey(RSA_PUB).toCryptoKey();
  strictEqual(rsa.algorithm.name, "RSASSA-PKCS1-v1_5");
} };

export const wrongVisibilityThrows = { test() {
  throws(() => createPrivateKey(RSA_PUB));
} };

export const exportEncodings = {
  test() {
    const priv = createPrivateKey(RSA);
    const pub = createPublicKey(RSA_PUB);

    // A pem export is a string, a der export a Buffer. Returning a Buffer for
    // pem is what made the upstream encrypted-export groups fail on
    // `encryptedPem.startsWith is not a function`.
    const pem = priv.export({ format: "pem", type: "pkcs8" });
    strictEqual(typeof pem, "string");
    strictEqual(pem.startsWith("-----BEGIN PRIVATE KEY-----"), true);
    strictEqual(pem.endsWith("-----END PRIVATE KEY-----\n"), true);

    const spki = pub.export({ format: "pem", type: "spki" });
    strictEqual(spki.startsWith("-----BEGIN PUBLIC KEY-----"), true);

    // PKCS#1 and SEC1 are re-encoded from the normalized form, not stored.
    const pkcs1 = priv.export({ format: "pem", type: "pkcs1" });
    strictEqual(pkcs1.startsWith("-----BEGIN RSA PRIVATE KEY-----"), true);
    const ecSec1 = createPrivateKey(EC).export({ format: "pem", type: "sec1" });
    strictEqual(ecSec1.startsWith("-----BEGIN EC PRIVATE KEY-----"), true);

    const der = priv.export({ format: "der", type: "pkcs1" });
    strictEqual(Buffer.isBuffer(der), true);

    // Every exported encoding must import back to the same key.
    for (const encoded of [pem, pkcs1, der]) {
      const back = createPrivateKey(
        typeof encoded === "string"
          ? encoded
          : { key: encoded, format: "der", type: "pkcs1" },
      );
      strictEqual(back.asymmetricKeyType, "rsa");
      strictEqual(back.asymmetricKeyDetails.modulusLength, 2048);
    }
    strictEqual(createPrivateKey(ecSec1).asymmetricKeyType, "ec");
  },
};

export const generatedKeyPairs = {
  test() {
    for (const [type, options, expected] of [
      ["rsa", { modulusLength: 2048 }, "rsa"],
      ["ec", { namedCurve: "prime256v1" }, "ec"],
      ["ed25519", {}, "ed25519"],
    ]) {
      const { publicKey, privateKey } = generateKeyPairSync(type, options);
      strictEqual(privateKey.asymmetricKeyType, expected);
      strictEqual(publicKey.type, "public");
      // The generated pair must actually be a pair.
      deepStrictEqual(
        Array.from(createPublicKey(privateKey).export({
          format: "der",
          type: "spki",
        })),
        Array.from(publicKey.export({ format: "der", type: "spki" })),
      );
    }

    // An encoding option returns the encoded key itself, not a KeyObject.
    const encoded = generateKeyPairSync("ed25519", {
      publicKeyEncoding: { format: "der", type: "spki" },
      privateKeyEncoding: { format: "pem", type: "pkcs8" },
    });
    strictEqual(Buffer.isBuffer(encoded.publicKey), true);
    strictEqual(typeof encoded.privateKey, "string");

    // Refused rather than silently ignored: the rsa crate fixes the exponent
    // at 65537, and celld generates P-256 only.
    throws(() => generateKeyPairSync("rsa", {
      modulusLength: 2048,
      publicExponent: 3,
    }));
    throws(() => generateKeyPairSync("ec", { namedCurve: "secp384r1" }));
    throws(() => generateKeyPairSync("rsa", { modulusLength: 16385 }), {
      name: "RangeError",
    });
  },
};

export const encryptedPrivateKeys = {
  test() {
    const key = createPrivateKey(RSA);
    const plain = key.export({ format: "pem", type: "pkcs8" });
    const sealed = key.export({
      format: "pem",
      type: "pkcs8",
      cipher: "aes-256-cbc",
      passphrase: "correct horse battery staple",
    });
    strictEqual(sealed.startsWith("-----BEGIN ENCRYPTED PRIVATE KEY-----"),
      true);
    strictEqual(sealed === plain, false);

    // The passphrase is load-bearing: the right one recovers the same key,
    // the wrong one fails rather than yielding garbage.
    const back = createPrivateKey({
      key: sealed,
      passphrase: "correct horse battery staple",
    });
    strictEqual(back.asymmetricKeyType, "rsa");
    deepStrictEqual(
      Array.from(back.export({ format: "der", type: "pkcs8" })),
      Array.from(key.export({ format: "der", type: "pkcs8" })),
    );
    throws(() => createPrivateKey({ key: sealed, passphrase: "wrong" }));
    // An encrypted key with no passphrase must not silently import.
    throws(() => createPrivateKey(sealed));

    // Same round trip for an EC key, whose PKCS#8 body differs.
    const ec = createPrivateKey(EC);
    const ecSealed = ec.export({
      format: "pem",
      type: "pkcs8",
      cipher: "aes-256-cbc",
      passphrase: "pw",
    });
    strictEqual(
      createPrivateKey({ key: ecSealed, passphrase: "pw" }).asymmetricKeyType,
      "ec");

    // The cipher name is load-bearing too. celld used to ignore it and seal
    // every key with scrypt over AES-256-CBC, which both lied about the
    // cipher and cost seconds per export. The scheme now carries the
    // requested cipher's OID and PBKDF2's, the way Node writes it.
    // Every needle below carries its own DER header -- 0x06 and a length for
    // an OID, 0x02 and a length for an integer -- so a match is a decoded
    // field and not a run of ciphertext that happens to read like one.
    const carries = (der, bytes) => {
      const hay = Array.from(der);
      return hay.some((_, at) =>
        bytes.every((byte, step) => hay[at + step] === byte));
    };
    const oid = (der, body) => carries(der, [0x06, body.length, ...body]);
    const PBKDF2 = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0c];
    const AES_128_CBC = [0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x02];
    const AES_192_CBC = [0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x16];
    const AES_256_CBC = [0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2a];
    // OpenSSL's iteration count, as an INTEGER: 2048 over two bytes.
    const ITERATIONS = [0x02, 0x02, 0x08, 0x00];
    const sealed128 = key.export({
      format: "der",
      type: "pkcs8",
      cipher: "aes-128-cbc",
      passphrase: "pw",
    });
    ok(oid(sealed128, PBKDF2), "expected a PBKDF2 key derivation");
    ok(oid(sealed128, AES_128_CBC), "expected the AES-128-CBC cipher");
    strictEqual(oid(sealed128, AES_256_CBC), false);
    // The iteration count is what makes an export cheap. Pinning it keeps a
    // later change from quietly restoring the cost this fix removed.
    ok(carries(sealed128, ITERATIONS), "expected 2048 PBKDF2 iterations");

    // AES-192 is the one cipher pkcs5 ships no helper for, so celld builds
    // its parameters by hand. Exercise it rather than trust the arm.
    const sealed192 = key.export({
      format: "der",
      type: "pkcs8",
      cipher: "aes-192-cbc",
      passphrase: "pw",
    });
    ok(oid(sealed192, AES_192_CBC), "expected the AES-192-CBC cipher");
    strictEqual(
      createPrivateKey({
        key: sealed192, format: "der", type: "pkcs8", passphrase: "pw",
      }).asymmetricKeyType,
      "rsa");

    // OpenSSL resolves a cipher name case-insensitively, so Node accepts the
    // upper-case spelling and celld must reach the same scheme from it.
    const shouty = key.export({
      format: "der",
      type: "pkcs8",
      cipher: "AES-256-CBC",
      passphrase: "pw",
    });
    ok(oid(shouty, AES_256_CBC), "expected the AES-256-CBC cipher");
    // An encrypted key reads back from DER too, not only from PEM, and it
    // reports a missing or wrong passphrase rather than a parse failure.
    const opened = createPrivateKey({
      key: sealed128,
      format: "der",
      type: "pkcs8",
      passphrase: "pw",
    });
    strictEqual(opened.asymmetricKeyType, "rsa");
    deepStrictEqual(
      Array.from(opened.export({ format: "der", type: "pkcs8" })),
      Array.from(key.export({ format: "der", type: "pkcs8" })),
    );
    throws(() => createPrivateKey(
      { key: sealed128, format: "der", type: "pkcs8" }));
    throws(() => createPrivateKey(
      { key: sealed128, format: "der", type: "pkcs8", passphrase: "wrong" }));

    // A cipher celld cannot write fails loudly. A silent fallback would seal
    // the key under a cipher the caller did not ask for.
    throws(() => key.export({
      format: "pem",
      type: "pkcs8",
      cipher: "des-ede3-cbc",
      passphrase: "pw",
    }));
    // A passphrase with no cipher names nothing to encrypt under, so it is
    // refused. It must never fall through to a plaintext export.
    throws(() => key.export({
      format: "pem",
      type: "pkcs8",
      passphrase: "pw",
    }));
    // Encryption here is the PKCS#8 wrapper. Node seals a pkcs1 or sec1 key
    // into a traditional PEM instead, which celld cannot write, so the two
    // structures are refused rather than answered with a PKCS#8 body under a
    // header the caller never asked for.
    throws(() => key.export({
      format: "pem",
      type: "pkcs1",
      cipher: "aes-256-cbc",
      passphrase: "pw",
    }));
    // Unencrypted, the same structure still exports.
    strictEqual(
      key.export({ format: "pem", type: "pkcs1" })
        .startsWith("-----BEGIN RSA PRIVATE KEY-----"),
      true);
  },
};

// A private key encoding carries its own cipher and passphrase, and
// `generateKeyPairSync` must honour them. celld dropped both, so a caller
// that asked for an encrypted key got a plaintext one back with no error.
export const generatedKeyEncodingEncrypts = {
  test() {
    const { privateKey, publicKey } = generateKeyPairSync("ec", {
      namedCurve: "P-256",
      publicKeyEncoding: { format: "pem", type: "spki" },
      privateKeyEncoding: {
        format: "pem",
        type: "pkcs8",
        cipher: "aes-256-cbc",
        passphrase: "generated",
      },
    });
    strictEqual(publicKey.startsWith("-----BEGIN PUBLIC KEY-----"), true);
    strictEqual(
      privateKey.startsWith("-----BEGIN ENCRYPTED PRIVATE KEY-----"), true);
    strictEqual(
      createPrivateKey({ key: privateKey, passphrase: "generated" })
        .asymmetricKeyType,
      "ec");
    throws(() => createPrivateKey(privateKey));

    // Without a cipher the same encoding writes the key in the clear, which
    // is what a caller who named no cipher asked for.
    const plain = generateKeyPairSync("ec", {
      namedCurve: "P-256",
      privateKeyEncoding: { format: "pem", type: "pkcs8" },
    }).privateKey;
    strictEqual(plain.startsWith("-----BEGIN PRIVATE KEY-----"), true);

    // A passphrase with no cipher is refused here as well.
    throws(() => generateKeyPairSync("ec", {
      namedCurve: "P-256",
      privateKeyEncoding: {
        format: "pem",
        type: "pkcs8",
        passphrase: "generated",
      },
    }));

    // And a sec1 encoding with a cipher, which Node writes as a traditional
    // PEM. This path is what the dropped cipher used to hide: the encoding
    // reached the host, which sealed a PKCS#8 key under a sec1 request.
    throws(() => generateKeyPairSync("ec", {
      namedCurve: "P-256",
      privateKeyEncoding: {
        format: "pem",
        type: "sec1",
        cipher: "aes-256-cbc",
        passphrase: "generated",
      },
    }));
  },
};

export const dsaAndX25519 = {
  test(_, env) {
    // DSA: import only. celld reads the key and reports its sizes; JWK
    // export is undefined for DSA and must say so in Node's words.
    const dsa = createPrivateKey(env["dsa_private.pem"]);
    strictEqual(dsa.asymmetricKeyType, "dsa");
    strictEqual(typeof dsa.asymmetricKeyDetails.modulusLength, "number");
    strictEqual(typeof dsa.asymmetricKeyDetails.divisorLength, "number");
    throws(() => dsa.export({ format: "jwk" }), {
      message: "Key type is invalid for JWK export",
    });

    // X25519 has no DER codec in x25519-dalek, so both structures are
    // hand-encoded. These fixtures are what prove the byte layout right.
    const x = createPrivateKey(env["x25519_private.pem"]);
    strictEqual(x.asymmetricKeyType, "x25519");
    const pub = createPublicKey(env["x25519_public.pem"]);
    strictEqual(pub.asymmetricKeyType, "x25519");

    const jwk = x.export({ format: "jwk" });
    strictEqual(jwk.kty, "OKP");
    strictEqual(jwk.crv, "X25519");
    strictEqual(createPrivateKey({ key: jwk, format: "jwk" })
      .asymmetricKeyType, "x25519");

    // A generated pair round-trips through the same hand-written encoders.
    const pair = generateKeyPairSync("x25519", {});
    strictEqual(pair.privateKey.asymmetricKeyType, "x25519");
    deepStrictEqual(
      Array.from(createPublicKey(pair.privateKey).export({
        format: "der",
        type: "spki",
      })),
      Array.from(pair.publicKey.export({ format: "der", type: "spki" })),
    );
  },
};

export const nistCurvesAndJwkShape = {
  test(_, env) {
    // P-384 and P-521 parse and export through the same macro-generated
    // paths as P-256; the fixtures are what prove the dispatch right.
    for (const [file, named, crv] of [
      ["ec_p256_public.pem", "prime256v1", "P-256"],
      ["ec_p384_public.pem", "secp384r1", "P-384"],
      ["ec_p521_public.pem", "secp521r1", "P-521"],
    ]) {
      const key = createPublicKey(env[file]);
      strictEqual(key.asymmetricKeyDetails.namedCurve, named);
      const jwk = key.export({ format: "jwk" });
      strictEqual(jwk.crv, crv);
      strictEqual(jwk.kty, "EC");
      // Every curve must survive the JWK round trip, not merely export.
      strictEqual(
        createPublicKey({ key: jwk, format: "jwk" })
          .asymmetricKeyDetails.namedCurve,
        named,
      );
    }

    // An RSA private JWK carries the CRT parameters; omitting dp/dq/qi
    // produces a JWK other implementations reject.
    const rsa = createPrivateKey(RSA).export({ format: "jwk" });
    deepStrictEqual(
      Object.keys(rsa).sort(),
      ["d", "dp", "dq", "e", "kty", "n", "p", "q", "qi"],
    );

    // Ed25519 names its algorithm; X25519 is key agreement and carries none.
    strictEqual(createPrivateKey(ED).export({ format: "jwk" }).alg, "EdDSA");
    strictEqual(
      createPrivateKey(env["x25519_private.pem"]).export({ format: "jwk" }).alg,
      undefined,
    );

    // An unrecognized JWK is refused in Node's words, not celld's.
    throws(() => createPublicKey({ key: {}, format: "jwk" }), {
      message: "JWK public key import is not implemented for this key type",
    });
  },
};

export const oneShotSignVerify = {
  test() {
    const data = Buffer.from("celld one-shot sign");

    // Ed25519 hashes internally, so its algorithm argument must be null.
    const ed = createPrivateKey(ED);
    const edSig = sign(null, data, ed);
    strictEqual(verify(null, data, createPublicKey(ed), edSig), true);
    // Node accepts a private key on the verify side and uses its public half.
    strictEqual(verify(null, data, ed, edSig), true);
    strictEqual(verify(null, Buffer.from("other"), createPublicKey(ed), edSig),
      false);
    // A digest name is wrong for Ed25519, and no digest is wrong for RSA.
    throws(() => sign("sha256", data, ed));
    throws(() => sign(null, data, createPrivateKey(RSA)));

    // RSA PKCS#1 v1.5 across the hashes celld offers.
    const rsa = createPrivateKey(RSA);
    const rsaPub = createPublicKey(RSA_PUB);
    for (const algorithm of ["sha256", "sha384", "sha512"]) {
      const sig = sign(algorithm, data, rsa);
      strictEqual(verify(algorithm, data, rsaPub, sig), true);
      // A signature must not verify under a different digest.
      strictEqual(verify("sha256", data, rsaPub, sig), algorithm === "sha256");
    }

    // ECDSA signatures are DER here, matching Node's dsaEncoding default
    // rather than the raw r||s Web Crypto uses. A DER signature starts with
    // SEQUENCE, which is what distinguishes the two encodings.
    const ec = createPrivateKey(EC);
    const ecSig = sign("sha256", data, ec);
    strictEqual(ecSig[0], 0x30);
    strictEqual(verify("sha256", data, createPublicKey(ec), ecSig), true);
    strictEqual(
      verify("sha256", Buffer.from("other"), createPublicKey(ec), ecSig),
      false);

    // A public key cannot sign.
    throws(() => sign(null, data, createPublicKey(ed)));
  },
};

export const webCryptoBridge = {
  async test() {
    // A Web Crypto key crosses into node:crypto as a real asymmetric key,
    // not opaque bytes: KeyObject.from() must see its type and details.
    const spki = createPublicKey(RSA_PUB).export({ format: "der", type: "spki" });
    const imported = await crypto.subtle.importKey(
      "spki",
      spki,
      { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
      true,
      ["verify"],
    );
    const object = KeyObject.from(imported);
    strictEqual(object.type, "public");
    strictEqual(object.asymmetricKeyType, "rsa");
    strictEqual(object.asymmetricKeyDetails.modulusLength, 2048);
    strictEqual(object.asymmetricKeyDetails.publicExponent, 65537n);

    // And back the other way: a node:crypto key hands Web Crypto something
    // it can verify with, so a signature made on one side checks on the other.
    const data = Buffer.from("bridge");
    const signature = sign("sha256", data, createPrivateKey(RSA));
    strictEqual(
      await crypto.subtle.verify(
        { name: "RSASSA-PKCS1-v1_5" }, imported, signature, data),
      true,
    );

    // An unextractable key must not compare equal to anything, itself
    // included -- equality reads the material it is not allowed to expose.
    const sealed = await crypto.subtle.importKey(
      "spki",
      spki,
      { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
      false,
      ["verify"],
    );
    strictEqual(KeyObject.from(sealed).equals(object), false);

    // Import now validates: a malformed SPKI fails here, not at first use.
    await (async () => {
      let threw = false;
      try {
        await crypto.subtle.importKey(
          "spki", new Uint8Array([1, 2, 3]),
          { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" }, true, ["verify"]);
      } catch { threw = true; }
      strictEqual(threw, true);
    })();
  },
};

export const ecdhDerivation = {
  async test() {
    // Two parties, one shared secret: the whole point of ECDH is that both
    // sides compute the same bytes from opposite halves of the key pairs.
    for (const [curve, size] of [["P-256", 32], ["P-384", 48], ["P-521", 66]]) {
      const alice = await crypto.subtle.generateKey(
        { name: "ECDH", namedCurve: curve }, false, ["deriveBits"]);
      const bob = await crypto.subtle.generateKey(
        { name: "ECDH", namedCurve: curve }, false, ["deriveBits"]);

      const mine = await crypto.subtle.deriveBits(
        { name: "ECDH", public: bob.publicKey }, alice.privateKey, null);
      const theirs = await crypto.subtle.deriveBits(
        { name: "ECDH", public: alice.publicKey }, bob.privateKey, null);

      strictEqual(mine.byteLength, size);
      deepStrictEqual(
        Array.from(new Uint8Array(mine)), Array.from(new Uint8Array(theirs)));

      // A shorter length truncates; a longer one is refused rather than
      // padded, which would silently weaken the key it produces.
      const short = await crypto.subtle.deriveBits(
        { name: "ECDH", public: bob.publicKey }, alice.privateKey, 128);
      strictEqual(short.byteLength, 16);
      let threw = false;
      try {
        await crypto.subtle.deriveBits(
          { name: "ECDH", public: bob.publicKey }, alice.privateKey,
          (size + 1) * 8);
      } catch { threw = true; }
      strictEqual(threw, true);
    }

    // deriveKey lands a usable AES key, not just bytes.
    const a = await crypto.subtle.generateKey(
      { name: "ECDH", namedCurve: "P-256" }, false, ["deriveKey"]);
    const b = await crypto.subtle.generateKey(
      { name: "ECDH", namedCurve: "P-256" }, false, ["deriveKey"]);
    const key = await crypto.subtle.deriveKey(
      { name: "ECDH", public: b.publicKey },
      a.privateKey,
      { name: "AES-GCM", length: 256 },
      true,
      ["encrypt", "decrypt"],
    );
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const sealed = await crypto.subtle.encrypt(
      { name: "AES-GCM", iv }, key, new TextEncoder().encode("shared"));
    const opened = await crypto.subtle.decrypt(
      { name: "AES-GCM", iv }, key, sealed);
    strictEqual(new TextDecoder().decode(opened), "shared");
  },
};
