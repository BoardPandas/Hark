#!/usr/bin/env node
//
// check-docs-sync.test.mjs -- the drift guard's version-bump exemption must be
// exactly that narrow. Too broad and real manifest changes (a new workspace
// member, a toolchain floor) slip past the guard silently; too narrow and it
// fails every commit again, because every commit bumps the version.
//
// Run: node --test scripts/check-docs-sync.test.mjs

import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { loadHistory } from "./docs-sync-history.mjs";
import { isVersionOnlyDiff } from "./docs-sync-version-only.mjs";
import { gitFixtureEnv } from "./git-fixture-env.mjs";

const cargoBump = `diff --git a/Cargo.toml b/Cargo.toml
index 1111111..2222222 100644
--- a/Cargo.toml
+++ b/Cargo.toml
@@ -26 +26 @@ license = "MIT"
-version = "0.48.0"
+version = "0.49.0"
`;

const packageBump = `--- a/package.json
+++ b/package.json
@@ -3 +3 @@
-  "version": "0.48.0",
+  "version": "0.49.0",
`;

test("a workspace version bump is version-only", () => {
	assert.equal(isVersionOnlyDiff("Cargo.toml", cargoBump), true);
	assert.equal(isVersionOnlyDiff("Cargo.toml", cargoBump.replaceAll("\n", "\r\n")), true);
});

test("a package.json version bump is version-only", () => {
	assert.equal(isVersionOnlyDiff("package.json", packageBump), true);
});

test("a bump plus any other manifest change is a real change", () => {
	const withMember = `${cargoBump}@@ -12,0 +13 @@
+    "crates/hark-meeting",
`;
	assert.equal(isVersionOnlyDiff("Cargo.toml", withMember), false);
	const withMsrv = `${cargoBump}@@ -30 +30 @@
-rust-version = "1.97"
+rust-version = "1.98"
`;
	assert.equal(isVersionOnlyDiff("Cargo.toml", withMsrv), false);
});

test("only the release-version files are ever exempt", () => {
	const crateManifest = cargoBump.replaceAll("Cargo.toml", "crates/hark-audio/Cargo.toml");
	assert.equal(isVersionOnlyDiff("crates/hark-audio/Cargo.toml", crateManifest), false);
	assert.equal(isVersionOnlyDiff("Cargo.lock", cargoBump), false);
});

test("an indented or non-semver version line is not the release version", () => {
	const depVersion = `--- a/Cargo.toml
+++ b/Cargo.toml
@@ -40 +40 @@
-  version = "0.62.2"
+  version = "0.63.0"
`;
	assert.equal(isVersionOnlyDiff("Cargo.toml", depVersion), false);
});

test("an empty diff is not a version bump", () => {
	assert.equal(isVersionOnlyDiff("Cargo.toml", ""), false);
	assert.equal(isVersionOnlyDiff("Cargo.toml", "--- a/Cargo.toml\n+++ b/Cargo.toml\n"), false);
});

// The guard reads history once and answers from memory, so its answers must be
// git's own. The repo built here has the cases where `git log -- <path>` is not
// simply "every commit that touched it": a side branch whose change the merge
// threw away, the same change made on both sides, a merge that edits a file
// itself, and a branch older than the baseline.
let repo;
let baseline;
let clock = 1_700_000_000;

const env = {
	...gitFixtureEnv(),
	GIT_AUTHOR_NAME: "t",
	GIT_AUTHOR_EMAIL: "t@example.invalid",
	GIT_COMMITTER_NAME: "t",
	GIT_COMMITTER_EMAIL: "t@example.invalid",
};
const git = (...args) => {
	const date = `${clock} +0000`;
	return execFileSync("git", ["-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false", ...args], {
		cwd: repo,
		encoding: "utf8",
		env: { ...env, GIT_AUTHOR_DATE: date, GIT_COMMITTER_DATE: date },
	}).trim();
};
const write = (files) => {
	for (const [name, text] of Object.entries(files)) writeFileSync(join(repo, name), `${text}\n`);
	git("add", "-A");
};
const commit = (files) => {
	clock += 60;
	write(files);
	git("commit", "-q", "--allow-empty", "-m", "c");
	return git("rev-parse", "HEAD");
};
/** Merge `branch`, with `files` as the result whatever git would have chosen. */
const merge = (branch, files = {}) => {
	clock += 60;
	git("merge", "-q", "--no-ff", "--no-commit", "-s", "ours", branch);
	write(files);
	git("commit", "-q", "-m", "m");
};

before(() => {
	repo = mkdtempSync(join(tmpdir(), "docs-sync-history-"));
	git("init", "-q", "-b", "main");
	commit({ a: 0, b: 0, c: 0, d: 0, old: 0 });
	git("branch", "stale");
	baseline = commit({ a: 1 });

	git("checkout", "-q", "-b", "side");
	commit({ b: "side", c: "same" });
	commit({ d: "side" });
	git("checkout", "-q", "main");
	commit({ c: "same" });
	commit({ a: 2 });
	merge("side", { d: "side" }); // b's side change is thrown away, c agrees, d is taken
	commit({ b: "after" });

	git("checkout", "-q", "stale");
	commit({ old: "stale", a: "stale" });
	git("checkout", "-q", "main");
	merge("stale", { old: "stale", a: "neither side", added: "by the merge" });
	commit({});
	commit({ d: "last" });
});
after(() => rmSync(repo, { recursive: true, force: true }));

// loadHistory starts its own git children. Give them the same environment as
// the fixture builder for the lifetime of this test only.
const fixtureHistory = (t, ref) => {
	t.mock.property(process, "env", env);
	return loadHistory(ref, { cwd: repo });
};

test("a path's commits are exactly what git log reports", (t) => {
	const { commitsTouching } = fixtureHistory(t, baseline);
	for (const path of ["a", "b", "c", "d", "old", "added", "missing"]) {
		const expected = git("log", "--format=%H", `${baseline}..HEAD`, "--", path);
		assert.deepEqual(commitsTouching(path), expected.split("\n").filter(Boolean), path);
	}
});

test("the fixture does exercise history simplification", () => {
	const log = (...flags) => git("log", "--format=%H", ...flags, `${baseline}..HEAD`, "--", "b");
	assert.notEqual(log(), log("--full-history"));
});

test("ancestry is exactly what git merge-base reports", (t) => {
	const { isAncestor } = fixtureHistory(t, baseline);
	const commits = git("rev-list", `${baseline}..HEAD`).split("\n");
	for (const older of commits) {
		for (const newer of commits) {
			const { status } = spawnSync("git", ["merge-base", "--is-ancestor", older, newer], {
				cwd: repo,
				env,
			});
			assert.ok(status === 0 || status === 1, `git merge-base failed (${status})`);
			assert.equal(isAncestor(older, newer), status === 0, `${older} ${newer}`);
		}
	}
});

test("a baseline at HEAD has no history", (t) => {
	const { commitsTouching } = fixtureHistory(t, "HEAD");
	assert.deepEqual(commitsTouching("a"), []);
});
