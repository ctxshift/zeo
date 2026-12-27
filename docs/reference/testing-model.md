# Test source and visibility model

This document specifies the local-test design and current visibility rules.

Zeo has two test contexts. A **unit test** belongs to one implementation source
file. An **integration test** is a consumer of a package's public interface.
Physical proximity does not turn an integration test into a unit test.

## Unit tests

A named `test "..." { ... }` declaration in an implementation file belongs to
that file. It may use `private`, module-visible, and `pub` declarations with the
same rules as other code in the file. Test declarations do not contribute code
or test-only references to ordinary build artifacts.

A sibling named `<stem>_test.zeo` pairs with `<stem>.zeo` in the same directory.
The pair is exact and case-sensitive. For example, `url_test.zeo` may test
`url.zeo`; it cannot claim private access to `parse.zeo` in the same module.
The sibling is loaded only in test context and may use the paired file's
`private` declarations through a test-only resolution grant. This grant never
changes the declaration's visibility or emitted symbol identity. Ordinary
module visibility still applies to other declarations in that module. Imports
from other modules and packages still require `pub` exports. Missing pairs,
duplicate candidate names, and duplicate qualified test names are errors with
both relevant source locations when available. A test source cannot pair to a
generated or dependency-owned source, or to a verification-only `_law.zeo` file.

`zeo test` discovers unit tests in distinct local source files beneath the
package source root, excluding integration and verification-only law target
directories. Test names
include the package, module, source, and declaration name, so filters and
listings identify one case even when several targets import the same module.
`zeo check` and editor analysis validate test bodies in their test context
and require exact-case pairs for unit sidecars in the local modules they
check.

## Integration tests

Declare an executable integration target with `integration-test = true`. Existing
executable targets named `test_*` remain integration tests for compatibility;
they can migrate by adding the flag and may then use another target name. Its
test declarations and legacy `main`
are run by `zeo test`. The target must use a distinct test module, rather than
an implementation target's root module. It accesses implementation modules
through imports as an external consumer would: only `pub` declarations are
visible. Neither shared module visibility nor a nearby filename grants access
to implementation-private declarations. An integration test may define its own
private helpers. Dependencies are subject to the same public boundary.

Unit tests can use implementation details; integration tests should exercise
the public contract. Existing `test_*` fixtures that only import public APIs
continue to work. A fixture that needs private declarations should move to an
implementation file or its paired sibling instead of making the declaration
public only for testing.

## Visibility fixtures

| Source and call | Expected result |
| --- | --- |
| `url.zeo` test calls `private fn parse` in `url.zeo` | Allowed |
| `url_test.zeo` calls `private fn parse` in paired `url.zeo` | Allowed in test context |
| `url_test.zeo` calls `private fn scan` in `scan.zeo` | Rejected; point to `scan.zeo` and suggest `scan_test.zeo` |
| `url_test.zeo` calls module-visible `fn scan` in `scan.zeo` | Allowed by ordinary module visibility |
| `url_test.zeo` imports a non-public function from another module or package | Rejected |
| `test_url` integration target imports `pub fn parse` | Allowed |
| `test_url` integration target calls a non-public function, even beside source | Rejected; point to declaration and identify the public API boundary |
| `test_url` integration target uses its own private helper | Allowed |
| Ordinary build includes a test declaration or sibling test-only import | Rejected as an implementation bug |

Diagnostics for rejected access should name the required visibility boundary
and a concrete next step. They should never suggest making an internal helper
public when moving the test into the proper unit context satisfies the need.
