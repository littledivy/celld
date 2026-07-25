// node:events for Cells.
//
// Injected lazily into the generated stub module, so an isolate that never
// imports it pays nothing. Bundles reach for EventEmitter at module scope, so
// a pass-through proxy silently breaks them: `on()` would appear to register
// a handler that never fires.
(() => {
  const kMax = Symbol("maxListeners");

  class EventEmitter {
    constructor() {
      this._events = new Map();
      this[kMax] = undefined;
    }

    _list(type, create) {
      if (!this._events) this._events = new Map();
      let list = this._events.get(type);
      if (!list && create) {
        list = [];
        this._events.set(type, list);
      }
      return list;
    }

    addListener(type, listener) { return this.on(type, listener); }

    on(type, listener) {
      if (typeof listener !== "function")
        throw new TypeError("The listener must be a function");
      this._list(type, true).push(listener);
      return this;
    }

    prependListener(type, listener) {
      if (typeof listener !== "function")
        throw new TypeError("The listener must be a function");
      this._list(type, true).unshift(listener);
      return this;
    }

    once(type, listener) {
      return this.on(type, EventEmitter._wrapOnce(this, type, listener));
    }

    prependOnceListener(type, listener) {
      return this.prependListener(
        type, EventEmitter._wrapOnce(this, type, listener));
    }

    static _wrapOnce(emitter, type, listener) {
      if (typeof listener !== "function")
        throw new TypeError("The listener must be a function");
      const wrapper = function (...args) {
        emitter.removeListener(type, wrapper);
        return listener.apply(emitter, args);
      };
      wrapper.listener = listener;
      return wrapper;
    }

    removeListener(type, listener) {
      const list = this._list(type, false);
      if (!list) return this;
      // Remove the most recently added match, as Node does.
      for (let i = list.length - 1; i >= 0; i--) {
        if (list[i] === listener || list[i].listener === listener) {
          list.splice(i, 1);
          break;
        }
      }
      if (list.length === 0) this._events.delete(type);
      return this;
    }

    off(type, listener) { return this.removeListener(type, listener); }

    removeAllListeners(type) {
      if (!this._events) return this;
      if (type === undefined) this._events.clear();
      else this._events.delete(type);
      return this;
    }

    emit(type, ...args) {
      const list = this._list(type, false);
      if (!list || list.length === 0) {
        // Node throws an unhandled 'error' event rather than dropping it.
        if (type === "error") {
          const error = args[0];
          throw error instanceof Error
            ? error
            : Object.assign(
              new Error("Unhandled error. (" + String(error) + ")"),
              { context: error });
        }
        return false;
      }
      // Copy: a listener may add or remove listeners while dispatching.
      for (const listener of list.slice()) listener.apply(this, args);
      return true;
    }

    listeners(type) {
      const list = this._list(type, false);
      return list ? list.map((l) => l.listener || l) : [];
    }

    rawListeners(type) {
      const list = this._list(type, false);
      return list ? list.slice() : [];
    }

    listenerCount(type) {
      const list = this._list(type, false);
      return list ? list.length : 0;
    }

    eventNames() {
      return this._events ? [...this._events.keys()] : [];
    }

    setMaxListeners(n) { this[kMax] = n; return this; }

    getMaxListeners() {
      return this[kMax] === undefined
        ? EventEmitter.defaultMaxListeners : this[kMax];
    }
  }

  EventEmitter.defaultMaxListeners = 10;
  EventEmitter.EventEmitter = EventEmitter;
  EventEmitter.captureRejectionSymbol = Symbol.for("nodejs.rejection");
  EventEmitter.errorMonitor = Symbol("events.errorMonitor");

  // Static helpers.
  EventEmitter.once = (emitter, type) =>
    new Promise((resolve, reject) => {
      const target = emitter.addEventListener ? emitter : null;
      if (target) {
        target.addEventListener(
          type, (event) => resolve([event]), { once: true });
        return;
      }
      emitter.once(type, (...args) => resolve(args));
      if (type !== "error" && typeof emitter.once === "function")
        emitter.once("error", reject);
    });

  EventEmitter.listenerCount = (emitter, type) => emitter.listenerCount(type);

  globalThis.__eventsModule = EventEmitter;
})();
