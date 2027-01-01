---
status: accepted
---

# Bound incremental work by observed dependencies

## Context

[Core Value 3](../core-values.md#3-fast-sound-incremental-compilation) applies
to both the self-hosted compiler and user programs. An object cache can hit
on every unit while the driver still spends most of a build validating files
or launching tools. A fast check can also conceal an expensive link. Each
stage needs a reuse boundary and a way to observe the work it performs.

## Decision

Track the inputs each computation observes and the result its consumers use.
Keep reusable results across CLI invocations where validation costs less than
recomputation. When an input changes, recompute the affected result. Stop
propagating invalidation along an edge when the observed result is provably
unchanged. A stable public signature alone cannot prove that all uses are safe.

| Change | Work that must be reconsidered | Work eligible for reuse |
| --- | --- | --- |
| Ordinary private body | Its diagnostics, implementation and affected executable | Callers that observe only an unchanged interface |
| Exported type, layout or task frame | Consumers of the changed facts | Independent definitions and units |
| Generic, inlined or comptime body | Instances, callers or evaluations that consume the body | Unrelated instances and ordinary interface users |
| Native header, search order or toolchain | Affected preprocessing, objects and links, including newly selected paths | Independent Zeo analysis |
| Link-only option or missing output | Link selection or validated output restoration | Compatible objects |

Preserve [private function boundaries](0005-private-function-compilation-boundaries.md)
regardless of [physical unit layout](0013-multi-file-modules-with-separate-compilation.md).
Share compatible semantic results across checking and building. A check must
be able to produce diagnostics without generating or linking a native executable.
Keep work specific to shipping optimization out of ordinary edit checks.

For a selected manifest target, production and test-visible checks share the
validated package graph, including the lock and controlled generated inputs.
Each process rebuilds that graph from live manifests and verifies the full
registry payload against the lock. Target setup gets its own copy of the graph.
Discover editable sources and resolve imports in each view. For a published
package, resolve module membership from the verified payload inventory.
Compare the bytes read for each selected source with its verified digest
before parsing. This applies when a source is first selected in the
test-visible view, even if evaluation of the production view has finished.
If the manifest executes an uncontrolled step, repeat package preparation
for the test-visible view.

Manifest checks can opt in to reusing whether an exact source contains a
top-level test. This result comes from a successful parse and can shorten the
test discovery scan. Bind it to the running compiler, format and digest of the
bytes read in the current view. The directory walk still observes current
files. Parse all selected sources and construct their current diagnostics and
locations. A private edit misses the scan for that file when it is probed.
Changed manifests, locks, generated inputs, and imports can change which
files are examined. Unchanged probed files still qualify for reuse.

Native builds can restore a clean parse tree keyed by the running compiler and
the source bytes read in the current invocation. The tree stores file-local
offsets. Rebuild source membership and bindings from the live inputs before
using the tree for checking. A private edit reparses the edited file and can
reuse the parse trees of unchanged files. The current source manifest binds
the request to one input snapshot. An invalid manifest or checked artifact
requires checking again and can still reuse independently validated trees.
For a source-only async validation failure eligible for caching, store the
diagnostic kind and file-local range. Rebuild its location from the current
source and the path spelling supplied by the current invocation.

Manifest checks can also opt in to restoring successful per-definition
validation from a previous command. Construct the current declaration
environment before using that result. The environment includes
target capabilities, ordered package and source declarations, and the
production or test view. A concrete body can be checked independently when
its validation uses local scalar expressions or an unguarded selection over
a payloadless enum, and yields no evidence consumed by another stage. Reuse
requires matching body contents as well as a matching environment. Type and
ownership failures are evaluated against the current
source and rendered from its current spans.

The first boundary keeps generic, inline, comptime, and async declarations
in the environment and checks their dependent work live. A private ordinary
body edit leaves the declaration environment intact and rechecks the edited
body. Declaration changes conservatively invalidate the environment. Persist
successful results in bounded slots and bind them to the running compiler image
and format. An ambiguous image or damaged entry falls back to checking.
Keep clean checking as the default while validation overhead can exceed the
work saved. The checked-build snapshot and the
editor's overlay analysis have additional consumers of checker state and
keep their own reuse policies.

On Linux, each compiler identity observation streams SHA-256 over the running
image from a single open proc descriptor. The descriptor keeps selecting the
executed file after pathname replacement. A change only to ctime permits one
complete reread of that descriptor. The repeat must have stable metadata and
produce the same digest. Incomplete reads and unresolved changes make the
identity unavailable. Only the complete byte digest can establish identity.
Use the host's optional OpenSSL 3 SHA-256 through the process's trusted
library loader. If the backend is unavailable or fails, restart with the
bundled SHA-256 on the same open image. The image digest and cache keys have
the same meaning with either backend.

Generated C for separately compiled units uses function-relative identities
for local bindings and loop labels. Task suspension sites use their order
within the function's checked body, shared by frame fields, dispatch and
resumption. An edit to an await operand can leave its suspension site and
frame layout intact. Changes to consumed layout or body facts can still
change the emitted bytes.

Keep checked and generated snapshots by compiler, build configuration,
comptime resource limits and input content within the cache retention
limits. A revert can restore a verified snapshot without checking or
generating C again. Derive source digests from the bytes that the checker
consumed. Verify live inputs before publishing a snapshot and again before
installing the output, including after a cache hit. Observe the exact bytes
read by template build steps and comptime file inputs, and carry their
digests to publication even when frontend caching is disabled. Observe
build-step environment values by their exact byte digests. Bind a generated-unit index
to its snapshot and emission configuration, including the target guards for
native builds and C export.

Native public-unit emission can reuse a source unit across snapshots when
its exact source, emission configuration and generated declarations match.
The compiler constructs the current checked program and the unit's C prelude,
including the signatures and frame layouts the unit consumes. It then verifies
the checked operations, operands, local bindings and source locations used
by eligible synchronous bodies. Unsupported bodies continue through full
emission. A private edit invalidates the edited source unit. An independent
unit can restore verified C bytes and skip emitting its bodies. A change to
an observed signature or frame layout invalidates the consumer's proof.
Report a unit as reused only when the compiler restores its verified
artifact. Content-addressed storage deduplication is independent of emission.

On Windows, large frontend snapshots use content-addressed packs to reduce
file opens on the first unchanged build. Snapshots with at least 256 checked
shards store up to 256 shards and 2 MiB per pack. Snapshots with at least 128
generated C units store up to 64 units and 16 MiB per pack. Units with
independent proofs keep loose C payloads so a private edit can restore each
eligible unit without opening its previous snapshot's pack. Versioned indices
select the authoritative location for each entry. The driver authenticates
each pack, decodes each checked shard, and verifies each C unit copied to
native staging. Missing, truncated, or corrupt packs cause the driver to
rebuild the affected frontend snapshot.

Windows verifies a packed C unit by reading back its exact bytes through the
same handle that created the private staged file. The handle excludes writers
and replacement until it closes. This removes a path lookup and reopen for each
unit while retaining the per-unit digest and the existing corrupt-cache fallback.

Pack groups are anchored to entry order, so an entry growing past a byte
limit can split its group without shifting later groups. Packed entries have
a single authoritative copy. Small snapshots and entries
larger than a pack use loose files. The Windows loose reader uses up to 16
readers and 64 MiB of payload buffers, with ordinary reads for files outside
its limits. Packs count toward the normal cache retention limits.

We accept extra writes on a private edit to reduce file opens on unchanged
builds. In the 128-unit Windows generated-cache control, changing one
function rewrote one 64-unit pack, including 63 unchanged units. The other
pack stayed intact. Keeping native object keys independent of pack identity
let the compiler reuse 127 objects, compile one and relink.

For builds, keep the last successful observation for each checking configuration as
the baseline for compiler and transfer diagnostics and semantic comparisons.
Advance it when output publication succeeds. A retained snapshot restored
by a revert becomes the baseline for the next edit.

After regeneration, the verified C bytes are the observed result for native
compilation. Regenerate C when its cache artifact is damaged, then apply
normal object and link validation to the regenerated input. Header imports
require a complete record of the header bytes the checker observed and any
generated adapters before the driver can restore them through the
generated-unit index.

In native C emission by source unit, identify internal functions and statics
by source file, name, and order among declarations with that name. Traverse
declarations and their methods without counting nodes in bodies or
initializers. Keep the name lookup scoped to each file so identical names in
other files do not add lookup work. A specialization qualifies file-private
types with their declaring source and identifies the declarations backing
views, closures and tasks. Its identity includes nested types, captures,
signatures and task arguments. Imported C records include the declaring
import and the native spelling. Private body edits and newly added unrelated
private functions preserve the emitted names used by unchanged callers.

After cache lookup, the driver can compile independent native object misses in
bounded groups. Each compile owns its staged inputs, object, dependency output
and diagnostic transcript. The driver collects results and reports diagnostics
in input order, including preprocessing failures. It drains the group before
linking and retires each process tree before releasing staging. A build
invoked through one of its native jobs compiles serially within that slot.
The limit affects execution only. An ordinary private edit recompiles just
the object whose observed C bytes changed, then selects or rebuilds its
dependent link.

Within a generated C preprocessing batch, checked iteration builds using
MSVC can refill a worker slot as soon as its child finishes. One expensive
unit can otherwise leave the other workers idle until the whole group ends.
Each child still validates and holds its own staged preprocessed input
through compilation. The driver buffers completion statuses and consumes
diagnostics and object results in input order. It stops issuing work when
it observes a failure and reports the first failure in that order. The
preprocessing, object reuse and final publication boundaries still apply.

The MSVC dependency proof requires the default compiler in a native x64
or Arm64 installation. Both the host and target directories must match
the running compiler architecture. Cross-host tools and custom layouts
retain preprocessing replay because their tool dependencies can differ.

On supported MSVC toolchains, a native C unit with a bounded closure of
literal quoted sibling includes can preprocess once on a cache miss. The
driver hashes the source and headers from the buffers it copies to a private
directory and requires that closure to match the one observed before object
selection. It pins and reads back each private copy before preprocessing,
then holds the copies while MSVC runs with external include search disabled.
MSVC writes the transcript to an exclusive stdout file opened by the driver,
with diagnostics on stderr. The driver hashes the still-open file object
after the producer exits. Before starting the compile job, it pins the
staged path and verifies its bytes against that producer digest. The
read-sharing guard stays with the job until its process tree retires.

Before final replay, the driver pins the files and ancestor directories in
each literal closure and checks the pinned bytes against the selected proof.
Native source units outside the literal proof collect the paths selected by
MSVC with a dependency report during preprocessing. Both passes use the
exclusive stdout file, and final replay compares the producer digests and
dependency reports after the driver pins those paths. On supported MSVC
builds with multiple native workers, the final replay can run in groups of
up to four children. Each child keeps its own exclusive stdout and diagnostic
file. The driver authenticates those producer files, collects results in
source order, and drains its widened directory watches between groups.
Longer staging paths use serial replay. A cancelled replay or a capture with
writers still running retires its Windows processes before releasing staging.
Each source retains its initial capture, dependency comparison, and object
cache key.

Dependency reports omit existence-only queries, and read-sharing guards allow
some metadata updates. During final replay the driver observes namespace changes in the
configured include trees and the trees rooted at parents of reported inputs.
It watches the first absent component of a missing include root from the
nearest existing ancestor and rejects changes to that component. Updates to
the private staging subtree are allowed while its directory entry stays
in place. Last-write and attribute changes to pinned inputs also invalidate
replay. The watched trees cover relative existence probes, including nested
paths and probes from shared headers. Existence queries outside the watched
trees require a separate observation mechanism. The driver
checks raw source digests against the object slots and revalidates toolchain
identity before publication.

Local directory junctions retain both their lexical path and their pinned
target paths. This preserves MSVC's quoted include search and allows staged
outputs through a junction. Dependency reports use lowercased paths, so
admission requires case-insensitive directory lookup for those spellings.
Unsupported reports or paths fail closed. A private source or header change
invalidates affected closure proofs, and a changed object invalidates its
dependent link. A missing sibling, additional defines, a volatile builtin or
a dependency outside the literal closure requires live replay.
Generated C normally replays its broader include search. MSVC can write the
batched transcript and include log to separate exclusive files owned by the
driver. The driver hashes the producer's still-open file objects and checks
the bytes it reads under pinned paths against those digests. A private forced
include delimits each translation unit. Admission
requires one corresponding include-log boundary per unit in compilation
order. Within the generated proof limit, the driver can use authenticated
transcripts for object misses on the cold build across multiple batches.
It releases each batch's transcript before capturing the next one. A single
unit uses ordinary preprocessing and replay to avoid capture overhead. The
driver hashes each captured span and verifies the staged copy before compiling
a miss. With prior cache state, a multi-batch capture requires a corresponding
cached object for every span. A missing object returns the batch to live
preprocessing. Each replayed unit is checked against the digest from its first
pass.

The driver watches the ordered include roots and generated staging namespace
before invoking MSVC. It pins each generated source before preprocessing and
keeps the observed header files pinned across batches. A batch that discovers
a new input still replays. Skipping replay requires literal relative searches,
direct paths, and source tokens that cannot expose volatile builtins or
unobserved lookup operations. The driver inspects each literal candidate and
its directory prefixes under each search location. A reparse entry requires
replay even while its target is missing. A directory watch covers each
inspected name for the rest of the build. The driver checks the guarded search paths and
dependencies again before publication. A batch uses live replay when the
driver cannot establish those conditions. An ordinary private Zeo edit
recompiles the object whose emitted C changes and rebuilds its dependent link.

For eligible generated batches the driver also retains a bounded dependency
record after a guarded build validates all its generated objects. A cold build
can write the record after replaying the batches that discover new inputs, so
the first unchanged build can reuse it. The record binds the ordered
translation units and their raw and preprocessed digests to the compiler
context, options, include arguments, and contents of the headers reported by
MSVC. It records the observed search topology, including
absent candidates and directory prefixes. The driver recomputes that evidence
under a fresh guard before invoking MSVC. Present entries must be accessible
without reparses or case-sensitive lookup, and the private staging root must
have no eligible header entries. File identities in the topology also cover
changes in which paths refer to one physical header.

An unchanged batch can skip both preprocessing passes after verifying each
cached object's bytes against its sidecar. The verified object digests select
the link. A reusable image needs no object copies. When linking is required,
the driver stages the reused objects and verifies each staged copy against the
digest selected earlier, even if the cache entry and sidecar have since changed.
The driver drains the stage watch between generated preprocessing batches and
groups of object copies to bound queued events.
The generated input guard indexes held handles by exact path spelling. The
index shares their lifetime and discards entries when admission fails. The
driver checks the held handles and directory watches again at publication.
A private edit with the same search topology preprocesses the batch containing
the edited C and can reuse the other batches without preprocessing. Changes to
header content or search topology invalidate the shared record. Unsupported
inputs, uncertain searches, absent objects, and invalid records return to live
preprocessing.
The driver holds the observed inputs through publication for every accepted
capture and restored batch. This includes captures that require replay after
discovering headers or recompiling objects with missing integrity records.
Losing those observations rejects publication. The driver checks for races
after preparing a cached image for replacement and after validating an image
that can remain in place. An include-root watch that contains the private
staging directory applies the same stage-relative filtering as the direct
stage watch, so driver outputs cannot invalidate a proof or hide a new
search candidate. If the cache and a watched search root overlap in either
direction, the driver uses live preprocessing because its own cache writes
can trigger the same notifications as a header change. The generated record
shares normal cache limits and atomic
publication. A build with live validation can repopulate an evicted record.

Explicit `clang-cl` on Windows x64 uses the same held-file and directory
observations with a separate generated dependency record. Its proof binds
each staged unit to the content digest from the checked generated index.
It uses the actual Clang frontend arguments for preprocessing and
compilation, including the effective target and resource and system search
paths. The tool stays pinned during these jobs, and the driver resolves
both plans again before publication. The preprocessor's stdout and include
report come from separate authenticated producer files. A newly discovered
header is pinned before repeating and comparing the transcript and report.
The driver uses live preprocessing for any unit whose observation cannot
establish the proof. Before fallback, it pins generated C and validates the
held bytes against the generated index when an index digest is available.
Clang proves existence checks only when a literal probe occupies a direct
preprocessor condition. The recognized SDK forms use an explicit
`defined` guard or the hosted-mode builtin. Macro-wrapped and synthesized
probes require live preprocessing.
Fallback captures the original and replayed preprocessor output into
exclusive files and compares their producer digests. A compile job holds
its staged transcript after verifying it against the producer digest.
An unverified compile plan prevents persistent object and link reuse.
The proof currently applies to cache-enabled builds without link-time
optimization.

An unchanged unit can skip both preprocessing passes when its index digest,
search topology, header contents and cached object integrity match. An
ordinary private edit preprocesses and compiles the changed unit and relinks
if its object changes. A change to the shared header or lookup evidence
requires renewed observation. Changing compiler options or its image selects
separate proofs and objects.
When the linker needs staged Clang objects, the driver verifies and pins
restored files. It pins and hashes new objects when collecting completed
compile jobs. The handles remain live through linking and cache installation,
and the cache record uses the digest recorded at completion.

On POSIX, a cacheable miss compiles a private preprocessed snapshot. The
driver replays preprocessing against the live inputs, compares the
preprocessed bytes and the depfile, and revalidates the captured dependency
record before publishing the object. The depfile covers selected system
headers, and the driver refreshes dependency fingerprints before publishing
both new and cached links. Within a validation pass, the driver shares content
digests and lexical file properties under the same file identity and timestamps.
Ordinary generated units share static lookup
evidence for the runtime include roots. External inputs, package include
directories used by the C command, and ambient include paths can change what
the preprocessor selects without changing a recorded file. Units using those
searches require a matching live transcript at reuse and publication. The
object identity records the ordered package include arguments and proof mode.
Live validation uses the original compiler options and normalizes private
stage paths only in line markers. An Apple preprocessor closure takes its
digest from the consumed snapshot. Apple generated units may preprocess
initial snapshots concurrently within the native job limit. Each unit has
a private macro guard so a replay cannot change another unit?s inputs.
Collect diagnostics and validate dependencies in source order before
compiling each snapshot. For generated Apple units with fully
known search roots, capture the static lookup topology before the stability
replay. That replay must match the snapshot, depfile and recorded digest.
Revalidate the topology before publishing the object receipt and again with
fresh file fingerprints before publishing the image. This gives new and
reused static objects the same final check. External searches and incomplete
static proofs still require live preprocessing.

A private replay rejects expansion of volatile preprocessor builtins while
preserving their defined state, including compiler options that undefine them.
If a fresh snapshot is required for the current build,
the driver samples the compiler's date and time with the original options and
uses those values for the snapshot and its publication check. The compiler
still evaluates `__TIMESTAMP__` for each file. These proofs protect the linked
output even when an object is ineligible for persistent reuse. The POSIX native
object cache format version identifies records captured by this protocol.

On Windows x64, reusable system links for executables with staged libraries
require the default MSVC selection. The proof covers a bounded set of
implicit library choices. An explicit C driver can select different defaults
even when it targets the same ABI. Relink in that case, including with
`clang-cl`, while retaining independently validated objects.

For eligible MSVC executables with staged libraries, the link key includes the names
and digests of staged inputs and the effective stack option. The driver
rechecks the originals before publication. On a cacheable system-link miss,
the driver takes read-sharing guards before the linker runs. The guards
cover the first matching candidates in the
ordered library roots for a bounded set of MSVC defaults and hosted Windows
runtime dependencies. Admission requires each implicit path in the linker
transcript to identify a guarded file and still be the first matching
candidate. An uncovered selection can produce an executable without a
reusable link record. Warm validation checks the physical identity of the
first candidate in the same ordered search and verifies its fingerprint.
It rejects reparse paths and requires the cached PDB metadata and artifact to
match the requested debug mode. For cacheable shared links, the record also
binds the import library's digest. Verify each private copy of a cached image,
import library or PDB against its selected digest before replacing outputs.
An unchanged executable can remain in place when it already has the selected
digest. Shared links with user-supplied staged libraries require separate
evidence for those inputs before they can use this protocol.
An LLD debug PDB is replaced through the final image publication transaction,
after the same validation that protects the executable.
The driver releases the guards after attempting cache publication. This
allows the final output rename when a guarded ancestor is the output
directory. If a guard blocks publication inside the cache itself, the
driver can still publish the executable without a reusable link record.

## Consequences

Include relevant compiler and format identities, target, ABI, safety and
floating-point modes, and observed external inputs in reuse decisions.
Validate the inputs that actually produced an artifact. If evidence is
missing, corrupt or ambiguous, recompute conservatively. Reject inconsistent
snapshots before publishing cache entries or replacing usable outputs.
Keep debug data paired with its executable. See
[build dependencies](0029-declarative-builds-with-explainable-invalidation.md)
and [incremental linking](0040-fast-incremental-linking-and-thinlto.md).

Fine-grained reuse costs memory, disk and validation time. Bound retained
state and measure eviction and validation costs. Prefer a coarser boundary
when it wins on representative workloads and preserves correctness. Explain
the extra invalidation and its measured cost in the owning decision.

Use [incremental build verification](../development/incremental-compilation.md)
to compare warm reuse and invalidation against clean results.
