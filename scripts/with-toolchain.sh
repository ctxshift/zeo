#!/bin/sh
set -eu
if [ "$#" -eq 0 ]; then
    printf 'Expected a command to run in the compiler environment.\n' >&2
    exit 1
fi
exec "$@"
