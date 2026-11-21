"""Bounded bytecode programs with explicitly managed guest cells."""
from pathlib import Path
from source import write, main_source

ROOT = Path(__file__).resolve().parent


def instructions(module, size):
    result = [[5, 0], [2], [1, module % 127], [3], [6, 0]]
    for step in range(size):
        result += [[7, 0], [1, 3 + 2 * ((module + step) % 7)], [4],
                   [1, 1 + (module * 7 + step * 3) % 97], [3], [6, 0]]
    return result + [[7, 0], [8, 0], [0]]


def generate(root, modules, size):
    length = 13 + 10 * size
    template = (ROOT / "templates/vm.zeo").read_text(encoding="utf-8").replace("@LENGTH@", str(length))
    errors = [([255], "Opcode"), ([1], "Truncated"), ([3], "Stack"),
              ([2, 2, 2, 2, 2], "Stack"), ([7, 0], "Allocation"),
              ([5, 8], "Address"), ([5, 0, 5, 0], "Allocation"),
              ([5, 0, 2, 0], "Leak"), ([2], "Halt"), ([2, 0, 0], "Halt")]
    state = "State { cells: [0; 8], allocated: [false; 8], stack: [0; 4], sp: 0 }"
    for module in range(modules):
        write(root, f"part{module}/engine.zeo", template)
        values = "\n".join("        " + ", ".join(map(str, instruction)) + "," for instruction in instructions(module, size))
        code = f"""pub fn run(seed: i32) -> i32 {{
    const code: [u8; {length}] = [
{values}
    ];
    var state = {state};
    match execute(&code, {length}, seed % 1000, &mut state) {{
        Result.Ok(value) => {{ return value; }}
        Result.Err(error) => {{ return -1000000; }}
    }}
}}
pub fn verify() -> bool {{
"""
        for data, error in errors:
            code += f"    {{ var code: [u8; {length}] = [0; {length}];\n"
            code += "".join(f"      code[{index}] = {value};\n" for index, value in enumerate(data))
            code += f"""      var state = {state};
      match execute(&code, {len(data)}, 7, &mut state) {{
          Result.Ok(value) => {{ return false; }}
          Result.Err(error) => {{ match error {{ VmError.{error} => {{}} _ => {{ return false; }} }} }}
      }}
    }}
"""
        code += "    return true;\n}\n"
        write(root, f"part{module}/run.zeo", code)
    checks = "".join(f"    if !part{module}.verify() {{ return 3; }}\n" for module in range(modules))
    write(root, "main.zeo", main_source(modules).replace("    var seed: i32;", checks + "    var seed: i32;"))
    return {"bytecode_bytes_per_round": modules * length,
            "instructions_per_round": modules * (8 + size * 6), "negative_programs_per_module": len(errors),
            "guest_storage_per_call": {"i32_cells": 8, "allocation_bits_as_bools": 8, "i32_stack_slots": 4},
            "handwritten_templates": ["templates/vm.zeo"], "edits": {
                "private": [{"file": "part0/engine.zeo", "before": "intrinsic.num.wrapping_add(left, right)", "after": "intrinsic.num.wrapping_add(left, intrinsic.num.wrapping_add(right, 0))"}],
                "layout": [{"file": "part0/engine.zeo", "before": "sp: usize }", "after": "sp: usize, generation: i64 }"},
                           {"file": "part0/run.zeo", "before": "sp: 0 }", "after": "sp: 0, generation: 0 }", "count": len(errors) + 1}]
            }}
