#!/usr/bin/env bash
# Runs scripts/refuse-no-verify.sh on commands it must refuse and must let pass.
set -euo pipefail
cd "$(dirname "$0")"

failed=0
# $1: what the hook must name, or `pass`. $2: the command, as a JSON string body.
check() {
  local want=$1 command=$2 key=${3:-tool_input} status=0 err got=pass
  # $BASH, so that `/bin/bash` on macOS tests the 3.2 the hook has to run on.
  err=$(printf '{"tool_name":"Bash","%s":{"command":"%s","description":"run it"}}' "$key" "$command" |
    "$BASH" refuse-no-verify.sh 2>&1) || status=$?
  case $status in
    0) ;;
    2)
      got=${err%% skips*}
      got=${got//\`/}
      ;;
    *) got="exit $status" ;;
  esac
  if [[ $got != "$want" ]]; then
    printf 'want %s, got %s: %s\n' "$want" "$got" "$command" >&2
    failed=1
  fi
}

# Every spelling that skips the hooks.
check 'git commit --no-verify' 'git commit --amend --no-verify'
check 'git commit -n' 'git commit -n -m wip'
check 'git commit -n' 'git commit -anm wip'
check 'git commit --no-verify' 'git commit --no-veri'
check 'git commit --no-verify' 'git -C ../wt -c user.name=x commit --no-verify'
check 'git commit -n' 'cargo fmt && GIT_EDITOR=true /usr/bin/git commit --amend -n'
check 'git push --no-verify' 'git push --no-verify origin HEAD'
check 'git push --no-verify' "git commit -m 'ok' ; git push --no-verify"
check 'git commit -n' 'true | git commit -n'
check 'git commit -n' 'git status\ngit commit -n'
check 'git commit --no-verify' 'git commit --no-verify' toolInput

# -n elsewhere, and the flag inside a message.
check pass 'git log -n 5'
check pass 'sudo -n true'
check pass 'git push -n origin HEAD'
check pass 'git commit -m \"never use --no-verify or -n\"'
check pass "git commit -m 'drop -n' -s"
check pass 'echo git commit --no-verify'
check pass 'git commit -mnope'

exit "$failed"
