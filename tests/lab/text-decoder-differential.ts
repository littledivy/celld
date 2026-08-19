// Feedback loop for celld.dev#155.
//   correctness: celld's TextDecoder against the host's, over a corpus of
//                invalid sequences, BOMs and split reads, each case run
//                bare and behind and in front of 4 KiB of filler.
//   speed:       decode time across sizes, run after the correctness
//                pass. That order is the point: the bug was that a JS
//                decoder's speed depended on what V8 had seen before it,
//                so a measurement on a fresh cell hid it.
// usage: deno run -A text-decoder-differential.ts /path/to/celld
const binary = Deno.args[0];
const dataDir = await Deno.makeTempDir({ prefix: "celld-decoder-" });
const scriptPath = `${dataDir}/w.js`;
await Deno.writeTextFile(
  scriptPath,
  `// Fingerprint a string by length and its code units, so a mismatch
// anywhere in it shows up without shipping the string back.
const fingerprint = (s) => {
  let a = 1, b = 0;
  for (let i = 0; i < s.length; i++) {
    a = (a + s.charCodeAt(i)) % 65521;
    b = (b + a) % 65521;
  }
  return s.length + ":" + ((b << 16) | a);
};
export default {
  async fetch(request) {
    const url = new URL(request.url);
    const body = new Uint8Array(await request.arrayBuffer());
    if (url.searchParams.get("mode") === "bench") {
      // Repeat and take the best: one cold decode measures the JIT as
      // much as the decoder.
      const reps = Number(url.searchParams.get("reps") || "5");
      // A small decode is far under the resolution of Date.now(), so
      // time a batch of them and divide. Best of five batches.
      const batch = Number(url.searchParams.get("batch") || "1");
      let best = Infinity, len = 0;
      for (let i = 0; i < reps; i++) {
        const t0 = Date.now();
        for (let k = 0; k < batch; k++) {
          len = new TextDecoder().decode(body).length;
        }
        const us = (Date.now() - t0) * 1000 / batch;
        if (us < best) best = us;
      }
      return Response.json({ us: best, len });
    }
    const label = url.searchParams.get("label") || "utf-8";
    const fatal = url.searchParams.get("fatal") === "1";
    const ignoreBOM = url.searchParams.get("ignoreBOM") === "1";
    const split = Number(url.searchParams.get("split") || "0");
    try {
      const dec = new TextDecoder(label, { fatal, ignoreBOM });
      let out = "";
      if (split > 0) {
        // Streaming across an arbitrary boundary exercises the pending
        // partial-sequence path.
        out += dec.decode(body.subarray(0, split), { stream: true });
        out += dec.decode(body.subarray(split), { stream: true });
        out += dec.decode(new Uint8Array(0));
      } else {
        out = dec.decode(body);
      }
      return Response.json({ ok: true, fp: fingerprint(out) });
    } catch (error) {
      return Response.json({ ok: false, err: String(error && error.name) });
    }
  },
};`,
);

const port = 20000 + Math.floor(Math.random() * 20000);
const origin = `http://127.0.0.1:${port}`;
const child = new Deno.Command(binary, {
  env: {
    ...Deno.env.toObject(),
    CELLD_ADDR: `127.0.0.1:${port}`,
    CELLD_MAX_RESIDENT_CELLS: "1",
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DATA_DIR: dataDir,
  },
  stdout: "piped",
  stderr: "piped",
}).spawn();
const stderrText = new Response(child.stderr).text();
const stdoutText = new Response(child.stdout).text();
const deadline = Date.now() + 15_000;
while (Date.now() < deadline) {
  try {
    if ((await fetch(`${origin}/__celld/health`)).ok) break;
  } catch { /* starting */ }
  await new Promise((r) => setTimeout(r, 25));
}

function fingerprint(s: string) {
  let a = 1, b = 0;
  for (let i = 0; i < s.length; i++) {
    a = (a + s.charCodeAt(i)) % 65521;
    b = (b + a) % 65521;
  }
  return s.length + ":" + ((b << 16) | a);
}

const enc = new TextEncoder();
const utf16 = (text: string, be: boolean) => {
  const out = new Uint8Array(text.length * 2);
  for (let i = 0; i < text.length; i++) {
    const unit = text.charCodeAt(i);
    out[i * 2 + (be ? 0 : 1)] = unit >> 8;
    out[i * 2 + (be ? 1 : 0)] = unit & 0xff;
  }
  return out;
};
const bytes = (...values: number[]) => Uint8Array.from(values);
const join = (...parts: Uint8Array[]) => {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
};

// Cases per label. A label only gets cases that are meaningful for it, so
// a utf-16 mismatch is not drowned in utf-8 sequences read two bytes at a
// time.
const utf8Cases: Array<[string, Uint8Array]> = [
  ["empty", new Uint8Array(0)],
  ["ascii", enc.encode("hello world")],
  ["latin1", enc.encode("naïve café résumé")],
  ["cjk", enc.encode("日本語のテキスト")],
  ["emoji astral", enc.encode("a🙂b👨‍👩‍👧‍👦c")],
  ["bom + text", bytes(0xEF, 0xBB, 0xBF, 0x68, 0x69)],
  ["bom only", bytes(0xEF, 0xBB, 0xBF)],
  ["lone continuation", bytes(0x80, 0x41)],
  ["truncated 2-byte", bytes(0xC3)],
  ["truncated 3-byte", bytes(0xE6, 0x97)],
  ["truncated 4-byte", bytes(0xF0, 0x9F, 0x99)],
  ["overlong 2-byte", bytes(0xC0, 0xAF)],
  ["overlong 3-byte", bytes(0xE0, 0x80, 0xAF)],
  ["surrogate encoded", bytes(0xED, 0xA0, 0x80)],
  ["above u+10ffff", bytes(0xF5, 0x80, 0x80, 0x80)],
  ["f4 out of range", bytes(0xF4, 0x90, 0x80, 0x80)],
  ["invalid then valid", bytes(0xFF, 0x41, 0xC3, 0xA9)],
  ["all high bytes", Uint8Array.from({ length: 64 }, (_, i) => 0x80 + (i % 128))],
  ["mixed long", enc.encode("aé日🙂".repeat(5000))],
];
{
  // xorshift32, not an LCG: `seed * 1103515245` passes 2^53 and loses the
  // low bits to the float mantissa before the mask, so the LCG this
  // replaces drew 21 distinct bytes over 20000 draws and nearly all of
  // them were zero. The "random" case was a block of NUL.
  const random = new Uint8Array(20000);
  let seed = 12345;
  for (let i = 0; i < random.length; i++) {
    seed ^= seed << 13;
    seed ^= seed >>> 17;
    seed ^= seed << 5;
    random[i] = (seed >>> 0) & 0xff;
  }
  utf8Cases.push(["random bytes", random]);
}

const utf16Cases = (be: boolean): Array<[string, Uint8Array]> => {
  const bom = be ? bytes(0xFE, 0xFF) : bytes(0xFF, 0xFE);
  const wrongBom = be ? bytes(0xFF, 0xFE) : bytes(0xFE, 0xFF);
  return [
    ["empty", new Uint8Array(0)],
    ["ascii", utf16("hello world", be)],
    ["cjk", utf16("日本語のテキスト", be)],
    ["astral", utf16("a🙂b", be)],
    ["bom + text", join(bom, utf16("hi", be))],
    ["bom only", bom],
    ["wrong-endian bom", join(wrongBom, utf16("hi", be))],
    ["odd trailing byte", join(utf16("A", be), bytes(0x42))],
    ["lone lead surrogate", utf16("A\uD800", be)],
    ["lone trail surrogate", utf16("A\uDC00", be)],
    ["lead then ascii", join(utf16("\uD800", be), utf16("A", be))],
    // A pending lead surrogate and a pending lead byte at the end of the
    // queue are one error between them, not one each.
    ["lead + odd byte", join(utf16("A\uD800", be), bytes(0x42))],
    ["trail + odd byte", join(utf16("A\uDC00", be), bytes(0x42))],
    ["long", utf16("aé日".repeat(5000), be)],
  ];
};

const labels: Array<[string, Array<[string, Uint8Array]>]> = [
  ["utf-8", utf8Cases],
  ["utf-16le", utf16Cases(false)],
  ["utf-16be", utf16Cases(true)],
];

// One decoder now takes every buffer, so padding no longer crosses a
// path boundary. It stays because size still changes what encoding_rs
// does internally — a long buffer takes a different code path from a
// short one, and a case at the end of 4 KiB of filler is decoded after
// the decoder has already produced output.
const PAD = 4096;
const padding = enc.encode("x".repeat(PAD));
const paddingUtf16 = utf16("x".repeat(PAD), false);

async function check(
  name: string,
  label: string,
  input: Uint8Array,
  fatal: boolean,
  ignoreBOM: boolean,
  split: number,
) {
  let expected: string;
  try {
    const dec = new TextDecoder(label, { fatal, ignoreBOM });
    let text: string;
    if (split > 0) {
      text = dec.decode(input.subarray(0, split), { stream: true }) +
        dec.decode(input.subarray(split), { stream: true }) +
        dec.decode(new Uint8Array(0));
    } else {
      text = dec.decode(input);
    }
    expected = `ok:${fingerprint(text)}`;
  } catch (error) {
    expected = `throw:${(error as Error).name}`;
  }
  const query = `label=${label}&fatal=${fatal ? 1 : 0}` +
    `&ignoreBOM=${ignoreBOM ? 1 : 0}&split=${split}`;
  const response = await fetch(`${origin}/d?${query}`, {
    method: "POST",
    body: input as BufferSource,
  });
  const got = await response.json();
  const actual = got.ok ? `ok:${got.fp}` : `throw:${got.err}`;
  if (actual === expected) return 0;
  console.log(
    `  MISMATCH ${label} ${name} fatal=${fatal} ignoreBOM=${ignoreBOM}` +
      ` split=${split}\n    native=${expected}\n    celld =${actual}`,
  );
  return 1;
}

let failures = 0;
console.log("correctness (celld vs native)\n");
for (const [label, cases] of labels) {
  const pad = label === "utf-8" ? padding : paddingUtf16;
  for (const [name, input] of cases) {
    for (const fatal of [false, true]) {
      for (const ignoreBOM of [false, true]) {
        failures += await check(name, label, input, fatal, ignoreBOM, 0);
        // The same bytes with enough padding to cross into the host
        // decoder. The filler is valid in both encodings, so any
        // difference in the result comes from the case itself. Padding
        // goes on both sides in turn: a prefix moves a BOM off offset 0
        // and stops the case testing BOM handling at all, and a suffix
        // moves what was the end of the buffer, which is where a
        // truncated sequence is decided.
        failures += await check(
          `${name} (padded before)`,
          label,
          join(pad, input),
          fatal,
          ignoreBOM,
          0,
        );
        failures += await check(
          `${name} (padded after)`,
          label,
          join(input, pad),
          fatal,
          ignoreBOM,
          0,
        );
      }
    }
    // Streaming: split at a few boundaries, including one past the size
    // threshold when the case is long enough to have one.
    for (const split of [1, 2, 3, Math.floor(input.length / 2)]) {
      if (split <= 0 || split >= input.length) continue;
      failures += await check(name, label, input, false, false, split);
    }
  }
}
console.log(failures === 0 ? "  all cases match\n" : `  ${failures} MISMATCHES\n`);

// Speed. `cold` is a cell that has decoded nothing else; `warm` is the same
// cell after the correctness pass above, which is the state a real cell
// reaches after a few hundred requests. They have to stay within a small
// factor of each other -- when the bulk decode ran in JS they differed by
// ten times, because V8 had tiered the decoder on the wrong feedback.
console.log("speed\n");
async function bench(size: number, batch: number) {
  const unit = enc.encode("abcdé日🙂");
  const buf = new Uint8Array(Math.floor(size / unit.length) * unit.length);
  for (let off = 0; off < buf.length; off += unit.length) buf.set(unit, off);
  const response = await fetch(`${origin}/d?mode=bench&batch=${batch}`, {
    method: "POST",
    body: buf as BufferSource,
  });
  return (await response.json()) as { us: number; len: number };
}
// Small sizes measure the op round trip, which is what a `request.text()`
// on a small body pays. They are here because that cost is the whole
// argument for the JS decoders this change removed.
for (const size of [128, 512, 1023]) {
  const got = await bench(size, 20000);
  console.log(
    `  ${String(size).padStart(6)}B    ${got.us.toFixed(2).padStart(8)}us  ` +
      `len=${got.len}`,
  );
}
for (const mib of [1, 2, 4, 8]) {
  const got = await bench(mib * 1024 * 1024, 1);
  console.log(
    `  ${String(mib).padStart(4)}MiB  ${(got.us / 1000).toFixed(2).padStart(8)}ms  ` +
      `len=${got.len}`,
  );
}

try {
  child.kill("SIGKILL");
} catch { /* gone */ }
await child.status;
await stderrText;
await stdoutText;
await Deno.remove(dataDir, { recursive: true });
Deno.exit(failures === 0 ? 0 : 1);
