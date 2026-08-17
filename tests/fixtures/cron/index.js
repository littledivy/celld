// A Worker whose only job is to say that its `scheduled` handler ran, and with
// which cron expression.
//
// It reports through the log rather than through a counter a fetch can read:
// the handler runs inside the reserved cron cell's isolate, and a fetch lands
// in the stateless pool, so no in-process counter is visible to both. The log
// line is also what a two-node test needs -- a cron must fire once per fleet,
// so exactly one node's output may carry it.
export default {
  fetch() {
    return new Response("ok");
  },
  scheduled(controller) {
    console.log(`CRON TICK ${controller.cron} ${controller.scheduledTime}`);
  },
};
