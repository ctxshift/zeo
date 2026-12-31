# How Zeo builds itself

A native C toolchain compiles a versioned snapshot of the Zeo compiler to
produce the first executable on a host. A source distribution uses that
executable to build the compiler from a locked source and package closure.
The installed compiler and language server are native programs.

```text
indexed generated C + native C toolchain -> Stage 0
Stage 0 + budget-adjusted copy of the frozen Zeo sources -> bridge compiler
bridge compiler + locked current Zeo sources and support inputs -> Stage 1
Stage 1 + same locked inputs -> Stage 2
Stage 1 and Stage 2 -> compare generated C, deterministic metadata and corpus results
```

Stage 0 consumes the archived C units, headers, recipes and native support
sources. Its limit of 1,024 generic specializations is enough to rebuild the
archived compiler but too small for the current compiler. The offline source
installer copies the frozen Zeo sources and raises the specialization limit
and its diagnostic to 4,096. It authenticates both files before and after
the substitution and uses the frozen packages and native recipe. This keeps
the original Stage 0 available for rollback and avoids introducing a second
prebuilt compiler as a trusted input.

Stages 1 and 2 consume the current Zeo compiler sources and vendored
dependencies. This closure includes the source needed to build libuv, rather
than relying on native library artifacts from the published standard library.
The [machine-consumed snapshot manifest](../bootstrap-snapshot-v1.json)
identifies the per-host inputs and integrity checks.

The historical [v1 snapshot kit](../../scripts/bootstrap-release/README.md)
installs Stage 1. The [offline source distribution](../../scripts/self-hosted-release/README.md)
uses v1 for Stage 0 and verifies repeated emissions from the newer bundled
compiler before installing it. The indexed v1 archive retains its original
runtime layout for replay. The current distribution ships the shared runtime
at `share/zeo/source/runtime/` beside the compiler package. The
[release qualification procedure](../development/self-hosting.md#release-gates-and-trust)
adds an independent Rust comparison and host controls.

C inventory agreement establishes a fixed point for the measured inputs.
Native linker timestamps and debug records can change executable bytes
even when C and deterministic metadata match. Archive hashes establish artifact
identity. Agreement between generations leaves shared bugs possible.
