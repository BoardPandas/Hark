#!/usr/bin/env bash
# Shared self-filter for the git-commit hooks. Source it, do not execute it:
#
#   . "$(dirname "$0")/_git-commit-filter.sh"
#   read_git_commit || exit 0
#
# Keep commit detection and JSON extraction shared so hooks cannot silently diverge.
. "$(dirname "${BASH_SOURCE[0]}")/_shell-commands.sh"

# The four handlers run on every Bash call. A settings prefix would miss
# git -C or -c, so skip the parser probe here only on definite non-commits.
read_git_commit() {
  local input
  input=$(cat)
  case "$input" in *commit*|*'\u00'*) ;; *) return 1 ;; esac
  read_hook_input <<<"$input"
  is_git_subcommand commit
}

# Reads the hook's JSON payload from stdin and sets:
#   HOOK_INPUT    raw payload (kept for callers that need the unparsed text)
#   HOOK_COMMAND  tool_input.command only
#   HOOK_CWD      the payload's cwd, i.e. where the command is about to run
#
# Scanning tool_input.command rather than the whole payload matters: a PostToolUse
# payload also carries tool_response, so a command whose OUTPUT merely mentions
# "git commit" would otherwise trip the filter.
# (LL-G kb/bash/hook-scans-tool-output-false-record.md)
read_hook_input() {
  . "$(dirname "${BASH_SOURCE[0]}")/_json-parser.sh"
  HOOK_INPUT=$(cat)
  HOOK_COMMAND=$(json_field "$HOOK_INPUT" tool_input.command)

  # Degraded path: no working parser, or a parser that returned nothing for a
  # payload that clearly carries a command. Recover the command from the raw
  # text -- over-eager, but a blocking hook must not go quiet just because a
  # parser is missing.
  #
  # json_field_flat is deliberately NOT used: it stops at the first quote, so
  # `echo "hi" && git commit` truncates to `echo ` and the gate stops blocking.
  # Under-eager is the one direction this hook cannot afford.
  if [ -z "$HOOK_COMMAND" ]; then
    HOOK_COMMAND=$(json_field_greedy "$HOOK_INPUT" command)
  fi

  # The hook PROCESS does not run where the command will. In a worktree session
  # the harness starts it in the main checkout (verified 2026-10-14: pwd and
  # $CLAUDE_PROJECT_DIR were C:/repos/Hark, the payload's cwd was the worktree),
  # so `git diff --cached` read the main checkout's index and refused correctly
  # staged worktree commits. The payload's cwd is the session's directory.
  # Falling back to $PWD is right for a directly-invoked script and for a
  # payload written by an older harness.
  HOOK_CWD=$(json_field "$HOOK_INPUT" cwd)
  [ -n "$HOOK_CWD" ] && [ -d "$HOOK_CWD" ] || HOOK_CWD=$PWD
}

# Resolves $2 as a directory relative to $1. Fails on anything whose value this
# process cannot know -- a substitution, `cd -`, a bare `cd` -- because a guessed
# directory is worse than no directory.
#
# `C:\...` and `C:/...` are absolute too. The payload's cwd arrives in that form
# on Windows, and so does any path copied out of it into a `cd`.
resolve_dir() {
  case "$2" in
    ''|-|--) return 1 ;;
    *'$'*|*'`'*) return 1 ;;
    /*|[A-Za-z]:*) printf '%s' "$2" ;;
    '~') printf '%s' "$HOME" ;;
    \~/*) printf '%s%s' "$HOME" "${2#\~}" ;;
    *)   [ -n "$1" ] && printf '%s/%s' "$1" "$2" ;;
  esac
}

# Record each matching invocation together with its own target and exemptions.
# This is one argv walk for both commit hooks and post-push cleanup. A quoted
# example must never count as a command, a directory change or an opt-out.
# LL-G kb/claude-code/{hook-git-commit-filter-needs-argv-walk,hook-cwd-is-not-the-commit-target-repo}.md
is_git_subcommand() {
  local want=$1 curdir=$HOOK_CWD exported_skip=${SKIP_CHANGELOG:-0} depth=0
  local -a saved_dirs=() saved_skips=()
  GIT_TARGETS=()
  GIT_EXEMPT=()
  COMMIT_HERESTRING=0
  walk_shell_commands "$HOOK_COMMAND" collect_git_command
  [ "${#GIT_TARGETS[@]}" -gt 0 ]
}

collect_git_command() {
  local gitdir skip marker arg
  case "$1" in
    enter)
      saved_dirs[depth]=$curdir
      saved_skips[depth]=$exported_skip
      depth=$((depth + 1))
      return 0 ;;
    leave)
      depth=$((depth - 1))
      curdir=${saved_dirs[depth]}
      exported_skip=${saved_skips[depth]}
      return 0 ;;
  esac

  marker=$2
  shift 2
  skip=$exported_skip
  while [ "$#" -gt 0 ]; do
    case "$1" in
      SKIP_CHANGELOG=*) skip=${1#*=} ;;
      *=*) ;;
      *) is_command_prefix "$1" || break ;;
    esac
    shift
  done
  [ "$#" -gt 0 ] || return 0

  case "$1" in
    cd|pushd)
      shift
      if [ "${1:-}" = -- ]; then shift; fi
      curdir=$(resolve_dir "$curdir" "${1:-}") || curdir=''
      return 0 ;;
    export|unset)
      for arg in "$@"; do
        case "$1/$arg" in
          export/SKIP_CHANGELOG=*) exported_skip=${arg#*=} ;;
          unset/SKIP_CHANGELOG) exported_skip=0 ;;
        esac
      done
      return 0 ;;
    git|git.exe|*/git|*/git.exe) gitdir=$curdir ;;
    *) return 0 ;;
  esac

  shift
  while [ "$#" -gt 0 ]; do
    case "$1" in
      -C)
        [ "$#" -ge 2 ] || return 0
        gitdir=$(resolve_dir "$gitdir" "$2") || gitdir=''
        shift ;;
      -c|--namespace) [ "$#" -ge 2 ] || return 0; shift ;;
      # An explicit git dir may not name a working tree. As with a computed
      # cd, leave this target unresolved without discarding the next commit.
      --git-dir|--work-tree) [ "$#" -ge 2 ] || return 0; gitdir=''; shift ;;
      --git-dir=*|--work-tree=*) gitdir='' ;;
      "$want")
        shift
        if [ "$want" = commit ]; then
          if [ "$marker" = 1 ]; then COMMIT_HERESTRING=1; fi
          if commit_amends "$@"; then skip=1; fi
        fi
        GIT_TARGETS+=("$gitdir")
        GIT_EXEMPT+=("$skip")
        return 0 ;;
      -*) ;;
      *) return 0 ;;
    esac
    shift
  done
  return 0
}

commit_option_takes_value() {
  # -qm takes the next word as a message. In -mm the second m IS the
  # message, so only switches without arguments may precede a value flag.
  local option value_flag='^-[qvseaiopnz]*[mFcCtU]$'
  case "$1" in
    --?*)
      # Git accepts unambiguous prefixes such as --mess. An attached
      # value (--mess=text) cannot match any of these option names.
      for option in --message --file --author --date --reuse-message --reedit-message \
          --fixup --squash --trailer --template --cleanup --pathspec-from-file \
          --unified --inter-hunk-context; do
        case "$option" in "$1"*) return 0 ;; esac
      done
      return 1 ;;
    *) [[ $1 =~ $value_flag ]] ;;
  esac
}

commit_amends() {
  local amend=0
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --) break ;;
      --am|--ame|--amen|--amend) amend=1 ;;
      --no-am|--no-ame|--no-amen|--no-amend) amend=0 ;;
      -*) if [ "$#" -ge 2 ] && commit_option_takes_value "$1"; then shift; fi ;;
    esac
    shift
  done
  [ "$amend" = 1 ]
}

# Targets are resolved against the payload cwd. Changing the hook's own
# directory here cannot affect the next target. For a directory only the shell
# can compute, skip that single check rather than guess which tree to judge.
anchor_to_repo_root() {
  local index=${1:-0} target root
  target=${GIT_TARGETS[index]}
  [ -d "$target" ] || return 1
  cd "$target" || return 1
  root=$(git rev-parse --show-toplevel 2>/dev/null) || return 1
  cd "$root" || return 1
}

# Both the reminder and blocker stop at the first noncompliant repository.
# Leave it as the working directory so the diagnostic identifies that tree.
find_changelog_violation() {
  local index
  for index in "${!GIT_TARGETS[@]}"; do
    [ "${GIT_EXEMPT[index]}" = 1 ] && continue
    anchor_to_repo_root "$index" || continue
    git rev-parse -q --verify MERGE_HEAD >/dev/null 2>&1 && continue
    git rev-parse -q --verify HEAD >/dev/null 2>&1 || continue
    if ! changelog_was_edited; then CHANGELOG_VIOLATION=unchanged
    elif ! version_was_bumped; then CHANGELOG_VIOLATION=version
    elif ! changelog_names_version; then CHANGELOG_VIOLATION=section
    else continue
    fi
    return 0
  done
  return 1
}

# Reads the "version" field out of package.json content on stdin.
read_version() {
  sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -1
}

# The version this commit is shipping, per the working tree. Empty when the repo
# has no package.json -- the template is cloned into non-Node repos too, and a
# gate that blocks every commit there is a gate people rip out.
current_version() {
  [ -f package.json ] || return 0
  read_version < package.json
}

# ---------------------------------------------------------------------------
# The three checks below test STATE and CONSEQUENCE, never the command's text.
#
# A PreToolUse hook fires BEFORE the command runs, so the tempting shortcut is to
# accept any command that *says* it stages the changelog. That is a gate on
# intent, and intent is satisfiable without doing the thing: `git add CHANGELOG.md`
# stages nothing when the file is unmodified, so the exemption fires for exactly
# the commits it exists to stop. This file carried that bug until 0.61.8.
# (LL-G kb/claude-code/hook-validates-text-not-state.md)
#
# Diffing against HEAD instead of the index is what removes the need for any text
# exemption: it sees the edit whether or not it has been staged yet. The tradeoff
# is real and belongs in the block message -- the changelog edit must be its own
# step, before the commit call.
# ---------------------------------------------------------------------------

# True when CHANGELOG.md differs from HEAD (staged or merely edited).
changelog_was_edited() {
  ! git diff --quiet HEAD -- CHANGELOG.md 2>/dev/null
}

# True when package.json's version differs from HEAD's.
version_was_bumped() {
  [ -f package.json ] || return 0
  local now before
  now=$(current_version)
  before=$(git show HEAD:package.json 2>/dev/null | read_version)
  [ -n "$now" ] && [ "$now" != "$before" ]
}

# True when CHANGELOG.md actually names the version being shipped. "The file
# changed" is weak; "the file documents this release" is the invariant, and it is
# the one that catches an edit that silently landed in the wrong section.
changelog_names_version() {
  local v
  v=$(current_version)
  [ -n "$v" ] || return 0
  grep -qF "## [$v]" CHANGELOG.md 2>/dev/null
}
