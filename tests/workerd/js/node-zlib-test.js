// SPDX-License-Identifier: Apache-2.0

import { deepStrictEqual } from 'node:assert';
import {
  deflateRawSync,
  deflateSync,
  gzipSync,
  gunzipSync,
  inflateRawSync,
  inflateSync,
} from 'node:zlib';

export const syncRoundTrips = {
  test() {
    const storage = Buffer.from([0xff, ...new TextEncoder().encode('cells'), 0xff]);
    const input = storage.subarray(1, -1);
    for (const [compress, decompress] of [
      [gzipSync, gunzipSync],
      [deflateSync, inflateSync],
      [deflateRawSync, inflateRawSync],
    ]) {
      deepStrictEqual(decompress(compress(input)), input);
    }
  },
};
