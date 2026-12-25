/**
 * Commit history for the documentation drift guard, read in two git calls.
 *
 * The guard asks two questions per mapped file: which commits after the baseline
 * changed it (`git log <ref>..HEAD -- <path>`), and is one commit an ancestor of
 * another (`git merge-base --is-ancestor`). Asking git each time cost 4,800
 * processes per run. This loads the commit graph and every parent-to-child diff
 * once, then answers both in memory.
 *
 * `commitsTouching` has to give git's own answer, including around merges, where
 * `git log -- <path>` follows only a parent whose copy of the path already equals
 * the merge result. `scripts/check-docs-sync.test.mjs` compares it with real
 * `git log` output on a repo built to have such merges.
 */
import { execFileSync } from "node:child_process";

/** git's built-in empty tree, so a root commit has something to be diffed against. */
const EMPTY_TREE = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
const TREE_PAIR = /^([0-9a-f]{40,64}) ([0-9a-f]{40,64})$/;

const runGit = (args, options = {}) =>
	execFileSync("git", args, { encoding: "utf8", maxBuffer: 1 << 30, ...options });

/** Loads `ref..HEAD`. Commits are full hashes; paths are spelled as git prints them. */
export const loadHistory = (ref, { cwd = process.cwd() } = {}) => {
	const base = runGit(["rev-parse", `${ref}^{commit}`], { cwd }).trim();
	const commits = new Map();
	let head = null;
	// --boundary adds the parents just outside the range: their trees are needed to
	// diff the oldest commits, but they are never part of an answer themselves.
	for (const line of runGit(
		["log", "--boundary", "--format=%m %H %T %ct %P", `${base}..HEAD`],
		{ cwd },
	).split("\n")) {
		if (!line) continue;
		const [mark, hash, tree, date, ...parents] = line.trim().split(" ");
		const inRange = mark !== "-";
		commits.set(hash, { tree, date: Number(date), parents, inRange, changed: [] });
		if (inRange) head ??= hash;
	}

	const pairs = new Map();
	for (const commit of commits.values()) {
		if (!commit.inRange) continue;
		const before = commit.parents.map((parent) => commits.get(parent).tree);
		for (const tree of before.length > 0 ? before : [EMPTY_TREE]) {
			const key = `${tree} ${commit.tree}`;
			if (!pairs.has(key)) pairs.set(key, new Set());
			commit.changed.push(pairs.get(key));
		}
	}
	if (pairs.size > 0) {
		let current = null;
		for (const line of runGit(
			["diff-tree", "--stdin", "-r", "--name-only", "--no-renames"],
			{ cwd, input: `${[...pairs.keys()].join("\n")}\n` },
		).split("\n")) {
			if (TREE_PAIR.test(line)) current = pairs.get(line);
			else if (line) current.add(line);
		}
	}

	// git counts the baseline named on the command line as relevant, and any other
	// commit outside the range as not (revision.c, relevant_commit).
	const isRelevant = (hash) => hash === base || commits.get(hash).inRange;

	const touching = new Map();
	/** Same commits, same order, as `git log --format=%H <ref>..HEAD -- <path>`. */
	const commitsTouching = (path) => {
		if (touching.has(path)) return touching.get(path);
		const found = [];
		const seen = new Set([head]);
		const queue = head ? [head] : [];
		while (queue.length > 0) {
			const hash = queue.shift();
			const { parents, changed } = commits.get(hash);
			// A relevant parent with the same copy of the path explains this commit
			// entirely, so git follows that parent alone. Otherwise the commit is part
			// of the path's history if a parent that counts has a different copy.
			const same = parents.findIndex((p, i) => isRelevant(p) && !changed[i].has(path));
			const follow = same >= 0 ? [parents[same]] : parents;
			if (same < 0 && (parents.some(isRelevant) || changed.some((c) => c.has(path)))) {
				found.push(hash);
			}
			// Newest first; a parent goes after queued commits of the same second.
			for (const parent of follow) {
				if (seen.has(parent) || !commits.get(parent).inRange) continue;
				seen.add(parent);
				const { date } = commits.get(parent);
				const at = queue.findIndex((queued) => commits.get(queued).date < date);
				queue.splice(at < 0 ? queue.length : at, 0, parent);
			}
		}
		touching.set(path, found);
		return found;
	};

	const ancestors = new Map();
	/** `git merge-base --is-ancestor` for two commits that are both in the range. */
	const isAncestor = (older, newer) => {
		if (!ancestors.has(newer)) {
			const reached = new Set([newer]);
			const stack = [newer];
			while (stack.length > 0) {
				for (const parent of commits.get(stack.pop()).parents) {
					if (reached.has(parent) || !commits.get(parent)?.inRange) continue;
					reached.add(parent);
					stack.push(parent);
				}
			}
			ancestors.set(newer, reached);
		}
		return ancestors.get(newer).has(older);
	};

	return { commitsTouching, isAncestor };
};
