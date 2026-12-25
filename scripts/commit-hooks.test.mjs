#!/usr/bin/env node
//
// commit-hooks.test.mjs -- the git-commit hooks enforce the changelog contract
// against the repo the commit lands in, and their opt-outs and reminders work.
//
// The contract (.claude/rules/commit-changelog.md): CHANGELOG.md differs from
// HEAD, package.json's version differs from HEAD's, and CHANGELOG.md has a
// "## [<that version>]" section. Checked on STATE, never on the command's text.
//
// The hook process does not run where the command does. In a worktree session the
// harness starts it in the MAIN checkout (verified 2026-10-14: pwd and
// $CLAUDE_PROJECT_DIR were the main checkout, the payload's cwd was the worktree),
// so every case runs the hook the way the harness does: process cwd = the main
// checkout, payload JSON on stdin. Both directions are asserted, because the
// dangerous half is the silent one: "target not ready, hook's own repo ready ->
// still blocks". (LL-G kb/claude-code/hook-cwd-is-not-the-commit-target-repo.md)
//
// Paths are native to the platform, so on Windows the payload's cwd and every
// `cd "..."` carry backslashes, as the real harness sends them.

import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { spawnSync, execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync, rmSync, existsSync, realpathSync } from "node:fs";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { tmpdir } from "node:os";
import { gitFixtureEnv } from "./git-fixture-env.mjs";

const SCRIPTS = resolve(dirname(fileURLToPath(import.meta.url)), "../.claude/scripts");
const { hooks } = JSON.parse(readFileSync(join(SCRIPTS, "../settings.json"), "utf8"));
const CHANGELOG = "# Changelog\n\n## [Unreleased]\n\n## [0.0.1] - 2026-01-01\n\n- First.\n";
const PKG = (v) => `{\n  "name": "fixture",\n  "version": "${v}"\n}\n`;

// A fixture git must not inherit a parent repo's GIT_DIR (e.g. when run from a
// git hook), and the hooks must not inherit an opt-out from the caller's shell.
const env = gitFixtureEnv();

// On Windows, `bash` on PATH can be WSL's launcher, which cannot see C:\ paths the
// way the harness's Git Bash does. Take the bash that ships with git itself.
const findBash = () => {
  if (process.platform !== "win32") return "bash";
  const exec = execFileSync("git", ["--exec-path"], { encoding: "utf8", env }).trim();
  const root = resolve(exec, "../../..");
  for (const candidate of [join(root, "bin", "bash.exe"), join(root, "usr", "bin", "bash.exe")]) {
    if (existsSync(candidate)) return candidate;
  }
  return "bash";
};
const BASH = findBash();

const git = (cwd, ...args) =>
  execFileSync(
    "git",
    ["-c", "user.name=Hook Test", "-c", "user.email=hook@test.invalid", "-c", "commit.gpgsign=false",
      "-c", "core.hooksPath=/dev/null", ...args],
    { cwd, env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
  );

let root, main, wt;

const initRepo = (dir) => {
  mkdirSync(dir);
  git(dir, "init", "-q", "-b", "main");
};

before(() => {
  // realpath: macOS's tmpdir is a symlink, and git reports the resolved path.
  root = realpathSync(mkdtempSync(join(tmpdir(), "commit-hooks-")));
  main = join(root, "main");
  // A space in the worktree path makes every quoted `cd "..."` exercise the
  // tokenizer, which is the part that has to keep the value intact.
  wt = join(root, "wt dir");

  initRepo(main);
  writeFileSync(join(main, "CHANGELOG.md"), CHANGELOG);
  writeFileSync(join(main, "package.json"), PKG("0.0.1"));
  git(main, "add", ".");
  git(main, "commit", "-q", "-m", "main: initial");

  git(main, "worktree", "add", "-q", wt, "-b", "feature");
  writeFileSync(join(wt, "feature.txt"), "x\n");
  git(wt, "add", "feature.txt");
  git(wt, "commit", "-q", "-m", "feature: worktree only");
  mkdirSync(join(wt, "sub"));
});

after(() => {
  if (root) rmSync(root, { recursive: true, force: true });
});

// Puts a repo in one of the contract's states, staged.
//   "ready"      -- new version section + matching package.json bump
//   "clean"      -- both files as in HEAD
//   "no-bump"    -- changelog edited, version unchanged
//   "no-section" -- version bumped, changelog edited but without that section
const setState = (repo, state) => {
  const log = {
    ready: CHANGELOG.replace("## [0.0.1]", "## [0.0.2] - 2026-10-14\n\n- Second.\n\n## [0.0.1]"),
    clean: CHANGELOG,
    "no-bump": `${CHANGELOG}- More.\n`,
    "no-section": `${CHANGELOG}- More.\n`,
  }[state];
  const version = state === "ready" || state === "no-section" ? "0.0.2" : "0.0.1";
  writeFileSync(join(repo, "CHANGELOG.md"), log);
  writeFileSync(join(repo, "package.json"), PKG(version));
  git(repo, "add", "CHANGELOG.md", "package.json");
};

// Runs a hook as the harness does. `cwd: undefined` omits the field, as an older
// harness or a direct invocation would.
const runHook = (script, { command, cwd, processCwd = main, event = "PreToolUse", tool = "Bash", path }) => {
  const payload = { hook_event_name: event, tool_name: tool, tool_input: { command, file_path: path }, session_id: "fixture" };
  if (cwd !== undefined) payload.cwd = cwd;
  const r = spawnSync(BASH, [join(SCRIPTS, script).replace(/\\/g, "/")], {
    cwd: processCwd,
    env: { ...env, TMPDIR: root.replace(/\\/g, "/") },
    input: JSON.stringify(payload),
    encoding: "utf8",
  });
  if (r.error) throw r.error;
  return r;
};

const gate = (opts) => runHook("check-changelog-staged.sh", opts);

// Advisory hooks must speak JSON additionalContext: plain stdout on a tool event
// goes to the debug log and never reaches the model.
// (LL-G kb/claude-code/advisory-tool-hook-plain-stdout-inert.md)
const contextOf = (r, event) => {
  assert.equal(r.status, 0, `advisory hooks never block\nstderr: ${r.stderr}`);
  if (r.stdout === "") return "";
  const out = JSON.parse(r.stdout);
  assert.equal(out.hookSpecificOutput.hookEventName, event);
  return out.hookSpecificOutput.additionalContext;
};

const assertAllows = (r, why) => assert.equal(r.status, 0, `${why}\nstderr: ${r.stderr}`);
const assertBlocks = (r, why, reason = /BLOCKED/) => {
  assert.equal(r.status, 2, `${why}\nstderr: ${r.stderr}`);
  assert.match(r.stderr, reason);
};

// ------------------------------------------------------------- which repo

test("worktree commit passes when the worktree is ready (payload cwd = worktree)", () => {
  setState(main, "clean");
  setState(wt, "ready");
  assertAllows(gate({ command: "git commit -m x", cwd: wt }), "the worktree satisfies the contract");

  const reminder = runHook("pre-commit-changelog-reminder.sh", { command: "git commit -m x", cwd: wt });
  assert.equal(contextOf(reminder, "PreToolUse"), "", "the reminder must agree with the blocker");
});

test("worktree commit is blocked when only the main checkout is ready", () => {
  setState(main, "ready");
  setState(wt, "clean");
  const r = gate({ command: "git commit -m x", cwd: wt });
  assertBlocks(r, "the main checkout's state must not satisfy a worktree commit");
  assert.ok(r.stderr.includes("wt dir"), `the block names the repo it checked\nstderr: ${r.stderr}`);
});

test("main-checkout commits are judged in the main checkout", () => {
  setState(wt, "ready");
  setState(main, "ready");
  assertAllows(gate({ command: "git commit -m x", cwd: main }), "main ready");
  setState(main, "clean");
  assertBlocks(gate({ command: "git commit -m x", cwd: main }), "main clean, worktree ready");
});

test("a payload with no cwd falls back to the hook process's directory", () => {
  setState(main, "clean");
  setState(wt, "ready");
  assertBlocks(gate({ command: "git commit -m x" }), "process cwd is main, which is clean");
  assertAllows(gate({ command: "git commit -m x", processCwd: wt }), "process cwd is the worktree");
});

test("`cd DIR &&` in the command retargets the check", () => {
  const command = `cd "${wt}" && git commit -m x`;
  setState(main, "clean");
  setState(wt, "ready");
  assertAllows(gate({ command, cwd: main }), "judged in the worktree");
  setState(main, "ready");
  setState(wt, "clean");
  assertBlocks(gate({ command, cwd: main }), "the session repo's state must not count");
});

test("`git -C DIR commit` retargets the check", () => {
  const command = `git -C "${wt}" commit -m x`;
  setState(main, "clean");
  setState(wt, "ready");
  assertAllows(gate({ command, cwd: main }), "judged in the worktree");
  setState(main, "ready");
  setState(wt, "clean");
  assertBlocks(gate({ command, cwd: main }), "the session repo's state must not count");
});

test("Claude dispatches all four commit handlers even with Git global options", () => {
  setState(main, "ready");
  setState(wt, "clean");
  const invoke = (event, script, command = `git -c color.ui=false -C "${wt}" commit -F - @'\nmsg\n'@`) => {
    const handlers = hooks[event].filter((b) => b.matcher === "Bash").flatMap((b) => b.hooks);
    const handler = handlers.find((h) => h.command === `bash "$CLAUDE_PROJECT_DIR"/.claude/scripts/${script}`);
    assert.equal(handler?.type, "command", `${event} must run ${script}`);
    assert.equal(handler.if, undefined, `${script} must reach its own Git argument filter`);
    return runHook(script, { event, command, cwd: main });
  };
  assertBlocks(invoke("PreToolUse", "check-commit-herestring.sh"), "commit syntax", /here-string/);
  assertBlocks(invoke("PreToolUse", "check-changelog-staged.sh"), "worktree state", /CHANGELOG\.md is unchanged/);
  assert.match(contextOf(invoke("PreToolUse", "pre-commit-changelog-reminder.sh"), "PreToolUse"), /VERSION UPDATE REQUIRED/);
  assert.match(contextOf(invoke("PostToolUse", "post-commit-kb-contribute.sh"), "PostToolUse"), /feature: worktree only/);
  assert.equal(invoke("PostToolUse", "post-commit-kb-contribute.sh", "echo git commit").stdout, "");
});

test("Claude bell handlers request one BEL through the terminalSequence JSON field", () => {
  for (const event of ["Stop", "Notification"]) {
    const [handler] = hooks[event].flatMap((b) => b.hooks);
    const r = spawnSync(BASH, ["-c", handler.command], { cwd: main, env, encoding: "utf8" });
    assert.equal(r.status, 0, event);
    assert.deepEqual(JSON.parse(r.stdout), { terminalSequence: "\u0007" }, event);
  }
});

test("a relative cd resolves against the payload's cwd, then up to the repo root", () => {
  setState(main, "clean");
  setState(wt, "ready");
  assertAllows(gate({ command: "cd sub && git commit -m x", cwd: wt }), "sub is inside the worktree");
});

test("a subshell's cd does not leak, but a cd before it does", () => {
  setState(main, "clean");
  setState(wt, "ready");
  assertBlocks(
    gate({ command: `(cd "${wt}" && git status) && git commit -m x`, cwd: main }),
    "the commit runs back in main",
  );
  assertAllows(
    gate({ command: `cd "${wt}"; (cd sub && git status); git commit -m x`, cwd: main }),
    "the outer cd survives the subshell",
  );
});

test("a target only the shell could compute is not guessed at (allows)", () => {
  // Documented fail-open: a gate that refuses commits in repos it cannot see gets
  // bypassed wholesale. See anchor_to_repo_root in _git-commit-filter.sh.
  setState(main, "clean");
  assertAllows(gate({ command: 'cd "$(git rev-parse --show-toplevel)" && git commit -m x', cwd: main }), "");
});

// ------------------------------------------------------------ the contract

test("each part of the contract blocks on its own, naming what is missing", () => {
  setState(main, "clean");
  assertBlocks(gate({ command: "git commit -m x", cwd: main }), "clean", /CHANGELOG\.md is unchanged from HEAD/);
  setState(main, "no-bump");
  assertBlocks(gate({ command: "git commit -m x", cwd: main }), "no bump", /version in package\.json is unchanged/);
  setState(main, "no-section");
  assertBlocks(gate({ command: "git commit -m x", cwd: main }), "no section", /has no '## \[0\.0\.2\]' section/);
  setState(main, "ready");
  assertAllows(gate({ command: "git commit -m x", cwd: main }), "ready");
});

test("saying `git add CHANGELOG.md` in the command no longer counts", () => {
  // The old text exemption: an unmodified file stages nothing, so it waved
  // through exactly the commits it existed to stop.
  // (LL-G kb/claude-code/hook-validates-text-not-state.md)
  setState(main, "clean");
  assertBlocks(gate({ command: "git add CHANGELOG.md package.json && git commit -m x", cwd: main }), "no-op add");
});

test("SKIP_CHANGELOG=1 works as a prefix on the command, and the block message says so", () => {
  setState(main, "clean");
  const blocked = gate({ command: "git commit -m x", cwd: main });
  assertBlocks(blocked, "baseline");
  assert.ok(blocked.stderr.includes('SKIP_CHANGELOG=1 git commit -m "..."'), "the message shows the working form");

  // The hook never inherits the Bash tool's environment, so the opt-out has to
  // be read from the command text. (LL-G kb/claude-code/hook-does-not-inherit-command-env.md)
  assertAllows(gate({ command: "SKIP_CHANGELOG=1 git commit -m x", cwd: main }), "prefix");
  assertAllows(gate({ command: "export SKIP_CHANGELOG=1 && git commit -m x", cwd: main }), "export");
  assertBlocks(
    gate({ command: 'git commit -m "SKIP_CHANGELOG=1 someday"', cwd: main }),
    "a commit message that mentions the opt-out is not the opt-out",
  );
});

test("commits inside shell grouping and keywords are still commits", () => {
  setState(main, "clean");
  assertBlocks(gate({ command: "{ git commit -m x; }", cwd: main }), "brace group");
  assertBlocks(gate({ command: "if git commit -m x; then echo ok; fi", cwd: main }), "if");
  assertBlocks(gate({ command: "time git commit -m x", cwd: main }), "time");
});

test("--amend, a merge in progress, and the initial commit are exempt", () => {
  setState(main, "clean");
  assertAllows(gate({ command: "git commit --amend --no-edit", cwd: main }), "amend");
  assertAllows(gate({ command: "git -c color.ui=false commit --amend --no-edit", cwd: main }), "global flags");
  assertBlocks(gate({ command: 'git commit -m "mention --amend"', cwd: main }), "message");

  const merging = join(root, "merging");
  initRepo(merging);
  writeFileSync(join(merging, "a.txt"), "a\n");
  git(merging, "add", ".");
  git(merging, "commit", "-q", "-m", "a");
  writeFileSync(join(merging, ".git", "MERGE_HEAD"), `${git(merging, "rev-parse", "HEAD").trim()}\n`);
  assertAllows(gate({ command: "git commit -m merge", cwd: merging }), "merge");

  const fresh = join(root, "fresh");
  initRepo(fresh);
  assertAllows(gate({ command: "git commit -m first", cwd: fresh }), "initial commit");
});

test("--amend is an exemption only as a commit option, including after grouped flags", () => {
  setState(main, "clean");
  for (const command of [
    "git commit -m '--amend'",
    "git commit -qm '--amend'",
    "git commit -sam '--amend'",
    "git commit -m ok --trailer '--amend'",
    "git commit -m ok -- --amend",
  ]) {
    assertBlocks(gate({ command }), command);
    assert.match(contextOf(runHook("pre-commit-changelog-reminder.sh", { command }), "PreToolUse"), /VERSION UPDATE REQUIRED/);
  }
  for (const command of ["git -c color.ui=false commit -qm msg --amend", "git commit -mm --amend"]) {
    assertAllows(gate({ command }), command);
  }
});

test("the last amend switch wins unless it is a value or pathspec", () => {
  setState(main, "clean");
  for (const command of [
    "git commit --amend --no-amend -m update",
    "git commit --amend --no-ame -m update",
    "git commit --amend --no-amend -m '--amend'",
  ]) assertBlocks(gate({ command }), command);
  for (const command of [
    "git commit --amend --no-amend --amend",
    "git commit --amend -m '--no-amend'",
    "git commit --amend -- --no-amend",
    "git commit --no-amend --ame --no-edit",
  ]) assertAllows(gate({ command }), command);
});

test("abbreviated commit options consume their values before testing for amend", () => {
  setState(main, "clean");
  for (const option of ["--mess", "--m", "--me", "--mes", "--messa", "--messag", "--tr", "--fil"]) {
    const command = `git commit ${option} '--amend'`;
    assertBlocks(gate({ command }), command);
  }
  for (const command of ["git commit --mess=ok --amend", "git commit --amend --mess '--no-amend'"]) {
    assertAllows(gate({ command }), command);
  }
});

test("apostrophes in quoted prose cannot hide the next commit", () => {
  setState(main, "clean");
  const command = `printf "%s" "don't" && git commit -m "ship it" && echo 'done'`;
  assertBlocks(gate({ command }), command);
  assert.match(contextOf(runHook("pre-commit-changelog-reminder.sh", { command }), "PreToolUse"), /VERSION UPDATE REQUIRED/);
});

test("non-commit git commands are left alone", () => {
  setState(main, "clean");
  assertAllows(gate({ command: "git log --grep=commit", cwd: main }), "log");
  assertAllows(gate({ command: "git config --get commit.gpgsign", cwd: main }), "config");
});

test("all four commit hooks ignore multiline documentation and still inspect later commands", () => {
  setState(main, "clean");
  const example = "git commit -F - @'\nmsg\n'@";
  const doc = `cat >guide <<'TEXT'\n${example}\nTEXT`;
  for (const command of [doc, `printf '%s' "example\n${example}\nend"`]) {
    assertAllows(gate({ command }), command);
    assertAllows(runHook("check-commit-herestring.sh", { command }), command);
    assert.equal(runHook("pre-commit-changelog-reminder.sh", { command }).stdout, "");
    assert.equal(runHook("post-commit-kb-contribute.sh", { command, event: "PostToolUse" }).stdout, "");
  }
  const command = `${doc}\ngit commit -m ok`;
  assertBlocks(gate({ command }), "real commit after heredoc");
  assertAllows(runHook("check-commit-herestring.sh", { command }), "marker belongs to prose");
  assertBlocks(gate({ command: 'echo "$(\ngit commit -m ok\n)"' }), "executable substitution");
});

test("commit exemptions and state checks belong to each target in a compound command", () => {
  setState(main, "ready");
  setState(wt, "clean");
  const amend = 'git -c color.ui=false commit --amend --no-edit';
  const other = `git -C "${wt}" commit -m next`;
  for (const prefix of [amend, "git commit -m first", "SKIP_CHANGELOG=1 git commit -m first", "(export SKIP_CHANGELOG=1 && git commit -m first)"]) {
    const command = `${prefix} && ${other}`;
    const r = gate({ command, cwd: main });
    assertBlocks(r, command);
    assert.match(r.stderr, /wt dir/);
  }
  const command = `${amend} && cd "${wt}" && git commit -m next`;
  assert.match(contextOf(runHook("pre-commit-changelog-reminder.sh", { command }), "PreToolUse"), /VERSION UPDATE REQUIRED/);
  assertBlocks(gate({ command: `${amend} && git commit -m next`, cwd: wt }), "same target");
  assertBlocks(gate({ command: `${other} && ${amend}`, cwd: main }), "late amendment");
  assertAllows(gate({ command: `git -C "${wt}" commit --amend && git commit -m next`, cwd: main }), "only main needs changes");
});

// ---------------------------------------------------------- advisory hooks

test("both plan events and plan files deliver the appropriate PreToolUse context", () => {
  for (const [tool, expected] of [["EnterPlanMode", /Before creating this plan/], ["ExitPlanMode", /BEFORE PRESENTING/]]) {
    assert.match(contextOf(runHook("pre-plan-kb-check.sh", { tool }), "PreToolUse"), expected);
  }
  const path = 'tasks/plan "quoted".md';
  const text = contextOf(runHook("pre-write-kb-check.sh", { tool: "Write", path }), "PreToolUse");
  assert.ok(text.includes(path));
  assert.match(text, /Consult BOTH/);
});

test("migration edits deliver SQLite advice once per session, independently of other shelves", () => {
  const edit = (path) => runHook("pre-write-kb-check.sh", { tool: "Edit", path });
  const first = edit("crates/hark-store/migrations/001_init.sql");
  assert.match(first.stdout, /kb\/sqlite\/llms\.txt/);
  assert.doesNotMatch(contextOf(first, "PreToolUse"), /postgres/);
  assert.equal(edit("crates\\hark-store\\migrations\\002_stats_total_ms.sql").stdout, "");
  assert.match(contextOf(edit("crates/hark-store/src/lib.rs"), "PreToolUse"), /kb\/rust\/llms\.txt/);
  assert.equal(edit("README.md").stdout, "");
});

test("the reminder reaches the model as additionalContext when the contract is unmet", () => {
  setState(main, "clean");
  const text = contextOf(
    runHook("pre-commit-changelog-reminder.sh", { command: "git commit -m x", cwd: main }),
    "PreToolUse",
  );
  assert.match(text, /CHANGELOG & VERSION UPDATE REQUIRED/);
  assert.match(text, /SKIP_CHANGELOG=1 git commit/);
});

test("the post-commit summary covers the commit, in the repo committed to", () => {
  const post = (cwd) =>
    contextOf(runHook("post-commit-kb-contribute.sh", { command: "git commit -m x", cwd, event: "PostToolUse" }), "PostToolUse");

  setState(wt, "clean");
  // Uncommitted edits must not be reported as committed: a bare `git diff HEAD~1`
  // compares against the working tree. (LL-G kb/claude-code/post-commit-diff-head1-includes-working-tree.md)
  writeFileSync(join(wt, "CHANGELOG.md"), `${CHANGELOG}- Uncommitted.\n`);
  const wtText = post(wt);
  assert.match(wtText, /feature: worktree only/);
  assert.match(wtText, /feature\.txt/);
  assert.doesNotMatch(wtText, /CHANGELOG\.md/, "an uncommitted edit is not part of the commit");
  setState(wt, "clean");

  // main has a single root commit: no HEAD~1, so the summary falls back to git show.
  const mainText = post(main);
  assert.match(mainText, /main: initial/);
  assert.match(mainText, /package\.json/);
});

test("the here-string block points at a message file that can exist in a worktree", () => {
  const r = runHook("check-commit-herestring.sh", { command: "git commit -F - @'\nmsg\n'@", cwd: wt });
  assertBlocks(r, "here-string syntax", /here-string/);
  assert.doesNotMatch(r.stderr, /\.git\/CLAUDE_COMMIT_MSG/, "in a worktree .git is a file");
});

test("a single-quoted subject can begin or end with an at sign", () => {
  for (const command of ["git commit -m '@scope: update'", "git commit -m 'end@'", "git commit -m '@'"]) {
    assertAllows(runHook("check-commit-herestring.sh", { command }), command);
  }
});

// Mock the CLI at the process boundary. Node's permission model also forbids
// child processes here in case a future refactor ever bypasses the mock.
test("KB publishing distinguishes non-fast-forward rejections from unconfirmed ref updates", () => {
  const script = join(SCRIPTS, "kb-commit.mjs");
  const mock = `
    const cp = require("node:child_process");
    cp.execFileSync = (file, args) => {
      if (file !== "gh" || args[0] !== "api") throw Error("unexpected command");
      if (!args.includes("PATCH")) return JSON.stringify({ sha: "b".repeat(40), tree: { sha: "c".repeat(40) } });
      if (!args.includes("force=false")) throw Error("missing non-forced update");
      throw Object.assign(Error("failed"), JSON.parse(process.env.MOCK_FAILURE));
    };
    require("node:module").syncBuiltinESMExports();
    import(require("node:url").pathToFileURL(process.argv[1]));
  `;
  for (const [error, conflict] of [
    [{ stderr: "gh: Update is not a fast forward (HTTP 422)" }, true],
    [{ stdout: '{"message":"Update is not a fast forward"}', stderr: "gh: HTTP 422" }, true],
    [{ stderr: "gh: Not Found (HTTP 404)" }, false],
    [{ stderr: "gh: Validation Failed (HTTP 422)" }, false],
    [{ stderr: "connection reset" }, false],
  ]) {
    const r = spawnSync(process.execPath, [
      "--permission", "--allow-fs-read=*", "--input-type=commonjs", "-e", mock, script,
      "--repo", "fixture/test", "--base", "a".repeat(40), "--message", "test", "test.md", "CHANGELOG.md",
    ], { cwd: main, env: { MOCK_FAILURE: JSON.stringify(error) }, encoding: "utf8" });
    assert.equal(r.status, 1, r.stderr);
    assert.match(r.stderr, /bbbbbbb/);
    assert.match(r.stderr, /do not retry with force/i);
    if (conflict) assert.match(r.stderr, /fresh --base/);
    else {
      assert.doesNotMatch(r.stderr, /moved|not on the branch|fresh --base/);
      assert.ok(r.stderr.includes(error.stderr), r.stderr);
      assert.match(r.stderr, /check|verify/i);
    }
  }
});

// ---- require-release-authorization.sh: the production-deploy gate.
//
// It leaves early when the payload holds no deploy word, so the thing to prove is
// that the early exit never lets a deploy through.

const GATE = join(SCRIPTS, "require-release-authorization.sh");
const releaseGate = (input) =>
  spawnSync(BASH, [GATE.replace(/\\/g, "/")], {
    cwd: main,
    env,
    encoding: "utf8",
    input: typeof input === "string" ? input : JSON.stringify(input),
  });
const bash = (command) => ({ tool_name: "Bash", tool_input: { command } });

// One entry per program in the gate's `segment_deploys`.
const DEPLOYS = {
  git: ["git push origin v1.2.3", "git push --follow-tags", "git -C /repo push origin refs/tags/v1"],
  gh: ["gh release create v1.2.3", "gh release delete v1", "gh workflow run release.yml"],
  wrangler: ["wrangler deploy", "wrangler publish"],
  railway: ["railway up", "railway redeploy"],
  vercel: ["vercel --prod"],
  fly: ["fly deploy"],
  flyctl: ["flyctl deploy"],
  terraform: ["terraform apply"],
  kubectl: ["kubectl apply -f prod.yaml"],
  helm: ["helm upgrade app ./chart -n prod"],
  npm: ["npm run deploy:prod"],
  pnpm: ["pnpm deploy:prod"],
  yarn: ["yarn deploy:prod"],
};

test("every program the release gate lists has a blocked example here", () => {
  const body = readFileSync(GATE, "utf8").match(/^segment_deploys\(\) \{[\s\S]*?^\}/m)[0];
  const listed = [...body.matchAll(/^ {4}([a-z][a-z|]*)\)/gm)].flatMap(([, names]) => names.split("|"));
  assert.ok(listed.length > 5, "could not read the program list out of segment_deploys");
  assert.deepEqual(listed.sort(), Object.keys(DEPLOYS).sort());
});

test("the release gate blocks every deploy it lists, and says why", () => {
  for (const command of Object.values(DEPLOYS).flat()) {
    const r = releaseGate(bash(`cd /repo && ${command}`));
    assert.equal(r.status, 2, command);
    assert.match(r.stderr, /RELEASE_AUTHORIZED_BY/, command);
  }
});

test("a letter spelled as a JSON escape does not slip past the release gate", () => {
  const r = releaseGate('{"tool_input":{"command":"git \\u0070ush origin v1.2.3"}}');
  assert.equal(r.status, 2);
});

// These strings are only tool input. Never run a fixture as a shell command.
test("release checks keep the quoted argument values and scope display flags to one invocation", () => {
  for (const command of [
    'git -C "/a b" push origin "v1.2.3"',
    "git push origin '+HEAD:refs/tags/v1.2.3'",
    "git push origin +v1.2.3",
    'git push origin HEAD:"v1.2.3"',
    'gh workflow run "release.yml"',
    'gh -R owner/repo release create "v1.2.3"',
    "git push --dry-run origin v1 && git push origin v1",
    "gh release create --help; gh release create v1",
    "du -hs target | cat\ngit push origin v1",
    "ls -h && wrangler deploy",
    "git push origin v1 && echo --help",
    "git push origin v1 --push-option=--dry-run",
    'git push --push-option "--dry-run" origin v1',
    'gh release create v1 --notes "--help"',
    'git push origin v1 > "--help"',
    'git push origin "v${version}"',
    'git commit -m "don\'t" && git push origin v1 && echo \'done\'',
    "if true; then env X=1 git push origin v1; fi",
  ]) assertBlocks(releaseGate(bash(command)), command);
  for (const command of [
    'git push --dry-run origin "v1.2.3"',
    'git push origin v1 --dry-run',
    "gh release create --help",
    "wrangler deploy -h",
    "git push origin 'main'",
    'git -C "/a b" push origin "HEAD:main"',
  ]) assertAllows(releaseGate(bash(command)), command);
});

test("a complete, literal authorizer must prefix each deploy", () => {
  const deploy = "git push origin v1.2.3";
  for (const prefix of [
    "RELEASE_AUTHORIZED_BY=",
    'RELEASE_AUTHORIZED_BY=""',
    "RELEASE_AUTHORIZED_BY='  '",
    'RELEASE_AUTHORIZED_BY="$NAME"',
    "RELEASE_AUTHORIZED_BY=alice!",
    "RELEASE_AUTHORIZED_BY=...",
    "RELEASE_AUTHORIZED_BY=1",
    "RELEASE_AUTHORIZED_BY=alice@",
    "NOT_RELEASE_AUTHORIZED_BY=alice",
    "RELEASE_AUTHORIZED_BY=alice RELEASE_AUTHORIZED_BY=''",
    "echo RELEASE_AUTHORIZED_BY=alice;",
    "export RELEASE_AUTHORIZED_BY=alice &&",
    `RELEASE_AUTHORIZED_BY=alice ${deploy} &&`,
  ]) assertBlocks(releaseGate(bash(`${prefix} ${deploy}`)), prefix);
  assertBlocks(releaseGate(bash(`${deploy} RELEASE_AUTHORIZED_BY=alice`)), "argument");
  for (const name of ['"Alice Smith"', "'alice@example.test'", "alice-smith"]) {
    const r = releaseGate(bash(`X=1 RELEASE_AUTHORIZED_BY=${name} ${deploy}`));
    assertAllows(r, name);
    assert.ok(r.stdout.includes(name.replace(/['"]/g, "")), "diagnostic names the actual authorizer");
  }
});

test("workflow runs check only the selector, independent of branch and input option order", () => {
  for (const command of [
    "gh workflow run ci.yml --ref release",
    "gh workflow run --ref release-candidate ci.yml",
    'gh workflow run -R owner/release -f "title=release" "CI"',
    "gh workflow run ci.yml -F workflow=release.yml",
    "gh workflow run --ref=release ci.yml",
  ]) assertAllows(releaseGate(bash(command)), command);
  for (const command of [
    'gh workflow run --ref main "Release"',
    'gh workflow run -f tag=v1 -r main "release.yml"',
    "gh -R owner/repo workflow run .github/workflows/release.yml --ref main",
  ]) assertBlocks(releaseGate(bash(command)), command);
});

test("double-quoted substitutions run commands but quoted examples stay inert", () => {
  const deploy = 'git push origin "v1"';
  for (const command of [
    `echo "output: $(\n${deploy}\n)"`,
    `echo "$(echo "$(${deploy})")"`,
    'echo "`git push origin v1`"',
    `echo "$(\ncat <<'TEXT'\nnotes\nTEXT\n${deploy}\n)"`,
    `cat <<TEXT\n$(\n${deploy}\n)\nTEXT`,
  ]) assertBlocks(releaseGate(bash(command)), command);
  for (const command of [
    `echo '$(\n${deploy}\n)'`,
    'echo "\\$(\ngit push origin v1\n)"',
    'echo "$(printf \'%s\' \'git push origin v1\')"',
    `cat <<'TEXT'\n$(\n${deploy}\n)\nTEXT`,
    `echo "$(\nRELEASE_AUTHORIZED_BY=alice ${deploy}\n)"`,
  ]) assertAllows(releaseGate(bash(command)), command);
});

test("multiline arguments and heredoc bodies are data, while surrounding commands still count", () => {
  const deploy = "git push origin v1.2.3";
  for (const prose of [
    `git commit -m "example\n\n${deploy}\nend"`,
    `printf '%s' 'example\n${deploy}\nend'`,
    "python3 - <<EOF\nwrangler deploy\nEOF",
    `cat > notes <<'END'\n${deploy}\nEND`,
    'cat <<-"END"\n\tgh release create v1\n\tEND',
    "cat <<ONE <<\\TWO\nwrangler deploy\nONE\nrailway up\nTWO",
  ]) {
    assertAllows(releaseGate(bash(prose)), prose);
    assertBlocks(releaseGate(bash(`${prose}\n${deploy}`)), prose);
  }
  for (const command of [
    `cat <<EOF && ${deploy}\nnotes\nEOF`,
    `bash <<'EOF'\n${deploy}\nEOF`,
    `cat <<EOF | sh\n${deploy}\nEOF`,
    `cat <<EOF\n$(${deploy})\nEOF`,
    `echo "<<END"\n${deploy}`,
    `cat <<<text\n${deploy}`,
    `echo $((1<<2))\n${deploy}`,
    `# <<EOF\n${deploy}`,
  ]) assertBlocks(releaseGate(bash(command)), command);
});

test("the release gate leaves ordinary commands and authorised releases alone", () => {
  for (const command of [
    "ls -la",
    "cargo test --workspace",
    "git status",
    "git push origin main",
    "echo 'wrangler deploy'",
    "RELEASE_AUTHORIZED_BY=chaz git push origin v1.2.3",
  ]) {
    assert.equal(releaseGate(bash(command)).status, 0, command);
  }
});
