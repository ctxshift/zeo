import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

// Linking an exported Wasm function as this import checks its complete type.
const verifier = new WebAssembly.Module(Uint8Array.of(
    0x00, 0x61, 0x73, 0x6d, 1, 0, 0, 0, // Magic and version
    1, 5, 1, 0x60, 0, 1, 0x7f, // Type 0: () -> i32
    2, 16, 1, 3, 0x7a, 0x65, 0x6f, // Import section, module "zeo"
    8, 0x65, 0x78, 0x65, 0x72, 0x63, 0x69, 0x73, 0x65, 0, 0, // "exercise", function of type 0
));

const module = new WebAssembly.Module(readFileSync(process.argv[2]));
const { exercise } = new WebAssembly.Instance(module).exports;
assert.ok(typeof exercise === "function", "missing exercise function export");
new WebAssembly.Instance(verifier, { zeo: { exercise } });
assert.equal(exercise(), 42);
