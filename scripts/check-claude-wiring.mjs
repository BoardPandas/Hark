#!/usr/bin/env node
/**
 * Claude wiring guard: fails when the .claude/ setup is silently non-functional.
 *
 * Hark's copy of the bootstrap guard uses only Node built-ins.
 * Run from the repository root with `node scripts/check-claude-wiring.mjs`.
 *
 * Exit 0 = pass (warnings allowed). Exit 1 = at least one error.
 *
 * NOTE ON DURABILITY: checks 1 and 3 encode Claude Code's frontmatter and hook-matcher
 * contract as observed 2026-07-28. If that contract changes, this guard is what will
 * tell you, but update it deliberately rather than deleting the failing assertion.
 */
import { execFileSync } from "node:child_process";
import { globSync, readdirSync, readFileSync, realpathSync, statSync } from "node:fs";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";

const CLAUDE_DIR = ".claude";
const RULES_DIR = join(CLAUDE_DIR, "rules");
const SETTINGS = [join(CLAUDE_DIR, "settings.json"), join(CLAUDE_DIR, "settings.local.json")];
const ROOT_MD = "CLAUDE.md";

// Rough budget for text injected into EVERY session before the user types. Not a hard
// contract; it exists so growth is a deliberate decision rather than a slow accretion.
const ALWAYS_ON_TOKEN_WARN = 12_000;

const errors = [];
const warnings = [];
const notes = [];

const exists = (p) => {
	try {
		statSync(p);
		return true;
	} catch {
		return false;
	}
};
const read = (p) => {
	try {
		return readFileSync(p, "utf8");
	} catch {
		return null;
	}
};
const approxTokens = (bytes) => Math.round(bytes / 4);

if (!exists(CLAUDE_DIR)) {
	console.log("claude-wiring: no .claude/ directory; nothing to check.");
	process.exit(0);
}

/* ── 1 + 2: rule frontmatter and glob liveness ────────────────────────────── */

const ruleFiles = exists(RULES_DIR)
	? readdirSync(RULES_DIR)
			.filter((f) => f.endsWith(".md"))
			.map((f) => join(RULES_DIR, f))
	: [];

const alwaysOnRules = [];

for (const file of ruleFiles) {
	const text = read(file);
	if (text === null) continue;

	let front = null;
	if (text.startsWith("---")) {
		const end = text.indexOf("\n---", 3);
		if (end !== -1) front = text.slice(3, end);
	}

	if (front && /^\s*(globs|alwaysApply)\s*:/m.test(front)) {
		errors.push(
			`${file}: uses Cursor .mdc keys (globs:/alwaysApply:). Claude Code ignores them, so ` +
				`this file loads in EVERY session -- the opposite of alwaysApply:false. Use paths:.`,
		);
		alwaysOnRules.push(file);
		continue;
	}

	// Parse paths line by line. JavaScript has no \Z anchor, so a multiline
	// pattern relying on it can silently miss the last field.
	const frontLines = front ? front.split("\n") : [];
	const pathsIdx = frontLines.findIndex((l) => /^paths\s*:/.test(l));
	if (pathsIdx === -1) {
		// No paths: key at all -> unconditional load. Legitimate for genuinely global
		// rules, so this is a note, not an error. It still counts toward the budget.
		alwaysOnRules.push(file);
		continue;
	}

	const globs = [];
	for (const line of frontLines.slice(pathsIdx + 1)) {
		const t = line.trim();
		if (t.startsWith("- ")) {
			globs.push(t.slice(2).trim().replace(/^["']|["']$/g, ""));
		} else if (t !== "" && !t.startsWith("#")) {
			break; // next top-level key ends the list
		}
	}

	if (globs.length === 0) {
		errors.push(`${file}: has a paths: key with no entries, so it never loads.`);
		continue;
	}

	for (const g of globs) {
		let hits = 0;
		try {
			hits = globSync(g, { exclude: (p) => p.includes("node_modules") }).length;
		} catch {
			warnings.push(`${file}: glob ${JSON.stringify(g)} could not be evaluated.`);
			continue;
		}
		if (hits === 0) {
			errors.push(
				`${file}: glob ${JSON.stringify(g)} matches 0 files, so that path never triggers ` +
					`the rule. Fix the glob or drop it.`,
			);
		}
	}
}

/* ── 3 + 5: hook matchers and silenced hooks ──────────────────────────────── */

// Keep adjacent quoted and unquoted pieces together (e.g. "$CLAUDE_PROJECT_DIR"/scripts/x.sh).
// Inspect static operands and assignments only, without executing any shell expressions.
const HOOK_WORD = /(?:^|[\s=;&|<>])((?:[^\s=;&|<>"']|"[^"]*"|'[^']*')+)/g;
const HOOK_PATH = /^(\$(?:CLAUDE_PROJECT_DIR|\{CLAUDE_PROJECT_DIR\})\/)?(?:\.\/)?((?:\.claude|scripts)\/.+)$/;
const SCRIPT_FILE = /\.(?:sh|bash|mjs|cjs|js|ts|py|rb|ps1|cmd|bat)$/i;
const TOOL_RULE = /(?:^|[|,])\s*(?:Bash|Read|Write|Edit|MultiEdit|Glob|Grep|WebFetch|WebSearch|Agent|Skill|Task|Tool)\((?!\?)/;

function checkHookPaths(cmd, label) {
	for (const [, word] of cmd.matchAll(HOOK_WORD)) {
		const match = word.replace(/["']/g, "").match(HOOK_PATH);
		if (!match) continue;
		const [, anchor, path] = match;
		if (!anchor || word.startsWith("'$")) {
			errors.push(
				`${label} hook calls ${path} by a cwd-relative or literal path. ` +
					`A hook runs in the session's current directory. Write it as "$CLAUDE_PROJECT_DIR"/${path}.`,
			);
		} else if (SCRIPT_FILE.test(path) && !statSync(path, { throwIfNoEntry: false })?.isFile()) {
			errors.push(`${label} hook script ${path} does not exist or is not a file.`);
		}
	}
}

function checkMatcher(matcher, label) {
	if (matcher === undefined || matcher === "*" || matcher === "") return;
	if (typeof matcher !== "string") {
		errors.push(`${label} matcher must be a string.`);
		return;
	}
	// A permission rule can also compile as a regex. Keep the specific diagnostic
	// for Tool(pattern), while allowing groups in e.g. ^mcp__my-server__(read|list)$.
	if (TOOL_RULE.test(matcher)) {
		errors.push(
			`${label} matcher ${JSON.stringify(matcher)} uses Tool(pattern) permissions syntax. ` +
				"Match the tool name and put argument filters in the handler's if field.",
		);
		return;
	}
	try {
		new RegExp(matcher);
	} catch (err) {
		errors.push(`${label} matcher is an invalid regular expression (${err.message}).`);
	}
}

for (const settingsPath of SETTINGS) {
	const raw = read(settingsPath);
	if (raw === null) continue;
	let cfg;
	try {
		cfg = JSON.parse(raw);
	} catch (err) {
		errors.push(`${settingsPath}: invalid JSON (${err.message}).`);
		continue;
	}

	for (const [event, blocks] of Object.entries(cfg.hooks ?? {})) {
		for (const block of blocks ?? []) {
			const label = `${settingsPath}: ${event}`;
			checkMatcher(block.matcher, label);
			for (const h of block.hooks ?? []) {
				const cmd = h.command ?? "";
				checkHookPaths(cmd, label);
				if (/2>\s*\/dev\/null/.test(cmd) && /\|\|\s*true/.test(cmd)) {
					warnings.push(
						`${settingsPath}: ${event} hook silences both stderr and exit code ` +
							`(${cmd.slice(0, 48)}...). If it breaks you will never find out. ` +
							`Let it fail loudly, or log to a file.`,
					);
				}
			}
		}
	}
}

/* ── 4: always-on context weight ──────────────────────────────────────────── */

// Use one inventory for the token estimate and hard byte limits. Resolve imports
// beside their source. Breadth-first traversal counts shared and cyclic imports
// once, even when the same file is reachable at several depths.
const CLAUDE_MD_CEILING = 16 * 1024;
const ALWAYS_ON_CEILING = 20 * 1024;
const instructions = [ROOT_MD, join(CLAUDE_DIR, ROOT_MD)].filter(exists);
const queue = [...instructions, ...alwaysOnRules].map((file) => ({ file, depth: 0 }));
const budget = new Map();

function* imports(text) {
	let fence = null;
	for (const line of text.split(/\r?\n/)) {
		const marker = line.match(/^ {0,3}(`{3,}|~{3,})/);
		if (marker) {
			if (!fence) fence = marker[1];
			else if (marker[1].startsWith(fence)) fence = null;
			continue;
		}
		if (fence) continue;
		const prose = line.replace(/(`+).*?\1/g, "");
		for (const [, path] of prose.matchAll(/(?:^|\s)@((?:\\ |[^\s"'`\\])+)/g)) {
			yield path.replaceAll("\\ ", " ").replace(/[.,;:!?)]*$/, "");
		}
	}
}

for (const { file, depth } of queue) {
	if (budget.has(file)) continue;
	const text = read(file);
	if (text === null) {
		errors.push(`${file}: cannot read always-on instructions.`);
		continue;
	}
	const size = Buffer.byteLength(text);
	budget.set(file, size);
	if (instructions.includes(file) && size > CLAUDE_MD_CEILING) {
		errors.push(
			`${file} is ${size} bytes (~${approxTokens(size)} tok), over the ${CLAUDE_MD_CEILING}-byte ceiling. ` +
				"Move detail down into docs and keep pointers up here.",
		);
	}
	if (depth === 4) continue;
	for (const path of imports(text)) {
		const source = resolve(dirname(file), path);
		if (!statSync(source, { throwIfNoEntry: false })?.isFile()) {
			errors.push(`${file}: @import target ${path} does not exist or is not a file.`);
			continue;
		}
		const target = relative(process.cwd(), realpathSync(source));
		if (isAbsolute(target) || target === ".." || target.startsWith(`..${sep}`)) {
			errors.push(`${file}: @import target ${path} is outside this checkout.`);
		} else {
			queue.push({ file: target, depth: depth + 1 });
		}
	}
}

const alwaysOnBytes = [...budget.values()].reduce((sum, size) => sum + size, 0);
const alwaysOnTokens = approxTokens(alwaysOnBytes);
if (alwaysOnBytes > ALWAYS_ON_CEILING) {
	errors.push(
		`Always-on context is ${alwaysOnBytes} bytes (~${alwaysOnTokens} tok), over the ` +
			`${ALWAYS_ON_CEILING}-byte ceiling. Above this, individual rules stop being salient regardless of wording.`,
	);
}
if (alwaysOnTokens > ALWAYS_ON_TOKEN_WARN) {
	const largest = [...budget].sort((a, b) => b[1] - a[1]).slice(0, 3);
	warnings.push(
		`always-on context is ~${alwaysOnTokens} tokens (budget ${ALWAYS_ON_TOKEN_WARN}). ` +
			`Every unscoped file competes with every other for attention. Largest: ` +
			largest.map(([f, b]) => `${f} (~${approxTokens(b)})`).join(", "),
	);
}
notes.push(`always-on: ~${alwaysOnTokens} tokens across ${budget.size} file(s)`);
notes.push(`rules: ${ruleFiles.length} total, ${alwaysOnRules.length} load in every session`);

/* ── 9: each skill declares a model or inherits its forked agent's model ──── */

function field(text, key) {
	const front = text.match(/^---\r?\n([\s\S]*?)\r?\n---/)?.[1] ?? "";
	const value = front.match(new RegExp(`^${key}[ \\t]*:(.*)$`, "m"))?.[1];
	return value?.replace(/#.*/, "").trim().replace(/^["']|["']$/g, "");
}

function* skillFiles(dir) {
	if (!exists(dir)) return;
	for (const entry of readdirSync(dir, { withFileTypes: true })) {
		const file = join(dir, entry.name);
		if (entry.isDirectory()) {
			if (entry.name !== "node_modules" && entry.name !== "worktrees") yield* skillFiles(file);
		} else if (entry.name === "SKILL.md") yield file;
	}
}

const agents = new Map();
const agentDir = join(CLAUDE_DIR, "agents");
if (exists(agentDir)) {
	for (const name of readdirSync(agentDir)) {
		if (name.endsWith(".md")) {
			agents.set(name.slice(0, -3), field(readFileSync(join(agentDir, name), "utf8"), "model"));
		}
	}
}
const skills = [...skillFiles(join(CLAUDE_DIR, "skills"))];
notes.push(`skills: ${skills.length} checked`);
for (const file of skills) {
	const text = readFileSync(file, "utf8");
	const model = field(text, "model");
	const agent = field(text, "agent");
	if (agent && field(text, "context") !== "fork") {
		errors.push(`${file}: agent: ${agent} requires context: fork. For an inline skill, remove agent: and set model:.`);
	} else if (agent && !agents.has(agent)) {
		errors.push(`${file}: binds agent: ${agent}, which does not exist in .claude/agents/.`);
	} else if (!model && !agent) {
		errors.push(`${file}: declares no model: and binds no agent:. Add model: or bind agent: with context: fork.`);
	} else if (!model && !agents.get(agent)) {
		errors.push(`${file}: inherits its model from agent: ${agent}, but that agent declares no model: either.`);
	}
}

// ------------------------------ 10: the review policy must exist and be whole
// Check the headings because an empty REVIEW.md passes an existence check.
{
  const reviewPath = `${process.cwd()}/REVIEW.md`;
  let reviewText = null;
  try {
    reviewText = readFileSync(reviewPath, "utf8");
  } catch {
    reviewText = null;
  }
  if (reviewText === null) {
    errors.push(
      "REVIEW.md is missing. Review policy has to be version-controlled, or every reviewer " +
        "applies a different bar and nothing says so. Copy it from the bootstrap template.",
    );
  } else {
    const required = [
      [/^##\s+Passes\s*$/m, "## Passes (what review covers)"],
      [/^##\s+What\s+"?Important"?\s+means\s+here\s*$/im, '## What "Important" means here (severity bar)'],
      [/^##\s+Cap\s+the\s+nits\s*$/im, "## Cap the nits (nit budget)"],
      [/^##\s+Do\s+not\s+report\s*$/im, "## Do not report (exclusions)"],
    ];
    for (const [re, what] of required) {
      if (!re.test(reviewText)) {
        errors.push(
          `REVIEW.md is missing the section "${what}". A review policy without it leaves the ` +
            "question unanswered, which is the same as having no policy for it.",
        );
      }
    }
  }
}

// ------------------- 11: no two tracked paths may differ only by letter case
// The Git index preserves both spellings even on a case-insensitive filesystem.
{
  let tracked = null;
  try {
    tracked = execFileSync("git", ["ls-files", "-z"], { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 })
      .split("\0")
      .filter(Boolean);
  } catch {
    notes.push("not a git checkout (or no git on PATH); case-collision check skipped.");
  }
  if (tracked) {
    const byFolded = new Map();
    for (const path of tracked) {
      const folded = path.toLowerCase();
      byFolded.set(folded, [...(byFolded.get(folded) ?? []), path]);
    }
    for (const paths of byFolded.values()) {
      if (paths.length > 1) {
        errors.push(
          `${paths.join(" and ")} differ only by case. On Windows and macOS they are one file, ` +
            "so every checkout shows one of them modified. Rename one.",
        );
      }
    }
  }
}

// --------------- 13: Antigravity .agents/hooks.json cross-platform & tool matchers
// Antigravity runs hook commands via `cmd /c` on Windows with `.agents/` as cwd, so
// POSIX `$(...)` or backtick command substitution passes literally and silently fails open.
// Antigravity CLI/ACP 1.5+ also uses `write_file`/`edit_file` (not legacy `write_to_file` /
// `replace_file_content`), so legacy-only matchers silently never fire there.
{
  const agyHooksPath = ".agents/hooks.json";
  if (exists(agyHooksPath)) {
    let agyHooks;
    try {
      agyHooks = JSON.parse(read(agyHooksPath) ?? "");
    } catch (e) {
      errors.push(`.agents/hooks.json is not valid JSON: ${e.message}`);
      agyHooks = null;
    }
    if (agyHooks && typeof agyHooks === "object") {
      const checkAgyCmd = (ctx, cmd) => {
        if (typeof cmd === "string" && (/\$\(/.test(cmd) || /`/.test(cmd))) {
          errors.push(
            `.agents/hooks.json: ${ctx} uses POSIX command substitution ($(...) or backticks), which ` +
              `Windows cmd /c passes literally so the hook silently fails open. Use a relative path ` +
              `from .agents/ (e.g. bash ../.claude/scripts/_antigravity-hook.sh).`,
          );
        }
      };
      for (const [groupName, cfg] of Object.entries(agyHooks)) {
        if (!cfg || typeof cfg !== "object") continue;
        for (const ev of ["SessionStart", "PreInvocation", "PostInvocation", "Stop"]) {
          for (const h of Array.isArray(cfg[ev]) ? cfg[ev] : []) {
            checkAgyCmd(`${groupName}.${ev}`, h?.command);
          }
        }
        for (const ev of ["PreToolUse", "PostToolUse"]) {
          for (const block of Array.isArray(cfg[ev]) ? cfg[ev] : []) {
            const m = block?.matcher ?? "";
            if (typeof m === "string" && m) {
              const tokens = m.split("|");
              if (tokens.includes("write_to_file") && !tokens.includes("write_file")) {
                errors.push(
                  `.agents/hooks.json: ${groupName}.${ev} matcher ${JSON.stringify(m)} matches legacy ` +
                    `write_to_file without write_file; Antigravity CLI/ACP 1.5+ uses write_file so this ` +
                    `hook silently never fires there.`,
                );
              }
              if (
                (tokens.includes("replace_file_content") || tokens.includes("multi_replace_file_content")) &&
                !tokens.includes("edit_file")
              ) {
                errors.push(
                  `.agents/hooks.json: ${groupName}.${ev} matcher ${JSON.stringify(m)} matches legacy ` +
                    `replace_file_content without edit_file; Antigravity CLI/ACP 1.5+ uses edit_file so ` +
                    `this hook silently never fires there.`,
                );
              }
            }
            for (const h of Array.isArray(block?.hooks) ? block.hooks : []) {
              checkAgyCmd(`${groupName}.${ev}[${m || "*"}]`, h?.command);
            }
          }
        }
      }
    }
  }
}

for (const n of notes) console.log(`claude-wiring: ${n}`);
for (const w of warnings) console.warn(`claude-wiring WARN: ${w}`);

if (errors.length === 0) {
	console.log("claude-wiring OK: rule scoping and hook matchers are functional.");
	process.exit(0);
}

console.error(`\nclaude-wiring FAILED: ${errors.length} error(s):`);
for (const e of errors) console.error(`  - ${e}`);
process.exit(1);
