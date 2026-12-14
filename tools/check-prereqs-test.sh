#!/usr/bin/env bash
# With jq absent, a parallel check must fail before Cargo starts. A standalone build is independent.
set -euo pipefail
cd "$(dirname "$0")/.."
make_path=$(command -v make)
bin=$(mktemp -d)
trap 'rm -r -- "$bin"' EXIT
for tool in grep cut tr; do ln -s "$(command -v "$tool")" "$bin/$tool"; done
ln -s "/bin/true" "$bin/curl"
printf '%s\n' '#!/bin/bash' 'echo "$@" >> "$0.log"' > "$bin/cargo"
chmod +x "$bin/cargo"
if PATH="$bin" "$make_path" -j2 check > "$bin/log" 2>&1; then
    echo 'check unexpectedly passed without jq' >&2
    exit 1
fi
grep -q 'check: jq not found' "$bin/log"
test ! -e "$bin/cargo.log"
PATH="$bin" "$make_path" -j2 build
grep -qx 'build --locked' "$bin/cargo.log"
