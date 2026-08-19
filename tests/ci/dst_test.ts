import {
  excludeIgnoredTests,
  parseListedTests,
  renderOfflineIssue,
  requireExactRustTest,
  type ToothManifest,
  validateToothManifest,
  validateToothResults,
} from "./dst.ts";

Deno.test("an exact private test must still exist", () => {
  const available = new Set(["world::still_present"]);
  requireExactRustTest("world::still_present", available);
  const error = (() => {
    try {
      requireExactRustTest("world::renamed", available);
    } catch (error) {
      return error;
    }
  })();
  if (!(error instanceof Error) || !error.message.includes("world::renamed")) {
    throw new Error("a renamed exact test did not make the lane red");
  }
});

Deno.test("an ignored private test is not runnable without the ignored lane", () => {
  const runnable = excludeIgnoredTests(
    new Set(["world::runnable", "world::ignored"]),
    new Set(["world::ignored"]),
  );
  requireExactRustTest("world::runnable", runnable);
  const error = (() => {
    try {
      requireExactRustTest("world::ignored", runnable);
    } catch (error) {
      return error;
    }
  })();
  if (!(error instanceof Error) || !error.message.includes("world::ignored")) {
    throw new Error("an ignored exact test did not make the ordinary lane red");
  }
});

Deno.test("the tooth manifest rejects a deleted tooth", () => {
  const manifest: ToothManifest = {
    private: ["private::tooth"],
    logic: ["logic::tooth"],
  };
  const error = (() => {
    try {
      validateToothManifest(manifest, {
        private: new Set(),
        logic: new Set(["logic::tooth"]),
      });
    } catch (error) {
      return error;
    }
  })();
  if (!(error instanceof Error) || !error.message.includes("private::tooth")) {
    throw new Error("a missing tooth did not make the sweep red");
  }
});

Deno.test("offline issue rendering contains replay data and no external action", () => {
  const tapePath = "artifacts/dst/reviewer's failure.json";
  const issue = renderOfflineIssue({
    predicate: "INV-TEST",
    engineSha: "deadbeef",
    seed: "7",
    originalSteps: 20,
    minimizedSteps: 8,
    traceHash: "trace",
    tapePath,
  });
  if (
    !issue.body.includes(
      "CELLD_DST_TAPE='artifacts/dst/reviewer'\"'\"'s failure.json'",
    ) ||
    issue.body.includes("GH_TOKEN")
  ) {
    throw new Error(`unsafe or incomplete issue body: ${issue.body}`);
  }
});

Deno.test("the tooth sweep rejects a sabotage that does not redden", () => {
  const error = (() => {
    try {
      validateToothResults(
        ["red", "green"],
        new Map([
          ["red", true],
          ["green", false],
        ]),
      );
    } catch (error) {
      return error;
    }
  })();
  if (!(error instanceof Error) || !error.message.includes("green")) {
    throw new Error("a green sabotage did not make the sweep red");
  }
});

Deno.test("libtest listing parser keeps exact hierarchical names", () => {
  const tests = parseListedTests(
    "module::tooth: test\nnoise\nmodule::benchmark: benchmark\n",
  );
  if (tests.size !== 1 || !tests.has("module::tooth")) {
    throw new Error(`unexpected parsed tests: ${JSON.stringify([...tests])}`);
  }
});
