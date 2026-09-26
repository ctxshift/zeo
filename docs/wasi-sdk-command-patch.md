# WASI 0.3.1 command startup with wasi-sdk 34

wasi-sdk 34 supplies a WASI 0.3.0 command startup object. Its exported function
and component type metadata carry `0.3.0`, even when a Zeo target selects the
official 0.3.1 WIT world. The SDK release is pinned, so a 0.3.1 command build
would otherwise produce the wrong world.

For a 0.3.1 command, Zeo reads the SDK's `crt1-command.o`, checks its exact
SHA-256, changes the equal-length `0.3.0` version strings to `0.3.1`, checks
the resulting SHA-256, and writes the patched object into that build's scratch
directory. The linker uses `-nostartfiles` and that object. The installed SDK
and its receipt stay untouched. A 0.3.0 command uses the original SDK path.

| Host | SDK 34 input SHA-256 | Patched SHA-256 |
| --- | --- | --- |
| Windows x64 | `8a19f6bf568481e2d7a91caa3b80da7d912a36649db870176f12881f1dd5f420` | `bec7be94f51e1a72cb3932ccb708c5eaeb4b2a1f9a1bf0043b3dacefed5e4011` |
| Linux x64 | `c04481eba27a3401d63e9d1bdbaeb00c08860ae01899688e148e6ce993501454` | `e9ed6a43ad9653368c61afce18ebf3904cf785cc37cbe073a16283a4e0f904a4` |

The inputs are from the pinned [wasi-sdk 34 release](https://github.com/WebAssembly/wasi-sdk/releases/tag/wasi-sdk-34). The [upstream startup source](https://github.com/WebAssembly/wasi-libc/blob/main/libc-bottom-half/crt/crt1-command.c) names `wasi:cli/run@0.3.0`. This is a version-only patch; it does not adapt changed interface shapes. Zeo validates the linked component against the selected exact world and runs both versions with the pinned Wasmtime host. If an SDK file differs, the build fails rather than patching an unknown object.

Remove this patch when a pinned SDK provides a tested 0.3.1 startup object.
Replace the object hashes, run the Windows and Linux command and std consumer
tests, and retain 0.3.0 as an explicit compatibility world.
