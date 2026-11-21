"""Compare equivalent Zeo and C WASI HTTP services on one Wasmtime host."""

import argparse
import ctypes
from ctypes import wintypes
import json
import report_paths
import os
from pathlib import Path
import platform
import re
import shutil
import socket
import statistics
import subprocess
import time
import urllib.request

from wasi_command import digest, receipt_path, run


ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "benchmarks/fixtures/wasi-http-service"
ADAPTER = ROOT / "tests/fixtures/http_native_service.c"


def project_at(directory: Path) -> None:
    (directory / "src/app").mkdir(parents=True)
    (directory / "src/native").mkdir()
    shutil.copyfile(FIXTURE / "main.zeo", directory / "src/app/main.zeo")
    shutil.copyfile(ADAPTER, directory / "src/native/http.c")
    (directory / "package.toml").write_text(
        'manifest-version = 1\nwasi-sources = ["src/native/http.c"]\n'
        '[package]\nname = "http-service-benchmark"\nversion = "0.1.0"\n'
        'source-root = "src"\n[targets.app]\nkind = "component"\n'
        'root-module = "app"\nworld = "wasi:http/service@0.3.1"\n'
        'wit-bindings = "native"\n', encoding="utf-8")


def free_ports() -> tuple[int, int]:
    with socket.socket() as service, socket.socket() as shutdown:
        service.bind(("127.0.0.1", 0))
        shutdown.bind(("127.0.0.1", 0))
        return service.getsockname()[1], shutdown.getsockname()[1]


def peak_kib(process: subprocess.Popen, stderr: str) -> int:
    if os.name != "nt":
        return int(stderr.rsplit("ZEO_PEAK_KIB=", 1)[1].strip())
    class Counters(ctypes.Structure):
        _fields_ = [("cb", wintypes.DWORD), ("faults", wintypes.DWORD),
                    ("peak", ctypes.c_size_t)] + [
                        (f"unused_{index}", ctypes.c_size_t) for index in range(7)]
    counters = Counters()
    counters.cb = ctypes.sizeof(counters)
    if not ctypes.windll.psapi.GetProcessMemoryInfo(
            wintypes.HANDLE(process._handle), ctypes.byref(counters), counters.cb):
        raise OSError("GetProcessMemoryInfo failed")
    return (counters.peak + 1023) // 1024


def exercise(runtime: str, component: Path, client: Path,
             duration: int) -> dict:
    port, stop_port = free_ports()
    host = [runtime, "serve", "--addr", f"127.0.0.1:{port}",
            "--shutdown-addr", f"127.0.0.1:{stop_port}", "-S", "p3=y",
            "-S", "inherit-env=n", "-S", "inherit-network=y",
            "-S", "allow-ip-name-lookup=y", "-S", "http=y",
            "-S", "tcp=y", "-S", "udp=y", str(component)]
    launched = ["/usr/bin/time", "-f", "ZEO_PEAK_KIB=%M", *host] if os.name != "nt" else host
    start = time.perf_counter()
    process = subprocess.Popen(launched, stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, text=True)
    measured = None
    try:
        deadline = time.monotonic() + 15
        while True:
            if process.poll() is not None:
                raise RuntimeError(f"Wasmtime exited before listening: {process.communicate()}")
            try:
                with socket.create_connection(("127.0.0.1", port), timeout=0.2):
                    break
            except OSError:
                if time.monotonic() >= deadline:
                    raise RuntimeError("Wasmtime service did not listen")
                time.sleep(0.05)
        startup = time.perf_counter() - start
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/", timeout=5) as response:
            if response.status != 200 or response.read() != b"ok\n":
                raise RuntimeError("service response differs from the fixture oracle")
        command = [str(client), "-c", "32", "-d", str(duration),
                   "-T", "5000", f"http://127.0.0.1:{port}/"]
        result = subprocess.run(command, capture_output=True, text=True,
                                timeout=duration + 20, check=False)
        rate = re.search(r"Overall Requests/sec:\s*([\d,.]+)", result.stdout)
        errors = re.search(r"Number of Errors:\s*(\d+)", result.stdout)
        if result.returncode or not rate or not errors or int(errors.group(1)):
            raise RuntimeError(f"load failed: {result.returncode}: "
                               f"{result.stdout}\n{result.stderr}")
        measured = {"startup_seconds": startup, "requests_per_second":
                    float(rate.group(1).replace(",", "")), "errors": 0,
                    "load_command": command, "host_command": host}
        return measured
    finally:
        try:
            with socket.create_connection(("127.0.0.1", stop_port), timeout=1):
                pass
        except OSError:
            process.terminate()
        try:
            _, stderr = process.communicate(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.communicate()
            raise RuntimeError("Wasmtime service did not stop")
        if process.returncode:
            raise RuntimeError(f"Wasmtime service exited {process.returncode}: {stderr}")
        if measured is not None:
            measured["peak_kib"] = peak_kib(process, stderr)


def sample(compiler: Path, tools: dict, client: Path, work: Path,
           profile: str, duration: int) -> dict:
    project = work / "zeo"
    project_at(project)
    run([str(compiler), "fetch", "package.toml"], project)
    zeo_build = [str(compiler), "build", "--locked", "--profile", profile]
    row = {"profile": profile, "lock_sha256": digest(project / "package.lock"),
           "zeo_build_command": zeo_build}
    row["zeo_build_seconds"] = run(zeo_build, project)
    zeo = project / "build/app.wasm"
    wit_paths = list((project / "build/.zeo-wit").glob("*/wit"))
    if len(wit_paths) != 1:
        raise RuntimeError("expected one materialized service WIT world")
    c = work / "c"
    c.mkdir()
    generated = c / "generated"
    generated.mkdir()
    shutil.copyfile(FIXTURE / "main.c", c / "main.c")
    shutil.copyfile(ADAPTER, c / "http.c")
    generate = [tools["bindgen"]["path"], "c", str(wit_paths[0]),
                "--world", "wasi:http/service@0.3.1", "--out-dir", str(generated)]
    c_build = [tools["sdk"]["path"], "--target=wasm32-wasip3",
               "-mexec-model=reactor", "-O1" if profile == "iteration" else "-Oz",
               "-I", str(generated), str(c / "main.c"), str(c / "http.c"),
               str(generated / "service.c"), str(generated / "service_component_type.o"),
               "-o", str(c / "app.wasm")]
    row["c_generate_command"] = generate
    row["c_build_command"] = c_build
    row["c_build_seconds"] = run(generate, c) + run(c_build, c)
    row["artifacts"] = {}
    for name, artifact in (("zeo", zeo), ("c", c / "app.wasm")):
        run([tools["validator"]["path"], "validate", str(artifact)], work)
        inspected = subprocess.run([tools["validator"]["path"], "component", "wit",
                                    str(artifact)], capture_output=True, text=True, check=True)
        if "export wasi:http/handler@0.3.1;" not in inspected.stdout:
            raise RuntimeError(f"{name} lacks the exact HTTP handler export")
        result = exercise(tools["runtime"]["path"], artifact, client, duration)
        result.update({"bytes": artifact.stat().st_size, "sha256": digest(artifact)})
        row["artifacts"][name] = result
    return row


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, required=True)
    parser.add_argument("--load-client", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--notes", required=True)
    parser.add_argument("--samples", type=int, default=3)
    parser.add_argument("--duration", type=int, default=5)
    args = parser.parse_args()
    if args.samples < 1 or args.duration < 1:
        parser.error("samples and duration must be positive")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    compiler = args.compiler.resolve()
    client = args.load_client.resolve()
    tools = json.loads(receipt_path().read_text(encoding="utf-8"))
    report = {"schema": 1, "host": platform.platform(), "machine": platform.machine(),
              "notes": args.notes, "compiler": {"path": str(compiler),
              "sha256": digest(compiler)}, "load_client": {"path": str(client),
              "sha256": digest(client)}, "toolchain": tools,
              "fixture_sha256": {"main.zeo": digest(FIXTURE / "main.zeo"),
                                 "main.c": digest(FIXTURE / "main.c"),
                                 "http.c": digest(ADAPTER)},
              "method": "same C HTTP adapter and Wasmtime host; 32 keepalive clients;"
                        " Zeo build vs C including bindgen; rates exclude build;"
                        " startup from process launch to listen", "samples": []}
    try:
        run([str(compiler), "doctor", "wasm"], output)
        for profile in ("iteration", "shipping"):
            for index in range(args.samples):
                work = output / "work" / profile / str(index)
                work.mkdir(parents=True)
                row = sample(compiler, tools, client, work, profile, args.duration)
                report["samples"].append(row)
                print(f"{profile} sample {index}: Zeo "
                      f"{row['artifacts']['zeo']['requests_per_second']:.0f}, C "
                      f"{row['artifacts']['c']['requests_per_second']:.0f} req/s", flush=True)
        report["summary"] = {}
        for profile in ("iteration", "shipping"):
            rows = [row for row in report["samples"] if row["profile"] == profile]
            summary = {name: {key: statistics.median(row["artifacts"][name][key]
                                                      for row in rows)
                              for key in ("bytes", "startup_seconds", "peak_kib",
                                          "requests_per_second")}
                       for name in ("zeo", "c")}
            summary["zeo_build_seconds"] = statistics.median(row["zeo_build_seconds"]
                                                               for row in rows)
            summary["c_build_seconds"] = statistics.median(row["c_build_seconds"]
                                                             for row in rows)
            report["summary"][profile] = summary
    except (OSError, RuntimeError, subprocess.SubprocessError) as error:
        report["failure"] = str(error)
    (output / "report.json").write_text(report_paths.dumps(report), encoding="utf-8")
    return int("failure" in report)


if __name__ == "__main__":
    raise SystemExit(main())
