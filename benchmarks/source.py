"""Shared source construction for benchmark fixtures."""
def write(root, name, source):
    path = root / name
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.suffix == ".zeo" and "intrinsic." in source and "use intrinsic;" not in source.splitlines():
        source = "use intrinsic;\n" + source
    path.write_text(source, encoding="utf-8")


def prelude():
    return """extern C fn bench_seed() -> i32;
extern C fn bench_rounds() -> i32;
extern C fn bench_begin() -> void;
extern C fn bench_end(value: i32) -> i32;
"""


def main_source(modules):
    imports = "".join(f"use part{index};\n" for index in range(modules))
    calls = "".join(f"        sum = intrinsic.num.wrapping_add(sum, part{index}.run(seed + round));\n" for index in range(modules))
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
