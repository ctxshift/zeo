# /// script
# dependencies = ["wasmtime==47.0.1"]
# ///
"""Verify that idle Wasm HTTP servers wake on existing sockets, new sockets, timers, and stop."""

from contextlib import contextmanager
import argparse
import os
from pathlib import Path
import secrets
import shutil
import socket
import subprocess
import sys
import tempfile
import time

import driver


TIMER_GUEST = """defmodule HttpBench do
  @port __PORT__

  def start do
    port = :erlang.open_port({:spawn, ~c"tcp"}, [:binary])
    :erlang.port_command(port, <<0, @port::16-big>>)
    loop(port)
  end

  defp loop(port) do
    receive do
      {^port, {:data, <<0, _cid::32-big>>}} ->
        loop(port)

      {^port, {:data, <<1, cid::32-big, _payload::binary>>}} ->
        ref = :erlang.send_after(200, self(), {:t1, cid})
        true = :erlang.is_integer(:erlang.read_timer(ref))
        receive do
          {:t1, ^cid} ->
            receive do
            after
              150 ->
                :erlang.port_command(port, <<1, cid::32-big, "TIMERS_OK\\n">>)
            end
        end
        loop(port)

      {^port, {:data, <<2, _cid::32-big>>}} ->
        loop(port)
    end
  end
end
"""


def wait_timer_guest_port(host, port, proc, output, timeout_s=10.0):
    deadline = time.perf_counter() + timeout_s
    while time.perf_counter() < deadline:
        if proc.poll() is not None:
            output.seek(0)
            raise RuntimeError(
                f"Timer guest exited early (rc={proc.returncode}): {output.read()}"
            )
        try:
            sock = socket.create_connection((host, port), timeout=0.2)
            return sock
        except OSError:
            time.sleep(0.05)
    raise RuntimeError(f"Timed out waiting for timer guest on {host}:{port}")


@contextmanager
def running_server(backend, module, directory, port):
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
        try:
            yield proc, output
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()


def check_shutdown(proc, directory, output, backend):
    started = time.monotonic()
    (directory / "stop").touch()
    rc = proc.wait(timeout=2)
    if rc:
        output.seek(0)
        raise RuntimeError(f"{backend} exited {rc}: {output.read()}")
    assert time.monotonic() - started < 1.0, f"{backend} slow shutdown while idle"


def check_http_wakes(backend, module):
    with tempfile.TemporaryDirectory() as td:
        directory = Path(td)
        token = secrets.token_hex(3)
        port = driver.bench._available_port(0)
        driver.bench._compile_guest(directory, port, token, shutil.which("elixirc"))
        with running_server(backend, module, directory, port) as (proc, output):
            driver.bench._wait_listening("127.0.0.1", port, proc, token.encode())

            # 1. Existing keep-alive connection wake after idle sleep
            with socket.create_connection(("127.0.0.1", port), timeout=3) as s1:
                s1.sendall(b"GET /plaintext HTTP/1.1\r\nHost: localhost\r\n\r\n")
                h1, b1 = driver.bench._recv_http_response(s1, bytearray())
                driver.bench._validate_response(h1, b1, "/plaintext", 0)

                time.sleep(0.6)
                t0 = time.monotonic()
                s1.sendall(b"GET /json HTTP/1.1\r\nHost: localhost\r\n\r\n")
                h2, b2 = driver.bench._recv_http_response(s1, bytearray())
                dt_existing = time.monotonic() - t0
                driver.bench._validate_response(h2, b2, "/json", 0)
                assert dt_existing < 0.5, f"existing conn wake slow: {dt_existing:.3f}s"

            # 2. Brand-new TCP connection wake after idle sleep
            time.sleep(0.6)
            t0 = time.monotonic()
            with socket.create_connection(("127.0.0.1", port), timeout=3) as s2:
                s2.sendall(b"GET /plaintext HTTP/1.1\r\nHost: localhost\r\n\r\n")
                h3, b3 = driver.bench._recv_http_response(s2, bytearray())
                dt_new = time.monotonic() - t0
                driver.bench._validate_response(h3, b3, "/plaintext", 0)
                assert dt_new < 0.5, f"new conn wake slow: {dt_new:.3f}s"

            # 3. Stop file shuts down idle server cleanly and promptly
            time.sleep(0.3)

            check_shutdown(proc, directory, output, backend)


def check_timer_wake(backend, module):
    elixirc = shutil.which("elixirc")
    assert elixirc, "elixirc is required for timer wake verification"
    with tempfile.TemporaryDirectory() as td:
        directory = Path(td)
        port = driver.bench._available_port(0)
        ex_path = directory / "http_bench.ex"
        ex_path.write_text(TIMER_GUEST.replace("__PORT__", str(port)), encoding="utf-8")
        subprocess.run([elixirc, "-o", str(directory), str(ex_path)], check=True)
        with running_server(backend, module, directory, port) as (proc, output):
            with wait_timer_guest_port("127.0.0.1", port, proc, output) as sock:
                sock.settimeout(3.0)
                t0 = time.monotonic()
                sock.sendall(b"ARM\n")
                buf = b""
                while b"\n" not in buf:
                    chunk = sock.recv(64)
                    if not chunk:
                        break
                    buf += chunk
                dt = time.monotonic() - t0
                assert buf == b"TIMERS_OK\n", f"unexpected timer payload {buf!r}"
                assert 0.25 <= dt <= 2.0, f"unexpected timer wake latency {dt:.3f}s"

            check_shutdown(proc, directory, output, backend)


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("module", type=Path)
    ap.add_argument(
        "--backends",
        nargs="+",
        choices=["wasi", "wasi-pipe", "core", "wasi-dynamic"],
        default=["wasi", "wasi-pipe", "core"],
    )
    args = ap.parse_args()
    for backend in args.backends:
        check_http_wakes(backend, args.module)
        check_timer_wake(backend, args.module)
        print(
            f"PASS {backend}: existing conn, new conn, send_after+after timer, and idle stop",
            flush=True,
        )


if __name__ == "__main__":
    main()
