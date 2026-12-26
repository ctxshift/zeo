# Project commands with the self-hosted Zeo compiler

Begin with a candidate from the
[offline source distribution](../../scripts/self-hosted-release/README.md).
The installer provides `bin/zeo-dev` and `bin/zeo-lsp` under the same
prefix. The released Rust compiler uses the `zeo` command documented in
[CLI and packages](cli-and-packages.md).

## Select and identify the candidate

Use the absolute installation prefix so the same binaries are selected after
you change directories. Substitute your prefix for `/path/to/zeo-install`.

```sh
zeo_prefix=/path/to/zeo-install
zeo_candidate="$zeo_prefix/bin/zeo-dev"
"$zeo_candidate" --build-info || exit $?
"$zeo_prefix/bin/zeo-lsp" --build-info || exit $?
```

On Windows, use the installed `.exe` names in PowerShell.

```powershell
$zeoPrefix = 'C:/path/to/zeo-install'
$zeoCandidate = Join-Path $zeoPrefix 'bin/zeo-dev.exe'
& $zeoCandidate --build-info
if ($LASTEXITCODE -ne 0) { throw 'Candidate compiler identity check failed' }
& (Join-Path $zeoPrefix 'bin/zeo-lsp.exe') --build-info
if ($LASTEXITCODE -ne 0) { throw 'Candidate language server identity check failed' }
```

Check that both reported executable paths are under the expected prefix and
that the manifest parser and language surface IDs agree. For qualification,
record both outputs and use the installed receipt to identify the candidate
revision. A shared version string is insufficient to identify a build.

## Create and test a project

From an empty parent directory, create an app in a fresh directory. The host
template writes a manifest, source files, a README, a `.gitignore` and a named
test. Add `--template wasi-command` or
`--template wasi-http-command` to create a
[WASI command project](../reference/wasi-components.md#self-hosted-compiler).

Run the following commands in a POSIX shell with the host C toolchain
available. On Windows, run native commands from a developer shell or load MSVC
using the [current-shell setup](cli-and-packages.md#quick-compile-and-run).
Invoke the same executable as `& $zeoCandidate` in PowerShell and use
`$zeoPrefix` when constructing paths to the installed inputs.

```sh
"$zeo_candidate" init hello || exit $?
cd hello || exit $?
"$zeo_candidate" fmt --check || exit $?
```

The candidate resolves dependencies offline. Before running `lock`, populate
`.zeo-packages` beside the manifest with the requested versions. Copy a
prepared cache there or run the released Rust compiler's `fetch package.toml`
from the new project directory. If using a different cache, pass
`--package-cache DIR` to each dependency-resolving command below.

```sh
"$zeo_candidate" lock package.toml || exit $?
"$zeo_candidate" check package.toml --target app --locked || exit $?
"$zeo_candidate" run package.toml --locked --runtime-root "$zeo_prefix/share/zeo/source" || exit $?
"$zeo_candidate" test package.toml --locked --runtime-root "$zeo_prefix/share/zeo/source"
```

Commit `package.lock` to pin the resolved
package identities and contents. The host template prints `Hello from Zeo!`,
and its named test should pass.

Use the selected candidate with `COMMAND --help` to check its options.
See the [CLI reference](cli-and-packages.md#self-documenting-cli) for source
inspection. On a missing format input, the self-hosted compiler reports
`ETOOL` and the Rust compiler reports `E9000`.
