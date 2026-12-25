#!/usr/bin/env node
//
// seed-target.test.mjs -- the seeding script copies third-party units only, from
// a donor that is idle and built by this rustc, and never touches existing output.
//
// Uses fake target directories, so nothing compiles. Needs a filesystem that can
// reflink and skips itself elsewhere (ext4 and tmpfs cannot).
//
// Run with: node --test scripts/seed-target.test.mjs

import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { gitFixtureEnv } from "./git-fixture-env.mjs";

const env = gitFixtureEnv();
delete env.CARGO_TARGET_DIR;
const HERE = dirname(fileURLToPath(import.meta.url));
const SCRIPT = join(HERE, "seed-target.sh");
// Next to the script, not in tmpdir(): /tmp is tmpfs on the machines this is for.
const base = mkdtempSync(join(HERE, ".seed-test-"));
process.on("exit", () => rmSync(base, { recursive: true, force: true }));

function supported() {
  writeFileSync(join(base, "a"), "x");
  const cp = spawnSync("cp", ["--reflink=always", join(base, "a"), join(base, "b")], { env });
  return cp.status === 0 && spawnSync("flock", ["--version"], { env }).status === 0 && spawnSync("rustc", ["-V"], { env }).status === 0;
}
const skip = supported() ? false : "needs flock, rustc and a reflink filesystem";

let n = 0;
function checkout() {
  const root = join(base, `checkout-${n++}`);
  mkdirSync(join(root, "crates", "hark-app"), { recursive: true });
  execFileSync("git", ["init", "-q", root], { env });
  return root;
}
function fill(target, units, rustc = execFileSync("rustc", ["-V"], { encoding: "utf8", env }).trim()) {
  for (const u of units) {
    mkdirSync(join(target, "debug", "build", u), { recursive: true });
    writeFileSync(join(target, "debug", "build", u, "lib"), u);
  }
  writeFileSync(join(target, "debug", ".cargo-build-lock"), "");
  writeFileSync(join(target, ".rustc_info.json"), JSON.stringify({ v: rustc }));
}
function seed(root, donor) {
  return spawnSync("bash", [SCRIPT, root], { cwd: root, encoding: "utf8", env: { ...env, HARK_SEED_DIR: donor } });
}
const built = (root) => {
  const dir = join(root, "target", "debug", "build");
  return existsSync(dir) ? readdirSync(dir).sort() : null;
};

test("copies third-party units and leaves out Hark's own and sherpa-onnx-sys", { skip }, () => {
  const root = checkout();
  const donor = join(base, "donor-ok");
  fill(donor, ["serde", "tokio", "hark-app", "sherpa-onnx-sys"]);
  const r = seed(root, donor);
  assert.equal(r.status, 0);
  assert.deepEqual(built(root), ["serde", "tokio"]);
});

test("existing build output is left alone", { skip }, () => {
  const root = checkout();
  const donor = join(base, "donor-existing");
  fill(donor, ["serde"]);
  fill(join(root, "target"), ["hark-app"]);
  assert.equal(seed(root, donor).status, 0);
  assert.deepEqual(built(root), ["hark-app"]);
});

test("a donor from another rustc is not used", { skip }, () => {
  const root = checkout();
  const donor = join(base, "donor-old");
  fill(donor, ["serde"], "rustc 1.0.0 (old)");
  assert.equal(seed(root, donor).status, 0);
  assert.equal(built(root), null);
});

test("a donor that is mid-build is not used", { skip }, async () => {
  const root = checkout();
  const donor = join(base, "donor-busy");
  fill(donor, ["serde"]);
  const cargo = spawn("flock", ["--no-fork", "-x", join(donor, "debug", ".cargo-build-lock"), "sh", "-c", "echo held; exec sleep 30"], { env });
  await new Promise((resolve) => cargo.stdout.once("data", resolve));
  try {
    assert.equal(seed(root, donor).status, 0);
    assert.equal(built(root), null);
  } finally {
    cargo.kill();
  }
});
