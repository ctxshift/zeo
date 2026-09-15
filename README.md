# Chalk bootstrap

The first executable slice of the language design: a single `.lang` source file
is parsed, checked, lowered to C11, and compiled into a host executable.
This implements Bees `lang-7` under [ADR 0012](docs/adr/0012-c-output-first.md).

## Pinned toolchain

| Component | Bootstrap version |
| --- | --- |
| Implementation language | Rust, edition 2024; standard library only |
| Rust compiler | `rustc 1.91.1 (ed61e7d7e 2025-11-07)` |
| Cargo | `1.91.1 (ea2d97820 2025-10-10)` |
| C toolchain | Zig `0.16.0`, `zig cc` reporting Clang `21.1.0` |
| C dialect / options | C11, `-pedantic-errors -O0` |
| Validated host | Windows x86-64; Rust MSVC host, Zig Windows GNU output |

`rust-toolchain.toml` pins Rust and `.mise.toml` pins Zig and Bees. Install Rust
through rustup and run `mise install` for the mise tools. On Windows the Rust
MSVC host also needs the Visual Studio C++ build tools and Windows SDK. The
bootstrap checks Zig's exact version before invoking it, and generated C checks
for a host with a C `int` that can represent `i32`. Other targets and toolchains
have not been validated by this slice.

## Build and run

From the repository root, with the pinned tools on `PATH`:

```powershell
cargo build --locked
New-Item -ItemType Directory -Force build
cargo run --locked -- build tests/fixtures/control_flow.lang -o build/program.exe
./build/program.exe
$LASTEXITCODE # 42
```

The CLI accepts `chalk build SOURCE -o OUTPUT` and
`chalk emit-c SOURCE -o OUTPUT`. `emit-c` exposes checked C without invoking a C
compiler, for inspection or independent compilation. Output directories must
already exist. Build staging uses a temporary directory next to the requested
output; the executable is published only after successful C compilation. A
failed build leaves an existing output untouched, so callers must check the
compiler's exit status before running it. Neither command can overwrite its
source file. CLI and compilation failures return status 1 and diagnostics on
stderr; source diagnostics use `path:line:column: error: message`.

## Implemented source subset

The [source grammar](docs/source-grammar.md) supplies the spellings. This
bootstrap supports:

- Ordinary named functions with explicit parameter and return types, direct
  calls, forward references, and recursion. Parameters are non-reassignable.
- `bool`, `i32`, and `void` results; `bool` and `i32` parameters and bindings.
- Initialized `const` and `var` locals, optional type annotations, assignment to
  mutable locals, and nested lexical scopes. Duplicate names in one scope fail;
  a nested scope can shadow an outer binding.
- Explicit `return`, `if` / `else if` / `else`, `while`, `break`, and `continue`.
- Boolean literals, `!`, short-circuit `&&` / `||`, and same-type equality.
  `i32` also supports `<`, `<=`, `>`, and `>=`; comparisons cannot chain.
- Decimal, hexadecimal, octal, and binary `i32` literals, digit separators, and
  signed literal initialization including `-2147483648`. Out-of-range literals
  fail before code generation. `()` is the void value; assignment produces void.
- UTF-8 files, an optional initial BOM, ASCII identifiers, comments, and trailing
  commas in parameter and argument lists.

The bootstrap entry convention is `fn main() -> i32`; its result becomes the
host process exit status (whose observable range is platform-dependent). This
is a bootstrap convention, not a completed application/runtime API. C lowering
sequences call arguments and non-short-circuit operands left to right using
local temporaries; logical right operands execute only when required.

This is a subset, not full 0.1 conformance. Uninitialized locals, void bindings
and parameters, visibility, modules, allocations, resources, generics, foreign
calls, and the other design features are not implemented. Non-void functions
need a structurally guaranteed return; the checker conservatively assumes a
loop may terminate. Integer arithmetic and runtime negation remain in
`lang-12`; unsupported operations are rejected rather than lowered to unchecked
C arithmetic. Language execution here uses stack locals and direct calls with
no language heap allocation or implicit cleanup. The hosted Rust compiler uses
its own standard-library allocations.

## Validation

```text
cargo check --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Tests exercise the compiler CLI and actual generated executables. They cover
positive programs, malformed and incorrectly typed counterparts with exact
locations, scope and mutability checks, return checking, literal boundaries,
short-circuit evaluation, and build failures. Negative semantic cases run with
an empty `PATH` to verify rejection occurs before the C toolchain is invoked.
The C toolchain is required for executable tests. These are correctness checks,
not evidence of persistent object reuse or the optimized-iteration performance
target; those belong to later issues.
