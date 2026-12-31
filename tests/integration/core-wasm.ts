import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const valueTypes = { i32: 0x7f, i64: 0x7e, f32: 0x7d, f64: 0x7c, v128: 0x7b } as const;
type ValueType = keyof typeof valueTypes;

export function coreModule(path: string): WebAssembly.Module {
    return new WebAssembly.Module(readFileSync(path));
}

export function typedExport(
    instance: WebAssembly.Instance,
    name: string,
    parameters: ValueType[],
    results: ValueType[],
): CallableFunction {
    const value = instance.exports[name];
    assert.equal(typeof value, "function", `missing Wasm function ${name}`);

    // Linking to a typed import checks the signature even when JS could coerce a call.
    const signature = [
        1,
        0x60,
        parameters.length,
        ...parameters.map((type) => valueTypes[type]),
        results.length,
        ...results.map((type) => valueTypes[type]),
    ];
    const imports = [1, 1, 0x6d, 1, 0x66, 0, 0]; // One function import, m.f, with type 0.
    const verifier = new WebAssembly.Module(
        Uint8Array.of(
            0,
            0x61,
            0x73,
            0x6d,
            1,
            0,
            0,
            0,
            1,
            signature.length,
            ...signature,
            2,
            imports.length,
            ...imports,
        ),
    );
    new WebAssembly.Instance(verifier, { m: { f: value } });
    return value as CallableFunction;
}
