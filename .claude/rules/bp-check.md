---
description: Enforce BP best practices check before starting new work
paths:
  - "CLAUDE.md"
  - ".claude/**"
  - ".github/**"
  - "package.json"
  - "**/Cargo.toml"
  - "Cargo.lock"
  - "rustfmt.toml"
  - ".cargo/**"
  - "config/**"
  - "installer/**"
  - "scripts/**"
---

# RULE 3 Enforcement: Check BP Before Configuration Work

Before creating or modifying infrastructure, tooling, or configuration files matching the paths above, consult the BP knowledge base: it records this org's proven patterns, which a model cannot infer from the repo alone.

## Required Steps

1. **Fetch the master index:**
   ```
   WebFetch https://raw.githubusercontent.com/BoardPandas/BP/main/llms.txt
   ```

2. **Identify relevant concerns** from the file you're about to write (e.g., a CI workflow -> ci-cd, `Cargo.toml` -> dependencies, the installer or signing setup -> release, CLAUDE.md -> claude-config).

3. **Fetch each relevant concern index:**
   ```
   WebFetch https://raw.githubusercontent.com/BoardPandas/BP/main/practices/<concern>/llms.txt
   ```

4. **Read all FOUNDATIONAL entries** for matched concerns.

5. **Read RECOMMENDED entries** whose tech tags match this project's stack.

## When to check

- Setting up new tooling (linters, formatters, test runners)
- Adding or upgrading a crate dependency
- Configuring CI/CD pipelines, code signing, or the installer
- Structuring `.claude/` configuration
- Restructuring the Cargo workspace
- Adding versioning or changelog automation
- Configuring environment/secrets management

## Re-checking

- If you already checked BP earlier in this conversation for the same concern, no need to re-fetch.
- If no entries are relevant, proceed once you have looked.
