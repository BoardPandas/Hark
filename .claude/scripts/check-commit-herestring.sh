#!/usr/bin/env bash
# PreToolUse hook on Bash. The shared filter handles Git global options.
#
# Blocks git commit commands that contain PowerShell here-string syntax.
# In the Bash tool, @'...'@ is NOT a here-string: the @ characters are
# literal and leak into the commit message as a stray @ line (the commit
# subject becomes a bare "@").
#
# Correct approach: write the message to a file OUTSIDE .git/ -- e.g. the
# session scratchpad -- then run: git commit -F <that file>
# In a worktree .git is a file, so it cannot hold a message file.
# With no scratchpad, use a self-ignoring .agent-scratch/ at the repo root. Not
# a mktemp path: outside the working tree, Write is refused in acceptEdits and
# non-interactive runs, as it is under .claude/ (a protected path).
#
# Exit 0 = allow. Exit 2 = block (stderr is shown to Claude).

. "$(dirname "$0")/_git-commit-filter.sh"

read_git_commit || exit 0

# The marker must belong to a commit, not a different command's documentation.
if [ "$COMMIT_HERESTRING" = 1 ]; then
  {
    echo "BLOCKED: this git commit uses PowerShell here-string syntax (@'...'@)."
    echo ""
    echo "In the Bash tool that is not a here-string. The @ characters are taken"
    echo "literally and leak into the commit message as a stray @ line."
    echo ""
    echo "Use a message file instead (shell-agnostic, cannot be misquoted):"
    echo "  1. Write the full commit message to a file outside .git/, e.g. the"
    echo "     session scratchpad (in a worktree .git is a file, not a folder)."
    echo "     With no scratchpad, use .agent-scratch/ at the repo root, created with:"
    echo "     mkdir -p .agent-scratch && printf '*\\n' > .agent-scratch/.gitignore"
    echo "  2. Run: git commit -F <that file>"
  } >&2
  exit 2
fi

exit 0
