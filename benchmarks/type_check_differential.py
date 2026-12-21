#!/usr/bin/env python3
"""Compare the development checker with the pinned Rust CLI and language server."""

import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import queue
import re
import shutil
import subprocess
import threading
import time


ROOT = Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "benchmarks" / "fixtures" / "type-check"
PREREQUISITES = ROOT / "tests" / "fixtures" / "compiler-prerequisites" / "reject"


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def fingerprint(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


class Run:
    def __init__(self, arguments):
        self.seed = arguments.seed.resolve(strict=True)
        self.lsp = arguments.lsp.resolve(strict=True)
        self.driver = arguments.driver.resolve(strict=True)
        self.compiler = arguments.compiler.resolve(strict=True)
        self.out = arguments.out.resolve()
        self.out.mkdir(parents=True)
        self.logs = self.out / "commands"
        self.logs.mkdir()
        self.commands = 0

    def command(self, label, binary, *args, cwd=None, status=0, env=None):
        argv = [str(binary), *map(str, args)]
        result = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, timeout=180)
        log = self.logs / label
        log.with_suffix(".stdout").write_bytes(result.stdout)
        log.with_suffix(".stderr").write_bytes(result.stderr)
        log.with_suffix(".json").write_text(
            json.dumps({"argv": argv, "cwd": str(cwd), "status": result.returncode,
                        "empty_path": env is not None and not env["PATH"]}, indent=2) + "\n",
            encoding="utf-8",
        )
        self.commands += 1
        require(result.returncode == status, f"{label}: expected exit {status}, see {log}.stderr")
        return result.stdout if status == 0 else result.stderr


class HoverSession:
    def __init__(self, binary, file, log):
        self.binary = binary
        self.file = file
        self.log = log
        self.messages = queue.Queue()
        self.transcript = []
        self.sequence = 0

    def __enter__(self):
        self.stderr = self.log.with_suffix(".stderr").open("wb")
        self.process = subprocess.Popen(
            [self.binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.stderr,
        )
        self.reader = threading.Thread(target=self.read, daemon=True)
        self.reader.start()
        return self

    def __exit__(self, *_):
        if self.process.poll() is None:
            self.process.kill()
        self.process.wait(timeout=15)
        self.reader.join(timeout=15)
        self.process.stdin.close()
        self.process.stdout.close()
        self.stderr.close()
        self.log.with_suffix(".json").write_text(json.dumps(self.transcript, indent=2) + "\n", encoding="utf-8")

    def read(self):
        while header := self.process.stdout.readline():
            fields = {}
            while header.strip():
                key, value = header.split(b":", 1)
                fields[key.lower()] = value.strip()
                header = self.process.stdout.readline()
            packet = self.process.stdout.read(int(fields[b"content-length"]))
            self.messages.put(json.loads(packet))
        self.messages.put(None)

    def send(self, method, params=None, request=False):
        message = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            message["params"] = params
        if request:
            self.sequence += 1
            message["id"] = self.sequence
        payload = json.dumps(message).encode()
        self.transcript.append({"sent": message})
        self.process.stdin.write(f"Content-Length: {len(payload)}\r\n\r\n".encode() + payload)
        self.process.stdin.flush()
        if request:
            reply = self.wait(lambda message: message.get("id") == self.sequence)
            require("error" not in reply, f"{method}: {reply}")
            return reply["result"]
        return None

    def wait(self, predicate):
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            message = self.messages.get(timeout=max(0, deadline - time.monotonic()))
            require(message is not None, "Rust language server closed its output")
            self.transcript.append({"received": message})
            if predicate(message):
                return message
        raise TimeoutError("Rust language server did not report the requested result")

    def open(self, text):
        uri = self.file.as_uri()
        self.send("initialize", {"rootUri": self.file.parent.as_uri(), "capabilities": {}}, request=True)
        self.send("initialized", {})
        self.send("textDocument/didOpen",
                  {"textDocument": {"uri": uri, "languageId": "zeo", "version": 1, "text": text}})
        message = self.wait(lambda report: report.get("method") == "textDocument/publishDiagnostics"
                            and report["params"]["uri"] == uri and report["params"].get("version") == 1)
        require(not message["params"]["diagnostics"], "Seed LSP rejected the accepted source")

    def hover(self, content, offset):
        prefix = content[:offset].decode()
        line = prefix.count("\n")
        column = len(prefix.rsplit("\n", 1)[-1].encode("utf-16-le")) // 2
        hover = self.send("textDocument/hover",
                          {"textDocument": {"uri": self.file.as_uri()}, "position": {"line": line, "character": column}},
                          request=True)
        require(hover is not None, f"missing hover at byte {offset}")
        return hover["contents"]["value"].replace("::", "")

    def close(self):
        self.send("shutdown", request=True)
        self.send("exit")
        require(self.process.wait(timeout=10) == 0, "Rust language server failed to shut down")


def offset_at(content, span):
    return sum(map(len, content.splitlines(keepends=True)[:span["line"] - 1])) + span["column"] - 1


def records(output):
    declarations = Counter()
    types = []
    for line in output.decode().splitlines():
        tag, *fields = line.split("\t")
        if tag in {"checked", "unsupported", "discovered", "shadowed"}:
            kind, offset = fields
            declarations[tag, kind, int(offset)] += 1
        else:
            offset, name, target, ty = fields
            types.append((tag, int(offset), name, int(target), ty))
    return declarations, types


def selected_calls(content, graph, rows, bound_calls=()):
    expected = Counter((offset_at(content, call["span"]), call["target"]["name"],
                        offset_at(content, call["target"]["span"]))
                       for call in graph["calls"] if call["target"] is not None)
    signatures = [(site, name, target, ty) for tag, site, name, target, ty in rows if tag == "signature"]
    observed = Counter((site, name, target) for site, name, target, _ in signatures)
    calls = Counter((site, name, target, ty) for tag, site, name, target, ty in rows if tag == "call")
    required_calls = Counter((site, name, target, signature.rsplit(" -> ", 1)[1])
                             for site, name, target, signature in signatures)
    for key, count in required_calls.items():
        require(calls[key] == count, f"call and signature differ at {key}: {calls[key]} call rows, {count} signatures")
    adapted = observed.copy()
    for site, name, contract, implementation, signature in bound_calls:
        require(observed[site, name, contract] == 1 and expected[site, name, implementation] == 1,
                f"bound call at {site}: expected contract {contract} and implementation {implementation}")
        require(("signature", site, name, contract, signature) in rows,
                f"bound call at {site}: expected {signature}")
        del adapted[site, name, contract]
        adapted[site, name, implementation] += 1
    require(expected and adapted == expected, f"selected calls differ: Rust {expected}, Zeo {observed}")
    return expected


def accepted_witness(declarations, rows):
    expected_declarations, expected_rows = records((FIXTURES / "accepted-types.tsv").read_bytes())
    lost = expected_declarations - declarations
    unexpected = declarations - expected_declarations
    require(not lost and not unexpected,
            f"accepted fixture has incorrect declaration coverage: missing {lost}, unexpected {unexpected}")
    lost_rows = Counter(expected_rows) - Counter(rows)
    unexpected_rows = Counter(rows) - Counter(expected_rows)
    require(not lost_rows and not unexpected_rows,
            f"accepted fixture has incorrect typed rows: missing {lost_rows}, unexpected {unexpected_rows}")


def accepted(run):
    folder = run.out / "accepted"
    folder.mkdir()
    file = folder / "accepted.zeo"
    shutil.copyfile(FIXTURES / file.name, file)
    content = file.read_bytes()
    graph = json.loads(run.command("accepted-seed", run.seed, "check", file.name, "--emit-graph=json",
                                   cwd=folder))["targets"][0]
    standalone = folder / run.driver.name
    shutil.copy2(run.driver, standalone)
    run.command("accepted-check", standalone, "check", file.name, cwd=folder, env={**os.environ, "PATH": ""})
    declarations, rows = records(run.command("accepted-types", run.driver, "types", file.name, cwd=folder))
    accepted_witness(declarations, rows)

    selected = selected_calls(content, graph, rows)

    local_count = 0
    signature_count = 0
    with HoverSession(run.lsp, file, run.logs / "accepted-lsp") as lsp:
        lsp.open(content.decode())
        for tag, site, name, target, ty in rows:
            if tag == "local":
                hover = lsp.hover(content, site)
                observed = hover.split(": ", 1)[-1]
                if hover.startswith("boxed: "):
                    # The seed hover omits nominal arguments. The separate
                    # boxed_value hover witnesses the specialized field type.
                    require(ty == "Box<u8>" and observed == "Box", f"specialized box differs: {hover!r} vs {ty!r}")
                else:
                    require(observed == ty, f"local type at byte {site}: {hover!r} vs {ty!r}")
                local_count += 1
            if tag == "signature":
                # The seed reports the specialized signature on the declaration.
                hover = lsp.hover(content, target)
                require(hover.startswith(f"fn {name}("), f"missing signature for {name}: {hover}")
                formals, returns = hover[len(f"fn {name}("):].rsplit(") -> ", 1)
                args = ", ".join(arg.split(": ", 1)[1] for arg in formals.split(", ") if arg)
                require(f"fn({args}) -> {returns}" == ty, f"signature differs for {name}: {hover} vs {ty}")
                signature_count += 1
        lsp.close()
    executable = folder / "accepted.exe"
    run.command("accepted-native-build", run.seed, "build", file.name, "--profile", "iteration",
                "--runtime-checks", "on", "--linker", "system", "-o", executable.name, cwd=folder)
    run.command("accepted-native-run", executable, cwd=folder, status=42)
    return {"inferred_types": local_count, "signatures": signature_count, "selected_calls": sum(selected.values())}


def conversion(run):
    folder = run.out / "conversion"
    module = folder / "src" / "app"
    module.mkdir(parents=True)
    source = module / "conversion.zeo"
    shutil.copyfile(FIXTURES / source.name, source)
    shutil.copyfile(run.compiler / "package.lock", folder / "package.lock")
    (folder / "package.toml").write_text(
        """manifest-version = 1

[package]
name = "zeo-compiler"
version = "0.1.0"
source-root = "src"

[dependencies]
core = { registry = "zeo", package = "zeo-core", version = "0.2.7" }
std = { registry = "zeo", package = "zeo-std", version = "0.2.11" }

[targets.app]
kind = "executable"
root-module = "app"
""", encoding="utf-8")
    run.command("conversion-seed", run.seed, "check", "package.toml", "--locked", "--package-cache",
                run.compiler / ".zeo-packages", cwd=folder)
    _, rows = records(run.command("conversion-zeo", run.driver, "types", source, cwd=folder))
    converted = [ty for tag, _, name, _, ty in rows if tag == "call" and name == "core.num.assert_exact"]
    require(converted == ["i32"], f"integer conversion did not have the destination type: {converted}")
    cases = json.loads((FIXTURES / "conversions.json").read_text(encoding="utf-8"))
    for name, case in cases.items():
        source.write_bytes(case["source"].encode())
        status = int(not case["accepted"])
        reference = run.command(f"{name}-seed", run.seed, "check", "package.toml", "--locked",
                                "--package-cache", run.compiler / ".zeo-packages", "--diagnostic-format=json",
                                cwd=folder, status=status)
        candidate = run.command(f"{name}-types", run.driver, "types", source.relative_to(folder),
                                "--partial", "--diagnostic-format=json", cwd=folder, status=status)
        if status:
            expected = diagnostics(reference, folder)
            require(expected and expected == diagnostics(candidate, folder),
                    f"{name}: conversion diagnostic differs")
        else:
            inventory, rows = records(candidate)
            require(not any(key[0] == "unsupported" for key in inventory),
                    f"{name}: accepted conversion contains unchecked declarations")
            require([ty for tag, _, name, _, ty in rows if tag == "call" and name == "core.num.assert_exact"] == [case.get("type", "u64")],
                    f"{name}: literal did not have the destination type")
    return {"destination_type": len(converted), "locked_controls": len(cases)}


def rejection(run):
    cases = {
        "ambiguous": FIXTURES / "ambiguous.zeo",
        "implicit-specialization": FIXTURES / "implicit-specialization.zeo",
        "duplicate-function": FIXTURES / "duplicate-function.zeo",
        "guarded": FIXTURES / "guarded.zeo",
        "recursive-reference": FIXTURES / "recursive-reference.zeo",
        "recursive-value": PREREQUISITES / "recursive_value.zeo",
        "incomplete-match": PREREQUISITES / "incomplete_match.zeo",
        "width": PREREQUISITES / "integer_width.zeo",
        "local-width": FIXTURES / "local-width.zeo",
        "return-type": ROOT / "tests" / "fixtures" / "incorrect_type.zeo",
    }
    folder = run.out / "reject"
    folder.mkdir()
    for name, source in cases.items():
        file = folder / f"{name}.zeo"
        shutil.copyfile(source, file)
        seed = diagnostics(run.command(f"{name}-seed", run.seed, "check", file.name,
                                       "--diagnostic-format=json", cwd=folder, status=1))
        candidate = diagnostics(run.command(f"{name}-zeo", run.driver, "check", file.name,
                                            "--diagnostic-format=json", cwd=folder, status=1))
        require(seed and seed == candidate, f"{name}: Rust reported {seed}, Zeo reported {candidate}")
    return len(cases)


def diagnostics(output, root=None):
    prefix = root.resolve().as_posix().rstrip("/") + "/" if root is not None else None
    items = [item for line in output.decode().splitlines() for item in json.loads(line)["diagnostics"]]
    for item in items:
        for place in [item["primary"], *item.get("related", []), *item.get("suggestions", [])]:
            if place:
                path = place["path"].replace("\\", "/").removeprefix("//?/")
                if prefix is not None:
                    path_key = path.casefold() if os.name == "nt" else path
                    prefix_key = prefix.casefold() if os.name == "nt" else prefix
                    if path_key.startswith(prefix_key):
                        path = path[len(prefix):]
                place["path"] = path
    return items


def controls(run, suite="controls"):
    fixture = json.loads((FIXTURES / f"{suite}.json").read_text(encoding="utf-8"))
    folder = run.out / suite
    folder.mkdir()
    counts = Counter()
    for name, case in fixture.items():
        file = folder / f"{name}.zeo"
        # Keep identical bytes and the same logical path for all three commands.
        file.write_bytes(case["source"].encode())
        status = 0 if case["accepted"] else 1
        result = run.command(f"{suite}-{name}-seed", run.seed, "check", file.name, "--diagnostic-format=json",
                             cwd=folder, status=status)
        deferred = case.get("deferred")
        if case.get("ownership_only"):
            require([item["code"] for item in diagnostics(result)] == ["E0302"],
                    f"{name}: expected the seed's ownership diagnostic")
            expected = diagnostics(result, folder)
            checked = run.command(f"{suite}-{name}-ownership", run.driver, "check", file.name,
                                  "--diagnostic-format=json", cwd=folder, status=1)
            require(diagnostics(checked, folder) == expected, f"{name}: ownership diagnostics differ")
            counts["ownership_rejected"] += 1
        elif deferred:
            errors = diagnostics(run.command(f"{suite}-{name}-zeo", run.driver, "check", file.name,
                                              "--diagnostic-format=json", cwd=folder, status=1))
            require(len(errors) == 1 and errors[0]["code"] == "EDEV", f"{name}: expected unsupported")
            inventory, _ = records(run.command(f"{suite}-{name}-inventory", run.driver, "types", file.name,
                                               "--partial", "--diagnostic-format=json", cwd=folder))
            spans = {offset for how, kind, offset in inventory if how == "unsupported" and kind == "Function"}
            for symbol in deferred:
                locations = [offset for offset in spans if case["source"].encode()[offset:].startswith(tuple(
                    form.encode() for form in (f"fn {symbol}(", f"extern C fn {symbol}(", f"export C fn {symbol}(")))]
                require(len(locations) == 1, f"{name}: deferred foreign declaration or dependent use {symbol} missing")
            counts["deferred_foreign"] += 1
        elif unsupported := case.get("unsupported_declarations"):
            error = diagnostics(run.command(f"{suite}-{name}-check", run.driver, "check", file.name,
                                            "--diagnostic-format=json", cwd=folder, status=1))
            require([item["code"] for item in error] == ["EDEV"], f"{name}: expected unsupported")
            inventory, _ = records(run.command(f"{suite}-{name}-inventory", run.driver, "types", file.name,
                                               "--partial", "--diagnostic-format=json", cwd=folder))
            expected = Counter({("unsupported", kind, case["source"].encode().index(anchor.encode())): 1
                                for kind, anchor in unsupported.items()})
            actual = Counter({key: count for key, count in inventory.items() if key[0] == "unsupported"})
            require(expected == actual, f"{name}: deferred declarations differ: {actual}")
            category = "deferred_implementation" if "Implementation" in unsupported else "deferred_type"
            counts[category] += 1
        elif status == 1:
            seed = diagnostics(result)
            semantic = case.get("semantic_diagnostic")
            if suite in {"round19-controls", "round20-controls", "round21-controls", "round22-controls", "round23-controls",
                         "round24-controls", "round25-controls", "round26-controls", "round27-controls"}:
                require(semantic, f"{name}: a semantic rejection needs an explicit diagnostic witness")
            if semantic:
                run.command(f"{suite}-{name}-parse", run.driver, "parse", file.name, cwd=folder)
                require(len(seed) == semantic["count"],
                        f"{name}: expected {semantic['count']} semantic diagnostics, got {len(seed)}")
                first = {key: seed[0][key] for key in ("code", "message")}
                expected = {key: semantic[key] for key in first}
                require(first == expected, f"{name}: expected semantic diagnostic {expected}, got {first}")
                counts["semantic_rejections"] += 1
            if duplicate := case.get("duplicate_bound"):
                methods = duplicate["methods"]
                contracts = duplicate.get("interfaces", [duplicate.get("interface")] * len(methods))
                require(len(seed) == len(methods), f"{name}: unexpected duplicate-bound count")
                for item, method, contract in zip(seed, methods, contracts, strict=True):
                    if method is None:
                        continue
                    generated = (r"duplicate function '\$require_bound_(?:record|enum|template|impl)_[^']+_"
                                 + re.escape(method) + r"'; each scope permits one declaration with this name")
                    require(item["code"] == "E0202" and re.fullmatch(generated, item["message"]),
                            f"{name}: unexpected generated method diagnostic {item}")
                    item["message"] = f"duplicate method '{method}' from repeated interface bound '{contract}'"
                counts["duplicate_bound_spelling"] += 1
            if parameter := case.get("abstract_type_spelling"):
                # The seed materializes bound parameters as opaque nominal types.
                opaque = r"/" + re.escape(file.name) + r"::\$opaque_[0-9a-f]{64}"
                replacements = 0
                for item in seed:
                    item["message"], count = re.subn(opaque, parameter, item["message"])
                    replacements += count
                require(replacements == case.get("abstract_type_occurrences", 1),
                        f"{name}: unexpected number of opaque parameter spellings")
                counts["abstract_type_spelling"] += 1
            for command, option in (("check", []), ("types", ["--partial"])):
                expected = seed
                if command == "types" and (case.get("inventory_accepts") or case.get("inventory_empty")):
                    inventory, _ = records(run.command(f"{suite}-{name}-inventory", run.driver, command, file.name,
                                                       *option, cwd=folder))
                    if case.get("inventory_empty"):
                        require(not inventory, f"{name}: unexpected declarations in empty source")
                    else:
                        require(any(how == "checked" and kind == "Function" for how, kind, _ in inventory),
                                f"{name}: inventory should check the library function")
                    continue
                if command == "types" and case.get("inventory_with_entry"):
                    # The seed's loose-file check requires an entry point. Append one
                    # after the library declaration to expose its type error at the same location.
                    library_oracle = folder / "library-oracle" / file.name
                    library_oracle.parent.mkdir(exist_ok=True)
                    library_oracle.write_bytes(file.read_bytes() + b"\nfn main() -> i32 { return 0; }\n")
                    expected = diagnostics(run.command(f"{suite}-{name}-with-entry-seed", run.seed, "check",
                                                       library_oracle.name, "--diagnostic-format=json",
                                                       cwd=library_oracle.parent, status=1), library_oracle.parent)
                candidate = diagnostics(run.command(f"{suite}-{name}-{command}", run.driver, command, file.name,
                                                    *option, "--diagnostic-format=json", cwd=folder, status=1))
                require(candidate == expected,
                        f"{name} {command}: Rust reported {expected}, Zeo reported {candidate}")
            counts["rejected"] += 1
        else:
            run.command(f"{suite}-{name}-zeo", run.driver, "check", file.name, cwd=folder)
            if suite in {"round3-controls", "round4-controls", "round5-controls", "round6-controls", "round7-controls",
                         "round8-controls", "round9-controls", "round10-controls", "round11-controls",
                         "round12-controls", "round13-controls", "round14-controls", "round15-controls",
                         "round16-controls", "round17-controls", "round18-controls", "round19-controls",
                         "round20-controls", "round21-controls", "round22-controls", "round23-controls", "round24-controls",
                         "round25-controls", "round26-controls", "round27-controls", "slice-diagnostics"}:
                inventory, rows = records(run.command(f"{suite}-{name}-inventory", run.driver, "types", file.name,
                                                      "--partial", "--diagnostic-format=json", cwd=folder))
                require(all(key[0] != "unsupported" for key in inventory),
                        f"{name}: accepted source should be fully checked")
                shadowed = Counter({(kind, offset): count for (how, kind, offset), count in inventory.items()
                                    if how == "shadowed"})
                expected_shadowed = Counter((kind, file.read_bytes().index(anchor.encode()))
                                            for kind, anchor in case.get("shadowed_declarations", ()))
                require(shadowed == expected_shadowed,
                        f"{name}: shadowed declarations differ: {shadowed} versus {expected_shadowed}")
                method = case.get("selected_method")
                bound_calls = case.get("bound_calls", ())
                concrete_signatures = case.get("concrete_signatures")
                builtin_calls = case.get("builtin_calls", ())
                if method or bound_calls or concrete_signatures is not None or builtin_calls:
                    graph = json.loads(run.command(f"{suite}-{name}-graph", run.seed, "check", file.name,
                                                   "--emit-graph=json", cwd=folder))["targets"][0]
                if builtin_calls:
                    content = file.read_bytes()
                    unresolved = {(offset_at(content, call["span"]), call["callee"])
                                  for call in graph["calls"] if call["target"] is None}
                    observed = [row for row in rows if row[0] == "builtin_signature"]
                    expected = []
                    for site, callee, method_offset, signature in builtin_calls:
                        require((site, callee) in unresolved, f"{name}: missing abstract seed call {callee} at {site}")
                        expected.append(("builtin_signature", site, callee.rsplit(".", 1)[1], method_offset, signature))
                    require(observed == expected, f"{name}: built-in signatures differ: {observed}")
                    counts["builtin_calls"] += len(expected)
                if method or bound_calls or concrete_signatures is not None:
                    selected = selected_calls(file.read_bytes(), graph, rows, bound_calls)
                    if method:
                        require([key[1] for key in selected.elements()] == [method],
                                f"{name}: expected a single selected {method} call")
                    if signature := case.get("selected_signature"):
                        observed = [ty for tag, _, label, _, ty in rows if tag == "signature" and label == method]
                        require(observed == [signature], f"{name}: expected {signature}, found {observed}")
                    counts["selected_methods"] += sum(selected.values())
                    if concrete_signatures is not None:
                        offsets = {call[0] for call in bound_calls}
                        concrete = [ty for tag, site, _, _, ty in rows if tag == "signature" and site not in offsets]
                        require(concrete == concrete_signatures,
                                f"{name}: concrete signatures differ: {concrete}")
            if (exit_code := case.get("native_exit")) is not None:
                output = file.with_suffix(".exe")
                run.command(f"{suite}-{name}-native-build", run.seed, "build", file.name, "--profile", "iteration",
                            "--runtime-checks", "on", "--linker", "system", "-o", output.name, cwd=folder)
                run.command(f"{suite}-{name}-native-run", output, cwd=folder, status=exit_code)
            counts["accepted"] += 1
    return dict(counts)


def compiler_field_controls(compiler):
    # Project the compiler's direct field moves onto local resource types.
    # Imported vector and buffer resolution belongs to package-wide checking.
    releases = {
        "source/source.zeo": ("release", "buffer"),
        "resolver/modules.zeo": ("release_modules", "state"),
        "resolver/packages.zeo": ("release_packages", "graph"),
        "parser/tree.zeo": ("release", "tree"),
        "checker/comptime_settings.zeo": ("release_inputs", "inputs"),
        "checker/model.zeo": ("release", "state"),
        "checker/flow.zeo": ("release_flow", "flow"),
    }
    moves = {}
    cases = {}
    for file, (function, binding) in releases.items():
        source = (compiler / "src" / file).read_text(encoding="utf-8")
        start = source.index(f"fn {function}({binding}:")
        body = source[start:source.index("\n}", start)]
        fields = re.findall(rf"\bmove {binding}\.([a-z_][a-z_0-9]*)", body)
        require(fields and len(fields) == len(set(fields)), f"{file}: release projection changed")
        moves[file] = len(fields)
        declarations = "resource struct R(i32); resource struct Owner { " + ", ".join(
            f"{field}: R" for field in fields
        ) + " }"
        take = ", ".join(f"move {binding}.{field}" for field in fields)
        returned = "R" if len(fields) == 1 else "(" + ", ".join("R" for _ in fields) + ")"
        value = take if len(fields) == 1 else f"({take})"
        label = file.replace("/", "-").removesuffix(".zeo")
        cases[f"compiler-{label}-fields"] = {
            "source": f"{declarations} fn release({binding}: Owner) -> {returned} {{ return {value}; }}",
            "accepted": True,
        }
        if len(fields) > 1:
            duplicate = take.rsplit(", ", 1)[0] + ", " + take.split(", ", 1)[0]
            cases[f"compiler-{label}-duplicate"] = {
                "source": f"{declarations} fn release({binding}: Owner) -> {returned} {{ return ({duplicate}); }}",
                "accepted": False,
            }
    cursor = (compiler / "src/parser/cursor.zeo").read_text(encoding="utf-8")
    require(cursor.count("move parser.tree") == 2, "parser result cleanup sites changed")
    cases["compiler-parser-cursor-branch"] = {
        "source": ("use std; resource struct Tree(i32); resource struct Parser { tree: Tree } "
                   "fn release(tree: Tree) -> void { unsafe { std.ownership.assume_released(move tree); } } "
                   "fn finish(parser: Parser, ok: bool) -> Result<Tree, i32> { "
                   "if ok { return Result.Ok(move parser.tree); } "
                   "release(move parser.tree); return Result.Err(1); }"),
        "accepted": True,
        "package": True,
    }
    moves["parser/cursor.zeo"] = 2
    return cases, moves


def compiler_text_loop_controls(compiler):
    # Keep the compiler's initializer and assignment intact. Local declarations
    # stand in for package types that require dependency-closure checking.
    def project(file, initializer, assignment, prefix, suffix):
        source = (compiler / "src" / file).read_text(encoding="utf-8")
        start = source.index(initializer)
        following = source.index(assignment, start)
        require(not re.search(r"^fn ", source[start:following], re.MULTILINE),
                f"{file}: Text loop witness must come from one function")
        return {"source": f"{prefix} {initializer} {assignment} {suffix}", "accepted": True}

    checker = (
        "struct Tree(i32); struct Binding { name: usize } "
        "fn node_text<'a>(s: Text<'a>, tree: &Tree, index: usize) -> Text<'a> { return s; } "
        "fn name_node(s: Text, tree: &Tree, child: usize) -> usize { return child; } "
    )
    return {
        "compiler-import-spelling": project(
            "resolver/imports.zeo", "const part = spelling(path, token.span);", "last = part;",
            "struct Token { span: usize } fn spelling<'a>(s: Text<'a>, span: usize) -> Text<'a> { return s; } "
            "fn pick<'a>(path: Text<'a>, n: usize) -> Text<'a> { var last = \"\"; var i: usize = 0; "
            "while i < n { const token = Token { span: i };",
            "i += 1; } return last; }",
        ),
        "compiler-lock-identifier": project(
            "resolver/lock.zeo", 'const id = try lock_read(input, fields, field.instance, "id");', "previous = id;",
            "struct Fields(i32); struct Field { instance: usize } "
            "fn lock_read<'a>(input: Text<'a>, fields: &Fields, entry: usize, key: Text) -> Result<Text<'a>, i32> "
            "{ return Result.Ok(input); } fn pick<'a>(input: Text<'a>, fields: &Fields, n: usize) -> Result<Text<'a>, i32> "
            "{ var previous = \"\"; for i in 0..n { const field = Field { instance: i };",
            "} return Result.Ok(previous); }",
        ),
        "compiler-function-suggestion": project(
            "checker/check.zeo", "const name = node_text(s, tree, name_node(s, tree, child));", "chosen = name;",
            checker + "fn pick<'a>(s: Text<'a>, tree: &Tree, n: usize) -> Text<'a> "
            "{ var chosen = \"\"; var child: usize = 0; while child < n {",
            "child += 1; } return chosen; }",
        ),
        "compiler-local-suggestion": project(
            "checker/check.zeo", "const name = node_text(s, tree, binding.name);", "chosen = name;",
            checker + "fn pick<'a>(s: Text<'a>, tree: &Tree, n: usize) -> Text<'a> "
            "{ var chosen = \"\"; for i in 0..n { const binding = Binding { name: i };",
            "} return chosen; }",
        ),
    }


def ownership_controls(run):
    cases = json.loads((FIXTURES / "ownership-controls.json").read_text(encoding="utf-8"))
    compiler_cases, moves = compiler_field_controls(run.compiler)
    require(not cases.keys() & compiler_cases.keys(), "duplicate ownership fixture name")
    cases.update(compiler_cases)
    text_loops = compiler_text_loop_controls(run.compiler)
    require(not cases.keys() & text_loops.keys(), "duplicate compiler Text loop fixture name")
    cases.update(text_loops)
    fixtures = FIXTURES / "ownership"
    folder = run.out / "ownership-controls"
    folder.mkdir()
    package = folder / "package"
    module = package / "src" / "driver" / "main.zeo"
    module.parent.mkdir(parents=True)
    for name in ("package.toml", "package.lock"):
        shutil.copyfile(run.compiler / name, package / name)
    shutil.copytree(run.compiler / "src" / "native", package / "src" / "native")
    counts = Counter()
    for name, case in cases.items():
        if fixture := case.get("fixture"):
            content = (FIXTURES / fixture).read_bytes()
        else:
            content = case["source"].encode() + b"\nfn main() -> i32 { return 0; }\n"
        (folder / f"{name}.zeo").write_bytes(content)
        if case.get("package"):
            module.write_bytes(content)
            cwd = package
            file = module.relative_to(package)
            seed_args = ("package.toml", "--target", "zeo-dev", "--locked",
                         "--package-cache", run.compiler / ".zeo-packages")
        else:
            cwd = folder
            file = f"{name}.zeo"
            seed_args = (file,)
        status = 0 if case["accepted"] else 1
        seed = run.command(f"ownership-{name}-seed", run.seed, "check", *seed_args,
                           "--diagnostic-format=json", cwd=cwd, status=status)
        if deferred := case.get("deferred"):
            blocked = run.command(f"ownership-{name}-check", run.driver, "check", file,
                                  "--diagnostic-format=json", cwd=cwd, status=1)
            require([error["code"] for error in diagnostics(blocked, cwd)] == ["EDEV"],
                    f"{name}: expected a deferred flow check")
            typed = run.command(f"ownership-{name}-types", run.driver, "types", file, "--partial",
                                "--diagnostic-format=json", cwd=cwd)
            inventory, _ = records(typed)
            start = content.index(f"fn {deferred}".encode())
            require(inventory["unsupported", "Function", start] == 1,
                    f"{name}: flow deferral marked the function as checked")
            counts["deferred"] += 1
            continue
        checked = run.command(f"ownership-{name}-check", run.driver, "check", file,
                              "--diagnostic-format=json", cwd=cwd, status=status)
        typed = run.command(f"ownership-{name}-types", run.driver, "types", file, "--partial",
                            "--diagnostic-format=json", cwd=cwd, status=status)
        if status:
            expected = diagnostics(seed, cwd)
            require([error["code"] for error in expected] == ["E0302"], f"{name}: expected one semantic rejection")
            require(diagnostics(checked, cwd) == diagnostics(typed, cwd) == expected,
                    f"{name}: ownership diagnostic differs")
            counts["rejected"] += 1
        else:
            inventory, _ = records(typed)
            checked_bodies = sum(count for (how, kind, _), count in inventory.items()
                                 if how == "checked" and kind in {"Function", "Implementation"})
            require(checked_bodies >= 2 and not any(how == "unsupported" for how, _, _ in inventory),
                    f"{name}: successful source must be fully checked")
            counts["accepted"] += 1

    for name, expected in (("cleanup_order", 0), ("cleanup_trap", None)):
        file = folder / f"{name}.zeo"
        shutil.copyfile(fixtures / file.name, file)
        run.command(f"ownership-{name}-check", run.driver, "check", file.name, cwd=folder)
        executable = file.with_suffix(".exe")
        run.command(f"ownership-{name}-native-build", run.seed, "build", file.name, "--profile", "iteration",
                    "--runtime-checks", "on", "--linker", "system", "-o", executable.name, cwd=folder)
        if expected is not None:
            run.command(f"ownership-{name}-native-run", executable, cwd=folder, status=expected)
        else:
            # Abort status differs across hosts. Runtime output identifies the
            # trap that happened in the main body or in the deferred body.
            argv = [str(executable)]
            result = subprocess.run(argv, cwd=folder, capture_output=True, timeout=30)
            log = run.logs / f"ownership-{name}-native-run"
            log.with_suffix(".stdout").write_bytes(result.stdout)
            log.with_suffix(".stderr").write_bytes(result.stderr)
            log.with_suffix(".json").write_text(json.dumps({"argv": argv, "status": result.returncode}) + "\n")
            run.commands += 1
            require(result.returncode != 0 and b"division by zero" in result.stderr
                    and b"out of bounds" not in result.stderr, f"{name}: wrong trap, see {log}.stderr")
        counts["native_seed_runs"] += 1
    fixture = fixtures / "cleanup_order.zeo"
    original = fixture.read_bytes()
    publication = b"*trace = order;"
    require(original.count(publication) == 1, "cleanup trace mutation anchor changed")
    negative = folder / "cleanup_order_without_trace.zeo"
    negative.write_bytes(original.replace(publication, b"_ = *trace;"))
    executable = negative.with_suffix(".exe")
    run.command("ownership-cleanup-order-negative-check", run.driver, "check", negative.name, cwd=folder)
    run.command("ownership-cleanup-order-negative-build", run.seed, "build", negative.name,
                "--profile", "iteration", "--runtime-checks", "on", "--linker", "system",
                "-o", executable.name, cwd=folder)
    run.command("ownership-cleanup-order-negative-run", executable, cwd=folder, status=6)
    counts["native_seed_negative_controls"] += 1
    return {**counts, "compiler_field_move_sites": moves, "compiler_text_loop_sites": len(text_loops)}


def compiler_mutations(run):
    package = run.out / "compiler-mutations"
    shutil.copytree(run.compiler / "src", package / "src")
    for name in ("package.toml", "package.lock"):
        shutil.copyfile(run.compiler / name, package / name)
    commands = {
        "argument-message": (
            "driver/main.zeo", b"fn argument_message(",
            b'ArgumentError.Read => "could not read argument as UTF-8 within the argument size limit",',
            b'ArgumentError.Read => { "could not read argument as UTF-8 within the argument size limit" },',
            b"ArgumentError.Read => false,",
            b"ArgumentError.Read => { false },",
        ),
        "exit-status": (
            "driver/main.zeo", b"impl Exit {", b"Exit.Success => 0,",
            b"Exit.Success => { 0 },", b"Exit.Success => false,", b"Exit.Success => { false },",
        ),
        "diagnostic-on-path": (
            "diagnostic/render.zeo", b"pub fn on_path<", b'code: "E9000"',
            b'code: ("E9000")', b"code: false", b"code: (false)",
        ),
        "resolver-fragment": (
            "resolver/storage.zeo", b"fn fragment", b'Result.Err(_) => "",',
            b'Result.Err(_) => { "" },', b"Result.Err(_) => false,", b"Result.Err(_) => { false },",
        ),
        "checker-resolution-storage": (
            "checker/types.zeo", b"fn resolves_storage(",
            b"return resolution == Resolution.Checked || resolution == Resolution.Abstract;",
            b"return (resolution == Resolution.Checked) || (resolution == Resolution.Abstract);",
            b"return 1;",
            b"return if resolution == Resolution.Checked { true } else { 1 };",
        ),
        "checker-decimal-digit": (
            "checker/floats.zeo", b"fn decimal_digit(",
            b"return byte >= b'0' && byte <= b'9';",
            b"return (byte >= b'0') && (byte <= b'9');",
            b"return byte;",
            b"return if byte >= 48 { false } else { byte };",
        ),
        "resolver-length": (
            "resolver/storage.zeo", b"fn length(",
            b"return core.mem.len(core.text.bytes(text));",
            b"return (core.mem.len(core.text.bytes(text)));",
            b"return false;",
            b"return if true { core.mem.len(core.text.bytes(text)) } else { false };",
        ),
    }
    tested = {}
    for name, (relative, declaration, original, good, direct, blocked) in commands.items():
        file = package / "src" / relative
        content = file.read_bytes()
        start = content.index(declaration)
        next_function = content.find(b"\nfn ", start + len(declaration))
        end = len(content) if next_function == -1 else next_function
        scope = content[start:end]
        require(scope.count(original) == 1, f"{name}: compiler mutation anchor changed")
        def replace(before, after):
            return content[:start] + scope.replace(before, after) + content[end:]
        kind = "Implementation" if declaration.startswith(b"impl ") else "Function"
        variants = [
            ("original", content, None),
            ("good", replace(original, good), None),
            ("direct", replace(original, direct), "E0301"),
            ("block", replace(original, blocked), "E0301"),
        ]
        if name == "resolver-length":
            variants.extend([
                ("array", replace(original, b"return core.mem.len([true, false]);"), "E0302"),
                ("byte-array", replace(original, b"return core.mem.len([b'a', b'b']);"), "E0302"),
                ("invalid-source", replace(original, b"return core.mem.len(true);"), "E0302"),
                ("arity", replace(original, b"return core.mem.len(core.text.bytes(text), 42);"), "E0302"),
                ("slice", replace(original, b"return core.mem.len(core.mem.subslice(core.text.bytes(text), 0, 0));"), None),
            ])
        if name == "argument-message":
            offset = b'ArgumentError.Offset => "expected a nonnegative decimal byte offset",'
            require(scope.count(offset) == 1, "argument-message coverage anchor changed")
            fallback = b' _ => "other",'
            variants.extend([
                ("empty", replace(original, b"ArgumentError.Read => {},"), "E0301"),
                ("exiting-tail", replace(original, b'ArgumentError.Read => { return "read"; false },'), None),
                ("exiting-tail-width", replace(original, b'ArgumentError.Read => { const n: u8 = match 0 { 0 => 1, _ => { return "read"; 256 }, }; "read" },'), "E0302"),
                ("if-void", replace(original, b'ArgumentError.Read => { const a = if true {} else {}; "read" },'), "E0302"),
                ("if-never-void", replace(original, b'ArgumentError.Read => { const a: void = if true {return "read";} else {return "read";}; "read" },'), "E0302"),
                ("if-never-typed", replace(original, b'ArgumentError.Read => { const a: i32 = if true {return "read";} else {return "read";}; "read" },'), None),
                ("if-void-grouped", replace(original, b'ArgumentError.Read => { const a: i32 = (if true {} else {}); "read" },'), "E0302"),
                ("if-hole", replace(original, b'ArgumentError.Read => { const a = if true { 1 } else {}; "read" },'), "E0301"),
                ("if-agrees", replace(original, b'ArgumentError.Read => { const a = if true { 1 } else { 2 }; "read" },'), None),
                ("exhausted", replace(offset, offset + fallback), "E0302"),
                ("guarded-fallback", replace(offset, offset.replace(b"=>", b"if false =>") + fallback), None),
            ])
        counts = Counter()
        for phase, candidate_source, code in variants:
            file.write_bytes(candidate_source)
            # Retain the exact bytes alongside the command receipts.
            (run.logs / f"mutation-{name}-{phase}.zeo").write_bytes(candidate_source)
            status = int(code is not None)
            oracle = run.command(f"mutation-{name}-{phase}-seed", run.seed, "check", "package.toml",
                                 "--target", "zeo-dev", "--locked", "--package-cache", run.compiler / ".zeo-packages",
                                 "--diagnostic-format=json", cwd=package, status=status)
            candidate = run.command(f"mutation-{name}-{phase}-zeo", run.driver, "types",
                                    file.relative_to(package), "--partial", "--diagnostic-format=json",
                                    cwd=package, status=status)
            if status:
                reference = diagnostics(oracle, package)
                observed = diagnostics(candidate, package)
                require(reference == observed and [item["code"] for item in reference] == [code],
                        f"{name} {phase}: Rust reported {reference}, Zeo reported {observed}")
                counts["rejected"] += 1
            else:
                classified, _ = records(candidate)
                require(classified["checked", kind, start] == 1, f"{name} {phase}: compiler declaration was not checked")
                counts["accepted"] += 1
        file.write_bytes(content)
        tested[name] = {"file": relative, "declaration_start": start, **counts}
    return tested


def mutable_slice_bootstrap(run):
    package = run.out / "mutable-slice-bootstrap"
    driver_module = package / "src" / "driver" / "main.zeo"
    driver_module.parent.mkdir(parents=True)
    for name in ("package.toml", "package.lock"):
        shutil.copyfile(run.compiler / name, package / name)
    shutil.copytree(run.compiler / "src" / "native", package / "src" / "native")
    literal = (run.compiler / "src" / "lexer" / "literal.zeo").read_bytes()
    source = b"use core;\n" + literal[literal.index(b"fn continuation("):] + b"fn main()->i32{return 0;}\n"
    signature = b"fn write_utf8(value: u32, out: &mut SliceMut, index: usize) -> usize"
    start = source.index(signature)
    parameter = source.index(b"out:", start)
    original = b"(*out)[index] = core.num.assert_exact(u8, value);"
    require(source.count(original) == 1, "write_utf8 mutation anchor changed")
    bad = source.replace(original, b"(*out)[index] = true;")
    file = driver_module.relative_to(package)
    for label, content, status in (("original", source, 0), ("wrong-byte", bad, 1)):
        driver_module.write_bytes(content)
        (run.logs / f"slice-bootstrap-{label}.zeo").write_bytes(content)
        seed = run.command(f"slice-bootstrap-{label}-seed", run.seed, "check", "package.toml", "--target", "zeo-dev",
                           "--locked", "--package-cache", run.compiler / ".zeo-packages", "--diagnostic-format=json",
                           cwd=package, status=status)
        partial = run.command(f"slice-bootstrap-{label}-inventory", run.driver, "types", file, "--partial",
                              "--diagnostic-format=json", cwd=package, status=status)
        strict = run.command(f"slice-bootstrap-{label}-check", run.driver, "check", file,
                             "--diagnostic-format=json", cwd=package, status=status)
        if status:
            expected = diagnostics(seed, package)
            require([error["code"] for error in expected] == ["E0301"], "write_utf8 mutation should fail type checking")
            require(diagnostics(strict, package) == diagnostics(partial, package) == expected,
                    "write_utf8 mutation diagnostics differ")
        else:
            inventory, rows = records(partial)
            require(inventory["checked", "Function", start] == 1 and not any(row[0] == "unsupported" for row in inventory),
                    "write_utf8 and continuation must be checked")
            require(("parameter", parameter, "write_utf8", start + 3, "&mut SliceMut") in rows,
                    "write_utf8 must retain its mutable byte-slice parameter")
    write = b"(*out)[index] = core.num.assert_exact(u8, value);"
    loan = b"const previous = &(*out)[index];\n        "
    conflict = source.replace(write, loan + write + b"\n        _ = *previous;")
    driver_module.write_bytes(conflict)
    (run.logs / "slice-bootstrap-live-loan.zeo").write_bytes(conflict)
    seed = run.command("slice-bootstrap-live-loan-seed", run.seed, "check", "package.toml", "--target", "zeo-dev",
                       "--locked", "--package-cache", run.compiler / ".zeo-packages", "--diagnostic-format=json",
                       cwd=package, status=1)
    dev = run.command("slice-bootstrap-live-loan-check", run.driver, "check", file, "--diagnostic-format=json",
                      cwd=package, status=1)
    partial = run.command("slice-bootstrap-live-loan-types", run.driver, "types", file, "--partial",
                          "--diagnostic-format=json", cwd=package, status=1)
    expected = diagnostics(seed, package)
    require(len(expected) == 1 and expected[0]["message"] == "access conflicts with a live borrow",
            "write_utf8 live-loan mutation must exercise borrow checking")
    require(diagnostics(dev, package) == diagnostics(partial, package) == expected,
            "write_utf8 live-loan mutation diagnostics differ")
    driver_module.write_bytes(source)

    probe = b"use core;fn f()->void{SliceMut.foo();}fn g(x:Slice<u8>)->void{}fn main()->i32{return 0;}"
    driver_module.write_bytes(probe)
    seed = run.command("slice-bootstrap-receiver-seed", run.seed, "check", "package.toml", "--target", "zeo-dev",
                       "--locked", "--package-cache", run.compiler / ".zeo-packages", "--diagnostic-format=json",
                       cwd=package, status=1)
    expected = diagnostics(seed, package)
    require([item["code"] for item in expected] == ["E0201"], "expected unknown byte-slice associated call")
    for cmd, options in (("check", []), ("types", ["--partial"])):
        rejected = run.command(f"slice-bootstrap-receiver-{cmd}", run.driver, cmd, file, *options,
                               "--diagnostic-format=json", cwd=package, status=1)
        require(diagnostics(rejected, package) == expected, f"{cmd}: unknown byte-slice associated call differs")

    # Unresolved imported receivers still defer in a loose file. The following
    # typed declaration must keep its own deferral.
    probe = probe.replace(b"SliceMut.foo", b"core.missing")
    driver_module.write_bytes(probe)
    inventory, rows = records(run.command("slice-bootstrap-receiver-inventory", run.driver, "types", file,
                                           "--partial", "--diagnostic-format=json", cwd=package))
    expected = Counter({("discovered", "Import", 0): 1,
                        ("unsupported", "Function", probe.index(b"fn f")): 1,
                        ("unsupported", "Function", probe.index(b"fn g")): 1,
                        ("checked", "Function", probe.index(b"fn main")): 1})
    require(inventory == expected and all(row[2] == "main" for row in rows), "receiver lookup leaked slice deferral state")
    (run.logs / "slice-bootstrap-receiver.zeo").write_bytes(probe)

    length_probe = b"use core;fn byte_count(x:SliceMut)->usize{return core.mem.len(x);}fn main()->i32{return 0;}"
    driver_module.write_bytes(length_probe)
    run.command("slice-bootstrap-length-seed", run.seed, "check", "package.toml", "--target", "zeo-dev", "--locked",
                "--package-cache", run.compiler / ".zeo-packages", cwd=package)
    inventory, rows = records(run.command("slice-bootstrap-length-inventory", run.driver, "types", file,
                                           "--partial", "--diagnostic-format=json", cwd=package))
    site = length_probe.index(b"core.mem.len")
    require(inventory["checked", "Function", length_probe.index(b"fn byte_count")] == 1
            and ("call", site, "core.mem.len", site, "usize") in rows, "mutable byte-slice length must be checked")
    (run.logs / "slice-bootstrap-length.zeo").write_bytes(length_probe)
    driver_module.write_bytes(source)
    return {"checked": 1, "rejected": 2, "length_checked": 1, "receiver_deferral_isolated": 1}


def declaration_header(content, offset):
    return " ".join(content[offset:].split(b"{", 1)[0].decode().split())


SOURCE_TOKEN = re.compile(rb"[a-zA-Z_][a-zA-Z_0-9]*|[0-9][a-zA-Z_0-9]*|[\xc2-\xf4][\x80-\xbf]+|[^\s]")


def top_level_nodes(parsed):
    cursor = len(parsed) - 1
    while cursor:
        kind, start, end, first = parsed[cursor - 1]
        yield kind, int(start), int(end)
        cursor = int(first)


def corpus_witnesses(content, parsed, rows):
    # Scope each source token and target token by its declaration and
    # occurrence within it. Offsets can move with edits to other declarations.
    scopes = []
    for kind, start, end in sorted(top_level_nodes(parsed), key=lambda node: node[1]):
        if kind in {"Function", "Implementation"}:
            scope = declaration_header(content, start)
        else:
            spelling = content[start:end]
            name = re.search(rb"\b(?:struct|enum|interface|const|static)\s+([a-zA-Z_][a-zA-Z_0-9]*)", spelling)
            scope = f"{kind} {name[1].decode()}" if name else " ".join(spelling.decode().split())
        scopes.append((scope, start, end))
    addresses = {}
    needed = {position for _, site, _, target, _ in rows for position in (site, target)}
    for scope, start, end in scopes:
        occurrences = Counter()
        for token in SOURCE_TOKEN.finditer(content, start, end):
            spelling = token[0].decode()
            occurrences[spelling] += 1
            if token.start() in needed:
                addresses[token.start()] = (scope, spelling, occurrences[spelling])
    require(needed <= addresses.keys(), f"typed rows have invalid source anchors: {needed - addresses.keys()}")
    return Counter((kind, *addresses[site], label, *addresses[target], ty)
                   for kind, site, label, target, ty in rows)


def require_corpus_coverage(name, content, inventory, witnesses, expected):
    required_headers = Counter(tuple(header) for header in expected.get("declarations", []))
    headers = Counter()
    for (status, kind, offset), count in inventory.items():
        if status == "checked" and kind in {"Function", "Implementation"}:
            headers[kind, declaration_header(content, offset)] += count
    require(required_headers <= headers, f"{name}: lost checked declarations {required_headers - headers}")
    required = Counter(tuple(row) for row in expected.get("witnesses", []))
    missing = required - witnesses
    unexpected = witnesses - required
    require(not missing and not unexpected,
            f"{name}: missing typed witnesses {missing}, unexpected typed witnesses {unexpected}")



def corpus_member(run, label, file):
    tree = run.command(label + "-parse", run.driver, "parse", file)
    parsed = [line.split("\t") for line in tree.decode().splitlines()]
    expected = Counter((kind, start) for kind, start, _ in top_level_nodes(parsed))
    checked, rows = records(run.command(label + "-types", run.driver, "types", file,
                                         "--partial", "--diagnostic-format=json"))
    actual = Counter()
    for (_, kind, offset), count in checked.items():
        actual[kind, offset] += count
    require(actual == expected, f"{label}: each parsed declaration must receive one disposition")
    require(sum(checked.values()) > 0, f"{label}: empty corpus member")
    content = file.read_bytes()
    return content, checked, corpus_witnesses(content, parsed, rows)


def model_span_probe(run, loose_coverage):
    # Supply the real imported type within the loose checker's single-file scope.
    scanner = run.compiler / "src/lexer/scanner.zeo"
    source = scanner.read_bytes()
    tree = run.command("model-span-lexer-parse", run.driver, "parse", scanner)
    parsed = [line.split("\t") for line in tree.decode().splitlines()]
    declarations = [source[start:end] for kind, start, end in top_level_nodes(parsed)
                    if kind == "Struct" and declaration_header(source, start) == "pub struct Span"]
    require(len(declarations) == 1, "expected one lexer Span declaration")
    model = (run.compiler / "src/checker/model.zeo").read_bytes()
    require(b"lexer.Span" in model, "the model no longer imports lexer.Span")
    content = model.replace(b"lexer.Span", b"Span") + b"\n" + declarations[0] + b"\n"
    directory = run.out / "model-span"
    directory.mkdir()
    probe = directory / "model.zeo"
    probe.write_bytes(content)
    _, checked, witnesses = corpus_member(run, "model-span", probe)
    supplemental = json.loads((FIXTURES / "model-span-coverage.json").read_text(encoding="utf-8"))
    recovered = supplemental["recovered_witnesses"]
    expected = {
        "declarations": loose_coverage["declarations"] + supplemental["declarations"],
        "witnesses": loose_coverage["witnesses"] + recovered + supplemental["additional_witnesses"],
    }
    require_corpus_coverage("model-span", content, checked, witnesses, expected)

    # A field whose type has no witness in the loose model must still be checked here.
    row_target = rb"(struct Row \{\r?\n    kind: RowKind,\r?\n    node: usize,\r?\n    target: )usize,"
    altered, replacements = re.subn(row_target, lambda match: match[1] + b"u64,", content)
    require(replacements == 1, "model Row target mutation anchor changed")
    mutant = directory / "model-row-target.zeo"
    mutant.write_bytes(altered)
    mutated, inventory, observed = corpus_member(run, "model-span-row-target", mutant)
    target = ("field", "Struct Row", "target", 1, "Row", "Struct Row", "Row", 1, "usize")
    require(target in map(tuple, recovered), "the mutation must exercise a recovered witness")
    require(witnesses - observed == Counter({target: 1})
            and observed - witnesses == Counter({(*target[:-1], "u64"): 1}),
            "model Row target mutation must alter exactly its typed witness")
    try:
        require_corpus_coverage("model-span-row-target", mutated, inventory, observed, expected)
    except AssertionError as error:
        require("missing typed witnesses" in str(error), f"model mutation failed before checking witnesses: {error}")
        (directory / "rejected-mutation.txt").write_text(str(error) + "\n", encoding="utf-8")
    else:
        raise AssertionError("the model probe accepted the altered Row.target witness")
    return {"recovered_witnesses": len(recovered), "typed_rows": witnesses.total(), "rejected_mutations": 1}


def corpus(run):
    run.command("compiler-seed", run.seed, "check", "package.toml", "--target", "zeo-dev", "--locked",
                cwd=run.compiler)
    totals = Counter()
    source_reports = {}
    coverage = json.loads((FIXTURES / "corpus-coverage.json").read_text(encoding="utf-8"))
    model_coverage = coverage["checker/model.zeo"]
    for file in sorted((run.compiler / "src").rglob("*.zeo")):
        name = file.relative_to(run.compiler / "src").as_posix()
        label = "compiler-" + name.replace("/", "-").removesuffix(".zeo")
        content, checked, witnesses = corpus_member(run, label, file)
        require_corpus_coverage(name, content, checked, witnesses, coverage.pop(name, {}))
        counts = Counter()
        for (status, kind, _), count in checked.items():
            counts[status] += count
            counts[f"{status} {kind}"] += count
        counts["typed_rows"] = witnesses.total()
        source_reports[name] = counts
        totals.update(counts)
    require(not coverage, f"missing compiler sources with verified coverage: {list(coverage)}")
    require(len(source_reports) >= 40 and totals["checked Function"] > 5 and totals["unsupported"] > 0,
            "compiler corpus is missing supported or deferred declarations")
    (run.out / "compiler-corpus.json").write_text(json.dumps(source_reports, indent=2) + "\n", encoding="utf-8")
    return {"files": len(source_reports), **totals, "model_span_probe": model_span_probe(run, model_coverage)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("seed", "lsp", "driver", "out"):
        parser.add_argument(f"--{flag}", type=Path, required=True)
    parser.add_argument("--compiler", type=Path, default=ROOT / "compiler")
    parser.add_argument("--ownership-only", action="store_true", help="run the ownership controls and native seed probes")
    args = parser.parse_args()
    run = Run(args)
    if args.ownership_only:
        report = {"ownership": ownership_controls(run), "commands": run.commands,
                  "seed_sha256": fingerprint(run.seed), "driver_sha256": fingerprint(run.driver)}
        (run.out / "report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        print(json.dumps(report, indent=2))
        return
    results = accepted(run)
    results["conversions"] = conversion(run)
    results["rejections"] = rejection(run)
    results["controls"] = controls(run)
    results["round2_controls"] = controls(run, "round2-controls")
    results["round3_controls"] = controls(run, "round3-controls")
    results["round4_controls"] = controls(run, "round4-controls")
    results["round5_controls"] = controls(run, "round5-controls")
    results["round6_controls"] = controls(run, "round6-controls")
    results["round7_controls"] = controls(run, "round7-controls")
    results["round8_controls"] = controls(run, "round8-controls")
    results["round9_controls"] = controls(run, "round9-controls")
    results["round10_controls"] = controls(run, "round10-controls")
    results["round11_controls"] = controls(run, "round11-controls")
    results["round12_controls"] = controls(run, "round12-controls")
    results["round13_controls"] = controls(run, "round13-controls")
    results["round14_controls"] = controls(run, "round14-controls")
    results["round15_controls"] = controls(run, "round15-controls")
    results["round16_controls"] = controls(run, "round16-controls")
    results["round17_controls"] = controls(run, "round17-controls")
    results["round18_controls"] = controls(run, "round18-controls")
    results["round19_controls"] = controls(run, "round19-controls")
    results["round20_controls"] = controls(run, "round20-controls")
    results["round21_controls"] = controls(run, "round21-controls")
    results["round22_controls"] = controls(run, "round22-controls")
    results["round23_controls"] = controls(run, "round23-controls")
    results["round24_controls"] = controls(run, "round24-controls")
    results["round25_controls"] = controls(run, "round25-controls")
    results["round26_controls"] = controls(run, "round26-controls")
    results["round27_controls"] = controls(run, "round27-controls")
    results["slice_diagnostics"] = controls(run, "slice-diagnostics")
    results["ownership"] = ownership_controls(run)
    results["mutable_slice_bootstrap"] = mutable_slice_bootstrap(run)
    results["compiler_mutations"] = compiler_mutations(run)
    results["corpus"] = corpus(run)
    results.update({"commands": run.commands, "seed_sha256": fingerprint(run.seed),
                    "lsp_sha256": fingerprint(run.lsp), "driver_sha256": fingerprint(run.driver)})
    (run.out / "report.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
