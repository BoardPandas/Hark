#!/usr/bin/env node
//
// antigravity-hooks.test.mjs -- assert _antigravity-hook.sh translates Antigravity's
// hook protocol into our canonical .claude/scripts/*.sh contract without failing open.
//
// Antigravity (`agy` / T3 Code Antigravity harness) differs from Claude Code in four ways:
//   1. Runs hooks with `.agents/` as cwd instead of the repo root (via `sh -c` on Unix
//      and `cmd /c` on Windows).
//   2. Sends camelCase payloads (`conversationId`, top-level `cwd`, `toolCall.name`,
//      `toolCall.args.CommandLine` / `Path` / `TargetFile` / `AbsolutePath` / `Cwd`).
//   3. Treats ANY non-zero exit code (including `exit 2`) as a hook error and fails open;
//      blocking MUST exit 0 and emit `{"decision":"deny","reason":"..."}`.
//   4. Only reads `injectSteps` on `SessionStart` and `PreInvocation` (`systemMessage`),
//      so advisory context from `PreToolUse` / `PostToolUse` must be queued per
//      `conversationId` and drained once on the next `PreInvocation`.
//
// Run with node --test scripts/antigravity-hooks.test.mjs

import { test, describe, before, after } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync,
  realpathSync, renameSync, rmSync, symlinkSync, writeFileSync,
} from "node:fs";
import { dirname, join } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { gitFixtureEnv } from "./git-fixture-env.mjs";

const REPO_SCRIPTS = join(dirname(fileURLToPath(import.meta.url)), "..", ".claude", "scripts");
const env = gitFixtureEnv();

function git(cwd, ...args) {
  const r = spawnSync("git", ["-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false", ...args], {
    cwd, env, encoding: "utf8",
  });
  if (r.status !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr}`);
}

let tmpBase;
let isolatedTmp;

before(() => {
  tmpBase = realpathSync(mkdtempSync(join(tmpdir(), "agy-hooks-test-")));
  isolatedTmp = join(tmpBase, "tmp");
  mkdirSync(isolatedTmp, { recursive: true });
});

after(() => {
  rmSync(tmpBase, { recursive: true, force: true });
});

function makeTestRepo() {
  const dir = mkdtempSync(join(tmpBase, "repo-"));
  const scriptsDir = join(dir, ".claude", "scripts");
  cpSync(REPO_SCRIPTS, scriptsDir, { recursive: true });
  writeFileSync(
    join(dir, ".claude", "settings.json"),
    JSON.stringify(
      {
        permissions: {
          deny: [
            "Bash(git clone ext::*)",
            "Bash(git clone --upload-pack*)",
            "Read(**/.env)",
            "Read(**/.env.*)",
            "Read(~/.ssh/**)",
            "Edit(**/package-lock.json)",
            "Edit(**/.git/**)",
          ],
        },
      },
      null,
      2,
    ),
  );
  mkdirSync(join(dir, ".agents"), { recursive: true });

  git(dir, "init", "-q", ".");
  git(dir, "config", "user.email", "t@example.com");
  git(dir, "config", "user.name", "t");
  writeFileSync(join(dir, "package.json"), '{\n  "version": "1.0.0"\n}\n');
  writeFileSync(join(dir, "CHANGELOG.md"), "# Changelog\n\n## [Unreleased]\n\n## [1.0.0] - 2026-01-01\n- init\n");
  writeFileSync(join(dir, "app.js"), "export const x = 1;\n");
  git(dir, "add", "-A");
  git(dir, "commit", "-qm", "initial");
  return dir;
}

function runAdapter(repoDir, event, scriptRel, payload, extraEnv = {}) {
  // Invoke via relative path from `.agents/`, matching `.agents/hooks.json`.
  const args = ["../.claude/scripts/_antigravity-hook.sh", event];
  if (scriptRel) args.push(scriptRel);
  const r = spawnSync("bash", args, {
    cwd: join(repoDir, ".agents"),
    input: typeof payload === "string" ? payload : JSON.stringify(payload),
    encoding: "utf8",
    env: { ...env, TMPDIR: isolatedTmp, ...extraEnv },
  });
  assert.equal(r.status, 0, `Antigravity adapter must ALWAYS exit 0 (got ${r.status}): ${r.stderr}`);
  let json;
  try {
    json = JSON.parse(r.stdout);
  } catch {
    assert.fail(`Antigravity adapter must emit single-object JSON on stdout, got:\n${r.stdout}`);
  }
  return { json, stderr: r.stderr ?? "" };
}

describe("_antigravity-hook.sh", () => {
  test("SessionStart wraps session-start-kb-check.sh output as persistent systemMessage", () => {
    const repo = makeTestRepo();
    const { json } = runAdapter(repo, "SessionStart", ".claude/scripts/session-start-kb-check.sh", {
      conversationId: "conv-session-1",
    });
    const sysMsg = json?.injectSteps?.[0]?.systemMessage?.systemMessage;
    assert.match(sysMsg, /KNOWLEDGE BASE CHECK/);
    assert.match(sysMsg, /BoardPandas\/LL-G/);
  });

  test("SessionStart forwards raw reminders that begin with a brace", () => {
    const repo = makeTestRepo();
    const target = ".claude/scripts/session-metadata.sh";
    const reminder = "{workspace} Read the local guidelines.";
    writeFileSync(join(repo, target), `echo '${reminder}'\n`);
    const { json } = runAdapter(repo, "SessionStart", target, {});
    assert.equal(json.injectSteps[0].systemMessage.systemMessage, reminder);
  });

  test("PreToolUse preserves quoted release refs and requires approval on the publishing command", () => {
    const repo = makeTestRepo();
    const { json } = runAdapter(repo, "PreToolUse", ".claude/scripts/require-release-authorization.sh", {
      conversationId: "conv-release",
      cwd: repo,
      toolCall: {
        name: "run_command",
        args: { CommandLine: 'git push --dry-run origin v1 && RELEASE_AUTHORIZED_BY="" git push origin "v1"' },
      },
    });
    assert.equal(json.decision, "deny");
    assert.match(json.reason, /RELEASE_AUTHORIZED_BY/);
  });

  test("PreToolUse converts blocking exit 2 (PowerShell herestring & missing changelog) into decision:deny with exit 0", () => {
    const repo = makeTestRepo();

    const herestring = runAdapter(repo, "PreToolUse", ".claude/scripts/check-commit-herestring.sh", {
      conversationId: "conv-block-1",
      cwd: repo,
      toolCall: {
        name: "run_command",
        args: {
          CommandLine: "git commit -m @'\nmsg\n'@",
        },
      },
    });
    assert.equal(herestring.json.decision, "deny");
    assert.match(herestring.json.reason, /PowerShell here-string/i);

    writeFileSync(join(repo, "app.js"), "export const x = 2;\n");
    git(repo, "add", "app.js");
    const unbumped = runAdapter(repo, "PreToolUse", ".claude/scripts/check-changelog-staged.sh", {
      conversationId: "conv-block-2",
      toolCall: {
        name: "run_command",
        args: {
          CommandLine: 'git commit -m "feat: change x"',
          Cwd: ".",
        },
      },
    });
    assert.equal(unbumped.json.decision, "deny");
    assert.match(unbumped.json.reason, /CHANGELOG\.md/);
  });

  test("PreToolUse honors top-level cwd when toolCall.args.Cwd is absent (CLI/ACP 1.5+)", () => {
    const sessionRepo = makeTestRepo();
    const otherRepo = makeTestRepo();
    writeFileSync(join(otherRepo, "app.js"), "export const x = 99;\n");
    git(otherRepo, "add", "app.js");

    // Session repo is clean, but top-level `cwd` points at `otherRepo` with unbumped changes.
    const res = runAdapter(sessionRepo, "PreToolUse", ".claude/scripts/check-changelog-staged.sh", {
      conversationId: "conv-cwd-top",
      cwd: otherRepo,
      toolCall: {
        name: "run_command",
        args: { CommandLine: 'git commit -m "fix: in other repo"' },
      },
    });
    assert.equal(res.json.decision, "deny");
    assert.match(res.json.reason, /CHANGELOG\.md/);
  });

  test("PreToolUse distinguishes quoted prose, at-sign subjects and real amend options", () => {
    const repo = makeTestRepo();
    const check = (script, CommandLine) => runAdapter(repo, "PreToolUse", `.claude/scripts/${script}.sh`, {
      toolCall: { name: "run_command", args: { CommandLine } },
    }).json.decision;
    assert.equal(check("check-commit-herestring", "git commit -m '@scope: update'"), "allow");
    assert.equal(check("check-changelog-staged", `echo "don't" && git commit -qm '--amend' && echo 'done'`), "deny");
    assert.equal(check("check-changelog-staged", "git -c color.ui=false commit --amend --no-edit"), "allow");
    assert.equal(check("check-changelog-staged", "git commit --amend --no-amend --mess '--amend'"), "deny");
  });

  test("PreToolUse and PostToolUse queue write and commit advice for the next invocation", () => {
    const repo = makeTestRepo();
    const convId = "conv-advisory-42";

    // Modern Antigravity CLI/ACP write_file with args.Path
    const pre = runAdapter(repo, "PreToolUse", ".claude/scripts/pre-write-kb-check.sh", {
      conversationId: convId,
      toolCall: {
        name: "write_file",
        args: { Path: join(repo, "src", "feature.ts") },
      },
    });
    assert.deepEqual(pre.json, { decision: "allow" });

    // PostToolUse on run_command git commit
    const post = runAdapter(repo, "PostToolUse", ".claude/scripts/post-commit-kb-contribute.sh", {
      conversationId: convId,
      cwd: repo,
      toolCall: {
        name: "run_command",
        args: { CommandLine: 'git commit -m "fix: edge case"' },
      },
    });
    assert.deepEqual(post.json, {});

    // Another conversation gets nothing from convId's queue
    const otherTurn = runAdapter(repo, "PreInvocation", "", { conversationId: "conv-other" });
    assert.deepEqual(otherTurn.json, {});

    // Next PreInvocation for convId receives BOTH queued advisories via systemMessage (not deprecated ephemeralMessage)
    const flushed = runAdapter(repo, "PreInvocation", "", { conversationId: convId });
    assert.equal(flushed.json?.injectSteps?.[0]?.ephemeralMessage, undefined);
    const msg = flushed.json?.injectSteps?.[0]?.systemMessage?.systemMessage;
    assert.match(msg, /LL-G GOTCHA CHECK/);
    assert.match(msg, /kb\/typescript\/llms\.txt/);
    assert.doesNotMatch(msg, /hookSpecificOutput/);
    assert.match(msg, /KNOWLEDGE BASE CONTRIBUTION CHECK/);

    // Subsequent PreInvocation is empty (queue drained atomically)
    const afterFlush = runAdapter(repo, "PreInvocation", "", { conversationId: convId });
    assert.deepEqual(afterFlush.json, {});
  });

  test("PostToolUse formats only resolved files inside a registered checkout, from that checkout", () => {
    const repo = makeTestRepo();
    const other = makeTestRepo();
    const linked = join(tmpBase, "linked tree");
    git(repo, "worktree", "add", "-q", "--detach", linked);
    const fakeBin = mkdtempSync(join(tmpBase, "fake-bin-"));
    const log = join(fakeBin, "format.log");
    const extra = { PATH: `${fakeBin}:${env.PATH}`, FORMAT_LOG: log };
    writeFileSync(join(fakeBin, "shfmt"), '#!/bin/sh\npwd -P >> "$FORMAT_LOG"\nprintf "%s\\n" "$2" >> "$FORMAT_LOG"\n', { mode: 0o755 });
    const target = join(linked, "source.sh");
    const external = join(other, "source.sh");
    for (const dir of [linked, other]) {
      writeFileSync(join(dir, ".editorconfig"), "root = true\n");
      writeFileSync(join(dir, "source.sh"), "echo test\n");
    }
    const format = (Path, cwd = repo) => {
      rmSync(log, { force: true });
      runAdapter(repo, "PostToolUse", ".claude/scripts/post-edit-format.sh", {
        cwd, toolCall: { name: "edit_file", args: { Path } },
      }, extra);
      return existsSync(log) ? readFileSync(log, "utf8") : "";
    };
    assert.equal(format(target), `${linked}\n${target}\n`);
    assert.equal(format("source.sh", linked), `${linked}\n${target}\n`);
    writeFileSync(join(repo, ".editorconfig"), "root = true\n");
    writeFileSync(join(repo, "source.sh"), "echo main\n");
    assert.equal(format("source.sh", join(tmpBase, "missing")), "");
    assert.equal(format(external), "");
    const link = join(linked, "link.sh");
    symlinkSync(external, link);
    assert.equal(format(link), "");
    // On a host without readlink -f the fallback must not trust a symlink's parent.
    writeFileSync(join(fakeBin, "readlink"), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
    assert.equal(format(target), `${linked}\n${target}\n`);
    assert.equal(format(link), "");
    // An unrelated checkout now occupies the same registered path.
    renameSync(linked, join(tmpBase, "moved tree"));
    renameSync(other, linked);
    assert.equal(format(target), "");
  });

  for (const parser of ["node", "python3"]) {
    function parserEnv() {
      if (parser === "node") return {};
      if (spawnSync("python3", ["-c", "print('ok')"], { encoding: "utf8", env }).stdout?.trim() !== "ok") return null;
      const bin = mkdtempSync(join(tmpBase, "python-fallback-"));
      writeFileSync(join(bin, "node"), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
      return { PATH: `${bin}:${env.PATH}` };
    }

    test(`MCP hooks receive eager and lazy arguments on both tool events with ${parser}`, (t) => {
      const extra = parserEnv();
      if (!extra) return t.skip("Python 3 fallback unavailable");
      const repo = makeTestRepo();
      const target = ".claude/scripts/capture.sh";
      const capture = join(repo, "payload.json");
      writeFileSync(join(repo, target), "cat > payload.json\n");
      const input = { Path: "one", Arguments: { names: ["π", "two"], values: [false, null, 3] }, text: "x\n\"y\"" };
      const eager = "mcp_fixture_server_read_item";
      const lazy = (ToolName, Arguments) => ({ name: "call_mcp_tool", args: { ServerName: "fixture", ToolName, Arguments } });
      const item = { tool_slug: "demo__read_item", arguments: input };
      const batch = { tools: [item, item] };
      for (const event of ["PreToolUse", "PostToolUse"]) {
        for (const [toolCall, toolName, expected] of [
          [{ name: eager, args: input }, eager, input],
          [lazy("read_item", input), "mcp__fixture__read_item", input],
          [lazy("MULTI_EXECUTE_TOOL", { tools: [item] }), "mcp__fixture__demo__read_item", input],
          [lazy("MULTI_EXECUTE_TOOL", batch), "mcp__fixture__MULTI_EXECUTE_TOOL", batch],
        ]) {
          rmSync(capture, { force: true });
          runAdapter(repo, event, target, { conversationId: "fixture", toolCall }, extra);
          const actual = JSON.parse(readFileSync(capture, "utf8"));
          assert.equal(actual.tool_name, toolName);
          assert.deepEqual(actual.tool_input, expected);
        }
      }
      rmSync(capture, { force: true });
      const bad = { toolCall: { name: eager, args: "invalid" } };
      assert.equal(runAdapter(repo, "PreToolUse", target, bad, extra).json.decision, "deny");
      assert.match(runAdapter(repo, "PostToolUse", target, bad, extra).stderr, /Cannot read MCP arguments/);
      assert.equal(existsSync(capture), false);
    });

    test(`--enforce-deny normalizes absolute dot segments with ${parser}`, (t) => {
      const repo = makeTestRepo();
      const extra = parserEnv();
      if (!extra) return t.skip("Python 3 fallback unavailable");
      extra.HOME = join(tmpBase, "fixture-home");
      const check = (Path, cwd) => runAdapter(repo, "PreToolUse", "--enforce-deny", {
        cwd, toolCall: { name: "read_file", args: { Path } },
      }, extra).json.decision;
      // Preserve the dot segments in the tool payload. path.join would remove them.
      assert.equal(check(`${extra.HOME}/safe/../.ssh/config`), "deny");
      assert.equal(check("~/.ssh/../safe/config"), "allow");
      assert.equal(check(`${repo}/.env/.`), "deny");
      assert.equal(check(`${repo}/dir/../app.js`), "allow");
      assert.equal(check("safe/../.ssh/config", extra.HOME), "deny");
    });
  }

  test("PostToolUse formats target in-place for BOTH modern edit_file (Path) and legacy replace_file_content (TargetFile)", () => {
    const repo = makeTestRepo();
    writeFileSync(join(repo, ".editorconfig"), "root = true\n");
    const fakeBin = join(repo, "fake-bin");
    mkdirSync(fakeBin, { recursive: true });
    const fakeShfmt = join(fakeBin, "shfmt");
    writeFileSync(fakeShfmt, '#!/usr/bin/env bash\n# Usage: shfmt -w <file>\nprintf "#!/usr/bin/env bash\\necho formatted\\n" > "$2"\n');
    chmodSync(fakeShfmt, 0o755);

    for (const [toolName, argsFor] of [
      ["edit_file", (p) => ({ Path: p })],
      ["replace_file_content", (p) => ({ TargetFile: p })],
    ]) {
      const target = join(repo, `script-${toolName}.sh`);
      writeFileSync(target, "#!/usr/bin/env bash\necho   unformatted\n");

      const post = runAdapter(
        repo,
        "PostToolUse",
        ".claude/scripts/post-edit-format.sh",
        {
          conversationId: `conv-fmt-${toolName}`,
          toolCall: { name: toolName, args: argsFor(target) },
        },
        { PATH: `${fakeBin}:${process.env.PATH ?? ""}` },
      );
      assert.deepEqual(post.json, {});
      assert.equal(readFileSync(target, "utf8"), "#!/usr/bin/env bash\necho formatted\n", `${toolName} should format`);
    }
  });

  test("PreToolUse --enforce-deny blocks denied reads, edits, and commands from .claude/settings.json and allows safe ones", () => {
    const repo = makeTestRepo();

    const deniedCases = [
      ["read_file", { Path: join(repo, ".env") }, /Read\(\*\*\/\.env\)/],
      ["view_file", { AbsolutePath: join(repo, "sub", ".env.local") }, /Read\(\*\*\/\.env\.\*\)/],
      ["read_file", { Path: "~/.ssh/id_rsa" }, /Read\(~\/\.ssh\/\*\*\)/],
      ["write_file", { Path: join(repo, ".git", "config") }, /Edit\(\*\*\/\.git\/\*\*\)/],
      ["edit_file", { Path: join(repo, "package-lock.json") }, /Edit\(\*\*\/package-lock\.json\)/],
      ["write_file", { Path: join(repo, ".env") }, /Read\(\*\*\/\.env\)/],
      ["run_command", { CommandLine: "git clone ext::sh -c id" }, /Bash\(git clone ext::\*\)/],
      ["run_command", { CommandLine: "cd /tmp && git clone --upload-pack=evil https://x" }, /Bash\(git clone --upload-pack\*\)/],
    ];
    for (const [name, args, expectRule] of deniedCases) {
      const res = runAdapter(repo, "PreToolUse", "--enforce-deny", {
        conversationId: "conv-deny",
        toolCall: { name, args },
      });
      assert.equal(res.json.decision, "deny", `${name} ${JSON.stringify(args)} should be denied`);
      assert.match(res.json.reason, expectRule);
    }

    const allowedCases = [
      ["read_file", { Path: join(repo, "app.js") }],
      ["write_file", { Path: join(repo, "app.js") }],
      ["edit_file", { Path: join(repo, "app.js") }],
      ["run_command", { CommandLine: "git status" }],
    ];
    for (const [name, args] of allowedCases) {
      const res = runAdapter(repo, "PreToolUse", "--enforce-deny", {
        conversationId: "conv-allow",
        toolCall: { name, args },
      });
      assert.deepEqual(res.json, { decision: "allow" }, `${name} ${JSON.stringify(args)} should be allowed`);
    }
  });

  test("conversationId is sanitized so path traversal never escapes agy-hook-queue", () => {
    const repo = makeTestRepo();
    const evilId = "../../outside-sentinel";
    runAdapter(repo, "PreToolUse", ".claude/scripts/pre-write-kb-check.sh", {
      conversationId: evilId,
      toolCall: {
        name: "write_file",
        args: { Path: join(repo, "index.js") },
      },
    });

    assert.equal(existsSync(join(tmpBase, "outside-sentinel.msg")), false);
    const queueDir = join(isolatedTmp, "agy-hook-queue");
    const files = existsSync(queueDir) ? readdirSync(queueDir) : [];
    assert.deepEqual(files, ["outside-sentinel.msg"]);
  });
});
