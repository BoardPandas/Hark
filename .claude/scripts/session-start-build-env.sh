#!/usr/bin/env bash
# SessionStart hook: give every shell command in the session one stable
# BINDGEN_EXTRA_CLANG_ARGS on Linux machines that have libclang but no clang.
#
# bindgen asks the `clang` driver where clang's builtin headers live. With only
# clang-libs installed (Fedora's default) libspa-sys fails with "'stdbool.h' file
# not found" (LL-G kb/rust/bindgen-stdbool-not-found-without-clang-binary.md).
# Sessions kept rediscovering that and each spelled the fix its own way. The
# variable is part of Cargo's fingerprint, so every new spelling also rebuilt the
# PipeWire crates and everything above them.
#
# Installing clang removes the need for this, and the hook then does nothing.
# Always exits 0 and prints nothing.

[ -n "${CLAUDE_ENV_FILE:-}" ] || exit 0
[ -z "${BINDGEN_EXTRA_CLANG_ARGS:-}" ] || exit 0
command -v clang >/dev/null 2>&1 && exit 0

# The version directory follows the installed LLVM, so it is looked up, never
# written down. The last match is the newest when two are installed.
include=
for dir in /usr/lib/clang/*/include /usr/lib64/clang/*/include; do
  [ -f "$dir/stdbool.h" ] && include=$dir
done
[ -n "$include" ] && printf 'export BINDGEN_EXTRA_CLANG_ARGS=-I%s\n' "$include" >>"$CLAUDE_ENV_FILE"
exit 0
