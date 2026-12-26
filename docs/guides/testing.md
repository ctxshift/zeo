# Organizing Zeo tests

Use a same-file `test` declaration for a short check tied to an implementation detail. Put a larger unit suite in the paired `<stem>_test.zeo` file beside `<stem>.zeo`. Use a separate integration target to check the package's public API. The [working layout fixture](../../tests/fixtures/test_layout/package.toml) runs all three styles.

```text
src/
  app/
    main.zeo
    counter.zeo
    counter_test.zeo
  tests/
    api/
      main.zeo
  testing/
    testing.zeo
package.toml
```

In [counter.zeo](../../tests/fixtures/test_layout/src/app/counter.zeo), a short test calls the private `twice` function. The longer suite can move to [counter_test.zeo](../../tests/fixtures/test_layout/src/app/counter_test.zeo); it can still call `twice` because the stem and directory match exactly. A sidecar cannot call a private declaration in another file. Both layouts can use ordinary module-visible declarations, and imports from another module still require `pub`.

Integration tests live in a distinct module. The fixture declares:

```toml
[targets.verify_api]
kind = "executable"
root-module = "tests.api"
integration-test = true
```

[The integration test](../../tests/fixtures/test_layout/src/tests/api/main.zeo) imports `app` and calls its public `answer` function. It cannot reach `private` or default module-visible declarations in `app`, even if its file is moved beside implementation source. Give each integration target a root module different from every implementation target. The manifest rejects a shared root module and suggests moving the test. Integration tests may have their own private helpers.

Run the fixture from its directory with `zeo test`. Use `zeo test --list` to see stable names and source positions, `zeo test --filter "paired private"` for a focused run, and `zeo test --target verify_api` for one integration target. `zeo check package.toml --target app` checks unit-test bodies as well as implementation code. Select `app` or `verify_api` as the editor target to see diagnostics in that context. The [Rust reference integration suite](../../tests/suite/testing.rs) exercises access errors and runner output. Use the [compiler comparison](../development/compiler-differential.md) to replay the selected tests with an installed candidate.

An ordinary `zeo build` excludes named test bodies and sibling test files. `zeo test` writes executables and cache data under `build/tests/`. A failed compile never runs an older executable. A failing case reports its name, the failing expression's path and source excerpt when available, the last 64 KiB each of stdout and stderr (with a truncation notice for longer output), and a summary such as `1 passed; 2 failed`. `try` propagates a `Result<void, i32>` error after deferred cleanup. The fixture includes a tiny local `testing.expect` module so compiler tests stay self-contained. In hosted projects, declare the std dependency, write `use std;`, and call `try std.testing.expect(...)`.

Native named tests in the same module can share a compiled harness. Each case runs in a fresh process, with up to `--jobs N` cases running concurrently. On Apple Silicon, a filtered run can reuse an existing module harness when Zeo verifies that the selected tests have equivalent execution and the same native build settings. Otherwise, Zeo builds the matching cases.

When the default package has no tests and `tests/package.toml` exists, `zeo test` runs that sibling test package. This lets an HTTP command keep its WASI HTTP world separate from a CLI test world while retaining the usual root command. An explicit manifest path tests only that manifest; root tests take precedence over the sibling package.

Bare `test.expect` is rejected like every unqualified intrinsic namespace. Use the fallible `std.testing.expect` helper with `try` so deferred cleanup runs on failure.

For a WASI package, set the implementation target to `kind = "component"` with `world = "wasi:cli/command@0.3.0"`. `zeo test --target app` compiles its named unit tests as separate `.wasm` components and runs each with the pinned Wasmtime. A WASI integration target can use the same kind and world with `integration-test = true`; it still needs a distinct root module and sees only public implementation APIs. `--filter` and `--list` work for both kinds. When a package has multiple ordinary targets, select the component target with `--target` so unit tests use the intended world.

WASI tests start without directory, environment, or network access. Grant only what the fixture needs, for example `zeo test --target app --allow-dir ./fixtures::/fixture --allow-env MODE=test`. The pinned host currently supports only `--allow-net all` for network access. Each test has fresh guest memory and handles in its own process. Granted host directories are shared with the host and can retain writes across tests, so use separate directories when tests need filesystem isolation. Test artifacts remain under `build/tests/` with a `.wasm` suffix; runtime failures report the test label and source location.

Generic assertions can use an explicit interface with methods that compare
`&Self` values and render a description into caller storage. An assertion that
accepts `Result<T, E>` by value can `match move` the Result, compare the error
through a shared borrow, then explicitly dispose whichever owned payload it
received. This uses existing interface constraints and ownership checking;
the library does not need a generic bytewise comparison or an implicit drop.

Existing executable targets named `test_*` remain integration targets. They can keep their names and behavior. For a new name, add `integration-test = true`; move any fixture that calls private implementation declarations into its defining source file or exact paired sidecar. Keep integration imports limited to public API rather than making an internal helper public only for a test. The detailed visibility contract is in [Test source and visibility model](../reference/testing-model.md).

Failure reports show up to 240 characters from the source captured during test discovery. If the reported location falls outside that test file or excerpt, Zeo shows the test declaration. Each output stream retains its final 64 KiB.
