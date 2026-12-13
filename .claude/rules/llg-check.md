---
description: Enforce LL-G knowledge base check before writing code
paths:
  - ".claude/**"
  - "scripts/**"
  - "crates/**"
  - "**/*.rs"
---

# RULE 1 Enforcement: Check LL-G Before Writing Code

Before writing or editing any file matching the paths above, consult the LL-G knowledge base: it records failure patterns specific to this org's stack that no model knows from training.

## Required Steps

1. **Fetch the master index:**
   ```
   WebFetch https://raw.githubusercontent.com/BoardPandas/LL-G/main/llms.txt
   ```

2. **Identify relevant technologies** from the file you're about to write (e.g., `rust`, `sqlite`, `windows`, `github-actions`, `bash`).

   When the file is under `.claude/` or is a hook script, the technology is **`claude-code`** (and `bash` for `.sh` files). That shelf documents the silent-failure modes of this very configuration -- dead hook matchers, ignored frontmatter keys, blocking hooks with no stderr.

3. **Fetch each relevant tech index:**
   ```
   WebFetch https://raw.githubusercontent.com/BoardPandas/LL-G/main/kb/<tech>/llms.txt
   ```

4. **Read all HIGH-severity entries** for matched technologies.

5. **Read MEDIUM entries** whose title matches the specific task.

## When it applies

- Small edits too: HIGH-severity gotchas cause silent wrong output.
- If you already checked LL-G earlier in this conversation for the same tech, no need to re-fetch.
- If no entries are relevant, proceed once you have looked.
