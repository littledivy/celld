import {
  excludeIgnoredTests,
  parseListedTests,
  renderOfflineIssue,
  requireExactRustTest,
  type ToothManifest,
  validateToothManifest,
  validateToothResults,
} from "./dst.ts";
import {
  applyEngineMutation,
  collectCommandOutput,
  ENGINE_MUTATIONS,
  requireCheckOutcome,
  requireMutationChecksAvailable,
  validateEngineMutations,
} from "./engine_mutations.ts";

Deno.test("the private engine mutation catalog is complete and unambiguous", () => {
  validateEngineMutations();
  if (ENGINE_MUTATIONS.length !== 25) {
    throw new Error(`expected 25 migrated engine mutations, found ${ENGINE_MUTATIONS.length}`);
  }
  const sample = ENGINE_MUTATIONS[0];
  const source = `before${sample.find}after`;
  const mutated = applyEngineMutation(source, sample);
  if (mutated !== `before${sample.replace}after`) {
    throw new Error("the mutation did not replace its sole source anchor");
  }
});

Deno.test("an engine mutation rejects a missing or repeated source anchor", () => {
  const mutation = ENGINE_MUTATIONS[0];
  for (const source of ["", mutation.find + mutation.find]) {
    let rejected = false;
    try {
      applyEngineMutation(source, mutation);
    } catch {
      rejected = true;
    }
    if (!rejected) throw new Error("an ambiguous mutation source anchor was accepted");
  }
});

Deno.test("an engine mutation rejects a path traversal", () => {
  const mutation = {
    ...ENGINE_MUTATIONS[0],
    file: "crates/celld/../../tests/private.rs",
  };
  let rejected = false;
  try {
    validateEngineMutations([mutation]);
  } catch {
    rejected = true;
  }
  if (!rejected) throw new Error("an engine mutation path escaped its temporary engine");
});

Deno.test("a pass-check must name an executable ignored test", () => {
  const mutation = ENGINE_MUTATIONS.find((entry) => entry.id === "misreport_gate_position");
  if (mutation === undefined) throw new Error("the pass-check mutation is missing");
  const passCheck = mutation.checks.find((check) => check.outcome === "pass");
  if (passCheck === undefined) throw new Error("the pass-check is missing");
  requireCheckOutcome(mutation, passCheck, { success: true, code: 0, output: "" });
  const error = (() => {
    try {
      requireMutationChecksAvailable([mutation], {
        runnable: new Set(mutation.checks.map((check) => check.test)),
        ignored: new Set(),
      });
    } catch (error) {
      return error;
    }
  })();
  if (!(error instanceof Error) || !error.message.includes(passCheck.test)) {
    throw new Error("a missing pass-check test did not make the mutation sweep red");
  }
});

Deno.test("an engine mutation kill must have the expected direction", () => {
  const mutation = ENGINE_MUTATIONS[0];
  const check = mutation.checks.find((candidate) => candidate.outcome === "fail");
  if (check === undefined) throw new Error("the sample mutation has no failing check");
  requireCheckOutcome(mutation, check, {
    success: false,
    code: 101,
    output: `test ${check.test} ... FAILED\ntest result: FAILED\n${check.failure}`,
  });
  const error = (() => {
    try {
      requireCheckOutcome(mutation, check, {
        success: false,
        code: 101,
        output: `test ${check.test} ... FAILED\ntest result: FAILED\nunrelated panic`,
      });
    } catch (error) {
      return error;
    }
  })();
  if (!(error instanceof Error) || !error.message.includes(check.failure)) {
    throw new Error("an unrelated test failure killed the mutation");
  }
});

Deno.test("an engine mutation command timeout requests termination", async () => {
  let rejectOutput: (reason: Error) => void = () => {};
  const output = new Promise<never>((_resolve, reject) => {
    rejectOutput = reject;
  });
  let terminated = false;
  const started = performance.now();
  const error = await collectCommandOutput("test command", output, 25, () => {
    terminated = true;
    rejectOutput(new Error("killed before exec"));
  }).then(() => undefined, (error) => error);
  if (!(error instanceof Error) || !error.message.includes("timed out after 25 ms")) {
    throw new Error(`a hung mutation command did not time out: ${String(error)}`);
  }
  if (!terminated) throw new Error("a mutation timeout did not request process termination");
  if (performance.now() - started > 2_000) {
    throw new Error("a mutation timeout did not stop promptly");
  }
});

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
