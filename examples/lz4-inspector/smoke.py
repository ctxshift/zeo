"""Drive the copied executable in a fresh Windows ConPTY session."""

import os
from pathlib import Path
from queue import Empty, Queue
import random
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
from threading import Thread
from time import monotonic, sleep

from winpty import Backend, PtyProcess


def drive(executable: Path) -> None:
    with TemporaryDirectory(prefix="lz4-inspector-") as temporary:
        directory = Path(temporary)
        isolated = Path(shutil.copy2(executable, directory))
        (directory / "repeat.txt").write_bytes(b"a" * 70_000)
        (directory / "random data.bin").write_bytes(random.Random(7).randbytes(20_000))
        (directory / "empty.bin").touch()
        system_root = os.environ["SystemRoot"]
        environment = {"SystemRoot": system_root, "Path": str(Path(system_root) / "System32")}
        args = [
            str(isolated), "repeat.txt", "random data.bin", "empty.bin", "missing.bin"
        ]
        help_result = subprocess.run(
            [str(isolated), "--help"], cwd=directory, env=environment,
            capture_output=True, text=True, check=True, timeout=10,
        )
        assert "Usage:" in help_result.stdout, help_result.stdout
        redirected = subprocess.run(
            args, cwd=directory, env=environment, stdin=subprocess.DEVNULL,
            capture_output=True, text=True, timeout=10,
        )
        assert redirected.returncode == 2, redirected
        assert "requires an interactive Windows terminal" in redirected.stderr

        terminal = PtyProcess.spawn(
            args, cwd=str(directory), env=environment, dimensions=(30, 100),
            backend=Backend.ConPTY,
        )
        output: Queue[str | None] = Queue()

        def read_output() -> None:
            try:
                while True:
                    output.put(terminal.read())
            except EOFError:
                output.put(None)

        Thread(target=read_output, daemon=True).start()
        pending = ""

        def expect(value: str) -> None:
            nonlocal pending
            deadline = monotonic() + 10
            while value not in pending:
                remaining = deadline - monotonic()
                if remaining <= 0:
                    raise AssertionError(f"Missing {value!r} in {pending!r}")
                try:
                    text = output.get(timeout=remaining)
                except Empty as error:
                    raise AssertionError(f"Missing {value!r} in {pending!r}") from error
                if text is None:
                    raise AssertionError(f"Terminal closed waiting for {value!r}: {pending!r}")
                pending += text
            pending = pending.split(value, 1)[1]
            print(f"PASS {value}")

        try:
            expect("repeat.txt")
            expect("Block size: 16 KiB")
            terminal.write("\x1b[C")
            expect("Block size: 64 KiB")
            terminal.write("\r")
            expect("Original: 70000 bytes")
            expect("bytes in 2 blocks")
            expect("Payload saves")
            terminal.write("\x1b[B")
            expect("random data.bin")
            terminal.write("\x1b[D")
            expect("Block size: 16 KiB")
            terminal.write("\r")
            expect("Original: 20000 bytes")
            expect("Payload adds")
            terminal.write("\x1b[B")
            expect("empty.bin")
            terminal.write("\r")
            expect("Original: 0 bytes")
            expect("LZ4 payload: 0 bytes in 0 blocks")
            terminal.write("\x1b[B")
            expect("missing.bin")
            terminal.write("\r")
            expect("Cannot open this file.")
            terminal.write("\x1b[A")
            expect("empty.bin")
            terminal.write("q")
            expect("\x1b[?1049l")
            deadline = monotonic() + 10
            while terminal.isalive() and monotonic() < deadline:
                sleep(0.05)
            assert not terminal.isalive(), "Quit did not terminate the process"
            assert terminal.exitstatus == 0, terminal.exitstatus
            print("PASS clean quit from copied executable")
        finally:
            terminal.close()


if __name__ == "__main__":
    drive(Path(sys.argv[1]).resolve(strict=True))
