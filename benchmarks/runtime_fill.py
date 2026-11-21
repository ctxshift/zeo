"""Time the fixed-allocator fill in generated C from two runtime-migration reports."""
import argparse
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time


def measure(report):
    root = report / "work/shipping/cold/0/cache/generated"
    unit, = root.glob("*.c")
    with tempfile.TemporaryDirectory() as temporary:
        directory = Path(temporary)
        (directory / "unit.c").write_bytes(unit.read_bytes())
        (directory / "driver.c").write_text("""
#define main zeo_fixture_main
#include "unit.c"
#undef main
extern int observe(const uint8_t *, uintptr_t, uint8_t);
int main(void) {
    uint8_t bytes[4096];
    zeo_fixed_allocator allocator = {bytes, sizeof(bytes), 0};
    for (unsigned i = 0; i < 50000; ++i) {
        zeo_buffer output;
        uint8_t value = (uint8_t)i;
        if (!zeo_allocate(&allocator, sizeof(bytes), value, true, &output)) return 1;
        if (!observe(output.data, output.length, value)) return 2;
        allocator.used = false;
    }
    return 42;
}
""", encoding="utf-8")
        (directory / "oracle.c").write_text("""
#include <stdint.h>
int observe(const uint8_t *bytes, uintptr_t length, uint8_t expected) {
    return bytes[0] == expected && bytes[length - 1] == expected;
}
""", encoding="utf-8")
        compiler = os.environ.get("CC") or ("cl" if os.name == "nt" else "cc")
        msvc = Path(compiler).stem.lower() in {"cl", "clang-cl"}
        flags = ["/nologo", "/std:c11", "/O2", "/Febench.exe"] if msvc else ["-std=c11", "-O2", "-o", "bench.exe"]
        subprocess.run([compiler, *flags, "driver.c", "oracle.c"], cwd=directory, check=True)
        samples = []
        for _ in range(7):
            start = time.perf_counter()
            result = subprocess.run([str(directory / "bench.exe")])
            samples.append(time.perf_counter() - start)
            if result.returncode != 42:
                raise ValueError("fill oracle failed")
        return statistics.median(samples)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reports", type=Path, nargs="+")
    for path in parser.parse_args().reports:
        print(path.name, f"{measure(path):.6f}", flush=True)
