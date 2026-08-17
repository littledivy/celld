// A Worker whose `scheduled` handler always throws, and reports every attempt
// with the occurrence it was made for.
//
// The retry backoff is bounded by the next occurrence, so a schedule of one
// minute gives each occurrence a few attempts and then moves on. Grouping the
// log lines by occurrence is what shows whether the retry budget belongs to the
// tick or to the schedule.
export default {
  fetch() {
    return new Response("ok");
  },
  scheduled(controller) {
    console.log(`CRON FAILING ${controller.scheduledTime}`);
    throw new Error("this handler always fails, on purpose");
  },
};
