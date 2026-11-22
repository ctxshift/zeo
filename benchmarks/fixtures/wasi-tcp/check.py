"""Verify WASI socket permissions and readiness using a real loopback client."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import http.client
from pathlib import Path
import subprocess


def check(module: Path) -> None:
    subprocess.run(["wasmtime", "run", module, "deny"], check=True, timeout=15)
    with ThreadPoolExecutor(max_workers=1) as executor, subprocess.Popen(
        ["wasmtime", "run", "-S", "inherit-network", module],
        stdout=subprocess.PIPE, text=True,
    ) as server:
        try:
            port = int(executor.submit(server.stdout.readline).result(timeout=15))
            client = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
            try:
                client.request("GET", "/probe")
                response = client.getresponse()
                if (response.status, response.read()) != (200, b"wasi-ready"):
                    raise ValueError("unexpected WASI probe response")
            finally:
                client.close()
            if server.wait(timeout=5) != 0:
                raise RuntimeError("WASI guest failed after sending the response")
        finally:
            if server.poll() is None:
                server.kill()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("module", type=Path)
    check(parser.parse_args().module)
