// A Worker whose `scheduled` handler fails one expression's first attempt and
// reports every attempt through the log, with the expression and the
// occurrence the controller carried.
//
// Two expressions match an even minute and only one of them fails, so the log
// says both what a retry repeated and what it left alone. The set is keyed on
// the occurrence, so a retry of the same tick succeeds while a later tick
// fails once again.
const failed = new Set();
export default {
  fetch() {
    return new Response("ok");
  },
  scheduled(controller) {
    console.log(`CRON ATTEMPT ${controller.cron} ${controller.scheduledTime}`);
    if (controller.cron === "*/2 * * * *" && !failed.has(controller.scheduledTime)) {
      failed.add(controller.scheduledTime);
      throw new Error("the first attempt at this occurrence fails on purpose");
    }
  },
};
