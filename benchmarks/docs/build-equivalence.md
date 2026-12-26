# Matched cross-language build benchmark

## Corpus and method

`benchmarks/src/build/build_equivalence.ts` is the single canonical generator and runner. It creates
128 non-root semantic nodes as eight layers of 16, plus one executable root. Each
node after the base layer consumes two deterministic nodes from the previous
layer. The root consumes all 16 final-layer nodes. Zeo modules, Rust workspace
crates, and Go packages therefore have the same 129-node graph, dependency
fan-out, monomorphic `u32` wrapping work, expected value `926032480`, and exit-42
oracle. The graph SHA-256 is
`c80a5fd545c54cd7db52b87563d0a04814b328218c37a273da81cfdff5794344`.

The generated manifest records every semantic source hash and separately labels
Rust's workspace, crate manifests and lockfile and Go's `go.mod` as
representational files. Rust and Zeo use explicit wrapping operations. Go
uses the specified modulo behavior of `uint32` to preserve the same semantics.

The private edit reverses the operands of one wrapping addition in
`node_l3_n00` without changing its signature or result. The public edit adds a
zero adjustment parameter to that node and changes its two direct consumers,
`node_l4_n00` and `node_l4_n11`. Each language therefore changes one semantic
source for the private case and the same three graph nodes for the public case.
The report embeds baseline and edited source hashes.

Each case has at least three freshly generated fixtures and isolated build caches. Cold
starts with an empty Zeo cache, Cargo home/target directory, Go `GOCACHE`, and Go
module cache. Every warm observation is independently primed by the same tool outside the timer,
edited outside the timer, and built by a restarted command. Cargo registry and
Go module caches cannot affect dependency downloads because the generated
program has no external dependencies. OS filesystem caches stay in their normal state.

The runner resolves and hashes the actual Rust 1.91.1 compiler and Cargo binary,
the mise-provided Go 1.27.0 binary, and the host C compiler before sampling, then uses those
absolute paths. Rust binds the compiler and host target, uses an isolated Cargo
home, removes ambient profile, target, flags and wrapper overrides, and rejects
Cargo configuration in the fixture's ancestry. Go ignores persisted settings
with `GOENV=off`, prevents toolchain switching with `GOTOOLCHAIN=local`, clears
ambient `GO*` overrides, and explicitly enables trim paths. Zeo binds the
resolved native compiler and clears ambient native flag overrides. Each observation
records the effective controlled settings and any removed ambient values.

The timer begins immediately before build-process creation and stops when that
command exits after publishing the executable. Toolchain setup, release Zeo
construction, fixture generation, cache clearing and priming, edits, and the
mandatory executable launch are outside. Languages run sequentially in the
orders Zeo/Rust/Go, Rust/Go/Zeo, and Go/Zeo/Rust for samples zero, one, and two
of every case.

The report is atomically checkpointed before sampling and after every observation.
An interruption terminates and drains the active process tree, retains its raw
output and duration, marks the report partial, and stops later samples. Builds
have a 300-second timeout and oracle launches have a 30-second timeout.

## Run

Run on Windows x64 or Linux x64. Use the Linux ext4 filesystem for WSL2
comparisons. The task builds the Rust reference, configures MSVC on Windows,
and uses a new output directory:

```sh
mise run bench:build-equivalence -- --output build/build-equivalence --notes "Describe background load and power conditions"
```

Use `mise exec -- node benchmarks/src/build/build_equivalence.ts generate --output NEW_DIRECTORY`
to generate the matching sources without the native toolchains.
Use `mise run test:bench:build-equivalence -- --compiler PATH` to build and
run one cold fixture per language using the selected Rust reference compiler
and the pinned Rust and Go tools.

The resulting `report.json` from a measurement is the complete raw artifact. Runtime-equivalence
measurements remain a separate experiment in
[the Rust/Go runtime research](../../docs/research/rust-go-performance-equivalence.md).
See the [historical measurements](../evidence/observations/build-equivalence.md).
