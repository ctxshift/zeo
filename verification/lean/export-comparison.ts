import assert from "node:assert/strict";
import { copyFileSync, readdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { entryPoint, exportModel, fixtureDir, stageLawInputs } from "./model-export.ts";

export const stress = () => {
    const arms = Array.from({ length: 20 }, (_, index) => {
        const value = index + 1;
        return `${value} if b => { ${value} }`;
    }).join("\n");
    const nested = (name: string, count: number) =>
        `fn ${name}(x: i32, b: bool) -> i32 { var n = x; if b { ${"n += 1; ".repeat(count)} } return n; }`;
    const guarded = `fn guarded(x: i8, b: bool) -> i8 { return match x {
${arms}
_ => { 0 } }; }`;
    const increment = `fn increment(x: i32) -> i32 { var n = x; ${"n += 1; ".repeat(1000)} return n; }`;
    return guarded + increment + nested("nested_short", 20) + nested("nested_long", 100) + `
fn main() -> i32 {
if guarded(20, true) != 20 || guarded(20, false) != 0 || guarded(21, true) != 0 { return 1; }
if increment(7) != 1007 { return 2; }
if nested_short(1, true) != 21 || nested_short(1, false) != 1 { return 3; }
if nested_long(1, true) != 101 || nested_long(1, false) != 1 { return 4; }
return 0; }
`;
};

function selectRoots(source: string, result: string, roots: string[]) {
    assert.ok(roots.length > 0, "No witness roots selected");
    assert.equal(new Set(roots).size, roots.length);
    const laws = roots.map(name => `[[law]]
id = "${name}"
source = "${source}"
function = "${name}"
parameters = []
result = "${result}"
mode = "conditional"
requires = "True"
ensures = "True"
`);
    return "schema = 1\n" + laws.join("\n");
}

export function exportWitnesses(zeo: string, directory: string, fixture: string) {
    const cwd = join(directory, "witnesses");
    const roots = Array.from(fixture.matchAll(/^fn ([a-z0-9_]+)\(\) -> i128 \{/gm), match => match[1]);
    const input = "input.zeo";
    stageLawInputs(cwd, input, fixture + entryPoint, selectRoots(input, "i128", roots));
    const { model, name, out } = exportModel(zeo, cwd, input, roots);
    const observer = readFileSync(join(fixtureDir, "PrintWitness.lean"), "utf8");
    const observations = roots.map(root => `  printWitness "${root}" ${name(root)}`).join("\n");
    writeFileSync(join(directory, "Witnesses.lean"), `${model}\n${observer}\ndef main : IO Unit := do\n${observations}\n`);
    copyFileSync(join(out, "manifest.json"), join(directory, "manifest.json"));
}

export function exportExitControl(zeo: string, directory: string, name: "Control" | "Stress", source: string) {
    const input = name === "Control" ? "export-control.zeo" : "Stress.zeo";
    const cwd = join(directory, name.toLowerCase());
    stageLawInputs(cwd, input, source, selectRoots(input, "i32", ["main"]));
    const model = exportModel(zeo, cwd, input, ["main"]);
    const success = `${model.name("main")} = .ok (Zeo.Word.ofInt (Zeo.IntType.i 32) 0)`;
    const check = name === "Control" ? `#guard decide (${success})` :
        `#eval show IO Unit from do\n  unless decide (${success}) do\n    throw (IO.userError "stress witness returned an unexpected outcome")`;
    writeFileSync(join(directory, name + ".lean"), `${model.model}\n${check}\n`);
}

export function exportComparison(zeo: string, directory: string) {
    assert.equal(readdirSync(directory).length, 0, "Comparison output directory must be empty");
    const control = readFileSync(join(fixtureDir, "export-control.zeo"), "utf8");
    const witnesses = readFileSync(join(fixtureDir, "witnesses.zeo"), "utf8");
    const stressSource = stress();
    writeFileSync(join(directory, "Stress.zeo"), stressSource);
    const failures: string[] = [];
    for (const [name, generate] of [
        ["witnesses", () => exportWitnesses(zeo, directory, witnesses)],
        ["control", () => exportExitControl(zeo, directory, "Control", control)],
        ["stress", () => exportExitControl(zeo, directory, "Stress", stressSource)],
    ] as const) {
        try {
            generate();
        } catch (error) {
            failures.push(`${name}: ${error instanceof Error ? error.message : error}`);
        }
    }
    if (failures.length) throw Error(failures.join("\n"));
}

if (import.meta.main) {
    try {
        const { values } = parseArgs({ options: { zeo: { type: "string" }, out: { type: "string" } } });
        if (!values.zeo || !values.out) throw Error("Usage: node export-comparison.ts --zeo PATH --out DIR");
        exportComparison(realpathSync(values.zeo), realpathSync(values.out));
    } catch (error) {
        console.error(error instanceof Error ? error.message : error);
        process.exitCode = 1;
    }
}
