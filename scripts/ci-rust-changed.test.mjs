import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { affectsRust } from "./ci-rust-changed.mjs";
import { gitFixtureEnv } from "./git-fixture-env.mjs";

const never = () => assert.fail("no diff should be needed for this path");
const bump = (line) => () => `--- a/x\n+++ b/x\n@@ -1 +1 @@\n-${line("0.74.12")}\n+${line("0.74.13")}\n`;
const script = fileURLToPath(new URL("./ci-rust-changed.mjs", import.meta.url));

test("documentation, agent config and the release workflow do not need the Rust jobs", () => {
	for (const path of ["Docs/core/ARCHITECTURE.md", ".claude/rules/rust.md", "tasks/a.md", "CHANGELOG.md", ".github/workflows/release.yml", "scripts/check-docs-sync.mjs"]) {
		assert.equal(affectsRust(path, never), false, path);
	}
});

test("everything a crate compiles, reads or packages does", () => {
	for (const path of ["crates/hark-app/src/main.rs", "crates/hark-stt/README.md", "installer/hark.iss", "keys/release-mldsa87.pub", "config/default-config.toml", "packaging/macos/Info.plist", "scripts/package-macos.sh", ".github/workflows/ci.yml", "scripts/ci-rust-changed.mjs", ".cargo/audit.toml", "rust-toolchain.toml", "some-new-folder/file"]) {
		assert.equal(affectsRust(path, never), true, path);
	}
});

test("a release version bump alone does not", () => {
	assert.equal(affectsRust("Cargo.toml", bump((v) => `version = "${v}"`)), false);
	assert.equal(affectsRust("Cargo.lock", bump((v) => `version = "${v}"`)), false);
	assert.equal(affectsRust("package.json", bump((v) => `  "version": "${v}",`)), false);
});

test("a real manifest or dependency change does", () => {
	assert.equal(affectsRust("Cargo.toml", bump((v) => `edition = "${v}"`)), true);
	const dependency = () => '-version = "1.0.1"\n-checksum = "aa"\n+version = "1.0.2"\n+checksum = "bb"\n';
	assert.equal(affectsRust("Cargo.lock", dependency), true);
	assert.equal(affectsRust("Cargo.lock", () => ""), true);
});

test("a missing, zero or unknown base runs everything", () => {
	for (const base of ["", "0".repeat(40), "1".repeat(40)]) {
		const env = { ...gitFixtureEnv(), GITHUB_OUTPUT: "" };
		assert.match(execFileSync("node", [script, base, "HEAD"], { encoding: "utf8", env, stdio: ["ignore", "pipe", "ignore"] }), /^rust=true /);
	}
});
