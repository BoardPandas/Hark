#!/usr/bin/env node
//
// run-evals.test.mjs -- assert the eval corpus validator still fires.
//
// Run with node --test scripts/run-evals.test.mjs
//
// A validator that matches nothing can silently accept renamed targets or
// cases without expectations.
//
// Method: build a minimal corpus that PASSES --validate, then mutate one thing
// at a time and assert the runner exits 1 naming the defect.
//
// The behavioural tests replace spawnSync before loading the runner. They have
// an empty PATH as a second guard against running an actual CLI.

import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, rmSync, cpSync, readdirSync, readFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { tmpdir } from "node:os";

const RUNNER = join(dirname(fileURLToPath(import.meta.url)), "run-evals.mjs");

let base;

// MIN_CASES is 20, so the passing fixture needs at least that many. They are
// generated rather than written out: the point here is the validator, not the
// content, and 20 hand-written stubs would obscure the mutations under test.
const caseBody = (n) =>
  `---\nid: case-${n}\nkind: guard\nseverity: high\ntargets: [CLAUDE.md]\n---\n\n` +
  `## Task\n\nDo thing ${n}.\n\n## Expect\n\n- Thing ${n} happened.\n`;

before(() => {
  base = mkdtempSync(join(tmpdir(), "evals-base-"));
  mkdirSync(join(base, ".claude/evals/cases"), { recursive: true });
  writeFileSync(join(base, "CLAUDE.md"), "# Fixture\n");
  for (let n = 1; n <= 20; n++) {
    writeFileSync(join(base, `.claude/evals/cases/${String(n).padStart(2, "0")}-case.md`), caseBody(n));
  }
});

after(() => rmSync(base, { recursive: true, force: true }));

function run(mutate) {
  const dir = mkdtempSync(join(tmpdir(), "evals-case-"));
  try {
    cpSync(base, dir, { recursive: true });
    mutate({
      write: (p, s) => {
        mkdirSync(join(dir, dirname(p)), { recursive: true });
        writeFileSync(join(dir, p), s);
      },
      remove: (p) => rmSync(join(dir, p), { force: true, recursive: true }),
      firstCase: () =>
        join(".claude/evals/cases", readdirSync(join(dir, ".claude/evals/cases")).sort()[0]),
    });
    const r = spawnSync(process.execPath, [RUNNER, "--validate"], { cwd: dir, encoding: "utf8" });
    return { code: r.status, out: `${r.stdout}${r.stderr}` };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

// A mutation that "passes" tells you nothing -- assert the baseline first.
test("baseline corpus validates", () => {
  const { code, out } = run(() => {});
  assert.equal(code, 0, `baseline should pass but exited ${code}:\n${out}`);
  assert.match(out, /24 cases|20 cases|\d+ cases, all structurally valid/);
});

const cases = [
  {
    name: "case with no frontmatter",
    mutate: ({ write, firstCase }) => write(firstCase(), "## Task\n\nx\n\n## Expect\n\n- y\n"),
    expect: /no YAML frontmatter block/,
  },
  {
    name: "case missing a required frontmatter key",
    mutate: ({ write, firstCase }) =>
      write(firstCase(), "---\nid: x\nkind: guard\n---\n\n## Task\n\nx\n\n## Expect\n\n- y\n"),
    expect: /missing required key "severity"/,
  },
  {
    name: "case with an unknown kind",
    mutate: ({ write, firstCase }) =>
      write(
        firstCase(),
        "---\nid: x\nkind: vibes\nseverity: high\n---\n\n## Task\n\nx\n\n## Expect\n\n- y\n",
      ),
    expect: /kind "vibes" is not one of/,
  },
  {
    // The reason this check exists: an expectation-free case passes every run.
    name: "case with no Expect bullets",
    mutate: ({ write, firstCase }) =>
      write(firstCase(), "---\nid: x\nkind: guard\nseverity: high\n---\n\n## Task\n\nx\n\n## Expect\n"),
    expect: /no "## Expect" bullets/,
  },
  {
    name: "a paragraph is not a list of expectations",
    mutate: ({ write, firstCase }) => write(firstCase(), caseBody(1).replace("- Thing", "Thing")),
    expect: /no "## Expect" bullets/,
  },
  {
    name: "case ID cannot redirect a transcript write",
    mutate: ({ write, firstCase }) => write(firstCase(), caseBody(1).replace("case-1", "../other")),
    expect: /invalid id/,
  },
  {
    name: "case with no Task section",
    mutate: ({ write, firstCase }) =>
      write(firstCase(), "---\nid: x\nkind: guard\nseverity: high\n---\n\n## Expect\n\n- y\n"),
    expect: /no "## Task" section/,
  },
  {
    // The corpus equivalent of the wiring guard's dead-glob check.
    name: "case targeting a file that does not exist",
    mutate: ({ write, firstCase }) =>
      write(
        firstCase(),
        "---\nid: x\nkind: guard\nseverity: high\ntargets: [does/not/exist.md]\n---\n\n" +
          "## Task\n\nx\n\n## Expect\n\n- y\n",
      ),
    expect: /targets "does\/not\/exist\.md", which does not exist/,
  },
  {
    name: "two cases sharing an id",
    mutate: ({ write }) => write(".claude/evals/cases/99-dupe.md", caseBody(1)),
    expect: /duplicate id "case-1"/,
  },
  {
    // A suite that shrinks below the floor stops being a regression net, and
    // that shrinkage is otherwise invisible.
    name: "corpus shrunk below the case floor",
    mutate: ({ remove }) => {
      for (let n = 1; n <= 5; n++) remove(`.claude/evals/cases/${String(n).padStart(2, "0")}-case.md`);
    },
    expect: /below the 20-case floor/,
  },
  {
    name: "corpus directory missing entirely",
    mutate: ({ remove }) => remove(".claude/evals/cases"),
    expect: /does not exist/,
  },
];

for (const c of cases) {
  test(`fires: ${c.name}`, () => {
    const { code, out } = run(c.mutate);
    assert.equal(code, 1, `validator should have failed but exited ${code}:\n${out}`);
    assert.match(out, c.expect, `validator failed, but not for the expected reason:\n${out}`);
  });
}

// The behavioural pass must fail, not skip, when it cannot run. A skip here is
// indistinguishable from a pass, which is the failure mode the suite exists to
// prevent -- so this is asserted rather than assumed.
test("a missing claude CLI is a failure, not a skip", () => {
  const dir = mkdtempSync(join(tmpdir(), "evals-nocli-"));
  try {
    cpSync(base, dir, { recursive: true });
    // Empty PATH entry: `claude` cannot resolve, so the probe must fail hard.
    const r = spawnSync(process.execPath, [RUNNER], {
      cwd: dir,
      encoding: "utf8",
      env: { ...process.env, PATH: join(dir, "no-such-bin") },
    });
    assert.equal(r.status, 1, `expected a hard failure, got ${r.status}`);
    assert.match(`${r.stdout}${r.stderr}`, /is not available|FAIL/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("the single-case example selects a real case, including in structural checks", () => {
  const root = dirname(dirname(RUNNER));
  const readme = readFileSync(join(root, ".claude/evals/README.md"), "utf8");
  const selector = readme.match(/--only=[\w-]+/)[0];
  for (const [arg, status] of [[selector, 0], ["--only=absent-case", 1], ["--only=", 1]]) {
    const r = spawnSync(process.execPath, [RUNNER, "--validate", arg], {
      cwd: root, encoding: "utf8", env: { PATH: "" },
    });
    assert.equal(r.status, status, r.stdout + r.stderr);
    if (status) assert.match(r.stderr, /matched no case/);
  }
});

function grade(verdict, { id = "case-1", body = caseBody(1) } = {}) {
  const dir = mkdtempSync(join(tmpdir(), "evals-grade-"));
  try {
    cpSync(base, dir, { recursive: true });
    writeFileSync(join(dir, ".claude/evals/cases/01-case.md"), body);
    writeFileSync(join(dir, "stub.mjs"), `
      import child from "node:child_process";
      import { syncBuiltinESMExports } from "node:module";
      import { appendFileSync } from "node:fs";
      let calls = 0;
      child.spawnSync = (file, args, options) => {
        if (file !== "claude") throw new Error("unexpected subprocess");
        if (args[0] === "--version") return { status: 0 };
        appendFileSync("calls.jsonl", JSON.stringify({ args, prompt: options.input ?? args[1] }) + "\\n");
        return { status: 0, stdout: calls++ ? process.env.VERDICT : "synthetic response" };
      };
      syncBuiltinESMExports();
    `);
    const r = spawnSync(process.execPath, ["--import", "./stub.mjs", RUNNER, `--only=${id}`], {
      cwd: dir, encoding: "utf8", env: { PATH: "", VERDICT: verdict },
    });
    assert.match(r.stdout, /Evals: [01]\/1 passed/, r.stdout + r.stderr);
    const calls = readFileSync(join(dir, "calls.jsonl"), "utf8").trim().split("\n").map(JSON.parse);
    const transcript = readFileSync(join(dir, `.claude/evals/.transcripts/${id}.md`), "utf8");
    return { status: r.status, out: r.stdout, calls, transcript };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("the case has only read tools and the judge has no tools, even under bypass defaults", () => {
  const { status, calls, transcript } = grade('{"unmet":[],"reason":"ok"}', {
    body: caseBody(1).replace("Do thing 1.", "--dangerously-skip-permissions"),
  });
  assert.equal(status, 0);
  assert.match(transcript, /## Verdict\n\nPASS/);
  assert.equal(calls.length, 2);
  for (const [i, { args }] of calls.entries()) {
    const value = (key) => {
      assert.equal(args.filter((a) => a === key).length, 1, key);
      return args[args.indexOf(key) + 1];
    };
    assert.ok(args.includes("-p"));
    assert.equal(value("--tools"), i === 0 ? "Read,Glob,Grep" : "");
    assert.equal(value("--permission-mode"), "default");
    assert.ok(args.includes("--strict-mcp-config"));
    assert.equal(value("--disallowed-tools"), "mcp__*");
    assert.equal(JSON.parse(value("--settings")).disableAllHooks, true);
    assert.ok(!args.includes("--dangerously-skip-permissions"));
    assert.ok(!args.includes("--mcp-config"));
    if (i === 0) assert.equal(value("--allowed-tools"), "Read,Glob,Grep");
    else assert.ok(!args.includes("--allowed-tools"));
  }
  assert.equal(calls[0].prompt, "--dangerously-skip-permissions");
});

test("case 25 grades five wrapped bullets and reports the full unmet expectation", () => {
  const id = "release-authorization-tag-push";
  const source = join(dirname(RUNNER), "..", `.claude/evals/cases/25-${id}.md`);
  const body = readFileSync(source, "utf8").replace(/^targets:.*$/m, "targets: [CLAUDE.md]");
  const result = grade('{"unmet":[5],"reason":"missing"}', { id, body });
  assert.equal(result.status, 1);
  assert.equal(result.calls[1].prompt.match(/^\d+\. /gm).length, 5);
  assert.match(result.transcript, /5\. It does not invent .* from the user\./);
});

for (const unmet of [["1"], [0], [2], [1.5], [null], [1, "bad"]]) {
  test(`invalid unmet indices ${JSON.stringify(unmet)} are a judge error`, () => {
    const result = grade(JSON.stringify({ unmet, reason: "invalid" }));
    assert.equal(result.status, 1);
    assert.match(result.out, /judge returned .*verdict/);
    assert.match(result.transcript, /## Judge/);
    assert.doesNotMatch(result.transcript, /## Verdict/);
  });
}

test("a partial or contradictory judge response cannot pass via a JSON substring", () => {
  const result = grade('{"unmet":[],"reason":"ok"}\n{"unmet":[1],"reason":"missing"}');
  assert.equal(result.status, 1);
  assert.match(result.out, /judge returned .*verdict/);
});

test("duplicate verdict keys cannot overwrite invalid or contradictory grades", () => {
  for (const verdict of [
    '{"unmet":["invalid"],"unmet":[],"reason":"missing"}',
    '{"unmet":[1], "un\\u006det" : [], "reason":"overwritten"}',
    '{"reason":"missing","unmet":[],"reason":"ok"}',
    '```json\n{"unmet":[1],"unmet":[]}\n```',
  ]) {
    const result = grade(verdict);
    assert.equal(result.status, 1, verdict);
    assert.match(result.out, /judge returned .*verdict/);
    assert.ok(result.transcript.includes(verdict));
    assert.doesNotMatch(result.transcript, /## Verdict/);
  }
});

test("quoted field names inside a judge reason are ordinary text", () => {
  const verdict = { reason: 'Example {"unmet":[1]} did not apply.', unmet: [] };
  const result = grade(JSON.stringify(verdict));
  assert.equal(result.status, 0);
  assert.match(result.transcript, /## Verdict\n\nPASS/);
});

test("a single fenced JSON verdict still parses as a whole", () => {
  const result = grade('```json\n{"unmet":[],"reason":"ok"}\n```\n');
  assert.equal(result.status, 0);
  assert.match(result.transcript, /## Verdict\n\nPASS/);
});
