# Replay the v1 C snapshot with its archived script

Use the archive for your native host. For current offline installation, see the [source distribution guide](self-hosted-release/README.md). You need Python 3.12 or later, CMake
3.20 or later, Ninja, and the C toolchain and SDK named in `snapshot.json`.
On Windows, use a native MSVC developer shell for your architecture. On Unix,
use the system `cc` or set `CC` to your native compiler executable.

Get the archive and manifest SHA-256 values through a trusted channel. Check
the archive hash **before extracting or running any files**. On Windows use
`Get-FileHash -Algorithm SHA256 ARCHIVE.tar`. On Linux use
`sha256sum ARCHIVE.tar`. On macOS use `shasum -a 256 ARCHIVE.tar`. Extract with
`tar -xf ARCHIVE.tar -C SNAPSHOT` into a fresh directory. Keep build output in
separate directories outside `SNAPSHOT`.

From the directory containing `SNAPSHOT`, substitute the trusted manifest
digest for `MANIFEST_SHA256`. Use `python3` if your system names it that way.

```sh
python -E -B SNAPSHOT/scripts/bootstrap-snapshot.py verify --snapshot SNAPSHOT --manifest-sha256 MANIFEST_SHA256
python -E -B SNAPSHOT/scripts/bootstrap-snapshot.py build --snapshot SNAPSHOT --manifest-sha256 MANIFEST_SHA256 --out stage0
python -E -B SNAPSHOT/scripts/bootstrap-snapshot.py build --snapshot SNAPSHOT --manifest-sha256 MANIFEST_SHA256 --stage0 stage0/build/bin/zeo-dev --out stage1
```

On Windows append `.exe` to the path supplied to `--stage0`. The Stage 0 and
Stage 1 compilers are under `stage0/build/bin` and `stage1/build/bin`.
The `evidence` directories record the native invocations and hashes. Stage 0
compiles the archived C units. Stage 1 uses Stage 0 to emit C from the matching
Zeo sources under the snapshot lock, then CMake compiles those units. Both
stages build libuv from the bundled upstream source and link it statically.
Use this CMake recipe for the snapshot's native builds.

The original compiler manifest and lock are under `upstream/`. The snapshot
uses an offline Std projection under `packages/bootstrap/` with distinct
logical and content identities. Its manifest omits the published native-asset
tables and its tree omits the published libraries and their checksum list.
The snapshot compiler manifest selects that projection, and Zeo verifies the
derived package content under `--locked`. The compiler's Zeo sources and the
published Core payload keep their original bytes. `snapshot.json` records
both locks, both Std identities and the digests of the removed inputs. It
also records where packaging relocates generated diagnostic source locations
to the projected Std identity. This lets Stage 0 reproduce the archived C
files with the snapshot lock.

The archive includes the notices from the published Core and Std payloads.
Libuv's MIT license, bundled-code notices, and CC BY 4.0 documentation license
are in `LICENSE`, `LICENSE-extra`, and `LICENSE-docs` inside the pinned libuv
source archive. Preserve these files with the corresponding source.
