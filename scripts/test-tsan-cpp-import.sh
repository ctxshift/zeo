#!/usr/bin/env bash
set -euo pipefail

if [[ $(uname -s) != Linux || $(uname -m) != x86_64 ]]; then
  echo 'C++ importer TSan test requires Linux x64 (WSL is supported)' >&2
  exit 2
fi

export LIBCLANG_PATH="${LIBCLANG_PATH:-/usr/lib/llvm-14/lib}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/tmp/zeo-tsan-target}"
export RUSTFLAGS="${RUSTFLAGS:+${RUSTFLAGS} }-Zsanitizer=thread"

cargo +nightly test -Zbuild-std --locked --target x86_64-unknown-linux-gnu \
  --lib concurrent_cpp_imports_keep_declarations_consistent -- --nocapture
cargo +nightly test -Zbuild-std --locked --target x86_64-unknown-linux-gnu \
  --lib concurrent_cached_cpp_imports_rebuild_after_header_edit -- --nocapture
cargo +nightly test -Zbuild-std --locked --target x86_64-unknown-linux-gnu \
  --test interop reuses_package_cpp_objects_without_libclang -- --nocapture
