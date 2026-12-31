---
status: accepted
---

# Parallel native compilation and validated depfile object caching

## Context

Independent dirty units can run concurrently. Persistent reuse needs a sound
record of what each compiler and preprocessor actually read.
On Windows, drivers can accept the same command-line syntax and produce
compatible objects while selecting different headers and runtime inputs.

## Decision

Use bounded parallel compilation with deterministic output and link
ordering. For drivers using dependency files, compare discovery
and production depfiles and track selected headers, ordered search roots,
negative lookups, tool identities, environment and flags. Require a
preprocessor transcript where static resolution cannot account for dynamic
includes or framework precedence. Build without persistent object reuse
when the driver or its dependency closure cannot be validated.

Keep the Windows host default predictable by using MSVC when no compiler
is selected. Allow explicit selection of `clang-cl` with the Windows SDK
and MSVC libraries. Installing LLVM alone must not change the default.
Treat the drivers as distinct cache identities. Never infer support for
MSVC-specific preprocessing proofs from command-line compatibility.

On Windows x64, prefer the default MSVC path for its generated C batching
and ability to reuse a validated system link with staged native libraries.
Clang can shorten cold builds and edits in multi-module applications, but
the advantage varies by workload. Small programs and unchanged compiler
builds favor MSVC. Both paths need the Windows SDK and MSVC libraries, so
selecting Clang also adds a toolchain prerequisite. Keep it opt-in.

Honor an explicit compiler selection. If it cannot run, diagnose the
selection instead of silently substituting another compiler. Keep the
[standalone C11 contract](0012-c-output-first.md) independent of this choice.

On Windows x64, explicit `clang-cl` selection can reuse generated C objects
using a separate proof. Capture the driver's preprocessing and object
compilation plans and use their resolved arguments for the observed jobs.
Key the proof and objects by the resolved plans and compiler image. Observe
the ordered include roots, including Clang's resource headers and the SDK
paths. The include report must identify readable files whose contents and
lookup candidates can be observed through publication. A first observation
of a header requires matching preprocessing under its held handle. Literal
include-next and include-existence probes can use the same observed search
topology. Unknown plan or report formats, active driver configuration files,
unobserved searches, pragmas with unobserved dependencies and preprocessing
diagnostics use the live driver. A build whose effective Clang compile plan
cannot be authenticated skips persistent object and link reuse.

Without a proof that covers the selected driver's search behavior, compare
the preprocessed input used for object selection with a fresh observation
before publication. An object hit alone cannot establish that headers
remained unchanged while the build ran.

On POSIX, express package include roots under the editable checkout relative
to that checkout, preserving search order. A C object built by a qualified
system driver without LTO can reuse a transcript across checkouts when only
the checkout prefix in compiler line markers changes. Qualify GCC's selected
assembler as part of its driver check, including lookup on `PATH` when GCC
reports a bare tool name. Keep the checkout in the identity for unverified
tools, since a wrapper can change object bytes without changing the transcript.
Leave expanded tokens and external paths in the proof. Keep checkout paths
for local filename macros, macro-based
includes and preprocessed code that can still observe its physical filename.
Skip persistent object reuse if inline assembly exceeds a simple symbol alias,
since the preprocessor depfile cannot prove its filesystem inputs. The Apple
SDK transcript fallback revalidates rebased checkout files and installed
headers before replay. A private C source edit or a newly selected header
invalidates the affected translation units and their link. An independent unit
can reuse its object when its inputs and preprocessing still match.

On Apple silicon, resolve the default C driver through the search path before
granting stock toolchain reuse. A wrapper earlier on that path keeps its own
checkout identity. Within a validation pass, SDK aliases and their resolved
targets share a content digest. Check lookup paths separately so a retargeted
alias or a new shadow still invalidates the proof.

On Apple silicon, a filtered test may run the full harness only when selection
cannot affect native code. For generated units on a stock toolchain, replay
the recorded preprocessing proof when static lookup evidence is insufficient.
Require installed headers, matching object and executable contents, and a
valid link before dispatch. A failed check falls back to a separate filtered
build so custom headers and native initializers retain their selection semantics.

## Consequences

Object reuse can avoid recompilation across processes. Linking is a separate
reuse decision with its own dependencies. The
[toolchain internals](../architecture/toolchain-internals.md) distinguish
driver coverage.
Compare both cold builds and unchanged rebuilds before changing defaults.
Faster object generation can coexist with more expensive input validation.
