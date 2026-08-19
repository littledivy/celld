// setInterval, which was a global that threw when a Worker called it
// (denoland/celld#156). Feature detection saw a function and took the timer
// path, so the failure landed at first use rather than at load.
//
// Each route asserts one property of the implementation: that it repeats,
// that clearing before the first round stops it, that clearing from inside a
// callback ends it there and admits no later round, that the clear functions
// work across timer families, and that an interval drives a streamed response
// body — the SSE heartbeat the issue reported.
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

export default {
  async fetch(request) {
    const path = new URL(request.url).pathname;

    if (path === "/detect") {
      return new Response(`${typeof setInterval}:${typeof clearInterval}`);
    }

    // Repeats, and stops on the clear inside the callback. The extra wait is
    // the point: an interval that re-armed after its callback would fire
    // again here, because the clear would have been undone.
    if (path === "/repeat") {
      let ticks = 0;
      await new Promise((resolve) => {
        const timer = setInterval(() => {
          ticks += 1;
          if (ticks === 3) {
            clearInterval(timer);
            resolve();
          }
        }, 5);
      });
      await sleep(50);
      return new Response(`ticks:${ticks}`);
    }

    // Cleared before its first round, so no callback ever runs.
    if (path === "/cleared") {
      let ticks = 0;
      clearInterval(setInterval(() => ticks += 1, 5));
      await sleep(50);
      return new Response(`ticks:${ticks}`);
    }

    // Both timer families share one id space, so either clear function can
    // cancel either kind of timer.
    if (path === "/cross-clear") {
      let callbacks = 0;
      clearTimeout(setInterval(() => callbacks += 1, 5));
      clearInterval(setTimeout(() => callbacks += 1, 5));
      await sleep(50);
      return new Response(`callbacks:${callbacks}`);
    }

    // A callback that throws does not end the interval, as in a browser and
    // in workerd. The rejection is the timer's own, so nothing here awaits it.
    if (path === "/throwing") {
      let ticks = 0;
      const timer = setInterval(() => {
        ticks += 1;
        throw new Error("interval callback");
      }, 5);
      await sleep(60);
      clearInterval(timer);
      return new Response(ticks >= 2 ? "survived" : `stopped:${ticks}`);
    }

    // The reported break: a heartbeat interval writing into a streamed
    // response body. The handler answers while the interval is still armed.
    if (path === "/heartbeat") {
      const { readable, writable } = new IdentityTransformStream();
      const writer = writable.getWriter();
      const encoder = new TextEncoder();
      let beats = 0;
      const timer = setInterval(async () => {
        beats += 1;
        await writer.write(encoder.encode(`beat ${beats}\n`));
        if (beats === 3) {
          clearInterval(timer);
          await writer.close();
        }
      }, 5);
      return new Response(readable, {
        headers: { "content-type": "text/event-stream" },
      });
    }

    return new Response("not found", { status: 404 });
  },
};
