#!/usr/bin/env bash
# Command text is untrusted. Pass only literal argv to a hook's own visitor.
# The visitor receives "command", a here-string flag and argv. An enter/leave
# event brackets each subshell so callers can scope cwd and environment changes.
# A nonzero return stops the scan. Never evaluate the payload to get its words.
# LL-G kb/claude-code/command-text-gates-must-skip-heredoc-bodies.md

# Words that leave the NEXT word at a command position: shell keywords and
# grouping (`{ git commit; }`, `if git commit; then`, `! git commit`) and the
# plain precommand wrappers (`time git commit`, `env X=1 git commit`).
#
# Every walker must agree on these prefixes or the gate can miss the command,
# check the wrong repository or misread the opt-out.
#
# A wrapper's own flags (`env -i`, `time -p`, `exec -a name`) are not modelled.
# The walk reads them as arguments and misses that commit rather than guess.
is_command_prefix() {
  case "$1" in
    '{'|'}'|'!'|if|then|else|elif|do|while|until|time|command|exec|nohup|env) return 0 ;;
  esac
  return 1
}

# A heredoc fed to a shell (including a pipeline ending in sh) is a script.
reads_shell_input() {
  local prog
  for prog in "$@"; do
    is_command_prefix "$prog" && continue
    case "$prog" in *=*) continue ;; esac
    prog=${prog##*/}
    case "${prog%.exe}" in bash|sh|dash|zsh|ksh|ssh|source|.) return 0 ;; esac
    break
  done
  return 1
}

walk_shell_commands() {
  local LC_ALL=C visitor=$2 line='' i=0
  scan_shell_scope '' <<<"$1"
}

scan_child_scope() {
  "$visitor" enter || return 1
  scan_shell_scope "$1" || return 1
  "$visitor" leave
}

# The input cursor (line, i and stdin) is shared across recursive calls.
# Each nested script has its own quote state, words and pending heredocs.
scan_shell_scope() {
  local end=$1 ch next quote='' word='' chunk started=0 arithmetic=0 here_string=0
  local pending='' count=0 active=0 body=0 delimiter reads_script=0 quoted=0
  local -a argv=() delimiters=() strip_tabs=() literal=()

  while :; do
    if [ "$i" -ge "${#line}" ]; then
      IFS= read -r line || break
      line=${line%$'\r'}
      i=0
      if [ "$body" -lt "$active" ]; then
        delimiter=$line
        if [ "${strip_tabs[body]}" = 1 ]; then
          delimiter=${line#"${line%%[!$'\t']*}"}
        fi
        if [ "$delimiter" = "${delimiters[body]}" ]; then
          body=$((body + 1)); line=''; continue
        elif [ "$end" = ')' ] && [ "$delimiter" = "${delimiters[body]})" ]; then
          i=${#line}; return 0
        elif [ "${literal[body]}" = 1 ]; then
          line=''; continue
        fi
      fi
      line+=$'\n'
    fi

    ch=${line:i:1}
    i=$((i + 1))
    next=${line:i:1}

    # Double quotes and unquoted heredocs still execute command substitutions.
    # The result stays opaque, so it cannot become an authorizer or a known cwd.
    if [ "$quote" != "'" ]; then
      if [ "$ch$next" = '$(' ] && [ "${line:i+1:1}" != '(' ]; then
        i=$((i + 1))
        scan_child_scope ')' || return 1
        if [ "$body" -ge "$active" ]; then word+='$()'; started=1; fi
        continue
      elif [ "$ch" = '`' ] && [ "$end" != '`' ]; then
        scan_child_scope '`' || return 1
        if [ "$body" -ge "$active" ]; then word+='$()'; started=1; fi
        continue
      fi
    fi
    if [ "$body" -lt "$active" ]; then
      if [ "$ch" = '\' ]; then i=$((i + 1)); fi
      continue
    fi

    if [ -n "$quote" ]; then
      if [ "$ch" = "$quote" ]; then
        if [ "$quote$next" = "'@" ]; then here_string=1; fi
        quote=''
      elif [ "$quote" = '"' ] && [ "$ch" = '\' ]; then
        case "$next" in
          $'\n') i=$((i + 1)) ;;
          '$'|'`'|'"'|'\') word+=$next; i=$((i + 1)) ;;
          *) word+=$ch ;;
        esac
      else
        # Consume long quoted documentation in spans, including newlines.
        chunk=${line:i}
        chunk=${chunk%%"$quote"*}
        if [ "$quote" = '"' ]; then chunk=${chunk%%[\\\$\`]*}; fi
        word+=$ch$chunk
        i=$((i + ${#chunk}))
      fi
      continue
    fi

    case "$ch" in
      "'"|'"')
        if [ "$ch" = "'" ] && [[ $word == *@ ]]; then here_string=1; fi
        quote=$ch; started=1; quoted=1; continue ;;
      '\')
        if [ "$next" != $'\n' ]; then word+=$next; started=1; quoted=1; fi
        i=$((i + 1)); continue ;;
      '#')
        if [ "$started" = 1 ]; then word+=$ch; continue; fi
        i=${#line}; ch=$'\n' ;;
      ' '|$'\t'|$'\n'|';'|'&'|'|'|'('|')'|'<'|'>'|'`') ;;
      *) word+=$ch; started=1; continue ;;
    esac

    if [ "$started" = 1 ]; then
      if [ "$pending" = redirect ]; then
        pending=''
      elif [ -n "$pending" ]; then
        delimiters[count]=$word
        strip_tabs[count]=$pending
        literal[count]=$quoted
        count=$((count + 1))
        pending=''
      else
        argv+=("$word")
      fi
      word=''; started=0; quoted=0
    fi

    case "$ch" in
      '<'|'>')
        # Neither a here-string nor a bit shift starts a heredoc.
        if [ "$ch${line:i:2}" = '<<<' ]; then
          pending=redirect; i=$((i + 2))
        elif [ "$ch$next" = '<<' ] && [ "$arithmetic" = 0 ]; then
          pending=0; i=$((i + 1))
          if [ "${line:i:1}" = '-' ]; then pending=1; i=$((i + 1)); fi
        elif [ "$next" != '(' ]; then
          pending=redirect
          case "$next" in '&'|'>'|'|') i=$((i + 1)) ;; esac
        fi
        continue ;;
      ' '|$'\t') continue ;;
    esac

    if [ "${#argv[@]}" -gt 0 ]; then
      if reads_shell_input "${argv[@]}"; then reads_script=1; fi
      "$visitor" command "$here_string" "${argv[@]}" || return 1
      argv=(); here_string=0
    fi
    if [ "$arithmetic" = 1 ] && [ "$ch$next" = '))' ]; then
      arithmetic=0; i=$((i + 1)); continue
    fi
    if [ "$ch" = "$end" ]; then return 0; fi
    case "$ch" in
      '(')
        if [ "$next" = '(' ]; then arithmetic=1; i=$((i + 1))
        else scan_child_scope ')' || return 1; fi ;;
      $'\n')
        active=$count
        if [ "$reads_script" = 1 ]; then body=$count; fi
        reads_script=0 ;;
    esac
  done
  return 0
}
