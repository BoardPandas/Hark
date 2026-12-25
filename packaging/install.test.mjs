import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { gitFixtureEnv } from "../scripts/git-fixture-env.mjs";

const cwd = import.meta.dirname;
const env = gitFixtureEnv();
const run = (cmd, args) => execFileSync(cmd, args, { cwd, encoding: "utf8", env });

test("Windows only seeds startup on a fresh install and always registers uninstall cleanup", () => {
	const iss = readFileSync(new URL("../installer/hark.iss", import.meta.url), "utf8")
		.replace(/\\\r?\n\s*/g, " ");
	const entries = iss.split("[Registry]")[1].split("[Run]")[0].split(/\r?\n/)
		.filter(line => line.startsWith("Root: HKCU;") && line.includes('ValueName: "{#RunValueName}"'));
	const writes = entries.filter(line => line.includes("ValueType: string"));
	assert.equal(writes.length, 1);
	assert.match(writes[0], /Flags: createvalueifdoesntexist; Check: ShouldSeedAutostart\b/);
	assert.ok(writes[0].includes('"""{app}\\{#AppExeName}"" --hidden"'));
	const code = iss.split("[Code]")[1].replace(/\s+/g, " ");
	assert.ok(code.includes(String.raw`if CurStep = ssInstall then FreshInstall := not FileExists(ExpandConstant('{app}\{#AppExeName}'))`));
	assert.ok(code.includes(String.raw`Result := FreshInstall and not FileExists(ExpandConstant('{userappdata}\hark\config.toml'))`));
	assert.ok(entries.some(line => line.includes("ValueType: none") &&
		line.includes("uninsdeletevalue") && !line.includes("Check:")));
});

test("Debian configures uinput on every upgrade and gives group advice only once", { skip: process.platform !== "linux" }, () => {
	// Disable command lookup so a missing stub can never touch the host's devices.
	const configure = (...args) => run("/bin/sh", ["-c", `
		exec 3>&1
		PATH=/dev/null
		modprobe() { echo "modprobe $*" >&3; return 1; }
		udevadm() { echo "udevadm $*" >&3; return 1; }
		cat() { /bin/cat; }
		. ./maintainer-scripts/postinst
	`, "postinst", ...args]);
	const refresh = "modprobe uinput\nudevadm control --reload-rules\nudevadm trigger --subsystem-match=misc --sysname-match=uinput\n";
	for (const first of [configure("configure"), configure("configure", "")]) {
		assert.ok(first.startsWith(refresh));
		assert.match(first, /usermod -aG input/);
	}
	assert.equal(configure("configure", "0.74.12"), refresh);
	assert.equal(configure("abort-upgrade", "0.74.12"), "");
});

test("standalone Arch source tag contains the notices shipped by package()", t => {
	const version = readFileSync(new URL("./PKGBUILD", import.meta.url), "utf8").match(/^pkgver=([\d.]+)$/m)[1];
	if (run("git", ["rev-parse", "--is-shallow-repository"]).trim() === "true") {
		return t.skip("needs the standalone source tag in local history");
	}
	const files = run("git", ["ls-tree", "--full-tree", "--name-only", `v${version}`, "--", "THIRD_PARTY_NOTICES.md"]);
	assert.equal(files.trim(), "THIRD_PARTY_NOTICES.md", `v${version} lacks THIRD_PARTY_NOTICES.md`);
});
