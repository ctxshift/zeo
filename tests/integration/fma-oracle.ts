import assert from "node:assert/strict";
import { compileDriver, succeed, type Context } from "./support.ts";
import { typedExport } from "./core-wasm.ts";

export type Format = 32 | 64;
type Triple = [bigint, bigint, bigint];
type Sample = { format: Format; input: Triple };
type Result = Sample & { expected: bigint };

const scratch = new DataView(new ArrayBuffer(8));

export function floatBits(format: Format, value: number): bigint {
    if (format === 32) {
        scratch.setFloat32(0, value, true);
        return BigInt(scratch.getUint32(0, true));
    }
    scratch.setFloat64(0, value, true);
    return scratch.getBigUint64(0, true);
}

export function floatValue(format: Format, bits: bigint): number {
    if (format === 32) {
        scratch.setUint32(0, Number(bits), true);
        return scratch.getFloat32(0, true);
    }
    scratch.setBigUint64(0, bits, true);
    return scratch.getFloat64(0, true);
}

export function randomBits(seed: bigint): () => bigint {
    let state = seed;
    return () => {
        state = BigInt.asUintN(64, state ^ (state << 13n));
        state ^= state >> 7n;
        state = BigInt.asUintN(64, state ^ (state << 17n));
        return state;
    };
}

export function nativeFma(context: Context, samples: Sample[]): Result[] {
    const ws = context.workspace();
    const driver = ws.write(
        "fma.c",
        String.raw`
#include <inttypes.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

int main(void) {
    unsigned width;
    uint64_t a, b, c;
    while (scanf("%u %" SCNx64 " %" SCNx64 " %" SCNx64, &width, &a, &b, &c) == 4) {
        uint64_t result;
        if (width == 32) {
            const uint32_t inputs[] = {(uint32_t)a, (uint32_t)b, (uint32_t)c};
            float x[3];
            memcpy(x, inputs, sizeof(x));
            float value = fmaf(x[0], x[1], x[2]);
            uint32_t bits;
            memcpy(&bits, &value, sizeof(bits));
            result = bits;
        } else if (width == 64) {
            const uint64_t inputs[] = {a, b, c};
            double x[3];
            memcpy(x, inputs, sizeof(x));
            double value = fma(x[0], x[1], x[2]);
            memcpy(&result, &value, sizeof(result));
        } else {
            return 2;
        }
        printf("%" PRIx64 "\n", result);
    }
    return feof(stdin) ? 0 : 3;
}
`,
    );
    compileDriver(context, ws, driver, ws.executable(), false, ["-lm"]);
    const input = samples
        .map(({ format, input }) => `${format} ${input.map((value) => value.toString(16)).join(" ")}\n`)
        .join("");
    const result = context.exec(ws.executable(), [], { cwd: ws.directory, input, runtime: true });
    succeed(result);
    const bits = result.stdout.trim().split(/\r?\n/);
    assert.equal(bits.length, samples.length, "native oracle must return one result per sample");
    return samples.map((sample, index) => ({ ...sample, expected: BigInt(`0x${bits[index]}`) }));
}

function fmaBits(instance: WebAssembly.Instance, name: string, format: Format) {
    const wide = format === 64;
    const fn = typedExport(
        instance,
        name,
        wide ? ["f64", "f64", "f64"] : ["f32", "f32", "f32"],
        wide ? ["f64"] : ["f32"],
    );
    const f = wide ? 0x7c : 0x7d;
    const i = wide ? 0x7e : 0x7f;
    const fromBits = wide ? 0xbf : 0xbe;
    const toBits = wide ? 0xbd : 0xbc;
    // Reinterpret inside Wasm so JavaScript's floating-point call ABI cannot change the NaN bits.
    const instructions = [0, 0x20, 0, fromBits, 0x20, 1, fromBits, 0x20, 2, fromBits, 0x10, 0, toBits, 0x0b];
    const module = new WebAssembly.Module(
        Uint8Array.of(
            0,
            97,
            115,
            109,
            1,
            0,
            0,
            0,
            1,
            15,
            2,
            0x60,
            3,
            f,
            f,
            f,
            1,
            f,
            0x60,
            3,
            i,
            i,
            i,
            1,
            i,
            2,
            7,
            1,
            1,
            0x6d,
            1,
            0x66,
            0,
            0,
            3,
            2,
            1,
            1,
            7,
            5,
            1,
            1,
            0x62,
            0,
            1,
            10,
            instructions.length + 2,
            1,
            instructions.length,
            ...instructions,
        ),
    );
    const bits = new WebAssembly.Instance(module, { m: { f: fn } }).exports.b as CallableFunction;
    return (input: Triple): bigint =>
        wide ? BigInt.asUintN(64, bits(...input)) : BigInt(bits(...input.map(Number)) >>> 0);
}

export function checkFma(
    instance: WebAssembly.Instance,
    names: Record<Format, string>,
    results: Result[],
    quietNaN: boolean,
    build: string,
): void {
    const calls = { 32: fmaBits(instance, names[32], 32), 64: fmaBits(instance, names[64], 64) };
    for (const { format, input, expected } of results) {
        const actual = calls[format](input);
        const diagnostic = `${build} ${names[format]}(${input.map((value) => value.toString(16))})`;
        if (Number.isNaN(floatValue(format, expected))) {
            assert.ok(Number.isNaN(floatValue(format, actual)), diagnostic);
            const quietBit = 1n << (format === 32 ? 22n : 51n);
            if (quietNaN) assert.notEqual(actual & quietBit, 0n, diagnostic);
        } else {
            assert.equal(actual, expected, diagnostic);
        }
    }
}
