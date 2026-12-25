#!/usr/bin/env bash
# PreToolUse hook on Bash: pause a production deploy until a named person has
# authorised this specific release.
#
# Stage 5 of the AI-native SDLC playbook: "hooks as approval gates". The point is
# not to make deploys hard -- it is to make the authorisation a recorded, checkable
# fact rather than a click nobody remembers giving.
#
# BLOCKING (exit 2). A blocking hook's stdout is discarded, so every refusal here
# writes to stderr; a gate that refuses without saying why trains people to
# disable it.
#
# Scope is deliberately narrow. It fires only on commands that look like a
# production deploy, so ordinary work never sees it. A gate that fires on
# everything is a gate that gets switched off.
#
# LL-G: kb/claude-code/{hook-env-vars-do-not-exist,hook-matcher-tool-names-only}.md

set -u

HOOK_INPUT=$(cat)

# This runs on EVERY Bash call, and the parser below starts node twice to read one
# field. Leave first when the payload holds no word that a deploy needs.
#
# KEEP IN STEP WITH `segment_deploys`: each command it matches must contain one of
# these words, or the gate goes quiet for that command.
# scripts/commit-hooks.test.mjs fails if a program listed there has no blocked
# example. `\u00` is here because an encoder may spell a letter that way.
case "$HOOK_INPUT" in
  *push*|*release*|*workflow*|*deploy*|*publish*|*railway*|*--prod*|*apply*|*upgrade*|*'\u00'*) ;;
  *) exit 0 ;;
esac

. "$(dirname "${BASH_SOURCE[0]}")/_json-parser.sh"
. "$(dirname "${BASH_SOURCE[0]}")/_shell-commands.sh"

CMD=$(json_field "$HOOK_INPUT" tool_input.command)
# Degraded path: no working interpreter. Use the over-eager extraction, because
# for a blocking gate truncating the subject is the dangerous direction -- a
# half-read command that no longer matches would wave a deploy straight through.
[ -n "$CMD" ] || CMD=$(json_field_greedy "$HOOK_INPUT" command)
[ -n "$CMD" ] || exit 0

# A name or email must be a complete, literal assignment on this deploy.
# In particular a placeholder for a quoted value is never an identity.
check_segment() {
  [ "$1" = command ] || return 0
  shift 2
  local auth='' name='^[A-Za-z0-9][A-Za-z0-9_.-]*( [A-Za-z0-9][A-Za-z0-9_.-]*)*$'
  local email='^[A-Za-z0-9][A-Za-z0-9_.+-]*@[A-Za-z0-9][A-Za-z0-9.-]*$'
  while [ "$#" -gt 0 ]; do
    case "$1" in
      RELEASE_AUTHORIZED_BY=*) auth=${1#*=} ;;
      *=*) ;;
      *) is_command_prefix "$1" || break ;;
    esac
    shift
  done
  [ "$#" -gt 0 ] || return 0
  segment_deploys "$@" || return 0
  if [[ $auth =~ [A-Za-z] && ( $auth =~ $name || $auth =~ $email ) ]]; then
    printf 'Release authorised by: %s\n' "$auth"
    return 0
  fi
  return 1
}

# True when ONE command segment is a production deploy.
#
# ADD THIS PROJECT'S DEPLOY COMMAND HERE. The list travels with the repo, so
# keep it accurate rather than broad. Then add a word from it to the `case` at the
# top of this file, or the gate exits before it gets here.
segment_deploys() {
  local prog arg skip=0

  # Resolve the program name out of a path, so /usr/bin/git counts. Exact after
  # that: `mygit` and `deploy-notes.md` are not git.
  prog=${1##*/}
  prog=${prog%.exe}
  shift

  for arg in "$@"; do
    # Options used as values (for example release notes) cannot exempt a deploy.
    if [ "$skip" = 1 ]; then skip=0; continue; fi
    case "$prog/$arg" in
      git/-C|git/-c|git/--git-dir|git/--work-tree|git/--namespace|git/-o|git/--push-option|git/--receive-pack|git/--exec|\
      gh/-R|gh/--repo|gh/-n|gh/--notes|gh/-t|gh/--title|gh/-F|gh/--notes-file|gh/--target|\
      gh/-f|gh/--field|gh/--raw-field|gh/-r|gh/--ref)
        skip=1; continue ;;
    esac
    case "$arg" in
      --) break ;;
      --help|-h|--dry-run) return 1 ;;
    esac
  done

  case "$prog" in
    git)           git_pushes_a_tag "$@" ;;
    gh)            gh_publishes "$@" ;;
    wrangler)      has_token "deploy publish" "$@" ;;
    railway)       has_token "up redeploy" "$@" ;;
    vercel)        has_token "--prod" "$@" ;;
    fly|flyctl)    has_token "deploy" "$@" ;;
    terraform)     has_token "apply" "$@" ;;
    kubectl)       has_token "apply" "$@" && has_prod "$@" ;;
    helm)          has_token "upgrade" "$@" && has_prod "$@" ;;
    npm|pnpm|yarn) has_token "deploy:prod" "$@" ;;
    *)             return 1 ;;
  esac
}

# has_token "<space-separated wanted>" <args...>
has_token() {
  local wanted=$1 a w
  shift
  for a in "$@"; do
    for w in $wanted; do
      [ "$a" = "$w" ] && return 0
    done
  done
  return 1
}

# True if any argument names a production environment.
has_prod() {
  local a
  for a in "$@"; do
    case "$a" in *prod*) return 0 ;; esac
  done
  return 1
}

# True when a `git push`'s arguments carry a tag. A branch refspec (`main`,
# `HEAD:main`) is not a deploy: it publishes nothing to users.
git_pushes_a_tag() {
  local tok saw_push=0 skip=0
  for tok in "$@"; do
    if [ "$skip" = 1 ]; then skip=0; continue; fi
    if [ "$saw_push" = 0 ]; then
      case "$tok" in
        # Global flags that consume the NEXT token as their value. Missing one
        # here would let its value be read as the subcommand, and the gate
        # would stop firing for every command that uses it.
        -C|-c|--git-dir|--work-tree|--namespace) skip=1 ;;
        push)                                    saw_push=1 ;;
        -*)                                      ;;  # self-contained flag
        *)                                       return 1 ;;  # other subcommand
      esac
      continue
    fi
    case "$tok" in
      --tags|--follow-tags|--mirror) return 0 ;;
      tag)                           return 0 ;;
      *refs/tags/*)                  return 0 ;;
      v[0-9$]*|+v[0-9$]*|*:v[0-9$]*) return 0 ;;
    esac
  done
  return 1
}

# True when a `gh` invocation publishes a release, or re-runs the workflow that
# does (release.yml's workflow_dispatch takes an existing tag).
gh_publishes() {
  local tok sub="" verb="" skip=0
  for tok in "$@"; do
    if [ "$skip" = 1 ]; then skip=0; continue; fi
    case "$tok" in
      -R|--repo|-r|--ref|-f|--raw-field|-F|--field) skip=1; continue ;;
      -*) continue ;;
    esac
    if [ -z "$sub" ]; then sub=$tok; continue; fi
    if [ -z "$verb" ]; then verb=$tok; continue; fi
    if [ "$sub" = workflow ] && [ "$verb" = run ]; then
      # Only the first positional argument selects the workflow. A branch
      # named 'release' or an input containing that word can target any CI job.
      case "${tok##*/}" in
        [Rr]elease|[Rr]elease.yml|[Rr]elease.yaml) return 0 ;;
        *) return 1 ;;
      esac
    fi
  done
  case "$sub/$verb" in
    release/create|release/upload|release/edit|release/delete) return 0 ;;
  esac
  return 1
}

walk_shell_commands "$CMD" check_segment && exit 0

{
  echo "BLOCKED: a production deploy is missing a valid release authorisation."
  echo ""
  echo "Production deploys require a named person to authorise the specific release,"
  echo "so the authorisation is a recorded fact rather than an unremembered click."
  echo ""
  echo "  1. Confirm with the release owner what is shipping."
  echo "  2. Re-run with their identifier as a prefix on the command itself:"
  echo ""
  echo "       RELEASE_AUTHORIZED_BY=<name-or-email> <your deploy command>"
  echo ""
  echo "The prefix must ride on the same command being judged -- the hook reads it"
  echo "out of the command text, not out of its own environment, which the harness"
  echo "gives it rather than your shell."
  echo ""
  echo "This gate is scoped to production deploy commands only; --dry-run is exempt."
  echo "If it fired on something that is not a production deploy, fix the match list"
  echo "in .claude/scripts/require-release-authorization.sh rather than disabling it."
} >&2
exit 2
