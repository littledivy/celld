// celld's own TextDecoder coverage at size, for celld.dev#155.
//
// The vendored `encoding-test.js` next to this file is thorough about
// malformed input, BOMs and streaming, and every one of its buffers is a
// few bytes long. That was enough while utf-8 and utf-16 were decoded in
// JS, because a JS decoder treats a 3-byte buffer and a 3-megabyte one
// the same way. They go to encoding_rs now, which does not: it has a
// separate bulk path, it carries state between calls, and it decides a
// truncated sequence differently depending on whether more input can
// still arrive.
//
// So this suite runs adversarial input at sizes the vendored suite never
// reaches. Each case is decoded bare, behind filler, in front of filler,
// and one byte at a time as a stream, and every form must agree with the
// answer the standard gives. A decoder that is correct on 3 bytes and
// wrong on 3 kilobytes passes `encoding-test.js` and fails here.
import { strictEqual } from 'node:assert';

const enc = new TextEncoder();
const FFFD = '�';

const bytes = (...values) => Uint8Array.from(values);
const join = (...parts) => {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
};
const utf16 = (text, be) => {
  const out = new Uint8Array(text.length * 2);
  for (let i = 0; i < text.length; i++) {
    const unit = text.charCodeAt(i);
    out[i * 2 + (be ? 0 : 1)] = unit >> 8;
    out[i * 2 + (be ? 1 : 0)] = unit & 0xff;
  }
  return out;
};

// Decode one byte at a time, then flush. A streaming decoder must reach
// the same answer as a single call, because the bytes are the same.
const decodeStreaming = (label, input, options) => {
  const dec = new TextDecoder(label, options);
  let out = '';
  for (let i = 0; i < input.length; i++) {
    out += dec.decode(input.subarray(i, i + 1), { stream: true });
  }
  return out + dec.decode();
};

// `input` must decode to `expected`, bare and at size, in one call and as
// a stream. `filler` is a run of the same encoding that decodes to
// `fillerText`, so the expected answer at size is just concatenation.
const atEverySize = (label, input, expected, filler, fillerText) => {
  strictEqual(new TextDecoder(label).decode(input), expected, 'bare');
  strictEqual(decodeStreaming(label, input), expected, 'bare, streamed');
  strictEqual(
    new TextDecoder(label).decode(join(filler, input)),
    fillerText + expected,
    'behind filler',
  );
  strictEqual(
    new TextDecoder(label).decode(join(input, filler)),
    expected + fillerText,
    'in front of filler',
  );
  strictEqual(
    decodeStreaming(label, join(filler, input)),
    fillerText + expected,
    'behind filler, streamed',
  );
};

// 4 KiB, past anything a decoder is likely to treat as small.
const PAD = 4096;
const utf8Filler = enc.encode('x'.repeat(PAD));
const utf8FillerText = 'x'.repeat(PAD);

export const utf8MalformedAtSize = {
  test() {
    const cases = [
      [bytes(0x80, 0x41), FFFD + 'A', 'lone continuation'],
      [bytes(0xC3), FFFD, 'truncated 2-byte'],
      [bytes(0xE6, 0x97), FFFD, 'truncated 3-byte'],
      [bytes(0xF0, 0x9F, 0x99), FFFD, 'truncated 4-byte'],
      [bytes(0xC0, 0xAF), FFFD + FFFD, 'overlong 2-byte'],
      [bytes(0xE0, 0x80, 0xAF), FFFD + FFFD + FFFD, 'overlong 3-byte'],
      [bytes(0xED, 0xA0, 0x80), FFFD + FFFD + FFFD, 'surrogate encoded'],
      [bytes(0xF5, 0x80, 0x80, 0x80), FFFD.repeat(4), 'above u+10ffff'],
      [bytes(0xF4, 0x90, 0x80, 0x80), FFFD.repeat(4), 'f4 out of range'],
      [bytes(0xFF, 0x41, 0xC3, 0xA9), FFFD + 'Aé', 'invalid then valid'],
    ];
    for (const [input, expected, name] of cases) {
      try {
        atEverySize(
          'utf-8', input, expected, utf8Filler, utf8FillerText);
      } catch (error) {
        error.message = `${name}: ${error.message}`;
        throw error;
      }
    }
  },
};

export const utf8BomAtSize = {
  test() {
    const bom = bytes(0xEF, 0xBB, 0xBF);
    // A BOM is stripped only at the start of the stream, so it survives
    // when it sits behind filler. That distinction is exactly what a
    // decoder gets wrong when it is handed a buffer it did not start.
    strictEqual(new TextDecoder().decode(join(bom, utf8Filler)),
      utf8FillerText, 'bom then filler');
    strictEqual(new TextDecoder().decode(join(utf8Filler, bom)),
      utf8FillerText + '﻿', 'filler then bom');
    strictEqual(decodeStreaming('utf-8', join(bom, utf8Filler)),
      utf8FillerText, 'bom then filler, streamed');
    strictEqual(
      new TextDecoder('utf-8', { ignoreBOM: true })
        .decode(join(bom, utf8Filler)),
      '﻿' + utf8FillerText,
      'ignoreBOM keeps it',
    );
  },
};

export const utf8FatalAtSize = {
  test() {
    const bad = join(utf8Filler, bytes(0xC3), utf8Filler);
    let threw = false;
    try {
      new TextDecoder('utf-8', { fatal: true }).decode(bad);
    } catch (error) {
      threw = true;
      strictEqual(error.name, 'TypeError');
    }
    strictEqual(threw, true, 'fatal throws on a bad sequence at size');
    // The same decoder must be usable afterwards, and must not carry the
    // failed stream's state into the next decode.
    const dec = new TextDecoder('utf-8', { fatal: true });
    try {
      dec.decode(bad);
    } catch { /* expected */ }
    strictEqual(dec.decode(utf8Filler), utf8FillerText, 'usable after fatal');
  },
};

export const utf8LargeRoundTrip = {
  test() {
    // Every code-point width, past a megabyte, so the bulk path runs.
    const unit = 'aé日\u{1F642}';
    const text = unit.repeat(100_000);
    strictEqual(new TextDecoder().decode(enc.encode(text)), text);
    strictEqual(
      new TextDecoder().decode(enc.encode(text).buffer),
      text,
      'ArrayBuffer input',
    );
  },
};

export const utf16AtSize = {
  test() {
    for (const be of [false, true]) {
      const label = be ? 'utf-16be' : 'utf-16le';
      const filler = utf16('x'.repeat(PAD), be);
      const fillerText = 'x'.repeat(PAD);
      const cases = [
        [utf16('A\uD800', be), 'A' + FFFD, 'lone lead surrogate'],
        [utf16('A\uDC00', be), 'A' + FFFD, 'lone trail surrogate'],
        [utf16('a\u{1F642}b', be), 'a\u{1F642}b', 'astral pair'],
      ];
      for (const [input, expected, name] of cases) {
        try {
          atEverySize(label, input, expected, filler, fillerText);
        } catch (error) {
          error.message = `${label} ${name}: ${error.message}`;
          throw error;
        }
      }
      // An odd trailing byte cannot start a unit and is one error. A
      // pending lead surrogate in front of it does not make it two --
      // this shipped as two U+FFFD once, and only below a size
      // threshold, so it read as correct at every size the vendored
      // suite tries.
      strictEqual(
        new TextDecoder(label).decode(join(utf16('A', be), bytes(0x42))),
        'A' + FFFD,
        `${label} odd trailing byte`,
      );
      strictEqual(
        new TextDecoder(label).decode(
          join(utf16('A\uD800', be), bytes(0x42))),
        'A' + FFFD,
        `${label} lead surrogate then odd byte`,
      );
      strictEqual(
        new TextDecoder(label).decode(
          join(filler, utf16('A\uD800', be), bytes(0x42))),
        fillerText + 'A' + FFFD,
        `${label} lead surrogate then odd byte, at size`,
      );
    }
  },
};

export const utf16BomAtSize = {
  test() {
    for (const be of [false, true]) {
      const label = be ? 'utf-16be' : 'utf-16le';
      const bom = be ? bytes(0xFE, 0xFF) : bytes(0xFF, 0xFE);
      const wrong = be ? bytes(0xFF, 0xFE) : bytes(0xFE, 0xFF);
      const filler = utf16('x'.repeat(PAD), be);
      const fillerText = 'x'.repeat(PAD);
      strictEqual(new TextDecoder(label).decode(join(bom, filler)),
        fillerText, `${label} strips its own bom`);
      strictEqual(
        new TextDecoder(label, { ignoreBOM: true }).decode(join(bom, filler)),
        '﻿' + fillerText,
        `${label} ignoreBOM keeps it`,
      );
      // The other endianness's BOM is not a BOM here, so it decodes as a
      // character rather than disappearing.
      strictEqual(
        new TextDecoder(label).decode(join(wrong, filler)),
        '￾' + fillerText,
        `${label} keeps the wrong-endian bom`,
      );
    }
  },
};

export const legacyLabelAtSize = {
  test() {
    // The label set that never had a JS decoder, at size, so the change
    // that moved utf-8 onto the same ops is shown not to have moved the
    // rest off them.
    const high = new Uint8Array(PAD);
    high.fill(0x80); // windows-1252 0x80 is U+20AC
    strictEqual(
      new TextDecoder('windows-1252').decode(high),
      '€'.repeat(PAD),
    );
    strictEqual(
      decodeStreaming('windows-1252', high),
      '€'.repeat(PAD),
      'streamed',
    );
  },
};
