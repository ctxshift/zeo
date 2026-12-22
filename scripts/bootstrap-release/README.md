# Build and install Zeo from a C snapshot

Use the release kit for your host. The kit contains the indexed v1 C snapshot,
the bootstrap launcher and the Zeo driver it compiles. The build requires
CMake 3.20 or newer, Ninja, and a native C compiler, SDK and linker. It uses
local inputs throughout.

| Host | C toolchain |
| --- | --- |
| `windows-x64`, `windows-arm64` | MSVC and Windows SDK in a native developer shell for the selected architecture |
| `linux-x64`, `linux-arm64` | GCC or Clang with GNU libc and the system linker |
| `macos-arm64` | Apple Clang and the macOS SDK |

On Unix the build uses the system C compiler. Set `CC` to the name or path of a
native compiler executable. The launcher resolves the compiler and Ninja
once and passes those paths to both CMake configurations. Native subprocesses
use a reduced tool path, the platform SDK environment and a private temporary
directory. Use fresh build and installation paths outside the release kit,
with existing parent directories. Choose separate names that differ by more
than letter case.

## Build and install

Obtain the kit's SHA-256 from a trusted release channel. Compare it with
`cmake -E sha256sum RELEASE.tar` before extracting into a fresh kit directory.
That archive digest authenticates the launcher itself. The launcher uses its
embedded digest to verify the unpacked support manifest and then checks the
support files, including the driver sources and native recipes, before use.
Keep the verified kit and build directories private during the build. The
checks detect edits between verification steps and assume no concurrent writer
during a step. Run on a disconnected or network-isolated host if network
access must be blocked. Replace `RELEASE.tar` with the actual release kit
filename and `HOST` with its host name.

```sh
cmake -E make_directory kit
tar -xf RELEASE.tar -C kit
cmake -DZEO_HOST=HOST -DZEO_OUT=zeo-build -DZEO_PREFIX=zeo-install -P kit/bootstrap.cmake
```

Omit `ZEO_PREFIX` to build only. Set `ZEO_JOBS` to control parallel native
compilation. The default is four jobs. The launcher authenticates the
embedded archive, manifest and complete unpacked payload against the kit's
pins before compiling any snapshot source. It checks the extracted libuv tree
before each native configuration and checks the libuv tree and Stage 1 C hashes
again before writing the build receipt. It builds Stage 0 from C and uses
Stage 0 to compile the Zeo orchestration program. That program uses Stage 0
to emit the locked Stage 1 compiler and calls CMake and Ninja to build and
install it. Both stages link libuv built from the bundled source.

The rebuilt compiler is `zeo-build/stage1/bin/zeo-dev`. The install prefix
contains the compiler under `bin` and the matching compiler sources, offline
Core and Std cache, original upstream lock, libuv source and provenance
under `share/zeo`. The Core and Std notices are in their package trees.
Libuv's licenses are under `share/zeo/licenses/libuv`. Build inputs and
binary and generated C digests are recorded in `zeo-build/build-receipt.txt`
and copied to the installation.

## Smoke test

Run these from the directory where you built and installed. On Windows
append `.exe` to the executable and use `./zeo-install/bin/zeo-dev.exe` in
PowerShell.

```sh
./zeo-install/bin/zeo-dev --help
./zeo-install/bin/zeo-dev check zeo-install/share/zeo/source/compiler/package.toml --target zeo-dev --locked --package-cache zeo-install/share/zeo/packages
```

The first command prints the compiler development driver's usage. The second
checks the matching compiler and its locked package closure. The compiler
retains the command and host coverage of the indexed development snapshot.
