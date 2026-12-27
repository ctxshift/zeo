# Package law targets

The [manifest](package.toml) declares two law targets. The serialization
law quantifies over both Boolean flags and checks that the public encoder and
decoder round-trip through a byte. The arithmetic law checks two successive
increments from zero. The app also has one inline and one paired law. Both
call the same file-private implementation helper.

Run these commands from the repository root using the current Zeo CLI and the
[pinned Lean installation](../../README.md).

```sh
zeo verify check verification/lean/tests/package-laws/package.toml --proofs verification/lean/tests/package-laws/proofs -o target/package-laws
zeo verify check verification/lean/tests/package-laws/package.toml --target serialization --proofs verification/lean/tests/package-laws/proofs -o target/serialization-law
```

The suite reports four distinct laws and eight audited law theorems. The
serialization target reports one law and two audited law theorems. Run the
same manifest with `verify export` and omit `--proofs` to inspect the
obligations without Lean.

```sh
mise run toolchain -- zeo run verification/lean/tests/package-laws/package.toml
mise run toolchain -- zeo test verification/lean/tests/package-laws/package.toml
mise run test:rust -- --test verify_cli package_law_targets
mise exec -- cargo test --locked --test verify_cli package_law_targets '--' --ignored --test-threads=1
```

The ordinary executable exits successfully and the test runner reports one
passing test. The CLI regressions also cover target selection, rejected access
to private functions, overlapping roots, filesystem aliases, and an invalid
proof-only import that leaves ordinary commands usable. The ignored test checks
both proof selections and changes the decoder in a temporary CRLF copy to
confirm Lean rejects the false round-trip claim.
