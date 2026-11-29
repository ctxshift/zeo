# LZ4 Inspector

Compare how well files compress with independent 4, 16, or 64 KiB LZ4 blocks.
The inspector reads files in bounded memory and reports original bytes, LZ4
payload bytes, and block count. The totals exclude framing and block headers.
The inspector opens files read-only and discards the compressed bytes.

## Build on Windows x64

Install [mise](https://mise.jdx.dev/getting-started.html), Visual Studio C++ Build
Tools with x64 MSVC and the Windows SDK, and LLVM with `libclang.dll`. From an
ordinary PowerShell session in a directory outside the Zeo checkout, install
the [published compiler](https://github.com/ctxshift/zeo/releases/tag/v0.2.0).

```powershell
mise use -g github:ctxshift/zeo@0.2.0
mise which zeo
mise exec github:ctxshift/zeo@0.2.0 -- zeo --version
```

Save the path printed by `mise which zeo` as `$zeo`, then switch to the
directory containing this README. Set `LIBCLANG_PATH` to your LLVM `bin`
directory if Zeo cannot find libclang automatically.

```powershell
$zeo = '<path printed by mise which zeo>'
$env:LIBCLANG_PATH = Join-Path $env:ProgramFiles 'LLVM/bin'
powershell -NoProfile -ExecutionPolicy Bypass -File ./prepare.ps1
& $zeo fmt --check
& $zeo check
& $zeo test
& $zeo build --profile shipping
```

The preparation script downloads only the two upstream sources and their
license, pins the commit behind [LZ4 v1.11.1](https://github.com/lz4/lz4/releases/tag/v1.11.1),
and checks each file's SHA-256 before using it. Zeo compiles `lz4.c` into
`build/lz4-inspector.exe`. Keep `src/vendor/lz4/LICENSE` with a redistributed
binary.

## Use the inspector

Give it one or more file paths from an interactive terminal. For a quick trial
from the example directory, compare the README and the upstream C source.

```powershell
./build/lz4-inspector.exe README.md src/vendor/lz4/lz4.c
```

Use Up and Down to select a file, Left and Right to change the block size, and
Enter to measure. The keys `k`, `j`, `h`, and `l` also navigate. Press Escape
or `q` to return to the shell. Each measurement runs synchronously.

Zeo owns navigation, measurement state, file descriptor lifetime, the block
loop, and the payload comparison. The Windows adapter handles the console,
Unicode command-line paths, and file reads. The application calls the upstream
LZ4 API through a selective C import.

## Reproduce the terminal check

With Python 3.10 or newer and a compatible PyWinPTY wheel, run the smoke script
against the shipping build. The script copies the executable into a temporary
directory and launches it with a system-only PATH in Windows ConPTY.

```powershell
python -m pip install --target ./build/pty pywinpty==3.1.2
$env:PYTHONPATH = (Resolve-Path ./build/pty).Path
python ./smoke.py ./build/lz4-inspector.exe
```

The check drives arrow keys and Enter through repetitive, random, empty, and
missing inputs. It checks help and redirected-input behavior, then verifies the
alternate screen closes and the copied process exits with status zero.
