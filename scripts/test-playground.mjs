import { examples } from "../site/playground-examples.mjs";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { compile, initSync, source_limit } from "../site/playground-assets/compiler.js";

const wasm = new URL("../site/playground-assets/compiler_bg.wasm", import.meta.url);
initSync({ module: readFileSync(wasm) });

const html = readFileSync(new URL("../site/playground.html", import.meta.url), "utf8").replaceAll("\r\n", "\n");
const [, maxLength, example] = html.match(/<textarea[^>]*maxlength="(\d+)"[^>]*>\n([\s\S]*?)<\/textarea>/);

function instantiate(source) {
    const module = new WebAssembly.Module(compile(source));
    assert.deepEqual(WebAssembly.Module.imports(module), []);
    return new WebAssembly.Instance(module, {}).exports;
}

function hasDiagnostic(pattern) {
    return (error) => typeof error === "string" && pattern.test(error);
}

function lineOf(src, needle) {
    const idx = src.indexOf(needle);
    assert.ok(idx >= 0, `Expected ${needle} in page example`);
    return src.slice(0, idx).split("\n").length;
}

test("compiles and runs the page example and an edit", () => {
    const program = instantiate(example);
    assert.equal(program.run(), 42);
    assert.equal(instantiate(example.replace("area(6, 7)", "area(8, 7)")).run(), 56);
    assert.throws(() => program.memory.grow(512), RangeError);
});

test("reports parser and checker diagnostics and accepts corrected source", () => {
    const mulLine = lineOf(example, "return width * height;");
    const callLine = lineOf(example, "area(6, 7)");
    assert.throws(() => compile(example.replace("return width * height;", "return width *;")),
        hasDiagnostic(new RegExp(`playground\\.zeo:${mulLine}:\\d+: error:`)));
    assert.throws(() => compile(example.replace("area(6, 7)", "area(true, 7)")),
        hasDiagnostic(new RegExp(`playground\\.zeo:${callLine}:\\d+: error:.*i32`)));
    assert.equal(instantiate(example).run(), 42);
});

test("requires a zero-argument i32 entry point and limits source bytes", () => {
    assert.throws(() => compile("export C fn run(x: i32) -> i32 { return x; }"),
        hasDiagnostic(/requires.*fn run\(\) -> i32/));
    assert.equal(Number(maxLength), source_limit());
    const overLimit = example + "// " + "é".repeat(source_limit() / 2);
    assert.throws(() => compile(overLimit), hasDiagnostic(/exceeds the .*byte limit/));
});

test("reports duplicate import aliases with their first declaration", () => {
    assert.throws(() => compile("use intrinsic;\nuse intrinsic;\n" + example),
        hasDiagnostic(/playground\.zeo:2:[^\n]*duplicate import alias[^\n]*E0202[\s\S]*first import alias declared here/));
});

test("blocks package and host imports", () => {
    assert.throws(() => compile("use std;\n" + example),
        hasDiagnostic(/only compiler intrinsic imports/));
    assert.throws(() => compile("extern C fn clock() -> i32;\n" + example),
        hasDiagnostic(/cannot import host functions/));
});

test("runs comptime evaluation and keeps guest runtime checks", () => {
    const result = instantiate(`
        use intrinsic;
        fn value() -> i32 { return 21 * 2; }
        export C fn run() -> i32 { return intrinsic.comptime.eval(value()); }
    `);
    assert.equal(result.run(), 42);
    const overflow = instantiate(`
        fn add(one: i32, two: i32) -> i32 { return one + two; }
        export C fn run() -> i32 { return add(2147483647, 1); }
    `);
    assert.throws(() => overflow.run(), WebAssembly.RuntimeError);
});

for (const { title, source, result } of examples) {
    test(title, () => assert.equal(instantiate(source).run(), result));
}
