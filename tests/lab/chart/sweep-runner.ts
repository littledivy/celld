// Runs on a driver VM: closed-loop verified sweep against one base URL.
// Emits one JSON document on stdout. The knee rule lives in
// capacity-sweep.sh so the recorded data stays raw samples.
import { drive } from "./load.ts";

const [base, stepsRaw, stepSecondsRaw, pathTemplate] = Deno.args;
if (!base || !stepsRaw) {
  console.error(
    "usage: sweep-runner.ts <base-url> <c1,c2,..> [step-s] [path-template]",
  );
  Deno.exit(2);
}
const steps = stepsRaw.split(",").map(Number);
const stepMs = Number(stepSecondsRaw ?? "20") * 1000;
// The template spreads load over cells: {i} becomes the request index, so
// every step exercises ownership routing rather than one hot default cell —
// the exact confound that sank the first fault chart.
const template = pathTemplate ?? "/";
const url = (index: number) => base + template.replaceAll("{i}", String(index % 2000));
const samples = [];
for (const concurrency of steps) {
  samples.push(
    await drive(url, concurrency, stepMs, async (response) => {
      const body = await response.text();
      return body.length > 0;
    }),
  );
}
console.log(JSON.stringify({ base, template, stepMs, samples }));
