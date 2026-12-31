import { posix } from "node:path";
import { equal, escapeRegex, fullMatch, lines, lspReply, numeric, own, parseJson, readText, require,
    subset, type Host } from "./evidence.ts";

export const LINUX_AUDIT_EVENTS = ["execve", "execveat", "clone", "clone3", "fork", "vfork", "openat"];
const NATIVE_STAGES = ["stage0", "stage-bridge", "stage1", "stage2"];

// Audit evidence keeps its original paths even when read on another host. Preserve
// parent traversal components so the validators can reject them before reconciliation.
export class EvidencePath {
    readonly parts: string[];
    readonly anchor: string;
    readonly absolute: boolean;
    readonly windows: boolean;

    constructor(value: string, windows: boolean) {
        require(typeof value === "string", "invalid evidence path");
        this.windows = windows;
        let rest = windows ? value.replace(/\\/g, "/") : value;
        if (windows) {
            const unc = /^(\/\/[^/]+\/[^/]+)(?:\/|$)/.exec(rest);
            const drive = /^[A-Za-z]:\/?/.exec(rest);
            this.anchor = unc ? unc[1] + "/" : drive ? drive[0] : rest.startsWith("/") ? "/" : "";
            this.absolute = Boolean(unc || drive?.[0].endsWith("/"));
            rest = rest.slice(unc ? unc[0].length : this.anchor.length);
        } else {
            this.anchor = rest.startsWith("//") && !rest.startsWith("///") ? "//" : rest.startsWith("/") ? "/" : "";
            this.absolute = Boolean(this.anchor);
            rest = rest.slice(this.anchor.length);
        }
        this.parts = [...(this.anchor ? [this.anchor] : []), ...rest.split("/").filter(part => part && part !== ".")];
    }

    get key() { return this.windows ? this.asPosix().toLowerCase() : this.asPosix(); }
    get name() { return this.parts.length > Number(Boolean(this.anchor)) ? this.parts.at(-1)! : ""; }
    get suffix() { return posix.extname(this.name); }
    get parent(): EvidencePath {
        if (!this.name) return this;
        const path = this.parts.slice(Number(Boolean(this.anchor)), -1).join("/");
        return new EvidencePath(this.anchor + path, this.windows);
    }

    asPosix() { return (this.anchor + this.parts.slice(Number(Boolean(this.anchor))).join("/")) || "."; }
    toString() { return this.windows ? this.asPosix().replace(/\//g, "\\") : this.asPosix(); }
    equals(path: EvidencePath) { return this.key === path.key; }
    within(root: EvidencePath) {
        const parts = this.windows ? this.parts.map(part => part.toLowerCase()) : this.parts;
        const scope = root.windows ? root.parts.map(part => part.toLowerCase()) : root.parts;
        return scope.every((part, index) => part === parts[index]);
    }
    join(...parts: string[]) {
        return new EvidencePath(this.asPosix().replace(/\/$/, "") + "/" + parts.join("/"), this.windows);
    }
    withName(name: string) {
        if (!this.parent.name && !this.parent.anchor) return new EvidencePath(name, this.windows);
        return this.parent.join(name);
    }
}

export function nativePath(host: Host, value: string) {
    const windows = host.startsWith("windows-");
    return new EvidencePath(windows && typeof value === "string" ? value.replace(/^\\\\\?\\/, "") : value, windows);
}

export type NativeTools = Map<string, { path: EvidencePath; digest: string }>;
type BuildTools = { cmake: EvidencePath; compiler: EvidencePath; ninja: EvidencePath; compilerId: string; compilerVersion: string };

function commandLines(offline: string, name: string): [string, string[]] {
    const [working, ...args] = lines(readText(offline + "/" + name + ".command.txt"));
    require(working?.startsWith("cwd=") && args.length >= 1 && args.every(Boolean), name + ": missing command receipt");
    return [working.slice(4), args];
}

export function expectedWitnesses(root: EvidencePath, suffix: string) {
    const run = root.join("workspace/build");
    const tests = root.join("workspace/verified-occupancy/build");
    const zeroes = ".zeo-build-" + "0".repeat(32);
    const image = "image" + suffix;
    return {
        direct: root.join("control", "python" + suffix),
        indirect: root.join("control", "bundled-fallback" + suffix),
        "run-image": run.join(zeroes, image),
        "test-image": tests.join("tests", zeroes, image),
        "sibling-image": tests.join("other-tests", zeroes, image),
        "long-nonce": tests.join("tests", zeroes + "0", image),
        "nested-image": tests.join("tests", zeroes, "nested", image),
    };
}

function auditArgv(offline: string, name: string, host: Host, root: EvidencePath, network: string) {
    const [cwd, args] = commandLines(offline, name);
    const path = (value: string) => nativePath(host, value);
    require(path(cwd).equals(root), name + ": audited work directory changed");
    if (host.startsWith("windows-")) {
        const mode = network === "pending-hosted-windows-controls" ? "smoke" : "offline";
        require(args.length >= 5 && path(args[0]).equals(root.join("control/windows-audit.exe"))
            && args[1] === mode && path(args[2]).equals(root) && path(args[3]).equals(root.join("allow.txt")),
            name + ": wrong Windows audit command");
        return args.slice(4);
    }
    if (host === "macos-arm64") {
        require(args.length >= 4 && path(args[0]).equals(path("/usr/bin/sandbox-exec"))
            && args[1] === "-f" && path(args[2]).equals(root.join("evidence/offline.sb")), name + ": wrong macOS audit command");
        return args.slice(3);
    }
    const last = args.lastIndexOf("--");
    const trace = args.slice(1, last);
    const separator = trace.indexOf("--");
    const namespace = trace.slice(0, separator).join(" ");
    require(last > 0 && path(args[0]).name === "unshare" && separator >= 0
        && ["--net", "--user --map-root-user --net"].includes(namespace) && trace.at(-2) === "-o"
        && path(trace.at(-1)!).equals(root.join("evidence", name + ".trace")), name + ": wrong Linux audit command or trace path");
    const command = trace.slice(separator + 1);
    require(command.length === 10 && path(command[0]).name === "strace"
        && equal(command.slice(1, 7), ["--seccomp-bpf", "-f", "-q", "-s", "4096", "-e"])
        && command.at(-2) === "-o", name + ": missing process audit tracer");
    const events = command[7].slice(6).split(",");
    require(command[7].startsWith("trace=") && subset(LINUX_AUDIT_EVENTS, events)
        && events.every(event => fullMatch(/[a-z_][a-z0-9_]*/, event)),
        name + ": Linux audit trace must positively select the required execution and process events");
    return args.slice(last + 1);
}

export function checkAuditPaths(offline: string, host: Host, result: Record<string, string>, leanDirectory: string, tools: NativeTools) {
    const path = (value: string) => nativePath(host, value);
    const root = path(commandLines(offline, "replay")[0]);
    require(root.absolute && !root.parts.includes(".."), "replay audit root is invalid");
    const replay = auditArgv(offline, "replay", host, root, result.network);
    const cmake = path(replay[0]);
    require(tools.has(cmake.key) && ["cmake", "cmake.exe"].includes(cmake.name.toLowerCase())
        && replay.at(-2) === "-P" && path(replay.at(-1)!).equals(root.join("support/release/matrix.cmake")),
        "replay did not execute the audited CMake matrix");
    const options = new Map<string, string>();
    for (const argument of replay.slice(1, -2)) {
        const equal = argument.indexOf("=");
        const key = argument.slice(2, equal);
        require(argument.startsWith("-D") && equal >= 2 && argument.length > equal + 1 && !options.has(key),
            "malformed audit replay argument");
        options.set(key, argument.slice(equal + 1));
    }
    const expected = { ZEO_SHA256: result.archive_sha256, ZEO_REVISION: result.revision, ZEO_HOST: host, ZEO_LEAN_DIRECTORY: leanDirectory };
    require(equal(new Set(options.keys()), new Set([...Object.keys(expected), "ZEO_WORK", "ZEO_ARCHIVE", "ZEO_LEAN_ARCHIVE", "ZEO_JOBS"]))
        && Object.entries(expected).every(([key, value]) => options.get(key) === value)
        && path(options.get("ZEO_WORK")!).equals(root) && path(options.get("ZEO_ARCHIVE")!).absolute
        && path(options.get("ZEO_LEAN_ARCHIVE")!).absolute && fullMatch(/[0-9]+/, options.get("ZEO_JOBS")),
        "replay command did not use the qualified host, revision, or archives");

    const suffix = host.startsWith("windows-") ? ".exe" : "";
    for (const [name, witness] of Object.entries(expectedWitnesses(root, suffix))) {
        let actual = auditArgv(offline, name, host, root, result.network);
        if (name === "indirect") {
            require(actual.length === 9 && path(actual[0]).equals(cmake) && path(actual[3]).equals(cmake)
                && equal(actual.slice(1, 3), ["-E", "env"]) && equal(actual.slice(4, 6), ["-E", "env"]),
                "indirect: missing two CMake forwarding steps");
            actual = actual.slice(6);
        }
        require(actual.length === 3 && path(actual[0]).equals(witness) && equal(actual.slice(1), ["-E", "true"]),
            name + ": wrong audited witness command");
        checkProcessWitness(offline, host, name, witness, name !== "run-image" && name !== "test-image", cmake);
    }
    checkProcessWitness(offline, host, "replay", cmake, false, cmake);
    const build = checkObservedBuildTools(offline, host, tools);
    require(build.cmake.equals(cmake), "offline installer CMake differs from replay");
    checkReplayTools(offline, host, root, tools, build);
    const [execCwd, executable] = commandLines(offline, "executable");
    require(path(execCwd).equals(root.join("workspace")) && executable.length === 1
        && path(executable[0]).equals(root.join("workspace", "offline-probe" + suffix)),
        "offline native program command differs from its installed witness");
    const [leanCwd, lean] = commandLines(offline, "lean-version");
    require(path(leanCwd).equals(root.join("workspace")) && lean.length === 2 && lean[1] === "--version"
        && path(lean[0]).equals(root.join("proof-tool", leanDirectory, "bin", "lean" + suffix)),
        "Lean version command did not use the pinned proof tool");
    return root;
}

function checkProcessWitness(offline: string, host: Host, name: string, expected: EvidencePath, denied: boolean, cmake: EvidencePath) {
    const path = (value: string) => nativePath(host, value);
    const windows = host.startsWith("windows-");
    if (windows || host.startsWith("linux-")) {
        const log = readText(offline + "/" + name + (windows ? ".stderr" : ".exec.txt"), windows);
        const blocked = windows ? [...log.matchAll(/^audit forbidden exec (.+)$/gm)].map(match => match[1])
            : lines(log).filter(line => line.startsWith("forbidden ")).map(line => line.slice(10));
        const allowed = windows ? [...log.matchAll(/^audit exec \d+ (.+)$/gm)].map(match => match[1])
            : lines(log).filter(line => !line.startsWith("forbidden "));
        require(equal(blocked.map(value => path(value).key), denied ? [expected.key] : [])
            && (denied || (allowed.length && path(allowed[0]).equals(expected))),
            name + ": " + (windows ? "Windows" : "Linux") + " audit did not observe expected executable");
        if (name === "indirect") {
            require(equal(allowed.slice(0, 2).map(value => path(value).key), [cmake.key, cmake.key]),
                "indirect: " + (windows ? "Windows" : "Linux") + " audit did not observe both forwarding processes");
        }
        return;
    }
    const stderr = readText(offline + "/" + name + ".stderr", true).trim();
    if (name === "indirect") {
        const profile = readText(offline + "/offline.sb");
        require(["operation not permitted", "permission denied"].includes(stderr.toLowerCase())
            && profile.includes("(deny process-exec)") && profile.includes("(deny network*)")
            && !profile.includes('(literal "' + expected + '")'),
            "indirect: missing seatbelt failure or witness escaped the sandbox policy");
    } else if (denied) {
        const match = /^sandbox-exec: execvp\(\) of '(.+)' failed: (?:Operation not permitted|Permission denied)$/.exec(stderr);
        require(match && path(match[1]).equals(expected), name + ": seatbelt denied a different executable");
    } else {
        require(!stderr, name + ": unexpected seatbelt output from allowed command");
    }
}

function checkReplayTools(offline: string, host: Host, root: EvidencePath, tools: NativeTools, build: BuildTools) {
    if (host === "macos-arm64") return;
    const windows = host.startsWith("windows-");
    const text = readText(offline + "/" + (windows ? "replay.stderr" : "replay.exec.txt"), true);
    const observed = (windows ? [...text.matchAll(/^audit exec \d+ (.+)$/gm)].map(match => match[1]) : lines(text))
        .map(entry => nativePath(host, entry));
    require(observed.every(path => path.absolute && !path.parts.includes("..")), "replay recorded an invalid executable path");
    require(observed.some(path => compilerMatches(path, build, host, tools)), "replay did not execute the resolved C compiler");
    require(observed.some(path => path.equals(build.ninja)), "replay did not execute the configured Ninja");
    for (const path of observed) {
        if (tools.has(path.key)) continue;
        const driver = fullMatch(/(?:(?:[a-z0-9_]+-linux-gnu-)?(?:cc|gcc|clang)(?:-[0-9]+)?|cl|clang-cl)(?:\.exe)?/,
            path.name.toLowerCase());
        if (!driver && path.within(root)) continue;
        const shellAlias = path.asPosix() === "/bin/sh" && ["/usr/bin/dash", "/usr/bin/bash"].some(tool => tools.has(tool));
        const linkerAlias = path.name.endsWith("-ld") && tools.has(path.withName(path.name + ".bfd").key);
        require(!windows && (shellAlias || linkerAlias), "replay executed " + path.name + " outside recorded tools");
    }
}

function compilerNameMatches(name: string, host: Host, compilerId: string, version: string) {
    const lower = name.toLowerCase();
    if (host.startsWith("windows-")) return compilerId === "MSVC" && lower === "cl.exe"
        || compilerId === "Clang" && lower === "clang-cl.exe";
    if (host === "macos-arm64") return ["AppleClang", "Clang"].includes(compilerId) && ["cc", "gcc", "clang"].includes(name);
    const architecture = host === "linux-x64" ? "x86_64" : "aarch64";
    const family = new Map([["GNU", "gcc"], ["Clang", "clang"]]).get(compilerId);
    return family !== undefined && (name === "cc" || fullMatch(new RegExp("(?:"
        + architecture + "-linux-gnu-)?" + family + "(?:-" + escapeRegex(version.split(".")[0]) + ")?"), name));
}

function compilerMatches(path: EvidencePath, build: BuildTools, host: Host, tools: NativeTools) {
    return tools.has(path.key) && tools.get(path.key)!.digest === tools.get(build.compiler.key)?.digest
        && compilerNameMatches(path.name, host, build.compilerId, build.compilerVersion);
}

export function compilerSettingMatches(setting: EvidencePath, build: BuildTools, host: Host, tools: NativeTools) {
    if (setting.absolute) return compilerMatches(setting, build, host, tools);
    if (setting.parts.length !== 1) return false;
    const name = host.startsWith("windows-") && !setting.suffix ? setting.name + ".exe" : setting.name;
    const sibling = build.compiler.withName(name);
    if (tools.has(sibling.key)) return compilerMatches(sibling, build, host, tools);
    return host.startsWith("linux-") && (name === "cc" || (build.compilerId === "GNU" && name === "gcc")
        || (build.compilerId === "Clang" && name === "clang"));
}

export function checkObservedBuildTools(offline: string, host: Host, tools: NativeTools): BuildTools {
    const path = (value: string) => nativePath(host, value);
    const cmake = path(commandLines(offline, "install")[1][0]);
    require(tools.has(cmake.key) && ["cmake", "cmake.exe"].includes(cmake.name.toLowerCase()),
        "offline installer CMake is not inventoried");
    type Configuration = { configured: EvidencePath; ninja: EvidencePath; identities: string[][]; compilers: EvidencePath[] };
    const configurations = new Map<string, Configuration>();
    let active: Configuration | undefined;
    const identification = "-- The C compiler identification is ";
    const working = "-- Check for working C compiler: ";
    for (const line of lines(readText(offline + "/install.stdout", true))) {
        if (line.startsWith("-- ") && line.includes(";-DCMAKE_C_COMPILER:FILEPATH=")) {
            const argv = line.slice(3).split(";");
            const marker = argv.indexOf("-B");
            const stage = argv[marker + 1];
            require(marker >= 0 && NATIVE_STAGES.includes(stage) && !configurations.has(stage) && path(argv[0]).equals(cmake),
                "unexpected native configuration command");
            const values = (flag: string) => argv.filter(arg => arg.startsWith(flag)).map(arg => path(arg.slice(flag.length)));
            const compiler = values("-DCMAKE_C_COMPILER:FILEPATH=");
            const ninja = values("-DCMAKE_MAKE_PROGRAM:FILEPATH=");
            require(compiler.length === 1 && ninja.length === 1 && compiler[0].absolute && tools.has(ninja[0].key)
                && ["ninja", "ninja.exe"].includes(ninja[0].name.toLowerCase()), stage + ": configured tools differ from native inventory");
            active = { configured: compiler[0], ninja: ninja[0], identities: [], compilers: [] };
            configurations.set(stage, active);
        } else if (active) {
            if (line.startsWith(identification)) active.identities.push(line.slice(identification.length).trim().split(/\s+/));
            if (line.startsWith(working)) active.compilers.push(path(line.slice(working.length).split(" - ", 1)[0]));
        }
    }
    require(equal(new Set(configurations.keys()), new Set(NATIVE_STAGES)), "native build settings missing for one or more stages");
    let result: BuildTools | undefined;
    for (const [stage, { configured, ninja, identities, compilers }] of configurations) {
        require(compilers.length === 1 && identities.length === 1 && identities[0].length === 2,
            stage + ": missing CMake compiler identification or resolved path");
        const [compilerId, compilerVersion] = identities[0];
        const compiler = compilers[0];
        require(tools.has(compiler.key) && compilerNameMatches(compiler.name, host, compilerId, compilerVersion)
            && fullMatch(/[0-9]+(?:\.[0-9]+)+/, compilerVersion),
            stage + ": detected C compiler differs from native inventory or compiler family");
        const build = { cmake, compiler, ninja, compilerId, compilerVersion };
        require(compilerMatches(configured, build, host, tools), stage + ": configured C compiler does not match the detected compiler");
        require(!result || (result.compiler.equals(compiler) && result.ninja.equals(ninja)
            && result.compilerId === compilerId && result.compilerVersion === compilerVersion),
            "resolved native toolchain must agree across all three stages");
        result = build;
    }
    return result!;
}

export function checkGraphAndLsp(offline: string, host: Host, root: EvidencePath, version: string) {
    const suffix = host.startsWith("windows-") ? ".exe" : "";
    const path = (value: string) => nativePath(host, value);
    const [cwd, argv] = commandLines(offline, "graph");
    require(path(cwd).equals(root.join("workspace")) && path(argv[0]).equals(root.join("active/bin", "zeo-dev" + suffix))
        && equal(argv.slice(1, 6), ["graph", "locked-probe/package.toml", "--target", "probe", "--locked"])
        && argv.length === 8 && argv[6] === "--package-cache" && path(argv[7]).equals(root.join("active/share/zeo/packages")),
        "graph command did not inspect the locked offline package");
    const packages = new Map<string, string>();
    const dependencies = new Map<string, string>();
    const modules = new Set<string>();
    const tuple = (owner: string, name: string) => JSON.stringify([owner, name]);
    for (const line of lines(readText(offline + "/graph.stdout"))) {
        const fields = line.split("\t");
        const [kind, identity, name, target] = fields;
        if (kind === "package") {
            require(fields.length === 3 && !packages.has(name) && fullMatch(new RegExp(escapeRegex(name) + "@[^:\\t]+:[0-9a-f]{64}"), identity),
                "graph contains an invalid or duplicate package identity");
            packages.set(name, identity);
        } else if (kind === "dependency") {
            const key = tuple(identity, name);
            require(fields.length === 4 && !dependencies.has(key), "graph contains a duplicate dependency");
            dependencies.set(key, target);
        } else if (kind === "module") {
            require(fields.length === 3, "graph contains an invalid module");
            modules.add(tuple(identity, name));
        } else {
            require(["binding", "import", "source", "source-path", "symbol", "native", "root", "native-source", "target"].includes(kind)
                && fields.length >= 2, "graph contains an invalid record");
        }
    }
    require(equal(new Set(packages.keys()), new Set(["compiler-prerequisites", "zeo-core", "zeo-std"]))
        && packages.get("zeo-core")?.startsWith("zeo-core@0.2.7:")
        && packages.get("zeo-std")?.startsWith("zeo-std@0.2.11:"), "graph omitted locked packages");
    const [probe, core, std] = ["compiler-prerequisites", "zeo-core", "zeo-std"].map(name => packages.get(name)!);
    require(equal(dependencies, new Map([[tuple(probe, "core"), core], [tuple(probe, "std"), std], [tuple(std, "core"), core]]))
        && subset([tuple(probe, "driver"), tuple(std, "console")], modules), "graph omitted locked dependencies or modules");

    const [lspCwd, lsp] = commandLines(offline, "lsp");
    require(path(lspCwd).equals(root.join("workspace")) && lsp.length === 4
        && path(lsp[0]).equals(root.join("workspace", "lsp-probe" + suffix))
        && path(lsp[1]).equals(root.join("active/bin", "zeo-lsp" + suffix)), "LSP command did not use the installed server");
    const [opened, requested] = lsp.slice(2).map(parseJson);
    const document = opened.params.textDocument;
    const uri = /^file:(?:\/\/([^/]*))?([^?#]*)(?:\?([^#]*))?(?:#(.*))?$/i.exec(document.uri);
    const workFile = root.join("workspace/format.zeo").asPosix();
    require(opened.method === "textDocument/didOpen" && document.text === "fn overlay() -> i32 { return 0; }\n"
        && uri && !uri[1] && !uri[3] && !uri[4] && decodeURIComponent(uri[2]) === (suffix ? "/" : "") + workFile
        && requested.method === "textDocument/documentSymbol" && numeric(requested.id) && Number(requested.id) === 2
        && document.uri === requested.params.textDocument.uri, "LSP command did not request symbols for the unsaved overlay");
    const frames = lines(readText(offline + "/lsp.stdout")).map(parseJson);
    require(frames.length === 3, "offline LSP did not return initialize, overlay symbols, and shutdown");
    const [initialize, symbols, shutdown] = frames;
    lspReply(initialize, 1, version);
    lspReply(shutdown, 3, version);
    require(symbols.jsonrpc === "2.0" && numeric(symbols.id) && Number(symbols.id) === 2 && !own(symbols, "error")
        && Array.isArray(symbols.result) && symbols.result.length === 1 && symbols.result[0].name === "overlay"
        && numeric(symbols.result[0].kind) && Number(symbols.result[0].kind) === 12
        && equal(symbols.result[0].selectionRange, { start: { line: 0, character: 3 }, end: { line: 0, character: 10 } }),
        "offline LSP did not return the expected unsaved function symbol");
}
