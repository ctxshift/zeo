# Zeo

Zeo is a systems programming language with checked references, explicit resource ownership, and errors you handle as values. Its Rust compiler translates Zeo to C11 and uses a C toolchain to build native programs and libraries. It also supports freestanding C output and WASI 0.3 components.

Visit [zeolang.com](https://zeolang.com) to browse the feature guide, getting-started instructions, and core values. The site's static source files live in `site/`.

To refresh the site after editing a guide or example, install the locked dependencies
with `npm ci --prefix editors/vscode --ignore-scripts` and
`npm ci --prefix scripts/site --ignore-scripts`. Run
`mise run dev -- site build` with Cargo on PATH. See the
[repository commands](scripts/README.md) for other automation.
Mark Zeo examples with a `zeo` Markdown fence or a `language-zeo` class on
the HTML code block. The generator uses the editor grammar and the local
`zeo-lsp` to embed highlighted code in the static pages.

The [Publish Zeo docs workflow](.github/workflows/docs.yml) rebuilds the site
when its documentation or compiler inputs change on `main`, deploys it to
Cloudflare Workers, and checks the public pages. It
reads the repository variable `CLOUDFLARE_ACCOUNT_ID` and Actions secret `CLOUDFLARE_API_TOKEN`.
To retry a deployment after changing credentials, run the workflow on `main`
from the Actions tab.

## Quickstart

Install Zeo 0.3.5 and its language server with [mise](https://mise.jdx.dev/getting-started.html):

```sh
mise use -g github:ctxshift/zeo@0.3.5
mise which zeo
mise exec -- zeo --version
```

Run these commands outside the Zeo source checkout to avoid loading its contributor mise configuration. Activate mise in your shell to run `zeo` directly.

For a manual installation, download the [Windows x64 ZIP](https://github.com/ctxshift/zeo/releases/download/v0.3.5/zeo-v0.3.5-windows-x64.zip),
[Windows Arm64 ZIP](https://github.com/ctxshift/zeo/releases/download/v0.3.5/zeo-v0.3.5-windows-arm64.zip),
[Linux x64 archive](https://github.com/ctxshift/zeo/releases/download/v0.3.5/zeo-v0.3.5-linux-x64.tar.gz) (Ubuntu 22.04 or compatible),
[Linux arm64 archive](https://github.com/ctxshift/zeo/releases/download/v0.3.5/zeo-v0.3.5-linux-arm64.tar.gz) (Ubuntu 24.04 or compatible), or
[Apple Silicon macOS archive](https://github.com/ctxshift/zeo/releases/download/v0.3.5/zeo-v0.3.5-macos-arm64.tar.gz).
Compare the archive's SHA-256 hash with [SHA256SUMS](https://github.com/ctxshift/zeo/releases/download/v0.3.5/SHA256SUMS), extract it,
and add the extracted `bin` directory to your PATH.

Native programs need a C toolchain:

- On **Windows**, install Visual Studio C++ Build Tools with MSVC for your host architecture and the Windows SDK. An ordinary PowerShell session works.
- On **Linux or WSL2**, install GCC or Clang inside your Linux environment. Make it available as `cc`, or set `CC` to the compiler.
- On **Apple Silicon macOS**, install the Xcode Command Line Tools with `xcode-select --install`.

Building the compiler and ordinary host-native programs requires no Zig installation.
If you use the released `zeo` to build for a different OS or architecture
(for example, Windows to Linux), [install Zig on the build machine](docs/guides/native-cross.md#using-a-released-compiler).

For projects that import C or C++ headers on Windows, also install LLVM and point `LIBCLANG_PATH` at the directory containing `libclang.dll`. The [LZ4 Inspector example](examples/lz4-inspector/README.md) walks through a native build with fixed byte buffers and explicit handle cleanup.

```sh
zeo init hello
cd hello
zeo fetch
zeo test
zeo run
```

`zeo init` declares the hosted `zeo-std` dependency as `std`. After fetching
it, `use std;` makes its APIs available in a source file. A portable package
can declare `zeo-core` as `core`. The standalone examples in this repository
use `use intrinsic;` when they need compiler primitives without a package.
See [CLI and packages](docs/guides/cli-and-packages.md) for manifests and build commands.

## Build Zeo from source

From the root of your Zeo checkout:

```sh
mise trust
mise install rust
mise run example -- examples/rectangle.zeo
```

The first run builds the compiler. The program checks the area of a rectangle and exits with status `0` on success. You will see build output followed by your shell prompt.

```zeo
fn area(width: i32, height: i32) -> i32 {
    return width * height;
}

fn main() -> i32 {
    if area(6, 7) == 42 { return 0; }
    return 1;
}
```

To see how the return value reaches your shell, change `42` to `41` in [rectangle.zeo](examples/rectangle.zeo) and run it again. The program now returns `1` and mise reports a failed task.

## Learn the language

- Start with the [language tour](docs/guides/language-tour.md) for functions, structs, enums, pattern matching, and error handling.
- Learn how [ownership and memory](docs/language/memory-and-regions.md) work when a program borrows storage or releases a resource.
- Explore [generics and compile-time execution](docs/language/generics-and-comptime.md), [async tasks](docs/language/async.md), and [runnable examples](examples/).
- Try [source verification with Lean](docs/guides/source-verification.md) to check a law about a runnable Zeo function.

## Project status

The [language tour](docs/guides/language-tour.md#implemented-source-subset) describes the implemented language. The compiler supports native [C](docs/reference/c-interop.md) and [C++](docs/reference/cpp-interop.md) interoperation. For WebAssembly, see the [supported component workflows](docs/reference/wasi-components.md) and [WASI async bindings](docs/reference/wasi-async.md). On Apple Silicon, a source build supports native executables with Apple Clang and the pinned WASI command toolchain. The [package guide](docs/guides/cli-and-packages.md#package-commands-and-tests) describes the macOS standard library requirement.

## Contribute

Follow the [contributor guide](docs/development/contributing.md) to build the editor, run a focused compiler test, or find the source for a feature. Read the [core values](docs/core-values.md) for the principles that guide design decisions, and browse the [documentation index](docs/README.md) for language references, compiler internals, and ADRs.

## Check the examples

Run `mise run examples:verify` to build the checkout compiler and exercise
the examples. The [development CLI](scripts/README.md) also accepts
`--loose` and `--packages`. Windows x64 covers the full set, including the
interactive LZ4 inspector. The [weekly workflow](.github/workflows/examples.yml)
runs the same command and checks for changes to tracked examples.
