use serde::Serialize;
use std::fmt::Write as _;

/// Align summaries after the usual usage width and leave longer usages intact.
const SUMMARY_USAGE_WIDTH: usize = 21;

#[derive(Serialize)]
pub(crate) struct CommandSpec {
    pub name: &'static str,
    pub summary_usage: &'static str,
    pub summary: &'static str,
    #[serde(skip)]
    pub usage: &'static str,
    #[serde(skip)]
    pub help_body: &'static str,
    pub category: &'static str,
}

pub(crate) const COMMAND_SPECS: &[CommandSpec] = &[
    CommandSpec {
        name: "init",
        summary_usage: "init DIRECTORY",
        summary: "Create a standalone package in a new or empty directory",
        usage: "zeo init [DIRECTORY] [--template wasi-command|wasi-http-command]",
        help_body: "Create package.toml with compatible pinned previews, an app module, .gitignore, and a project README. The wasi-command template selects the WASI 0.3 CLI world. The wasi-http-command template adds an outbound HTTP client with a Zeo-only entry point. Run zeo fetch in the new project to install dependencies and write package.lock. The destination must be new or empty. Without DIRECTORY, use the current directory.",
        category: "package",
    },
    CommandSpec {
        name: "check",
        summary_usage: "check [SOURCE]",
        summary: "Typecheck source or package targets without native compilation",
        usage: "zeo check [SOURCE_OR_MANIFEST] [--target NAME] [--native-target ARCH-OS] [--platform PLATFORM] [--package-cache DIR] [--locked] [--emit-graph=json] [--diagnostic-format=human|compact|json]",
        help_body: "Typecheck without invoking the native C compiler or writing an executable. Without a source, use package.toml in the current directory. A manifest checks all targets unless --target selects one. --emit-graph=json writes a JSON graph of modules, imports, declarations, and calls to stdout after successful checking.",
        category: "development",
    },
    CommandSpec {
        name: "map",
        summary_usage: "map [SOURCE]",
        summary: "List checked declarations",
        usage: "zeo map [SOURCE_OR_MANIFEST] [OPTIONS]",
        help_body: "List declarations from a source file, directory, or package manifest. The default source is package.toml. Use --pub for public declarations, --kind to filter by declaration kind, and --sig to display signatures.\n\nOptions: --pub, --kind KIND (repeatable, accepts comma-separated kinds), --sig, --target NAME, --native-target ARCH-OS, --platform PLATFORM, --package-cache DIR, --locked, --single-threaded, --format=human|json, --diagnostic-format=human|compact|json.",
        category: "development",
    },
    CommandSpec {
        name: "show",
        summary_usage: "show [SOURCE] SYMBOL",
        summary: "Inspect a checked declaration",
        usage: "zeo show [SOURCE_OR_MANIFEST] <SYMBOL> [OPTIONS]",
        help_body: "Find a declaration by name, Type.member, or module-qualified name. The default source is package.toml. Use --symbol NAME to supply the name explicitly.\n\nOptions: --symbol NAME, --body, --callers, --callees, --target NAME, --native-target ARCH-OS, --platform PLATFORM, --package-cache DIR, --locked, --single-threaded, --format=human|json, --diagnostic-format=human|compact|json.",
        category: "development",
    },
    CommandSpec {
        name: "lint",
        summary_usage: "lint [SOURCE]",
        summary: "Check source and report style warnings",
        usage: "zeo lint [SOURCE_OR_MANIFEST] [--target NAME] [--native-target ARCH-OS] [--platform PLATFORM] [--package-cache DIR] [--locked] [--deny-warnings] [--diagnostic-format=human|compact|json]",
        help_body: "Typecheck and report trailing whitespace (W0001) and indentation tabs (W0002). Without a source, use package.toml in the current directory. Warnings normally leave exit status zero; --deny-warnings makes them fail CI.",
        category: "development",
    },
    CommandSpec {
        name: "fmt",
        summary_usage: "fmt [SOURCE]",
        summary: "Normalize Zeo source whitespace",
        usage: "zeo fmt [SOURCE_OR_MANIFEST] [--check]",
        help_body: "Format all .zeo files under the manifest source root, a source directory, or one source file. With no path, use package.toml in the current directory. --check lists files that would change and exits nonzero without writing.",
        category: "development",
    },
    CommandSpec {
        name: "test",
        summary_usage: "test [MANIFEST]",
        summary: "Build and run named test declarations and targets",
        usage: "zeo test [MANIFEST] [--target NAME] [--filter TEXT] [--list] [--jobs N] [--profile debug|iteration|shipping] [--locked] [--package-cache DIR] [--allow-dir HOST[::/GUEST]] [--allow-env NAME[=VALUE]] [--allow-net all]",
        help_body: "Discover named unit tests and executable or WASI command integration targets declared with integration-test = true (legacy test_* names also work). Each declaration runs in a separate process or Wasmtime guest. Named tests can propagate Result<void, i32> failures with try; deferred cleanup runs and the failing try site is reported. Legacy targets with a main function also run. If the default package has no tests, a sibling tests/package.toml is used when present. --filter selects names containing TEXT; --list prints discovered tests without building. Builds run with runtime checks on by default and failed builds never launch old executables. WASI tests require the wasi:cli/command@0.3.0 or @0.3.1 world and have no host directory, environment, or network access unless granted explicitly.",
        category: "development",
    },
    CommandSpec {
        name: "run",
        summary_usage: "run [SOURCE]",
        summary: "Build and run an executable or WASI component",
        usage: "zeo run [SOURCE_OR_MANIFEST|COMPONENT.wasm] [--target NAME] [--native-target ARCH-OS] [--profile debug|iteration|shipping] [--runtime-checks on|off] [--float-mode strict|fast] [--cache-dir DIR] [--locked] [--allow-dir HOST[::/GUEST]] [--allow-env NAME[=VALUE]] [--allow-net all] [-- PROGRAM_ARGS...]",
        help_body: "Build and run one executable or WASI component, preserving its exit status and output. Native execution requires the host target. In a package, the sole non-test runnable target is selected automatically. Output defaults to build/TARGET (or .exe/.wasm), and the profile defaults to iteration. A failed build never launches stale output. WASI components run with pinned Wasmtime and receive no directory, environment, or network grants by default. --allow-dir maps HOST to /BASENAME unless ::/GUEST is given. The current host supports full network inheritance with --allow-net all; address-scoped grants require another host. A prebuilt .wasm accepts run-time grants and program arguments only.",
        category: "development",
    },
    CommandSpec {
        name: "serve",
        summary_usage: "serve [MANIFEST]",
        summary: "Build and serve a WASI HTTP service component",
        usage: "zeo serve [MANIFEST|COMPONENT.wasm] [--target NAME] [--addr IP:PORT] [--shutdown-addr IP:PORT] [--profile debug|iteration|shipping] [--locked] [--allow-dir HOST[::/GUEST]] [--allow-env NAME[=VALUE]] [--allow-net all]",
        help_body: "Build a wasi:http/service@0.3.0 or @0.3.1 target and serve it with the pinned Wasmtime host. The default address is 127.0.0.1:8080. --shutdown-addr provides a graceful local stop socket. Host directory, environment, and outbound network access require explicit grants.",
        category: "wasm",
    },
    CommandSpec {
        name: "guide",
        summary_usage: "guide [TOPIC]",
        summary: "Read the offline language and command guide",
        usage: "zeo guide [TOPIC] [--format=human|json]",
        help_body: "Read an offline guide to Zeo. The default topic is overview. Use 'zeo guide list' to see available topics. --format json emits a structured report.",
        category: "reference",
    },
    CommandSpec {
        name: "explain",
        summary_usage: "explain CODE|--list",
        summary: "Look up compiler diagnostic codes",
        usage: "zeo explain CODE|--list [--format=human|json]",
        help_body: "Read the causes, safe fixes, and examples for a diagnostic code. Use --list to see all codes. Code lookup ignores ASCII letter case. --format json emits a structured report.",
        category: "reference",
    },
    CommandSpec {
        name: "env",
        summary_usage: "env powershell",
        summary: "Print a current-shell x64 MSVC setup command",
        usage: "zeo env powershell",
        help_body: "Print a PowerShell command that loads the installed x64 MSVC toolchain into the current shell. Run it once with: Invoke-Expression (& zeo env powershell)",
        category: "toolchain",
    },
    CommandSpec {
        name: "setup",
        summary_usage: "setup wasm",
        summary: "Install pinned WASI component tools once",
        usage: "zeo setup wasm [--sdk-dir DIR --runtime FILE --validator FILE --bindgen FILE]",
        help_body: "Download and verify pinned WASI SDK, Wasmtime, wasm-tools, and wit-bindgen releases into a shared cache. Run once; builds stay offline. Specify all four paths to record an explicit system installation instead. Set ZEO_WASM_TOOLCHAIN_DIR to choose a cache directory.",
        category: "toolchain",
    },
    CommandSpec {
        name: "doctor",
        summary_usage: "doctor wasm",
        summary: "Verify installed WASI component tools",
        usage: "zeo doctor wasm",
        help_body: "Verify the installed WASI toolchain receipt, tool versions, hashes, and wasm32-wasip3 sysroot without network access.",
        category: "toolchain",
    },
    CommandSpec {
        name: "component",
        summary_usage: "component inspect",
        summary: "Show a built component's WIT imports, exports, and identity",
        usage: "zeo component inspect [COMPONENT.wasm|MANIFEST] [--target NAME] [--world WIT_WORLD]",
        help_body: "Validate an existing component and show its SHA-256 identity, selected world, required host imports, and exports. With a manifest, inspect its default build artifact and check the selected target's WIT world and WASI package backends. Run `zeo build` first.",
        category: "wasm",
    },
    CommandSpec {
        name: "build",
        summary_usage: "build [SOURCE]",
        summary: "Check, compile, and link a source or manifest target",
        usage: "zeo build [SOURCE_OR_MANIFEST] [-o OUTPUT] [OPTIONS]",
        help_body: "Without a source, use package.toml in the current directory. Select the sole ordinary target, or the sole executable when the package also has library targets. The default output is build/TARGET (with the target platform suffix), and the default profile is iteration. Use --target when multiple apps exist; --platform verifies the selected manifest platform. Generated C, native objects, link records, and reusable images live in .zeo-cache beside OUTPUT; --cache-dir overrides that location. --explain prints reuse and artifact details. Set CC to 'zig cc' for cross builds to x86_64-linux, aarch64-linux, or aarch64-macos.\n\nOptions: --target NAME, --native-target ARCH-OS, --backend c|direct-wasm (experimental wasm32-freestanding and wasm64-freestanding shared libraries), --emit-object (direct-wasm only), --platform host|wasm32-wasip3|wasm32-freestanding|wasm64-freestanding, --profile debug|iteration|shipping, --runtime-checks on|off, --float-mode strict|fast, --linker auto|system|lld|mold, --lto off|thin|auto, --incremental-link, --cache-dir DIR, --no-cache, --package-cache DIR, --locked, --kind KIND, --link-input FILE, --explain, --timings, --diagnostic-format=human|compact|json.\n\nExample: zeo build",
        category: "development",
    },
    CommandSpec {
        name: "emit-c",
        summary_usage: "emit-c SOURCE -o OUT",
        summary: "Check and emit generated C without native compilation",
        usage: "zeo emit-c SOURCE_OR_MANIFEST -o OUTPUT [OPTIONS]",
        help_body: "Check source and write C without invoking a native C compiler. Directory modules and manifest targets write a new C output directory. Options include --target NAME, --native-target ARCH-OS, --platform PLATFORM, --profile NAME, --runtime-checks on|off, --float-mode strict|fast, --package-cache DIR, and --diagnostic-format=human|compact|json.",
        category: "development",
    },
    CommandSpec {
        name: "verify",
        summary_usage: "verify export|check|suggest",
        summary: "Export or check contracts and laws, or suggest law proofs",
        usage: "zeo verify export INPUT -o OUT [OPTIONS]\nzeo verify check INPUT --proofs DIR -o OUT [OPTIONS]\nzeo verify export INPUT --laws LAWS.toml -o OUT [OPTIONS]\nzeo verify check INPUT --laws LAWS.toml --proofs DIR -o OUT [OPTIONS]\nzeo verify suggest INPUT --laws LAWS.toml -o OUT [OPTIONS]\nzeo verify export INPUT --contracts [--total] -o OUT [OPTIONS]\nzeo verify check INPUT --contracts [--total] --proofs DIR -o OUT [OPTIONS]",
        help_body: "Export the checked model and law statements without Lean, check proofs with\npinned Lean, or search for candidate proof terms. OUT is a dedicated directory.\nExport and check discover inline and paired Zeo laws and declared package law targets.\nUse --target NAME to select one build or law target.\nOptions: --target NAME, --profile NAME, --runtime-checks on|off,\n--native-target ARCH-OS, --platform PLATFORM, --locked, --package-cache DIR,\n--comptime-input NAME=FILE, --comptime-steps N, --comptime-memory N, --comptime-ms N,\n--validate-c [--c-input FILE] (export and check),\n--prove-backend [--backend-input FILE] (check, restricted x86-64 leaf).",
        category: "verification",
    },
    CommandSpec {
        name: "lock",
        summary_usage: "lock MANIFEST",
        summary: "Resolve a package dependency lockfile",
        usage: "zeo lock MANIFEST [--package-cache DIR]",
        help_body: "Resolve installed source dependencies and write package.lock. Resolution is offline; published sources must already be in the package cache.",
        category: "package",
    },
    CommandSpec {
        name: "fetch",
        summary_usage: "fetch [MANIFEST]",
        summary: "Refresh package.lock from installed sources",
        usage: "zeo fetch [MANIFEST] [--package-cache DIR] [--registry-url URL] [--github-repo OWNER/REPO]",
        help_body: "Without a manifest, use package.toml in the current directory. Fetch missing published source archives into the package cache and refresh package.lock after dependency edits. Existing locked published content is still verified. The first-party zeo registry uses zeo-stdlib GitHub Releases. For private releases, install GitHub CLI and run gh auth login; Zeo uses that credential on HTTP 404. --github-repo selects a first-party release repository; --registry-url selects an alternate HTTP(S) archive base.",
        category: "package",
    },
];

pub(super) fn render_top_help() -> String {
    let mut output = String::from("Zeo compiler\n\nUsage: zeo COMMAND [OPTIONS]\n\nCommands:\n");
    append_command_summaries(&mut output);
    output.push_str("\nUse 'zeo COMMAND --help' for command options. 'zeo --version' prints the compiler version; 'zeo --build-info' identifies the binary and manifest parser.");
    output
}

pub(super) fn append_command_summaries(output: &mut String) {
    for spec in COMMAND_SPECS {
        writeln!(
            output,
            "  {:<SUMMARY_USAGE_WIDTH$} {}",
            spec.summary_usage, spec.summary
        )
        .expect("writing to a String");
    }
}

pub(super) fn command_help(command: &str) -> String {
    let spec = COMMAND_SPECS
        .iter()
        .find(|spec| spec.name == command)
        .expect("only supported commands have help");
    format!("{}\n\n{}", spec.usage, spec.help_body)
}
