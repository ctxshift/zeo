"""Bounded generic slot, generated field accessors and dispatch comparisons."""
from source import write, prelude


def generate(root, modules, size):
    if size > 128:
        raise ValueError("serializer supports 1..128 fields")
    for module in range(modules):
        fields = ", ".join(f"f{i}: u32" for i in range(size))
        types = f"""struct SchemaSource {{ {fields} }}
schema Fields = reflect.fields(SchemaSource);
comptime struct Packet = reflect.record(Fields);
struct First {{ value: i32 }}
struct Second {{ value: i32 }}
interface Read {{ fn read(value: &Self) -> i32; }}
impl Read for First {{ fn read(value: &Self) -> i32 {{ return (*value).value; }} }}
impl Read for Second {{ fn read(value: &Self) -> i32 {{ return intrinsic.num.wrapping_add((*value).value, 1); }} }}
"""
        write(root, f"part{module}/types.zeo", types)
        dispatch = """use intrinsic;
fn generic<T: Read>(value: &T) -> i32 { return value.read(); }
fn concrete_first(value: &First) -> i32 { return value.read(); }
fn concrete_second(value: &Second) -> i32 { return value.read(); }
fn consume(value: View<Read>) -> i32 { return value.read(); }
fn replace<T>(old: Option<T>, value: T) -> (Option<T>, Option<T>) {
    return (Option.Some(move value), move old);
}
"""
        write(root, f"part{module}/dispatch.zeo", dispatch)
        projections = "".join(f"comptime fn get{i}(value: &Packet) -> u32 = reflect.project(Fields, f{i});\n" for i in range(size))
        serialization = projections + f"fn serialize(value: &Packet) -> i32 {{\n    var bytes: [u8; {size * 4}] = [0; {size * 4}];\n"
        for i in range(size):
            serialization += f"    const field{i} = get{i}(value);\n"
            for byte in range(4):
                serialization += f"    bytes[{i * 4 + byte}] = intrinsic.num.truncate(u8, field{i} >> {byte * 8});\n"
        serialization += f"""    var hash: i32 = 0;
    var index: usize = 0;
    while index < {size * 4} {{
        hash = intrinsic.num.wrapping_add(intrinsic.num.wrapping_mul(hash, 31), intrinsic.num.assert_exact(i32, bytes[index]));
        index = index + 1;
    }}
    return hash;
}}
"""
        a = ", ".join(f"f{i}: intrinsic.num.assert_exact(u32, seed % 1000 + {module + i})" for i in range(size))
        b = ", ".join(f"f{i}: intrinsic.num.assert_exact(u32, (seed + 1) % 1000 + {module + i})" for i in range(size))
        body = f"""pub fn run_generic(seed: i32) -> i32 {{
    const value = intrinsic.num.wrapping_add(seed % 1000, {module});
    const first = First {{ value: value }};
    const second = Second {{ value: value }};
    if seed % 2 == 0 {{ return generic::<First>(&first); }}
    return generic::<Second>(&second);
}}
pub fn run_concrete(seed: i32) -> i32 {{
    const value = intrinsic.num.wrapping_add(seed % 1000, {module});
    const first = First {{ value: value }};
    const second = Second {{ value: value }};
    if seed % 2 == 0 {{ return concrete_first(&first); }}
    return concrete_second(&second);
}}
pub fn run_dynamic(seed: i32) -> i32 {{
    const value = intrinsic.num.wrapping_add(seed % 1000, {module});
    const first = First {{ value: value }};
    const second = Second {{ value: value }};
    if seed % 2 == 0 {{ return consume(dyn Read(&first)); }}
    return consume(dyn Read(&second));
}}
pub fn run_serializer(seed: i32) -> i32 {{
    const packet = Packet {{ {a} }};
    const following = Packet {{ {b} }};
    const empty: Option<Packet> = Option.None();
    const inserted = replace::<Packet>(empty, packet);
    match inserted.1 {{ Option.Some(unexpected) => {{ return -1; }} Option.None => {{}} }}
    const replaced = replace::<Packet>(inserted.0, following);
    var sum: i32 = 0;
    match replaced.0 {{ Option.Some(current) => {{ sum = serialize(&current); }} Option.None => {{ return -2; }} }}
    match replaced.1 {{ Option.Some(previous) => {{ sum = intrinsic.num.wrapping_add(sum, serialize(&previous)); }} Option.None => {{ return -3; }} }}
    return sum;
}}
"""
        current_checks = " || ".join(f"current.f{i} != following.f{i}" for i in range(size))
        previous_checks = " || ".join(f"previous.f{i} != packet.f{i}" for i in range(size))
        verification = f"""pub fn verify(seed: i32) -> bool {{
    const packet = Packet {{ {a} }};
    const following = Packet {{ {b} }};
    const replaced = replace::<Packet>(Option.Some(packet), following);
    match replaced.0 {{ Option.Some(current) => {{ if {current_checks} {{ return false; }} }} Option.None => {{ return false; }} }}
    match replaced.1 {{ Option.Some(previous) => {{ if {previous_checks} {{ return false; }} }} Option.None => {{ return false; }} }}
    return true;
}}
"""
        write(root, f"part{module}/run.zeo", serialization + body + verification)
    main = "".join(f"use part{i};\nextern C fn manual_part{i}(seed: i32) -> i32;\n" for i in range(modules)) + prelude()
    variants = ["generic", "concrete", "dynamic", "manual", "serializer"]
    for variant in variants:
        main += f"fn run_{variant}(seed: i32, rounds: i32) -> i32 {{\n    var sum: i32 = 0;\n    var round: i32 = 0;\n    while round < rounds {{\n"
        for module in range(modules):
            call = f"manual_part{module}(intrinsic.num.wrapping_add(seed, round))" if variant == "manual" else f"part{module}.run_{variant}(intrinsic.num.wrapping_add(seed, round))"
            statement = f"sum = intrinsic.num.wrapping_add(sum, {call});"
            main += f"        unsafe {{ {statement} }}\n" if variant == "manual" else f"        {statement}\n"
        main += "        round = intrinsic.num.wrapping_add(round, 1);\n    }\n    return sum;\n}\n"
    main += "extern C fn bench_variant() -> i32;\nfn main() -> i32 {\n    var seed: i32; var rounds: i32; var variant: i32;\n    unsafe { seed = bench_seed(); rounds = bench_rounds(); variant = bench_variant(); bench_begin(); }\n    var result: i32;\n"
    for index, variant in enumerate(variants):
        main += ("    if" if index == 0 else "    else if") + f" variant == {index} {{ result = run_{variant}(seed, rounds); }}\n"
    main += "    else { return 2; }\n    unsafe { return bench_end(result); }\n}\n"
    checks = "".join(f"    if !part{module}.verify({seed}) {{ return 3; }}\n" for module in range(modules) for seed in [0, 255, 999])
    main = main.replace("    unsafe { seed =", checks + "    unsafe { seed =")
    write(root, "main.zeo", main)
    manual = '#include "manual.h"\nstatic int32_t first(const void *p) { return bench_first_impl(p); }\nstatic int32_t second(const void *p) { return bench_second_impl(p); }\nstatic const BenchTable first_table = {first}, second_table = {second};\n'
    for module in range(modules):
        manual += f"int32_t manual_part{module}(int32_t seed) {{ int32_t value = seed % 1000 + {module}; BenchView view = {{ &value, seed % 2 == 0 ? &first_table : &second_table }}; return bench_consume(view); }}\n"
    write(root, "baseline.c", manual)
    return {"variants": {"0": "generic", "1": "concrete", "2": "dynamic", "3": "manual", "4": "container_serializer"},
            "wire_format": "little-endian u32 fields in schema order; rolling byte hash base 31",
            "handwritten_templates": [],
            "edits": {
                "private": [{"file": "part0/types.zeo", "before": "return (*value).value;", "after": "return intrinsic.num.wrapping_add((*value).value, 0);"}],
                "generic": [{"file": "part0/dispatch.zeo", "before": "fn generic<T: Read>(value: &T) -> i32 { return value.read(); }", "after": "fn generic<T: Read>(value: &T) -> i32 { return intrinsic.num.wrapping_add(value.read(), 0); }"}],
                "comptime": [{"file": "part0/types.zeo", "before": "f0: u32", "after": "f0: u31"},
                             {"file": "part0/run.zeo", "before": "fn get0(value: &Packet) -> u32", "after": "fn get0(value: &Packet) -> u31"},
                             {"file": "part0/run.zeo", "before": "f0: intrinsic.num.assert_exact(u32, seed", "after": "f0: intrinsic.num.assert_exact(u31, seed", "count": 2},
                             {"file": "part0/run.zeo", "before": "f0: intrinsic.num.assert_exact(u32, (seed", "after": "f0: intrinsic.num.assert_exact(u31, (seed", "count": 2}]
            }}
