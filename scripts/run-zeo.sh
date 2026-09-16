#!/bin/sh
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
source=${usage_file:?Expected a Zeo source file}
if [ ! -f "$source" ]; then
    printf 'Expected a Zeo source file: %s\n' "$source" >&2
    exit 1
fi

mkdir -p "$root/build/run"
cargo build --release --locked --manifest-path "$root/Cargo.toml" --target-dir "$root/target"
"$root/target/release/zeo" build "$source" -o "$root/build/run/program" \
    --profile "${usage_profile:-debug}" --runtime-checks on
exec "$root/build/run/program"
