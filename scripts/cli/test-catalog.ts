type Suite = {
    id: string;
    command: string;
    compiler: string;
    coverage: string;
    when: string;
    prerequisites: string;
    budgetSeconds: number;
    recorded: boolean;
    cargoSelection?: string[];
};

const rust = "Rust reference";
const selfHosted = "Self-hosted Zeo";
const both = "Rust reference and self-hosted Zeo";
const none = "No Zeo compiler";
const native = "Pinned Rust, host C/C++ SDK, libclang for interop";
const editor = "Pinned Node and npm ci in editors/vscode";
const lean = "Pinned Lean (mise run lean:setup), " + native;

function suite(
    id: string, compiler: string, coverage: string, when: string, prerequisites: string,
    budgetSeconds: number, command?: string,
): Suite {
    return { id, command: command ?? `mise run ${id}`, compiler, coverage, when, prerequisites,
        budgetSeconds, recorded: command === undefined };
}

function cargoLane(
    id: string, compiler: string, coverage: string, when: string, prerequisites: string,
    budgetSeconds: number, ...cargoSelection: string[]
): Suite {
    return { ...suite(id, compiler, coverage, when, prerequisites, budgetSeconds,
        `mise run test:rust -- ${cargoSelection.join(" ")}`), cargoSelection };
}

export const catalog = [
    suite("test:editor-protocol", selfHosted, "Framed stdio requests, source navigation, diagnostics, workspace edits and the example corpus.",
        "Editor or analysis changes. Use --list and --case NAME for focused checks.",
        "Matching installed compiler and language server, host C/C++ SDK, libclang and example dependencies",
        900, "mise run test:editor-protocol -- --compiler PATH --lsp PATH"),
    { ...suite("test", selfHosted, "Loose-source checking, JSON diagnostics, native build and execution, loose-file tests, and a filtered package test.",
        "Ordinary self-hosted compiler development and repairs. Select cases with --list and --case NAME.",
        "An already built self-hosted --compiler PATH and the host C SDK for native cases", 180),
        command: "mise run test -- --compiler PATH" },
    { ...suite("test:integration", selfHosted, "Language, ownership, concurrency and runtime integration cases.",
        "Select with --list, --suite NAME or --case ID. Run reflection stress cases without competing builds.",
        "An existing self-hosted compiler, host C SDK and WASI tools for freestanding Wasm cases", 1200),
        command: "mise run test:integration -- --compiler PATH" },
    { ...suite("test:interop", selfHosted, "C and C++ import, ABI, exception, native artifact and cache cases. Use --zig for the separate cross-target lane.",
        "Native interop and toolchain changes. Select cases with --list, --suite, and --case NAME.",
        "An already built self-hosted --compiler PATH, host C/C++ SDK and libclang. Set ZEO_TEST_ZIG for --zig", 900),
        command: "mise run test:interop -- --compiler PATH" },
    { ...suite("test:programs", selfHosted, "Native program execution, profiles, diagnostics and floating-point behavior.",
        "Language and runtime changes. Select a module with --suite or an exact ID with --case.",
        "An installed self-hosted compiler, host C SDK and libclang for interop", 1200),
        command: "mise run test:programs -- --compiler PATH" },
    suite("test:rust", rust, "Rust workspace tests, CLI, LSP, native C/C++ interop and runtime, plus WASI with its optional tools.",
        "Rust changes, reference comparisons and applicable CI or release qualification.", native + ", pinned WASI tools for WASI coverage", 1800),
    { ...suite("test:wasi:wit", selfHosted, "WASI async, futures and streams, and WIT component interoperation across 33 cases.",
        "Wasm/WIT code generation or host API changes. Use --list, --suite and --case to select cases.",
        "Installed self-hosted Zeo, managed WASI tools and patched WAC for component composition", 600),
        command: "mise run test:wasi:wit -- --compiler PATH" },
    suite("test:linux", rust, "The Cargo suite in the Linux environment, via WSL2 from Windows.",
        "Check Linux behavior and Windows-to-WSL differences.", native + " inside Linux, plus WSL2 and an installed distro on Windows", 2400),
    suite("test:verify", rust, "Verification CLI success, controlled failures and proof invalidation without Lean.",
        "Verification CLI and diagnostics changes.", native, 300),
    suite("test:verify-lean", both, "Run the Rust reference CLI suite or the live CLI cases with --zeo PATH. Use --list and --case NAME to select cases.",
        "Lean discovery, invocation and theorem checking changes.", "Pinned Lean and host C SDK for native cases. Supply an existing self-hosted Zeo or pinned Rust for reference", 3600),
    suite("verify:lean", both, "Live CLI, integer, parity, witness and law suites. Select a migrated CLI case with --only cli --zeo PATH --case NAME or select self-hosted model exports with --zeo PATH --only witnesses,laws --self-hosted-models.",
        "Qualify proof pipeline changes end to end.", lean + ". Supply --zeo for a self-hosted example or migrated CLI case", 1800),
    suite("test:hosted-quickstart", rust, "Fresh hosted init, published std fetch, named test, and greeting.",
        "After publishing template dependencies and before a release.", native + ", Git, HTTPS access to the published packages", 900),
    suite("test:scripts", none, "Node tests for CLI, bootstrap, release, benchmarks, vendor and verification scripts.",
        "Development script and harness changes.",
        "Pinned Node, a Git checkout with Git available, locked bootstrap dependencies (mise run deps:bootstrap), and the platform SDK for environment tests", 180),
    suite("examples:verify", "Rust reference by default, or external Zeo via ZEO_BIN",
        "Loose and packaged examples, their tests, and C/C++ consumers of Zeo libraries.",
        "Example, package, std, and host interop changes.", native + ", Git/network for vendor inputs and extra example prerequisites on Windows", 900),
    suite("fmt:check", none, "Workspace Rust formatting.", "Rust edits and Rust precommit.", "Pinned rustfmt", 30),
    suite("clippy", none, "Workspace Rust lint, all targets and features, warnings denied.",
        "Rust edits and Rust precommit.", native + ", pinned Clippy", 600),
    suite("editor:check", none, "TypeScript build and VS Code grammar, package and staleness tests.",
        "Editor, grammar and packaging changes, and editor precommit.", editor, 120),
    { ...suite("precommit", "Self-hosted Zeo for the self-hosted scope", "Self-hosted suite, Rust formatting and Clippy, or editor build and tests depending on scope.",
        "Before submitting changes. Select self-hosted, rust, or editor.", "See test, fmt:check and clippy, or editor:check for prerequisites", 900),
        command: "mise run precommit -- self-hosted --compiler PATH" },
    cargoLane("lsp", rust, "Vocabulary parity and stdio example corpus.",
        "Language-server, diagnostics and language vocabulary changes.", native, 300, "--test", "lsp"),
    cargoLane("analysis", rust, "Editor-facing analysis, including diagnostics and symbol resolution.",
        "Analysis and language-server semantics changes.", native, 300, "--test", "analysis"),
    cargoLane("cli-help", rust, "Command inventory, argument validation and version output.",
        "Compiler CLI and help changes.", native, 180, "--test", "cli_help"),
    cargoLane("integration", rust, "End-to-end CLI compilation, diagnostics, package and runtime behavior.",
        "Language, compiler-driver, package, code generation and runtime changes.",
        native + ", pinned WASI tools for WASI coverage", 900, "--test", "integration"),
    cargoLane("check_graph", rust, "Checked source graph, symbols, edges and command output.",
        "Source graph analysis, diagnostics and tooling changes.", native, 180, "--test", "check_graph"),
    cargoLane("cli_code_query", rust, "Code query command and output contracts.",
        "Source query, filtering and CLI changes.", native, 180, "--test", "cli_code_query"),
    cargoLane("cli_explain", rust, "Explanation lookup and command output.",
        "Diagnostic explanations and their CLI changes.", native, 180, "--test", "cli_explain"),
    cargoLane("cli_guide", rust, "Guide topics and command output.",
        "CLI guide content and navigation changes.", native, 180, "--test", "cli_guide"),
    cargoLane("interop", rust, "C and C++ import, compilation, linking and cache behavior.",
        "Foreign declarations, toolchains, and ABI changes.", native, 600, "--test", "interop"),
    cargoLane("wasi", rust, "WASI components, scalar maps, async and runtime behavior.",
        "Wasm/WIT code generation or host API changes.", native + ", project-pinned WASI tools", 600,
        "--test", "wasi_wit_async"),
    cargoLane("native-float", rust, "Strict floating-point conversions with Clang on Linux Arm64.",
        "Floating-point lowering and native compiler portability.", "Linux Arm64 with pinned Rust and CC=clang", 300,
        "--test", "integration", "floats_conversions"),
    cargoLane("native-archiver", rust, "Long archive argument lists with the macOS system ar override.",
        "Archiver discovery and argument handling.", "macOS SDK, pinned Rust, AR=/usr/bin/ar", 180,
        "--lib", "links_argument_lists_larger_than_windows_process_limits"),
    cargoLane("independent-frontend", "Rust zeo-build",
        "Independent Wasm frontend/linker integration.", "Direct Wasm frontend and linker changes.",
        native + ", the pinned Wasm tools", 300,
        "-p", "zeo-build", "--test", "independent_frontend", "--", "--ignored"),
    suite("tsan", rust, "Concurrent C++ imports and persistent object-cache regression probes under ThreadSanitizer.",
        "C++ importer concurrency and cache changes.", "Linux x64, Rust nightly with rust-src, libclang and LLVM",
        900, "mise run dev -- test tsan"),
    suite("compiler-driver", selfHosted, "Self-hosted CLI, native output, and compiler-driver smoke corpus.",
        "Self-hosted driver, diagnostics and native pipeline changes.",
        "Independent Rust seed (--seed), native zeo-dev built from compiler/package.lock (--driver), host C/C++ SDK and new --out directory",
        300, "mise run dev -- verify compiler-driver --help"),
    suite("compiler-prerequisites", "Zeo selected with --zeo",
        "Compiler prerequisite capability probes.", "Compiler prerequisite and bootstrap support changes.",
        "Candidate Zeo and host C/C++ SDK", 900,
        "mise run dev -- verify compiler-prerequisites --help"),
    suite("compiler-prerequisite-workload", "Zeo that built the supplied probe",
        "Compiler prerequisite workload probes with native execution.", "Compiler prerequisite and bootstrap support changes.",
        "Already built workload probe (--binary), host C/C++ SDK and a new --out directory", 900,
        "mise run dev -- verify compiler-prerequisite-workload --help"),
    suite("differential", both, "Matched cases across Rust and self-hosted compiler binaries.",
        "Self-hosting parity, including exit statuses, diagnostics and outputs.",
        "Pinned Rust, candidate Zeo and matching candidate LSP, host C/C++ SDK and libclang, pinned WASI tools, Zig, patched WAC and example vendor inputs for the full matrix. Pinned Lean for optional proof cases.",
        900, "mise run dev -- verify differential --help"),
    suite("native-cross", both, "Cross-target object, archive, executable and cache controls.",
        "Target selection, C ABI and native code generation changes.",
        "Rust --seed, self-hosted --candidate, --runtime-root, new --out directory and the pinned Zig toolchain",
        600, "mise run dev -- verify native-cross --help"),
    suite("wasm-clang", none, "Read the selected Wasm Clang path from the managed WASI toolchain receipt.",
        "Wasm toolchain resolution changes.", "Managed WASI toolchain and ZEO_WASM_TOOLCHAIN_DIR", 30, "mise run dev -- verify wasm-clang"),
    suite("wasi-explicit", rust, "WASI tool paths and missing-tool diagnostics.",
        "WASI toolchain configuration changes.", native + ", WASI tools", 600, "mise run dev -- verify wasi-explicit"),
    suite("wasi-http-init", "Zeo selected with --zeo", "The hosted HTTP starter builds and handles a request.",
        "WASI HTTP template and component changes.", "Candidate Zeo, WASI tools, network for hosted dependencies",
        600, "mise run dev -- verify wasi-http-init --help"),
    suite("site", none, "Documentation renderer, highlighted examples, and site output.",
        "Documentation templates, grammars, or site tooling changes.", "Node and npm ci in editors/vscode and scripts/site",
        120, "node --test scripts/site/build.test.ts"),
    suite("editor-package", "Rust zeo-lsp", "VSIX contents and packaging checks.",
        "Editor package or bundled server changes.", editor + ", Rust, and the host SDK",
        900, "mise run editor:package"),
    suite("editor-smoke", "Bundled zeo-lsp", "Install and activate the VS Code extension.",
        "Editor integration and distribution changes.", editor + ", packaged VSIX, VS Code test host and Xvfb on Linux CI",
        600, "npm --prefix editors/vscode run test:smoke"),
    suite("skills:check", none, "Installed language skills match the tracked copies.",
        "After editing or syncing published language skills.", "Pinned Node and a skill destination",
        30, "mise run skills:check"),
    suite("policy", none, "Development policy command behavior and diagnostics.",
        "Policy scripts and enforcement changes.", "Pinned Node and the direct-Wasm guest built as described in tools/zeo-policy/README.md",
        120, "node --test tools/zeo-policy/test_policy.ts"),
    suite("bootstrap", both, "Host I/O evidence, snapshot replay, negative controls and successor qualification.",
        "Bootstrap schema, source kits, or host adapter changes.", "Pinned host bundles, Rust, bootstrap Node dependencies and platform SDKs",
        3600, "mise run dev -- bootstrap qualify --help (see the bootstrap snapshot workflow)"),
    suite("release", selfHosted, "Fixed-point and platform distribution qualification, including native environment controls.",
        "Before compiler cutover or shipping distribution changes.", "Qualified bootstrap inputs, release bundles, native SDKs and CMake. See the release workflows.",
        3600, "mise run dev -- release qualify-fixed-point --help (see the release workflows)"),
    suite("rehearse-rollback", both, "Restore the published Rust distribution after installing the candidate.",
        "Before switching the default compiler or changing rollback procedures.",
        "Candidate --install, published --rust-archive, --host, --revision, --archive-sha256, --lsp-version and --output",
        900, "mise run dev -- release rehearse-rollback --help"),
    suite("check-cutover", none, "Validate the release evidence index and qualification reports.",
        "Before accepting a cutover or after changing the evidence schema.",
        "Collected --evidence, --revision, --index-sha256 and --report destination",
        180, "mise run dev -- release check-cutover --help"),
    suite("release-archive", rust, "Version, layout, CLI, LSP and hosted std checks on packaged Rust release binaries.",
        "Release archive, installation, platform or distribution changes.",
        "Host SDK, a packaged Rust --archive, its --expected-version, and network access for hosted std checks",
        1800, "mise run dev -- release archive verify --help"),
    suite("bench:acceptance", rust, "Frozen compiler performance corpus and its correctness oracles.",
        "Compiler performance changes.", native + ", benchmark prerequisites in benchmarks/README.md",
        3600, "mise run bench:acceptance -- --help"),
    suite("test:bench:self-build", none, "Self-build benchmark timing, cache, identity and failure controls.",
        "Self-build harness or compiler identity changes.", "Pinned Node, Git and tar", 60),
    suite("bench:self-build", selfHosted, "Fresh, unchanged, private edit, public edit and revert compiler builds.",
        "Qualifying compiler self-build performance.", "Pinned seed, locked packages, Git, tar and native SDK (benchmarks/README.md)",
        9600, "mise run bench:self-build -- --help"),
    suite("bench:rust-compiler", rust, "Paired empty-target and dependency-warm release builds of the Rust compiler.",
        "Measuring the Rust compiler build comparator.", "Pinned Node and Rust, Git, a populated Cargo source cache and a native SDK",
        12000, "mise run bench:rust-compiler -- --help"),
    suite("bench:incremental-latency", selfHosted, "Fresh-process check and linked build latency for ordinary program edit cycles.",
        "Qualifying incremental latency across hosts.", "Pinned Node, existing self-hosted Zeo and native SDK", 900,
        "mise run bench:incremental-latency -- --help"),
    suite("test:bench", none, "Benchmark workload generation, sample validation, routing and report handling.",
        "Benchmark harness and report changes.", "Pinned Node, Git and tar", 180),
    suite("test:bench:identity", none, "Benchmark input inventory, frozen manifest compatibility and report history.",
        "Benchmark input identity or history changes.", "Pinned Node and Git", 60,
        "mise run test:bench:identity"),
    suite("test:bench:layout", none, "Benchmark file placement, nested inputs, consumer paths and evidence links.",
        "Benchmark layout, consumer or evidence changes.", "Pinned Node, Git and locked docs dependencies", 15,
        "mise run test:bench:layout"),
    suite("test:bench:workloads", rust, "Generated workloads and rejected edits with asserted diagnostics.",
        "Workload source or generation changes.", "Supplied Rust-reference --compiler and host C SDK", 180,
        "mise run test:bench:workloads -- --compiler PATH"),
    suite("test:bench:build-equivalence", rust, "One matched native build and executable oracle per language.",
        "Matched build graph or toolchain selection changes.", "Supplied Rust-reference --compiler, pinned Rust and Go, host C SDK", 1200,
        "mise run test:bench:build-equivalence -- --compiler PATH"),
    suite("test:bench:build-trace", none, "Trace reporting, failure handling, deadlines and overhead controls.",
        "Trace harness or report changes.", "Pinned Node", 60),
    suite("test:incremental-build", selfHosted, "Compare cached edits and reverts with fresh native builds, including cache recovery.",
        "Incremental checking, generated C, native cache or task frame changes.",
        "Candidate self-hosted compiler, host C/C++ SDK, libclang and new output and work directories", 420,
        "mise run test:incremental-build -- --compiler PATH --output NEW_LOG_DIR --work NEW_WORK_DIR"),
    suite("test:specializations", selfHosted, "Verify specialization owners, consumer reuse, and separate type and value identities.",
        "Generic checking, C emission, or native specialization invalidation changes.",
        "Candidate self-hosted compiler, host C SDK and new output and work directories", 300,
        "mise run test:specializations -- --compiler PATH --output NEW_LOG_DIR --work NEW_WORK_DIR --application"),
    suite("test:specialization-census", none, "Validate generated snapshot inventories and classify specialization symbols.",
        "Specialization census or generated inventory format changes.", "Pinned Node", 60),
    suite("test:native-jobs", selfHosted, "Verify native job limits, ordered failures, recovery and cache reuse.",
        "Native compiler scheduling, diagnostics or process lifecycle changes.",
        "Candidate self-hosted compiler, host C SDK and a new output directory", 180,
        "mise run test:native-jobs -- --compiler PATH --output NEW_LOG_DIR"),
    suite("test:clang-cl-cache", selfHosted, "Check generated C reuse, fallback, and publication safety with clang-cl.",
        "Windows clang-cl generated dependency or object reuse changes.",
        "Windows x64, candidate self-hosted compiler, MSVC and Windows SDK, clang-cl.exe on PATH and a new output directory", 180,
        "mise run test:clang-cl-cache -- --compiler PATH --output NEW_LOG_DIR"),
    suite("test:incremental-check", selfHosted, "Compare fresh-process cached checks with clean checks and verify cache recovery.",
        "Semantic checker reuse, dependency validation or CLI diagnostic changes.",
        "Candidate self-hosted compiler with running-image identity support and new output and work directories", 120,
        "mise run test:incremental-check -- --compiler PATH --output NEW_LOG_DIR --work NEW_WORK_DIR"),
    suite("test:resolver-check", selfHosted, "Compare resolver phases and full diagnostics across manifest check edits.",
        "Package resolution, source discovery, import analysis or test scan reuse changes.",
        "Candidate self-hosted compiler with running-image identity support, locked compiler packages and new output and work directories", 120,
        "mise run test:resolver-check -- --compiler PATH --package-cache DIR --output NEW_LOG_DIR --work NEW_WORK_DIR"),
    suite("bench:resolver-check", selfHosted, "Measure fresh-process resolver work on application and compiler sources.",
        "Resolver cost or cache validation investigations.",
        "Same inputs as test:resolver-check", 360,
        "mise run bench:resolver-check -- --compiler PATH --package-cache DIR --output NEW_LOG_DIR --work NEW_WORK_DIR"),
    suite("test:build-trace", selfHosted, "Native compiler phase, cache-state and executable oracles.",
        "Build tracing, native reuse or publication changes.",
        "Host C SDK and a self-hosted --compiler from the candidate (see benchmarks/README.md)", 600,
        "mise run test:build-trace -- --compiler PATH --output NEW_DIR"),
    suite("bench:build-trace", selfHosted, "Cold and warm native build tracing with an optional paired overhead control.",
        "Compiler phase and tracing overhead investigations.",
        "Host C SDK, a self-hosted --compiler and compatible build inputs (see benchmarks/README.md)", 1800,
        "mise run bench:build-trace -- --help"),
    suite("bench:verify-lean", both, "Independent cold and warm Lean proof measurements for the two compilers.",
        "Performance changes in setup, proof checking or warm-cache reuse.",
        lean + ", Rust and self-hosted Zeo binaries (see benchmarks/README.md)", 1800,
        "mise run bench:verify-lean -- --help"),
];

export function getSuite(id: string) {
    const suiteId = id === "benchmark-scripts" ? "test:bench" : id;
    const result = catalog.find(entry => entry.id === suiteId);
    if (!result) throw Error(`Unknown test suite "${id}". See mise run test:catalog.`);
    return id === suiteId ? result : { ...result, id, recorded: false };
}

export function initialBudget(id: string, selection: string[]) {
    if (id === "precommit") {
        if (selection[0] === "self-hosted") return getSuite("test").budgetSeconds;
        if (selection[0] === "rust") return getSuite("fmt:check").budgetSeconds + getSuite("clippy").budgetSeconds;
        if (selection[0] === "editor") return getSuite("editor:check").budgetSeconds;
    }
    const lane = id === "test:rust" || id === "test:linux" ?
        catalog.reduce<Suite | undefined>((match, entry) =>
            entry.cargoSelection && entry.cargoSelection.length > (match?.cargoSelection?.length ?? 0) &&
            entry.cargoSelection.every((arg, index) => selection[index] === arg) ? entry : match, undefined) : undefined;
    return (lane ?? getSuite(id)).budgetSeconds;
}

export function printCatalog(ids: string[], json: boolean) {
    const entries = ids.length ? ids.map(getSuite) : catalog;
    if (json) return console.log(JSON.stringify(entries, null, 2));
    for (const entry of entries) {
        console.log([
            entry.id, `  Command: ${entry.command}`, `  Compiler: ${entry.compiler}`, `  Coverage: ${entry.coverage}`,
            `  Run when: ${entry.when}`, `  Prerequisites: ${entry.prerequisites}`,
            `  Initial timeout: ${entry.budgetSeconds}s${entry.recorded ? "" : " (planning estimate)"}`,
        ].join("\n"));
    }
}
