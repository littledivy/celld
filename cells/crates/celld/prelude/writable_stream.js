// WritableStream (WHATWG subset)

// Brand-check sentinel for internal construction.
const _ws_brand = Symbol("WritableStream");
const _wsc_brand = Symbol("WritableStreamController");

class WritableStreamDefaultController {
  #stream;
  #abortController;

  constructor(brand, stream) {
    if (brand !== _wsc_brand)
      throw new TypeError(
        "WritableStreamDefaultController cannot be " +
        "constructed directly");
    this.#stream = stream;
    // Spec: [[signal]] is an AbortSignal that fires
    // when the stream is aborted, letting sinks cancel
    // in-flight work. Lazily pair with an internal
    // AbortController so the signal survives the full
    // lifetime of the controller.
    this.#abortController = new AbortController();
    stream._signalAbort = (reason) => {
      if (!this.#abortController.signal.aborted) {
        this.#abortController.abort(reason);
      }
    };
  }

  error(e) {
    const s = this.#stream;
    if (s._state === 'writable' ||
        s._state === 'waiting') {
      s._errorStream(e);
    }
  }

  get signal() {
    return this.#abortController.signal;
  }
}

class WritableStreamDefaultWriter {
  #stream;
  #released = false;
  #closedPromise;
  #closedResolve;
  #closedReject;
  #readyPromise;
  #readyResolve;
  #readyReject;

  constructor(stream) {
    if (!(stream instanceof WritableStream))
      throw new TypeError(
        "WritableStreamDefaultWriter requires a " +
        "WritableStream argument");
    if (stream._locked)
      throw new TypeError("WritableStream is locked");
    this.#stream = stream;
    stream._locked = true;
    stream._writer = this;

    // Closed promise. Same pattern as ReadableStream
    // (#105): attach a no-op sink so V8 doesn't fire
    // unhandled-rejection when the writer is aborted
    // and the user never touched writer.closed. User
    // `await writer.closed` still sees the rejection
    // because the promise is shared.
    this.#closedPromise = new Promise((res, rej) => {
      this.#closedResolve = res;
      this.#closedReject = rej;
    });
    this.#closedPromise.catch(() => {});
    if (stream._state === 'closed') {
      this.#closedResolve();
    } else if (stream._state === 'errored') {
      this.#closedReject(stream._storedError);
    }

    // Ready promise.
    this._resetReady();
    if (stream._state === 'writable' &&
        stream._queueSize < stream._hwm) {
      this.#readyResolve();
    } else if (stream._state === 'closed' ||
               stream._state === 'errored') {
      this.#readyResolve();
    }
  }

  _resetReady() {
    this.#readyPromise = new Promise((res, rej) => {
      this.#readyResolve = res;
      this.#readyReject = rej;
    });
    // Same pattern the constructor uses for the
    // closed promise: attach a no-op rejection sink
    // so V8 doesn't report an unhandled rejection
    // when ready is rejected by `_errorStream` and
    // the user never touched `writer.ready`. The
    // user awaiting writer.ready still sees the
    // rejection — the promise is shared. Without
    // this, a writable whose sink throws on the
    // first write produced both the user-visible
    // `await writer.write(…)` rejection AND a
    // ghost "Uncaught (in promise)" reported on
    // the freshly-reset ready promise (the
    // queueSize-just-hit-hwm case).
    this.#readyPromise.catch(() => {});
  }

  _resolveReady() {
    if (this.#readyResolve) this.#readyResolve();
  }

  _rejectReady(e) {
    if (this.#readyReject) {
      this.#readyReject(e);
      // Replace with a rejected promise so subsequent
      // reads of writer.ready get the error.
      this.#readyPromise = Promise.reject(e);
      // Prevent unhandled rejection.
      this.#readyPromise.catch(() => {});
      this.#readyResolve = null;
      this.#readyReject = null;
    }
  }

  _resolveClosed() {
    if (this.#closedResolve) this.#closedResolve();
  }

  _rejectClosed(e) {
    if (this.#closedReject) {
      this.#closedReject(e);
      this.#closedResolve = null;
      this.#closedReject = null;
    }
  }

  write(chunk) {
    if (this.#released)
      return Promise.reject(
        new TypeError("Writer released"));
    const s = this.#stream;
    if (s._state === 'errored')
      return Promise.reject(s._storedError);
    if (s._state === 'closed' ||
        s._state === 'closing')
      return Promise.reject(new TypeError(
        "Cannot write to a closing/closed stream"));
    let size = 1;
    if (s._sizeFn) {
      try { size = s._sizeFn(chunk); }
      catch (e) {
        s._errorStream(e);
        return Promise.reject(e);
      }
      if (!Number.isFinite(size) || size < 0) {
        const err = new RangeError(
          "invalid strategy size: " + size);
        s._errorStream(err);
        return Promise.reject(err);
      }
    }
    return new Promise((resolve, reject) => {
      s._queue.push({ chunk, resolve, reject, size });
      s._queueSize += size;
      // If over HWM, set ready to pending.
      if (s._queueSize >= s._hwm && s._writer)
        s._writer._resetReady();
      s._advanceQueue();
    });
  }

  close() {
    if (this.#released)
      return Promise.reject(
        new TypeError("Writer released"));
    const s = this.#stream;
    if (s._state === 'errored')
      return Promise.reject(new TypeError(
        "Cannot close an errored stream"));
    if (s._state === 'closed' ||
        s._state === 'closing')
      return Promise.reject(new TypeError(
        "Stream already closing/closed"));
    s._state = 'closing';
    return new Promise((resolve, reject) => {
      s._closeRequest = { resolve, reject };
      s._advanceQueue();
    });
  }

  abort(reason) {
    if (this.#released)
      return Promise.reject(
        new TypeError("Writer released"));
    return this.#stream.abort(reason);
  }

  releaseLock() {
    if (!this.#released && this.#stream) {
      this.#stream._locked = false;
      this.#stream._writer = null;
      this.#released = true;
    }
  }

  get desiredSize() {
    const s = this.#stream;
    if (s._state === 'errored') return null;
    if (s._state === 'closed') return 0;
    return s._hwm - s._queueSize;
  }

  get ready() { return this.#readyPromise; }
  get closed() { return this.#closedPromise; }
}

class WritableStream {
  _sink = null;
  _locked = false;
  _state = 'writable'; // writable|waiting|closing|closed|errored
  _storedError = null;
  _controller = null;
  _writer = null;
  _queue = [];
  _queueSize = 0;
  _writing = false;
  _inFlightWrite = null;
  _closeRequest = null;
  _hwm = 1;
  _started = false;

  constructor(underlyingSink, queuingStrategy) {
    // Per spec: extract strategy fields first. Size is
    // read and validated before highWaterMark; invalid
    // size must beat invalid highWaterMark.
    if (queuingStrategy !== undefined) {
      const size = queuingStrategy.size;
      if (size !== undefined
          && typeof size !== 'function')
        throw new TypeError(
          'strategy.size must be a function');
      this._sizeFn = size;
      const hwm = queuingStrategy.highWaterMark;
      if (hwm !== undefined) {
        const n = Number(hwm);
        if (Number.isNaN(n) || n < 0)
          throw new RangeError(
            'highWaterMark must be non-negative');
        this._hwm = n;
      }
    }
    const sink = underlyingSink || {};
    if (sink.type !== undefined)
      throw new RangeError("Invalid type");
    this._sink = sink;
    // Cache sink algorithms once per spec + bind this.
    this._startFn = sink.start;
    this._writeFn = sink.write;
    this._closeFn = sink.close;
    this._abortFn = sink.abort;
    this._controller = new WritableStreamDefaultController(
      _wsc_brand, this);
    const startResult = this._startFn
      ? this._startFn.call(sink, this._controller)
      : undefined;
    Promise.resolve(startResult).then(
      () => {
        this._started = true;
        this._advanceQueue();
      },
      (e) => this._errorStream(e)
    );
  }

  _advanceQueue() {
    if (!this._started) return;
    if (this._writing) return;
    if (this._state === 'errored') return;

    // If closing and queue empty, finish close.
    if (this._state === 'closing' &&
        this._queue.length === 0) {
      this._finishClose();
      return;
    }

    if (this._queue.length === 0) return;

    const entry = this._queue.shift();
    this._writing = true;

    let result;
    try {
      result = this._writeFn
        ? this._writeFn.call(
            this._sink, entry.chunk, this._controller)
        : undefined;
    } catch (e) {
      this._writing = false;
      this._queueSize -= entry.size ?? 1;
      if (this._queueSize < 0) this._queueSize = 0;
      entry.reject(e);
      this._errorStream(e);
      return;
    }
    Promise.resolve(result).then(
      () => {
        this._writing = false;
        this._queueSize -= entry.size ?? 1;
        if (this._queueSize < 0) this._queueSize = 0;
        entry.resolve(undefined);
        if (this._writer &&
            this._queueSize < this._hwm) {
          this._writer._resolveReady();
        }
        this._advanceQueue();
      },
      (e) => {
        this._writing = false;
        this._queueSize -= entry.size ?? 1;
        if (this._queueSize < 0) this._queueSize = 0;
        entry.reject(e);
        this._errorStream(e);
      }
    );
  }

  _finishClose() {
    if (this._state === 'closed') return;
    const doClose = () => {
      this._state = 'closed';
      if (this._closeRequest)
        this._closeRequest.resolve();
      if (this._writer)
        this._writer._resolveClosed();
    };
    if (this._closeFn) {
      Promise.resolve(
        this._closeFn.call(this._sink)).then(
        doClose,
        (e) => {
          if (this._closeRequest)
            this._closeRequest.reject(e);
          this._errorStream(e);
        }
      );
    } else {
      doClose();
    }
  }

  _errorStream(e) {
    if (this._state === 'errored') return;
    this._state = 'errored';
    this._storedError = e;
    // Reject all queued writes.
    for (const entry of this._queue)
      entry.reject(e);
    this._queue = [];
    this._queueSize = 0;
    if (this._closeRequest) {
      this._closeRequest.reject(e);
      this._closeRequest = null;
    }
    if (this._writer) {
      this._writer._rejectReady(e);
      this._writer._rejectClosed(e);
    }
  }

  getWriter() {
    return new WritableStreamDefaultWriter(this);
  }

  get locked() { return this._locked; }

  close() {
    if (this._locked)
      return Promise.reject(new TypeError(
        "Cannot close a locked stream"));
    if (this._state === 'closed' ||
        this._state === 'closing')
      return Promise.reject(new TypeError(
        "Stream already closing/closed"));
    this._state = 'closing';
    return new Promise((resolve, reject) => {
      this._closeRequest = { resolve, reject };
      this._advanceQueue();
    });
  }

  abort(reason) {
    if (this._state === 'closed')
      return Promise.resolve();
    if (this._state === 'errored')
      return Promise.reject(this._storedError);
    // Fire the controller's AbortSignal so sinks
    // watching controller.signal can cancel in-flight
    // work. Spec §4.4.7.
    if (this._signalAbort) this._signalAbort(reason);
    this._errorStream(reason);
    if (this._abortFn) {
      let result;
      try {
        result = this._abortFn.call(this._sink, reason);
      } catch (e) {
        return Promise.reject(e);
      }
      return Promise.resolve(result)
        .then(() => undefined);
    }
    return Promise.resolve();
  }
}

// Spec'd controller surface passed to transformer.start /
// transform / flush. Methods forward into the readable
// side's controller; `error()` also captures the first
// error so writer.close() can replay it (see the close
// path below for why that matters).
class TransformStreamDefaultController {
  #rsc;
  #onError;
  constructor(rsc, onError) {
    this.#rsc = rsc;
    this.#onError = onError;
  }
  enqueue(chunk) { this.#rsc.enqueue(chunk); }
  terminate() { this.#rsc.close(); }
  error(e) {
    this.#onError(e);
    this.#rsc.error(e);
  }
  get desiredSize() { return this.#rsc.desiredSize; }
}

// TransformStream — pairs a readable + writable
class TransformStream {
  readable;
  writable;

  constructor(transformer = {}, writableStrategy,
              readableStrategy) {
    // Cache transformer methods once (may include proto
    // chain); call with .call(transformer, ...) so `this`
    // binds per spec.
    const startFn = transformer.start;
    const transformFn = transformer.transform;
    const flushFn = transformer.flush;
    const cancelFn = transformer.cancel;
    let rsc;
    // State for cross-side coordination. cancelled →
    // transformer.cancel already ran (or started). flushing
    // → writable.close triggered flush(). Whichever fires
    // first wins; the other side becomes a no-op.
    let cancelled = false;
    let flushing = false;
    let writable;
    const runCancel = (reason) => {
      if (cancelled) return Promise.resolve();
      cancelled = true;
      if (!cancelFn) return Promise.resolve();
      return Promise.resolve(
        cancelFn.call(transformer, reason));
    };
    this.readable = new ReadableStream({
      start(c) { rsc = c; },
      async cancel(reason) {
        if (flushing) return;
        try {
          await runCancel(reason);
          writable?._errorStream(reason);
        } catch (e) {
          writable?._errorStream(e);
          throw e;
        }
      },
    }, {
      // Spec: the readable side defaults to a highWaterMark of 0,
      // unlike a bare ReadableStream's 1.
      highWaterMark: readableStrategy?.highWaterMark ?? 0,
      size: readableStrategy?.size,
    });
    // Track the first controller.error() so that
    // transformer.flush()'s side effect can be replayed
    // on writer.close() (rsc's error state is private).
    let readableError = null;
    const ctrl = new TransformStreamDefaultController(rsc, (e) => {
      if (readableError === null) readableError = e;
    });
    // start runs once at construction per spec. A throw — sync or
    // async — must error both sides rather than escape the
    // constructor, so wrap it: the executor turns a sync throw into
    // a rejection, and handing that to the writable's own start gate
    // rejects every queued write and the close.
    const started = startFn
      ? new Promise((res) => res(startFn.call(transformer, ctrl)))
      : undefined;
    started?.catch((e) => rsc.error(e));
    writable = new WritableStream({
      start() { return started; },
      async write(chunk) {
        if (!transformFn) { rsc.enqueue(chunk); return; }
        try {
          await transformFn.call(transformer, chunk, ctrl);
        } catch (e) {
          // Transform failure errors both sides.
          rsc.error(e);
          throw e;
        }
      },
      close() {
        if (cancelled) return;
        flushing = true;
        if (!flushFn) {
          rsc.close();
          return;
        }
        // Important: the sync throw case. A flush that
        // throws synchronously skips .then(..., onRejected)
        // on a Promise.resolve()-wrapped return, so any
        // rsc.error() handler attached that way never
        // fires. Defer flushFn into a thenable so sync
        // throws become async rejections that reach the
        // error arm below.
        return Promise.resolve().then(
          () => flushFn.call(transformer, ctrl),
        ).then(() => {
          // flush may have called controller.error;
          // propagate that to writer.close() so it
          // rejects with the original error.
          if (readableError !== null) throw readableError;
          rsc.close();
        }, (e) => {
          rsc.error(e);
          throw e;
        });
      },
      async abort(reason) {
        try {
          await runCancel(reason);
          rsc.error(reason);
        } catch (e) {
          rsc.error(e);
          throw e;
        }
      },
    }, writableStrategy);
    this.writable = writable;
  }
}

globalThis.WritableStream = WritableStream;
globalThis.WritableStreamDefaultWriter =
  WritableStreamDefaultWriter;
globalThis.WritableStreamDefaultController =
  WritableStreamDefaultController;
globalThis.TransformStream = TransformStream;
globalThis.TransformStreamDefaultController =
  TransformStreamDefaultController;
// Web IDL toStringTag.
for (const [cls, name] of [
  [WritableStream, 'WritableStream'],
  [WritableStreamDefaultWriter,
    'WritableStreamDefaultWriter'],
  [WritableStreamDefaultController,
    'WritableStreamDefaultController'],
  [TransformStream, 'TransformStream'],
  [TransformStreamDefaultController,
    'TransformStreamDefaultController'],
]) {
  Object.defineProperty(cls.prototype,
    Symbol.toStringTag,
    { value: name, configurable: true });
}
