# Cross-compile hosted targets

Build the compiler and host-native programs with MSVC on Windows, Clang on
macOS, or GCC or Clang on Linux. Zig is optional. The self-hosted driver
requires `CC="zig cc"` for a native target that differs from the host,
including a change of architecture on the same OS.

From the repository root on Windows, Linux (including WSL2), or macOS,
install the pinned Zig version once. With the self-hosted driver on PATH,
run these commands in PowerShell or a POSIX shell:

```sh
mise run deps:zig
mise run native:cross -- zig version
mise run native:cross -- zeo-dev build examples/rectangle.zeo --native-target aarch64-linux -o rectangle-arm64
```

Replace `zeo-dev` with the path to your driver if needed. The task selects
Zig and sets `CC` only for that command. Run the resulting program on the
target platform. On Linux Arm64, choose `x86_64-linux` to exercise a cross build.

| Zeo target | Zig target for cross compilation | Executable format |
| --- | --- | --- |
| `x86_64-linux` | `x86_64-linux-gnu` | x64 ELF |
| `aarch64-linux` | `aarch64-linux-gnu` | Arm64 ELF |
| `aarch64-macos` | `aarch64-macos` | Arm64 macOS Mach-O |

Outside this checkout, put Zig on PATH and set `CC` to `zig cc` in the build
environment. The driver also accepts a quoted path to Zig followed by `cc`.
For example:

```text
zeo-dev build app.zeo --native-target aarch64-linux -o build/app
```

Use `--kind shared-library` or `--kind static-library` with loose source.
Package builds take the artifact kind from the selected manifest target. The
tuple selects compile-time predicates, C overlays, and native assets. Supply
additional objects or regular archives with repeatable `--link-input`.
Static-library builds accept object inputs. Cross builds require C sources and
explicit foreign declarations for interop. Run and test use the host tuple.
A matching native tuple keeps Zig's host target and SDK selection.
On a macOS Arm64 host, leave `MACOSX_DEPLOYMENT_TARGET` unset to let
the driver account for the minimum macOS version required by the link
inputs. If you set it explicitly, a version below that minimum fails
without replacing the previous output. Check the resulting minimum with
`xcrun vtool -show-build <executable>`.

Zeo checks link inputs and the staged image before replacing the requested
output. Zig dependency records protect the C translation units and all headers
read by the compiler, including indirect headers. A build with incomplete
dependency records fails before publishing the requested output. Zig builds
compile and link with fresh native artifacts. With caching
enabled, a cross build publishes immutable generated C snapshots under
`targets/<tuple>/generated`
inside the cache directory. The compiler checks cache paths against declared inputs before staging. `--cache-dir` selects the cache root.
`--no-cache` leaves generated C in private build staging for that invocation.

## Replay against the seed

Run from the repository root with Zig available and the compiled driver built
from the sources under test.

```text
node scripts/dev.ts verify native-cross --seed SEED --candidate DRIVER --runtime-root . --out target/native-cross-replay
```

Select `--library-fixture manifest` to exercise the package entry points for
shared libraries, archives and their consumers. The default uses loose sources
for those cases. Add `--review-controls` to check C overlay order, empty
macro replacements, language standards, target guards, cache collisions, and
shared-library identity and exports.

The replay records exit status, diagnostics and compiler digests, checks the
output headers and cache layout, and runs executables that match the host.
Run cross-target executables separately on the corresponding target or runner.
See the [self-hosting matrix](self-hosting.md#host-and-output-matrix) for the bootstrap hosts.
