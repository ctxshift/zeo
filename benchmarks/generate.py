"""Deterministic, executable benchmark fixture generation."""
import argparse
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parent


def write(root, name, source):
    path = root / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(source, encoding="utf-8")


def prelude():
    return """extern C fn bench_seed() -> i32;
extern C fn bench_rounds() -> i32;
extern C fn bench_begin() -> void;
extern C fn bench_end(value: i32) -> i32;
"""


def main_source(modules):
    imports = "".join(f"use part{index};\n" for index in range(modules))
    calls = "".join(f"        sum = num.wrapping_add(sum, part{index}.run(seed + round));\n" for index in range(modules))
    return imports + prelude() + """fn main() -> i32 {
    var seed: i32;
    var rounds: i32;
    unsafe { seed = bench_seed(); rounds = bench_rounds(); bench_begin(); }
    var sum: i32 = 0;
    var round: i32 = 0;
    while round < rounds {
""" + calls + """        round = round + 1;
    }
    unsafe { return bench_end(sum); }
}
"""


def parser(root, modules, size):
    write(root, "parser/parse.zeo", (ROOT / "templates/parser.zeo").read_text(encoding="utf-8"))
    total_bytes = 0
    for module in range(modules):
        numbers = [(module * 17 + index * 13) % 65536 for index in range(size)]
        data = list(("0," + ",".join(map(str, numbers))).encode())
        total_bytes += len(data)
        code = f"""use parser;
pub fn run(seed: i32) -> i32 {{
    var input: [u8; {len(data)}] = {data};
    input[0] = num.truncate(u8, 48 + seed % 10);
    match text.validate(&input) {{
        Result.Ok(value) => {{
            match parser.parse(value) {{
                Result.Ok(total) => {{ return total; }}
                Result.Err(error) => {{ return -1000000; }}
            }}
        }}
        Result.Err(error) => {{ return -2000000; }}
    }}
}}
"""
        write(root, f"part{module}/run.zeo", code)
    # Failure inputs execute once before timed parsing, with distinct expected errors.
    checks = [([], "Empty"), ([44, 49], "Syntax"), ([49, 44], "Syntax"),
              ([49, 44, 44, 50], "Syntax"), (list(b"65536"), "Range"),
              (list(b"12x"), "Syntax")]
    body = "use parser;\nfn verify() -> bool {\n"
    for data, error in checks:
        body += f"""    {{ const bytes: [u8; {len(data)}] = {data};
        match text.validate(&bytes) {{
            Result.Ok(value) => {{ match parser.parse(value) {{
                Result.Ok(total) => {{ return false; }}
                Result.Err(error) => {{ match error {{ parser.ParseError.{error} => {{}} _ => {{ return false; }} }} }}
            }} }}
            Result.Err(error) => {{ return false; }}
        }}
    }}
"""
    body += "    return true;\n}\n"
    write(root, "verify.zeo", body)
    source = main_source(modules).replace("    var seed: i32;", "    if !verify() { return 3; }\n    var seed: i32;")
    write(root, "main.zeo", source)
    return {"input_bytes_per_round": total_bytes, "numbers_per_round": modules * (size + 1),
            "invalid_inputs": len(checks), "handwritten_templates": ["templates/parser.zeo"],
            "edits": {"private": [{"file": "parser/parse.zeo", "before": "number * 10", "after": "number * (5 + 5)"}]}}


GENERATORS = {"parser": parser}


def generate(workload, root, modules, size):
    if modules < 1 or size < 1:
        raise ValueError("module count and size must be positive")
    root.mkdir(parents=True, exist_ok=False)
    details = GENERATORS[workload](root, modules, size)
    spec = {"name": workload, "native": True, "modules": modules, "size": size, "expected_exit": 42,
            "generated": True, **details}
    write(root, "fixture.json", json.dumps(spec, indent=2))
    return spec


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("workload", choices=GENERATORS)
    cli.add_argument("--output", type=Path, required=True)
    cli.add_argument("--modules", type=int, default=2)
    cli.add_argument("--size", type=int, default=16)
    args = cli.parse_args()
    generate(args.workload, args.output, args.modules, args.size)
