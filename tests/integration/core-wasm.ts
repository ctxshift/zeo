import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const valueTypes = { i32: 0x7f, i64: 0x7e, f32: 0x7d, f64: 0x7c, v128: 0x7b } as const;
type ValueType = keyof typeof valueTypes;

export function coreModule(path: string): WebAssembly.Module {
    return new WebAssembly.Module(readFileSync(path));
}

type RustScalar = "i32" | "u32" | "i64" | "u64" | "f32" | "f64";
type WasmValue = number | bigint;
type WasmResult = WasmValue | undefined;
type WasmCall = (...args: WasmValue[]) => WasmResult;

export function wasmFunction(
    instance: WebAssembly.Instance,
    name: string,
    parameters: RustScalar[],
    results: RustScalar[],
): WasmCall {
    const wasmType = (type: RustScalar): ValueType =>
        type === "u32" ? "i32" : type === "u64" ? "i64" : type;
    const fn = typedExport(instance, name, parameters.map(wasmType), results.map(wasmType));
    return (...args) => {
        const values = parameters.map((type, i) =>
            type.endsWith("64") && type !== "f64" ? BigInt(args[i]) : Number(args[i]),
        );
        const value = fn(...values);
        if (results[0] === "u64") return BigInt.asUintN(64, value);
        if (results[0] === "u32") return value >>> 0;
        return value;
    };
}

export function invoke(fn: WasmCall, ...args: WasmValue[]) {
    try {
        return { value: fn(...args), trap: undefined };
    } catch (error) {
        if (!(error instanceof WebAssembly.RuntimeError)) throw error;
        return { trap: error };
    }
}

export function wasmResult(outcome: ReturnType<typeof invoke>): WasmResult {
    if (outcome.trap) throw outcome.trap;
    return outcome.value;
}

export function wasmEqual(actual: unknown, expected: unknown, message?: string): void {
    if (typeof actual === "bigint" && typeof expected === "number" && Number.isSafeInteger(expected)) {
        expected = BigInt(expected);
    }
    assert.deepEqual(actual, expected, message);
}

export function memoryExport(instance: WebAssembly.Instance, name: string): WebAssembly.Memory {
    const memory = instance.exports[name];
    assert.ok(memory instanceof WebAssembly.Memory, `missing Wasm memory ${name}`);
    return memory;
}

export function growMemory64(memory: WebAssembly.Memory, pages: bigint): bigint {
    const previous = Reflect.apply(memory.grow, memory, [pages]);
    assert.equal(typeof previous, "bigint");
    return previous;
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
