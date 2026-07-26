// IdentityTransformStream / FixedLengthStream — Cloudflare's byte
// pass-through transforms. They predate the standard TransformStream
// constructor and are kept for compatibility: the writable side takes
// only ArrayBuffer/ArrayBufferView, the readable side emits Uint8Array.
//
// Compiled on first access (see LAZY_GLOBALS); a bundle that never names
// either global never pays for this file.
(() => {

const NOT_BYTES =
  'This TransformStream is being used as a byte stream, but received ' +
  'an object of non-ArrayBuffer/ArrayBufferView type on its writable ' +
  'side.';

// No copy: a write is only observable once it has been read, so the
// writer cannot safely reuse the buffer before then either.
function bytes(chunk) {
  if (ArrayBuffer.isView(chunk))
    return new Uint8Array(chunk.buffer, chunk.byteOffset,
                          chunk.byteLength);
  if (chunk instanceof ArrayBuffer) return new Uint8Array(chunk);
  throw new TypeError(NOT_BYTES);
}

// FixedLengthStream's expected length, handed to the base constructor
// across super(). A field would arrive too late — super() is what builds
// the transformer that enforces it.
let expected;

class IdentityTransformStream extends TransformStream {
  constructor(_queuingStrategy) {
    const limit = expected;
    expected = undefined;
    let seen = 0;
    super({
      transform(chunk, controller) {
        const view = bytes(chunk);
        seen += view.byteLength;
        if (limit !== undefined && seen > limit)
          throw new TypeError(
            'Attempt to write too many bytes through a ' +
            'FixedLengthStream.');
        controller.enqueue(view);
      },
      flush() {
        if (limit !== undefined && seen < limit)
          throw new TypeError(
            'FixedLengthStream did not see all expected bytes before ' +
            'close().');
      },
    });
    // FixedLengthStream implies Content-Length when its readable is a
    // fetch body.
    if (limit !== undefined) this.readable._expectedLength = limit;
  }
}

class FixedLengthStream extends IdentityTransformStream {
  constructor(expectedLength, queuingStrategy) {
    // Workerd coerces through jsg's integer conversion, so
    // a fraction truncates (0.00001 → 0) and -0 is 0.
    const length = Math.trunc(Number(expectedLength));
    if (!Number.isInteger(length) || length < 0 ||
        length > Number.MAX_SAFE_INTEGER)
      throw new TypeError(
        'FixedLengthStream requires an integer expected length less ' +
        'than 2^53.');
    expected = length;
    super(queuingStrategy);
  }
}

for (const [cls, name] of [
  [IdentityTransformStream, 'IdentityTransformStream'],
  [FixedLengthStream, 'FixedLengthStream'],
])
  Object.defineProperty(cls.prototype, Symbol.toStringTag,
                        { value: name, configurable: true });

return { IdentityTransformStream, FixedLengthStream };
})()
