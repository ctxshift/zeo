"""Time successful and unsuccessful intrinsic.map.get calls, including process startup."""
import argparse
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time


def source(length, mixed, rounds):
    # Keep keys equal in byte length with a common prefix and distinct tails.
    pair = "ab" if not mixed else r"\xc3\xa9"
    prefix = pair * ((length - 2) // 2)
    return f'''use intrinsic;
fn lookups() -> Result<usize, AllocError> {{
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    var map = try intrinsic.map.heap(Text, usize, &heap, 16);
    defer intrinsic.map.end(move map);
    try intrinsic.map.insert(&mut map, "{prefix}ok", 1);
    var hits: usize = 0;
    var i: usize = 0;
    while i < {rounds} {{
        const key = if i % 2 == 0 {{ "{prefix}ok" }} else {{ "{prefix}no" }};
        match intrinsic.map.get(&map, key) {{
            Option.Some(v) => {{ hits = hits + *v; }}
            Option.None => {{}}
        }}
        i = i + 1;
    }}
    return Result.Ok(hits);
}}
fn main() -> i32 {{
    match lookups() {{
        Result.Ok(hits) => {{ if hits == {rounds // 2} {{ return 0; }} return 1; }}
        Result.Err(_) => {{ return 2; }}
    }}
}}
'''


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path)
    compiler = parser.parse_args().compiler.resolve()
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp)
        program = directory / "map.zeo"
        executable = directory / ("map.exe" if os.name == "nt" else "map")
        for length in (8, 24, 256, 16384):
            rounds = max(8192, 32_000_000 // length) // 2 * 2
            for mixed in (False, True):
                program.write_text(source(length, mixed, rounds), encoding="utf-8")
                subprocess.run([compiler, "build", program, "--profile", "shipping", "-o", executable],
                               cwd=directory, check=True)
                samples = []
                for _ in range(5):
                    start = time.perf_counter_ns()
                    subprocess.run([executable], cwd=directory, check=True)
                    samples.append((time.perf_counter_ns() - start) / rounds)
                kind = "mixed" if mixed else "ASCII"
                print(f"{length} bytes {kind}: {statistics.median(samples):.2f} ns per lookup", flush=True)


if __name__ == "__main__":
    main()
