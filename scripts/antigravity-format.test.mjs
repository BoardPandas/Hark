import assert from "node:assert/strict";
import { test } from "node:test";
import { generateAntigravityHooks } from "./antigravity-format.mjs";

function translate(matcher) {
  const failures = [];
  let hooks;
  const block = {
    matcher,
    hooks: [{ type: "command", command: 'bash "$CLAUDE_PROJECT_DIR"/.claude/scripts/check.sh' }],
  };
  generateAntigravityHooks({
    settings: { hooks: { PreToolUse: [block], PostToolUse: [block] } },
    bellRe: /^$/,
    failures,
    emit: (_, json) => { hooks = JSON.parse(json)["claude-code-bootstrap"]; },
  });
  return { failures, hooks };
}

test("all-MCP hooks cover lazy calls and eager names alongside built-ins", () => {
  for (const matcher of ["Bash|mcp__.*", "Bash|^mcp__.*$"]) {
    const { failures, hooks } = translate(matcher);
    assert.deepEqual(failures, []);
    for (const event of ["PreToolUse", "PostToolUse"]) {
      assert.equal(hooks[event][0].matcher, "run_command|call_mcp_tool|mcp_.*");
    }
  }
});

test("scoped MCP hooks fail explicitly instead of matching unrelated lazy calls", () => {
  for (const matcher of ["mcp__a-b__read", "mcp__server__.*", "^mcp__server__(read|list)$", "Bash|mcp__a__b"]) {
    const { failures, hooks } = translate(matcher);
    assert.match(failures.join("\n"), /MCP.*call_mcp_tool/);
    assert.equal(hooks.PreToolUse, undefined);
    assert.equal(hooks.PostToolUse, undefined);
  }
});

test("wildcards and exact lists still mirror across both hook events", () => {
  for (const [matcher, expected] of [["*", "*"], ["", "*"], ["Bash, Read", "run_command|read_file|view_file"]]) {
    const { failures, hooks } = translate(matcher);
    assert.deepEqual(failures, []);
    assert.equal(hooks.PreToolUse[0].matcher, expected);
    assert.equal(hooks.PostToolUse[0].matcher, expected);
  }
});
