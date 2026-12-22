"""Validate retained audited commands and their observable witnesses."""

import re
from pathlib import PurePosixPath, PureWindowsPath
from urllib.parse import unquote, urlsplit

from cutover_evidence import lsp_reply, parse_json, require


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
    require(path(trace_command[0]).name == "strace" and
            "--seccomp-bpf" in trace_command and "-f" in trace_command and "-e" in trace_command,
            f"{name}: missing process audit tracer")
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
    check_replay_tools(offline, host, root, tools)
    check_observed_build_tools(offline, host, cmake, tools)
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


def check_replay_tools(offline, host, root, tools):
    if host == "macos-arm64":
        return  # Seatbelt receipts retain the allow policy and the CMake tool paths.
    windows = host.startswith("windows-")
    trace = offline / ("replay.stderr" if windows else "replay.exec.txt")
    contents = trace.read_text(encoding="utf-8", errors="replace")
    observed = re.findall(r"^audit exec \d+ (.+)$", contents, re.MULTILINE) if windows else contents.splitlines()
    for entry in observed:
        path = native_path(host, entry)
        if path in tools or path.is_relative_to(root):
            continue
        # strace retains the argv path, while the inventory records real paths.
        shell_alias = path == PurePosixPath("/bin/sh") and any(
            tool in tools for tool in (PurePosixPath("/usr/bin/dash"), PurePosixPath("/usr/bin/bash"))
        )
        linker_alias = path.name.endswith("-ld") and path.with_name(path.name + ".bfd") in tools
        require(not windows and (shell_alias or linker_alias), f"replay executed {path.name} outside recorded tools")


def check_observed_build_tools(offline, host, cmake, tools):
    path = lambda value: native_path(host, value)
    _, install = command_lines(offline, "install")
    require(path(install[0]) == cmake, "offline installer CMake differs from replay")
    configurations = {}
    for line in (offline / "install.stdout").read_text(encoding="utf-8", errors="replace").splitlines():
        if not line.startswith("-- ") or ";-DCMAKE_C_COMPILER:FILEPATH=" not in line:
            continue
        argv = line[3:].split(";")
        stage = argv[argv.index("-B") + 1]
        require(stage not in configurations and path(argv[0]) == cmake, "unexpected native configuration command")
        compiler, ninja = [
            [path(argument.removeprefix(flag)) for argument in argv if argument.startswith(flag)]
            for flag in ("-DCMAKE_C_COMPILER:FILEPATH=", "-DCMAKE_MAKE_PROGRAM:FILEPATH=")
        ]
        require(len(compiler) == len(ninja) == 1 and compiler[0] in tools and ninja[0] in tools
                and ninja[0].name.lower() in {"ninja", "ninja.exe"}, f"{stage}: configured tools differ from native inventory")
        configurations[stage] = (compiler[0], ninja[0])
    require(set(configurations) == {"stage0", "stage1", "stage2"} and len(set(configurations.values())) == 1,
            "native toolchain bindings must agree across all three stages")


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
