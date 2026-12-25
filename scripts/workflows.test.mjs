import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const workflow = (name) => readFileSync(new URL(`../.github/workflows/${name}.yml`, import.meta.url), "utf8").replaceAll("\r\n", "\n");

test("fork pull requests get the hosted image before any CI runner override", () => {
	const ci = workflow("ci");
	const jobs = ci.split(/^  ([\w-]+):\n/m);
	const guard = "github.event_name == 'pull_request' && github.event.pull_request.head.repo.full_name != github.repository";
	const hosted = new Map([["wiring", "matrix.os"], ["rust", "matrix.os"], ["windows-clippy", "'windows-latest'"]]);
	for (const name of ["rust", "wiring", "windows-clippy", "docs", "changes", "fmt", "audit", "deny", "coverage"]) {
		const job = jobs[jobs.indexOf(name) + 1];
		const runner = job.match(/^    runs-on: (.*(?:\n      .*)*)/m)?.[1];
		if (runner === "*linux_runner") {
			assert.equal(hosted.has(name), false, name);
			continue;
		}
		const firstChoice = runner.split("||")[0].split("${{")[1]?.trim().replace(/\s+/g, " ");
		assert.equal(firstChoice, `${guard} && ${hosted.get(name) ?? "'ubuntu-26.04'"}`, name);
		if (firstChoice.endsWith("matrix.os")) {
			const images = job.match(/^        os: \[(.+)\]/m)[1].split(", ");
			for (const image of images) assert.match(image, /^(ubuntu|macos|windows)-(latest|[0-9.]+)$/);
		}
	}
});

test("Arch publication uses the Linux signing and upload steps after the build gates", () => {
	const release = workflow("release");
	const arch = release.split("\n  arch:\n")[1].split(/^  [\w-]+:/m)[0];
	const needs = arch.match(/^    needs: \[(.*)\]/m)[1].split(", ");
	for (const name of ["linux-check", "linux-build", "arch-build"]) assert.ok(needs.includes(name), name);
	assert.match(arch, /^      PACKAGE_SUFFIXES: pkg\.tar\.zst$/m);
	assert.deepEqual([...arch.matchAll(/^      - \*(\w+)$/gm)].map((m) => m[1]),
		["linux_checkout", "linux_signer", "linux_sign", "linux_upload"]);
});

test("all build and signing checkouts use the commit validated by the version gate", () => {
	const release = workflow("release");
	const refs = [...release.matchAll(/^          ref: (.+)$/gm)].map((m) => m[1]);
	assert.equal(refs.length, release.match(/uses: actions\/checkout@/g).length);
	assert.match(refs.shift(), /format\('refs\/tags\/\{0\}', inputs.tag\) \|\| github.sha/);
	for (const ref of refs) assert.equal(ref, "${{ needs.version.outputs.commit }}");
	assert.match(release, /commit: \$\{\{ steps.version.outputs.commit \}\}/);
	assert.match(release, /\$ref = \$env:RELEASE_TAG/);
});
