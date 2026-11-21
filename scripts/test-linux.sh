#!/bin/sh
set -eu
export PATH="$HOME/.cargo/bin:/usr/local/bin:/usr/bin:/bin"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/zeo/wsl-targets$(pwd -P)}"
exec cargo test --locked "$@"
