// node:util for Cells.
//
// Injected lazily into the generated stub module, so an isolate that never
// imports it pays nothing.
(() => {
  const customInspect = Symbol.for("nodejs.util.inspect.custom");
  const toStr = Object.prototype.toString;
  const isObj = (v) => v !== null && typeof v === "object";

  // Node quotes with ' unless the string contains one.
  const quote = (s) => {
    if (!s.includes("'")) return `'${s.replace(/\n/g, "\\n")}'`;
    if (!s.includes('"')) return `"${s.replace(/\n/g, "\\n")}"`;
    return `\`${s.replace(/\n/g, "\\n")}\``;
  };

  const inspect = (value, options = {}) => format_(value, options, 0, new Set());

  const format_ = (value, options, depth, seen) => {
    if (typeof value === "string") return depth === 0 ? value : quote(value);
    if (typeof value === "bigint") return `${value}n`;
    if (typeof value === "symbol") return value.toString();
    if (typeof value === "function")
      return `[Function: ${value.name || "anonymous"}]`;
    if (!isObj(value)) return String(value);

    const custom = value[customInspect];
    if (typeof custom === "function") {
      const out = custom.call(value, depth, options, inspect);
      return typeof out === "string" ? out : format_(out, options, depth, seen);
    }

    if (seen.has(value)) return "[Circular *1]";
    const maxDepth = options.depth === undefined ? 2 : options.depth;
    if (maxDepth !== null && depth > maxDepth)
      return Array.isArray(value) ? "[Array]" : "[Object]";

    seen.add(value);
    try {
      const next = depth + 1;
      const show = (v) => format_(v, options, next, seen);

      if (Array.isArray(value))
        return value.length === 0 ? "[]" : `[ ${value.map(show).join(", ")} ]`;
      if (value instanceof Date) return value.toISOString();
      if (value instanceof RegExp) return String(value);
      if (value instanceof Error) return value.stack || String(value);
      if (value instanceof Map)
        return value.size === 0
          ? "Map(0) {}"
          : `Map(${value.size}) { ${[...value]
            .map(([k, v]) => `${show(k)} => ${show(v)}`).join(", ")} }`;
      if (value instanceof Set)
        return value.size === 0
          ? "Set(0) {}"
          : `Set(${value.size}) { ${[...value].map(show).join(", ")} }`;
      if (ArrayBuffer.isView(value))
        return `${value.constructor.name}(${value.length}) [ ` +
          `${Array.from(value).join(", ")} ]`;

      // A plain object prints bare; anything else is prefixed with its class.
      const proto = Object.getPrototypeOf(value);
      const name = proto === null
        ? "[Object: null prototype] "
        : proto.constructor && proto.constructor.name !== "Object"
          ? `${proto.constructor.name} `
          : "";
      const body = Object.keys(value)
        .map((k) => `${/^[A-Za-z_$][\w$]*$/.test(k) ? k : quote(k)}: ` +
          `${show(value[k])}`)
        .join(", ");
      return body ? `${name}{ ${body} }` : `${name}{}`;
    } finally {
      seen.delete(value);
    }
  };

  const format = (...args) => {
    if (typeof args[0] !== "string")
      return args.map((a) => inspect(a)).join(" ");
    let index = 1;
    const out = args[0].replace(/%[sdifjoOc%]/g, (token) => {
      if (token === "%%") return "%";
      if (index >= args.length) return token;
      const arg = args[index++];
      switch (token) {
        case "%s": return typeof arg === "string" ? arg : inspect(arg);
        case "%d": case "%i": return String(parseInt(arg, 10));
        case "%f": return String(parseFloat(arg));
        case "%j": return JSON.stringify(arg);
        case "%c": return "";
        default: return inspect(arg);
      }
    });
    const rest = args.slice(index).map((a) =>
      typeof a === "string" ? a : inspect(a));
    return rest.length ? `${out} ${rest.join(" ")}` : out;
  };

  const promisify = (original) => {
    if (typeof original !== "function")
      throw new TypeError("The \"original\" argument must be of type function");
    const custom = original[promisify.custom];
    if (custom) return custom;
    const wrapped = function (...args) {
      return new Promise((resolve, reject) => {
        original.call(this, ...args, (error, ...values) => {
          if (error) reject(error);
          else resolve(values.length > 1 ? values : values[0]);
        });
      });
    };
    Object.setPrototypeOf(wrapped, Object.getPrototypeOf(original));
    return wrapped;
  };
  promisify.custom = Symbol.for("nodejs.util.promisify.custom");

  const callbackify = (original) =>
    function (...args) {
      const callback = args.pop();
      Promise.resolve(original.apply(this, args)).then(
        (value) => callback(null, value),
        (error) => callback(error || new Error("Promise was rejected")),
      );
    };

  const types = {
    isDate: (v) => toStr.call(v) === "[object Date]",
    isRegExp: (v) => toStr.call(v) === "[object RegExp]",
    isMap: (v) => toStr.call(v) === "[object Map]",
    isSet: (v) => toStr.call(v) === "[object Set]",
    isPromise: (v) => toStr.call(v) === "[object Promise]",
    isTypedArray: (v) => ArrayBuffer.isView(v) && !(v instanceof DataView),
    isArrayBuffer: (v) => toStr.call(v) === "[object ArrayBuffer]",
    isDataView: (v) => toStr.call(v) === "[object DataView]",
    isNativeError: (v) => v instanceof Error,
  };

  globalThis.__utilModule = {
    inspect,
    format,
    formatWithOptions: (options, ...args) => format(...args),
    promisify,
    callbackify,
    types,
    isArray: Array.isArray,
    isDeepStrictEqual: (a, b) => {
      // Defer to node:assert, which already implements the comparison.
      const assert = globalThis.__assertModule;
      if (!assert)
        throw new Error(
          "util.isDeepStrictEqual() requires node:assert, which this bundle " +
          "does not import.");
      try {
        assert.deepStrictEqual(a, b);
        return true;
      } catch {
        return false;
      }
    },
    inherits: (ctor, superCtor) => {
      Object.defineProperty(ctor, "super_", {
        value: superCtor, writable: true, configurable: true,
      });
      Object.setPrototypeOf(ctor.prototype, superCtor.prototype);
    },
    deprecate: (fn) => fn,
    TextEncoder: globalThis.TextEncoder,
    TextDecoder: globalThis.TextDecoder,
  };
  globalThis.__utilModule.default = globalThis.__utilModule;
})();
