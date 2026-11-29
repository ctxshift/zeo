# Zeo 0.2.0 Windows trial

## What worked

- The public mise install succeeded in ordinary PowerShell with isolated
  configuration, data, cache, and state directories, GitHub token variables
  cleared, and GitHub CLI and Git configuration redirected to empty locations.
  `mise which zeo` and `zeo --build-info` identified the same installed
  `zeo.exe`. The compiler reported version `0.2.0`, manifest parser
  `6810816438da`, and language surface `67710440eece`.
- The public Windows ZIP matched the SHA-256 in the release manifest and
  contained both executables under `bin/`. The release compiler's quickstart
  scaffold fetched its public dependencies, passed its smoke test, and
  printed `Hello from Zeo!`. [Zeo 0.2.0 release](https://github.com/ctxshift/zeo/releases/tag/v0.2.0)
- An ordinary shell built both the quickstart and this package even though
  `cl.exe` was initially absent from PATH. Selective C imports worked once
  libclang was configured. The shipping executable imports Windows
  `KERNEL32.dll` and `SHELL32.dll`. The copied executable ran the full ConPTY
  smoke check with a system-only PATH.
- `zeo fmt --check` exited 1 on a deliberately unformatted file, and its
  SHA-256 stayed the same after the check.

## Confirmed issues and workarounds

- Running the isolated mise install below the Zeo checkout discovered the
  repository's `.mise.toml` and rejected it as untrusted. Changing to a
  temporary directory outside the checkout before running the same install
  resolved the error.
- An inherited `LIBCLANG_PATH` did not point at a usable libclang. C imports
  failed with `E0205` until the variable pointed at the LLVM `bin` directory
  containing `libclang.dll`. The plain Zeo quickstart worked without this fix.
- The CLI guide says output directories must already exist. With Zeo 0.2.0
  on Windows, both `zeo build -o nested/new/hello.exe` and
  `zeo build single.zeo -o missing/nested/single.exe` created their missing
  parent directories and succeeded.
- `BlockSize.Large.bytes()` in a test was resolved as an unknown function
  (`E0201`). Binding `BlockSize.Large` to a local before calling
  `profile.bytes()` worked.
- Borrowing the result of a call directly for C interop produced
  `E0302` (requires a local place). For fixed byte arrays,
  `intrinsic.mem.raw_ref` and `raw_ref_mut` on named arrays worked. A
  consuming descriptor cleanup needed an explicit move in the deferred call.

## Suggestions

- Include `mise which zeo` and `mise exec -- zeo --version` in the install
  instructions so users can verify the installed binary in a shell with no
  mise activation.
- Explain the separate Windows prerequisites for hosted native compilation
  and C imports in the quickstart. Include the LLVM DLL path in a small
  standalone C-linkage walkthrough.
- Add a C interop example using a fixed byte array and a consuming resource
  with deferred cleanup, and make the diagnostic for chained calls on enum
  variants point to the local binding form.
