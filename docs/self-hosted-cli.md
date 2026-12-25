# Project commands with the self-hosted Zeo compiler

Use the compiler and language server from the same installation. Run
`zeo --version` to see the compiler release. The compiler's
`zeo --build-info` and the server's `zeo-lsp --build-info` report their
executable paths and the same manifest parser and language surface IDs.
Use `zeo COMMAND --help` to see a command's options.

Create a project with `zeo init DIRECTORY`, or run `zeo init` in an empty
directory. Initialization writes a manifest, source files, a README, and
a `.gitignore`. The host template includes a runnable app and a named test.
Use `--template wasi-command` or `--template wasi-http-command` for a WASI
command. A directory that already contains files is left intact.

When the pinned dependencies are available in a local package cache, run
these commands from the generated project. Use the same cache throughout
or omit `--package-cache` to use `.zeo-packages` beside the manifest.

```sh
zeo fmt --check
zeo lock package.toml --package-cache PATH_TO_PACKAGE_CACHE
zeo check package.toml --target app --locked --package-cache PATH_TO_PACKAGE_CACHE
zeo run package.toml --locked --package-cache PATH_TO_PACKAGE_CACHE
zeo test package.toml --locked --package-cache PATH_TO_PACKAGE_CACHE
```

`zeo lock` resolves cached sources offline. Commit the resulting
`package.lock` so locked builds can verify the same package identities and
content hashes.

To load the installed MSVC toolchain into your current Windows PowerShell
session, run the command printed by `zeo env powershell`.

```powershell
Invoke-Expression (& zeo env powershell)
```

## Self-documenting CLI

- `zeo guide` opens the offline overview, and `zeo guide list` shows all topics.
  Use `zeo guide core` and `zeo guide std` to browse the library references.
- `zeo explain CODE` shows a diagnostic's causes, safe fixes, and examples.
  Use `zeo explain --list` to browse the catalog.
- `zeo map --pub --sig` lists public declarations with signatures. Use
  `--kind KIND` to filter the list.
- `zeo show SYMBOL --callers` finds checked call sites. Use `--callees` for calls
  from the declaration, `--body` for its source body, or `--symbol NAME` to
  supply the name in place of the positional symbol.

`map` and `show` use the current directory's `package.toml` by default and
accept an explicit source file, directory, or manifest. Add `--format=json`
to any of these four commands for structured output on stdout.

Use `--diagnostic-format=compact` with commands such as `zeo check`, `zeo map`,
and `zeo show` for one line per diagnostic on stderr. Use
`--diagnostic-format=json` for structured diagnostics. Set `ZEO_OUTPUT` to
`human`, `compact`, or `json` to choose the default diagnostic format. An
explicit `--diagnostic-format` takes precedence on commands that accept it.

### Compiler-specific behavior

When `zeo fmt` receives a missing `.zeo` file, the self-hosted compiler reports
`ETOOL` and the Rust reference compiler reports `E9000`.

Use `zeo verify --help` to see the options on the installed compiler. The Rust
reference compiler's `verify` also accepts `--platform` and custom compile-time
evaluation budgets (`--comptime-steps`, `--comptime-memory`, and `--comptime-ms`).

## Replay the installed CLI controls

Run from the repository root with the pinned Rust seed, the installed
self-hosted compiler and language server, and a local cache containing
the specified `zeo-std` preview and its dependencies.

```sh
mise run toolchain -- python compiler/tests/cli_project.py \
  --seed PATH_TO_SEED \
  --driver PATH_TO_INSTALLED_ZEO \
  --lsp PATH_TO_INSTALLED_ZEO_LSP \
  --package-cache PATH_TO_PACKAGE_CACHE \
  --output target/cli-project-controls
```

On Windows, use the installed `.exe` files and write the invocation on one
line. Choose a fresh output directory for each run. The controls compare
help, versions, diagnostics, all three project templates, offline lockfiles,
locked native runs and tests, and the language server handshake. The
Windows run also checks that the PowerShell command loads MSVC. The
template comparison formats a copy of the seed's sources with the
installed compiler. The lifecycle uses the generated pins unchanged.
Pass `--source-root` if the compiler was built from another checkout.
The controls verify build-info fingerprints against that source tree. The output directory retains every
CLI observation and the language server transcript.
