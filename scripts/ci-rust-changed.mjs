#!/usr/bin/env node
/**
 * Tells ci.yml whether a push or pull request can affect the Rust jobs.
 *
 * Usage: node scripts/ci-rust-changed.mjs <base-sha> <head-sha>
 * Prints `rust=true` or `rust=false`, and appends it to $GITHUB_OUTPUT when set.
 *
 * FAILS OPEN. The list below names what is known NOT to reach a Rust build or
 * test; anything else, and any error or missing base, means `rust=true`. A new
 * folder therefore runs everything until someone decides otherwise. Files that
 * look unrelated but are not, and so must never be listed: `installer/hark.iss`
 * and `keys/` (hark-update reads both), `config/`, `packaging/` and
 * `scripts/package-macos.sh` (the macOS bundle step), and `ci.yml` and this
 * script, which decide what runs.
 *
 * Every commit bumps the release version in four files, so a bump alone does
 * not count as a change; see docs-sync-version-only.mjs, which the
 * documentation guard uses for the same reason.
 */
import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { isVersionOnlyDiff } from "./docs-sync-version-only.mjs";

const NOT_RUST = [
	/^(Docs|tasks|intent|design_handoff_hark_redesign|\.claude|\.agents)\//,
	/^\.github\/(workflows\/release\.yml|RELEASING\.md|dependabot\.yml)$/,
	/^scripts\/(?!ci-rust-changed\.)[^/]+\.mjs$/,
	/^(CHANGELOG|CHANGELOG-archive|README|REVIEW|CLAUDE|AGENTS|AGENT-REGISTRY|instructions)\.md$/,
];

// A registry crate's bump changes its checksum line too, so a lockfile diff made
// only of `version` lines can only be the workspace's own crates.
const isLockVersionOnly = (diff) => {
	const changed = diff
		.split(/\r?\n/)
		.filter((line) => /^[+-]/.test(line) && !/^(\+\+\+|---)( |$)/.test(line));
	return changed.length > 0 && changed.every((line) => /^[+-]version = "\d+\.\d+\.\d+"\r?$/.test(line));
};

/** True when a change to `path` could alter a Rust build or test. */
export const affectsRust = (path, diffOf) => {
	if (NOT_RUST.some((pattern) => pattern.test(path))) return false;
	if (path === "Cargo.lock") return !isLockVersionOnly(diffOf(path));
	if (path === "Cargo.toml" || path === "package.json") return !isVersionOnlyDiff(path, diffOf(path));
	return true;
};

const decide = (base, head) => {
	if (!/^[0-9a-f]{40}$/.test(base ?? "") || /^0+$/.test(base)) return [true, "no base commit to compare with"];
	const git = (...args) => execFileSync("git", args, { encoding: "utf8", maxBuffer: 1 << 28 });
	// -z and --no-renames: exact names, and a rename reports both of its ends.
	const paths = git("diff", "--name-only", "--no-renames", "-z", base, head).split("\0").filter(Boolean);
	const hit = paths.find((path) => affectsRust(path, (p) => git("diff", "--unified=0", base, head, "--", p)));
	return hit ? [true, hit] : [false, `${paths.length} changed file(s), none reach a Rust build`];
};

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
	let rust = true;
	let why;
	try {
		[rust, why] = decide(process.argv[2], process.argv[3] ?? "HEAD");
	} catch (error) {
		why = `could not compare: ${error.message.split("\n")[0]}`;
	}
	console.log(`rust=${rust} (${why})`);
	if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `rust=${rust}\n`);
}
