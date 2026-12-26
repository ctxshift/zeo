import { readFileSync } from "node:fs";
import { join } from "node:path";
import { mainSource } from "./source.ts";
import type { Writer } from "./source.ts";

export function instructions(module: number, size: number): number[][] {
    const result = [[5, 0], [2], [1, module % 127], [3], [6, 0]];
    for (let step = 0; step < size; step++) {
        result.push([7, 0], [1, 3 + 2 * ((module + step) % 7)], [4],
            [1, 1 + (module * 7 + step * 3) % 97], [3], [6, 0]);
    }
    return [...result, [7, 0], [8, 0], [0]];
}

export function generate(write: Writer, modules: number, size: number) {
    const length = 13 + 10 * size;
    const template = readFileSync(join(import.meta.dirname, "../templates/vm.zeo"), "utf8")
        .replaceAll("\r\n", "\n").replaceAll("@LENGTH@", String(length));
    const errors: [number[], string][] = [
        [[255], "Opcode"], [[1], "Truncated"], [[3], "Stack"],
        [[2, 2, 2, 2, 2], "Stack"], [[7, 0], "Allocation"],
        [[5, 8], "Address"], [[5, 0, 5, 0], "Allocation"],
        [[5, 0, 2, 0], "Leak"], [[2], "Halt"], [[2, 0, 0], "Halt"],
    ];
    const state = "State { cells: [0; 8], allocated: [false; 8], stack: [0; 4], sp: 0 }";
    let checks = "";
    for (let module = 0; module < modules; module++) {
        write(`part${module}/engine.zeo`, template);
        const values = instructions(module, size).map(instruction => `        ${instruction.join(", ")},`).join("\n");
        let code = `pub fn run(seed: i32) -> i32 {
    const code: [u8; ${length}] = [
${values}
    ];
    var state = ${state};
    match execute(&code, ${length}, seed % 1000, &mut state) {
        Result.Ok(value) => { return value; }
        Result.Err(error) => { return -1000000; }
    }
}
pub fn verify() -> bool {
`;
        for (const [data, error] of errors) {
            code += `    { var code: [u8; ${length}] = [0; ${length}];\n`;
            for (const [index, value] of data.entries()) code += `      code[${index}] = ${value};\n`;
            code += `      var state = ${state};
      match execute(&code, ${data.length}, 7, &mut state) {
          Result.Ok(value) => { return false; }
          Result.Err(error) => { match error { VmError.${error} => {} _ => { return false; } } }
      }
    }
`;
        }
        code += "    return true;\n}\n";
        write(`part${module}/run.zeo`, code);
        checks += `    if !part${module}.verify() { return 3; }\n`;
    }
    write("main.zeo", mainSource(modules).replace("    var seed: i32;", checks + "    var seed: i32;"));
    return {"bytecode_bytes_per_round": modules * length,
            "instructions_per_round": modules * (8 + size * 6), "negative_programs_per_module": errors.length,
            "guest_storage_per_call": {"i32_cells": 8, "allocation_bits_as_bools": 8, "i32_stack_slots": 4},
            "handwritten_templates": ["templates/vm.zeo"], "edits": {
                "private": [{"file": "part0/engine.zeo", "before": "intrinsic.num.wrapping_add(left, right)", "after": "intrinsic.num.wrapping_add(left, intrinsic.num.wrapping_add(right, 0))"}],
                "layout": [{"file": "part0/engine.zeo", "before": "sp: usize }", "after": "sp: usize, generation: i64 }"},
                           {"file": "part0/run.zeo", "before": "sp: 0 }", "after": "sp: 0, generation: 0 }", "count": errors.length + 1}]
            }};
}
