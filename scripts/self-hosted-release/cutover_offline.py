"""Validate retained audited commands and their observable witnesses."""

import re
from dataclasses import dataclass
from pathlib import PurePath, PurePosixPath, PureWindowsPath
from urllib.parse import unquote, urlsplit

from cutover_evidence import lsp_reply, parse_json, require

LINUX_AUDIT_EVENTS = {"execve", "execveat", "clone", "clone3", "fork", "vfork", "openat"}
NATIVE_STAGES = {"stage0", "stage1", "stage2"}


@dataclass(frozen=True)
class BuildTools:
    cmake: PurePath
    compiler: PurePath
    ninja: PurePath
    compiler_id: str
    compiler_version: str


def native_path(host, value):
    if host.startswith("windows-"):
        return PureWindowsPath(value.removeprefix("\\\\?\\"))
    return PurePosixPath(value)


def command_lines(offline, name):
    lines = (offline / f"{name}.command.txt").read_text(encoding="utf-8").splitlines()
    require(len(lines) >= 2 and lines[0].startswith("cwd=") and all(lines[1:]),
            f"{name}: missing command receipt")
    return lines[0][4:], lines[1:]


def expected_witnesses(root, suffix):
    run = root / "workspace/build"
    tests = root / "workspace/verified-occupancy/build"
    zeroes = ".zeo-build-" + "0" * 32
    image = f"image{suffix}"
    return {
        "direct": root / "control" / f"python{suffix}",
        "indirect": root / "control" / f"bundled-fallback{suffix}",
        "run-image": run / zeroes / image,
        "test-image": tests / "tests" / zeroes / image,
        "sibling-image": tests / "other-tests" / zeroes / image,
        "long-nonce": tests / "tests" / (zeroes + "0") / image,
        "nested-image": tests / "tests" / zeroes / "nested" / image,
    }


def audit_argv(offline, name, host, root, network):
    cwd, args = command_lines(offline, name)
    path = lambda value: native_path(host, value)
    require(path(cwd) == root, f"{name}: audited work directory changed")
    if host.startswith("windows-"):
        mode = "smoke" if network == "pending-hosted-windows-controls" else "offline"
        require(len(args) >= 5 and path(args[0]) == root / "control/windows-audit.exe"
                and args[1] == mode and path(args[2]) == root and path(args[3]) == root / "allow.txt",
                f"{name}: wrong Windows audit command")
        return args[4:]
    if host == "macos-arm64":
        require(len(args) >= 4 and path(args[0]) == PurePosixPath("/usr/bin/sandbox-exec")
                and args[1] == "-f" and path(args[2]) == root / "evidence/offline.sb",
                f"{name}: wrong macOS audit command")
        return args[3:]
    last_separator = len(args) - 1 - args[::-1].index("--")
    trace = args[1:last_separator]
    namespace, separator, _ = " ".join(trace).partition(" -- ")
    require(path(args[0]).name == "unshare" and separator
            and namespace in {"--net", "--user --map-root-user --net"} and trace[-2] == "-o"
            and path(trace[-1]) == root / f"evidence/{name}.trace",
            f"{name}: wrong Linux audit command or trace path")
    trace_command = trace[trace.index("--") + 1:]
    require(len(trace_command) == 10 and path(trace_command[0]).name == "strace"
            and trace_command[1:7] == ["--seccomp-bpf", "-f", "-q", "-s", "4096", "-e"]
            and trace_command[-2] == "-o", f"{name}: missing process audit tracer")
    selector, _, value = trace_command[7].partition("=")
    events = set(value.split(","))
    require(selector == "trace" and LINUX_AUDIT_EVENTS <= events
            and all(re.fullmatch(r"[a-z_][a-z0-9_]*", event) for event in events),
            f"{name}: Linux audit trace must positively select the required execution and process events")
    return args[last_separator + 1:]


def check_audit_paths(offline, host, result, lean_directory, tools):
    path = lambda value: native_path(host, value)
    cwd, _ = command_lines(offline, "replay")
    root = path(cwd)
    require(root.is_absolute() and ".." not in root.parts, "replay audit root is invalid")
    replay = audit_argv(offline, "replay", host, root, result["network"])
    cmake = path(replay[0])
    require(cmake in tools and cmake.name.lower() in {"cmake", "cmake.exe"}
            and replay[-2] == "-P" and path(replay[-1]) == root / "support/release/matrix.cmake",
            "replay did not execute the audited CMake matrix")
    options = {}
    for argument in replay[1:-2]:
        key, separator, value = argument.partition("=")
        require(key.startswith("-D") and separator and value and key[2:] not in options,
                "malformed audit replay argument")
        options[key[2:]] = value
    expected = {"ZEO_SHA256": result["archive_sha256"], "ZEO_REVISION": result["revision"],
                "ZEO_HOST": host, "ZEO_LEAN_DIRECTORY": lean_directory}
    require(set(options) == expected.keys() | {"ZEO_WORK", "ZEO_ARCHIVE", "ZEO_LEAN_ARCHIVE", "ZEO_JOBS"}
            and all(options[key] == value for key, value in expected.items())
            and path(options["ZEO_WORK"]) == root and path(options["ZEO_ARCHIVE"]).is_absolute()
            and path(options["ZEO_LEAN_ARCHIVE"]).is_absolute() and options["ZEO_JOBS"].isdigit(),
            "replay command did not use the qualified host, revision, or archives")

    suffix = ".exe" if host.startswith("windows-") else ""
    witnesses = expected_witnesses(root, suffix)
    for name, witness in witnesses.items():
        actual = audit_argv(offline, name, host, root, result["network"])
        if name == "indirect":
            require(len(actual) == 9 and path(actual[0]) == path(actual[3]) == cmake
                    and actual[1:3] == actual[4:6] == ["-E", "env"], "indirect: missing two CMake forwarding steps")
            actual = actual[6:]
        require(len(actual) == 3 and path(actual[0]) == witness and actual[1:] == ["-E", "true"],
                f"{name}: wrong audited witness command")
        denied = name not in {"run-image", "test-image"}
        check_process_witness(offline, host, name, witness, denied, cmake)
    check_process_witness(offline, host, "replay", cmake, False, cmake)
    build = check_observed_build_tools(offline, host, tools)
    require(build.cmake == cmake, "offline installer CMake differs from replay")
    check_replay_tools(offline, host, root, tools, build)
    cwd, executable = command_lines(offline, "executable")
    require(path(cwd) == root / "workspace" and len(executable) == 1
            and path(executable[0]) == root / "workspace" / f"offline-probe{suffix}",
            "offline native program command differs from its installed witness")
    cwd, lean = command_lines(offline, "lean-version")
    require(path(cwd) == root / "workspace" and len(lean) == 2 and lean[1] == "--version"
            and path(lean[0]) == root / "proof-tool" / lean_directory / "bin" / f"lean{suffix}",
            "Lean version command did not use the pinned proof tool")
    return root


def check_process_witness(offline, host, name, expected, denied, cmake):
    path = lambda value: native_path(host, value)
    if host.startswith("linux-"):
        lines = (offline / f"{name}.exec.txt").read_text(encoding="utf-8").splitlines()
        blocked = [path(line.removeprefix("forbidden ")) for line in lines if line.startswith("forbidden ")]
        allowed = [path(line) for line in lines if not line.startswith("forbidden ")]
        require(blocked == ([expected] if denied else []) and (denied or allowed and allowed[0] == expected),
                f"{name}: Linux audit did not observe expected executable")
        if name == "indirect":
            require(allowed[:2] == [cmake, cmake], "indirect: Linux audit did not observe both forwarding processes")
    else:
        stderr = (offline / f"{name}.stderr").read_text(encoding="utf-8", errors="replace")
        if host.startswith("windows-"):
            blocked = [path(item) for item in re.findall(r"^audit forbidden exec (.+)$", stderr, re.MULTILINE)]
            allowed = [path(item) for item in re.findall(r"^audit exec \d+ (.+)$", stderr, re.MULTILINE)]
            require(blocked == ([expected] if denied else []) and (denied or allowed and allowed[0] == expected),
                    f"{name}: Windows audit did not observe expected executable")
            if name == "indirect":
                require(allowed[:2] == [cmake, cmake], "indirect: Windows audit did not observe both forwarding processes")
        elif name == "indirect":
            # The nested CMake env wrapper reports a bare seatbelt error.
            profile = (offline / "offline.sb").read_text(encoding="utf-8")
            require(stderr.strip().lower() in {"operation not permitted", "permission denied"}
                    and "(deny process-exec)" in profile and "(deny network*)" in profile
                    and f'(literal "{expected}")' not in profile,
                    "indirect: missing seatbelt failure or witness escaped the sandbox policy")
        elif denied:
            denied_path = re.fullmatch(r"sandbox-exec: execvp\(\) of '(.+)' failed: (?:Operation not permitted|Permission denied)",
                                       stderr.strip())
            require(denied_path and path(denied_path[1]) == expected, f"{name}: seatbelt denied a different executable")
        else:
            require(not stderr.strip(), f"{name}: unexpected seatbelt output from allowed command")


def check_replay_tools(offline, host, root, tools, build):
    if host == "macos-arm64":
        return  # Seatbelt receipts retain the allow policy and the CMake tool paths.
    windows = host.startswith("windows-")
    trace = offline / ("replay.stderr" if windows else "replay.exec.txt")
    contents = trace.read_text(encoding="utf-8", errors="replace")
    observed = re.findall(r"^audit exec \d+ (.+)$", contents, re.MULTILINE) if windows else contents.splitlines()
    observed = {native_path(host, entry) for entry in observed}
    require(all(path.is_absolute() and ".." not in path.parts for path in observed),
            "replay recorded an invalid executable path")
    require(any(compiler_matches(path, build, host, tools) for path in observed),
            "replay did not execute the resolved C compiler")
    require(build.ninja in observed, "replay did not execute the configured Ninja")
    for path in observed:
        if path in tools:
            continue
        driver = re.fullmatch(r"(?:(?:[a-z0-9_]+-linux-gnu-)?(?:cc|gcc|clang)(?:-[0-9]+)?|cl|clang-cl)(?:\.exe)?",
                              path.name.lower())
        if not driver and path.is_relative_to(root):
            continue
        # strace retains the argv path, while the inventory records real paths.
        shell_alias = path == PurePosixPath("/bin/sh") and any(
            tool in tools for tool in (PurePosixPath("/usr/bin/dash"), PurePosixPath("/usr/bin/bash"))
        )
        linker_alias = path.name.endswith("-ld") and path.with_name(path.name + ".bfd") in tools
        require(not windows and (shell_alias or linker_alias), f"replay executed {path.name} outside recorded tools")


def compiler_name_matches(name, host, compiler_id, version):
    major = re.escape(version.partition(".")[0])
    if host.startswith("windows-"):
        return (compiler_id, name.lower()) in {("MSVC", "cl.exe"), ("Clang", "clang-cl.exe")}
    if host == "macos-arm64":
        return compiler_id in {"AppleClang", "Clang"} and name in {"cc", "gcc", "clang"}
    architecture = "x86_64" if host == "linux-x64" else "aarch64"
    family = {"GNU": "gcc", "Clang": "clang"}.get(compiler_id)
    return family is not None and (
        name == "cc" or re.fullmatch(rf"(?:{architecture}-linux-gnu-)?{family}(?:-{major})?", name)
    )


def compiler_matches(path, build, host, tools):
    return (path in tools and tools[path] == tools[build.compiler]
            and compiler_name_matches(path.name, host, build.compiler_id, build.compiler_version))


def compiler_setting_matches(setting, build, host, tools):
    if setting.is_absolute():
        return compiler_matches(setting, build, host, tools)
    if len(setting.parts) != 1:
        return False
    if host.startswith("windows-") and not setting.suffix:
        setting = setting.with_suffix(".exe")
    sibling = build.compiler.with_name(setting.name)
    if sibling in tools:
        return compiler_matches(sibling, build, host, tools)
    # A bare Linux CC names a compiler family. It does not identify a path that was executed.
    return host.startswith("linux-") and (
        setting.name == "cc" or setting.name == {"GNU": "gcc", "Clang": "clang"}.get(build.compiler_id)
    )


def check_observed_build_tools(offline, host, tools):
    path = lambda value: native_path(host, value)
    _, install = command_lines(offline, "install")
    cmake = path(install[0])
    require(cmake in tools and cmake.name.lower() in {"cmake", "cmake.exe"}, "offline installer CMake is not inventoried")
    configurations = {}
    active = None
    for line in (offline / "install.stdout").read_text(encoding="utf-8", errors="replace").splitlines():
        if line.startswith("-- ") and ";-DCMAKE_C_COMPILER:FILEPATH=" in line:
            argv = line[3:].split(";")
            stage = argv[argv.index("-B") + 1]
            require(stage in NATIVE_STAGES and stage not in configurations and path(argv[0]) == cmake,
                    "unexpected native configuration command")
            compiler, ninja = [
                [path(argument.removeprefix(flag)) for argument in argv if argument.startswith(flag)]
                for flag in ("-DCMAKE_C_COMPILER:FILEPATH=", "-DCMAKE_MAKE_PROGRAM:FILEPATH=")
            ]
            require(len(compiler) == len(ninja) == 1 and compiler[0].is_absolute() and ninja[0] in tools
                    and ninja[0].name.lower() in {"ninja", "ninja.exe"},
                    f"{stage}: configured tools differ from native inventory")
            active = configurations[stage] = (compiler[0], ninja[0], [], [])
        elif active is not None:
            if line.startswith("-- The C compiler identification is "):
                active[2].append(line.removeprefix("-- The C compiler identification is ").split())
            if line.startswith("-- Check for working C compiler: "):
                active[3].append(path(line.removeprefix("-- Check for working C compiler: ").split(" - ", 1)[0]))

    require(configurations.keys() == NATIVE_STAGES, "native build settings missing for one or more stages")
    builds = []
    for stage, (configured, ninja, identities, compilers) in configurations.items():
        require(len(compilers) == len(identities) == 1 and len(identities[0]) == 2,
                f"{stage}: missing CMake compiler identification or resolved path")
        compiler_id, version = identities[0]
        compiler = compilers[0]
        require(compiler in tools and compiler_name_matches(compiler.name, host, compiler_id, version)
                and re.fullmatch(r"[0-9]+(?:\.[0-9]+)+", version),
                f"{stage}: detected C compiler differs from native inventory or compiler family")
        build = BuildTools(cmake, compiler, ninja, compiler_id, version)
        require(compiler_matches(configured, build, host, tools),
                f"{stage}: configured C compiler does not match the detected compiler")
        builds.append(build)
    require(len(set(builds)) == 1, "resolved native toolchain must agree across all three stages")
    return builds[0]


def check_graph_and_lsp(offline, host, root, version):
    suffix = ".exe" if host.startswith("windows-") else ""
    path = lambda value: native_path(host, value)
    cwd, argv = command_lines(offline, "graph")
    require(path(cwd) == root / "workspace" and path(argv[0]) == root / "active/bin" / f"zeo-dev{suffix}"
            and argv[1:6] == ["graph", "locked-probe/package.toml", "--target", "probe", "--locked"]
            and len(argv) == 8 and argv[6] == "--package-cache" and path(argv[7]) == root / "active/share/zeo/packages",
            "graph command did not inspect the locked offline package")
    packages, dependencies, modules = {}, {}, set()
    for line in (offline / "graph.stdout").read_text(encoding="utf-8").splitlines():
        fields = line.split("\t")
        kind = fields[0]
        if kind == "package":
            _, identity, name = fields
            require(name not in packages and re.fullmatch(re.escape(name) + r"@[^:\t]+:[0-9a-f]{64}", identity),
                    "graph contains an invalid or duplicate package identity")
            packages[name] = identity
        elif kind == "dependency":
            _, owner, alias, target = fields
            require((owner, alias) not in dependencies, "graph contains a duplicate dependency")
            dependencies[owner, alias] = target
        elif kind == "module":
            _, owner, name = fields
            modules.add((owner, name))
        else:
            # Native and root records are validated by the audited graph command.
            require(kind in {"binding", "import", "source", "source-path", "symbol",
                             "native", "root", "native-source", "target"} and len(fields) >= 2,
                    "graph contains an invalid record")
    require(set(packages) == {"compiler-prerequisites", "zeo-core", "zeo-std"}
            and packages["zeo-core"].startswith("zeo-core@0.2.7:")
            and packages["zeo-std"].startswith("zeo-std@0.2.11:"), "graph omitted locked packages")
    probe, core, std = (packages[name] for name in ("compiler-prerequisites", "zeo-core", "zeo-std"))
    require(dependencies == {(probe, "core"): core, (probe, "std"): std, (std, "core"): core}
            and {(probe, "driver"), (std, "console")} <= modules, "graph omitted locked dependencies or modules")

    cwd, argv = command_lines(offline, "lsp")
    require(path(cwd) == root / "workspace" and len(argv) == 4
            and path(argv[0]) == root / "workspace" / f"lsp-probe{suffix}"
            and path(argv[1]) == root / "active/bin" / f"zeo-lsp{suffix}",
            "LSP command did not use the installed server")
    opened, requested = map(parse_json, argv[2:])
    document = opened["params"]["textDocument"]
    uri = urlsplit(document["uri"])
    work_file = (root / "workspace/format.zeo").as_posix()
    expected_uri_path = "/" + work_file if suffix else work_file
    require(opened["method"] == "textDocument/didOpen"
            and document["text"] == "fn overlay() -> i32 { return 0; }\n"
            and uri.scheme == "file" and not (uri.netloc or uri.query or uri.fragment)
            and unquote(uri.path) == expected_uri_path
            and requested["method"] == "textDocument/documentSymbol" and requested["id"] == 2
            and document["uri"] == requested["params"]["textDocument"]["uri"],
            "LSP command did not request symbols for the unsaved overlay")
    frames = [parse_json(line) for line in (offline / "lsp.stdout").read_bytes().splitlines()]
    require(len(frames) == 3, "offline LSP did not return initialize, overlay symbols, and shutdown")
    initialize, symbols, shutdown = frames
    lsp_reply(initialize, 1, version)
    lsp_reply(shutdown, 3, version)
    require(symbols["jsonrpc"] == "2.0" and symbols["id"] == 2 and "error" not in symbols
            and len(symbols["result"]) == 1 and symbols["result"][0]["name"] == "overlay"
            and symbols["result"][0]["kind"] == 12
            and symbols["result"][0]["selectionRange"] == {"start": {"line": 0, "character": 3},
                                                            "end": {"line": 0, "character": 10}},
            "offline LSP did not return the expected unsaved function symbol")
