import assert from "node:assert/strict";
import { mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { checkLeanVersion, packageDir, requireExit, run, runChecked } from "./check.ts";
import { fixtureDir, modelWorkspace } from "./model-export.ts";

const zeo = process.env.ZEO_TEST_COMPILER;
if (!zeo) throw Error("Set ZEO_TEST_COMPILER to the self-hosted Zeo executable");
const compiler = realpathSync(zeo);
const fixtures = join(fixtureDir, "enum-signature");
const source = readFileSync(join(fixtures, "operations.zeo"), "utf8");
const env = { ...process.env, ZEO_VERIFY_SEMANTICS: packageDir };

type Manifest = {
    laws: { id: string; theorem: string; witness_theorem: string }[];
    contracts: { kind: string; proof: string; theorem: string }[];
    types: { ty: { zeo: string; lean: string }; shape: {
        kind: string; variants: { name: string; lean_name: string; payload: null }[];
    } }[];
};

function verify(directory: string, action: "export" | "check", options: string[]) {
    const log = join(directory, action + ".log");
    const out = join(directory, action);
    const result = run([compiler, "verify", action, "input.zeo", ...options, "-o", out], directory, log, env, 240_000);
    requireExit(result, 0, log);
    const report = JSON.parse(readFileSync(join(out, "report.json"), "utf8"));
    assert.equal(report.state, action === "export" ? "exported" : "verified");
    return { report, out, manifest: JSON.parse(readFileSync(join(out, "manifest.json"), "utf8")) as Manifest };
}

function workspace() {
    const directory = modelWorkspace("lean-unit-enum-");
    checkLeanVersion(directory);
    writeFileSync(join(directory, "input.zeo"), source);
    mkdirSync(join(directory, "proofs"));
    return directory;
}

test("inline law keeps distinct enum types with the same variant names", () => {
    const directory = workspace();
    const { manifest, out } = verify(directory, "export", []);
    assert.equal(manifest.laws.length, 1);
    const [law] = manifest.laws;
    const enums = manifest.types.filter(type => type.shape.kind === "enum");
    assert.equal(enums.length, 2);
    assert.equal(new Set(enums.map(type => type.ty.lean)).size, 2);
    const variants = new Map(enums.map(type => [type.ty.zeo, type.shape.variants.map(variant => variant.name)]));
    assert.deepEqual(variants.get("input.zeo#Route"), ["Primary", "Alternate"]);
    assert.deepEqual(variants.get("input.zeo#Mode"), ["Alternate", "Primary"]);
    const obligations = readFileSync(join(out, "Obligations.lean"), "utf8");
    const route = enums.find(type => type.ty.zeo === "input.zeo#Route");
    assert.ok(route);
    assert.ok(obligations.includes(`(arg0 : ${route.ty.lean})`));
    writeFileSync(join(directory, "proofs", `law-${law.id}.lean`), "by intro route; cases route <;> rfl\n");
    writeFileSync(join(directory, "proofs", `law-${law.id}.witness.lean`), "⟨.variant_0, rfl⟩\n");
    const { report } = verify(directory, "check", ["--proofs", "proofs"]);
    for (const theorem of [law.theorem, law.witness_theorem]) {
        assert.ok(Object.hasOwn(report.theorem_axioms, theorem), theorem);
    }
});

test("native contract proves equality of enum arguments and results", () => {
    const directory = workspace();
    const options = ["--contracts", "--total"];
    const { manifest } = verify(directory, "export", options);
    assert.deepEqual(manifest.contracts.map(contract => contract.kind).sort(), ["requires_witness", "total_correctness"]);
    for (const contract of manifest.contracts) {
        const term = contract.kind === "requires_witness" ? "⟨.variant_1, trivial⟩" : "by intro route _; rfl";
        writeFileSync(join(directory, "proofs", contract.proof), term + "\n");
    }
    const { report } = verify(directory, "check", [...options, "--proofs", "proofs"]);
    for (const contract of manifest.contracts) {
        assert.ok(Object.hasOwn(report.theorem_axioms, contract.theorem), contract.theorem);
    }
});

test("native constructors and matches distinguish enums that share variant names", () => {
    const directory = modelWorkspace("native-unit-enum-");
    const { result, log } = runChecked(compiler, directory, source, "routes", join(packageDir, "../.."), `
    if mode_code(select_mode(keep_route(Route.Primary))) != 1 { return 1; }
    if mode_code(select_mode(keep_route(Route.Alternate))) != -1 { return 2; }
    return 0;
`);
    requireExit(result, 0, log);
});

test("native contract signatures reject payload-bearing enums", () => {
    const directory = modelWorkspace("lean-unit-enum-");
    const file = join(directory, "input.zeo");
    writeFileSync(file, `enum Payload { Empty, Value(i8) }
fn identity(value: Payload) -> Payload requires(true) { return value; }
fn main() -> i32 { return 0; }
`);
    const log = join(directory, "check.log");
    const result = run([compiler, "check", file], directory, log, env);
    requireExit(result, 1, log);
    assert.match(result.stderr, /contracts require scalar or unit enum parameters/);
});

test("contracts reject equality between distinct enum types", () => {
    const directory = modelWorkspace("lean-unit-enum-");
    const file = join(directory, "input.zeo");
    writeFileSync(file, `enum Route { Primary, Alternate }
enum Mode { Alternate, Primary }
fn compare(route: Route, mode: Mode) -> Route requires(route == mode) {
    return route;
}
fn main() -> i32 { return 0; }
`);
    const log = join(directory, "check.log");
    const result = run([compiler, "check", file], directory, log, env);
    requireExit(result, 1, log);
    assert.match(result.stderr, /unsupported operator or operand types in contract/);
});
