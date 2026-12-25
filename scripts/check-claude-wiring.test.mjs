import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";

const guard = join(import.meta.dirname, "check-claude-wiring.mjs");

test("settings examples leave thinking to the user and avoid unsupported credential filters", () => {
  const example = name => JSON.parse(readFileSync(new URL(`../.claude/${name}`, import.meta.url), "utf8"));
  const local = example("settings.local.json.example");
  const managed = example("references/managed-settings.example.json");
  assert.equal(Object.hasOwn(local, "alwaysThinkingEnabled"), false);
  assert.equal(Object.hasOwn(managed.credentials ?? {}, "stripFromEnv"), false);
  assert.deepEqual(managed.sandbox.network.allowUnixSockets, []);
});

function check(files, expected, { nested = false } = {}) {
  const base = mkdtempSync(join(tmpdir(), "wiring-"));
  try {
    const cwd = nested ? join(base, ".claude/worktrees/checkout") : base;
    const fixture = {
      "REVIEW.md": '## Passes\n## What "Important" means here\n## Cap the nits\n## Do not report\n',
      ".claude/scripts/test.sh": "# fixture\n",
      ...files,
    };
    for (const [path, contents] of Object.entries(fixture)) {
      const file = join(cwd, path);
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(file, contents);
    }
    const r = spawnSync(process.execPath, [guard], { cwd, encoding: "utf8", env: { PATH: "" } });
    const out = r.stdout + r.stderr;
    assert.equal(r.status, expected ? 1 : 0, out);
    if (expected) assert.match(out, expected);
    else assert.match(out, /claude-wiring OK/);
  } finally {
    rmSync(base, { recursive: true, force: true });
  }
}

function hooks(blocks) {
  const PreToolUse = blocks.map(({ matcher, command = 'bash "$CLAUDE_PROJECT_DIR"/.claude/scripts/test.sh' }) =>
    ({ matcher, hooks: [{ type: "command", command }] }));
  return { ".claude/settings.json": JSON.stringify({ hooks: { PreToolUse } }) };
}

test("quoted script targets must resolve from the project, including paths with spaces", () => {
  check({
    ...hooks([
      { command: 'bash "${CLAUDE_PROJECT_DIR}/.claude/scripts/test.sh"' },
      { command: 'LOG="$CLAUDE_PROJECT_DIR/.claude/run.log" node "$CLAUDE_PROJECT_DIR/scripts/a b.mjs"' },
    ]),
    "scripts/a b.mjs": "// fixture",
  });
  for (const command of [
    'bash ".claude/scripts/test.sh"',
    "bash './.claude/scripts/test.sh'",
    'node "scripts/a b.mjs"',
    "bash '$CLAUDE_PROJECT_DIR/.claude/scripts/test.sh'",
  ]) {
    check(hooks([{ command }]), /cwd-relative|literal/);
  }
});

test("a missing or non-file script target fails even with a valid project anchor", () => {
  for (const command of [
    'bash "$CLAUDE_PROJECT_DIR"/.claude/scripts/missing.sh',
    'node "${CLAUDE_PROJECT_DIR}/scripts/missing check.mjs"',
    'bash "$CLAUDE_PROJECT_DIR/.claude/scripts/test.sh" && node $CLAUDE_PROJECT_DIR/scripts/missing.js',
    'bash "$CLAUDE_PROJECT_DIR"/scripts/missing.sh',
  ]) {
    check({ ...hooks([{ command }]), "scripts/missing.sh/file": "" }, /missing.*(?:not a file|does not exist)/);
  }
});

test("unquoted redirections end a hook script operand even without whitespace", () => {
  check(hooks([{ command: 'bash "$CLAUDE_PROJECT_DIR"/.claude/scripts/test.sh>/dev/null' }]));
  for (const command of [
    'bash "$CLAUDE_PROJECT_DIR"/scripts/removed.sh>/dev/null',
    'bash "$CLAUDE_PROJECT_DIR/scripts/removed.sh">>hook.log',
    'bash "$CLAUDE_PROJECT_DIR/scripts/removed.sh"</dev/null',
  ]) {
    check(hooks([{ command }]), /scripts\/removed\.sh does not exist/);
  }
  // Preserve a quoted '>' without asking Windows to stat an invalid filename.
  check(hooks([{ command: 'bash "scripts/removed>copy.sh"' }]), /scripts\/removed>copy\.sh by a cwd-relative/);
});

test("Claude wildcard, list, grouped regex and hyphenated MCP matchers are legal", () => {
  check(hooks([undefined, "", "*", "Edit|Write", "Edit, Write", "^(Read|Edit)$",
    "Notebook(Edit|Read)", "mcp__my-server__.*", "^mcp__my-server__(read|list)_.*$"]
    .map((matcher) => ({ matcher }))));
});

test("malformed regexes and permission-rule matchers are rejected separately", () => {
  check(hooks([{ matcher: "^Edit[" }]), /invalid regular expression/i);
  for (const matcher of ["Bash(git push*)", "Edit|Bash(git commit*)", "Read(.claude/*)"]) {
    check(hooks([{ matcher }]), /permissions syntax/);
  }
});

test("the byte ceiling includes imports from either instruction location", () => {
  for (const file of ["CLAUDE.md", ".claude/CLAUDE.md"]) {
    check({
      [file]: "@context.md\n",
      [join(dirname(file), "context.md")]: "é".repeat(10 * 1024),
    }, /Always-on context .*20480-byte ceiling/);
  }
});

test("the original root limit still applies separately from the combined budget", () => {
  check({ "CLAUDE.md": "x".repeat(16 * 1024) });
  check({ "CLAUDE.md": "x".repeat(16 * 1024 + 1) }, /CLAUDE\.md is .*16384-byte ceiling/);
});

test("nested imports resolve beside the containing file and count once across cycles", () => {
  const files = {
    "CLAUDE.md": "@docs/index.md\n@docs/part.md\n`@skip.md`\n```\n@skip.md\n```\n",
    "docs/index.md": "@part.md\n@../CLAUDE.md\n",
    "docs/part.md": "x".repeat(13 * 1024),
  };
  check(files);
  check({ ...files, "CLAUDE.md": "@docs/index.md\n", ".claude/rules/global.md": "y".repeat(8 * 1024) },
    /Always-on context .*20480-byte ceiling/);
  check({ "CLAUDE.md": "@docs/index.md\n", "docs/index.md": "@missing.md\n" }, /missing.md.*does not exist/);
});

test("a checkout under .claude/worktrees still validates its own skills", () => {
  const path = ".claude/skills/my-skill/SKILL.md";
  check({ [path]: "---\nmodel: sonnet\n---\n" }, null, { nested: true });
  check({ [path]: "---\nname: orphan\n---\n" }, /my-skill.*declares no model/, { nested: true });
});

test("only a forked skill can inherit a model from its agent", () => {
  const bound = (fields) => ({
    ".claude/agents/reviewer.md": "---\nmodel: sonnet\n---\n",
    ".claude/skills/review/SKILL.md": `---\nagent: reviewer\n${fields}\n---\n`,
  });
  check(bound("context: fork"));
  check(bound('context: "fork" # active'));
  check(bound(""), /context: fork/);
  check(bound("context: inline"), /context: fork/);
  check(bound("model: sonnet"), /context: fork/);
  check({ ...bound("context: fork"), ".claude/agents/reviewer.md": "---\nmodel: # missing\n---\n" },
    /declares no model/);
});
