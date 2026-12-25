// Antigravity schema mappings and renderers imported by scripts/sync-antigravity.mjs.

export const AGY_DOC_CEILING = 24_000;
export const AGY_SKILL_CEILING = 24_000;
// Inherit the active session model (e.g. Gemini 4 Neon) for opus/sonnet so subagents are not
// silently downgraded to a fixed tier; keep haiku on flash for fast mechanical tasks.
export const AGY_MODEL_MAP = { opus: "inherit", sonnet: "inherit", haiku: "flash" };

const AGY_EVENTS = new Set(["SessionStart", "PreToolUse", "PostToolUse", "Stop"]);
const AGY_TOOL_EVENTS = new Set(["PreToolUse", "PostToolUse"]);

// Antigravity CLI/ACP 1.5+ maps view_file -> read_file, replace_file_content -> edit_file,
// write_to_file -> write_file, and drops find_by_name/list_dir/grep_search/read_url_content.
// Including run_command on Glob/Grep/WebFetch keeps read-only agents able to run rg/find/ls/curl
// in sandboxed mode while retaining the legacy IDE tool names.
export const AGY_TOOL_MAP = {
  Bash: ["run_command", "manage_task"],
  Edit: ["replace_file_content"],
  Write: ["write_to_file"],
  MultiEdit: ["multi_replace_file_content"],
  Agent: ["invoke_subagent"],
  Task: ["invoke_subagent"],
  Read: ["view_file"],
  Glob: ["find_by_name", "list_dir", "run_command"],
  Grep: ["grep_search", "run_command"],
  WebFetch: ["read_url_content", "run_command"],
  WebSearch: ["search_web"],
  AskUserQuestion: ["ask_question"],
  ToolSearch: ["call_mcp_tool", "list_resources", "read_resource"],
  EnterPlanMode: null,
  ExitPlanMode: null,
  NotebookEdit: null,
  TodoWrite: null,
};

// Match BOTH modern Antigravity CLI/App/ACP tool names (write_file, edit_file, read_file)
// and legacy IDE names (write_to_file, replace_file_content, multi_replace_file_content, view_file).
const AGY_HOOK_MATCHER_MAP = {
  Bash: ["run_command"],
  Read: ["read_file", "view_file"],
  Write: ["write_file", "write_to_file"],
  Edit: ["edit_file", "replace_file_content", "multi_replace_file_content"],
  MultiEdit: ["edit_file", "multi_replace_file_content"],
  Glob: ["find_by_name", "list_dir"],
  Grep: ["grep_search"],
  WebFetch: ["read_url_content"],
  WebSearch: ["search_web"],
  Agent: ["invoke_subagent"],
  Task: ["invoke_subagent"],
  AskUserQuestion: ["ask_question"],
  EnterPlanMode: null,
  ExitPlanMode: null,
  NotebookEdit: null,
  TodoWrite: null,
};

const SHELL_TOOL_RE = /^Bash(\(|$)|^\*$/;
const SIMPLE_HOOK_RE =
  /^\s*(?:bash|node)\s+(?:"?\$?\{?CLAUDE_PROJECT_DIR\}?"?\/)?(\.claude\/[\w./-]+\.(?:sh|mjs|js|cjs))\s*$/;
const code = (s) => `\`${s}\``;
const shSingle = (s) => `'${s.replace(/'/g, `'\\''`)}'`;
const asList = (v) =>
  Array.isArray(v) ? v : typeof v === "string" && v ? v.split(",").map((s) => s.trim()).filter(Boolean) : [];

export function mapAntigravityAgentTools(claudeTools, file, generator, failures) {
  if (claudeTools === null || claudeTools.includes("*")) return null;
  const out = [];
  const add = (t) => {
    if (!out.includes(t)) out.push(t);
  };
  for (const raw of claudeTools) {
    const bare = raw.replace(/\(.*$/, "").trim();
    if (/^mcp__/.test(bare)) {
      add("call_mcp_tool");
      continue;
    }
    if (!Object.hasOwn(AGY_TOOL_MAP, bare)) {
      failures.push(`${file}: tool "${bare}" has no Antigravity mapping. Add it to AGY_TOOL_MAP in ${generator}.`);
      continue;
    }
    for (const mapped of AGY_TOOL_MAP[bare] ?? []) add(mapped);
  }
  add("send_message");
  return out;
}

export function generateAntigravityAgents({ agentSources, emit, failures, generator, syncCmd }) {
  for (const { file, fileName, data, body, tools } of agentSources) {
    const agyTools = mapAntigravityAgentTools(tools, file, generator, failures);
    const hasExplicitBash =
      data.permissionMode !== "plan" && (tools === null || tools.some((t) => SHELL_TOOL_RE.test(t)));
    const canRunShell = agyTools === null || agyTools.includes("run_command");
    const readOnlyShell = canRunShell && !hasExplicitBash;

    const fm = [
      "---",
      `name: ${data.name}`,
      `description: ${JSON.stringify(data.description)}`,
      "subagent: true",
      "mainAgent: true",
    ];
    if (AGY_MODEL_MAP[data.model]) fm.push(`model: ${AGY_MODEL_MAP[data.model]}`);
    fm.push(`commandExecutionPolicy: ${canRunShell ? "sandbox" : '"off"'}`);
    if (agyTools) {
      fm.push("tools:");
      for (const t of agyTools) fm.push(`  - ${t}`);
    }
    const agentSkills = asList(data.skills);
    if (agentSkills.length) {
      fm.push("skills:");
      for (const s of agentSkills) fm.push(`  - ${s.includes("/") ? s : `skills/${s}`}`);
    }
    fm.push("---");

    const notes = [
      "Antigravity notes (generated):",
      `- You are the Antigravity port of ${code(file)}; ${code("AGENTS.md")} and ${code(".agents/rules/")} apply.`,
      `- Tool names above are Claude Code's. Map them to Antigravity tools (${code("read_file")}/${code("view_file")}, ${code("edit_file")}/${code("replace_file_content")}, ${code("write_file")}/${code("write_to_file")}, ${code("run_command")}, ${code("invoke_subagent")}).`,
    ];
    if (tools?.length) {
      notes.push(`- Claude Code limits you to: ${tools.join(", ")}. Stay within that scope (including any command-prefix limits).`);
    }
    if (readOnlyShell) {
      notes.push(
        `- ${code("run_command")} is granted solely for read-only search/fetch (${code("rg")}, ${code("find")}, ${code("ls")}, ${code("git status/log/diff")}, ${code("curl -fsSL")}) because Antigravity CLI/ACP omits standalone Glob/Grep/WebFetch tools; never edit files or run state-changing commands.`,
      );
    }
    if (data.memory === "project") {
      notes.push(
        `- Read ${code(`.claude/agent-memory/${fileName}/MEMORY.md`)} (if it exists) and the shared files in ${code(".claude/agent-memory/")} before starting.`,
      );
    }
    if (data.isolation === "worktree") {
      notes.push(
        `- Claude Code gives you an isolated git worktree. When spawned via ${code("invoke_subagent")}, use ${code('Workspace: "branch"')} when isolated checkout is needed; otherwise edit only the files you were assigned.`,
      );
    }

    const header = `<!-- GENERATED by ${generator} from ${file}. Do not edit; run ${syncCmd}. -->`;
    emit(`.agents/agents/${fileName}.md`, `${fm.join("\n")}\n\n${header}\n\n${body.trim()}\n\n${notes.join("\n")}\n`);
  }
}

export function generateAntigravityRules({ rules, emit, generator, syncCmd, includeAlwaysOn = false }) {
  let count = 0;
  for (const r of rules) {
    if (r.paths.length === 0 && !includeAlwaysOn) continue;
    const fileName = r.path.split("/").pop();
    const fm = [
      "---",
      `trigger: ${r.paths.length ? "glob" : "always_on"}`,
      `description: ${JSON.stringify(r.description || fileName.replace(/\.md$/, ""))}`,
    ];
    if (r.paths.length) fm.push(`globs: ${JSON.stringify(r.paths.join(", "))}`);
    fm.push("---");
    const prefix = `${fm.join("\n")}\n\n<!-- GENERATED by ${generator} from ${r.path}. Do not edit; run ${syncCmd}. -->\n\n`;
    let ruleOut = `${prefix}${r.body.trim()}\n`;
    if (Buffer.byteLength(ruleOut, "utf8") > AGY_SKILL_CEILING) {
      const tail = `\n\n> **Continued:** Read ${code(r.path)} in full for the remaining sections of this rule.\n`;
      const budget = AGY_SKILL_CEILING - Buffer.byteLength(prefix, "utf8") - Buffer.byteLength(tail, "utf8") - 64;
      let cut = r.body.trim().slice(0, Math.max(1024, budget));
      while (Buffer.byteLength(cut, "utf8") > budget && cut.length > 1024) cut = cut.slice(0, cut.length - 256);
      const nl = cut.lastIndexOf("\n## ");
      ruleOut = `${prefix}${cut.slice(0, nl > cut.length * 0.5 ? nl : cut.length).trimEnd()}${tail}`;
    }
    emit(`.agents/rules/${fileName}`, ruleOut);
    count++;
  }
  return count;
}

export function generateAntigravityHooks({ settings, bellRe, emit, failures }) {
  const group = { enabled: true };
  const agyNotCarried = [];
  let mirrored = 0;
  let needsPreInvocationQueue = false;
  let sawBell = false;

  // Antigravity runs hooks with `.agents/` as cwd via `sh -c` (Unix) and `cmd /c` (Windows).
  // A relative `../.claude/scripts/_antigravity-hook.sh` avoids POSIX `$(...)` expansion,
  // which cmd.exe passes literally and silently fails open on Windows.
  const adapterBase = "bash ../.claude/scripts/_antigravity-hook.sh";
  const buildAdapterCmd = (event, rawCmd) => {
    if (!rawCmd) return `${adapterBase} ${event}`;
    const simple = rawCmd.match(SIMPLE_HOOK_RE)?.[1];
    if (simple) return `${adapterBase} ${event} ${simple}`;
    if (/\.claude\//.test(rawCmd)) return `${adapterBase} ${event} --eval ${shSingle(rawCmd)}`;
    return null;
  };

  const addToolHook = (event, matcher, entry, prepend = false) => {
    if (!group[event]) group[event] = [];
    let target = group[event].find((g) => g.matcher === matcher);
    if (!target) {
      target = { matcher, hooks: [] };
      group[event].push(target);
    }
    if (prepend) target.hooks.unshift(entry);
    else target.hooks.push(entry);
  };

  for (const [event, blocks] of Object.entries(settings.hooks ?? {})) {
    for (const block of blocks) {
      for (const handler of block.hooks ?? []) {
        const label = `${event}${block.matcher ? ` [${block.matcher}]` : ""}: ${handler.command ?? handler.type}`;
        if ((event === "Stop" || event === "Notification" || event === "SubagentStop") && bellRe.test((handler.command ?? "").trim())) {
          sawBell = true;
          continue;
        }
        if (!AGY_EVENTS.has(event)) {
          agyNotCarried.push(`${label} -- Antigravity has no ${event} hook event.`);
          continue;
        }
        if (handler.type !== "command") {
          agyNotCarried.push(`${label} -- Antigravity runs only command hooks (type "${handler.type}").`);
          continue;
        }

        let matcher = block.matcher;
        if (AGY_TOOL_EVENTS.has(event) && matcher && matcher !== "*") {
          const tokens = /^[\w, |\-]+$/.test(matcher) ? matcher.split(/\s*[,|]\s*/) : matcher.split("|");
          const mapped = [];
          // Lazy calls all share one name. An MCP server/tool restriction would
          // have to inspect ServerName and ToolName inside the hook itself.
          const allMcp = (t) => /^\^?mcp__\.\*(?:__\.\*)?\$?$/.test(t);
          if (tokens.some((t) => t.includes("mcp__") && !allMcp(t))) {
            failures.push(
              `.claude/settings.json: ${event} MCP matcher "${matcher}" cannot preserve its scope in Antigravity. ` +
                "Lazy calls share call_mcp_tool. Use mcp__.* only with a hook that checks the server and tool.",
            );
            continue;
          }
          for (const t of tokens) {
            if (allMcp(t)) mapped.push("call_mcp_tool", "mcp_.*");
            else if (!Object.hasOwn(AGY_HOOK_MATCHER_MAP, t)) {
              failures.push(
                `.claude/settings.json: ${event} matcher token "${t}" has no Antigravity mapping. Add it to AGY_HOOK_MATCHER_MAP in scripts/antigravity-format.mjs.`,
              );
            } else if (AGY_HOOK_MATCHER_MAP[t]) {
              mapped.push(...AGY_HOOK_MATCHER_MAP[t]);
            }
          }
          if (mapped.length === 0) {
            agyNotCarried.push(`${label} -- Antigravity has no hookable ${tokens.join("/")} tool.`);
            continue;
          }
          matcher = [...new Set(mapped)].join("|");
        }

        const command = buildAdapterCmd(event, handler.command ?? "");
        if (!command) {
          agyNotCarried.push(`${label} -- inline command without a .claude/ script path is not wrapped for Antigravity.`);
          continue;
        }

        const timeout = typeof handler.timeout === "number" ? handler.timeout : 30;
        const entry = { type: "command", command, timeout };

        if (AGY_TOOL_EVENTS.has(event)) {
          needsPreInvocationQueue = true;
          addToolHook(event, matcher || "*", entry);
        } else {
          if (!group[event]) group[event] = [];
          group[event].push(entry);
        }
        mirrored++;
      }
    }
  }

  // Mechanically enforce .claude/settings.json permissions.deny rules on PreToolUse.
  const denyRules = Array.isArray(settings.permissions?.deny) ? settings.permissions.deny : [];
  if (denyRules.length > 0) {
    const denyEntry = () => ({ type: "command", command: `${adapterBase} PreToolUse --enforce-deny`, timeout: 10 });
    if (denyRules.some((r) => /^Bash\(/.test(r))) {
      addToolHook("PreToolUse", "run_command", denyEntry(), true);
      mirrored++;
    }
    if (denyRules.some((r) => /^(?:Edit|Write|Read)\(/.test(r))) {
      addToolHook(
        "PreToolUse",
        "write_file|write_to_file|edit_file|replace_file_content|multi_replace_file_content",
        denyEntry(),
        true,
      );
      mirrored++;
    }
    if (denyRules.some((r) => /^Read\(/.test(r))) {
      addToolHook("PreToolUse", "read_file|view_file", denyEntry(), true);
      mirrored++;
    }
  }

  if (needsPreInvocationQueue) {
    group.PreInvocation = [{ type: "command", command: `${adapterBase} PreInvocation`, timeout: 10 }];
  }
  if (sawBell) {
    agyNotCarried.push("Stop/Notification terminal bell -- Antigravity hooks require JSON on stdout.");
  }

  const ordered = { enabled: true };
  for (const k of ["SessionStart", "PreInvocation", "PreToolUse", "PostToolUse", "Stop"]) {
    if (group[k]) ordered[k] = group[k];
  }

  emit(".agents/hooks.json", `${JSON.stringify({ "claude-code-bootstrap": ordered }, null, 2)}\n`);
  return { mirrored, agyNotCarried };
}

export function generateAntigravityReadme({ summary, agyNotCarried, emit, generator, syncCmd }) {
  const docNote = summary.agentsMdBytes !== undefined ? `AGENTS.md ${summary.agentsMdBytes} B` : "existing AGENTS.md preserved";
  const lines = [
    "# Antigravity configuration (generated)",
    "",
    `Everything generated under ${code(".agents/")} comes from ${code(".claude/")} via ${code(generator)}.`,
    "Edit the Claude source, never these generated files, then run:",
    "",
    "```bash",
    syncCmd,
    "```",
    "",
    "| Claude Code source | Antigravity output |",
    "|---|---|",
    `| ${code(".claude/skills/<name>/**")} | ${code(".agents/skills/<name>/**")} (${code("SKILL.md")} <= ${AGY_SKILL_CEILING} B) |`,
    `| ${code(".claude/agents/<name>.md")} | ${code(".agents/agents/<name>.md")} |`,
    `| ${code(".claude/rules/*.md")} | ${code(".agents/rules/*.md")} (${code("glob")} / ${code("always_on")}) |`,
    `| ${code(".claude/settings.json")} hooks + deny rules | ${code(".agents/hooks.json")} via ${code(".claude/scripts/_antigravity-hook.sh")} |`,
    "",
    `Current output: ${summary.skills} skills, ${summary.agents} agents, ${summary.rules} rules, ${summary.agyHooks} hook handlers (${docNote}).`,
    "",
    "## How the Antigravity bridge works",
    "",
    `- **Models.** Claude tiers map to Antigravity tiers: ${Object.entries(AGY_MODEL_MAP).map(([k, v]) => `${code(k)} -> ${code(v)}`).join(", ")}.`,
    `- **Command sandbox.** Agents needing shell or CLI search/fetch (${code("Bash")}, ${code("Glob")}, ${code("Grep")}, ${code("WebFetch")}) get ${code("commandExecutionPolicy: sandbox")}; agents needing none get ${code('commandExecutionPolicy: "off"')}.`,
    `- **Hooks adapter (${code("_antigravity-hook.sh")}).** Antigravity runs hooks with ${code(".agents/")} as cwd via ${code("sh -c")} (Unix) or ${code("cmd /c")} (Windows), so commands invoke ${code("bash ../.claude/scripts/_antigravity-hook.sh")} without POSIX ${code("$(...)")}. The adapter handles both modern CLI/ACP tool names (${code("write_file")}, ${code("edit_file")}, ${code("read_file")} with ${code("Path")}) and legacy IDE names (${code("write_to_file")}, ${code("replace_file_content")}, ${code("view_file")} with ${code("TargetFile")}/${code("AbsolutePath")}), reads top-level ${code("cwd")}, enforces ${code(".claude/settings.json")} ${code("permissions.deny")} via ${code("--enforce-deny")}, converts ${code("exit 2")} + stderr into ${code('{"decision":"deny","reason":"..."}')} (exit 0), and flushes queued ${code("PreToolUse")}/${code("PostToolUse")} advice once on the next ${code("PreInvocation")} as ${code("systemMessage")}.`,
  ];
  if (agyNotCarried.length) {
    lines.push("", "## Not carried over to Antigravity", "");
    for (const n of agyNotCarried) lines.push(`- ${n}`);
  }
  emit(".agents/README.md", `${lines.join("\n")}\n`);
}

export function splitOversizedSkill(target, prefix, body) {
  const full = `${prefix}${body.trim()}\n`;
  if (Buffer.byteLength(full, "utf8") <= AGY_SKILL_CEILING) return { skillMd: full, overflow: null };
  const refRel = "references/antigravity-overflow.md";
  const tail = `\n\n> **Continued:** Read ${code(`${target}/${refRel}`)} in full for the remaining sections of this skill before proceeding.\n`;
  const budget = AGY_SKILL_CEILING - Buffer.byteLength(prefix, "utf8") - Buffer.byteLength(tail, "utf8") - 64;
  let cut = body.trim().slice(0, Math.max(1024, budget));
  while (Buffer.byteLength(cut, "utf8") > budget && cut.length > 1024) {
    cut = cut.slice(0, Math.max(1024, cut.length - 256));
  }
  const nl = cut.lastIndexOf("\n## ");
  const para = cut.lastIndexOf("\n\n");
  cut = cut.slice(0, nl > cut.length * 0.5 ? nl : para > cut.length * 0.5 ? para : cut.length).trimEnd();
  const rest = body.trim().slice(cut.length).trimStart();
  return { skillMd: `${prefix}${cut}${tail}`, overflow: { path: `${target}/${refRel}`, content: `${rest}\n` } };
}
