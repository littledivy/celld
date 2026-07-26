// Copyright Joyent, Inc. and other Node contributors. MIT license.
// Copyright (c) 2017-2022 Cloudflare, Inc. Apache-2.0 license.
//
// node:events conformance suite. Workerd has no node:events test at the
// pinned commit 191a27f941300dd8956f2afeb66c10a651108c0b — its EventEmitter
// (src/node/internal/events.ts) is a port of Node's lib/events.js, and it
// relies on Node upstream for behavioral coverage. These groups are therefore
// ported from Node's own corpus (nodejs/node test/parallel/
// test-event-emitter-*.js, test-events-once.js), reshaped into the Workerd
// suite form, plus the node:events assertions from Workerd's
// node-compat-v2-test.js. See node-events-cases.md.
import {
  deepStrictEqual,
  notStrictEqual,
  ok,
  rejects,
  strictEqual,
  throws,
} from 'node:assert';
import {
  EventEmitter,
  EventEmitterAsyncResource,
  addAbortListener,
  captureRejectionSymbol,
  errorMonitor,
  getEventListeners,
  getMaxListeners,
  listenerCount,
  on,
  once,
  usingDomains,
} from 'node:events';
import events from 'node:events';

// common.mustCall stand-in: returns a wrapper that counts calls; verify()
// asserts the exact count at the end of the group.
function mustCall(fn = () => {}, exact = 1) {
  const wrapper = function (...args) {
    wrapper.calls++;
    return fn.apply(this, args);
  };
  wrapper.calls = 0;
  wrapper.verify = () => strictEqual(
    wrapper.calls, exact, `expected ${exact} calls, got ${wrapper.calls}`);
  return wrapper;
}
const mustNotCall = () => mustCall(() => {
  throw new Error('must not be called');
}, 0);

// test-event-emitter-add-listeners.js
export const addListeners = {
  test() {
    {
      const ee = new EventEmitter();
      const eventsSeen = [];
      const listenersSeen = [];
      strictEqual(ee.addListener, ee.on);
      ee.on('newListener', function (event, listener) {
        if (event === 'newListener') return;
        eventsSeen.push(event);
        listenersSeen.push(listener);
      });
      const hello = mustCall((a, b) => {
        strictEqual(a, 'a');
        strictEqual(b, 'b');
      });
      // 'newListener' fires before the listener is added.
      ee.once('newListener', function (name, listener) {
        strictEqual(name, 'hello');
        strictEqual(listener, hello);
        deepStrictEqual(this.listeners('hello'), []);
      });
      ee.on('hello', hello);
      const fail = () => { throw new Error('unreached'); };
      ee.once('foo', fail);
      deepStrictEqual(['hello', 'foo'], eventsSeen);
      deepStrictEqual([hello, fail], listenersSeen);
      ee.emit('hello', 'a', 'b');
      hello.verify();
    }
    // Does not throw.
    new EventEmitter().setMaxListeners(0);
    {
      // A listener added from inside 'newListener' lands ahead of the
      // listener whose registration triggered it.
      const listen1 = () => {};
      const listen2 = () => {};
      const ee = new EventEmitter();
      ee.once('newListener', function () {
        deepStrictEqual(ee.listeners('hello'), []);
        ee.once('newListener', function () {
          deepStrictEqual(ee.listeners('hello'), []);
        });
        ee.on('hello', listen2);
      });
      ee.on('hello', listen1);
      deepStrictEqual(ee.listeners('hello'), [listen2, listen1]);
    }
  },
};

// test-event-emitter-once.js
export const onceListeners = {
  test() {
    const e = new EventEmitter();
    const hello = mustCall();
    e.once('hello', hello);
    e.emit('hello', 'a', 'b');
    e.emit('hello', 'a', 'b');
    hello.verify();

    const remove = () => { throw new Error('once->foo emitted'); };
    e.once('foo', remove);
    e.removeListener('foo', remove);
    e.emit('foo');

    // A once listener re-emitting its own event must not re-enter itself,
    // and must not disturb the other once listener for the same emit.
    const first = mustCall(() => e.emit('e'));
    const second = mustCall(() => {}, 2);
    e.once('e', first);
    e.on('e', second);
    e.emit('e');
    first.verify();
    second.verify();

    // Cover every emit arg-count path.
    for (let i = 0; i <= 4; ++i) {
      const ee = new EventEmitter();
      const args = ['foo'];
      for (let j = 0; j < i; ++j) args.push(j);
      const cb = mustCall((...params) => {
        deepStrictEqual(params, args.slice(1));
      });
      ee.once('foo', cb);
      EventEmitter.prototype.emit.apply(ee, args);
      cb.verify();
    }
  },
};

// test-event-emitter-prepend.js
export const prependListeners = {
  test() {
    const myEE = new EventEmitter();
    let m = 0;
    const last = mustCall(() => strictEqual(m, 2));
    const second = mustCall(() => strictEqual(m++, 1));
    const first = mustCall(() => strictEqual(m++, 0));
    myEE.on('foo', last);
    myEE.prependListener('foo', second);
    myEE.prependOnceListener('foo', first);
    myEE.emit('foo');
    last.verify();
    second.verify();
    first.verify();
  },
};

// test-event-emitter-modify-in-emit.js
export const modifyInEmit = {
  test() {
    let called = [];
    const e = new EventEmitter();
    function callback1() {
      called.push('callback1');
      e.on('foo', callback2);
      e.on('foo', callback3);
      e.removeListener('foo', callback1);
    }
    function callback2() {
      called.push('callback2');
      e.removeListener('foo', callback2);
    }
    function callback3() {
      called.push('callback3');
      e.removeListener('foo', callback3);
    }
    e.on('foo', callback1);
    strictEqual(e.listeners('foo').length, 1);
    e.emit('foo');
    strictEqual(e.listeners('foo').length, 2);
    deepStrictEqual(['callback1'], called);
    e.emit('foo');
    strictEqual(e.listeners('foo').length, 0);
    deepStrictEqual(['callback1', 'callback2', 'callback3'], called);
    e.emit('foo');
    deepStrictEqual(['callback1', 'callback2', 'callback3'], called);

    e.on('foo', callback1);
    e.on('foo', callback2);
    strictEqual(e.listeners('foo').length, 2);
    e.removeAllListeners('foo');
    strictEqual(e.listeners('foo').length, 0);

    // Removal during emit still dispatches to the emit-time snapshot.
    called = [];
    e.on('foo', callback2);
    e.on('foo', callback3);
    strictEqual(e.listeners('foo').length, 2);
    e.emit('foo');
    deepStrictEqual(['callback2', 'callback3'], called);
    strictEqual(e.listeners('foo').length, 0);
  },
};

// test-event-emitter-remove-listeners.js
export const removeListeners = {
  test() {
    const listener1 = () => {};
    const listener2 = () => {};
    {
      const ee = new EventEmitter();
      ee.on('hello', listener1);
      const cb = mustCall((name, listener) => {
        strictEqual(name, 'hello');
        strictEqual(listener, listener1);
      });
      ee.on('removeListener', cb);
      ee.removeListener('hello', listener1);
      cb.verify();
      deepStrictEqual([], ee.listeners('hello'));
    }
    {
      const ee = new EventEmitter();
      ee.on('hello', listener1);
      const cb = mustNotCall();
      ee.on('removeListener', cb);
      ee.removeListener('hello', listener2);
      cb.verify();
      deepStrictEqual([listener1], ee.listeners('hello'));
    }
    {
      const ee = new EventEmitter();
      ee.on('hello', listener1);
      ee.on('hello', listener2);
      const cb1 = mustCall((name, listener) => {
        strictEqual(name, 'hello');
        strictEqual(listener, listener1);
        deepStrictEqual([listener2], ee.listeners('hello'));
      });
      ee.once('removeListener', cb1);
      ee.removeListener('hello', listener1);
      cb1.verify();
      deepStrictEqual([listener2], ee.listeners('hello'));
    }
    {
      // Removing a once listener that already fired still emits
      // 'removeListener' with the original listener.
      const ee = new EventEmitter();
      ee.once('hello', listener1);
      const cb = mustCall((name, listener) => {
        strictEqual(name, 'hello');
        strictEqual(listener, listener1);
      });
      ee.on('removeListener', cb);
      ee.emit('hello');
      cb.verify();
    }
    {
      // A listener removed by an earlier listener during emit still runs
      // for that emit; it is gone for the next one.
      const ee = new EventEmitter();
      const listener4 = mustCall();
      const listener3 = mustCall(() => {
        ee.removeListener('hello', listener4);
      }, 2);
      ee.on('hello', listener3);
      ee.on('hello', listener4);
      ee.emit('hello');
      ee.emit('hello');
      listener3.verify();
      listener4.verify();
    }
    {
      const ee = new EventEmitter();
      deepStrictEqual(ee, ee.removeListener('foo', () => {}));
    }
    {
      // Going from two listeners to one collapses back to the bare-function
      // representation in `_events`, and re-adding appends after it.
      const ee = new EventEmitter();
      ee.on('foo', listener1);
      ee.on('foo', listener2);
      deepStrictEqual(ee.listeners('foo'), [listener1, listener2]);
      ee.removeListener('foo', listener1);
      strictEqual(ee._events.foo, listener2);
      ee.on('foo', listener1);
      deepStrictEqual(ee.listeners('foo'), [listener2, listener1]);
      ee.removeListener('foo', listener1);
      strictEqual(ee._events.foo, listener2);
    }
  },
};

// test-event-emitter-remove-all-listeners.js
export const removeAllListeners = {
  test() {
    {
      const ee = new EventEmitter();
      const noop = mustNotCall();
      ee.on('foo', noop);
      ee.on('bar', noop);
      ee.on('baz', noop);
      ee.on('baz', noop);
      const fooListeners = ee.listeners('foo');
      const barListeners = ee.listeners('bar');
      const bazListeners = ee.listeners('baz');
      const removed = [];
      ee.on('removeListener', (name) => removed.push(name));
      ee.removeAllListeners('bar');
      ee.removeAllListeners('baz');
      deepStrictEqual(removed.sort(), ['bar', 'baz', 'baz']);
      deepStrictEqual(ee.listeners('foo'), [noop]);
      deepStrictEqual(ee.listeners('bar'), []);
      deepStrictEqual(ee.listeners('baz'), []);
      // The listener arrays returned before removal stay unchanged, and new
      // calls return fresh arrays.
      deepStrictEqual(fooListeners, [noop]);
      deepStrictEqual(barListeners, [noop]);
      deepStrictEqual(bazListeners, [noop, noop]);
      notStrictEqual(ee.listeners('bar'), barListeners);
      notStrictEqual(ee.listeners('baz'), bazListeners);
      noop.verify();
    }
    {
      // removeAllListeners() emits 'removeListener' for every event, with
      // 'removeListener' itself last.
      const ee = new EventEmitter();
      ee.on('foo', mustNotCall());
      ee.on('bar', mustNotCall());
      const seen1 = [];
      const seen2 = [];
      ee.on('removeListener', (name) => seen1.push(name));
      ee.on('removeListener', (name) => seen2.push(name));
      ee.removeAllListeners();
      deepStrictEqual(seen1, ['foo', 'bar', 'removeListener']);
      deepStrictEqual(seen2, ['foo', 'bar']);
      deepStrictEqual([], ee.listeners('foo'));
      deepStrictEqual([], ee.listeners('bar'));
    }
    {
      // The 'removeListener' handler observes the shrinking listener list.
      const ee = new EventEmitter();
      let expectLength = 2;
      ee.on('removeListener', function () {
        strictEqual(expectLength--, this.listeners('baz').length);
      });
      ee.on('baz', mustNotCall());
      ee.on('baz', mustNotCall());
      ee.on('baz', mustNotCall());
      strictEqual(ee.listeners('baz').length, expectLength + 1);
      ee.removeAllListeners('baz');
      strictEqual(ee.listeners('baz').length, 0);
    }
    {
      const ee = new EventEmitter();
      deepStrictEqual(ee, ee.removeAllListeners());
    }
    {
      // Symbol events are removed too, and reported to 'removeListener'.
      const ee = new EventEmitter();
      const symbol = Symbol('symbol');
      const noop = mustNotCall();
      ee.on(symbol, noop);
      const cb = mustCall((...args) => deepStrictEqual(args, [symbol, noop]));
      ee.on('removeListener', cb);
      ee.removeAllListeners();
      cb.verify();
    }
  },
};

// test-event-emitter-listeners-side-effects.js, plus rawListeners.
export const listenersSideEffects = {
  test() {
    const e = new EventEmitter();
    const fail = () => { throw new Error('unreached'); };
    let fl = e.listeners('foo');
    ok(Array.isArray(fl));
    strictEqual(fl.length, 0);
    ok(!(e._events instanceof Object));
    deepStrictEqual(Object.keys(e._events), []);

    e.on('foo', fail);
    fl = e.listeners('foo');
    strictEqual(e._events.foo, fail);
    deepStrictEqual(fl, [fail]);

    e.listeners('bar');
    e.on('foo', ok);
    fl = e.listeners('foo');
    ok(Array.isArray(e._events.foo));
    strictEqual(e._events.foo.length, 2);
    deepStrictEqual(fl, [fail, ok]);

    // listeners() unwraps once wrappers; rawListeners() does not.
    const ee = new EventEmitter();
    const orig = () => {};
    ee.once('wrapped', orig);
    deepStrictEqual(ee.listeners('wrapped'), [orig]);
    const raw = ee.rawListeners('wrapped');
    strictEqual(raw.length, 1);
    notStrictEqual(raw[0], orig);
    strictEqual(raw[0].listener, orig);
  },
};

// test-event-emitter-listener-count.js
export const listenerCounts = {
  test() {
    const emitter = new EventEmitter();
    emitter.on('foo', () => {});
    emitter.on('foo', () => {});
    emitter.on('baz', () => {});
    emitter.on(123, () => {});
    strictEqual(EventEmitter.listenerCount(emitter, 'foo'), 2);
    strictEqual(listenerCount(emitter, 'foo'), 2);
    strictEqual(emitter.listenerCount('foo'), 2);
    strictEqual(emitter.listenerCount('bar'), 0);
    strictEqual(emitter.listenerCount('baz'), 1);
    strictEqual(emitter.listenerCount(123), 1);
  },
};

// test-event-emitter-get-max-listeners.js and defaultMaxListeners handling.
export const maxListeners = {
  test() {
    const emitter = new EventEmitter();
    strictEqual(emitter.getMaxListeners(), EventEmitter.defaultMaxListeners);
    emitter.setMaxListeners(0);
    strictEqual(emitter.getMaxListeners(), 0);
    emitter.setMaxListeners(3);
    strictEqual(emitter.getMaxListeners(), 3);
    strictEqual(getMaxListeners(emitter), 3);

    // Undocumented but Node-supported: prototype methods on a bare object.
    const recv = {};
    EventEmitter.prototype.on.call(recv, 'event', () => {});
    EventEmitter.prototype.on.call(recv, 'event', () => {});

    for (const bad of [NaN, -1, 'and even this']) {
      throws(() => emitter.setMaxListeners(bad),
        { code: 'ERR_OUT_OF_RANGE', name: 'RangeError' });
      throws(() => { events.defaultMaxListeners = bad; },
        { code: 'ERR_OUT_OF_RANGE', name: 'RangeError' });
    }

    strictEqual(EventEmitter.defaultMaxListeners, 10);
    EventEmitter.defaultMaxListeners = 20;
    strictEqual(new EventEmitter().getMaxListeners(), 20);
    EventEmitter.defaultMaxListeners = 10;

    // events.setMaxListeners(n) sets the default; with targets it applies
    // to each EventEmitter or EventTarget, and rejects anything else.
    events.setMaxListeners(30);
    strictEqual(EventEmitter.defaultMaxListeners, 30);
    events.setMaxListeners(10);
    const target = new EventEmitter();
    events.setMaxListeners(2, target, new EventTarget());
    strictEqual(target.getMaxListeners(), 2);
    throws(() => events.setMaxListeners(1, {}),
      { code: 'ERR_INVALID_ARG_TYPE' });
  },
};

// test-event-emitter-invalid-listener.js
export const invalidListener = {
  test() {
    for (const method of
        ['on', 'once', 'removeListener', 'prependOnceListener']) {
      throws(() => {
        const ee = new EventEmitter();
        ee[method]('foo', null);
      }, {
        code: 'ERR_INVALID_ARG_TYPE',
        name: 'TypeError',
        message: 'The "listener" argument must be of type function. ' +
                 'Received null',
      });
    }
  },
};

// test-event-emitter-errors.js and the Error-instance rethrow.
export const unhandledError = {
  test() {
    const EE = new EventEmitter();
    throws(() => EE.emit('error', 'Accepts a string'), {
      code: 'ERR_UNHANDLED_ERROR',
      name: 'Error',
      message: "Unhandled error. ('Accepts a string')",
    });
    throws(() => EE.emit('error', { message: 'Error!' }), {
      code: 'ERR_UNHANDLED_ERROR',
      name: 'Error',
      message: "Unhandled error. ({ message: 'Error!' })",
    });
    throws(() => EE.emit('error', {
      message: 'Error!',
      [Symbol.for('nodejs.util.inspect.custom')]() { throw new Error(); },
    }), {
      code: 'ERR_UNHANDLED_ERROR',
      name: 'Error',
      message: 'Unhandled error. ([object Object])',
    });
    // An Error argument is rethrown as-is; the raw value rides on .context.
    const err = new Error('boom');
    throws(() => EE.emit('error', err), (caught) => caught === err);
    try {
      EE.emit('error', 42);
    } catch (wrapped) {
      strictEqual(wrapped.context, 42);
    }
    // emit('error') returns true once a handler exists.
    EE.on('error', mustCall());
    strictEqual(EE.emit('error', new Error('handled')), true);
  },
};

// test-event-emitter-error-monitor.js
export const errorMonitorGroup = {
  async test() {
    const EE = new EventEmitter();
    const theErr = new Error('MyError');
    const monitor = mustCall((e) => strictEqual(e, theErr), 3);
    EE.on(errorMonitor, monitor);

    // Monitoring does not consume the event: it still throws unhandled.
    throws(() => EE.emit('error', theErr), (e) => e === theErr);
    // And does not prevent a real handler from firing.
    EE.once('error', mustCall((e) => strictEqual(e, theErr)));
    EE.emit('error', theErr);
    queueMicrotask(() => EE.emit('error', theErr));
    await rejects(once(EE, 'notTriggered'), (e) => e === theErr);
    // Only 'error' goes through the monitor.
    EE.on('aEvent', mustCall());
    EE.emit('aEvent');
    monitor.verify();
  },
};

// test-event-emitter-symbols.js
export const symbolEvents = {
  test() {
    const ee = new EventEmitter();
    const foo = Symbol('foo');
    const listener = mustCall();
    ee.on(foo, listener);
    deepStrictEqual(ee.listeners(foo), [listener]);
    ee.emit(foo);
    ee.removeAllListeners();
    deepStrictEqual(ee.listeners(foo), []);
    ee.on(foo, listener);
    deepStrictEqual(ee.listeners(foo), [listener]);
    ee.removeListener(foo, listener);
    deepStrictEqual(ee.listeners(foo), []);
    listener.verify();
  },
};

// test-event-emitter-special-event-names.js
export const specialEventNames = {
  test() {
    const ee = new EventEmitter();
    const handler = () => {};
    deepStrictEqual(ee.eventNames(), []);
    strictEqual(ee._events.hasOwnProperty, undefined);
    strictEqual(ee._events.toString, undefined);
    ee.on('__proto__', handler);
    ee.on('__defineGetter__', handler);
    ee.on('toString', handler);
    deepStrictEqual(ee.eventNames(),
      ['__proto__', '__defineGetter__', 'toString']);
    deepStrictEqual(ee.listeners('__proto__'), [handler]);
    deepStrictEqual(ee.listeners('__defineGetter__'), [handler]);
    deepStrictEqual(ee.listeners('toString'), [handler]);
    const proto = mustCall((val) => strictEqual(val, 1));
    ee.on('__proto__', proto);
    ee.emit('__proto__', 1);
    proto.verify();
  },
};

// test-event-emitter-num-args.js
export const numArgs = {
  test() {
    const e = new EventEmitter();
    const seen = [];
    e.on('numArgs', function () { seen.push(arguments.length); });
    e.on('foo', function () { seen.push(arguments.length); });
    e.on('foo', function () { seen.push(arguments.length); });
    e.emit('numArgs');
    e.emit('numArgs', null);
    e.emit('numArgs', null, null);
    e.emit('numArgs', null, null, null);
    e.emit('numArgs', null, null, null, null);
    e.emit('numArgs', null, null, null, null, null);
    e.emit('foo', null, null, null, null);
    deepStrictEqual(seen, [0, 1, 2, 3, 4, 5, 4, 4]);
  },
};

// test-event-emitter-subclass.js, plus class-syntax subclassing.
export const subclassing = {
  test() {
    function MyEE(cb) {
      this.once(1, cb);
      this.emit(1);
      this.removeAllListeners();
      EventEmitter.call(this);
    }
    Object.setPrototypeOf(MyEE.prototype, EventEmitter.prototype);
    Object.setPrototypeOf(MyEE, EventEmitter);
    const cb = mustCall();
    const myee = new MyEE(cb);
    cb.verify();
    ok(!(myee._events instanceof Object));
    deepStrictEqual(Object.keys(myee._events), []);

    function ErrorEE() {
      this.emit('error', new Error('blerg'));
    }
    Object.setPrototypeOf(ErrorEE.prototype, EventEmitter.prototype);
    Object.setPrototypeOf(ErrorEE, EventEmitter);
    throws(() => new ErrorEE(), /blerg/);

    // A shared prototype emitter must not leak listeners across instances.
    function MyEE2() {
      EventEmitter.call(this);
    }
    MyEE2.prototype = new EventEmitter();
    const ee1 = new MyEE2();
    const ee2 = new MyEE2();
    ee1.on('x', () => {});
    strictEqual(ee2.listenerCount('x'), 0);

    class Sub extends EventEmitter {}
    const sub = new Sub();
    const subCb = mustCall();
    sub.on('go', subCb);
    sub.emit('go');
    subCb.verify();
  },
};

// test-event-emitter-emit-context.js and listener `this` binding.
export const emitContext = {
  test() {
    const EE = new EventEmitter();
    // Works as expected with an empty and a null-prototype context.
    throws(() => EE.emit.call({ __proto__: null }, 'error', new Error('foo')),
      { name: 'Error', message: 'foo' });
    strictEqual(EE.emit.call({}, 'foo'), false);

    const ee = new EventEmitter();
    ee.on('c', mustCall(function () { strictEqual(this, ee); }));
    ee.once('co', mustCall(function () { strictEqual(this, ee); }));
    ee.emit('c');
    ee.emit('co');
  },
};

// test-event-emitter-method-names.js
export const methodNames = {
  test() {
    const E = EventEmitter.prototype;
    strictEqual(E.constructor.name, 'EventEmitter');
    strictEqual(E.on, E.addListener);
    strictEqual(E.off, E.removeListener);
    for (const name of Object.getOwnPropertyNames(E)) {
      if (name === 'constructor' || name === 'on' || name === 'off') continue;
      if (typeof E[name] !== 'function') continue;
      strictEqual(E[name].name, name);
    }
  },
};

// test-events-once.js
export const onceStatic = {
  async test() {
    {
      const ee = new EventEmitter();
      queueMicrotask(() => ee.emit('myevent', 42));
      const [value] = await once(ee, 'myevent');
      strictEqual(value, 42);
      strictEqual(ee.listenerCount('error'), 0);
      strictEqual(ee.listenerCount('myevent'), 0);
    }
    {
      const ee = new EventEmitter();
      queueMicrotask(() => ee.emit('myevent', 42, 24));
      deepStrictEqual(await once(ee, 'myevent'), [42, 24]);
    }
    {
      const ee = new EventEmitter();
      for (const options of [1, 'hi', null, false]) {
        await rejects(once(ee, 'myevent', options),
          { code: 'ERR_INVALID_ARG_TYPE' });
      }
    }
    {
      // An 'error' emit rejects the pending once() and detaches everything.
      const ee = new EventEmitter();
      const expected = new Error('kaboom');
      queueMicrotask(() => ee.emit('error', expected));
      await rejects(once(ee, 'myevent'), (e) => e === expected);
      strictEqual(ee.listenerCount('error'), 0);
      strictEqual(ee.listenerCount('myevent'), 0);
    }
    {
      // Waiting for 'error' itself resolves rather than rejects.
      const ee = new EventEmitter();
      const expected = new Error('kaboom');
      queueMicrotask(() => ee.emit('error', expected));
      const promise = once(ee, 'error');
      strictEqual(ee.listenerCount('error'), 1);
      const [err] = await promise;
      strictEqual(err, expected);
      strictEqual(ee.listenerCount('error'), 0);
    }
    {
      // EventTargets work too; the event object is the resolution value.
      const et = new EventTarget();
      const event = new Event('myevent');
      queueMicrotask(() => et.dispatchEvent(event));
      const [value] = await once(et, 'myevent');
      strictEqual(value, event);
    }
    {
      // Pre-aborted signal rejects immediately.
      const ee = new EventEmitter();
      await rejects(
        once(ee, 'foo', { signal: AbortSignal.abort() }),
        { name: 'AbortError' });
    }
    {
      // Abort while waiting rejects and detaches.
      const ee = new EventEmitter();
      const ac = new AbortController();
      queueMicrotask(() => ac.abort());
      await rejects(once(ee, 'foo', { signal: ac.signal }),
        { name: 'AbortError' });
      strictEqual(ee.listenerCount('foo'), 0);
      strictEqual(ee.listenerCount('error'), 0);
    }
  },
};

// test-events-on-async-iterator.js (condensed).
export const onStatic = {
  async test() {
    {
      const ee = new EventEmitter();
      queueMicrotask(() => {
        ee.emit('foo', 'bar');
        ee.emit('foo', 42);
      });
      const expected = [['bar'], [42]];
      for await (const event of on(ee, 'foo')) {
        deepStrictEqual(event, expected.shift());
        if (expected.length === 0) break;
      }
      // Breaking out runs return(): everything is detached.
      strictEqual(ee.listenerCount('foo'), 0);
      strictEqual(ee.listenerCount('error'), 0);
    }
    {
      const ee = new EventEmitter();
      const expected = new Error('kaboom');
      queueMicrotask(() => ee.emit('error', expected));
      let thrown = null;
      try {
        for await (const _ of on(ee, 'foo')) void _;
      } catch (e) {
        thrown = e;
      }
      strictEqual(thrown, expected);
      strictEqual(ee.listenerCount('foo'), 0);
      strictEqual(ee.listenerCount('error'), 0);
    }
    {
      // Pre-aborted signal throws synchronously.
      const ee = new EventEmitter();
      throws(() => on(ee, 'foo', { signal: AbortSignal.abort() }),
        { name: 'AbortError' });
    }
    {
      // Abort during iteration surfaces as an AbortError rejection.
      const ee = new EventEmitter();
      const ac = new AbortController();
      queueMicrotask(() => {
        ee.emit('foo', 1);
        ac.abort();
      });
      const seen = [];
      let err = null;
      try {
        for await (const event of on(ee, 'foo', { signal: ac.signal }))
          seen.push(event);
      } catch (e) {
        err = e;
      }
      deepStrictEqual(seen, [[1]]);
      strictEqual(err.name, 'AbortError');
    }
  },
};

// test-events-capture-rejections.js (condensed).
export const captureRejections = {
  async test() {
    {
      // captureRejections routes an async listener's rejection to 'error'.
      const ee = new EventEmitter({ captureRejections: true });
      const err = new Error('kaboom');
      ee.on('something', async () => { throw err; });
      const caught = new Promise((resolve) => ee.once('error', resolve));
      ee.emit('something');
      strictEqual(await caught, err);
    }
    {
      // [captureRejectionSymbol] takes precedence, and sees the emit args.
      const ee = new EventEmitter({ captureRejections: true });
      const err = new Error('kaboom');
      let got = null;
      ee[captureRejectionSymbol] = function (e, type, ...args) {
        got = [e, type, ...args];
      };
      ee.on('x', async () => { throw err; });
      ee.emit('x', 1, 2);
      await new Promise((resolve) => setTimeout(resolve, 0));
      deepStrictEqual(got, [err, 'x', 1, 2]);
    }
    {
      // Without the option a rejection is not captured.
      const ee = new EventEmitter();
      ee.on('something', async () => { throw new Error('ignored'); });
      ee.on('error', mustNotCall());
      ee.emit('something');
      await new Promise((resolve) => setTimeout(resolve, 0));
    }
    // The static toggle validates its input and flips the default.
    throws(() => { events.captureRejections = 'yes'; },
      { code: 'ERR_INVALID_ARG_TYPE' });
    events.captureRejections = true;
    try {
      const ee = new EventEmitter();
      const err = new Error('kaboom');
      ee.on('something', async () => { throw err; });
      const caught = new Promise((resolve) => ee.once('error', resolve));
      ee.emit('something');
      strictEqual(await caught, err);
    } finally {
      events.captureRejections = false;
    }
  },
};

// events.getEventListeners; Workerd returns [] for EventTargets.
export const getEventListenersStatic = {
  test() {
    const ee = new EventEmitter();
    const fn = () => {};
    ee.on('foo', fn);
    ee.once('foo', fn);
    deepStrictEqual(getEventListeners(ee, 'foo'), [fn, fn]);
    deepStrictEqual(getEventListeners(ee, 'bar'), []);
    // Workerd does not expose EventTarget listeners; it returns [].
    const et = new EventTarget();
    et.addEventListener('foo', fn);
    deepStrictEqual(getEventListeners(et, 'foo'), []);
    throws(() => getEventListeners(42, 'foo'),
      { code: 'ERR_INVALID_ARG_TYPE' });
  },
};

// events.addAbortListener (test-events-add-abort-listener.js, condensed).
export const abortListener = {
  async test() {
    {
      const ac = new AbortController();
      const fired = mustCall();
      addAbortListener(ac.signal, fired);
      ac.abort();
      fired.verify();
    }
    {
      // Already-aborted signals fire on a microtask.
      const fired = mustCall();
      addAbortListener(AbortSignal.abort(), fired);
      await Promise.resolve();
      fired.verify();
    }
    {
      // Disposing detaches the listener.
      const ac = new AbortController();
      const never = mustNotCall();
      const disposable = addAbortListener(ac.signal, never);
      disposable[Symbol.dispose ?? Symbol.for('nodejs.dispose')]();
      ac.abort();
      never.verify();
    }
    throws(() => addAbortListener(undefined, () => {}),
      { code: 'ERR_INVALID_ARG_TYPE' });
    throws(() => addAbortListener(new AbortController().signal, null),
      { code: 'ERR_INVALID_ARG_TYPE' });
  },
};

// The module surface, from Workerd's node-compat-v2-test.js plus the Node
// docs. The default export is the EventEmitter constructor itself.
export const exportsSurface = {
  test() {
    strictEqual(events, EventEmitter);
    strictEqual(events.EventEmitter, EventEmitter);
    strictEqual(getMaxListeners, events.getMaxListeners);
    strictEqual(usingDomains, events.usingDomains);
    strictEqual(usingDomains, false);
    strictEqual(captureRejectionSymbol, Symbol.for('nodejs.rejection'));
    strictEqual(events.captureRejectionSymbol, captureRejectionSymbol);
    strictEqual(typeof errorMonitor, 'symbol');
    strictEqual(events.errorMonitor, errorMonitor);
    strictEqual(events.defaultMaxListeners, 10);
    strictEqual(typeof events.init, 'function');
    strictEqual(typeof events.setMaxListeners, 'function');
    strictEqual(typeof events.addAbortListener, 'function');
    strictEqual(typeof EventEmitterAsyncResource, 'function');
    strictEqual(events.EventEmitterAsyncResource, EventEmitterAsyncResource);
  },
};

// EventEmitterAsyncResource: emits still work, and the resource is exposed.
export const asyncResource = {
  test() {
    const ee = new EventEmitterAsyncResource();
    ok(ee instanceof EventEmitter);
    const cb = mustCall((v) => strictEqual(v, 42));
    ee.on('foo', cb);
    strictEqual(ee.emit('foo', 42), true);
    cb.verify();
    strictEqual(ee.asyncResource.eventEmitter, ee);
  },
};
