# /// script
# dependencies = ["psutil==7.1.3", "wasmtime==47.0.1"]
# ///
"""Measure CPU consumed by an idle, HTTP-ready Typhon server and its adapter."""

import argparse
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tempfile
import time

import psutil

import driver


def process_times(root):
    sample = {}
    for process in [root, *root.children(recursive=True)]:
        cpu = process.cpu_times()
        sample[(process.pid, process.create_time())] = cpu.user + cpu.system
    return sample


def measure(backend, module, seconds, directory):
    token = secrets.token_hex(3)
    port = driver.bench._available_port(0)
    driver.bench._compile_guest(directory, port, token, shutil.which("elixirc"))
    cmd = [
        sys.executable,
        driver.__file__,
        "--serve",
        str(module),
        str(directory),
        str(port),
        backend,
    ]
    with (
        tempfile.TemporaryFile(mode="w+") as output,
        subprocess.Popen(
            cmd,
            stdout=output,
            stderr=subprocess.STDOUT,
            env=dict(os.environ, HTTP_BENCH_MODE="inline"),
        ) as proc,
    ):
        root = psutil.Process(proc.pid)
        try:
            driver.bench._wait_listening("127.0.0.1", port, proc, token.encode())
            time.sleep(1)
            start = time.perf_counter()
            before = process_times(root)
            time.sleep(seconds)
            after = process_times(root)
            elapsed = time.perf_counter() - start
            if proc.poll() is not None or before.keys() != after.keys():
                raise RuntimeError(
                    "server process tree changed during idle measurement"
                )
            cpu = sum(after.values()) - sum(before.values())
            return {
                "backend": backend,
                "processes": len(before),
                "elapsed_seconds": elapsed,
                "cpu_seconds": cpu,
                "percent_of_one_core": 100 * cpu / elapsed,
            }
        finally:
            (directory / "stop").touch()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                for child in root.children(recursive=True):
                    try:
                        child.kill()
                    except psutil.NoSuchProcess:
                        pass
                proc.kill()
                proc.wait()
                raise
            if proc.returncode:
                output.seek(0)
                raise RuntimeError(
                    f"server exited with {proc.returncode}: {output.read()}"
                )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "backend", choices=["core", "wasi-pipe", "wasi", "wasi-dynamic"]
    )
    parser.add_argument("module", type=Path)
    parser.add_argument("--seconds", type=int, default=5)
    args = parser.parse_args()
    if args.seconds <= 0:
        parser.error("--seconds must be positive")
    with tempfile.TemporaryDirectory() as temp:
        print(json.dumps(measure(args.backend, args.module, args.seconds, Path(temp))))
