import assert from "node:assert/strict";
import { existsSync, renameSync, writeFileSync } from "node:fs";
import { array, includes } from "../cli/support.ts";
import {
    assertDigestLength, bumpFixture, bumpLaws, bumpSource, byteOffset, copyProofs, failed, fixtureText, leanFixture,
    nativePointerBits, noLean, pathWithoutLean, record, report, run, subWorkspace, suffix, verify, verifyArgs, windows,
    type Cases, type Selector, type Workspace,
} from "./support.ts";

const contracts = leanFixture("native-contracts/input.zeo");
const backendSource = leanFixture("backend/input.zeo");
const translationLaws = `
schema = 1
[[law]]
id = "route"
source = "input.zeo"
function = "route"
parameters = [{name = "x", type = "i3"}, {name = "flag", type = "bool"}, {name = "mode", type = "u2"}]
result = "i3"
mode = "conditional"
requires = "True"
ensures = "True"
`;

function verifyContracts(ws: Workspace, action: string, output: string, ...args: string[]) {
    return ws.zeo([...verifyArgs(action, "input.zeo", output, ["--contracts"]), ...args], { env: ws.lean ? undefined : noLean });
}

function sharedLibraryFixture(ws: Workspace) {
    for (const file of ["package.toml", "src/app/input.zeo"]) {
        ws.write(file, leanFixture(`shared-library/${file}`));
    }
    const graph = JSON.parse(run(ws.zeo(["check", "package.toml", "--target", "lib", "--emit-graph=json"])).stdout);
    const module = graph.targets[0].entry;
    assert.equal(typeof module, "string");
    ws.write("laws.toml", `schema = 1
[[law]]
id = "done"
source = "${module}/input.zeo"
function = "done"
parameters = []
result = "void"
mode = "total"
requires = "True"
ensures = "result = ()"
`);
    copyProofs(ws, "shared-library");
}

function rejectsCallerPlaceholder(ws: Workspace, term: string) {
    copyProofs(ws, "native-contracts");
    const call = ws.files("proofs").filter(name => name.endsWith("_call0.lean"));
    assert.ok(call.length > 0);
    for (const name of call) ws.write(`proofs/${name}`, term);
    ws.source(contracts);
    failed(ws, "out", verifyContracts(ws, "check", "out"), "verification terms cannot use sorry, admit or sorryAx");
    const localized = report(ws, "out", "failed").failure.diagnostics.filter(item => item.primary != null);
    assert.equal(localized.length, 1);
    assert.equal(localized[0].message, "unresolved caller precondition for 'guarded' calling 'input.zeo#positive'");
    const { path, line, column } = localized[0].primary;
    assert.deepEqual({ path, line, column }, { path: "input.zeo", line: 25, column: 16 });
}

export const liveExports = {
    native_contract_observer_preserves_a_checked_failure_in_a_call_argument(ws) {
        ws.source(`
fn positive(value: i32) -> i32 requires(value > 0) { return value; }
fn trapped(value: i32) -> i32 {
    const values: [i32; 2] = [positive(value / 0), 0];
    return values[1];
}
fn main() -> i32 { return 0; }
`);
        const positive = "contract-696e7075742e7a656f_706f736974697665_requires.lean";
        ws.write(`proofs/${positive}`, leanFixture(`native-contracts/proofs/${positive}`));
        ws.write("proofs/contract-696e7075742e7a656f_74726170706564_call0.lean", `
by
  intro value _
  have zero : toInt (Word.ofInt (IntType.i 32) 0) = 0 := by decide
  have traps : ZeoGenerated.fn_696e7075742e7a656f_74726170706564_.contractCall0 value =
      .failed .divisionByZero := by
    simp [zeo_model, Word.binary, zero]
  rw [traps]
  exact fun impossible => nomatch impossible
`);
        run(verifyContracts(ws, "check", "out"));
        assert.equal(Object.keys(report(ws, "out", "verified").theorem_axioms).length, 2);
    },

    legacy_laws_can_match_every_checked_failure_explicitly(ws) {
        ws.source("fn main() -> i32 { return 0; }");
        ws.write("laws.toml", `
schema = 1
[[law]]
id = "categorized"
source = "input.zeo"
function = "main"
parameters = []
result = "i32"
mode = "total"
requires = "True"
ensures = '''
match ZeoGenerated.fn_696e7075742e7a656f_6d61696e_ with
| .ok value => value = result
| .failed .integerOverflow | .failed .divisionByZero
| .failed .invalidShiftCount | .failed .numericConversionFailed => False
| .failed .arrayIndexOutOfBounds | .failed .sliceIndexOutOfBounds
| .failed .subsliceOutOfBounds => False'''
`);
        ws.write("proofs/law-categorized.lean", "by rintro ⟨⟩ _; exact ⟨_, rfl, rfl⟩");
        ws.write("proofs/law-categorized.witness.lean", "True.intro");
        run(verify(ws, "check", "input.zeo", "out"));
        assert.equal(Object.keys(report(ws, "out", "verified").theorem_axioms).length, 2);
    },

    native_contract_rejects_sorry_at_the_guarded_call(ws) {
        rejectsCallerPlaceholder(ws, "by sorry");
    },

    native_contract_rejects_padded_sorry_at_the_guarded_call(ws) {
        rejectsCallerPlaceholder(ws, "by\n  -- an incomplete proof for a caller precondition is not a valid proof of this proposition\n  sorry");
    },

    native_contracts_check_real_proofs_and_reject_unresolved_obligations(ws) {
        copyProofs(ws, "native-contracts");
        ws.source(contracts);
        run(verifyContracts(ws, "check", "conditional"));
        const conditional = report(ws, "conditional", "verified");
        assert.equal(Object.keys(conditional.theorem_axioms).length, 7);
        assert.deepEqual(conditional.translation_theorem_axioms, {});
        failed(ws, "total-fails", verifyContracts(ws, "check", "total-fails", "--total"),
            "unresolved successful execution satisfying ensures for 'bump'");

        const total = contracts.replaceAll("\r\n", "\n").replace(
            "fn bump(value: i32) -> i32 ensures(result == value + 1) {\n    return value + 1;\n}\n", "");
        assert.ok(!total.includes("fn bump("));
        ws.source(total);
        run(verifyContracts(ws, "check", "total", "--total"));
        const checked = report(ws, "total", "verified");
        assert.equal(checked.inputs.contract_mode, "total");
        assert.equal(Object.keys(checked.theorem_axioms).length, 5);

        for (const [from, to, diagnostic] of [
            ["return value + 1;", "return value + 2;", "unresolved ensures on successful returns for 'bump'"],
            ["requires(value > 0)", "requires(value > 2_147_483_647)", "unresolved requires must admit an input for 'positive'"],
            ["if value > 0 {", "if value >= 0 {", "unresolved caller precondition for 'guarded' calling 'input.zeo#positive'"],
        ]) {
            ws.source(contracts.replaceAll(from, to));
            failed(ws, "negative", verifyContracts(ws, "check", "negative"), diagnostic);
            if (from.startsWith("if ")) {
                const localized = report(ws, "negative", "failed").failure.diagnostics
                    .filter(item => item.primary != null).map(item => item.message);
                assert.deepEqual(localized, [diagnostic]);
            }
        }
    },

    reports_c_translation_separately_from_both_lean_audits(ws) {
        bumpFixture(ws);
        run(verify(ws, "check", "input.zeo", "out", ["--validate-c"]));
        const data = report(ws, "out", "verified");
        assert.equal(Object.keys(data.theorem_axioms).length, 2);
        assert.equal(Object.keys(data.translation_theorem_axioms).length, 1);
        assert.equal(data.inputs.c_translation_validation.covered[0].inputs_checked, 256);
    },

    backend_accepts_current_source_candidates_and_rejects_stale_ones(ws) {
        const source = "fn mix(x: u32) -> u32 { return x; }\nfn main() -> i32 { return 0; }\n";
        ws.source(source);
        ws.write("laws.toml", `schema = 1
[[law]]
id = "mix"
source = "input.zeo"
function = "mix"
parameters = [{ name = "x", type = "u32" }]
result = "u32"
mode = "total"
requires = "True"
ensures = "True"
`);
        run(verify(ws, "suggest", "input.zeo", "suggestions"));
        renameSync(ws.path("suggestions/candidates"), ws.path("proofs"));
        run(verify(ws, "check", "input.zeo", "ordinary"));
        const ordinary = report(ws, "ordinary", "verified");
        const check = () => verify(ws, "check", "input.zeo", "backend", ["--prove-backend"]);
        run(check());
        const backend = report(ws, "backend", "verified");
        assert.deepEqual(backend.theorem_axioms, ordinary.theorem_axioms);
        assert.equal(Object.keys(backend.backend_theorem_axioms).length, 2);
        assert.equal(backend.inputs.backend_preservation.artifact_bytes, 3);
        ws.source(source.replace("return x;", "return x ^ 1;"));
        failed(ws, "backend", check(), "stale candidate");
    },

    proves_exact_x86_64_bytes_and_rejects_mutated_instruction(ws) {
        ws.source(backendSource);
        ws.write("laws.toml", leanFixture("backend/laws.toml"));
        copyProofs(ws, "backend");
        run(verify(ws, "check", "input.zeo", "out", ["--prove-backend"]));
        const data = report(ws, "out", "verified");
        const evidence = data.inputs.backend_preservation;
        assert.equal(evidence.function.declaration, "mix");
        assert.equal(evidence.input_bits, 32);
        assert.equal(evidence.artifact_bytes, 18);
        assert.equal(Object.keys(data.backend_theorem_axioms).length, 2);
        assert.equal(Object.keys(data.theorem_axioms).length, 2);
        assert.deepEqual(data.translation_theorem_axioms, {});
        assert.equal(data.inputs.c_translation_validation ?? null, null);
        assert.equal(Object.keys(evidence.artifact_sha256).length, 4);
        for (const [name, digest] of Object.entries(evidence.artifact_sha256)) {
            assert.equal(digest, ws.sha256(`out/${name}`));
        }
        const bytes = ws.bytes("out/Function.x64.bin");
        assert.deepEqual([...bytes], [
            0x89, 0xc8, 0x25, 0x00, 0xff, 0xff, 0xff, 0x0d, 0x12, 0x00, 0x00, 0x00, 0x35, 0x00, 0x00, 0x00, 0x80, 0xc3,
        ]);
        const replay = () => verify(ws, "check", "input.zeo", "replay", ["--prove-backend", "--backend-input", "supplied.bin"]);
        writeFileSync(ws.path("supplied.bin"), bytes);
        run(replay());
        assert.deepEqual(report(ws, "replay", "verified").inputs.backend_preservation, evidence);

        bytes[2] = 0x35; // XOR EAX, imm32 in place of AND EAX, imm32.
        writeFileSync(ws.path("supplied.bin"), bytes);
        failed(ws, "replay", replay(), "Lean BackendProofs.lean failed");
        assert.equal(report(ws, "replay", "failed").backend_theorem_axioms ?? null, null);
    },

    checks_shared_library_targets_to_a_directory(ws) {
        sharedLibraryFixture(ws);
        run(verify(ws, "check", "package.toml", "out", ["--target", "lib"]));
        const data = report(ws, "out", "verified");
        assert.equal(data.inputs.target_name, "lib");
        assert.equal(array(data.inputs.proofs).length, 2);
    },

    rejects_axioms_reachable_only_through_theorem_types(ws) {
        sharedLibraryFixture(ws);
        ws.write("laws.toml", ws.read("laws.toml").replace("result = ()",
            "let hidden : (2 : Nat) = 2 := (by native_decide); hidden = hidden"));
        failed(ws, "out", verify(ws, "check", "package.toml", "out"), "depends on forbidden axiom");
    },

    certifies_actual_exports_and_rejects_semantic_mutations(ws) {
        bumpFixture(ws);
        ws.source(leanFixture("checked-ir.zeo"));
        ws.write("laws.toml", translationLaws);
        ws.write("proofs/law-route.lean", "by\n  intro args result allowed computed\n  exact True.intro\n");
        ws.write("proofs/law-route.witness.lean",
            "⟨⟨Word.ofInt (IntType.i 3) 0, false, Word.ofInt (IntType.u 2) 0⟩, True.intro⟩\n");
        run(verify(ws, "check", "input.zeo", "out"));
        const evidence = report(ws, "out", "verified");
        const named = (name: string) => {
            const entry = evidence.inputs.functions.find(item => item.selector.declaration === name);
            assert.ok(entry, `missing function ${name}`);
            return entry;
        };
        const covered = array(evidence.inputs.translation_validation.covered);
        const audited = record(evidence.translation_theorem_axioms);
        assert.equal(Object.keys(audited).length, 8);
        for (const entry of covered) {
            const theorem = record(entry).theorem;
            assert.ok(typeof theorem === "string");
            assert.ok(Object.hasOwn(audited, theorem));
        }

        const compile = (module: string, expected = 0) =>
            run(ws.compileLean(["-o", `${module}.olean`, `${module}.lean`], "out"), expected);
        for (const module of [
            "Zeo/Outcome", "Zeo/Eval", "Zeo/Integer", "Zeo/Law", "Zeo/Loop", "Zeo/Memory",
            "Zeo/Recursion", "Zeo/Sequence", "Zeo", "Zeo/CheckedIR",
        ]) {
            ws.write(`out/${module}.lean`, fixtureText(`verification/lean/${module}.lean`));
            compile(module);
        }
        compile("CheckedIR");
        const model = ws.read("out/Model.lean");
        const proofs = ws.read("out/EquivalenceProofs.lean");
        const replaceOnce = (source: string, from: string, to: string) => {
            assert.equal(source.split(from).length - 1, 1, `mutation target ${from}`);
            return source.replace(from, to);
        };
        const guarded = named("guarded").lean_name;
        // Drop the guard's write by passing the unchanged branch's slot to the same continuation.
        const calls = model.split(/\r?\n/).map(line => line.trim().split(/ +/))
            .filter(([callee]) => callee.startsWith(guarded + "_step"));
        const writes = calls.filter(args => args[4]?.startsWith("_value") &&
            calls.some(other => other[0] === args[0] && other[2] === args[2] &&
                other[3] === args[3] && other[4]?.startsWith("_slot")));
        assert.equal(writes.length, 1, "expected one updated guard continuation");
        const [callee, result, first, second, updated] = writes[0];
        const unchanged = calls.filter(args => args[0] === callee && args[2] === first &&
            args[3] === second && args[4]?.startsWith("_slot"));
        assert.equal(unchanged.length, 1, "expected one unchanged guard continuation");
        const prefix = [callee, result, first, second].join(" ") + " ";
        const oldCallee = `bind (${named("lower").lean_name} `;
        includes(model, oldCallee);
        const mutations = [
            ["route", "7 true 0",
                replaceOnce(model, "Zeo.Word.lt ", "unsignedLt ").replace("import Zeo\n",
                    "import Zeo\ndef unsignedLt {t : Zeo.IntType} (a b : Zeo.Word t) : Bool :=\n  a.bits.toNat < b.bits.toNat\n")],
            ["choose", "0 true", model.replace(oldCallee, `bind (${named("upper").lean_name} `)],
            ["guarded", "0 true", replaceOnce(model, `  ${guarded}_step2 _arg0 _arg1\n`,
                `  if _arg1 then .ok _arg0 else ${guarded}_step2 _arg0 _arg1\n`)],
            ["guarded", "0 true", replaceOnce(model, prefix + updated, prefix + unchanged[0][4])],
            ["ordered", "0", replaceOnce(model, "Zeo.Word.binary .trap .div ", "wrongFailure ").replace("import Zeo\n",
                "import Zeo\ndef wrongFailure {t : Zeo.IntType} (_ _ : Zeo.Word t) : Zeo.Outcome (Zeo.Word t) :=\n  .failed .integerOverflow\n")],
        ];
        for (const [name, witness, mutated] of mutations) {
            ws.write("out/Model.lean", mutated);
            assert.notEqual(ws.sha256("out/Model.lean"), evidence.inputs.model_sha256);
            compile("Model");
            compile("Equivalence");
            const index = named(name).checked_index;
            assert.ok(Number.isInteger(index));
            ws.write("out/Counterexample.lean", `import Equivalence
example : ¬ ZeoEquivalence.f_${index} := by
  intro agreement
  exact (of_decide_eq_false rfl) (agreement ${witness})
`);
            compile("Counterexample");
            const line = proofs.split(/\r?\n/).findIndex(text => text.startsWith(`theorem ZeoEquivalenceProofs.f_${index} :`)) + 1;
            assert.ok(line > 0, `missing equivalence theorem ${index}`);
            includes(compile("EquivalenceProofs", 1).stdout, `EquivalenceProofs.lean:${line}:`);
        }

        ws.write("out/Model.lean", model);
        compile("Model");
        const ir = ws.read("out/CheckedIR.lean");
        ws.write("out/CheckedIR.lean",
            replaceOnce(ir, `(.binary .shl (some ⟨${nativePointerBits}, false⟩)`, "(.binary .shl (some ⟨31, false⟩)"));
        assert.notEqual(ws.sha256("out/CheckedIR.lean"), evidence.inputs.translation_validation.artifact_sha256["CheckedIR.lean"]);
        compile("CheckedIR");
        compile("Equivalence");
        const index = named("pointer_width").checked_index;
        assert.ok(Number.isInteger(index));
        ws.write("out/Counterexample.lean", `import Equivalence
example : ¬ ZeoEquivalence.f_${index} := by unfold ZeoEquivalence.f_${index}; decide +kernel
`);
        compile("Counterexample");
        includes(compile("EquivalenceProofs", 1).stdout, "EquivalenceProofs.lean:");
    },
} satisfies Cases;

export const exports = {
    native_contracts_export_with_source_locations_and_without_lean(ws) {
        ws.source(contracts);
        run(verifyContracts(ws, "export", "out"));
        const data = report(ws, "out", "exported");
        assert.equal(data.inputs.contract_mode, "conditional");
        assert.deepEqual(data.inputs.laws, []);
        assert.equal(data.used_axioms ?? null, null);
        const entries = data.inputs.contracts;
        assert.equal(array(entries).length, 7);
        const call = entries.find((entry: { kind: string }) => entry.kind === "caller_precondition");
        assert.ok(call, "missing caller precondition");
        assert.equal(call.selector.declaration, "guarded");
        assert.equal(call.callee.declaration, "positive");
        assert.equal(call.span.byte_start, byteOffset(contracts, "positive(value);"));
        const obligations = ws.read("out/Obligations.lean");
        includes(obligations, "≠ .unmet");
        includes(obligations, "| .failed _ => True");

        run(verifyContracts(ws, "export", "total", "--total"));
        const total = report(ws, "total", "exported");
        assert.equal(total.inputs.contract_mode, "total");
        assert.equal(array(total.inputs.contracts).length, 6);
        includes(ws.read("total/Obligations.lean"), "| .failed _ => False");
    },

    native_contracts_format_and_typecheck_without_lean(ws) {
        const check = () => ws.zeo(["check", "input.zeo"], { env: noLean });
        const fmt = (...args: string[]) => ws.zeo(["fmt", "input.zeo", ...args], { env: noLean });
        ws.source("fn main() ->i32 ensures (result == 0){return 0;}\n");
        run(fmt("--check"), 1);
        run(fmt());
        const formatted = ws.bytes("input.zeo");
        run(fmt("--check"));
        assert.deepEqual(ws.bytes("input.zeo"), formatted);
        run(check());
        for (const [source, diagnostic] of [
            ["fn main() -> i32 requires(result == 0) { return 0; }", "'result' is only available in ensures clauses"],
            ["fn f() -> void ensures(result == 0) {}", "'result' requires a non-void return type"],
            ["fn f(x: i32) -> i32 requires(x + 1) { return x; }", "contract predicate must be boolean"],
            ["fn f(x: i32) -> i32 ensures(result == local) { const local = x; return local; }",
                "contract references must name a parameter or the successful result"],
            ["fn f(x: i32) -> i32 requires(x == true) { return x; }", "unsupported operator or operand types"],
            ["fn f(x: i32) -> i32 requires(x > 0) requires(x < 10) { return x; }", "duplicate 'requires' clause"],
        ]) {
            ws.source(source.startsWith("fn main") ? source : `${source}\nfn main() -> i32 { return 0; }`);
            includes(run(check(), 1).stderr, diagnostic, source);
        }
        ws.source("fn requires(ensures: i32) -> i32 { return ensures; } fn main() -> i32 { return requires(0); }");
        run(check());
    },

    missing_native_proofs_point_to_their_source_clauses_and_calls(parent) {
        for (const [suffix, empty, line, column] of [
            ["call0.lean", false, 25, 16], ["706f736974697665_requires.lean", true, 19, 32],
        ] as const) {
            const ws = subWorkspace(parent, suffix);
            ws.source(contracts);
            copyProofs(ws, "native-contracts", suffix, empty);
            includes(run(verifyContracts(ws, "check", "out"), 1).stderr, `input.zeo:${line}:${column}:`);
            const checked = report(ws, "out", "failed");
            const primary = checked.failure.diagnostics[0].primary;
            assert.equal(primary.path, "input.zeo");
            assert.equal(primary.line, line);
            assert.equal(primary.column, column);
            assert.equal(checked.used_axioms ?? null, null);
        }
    },

    exports_checked_inputs_without_lean_and_distinguishes_failures(ws) {
        bumpFixture(ws);
        const env = { PATH: ws.path("empty-path") };
        const exported = run(verify(ws, "export", "input.zeo", "out", [], env));
        includes(exported.stdout, "exported (unchecked)");
        const data = report(ws, "out", "exported");
        assert.equal(data.lean ?? null, null);
        assert.equal(data.inputs.state, "exported");
        assert.equal(data.inputs.roots[0].source, "input.zeo");
        assert.equal(data.inputs.laws[0].id, "bump");
        assert.equal(data.inputs.laws[0].mode, "total");
        assert.equal(data.inputs.effective_profile.name, "iteration");
        assert.equal(data.inputs.effective_profile.optimized, true);
        assert.equal(data.inputs.configuration.settings.pointer_bits, nativePointerBits);
        assertDigestLength(data.inputs.zeo_executable_sha256);
        assert.equal(Object.keys(record(data.dependencies.embedded_modules)).length, 11);
        for (const file of ["Model.lean", "Obligations.lean", "manifest.json"]) {
            assert.ok(ws.isFile(`out/${file}`), file);
        }
        assert.ok(!existsSync(ws.path("out/Proofs.lean")));
        assert.ok(!existsSync(ws.path("out/.zeo-verify")));
        failed(ws, "out", verify(ws, "check", "input.zeo", "out", [], env), "Lean 4.24.0 is missing");

        const invalid = run(verify(ws, "export", "input.zeo", "unused", ["--runtime-checks", "maybe"]), 2);
        includes(invalid.stderr, "--runtime-checks expects on or off");
        assert.ok(!existsSync(ws.path("unused")));
        run(ws.zeo(["verify", "--help"]));
    },

    validates_current_emitted_c_and_rejects_stale_c_without_lean(ws) {
        bumpFixture(ws);
        run(ws.zeo(["emit-c", "input.zeo", "-o", "input.c", "--profile", "iteration"]));
        const exportC = (...args: string[]) => verify(ws, "export", "input.zeo", "out",
            ["--validate-c", "--c-input", "input.c", ...args], { PATH: ws.path("empty-path") });
        run(exportC());
        const data = report(ws, "out", "exported");
        assert.equal(data.lean ?? null, null);
        assert.equal(data.theorem_axioms ?? null, null);
        assert.equal(data.translation_theorem_axioms ?? null, null);
        const evidence = data.inputs.c_translation_validation;
        assert.equal(evidence.covered[0].function.declaration, "bump");
        assert.equal(evidence.covered[0].inputs_checked, 256);
        assert.equal(data.inputs.configuration.runtime_checks, true);
        assert.equal(data.inputs.effective_profile.name, "iteration");
        const current = ws.read("input.c");
        assert.deepEqual(ws.bytes("out/Emitted.c"), Buffer.from(current));
        assert.equal(evidence.c_sha256, ws.sha256("out/Emitted.c"));
        assert.equal(data.manifest_sha256, ws.sha256("out/manifest.json"));

        ws.write("input.c", current.replace("zeo_calculate(0,", "zeo_calculate(1,"));
        failed(ws, "out", exportC(), "outcome mismatch");
        ws.write("input.c", current);
        ws.source(bumpSource.replaceAll("return 0", "return 1"));
        failed(ws, "out", exportC(), "stale C validation artifact");
        failed(ws, "out", exportC("--runtime-checks", "off"), "runtime checks to be enabled");
    },

    backend_rejects_unsupported_inputs_before_lean(ws) {
        ws.source(backendSource);
        ws.write("laws.toml", leanFixture("backend/laws.toml"));
        copyProofs(ws, "backend");
        ws.mkdir("empty-path");
        const check = (...args: string[]) => verify(ws, "check", "input.zeo", "out",
            ["--prove-backend", ...args], { PATH: ws.path("empty-path") });
        for (const body of ["return x + 1;", "return x ^ x;", "const y: u32 = x; return y;",
            "if x == 0 { return 0; } return x;"]) {
            ws.source(backendSource.replaceAll("return ((x & 4294967040) | 18) ^ 2147483648;", body));
            failed(ws, "out", check(), "x86-64 backend supports only");
            assert.ok(!existsSync(ws.path("out/Function.x64.bin")));
        }
        const invalid = run(verify(ws, "export", "input.zeo", "unused", ["--prove-backend"]), 2);
        includes(invalid.stderr, "--prove-backend requires verify check");
        ws.source(backendSource);
        includes(run(check("--backend-input", "out/Function.x64.bin"), 1).stderr, "aliases verification output");
        failed(ws, "out", check(), "Lean 4.24.0 is missing");
    },

    exports_independent_coverage_and_binds_configuration(ws) {
        bumpFixture(ws);
        ws.source(leanFixture("checked-ir.zeo"));
        ws.write("laws.toml", `${translationLaws}
[[law]]
id = "wide"
source = "input.zeo"
function = "wide_caller"
parameters = []
result = "u16"
mode = "conditional"
requires = "True"
ensures = "True"
`);
        run(verify(ws, "export", "input.zeo", "out"));
        const first = report(ws, "out", "exported");
        const coverage = first.inputs.translation_validation;
        assert.equal(first.translation_theorem_axioms ?? null, null);
        assert.equal(array(coverage.covered).length, 8);
        assert.equal(coverage.covered[7].input_bits, 6);
        assert.equal(array(coverage.uncovered).length, 2);
        assert.equal(coverage.uncovered[0].function.declaration, "wide_input");
        assert.equal(coverage.uncovered[0].reason, "input width 16 exceeds 8-bit domain");
        assert.equal(coverage.uncovered[1].reason, "uncovered callee input.zeo#wide_input");
        for (const [name, digest] of Object.entries(record(coverage.artifact_sha256))) {
            assert.equal(ws.sha256(`out/${name}`), digest);
        }
        const ir = ws.read("out/CheckedIR.lean");
        assert.ok(ir.startsWith("import Zeo.CheckedIR\n"));
        includes(ir, `(some ⟨${nativePointerBits}, false⟩)`);
        run(verify(ws, "export", "input.zeo", "out", ["--profile", "shipping", "--runtime-checks", "on"]));
        const second = report(ws, "out", "exported");
        assert.equal(second.inputs.model_sha256, first.inputs.model_sha256);
        assert.deepEqual(second.inputs.translation_validation.artifact_sha256, coverage.artifact_sha256);
        assert.notEqual(second.manifest_sha256, first.manifest_sha256);
    },

    resolves_manifest_target_and_effective_checked_profile(ws) {
        bumpFixture(ws);
        ws.write("package.toml", `
manifest-version = 1
[package]
name = "verification-test"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
[targets.wasm]
kind = "shared-library"
platform = "wasm32-freestanding"
root-module = "app"
[profiles.iteration]
runtime-checks = false
`);
        ws.write("src/app/main.zeo",
            "use math; fn main() -> i32 { return 0; } fn bump(x: i8) -> i8 { return math.next(x); }");
        ws.write("src/math/increment.zeo", "pub fn next(x: i8) -> i8 { return x + 1; }");
        const graph = JSON.parse(run(ws.zeo(["check", "package.toml", "--target", "app", "--emit-graph=json"])).stdout);
        ws.write("laws.toml", bumpLaws.replaceAll("input.zeo", `${graph.targets[0].entry}/main.zeo`));
        const requiresChecks = "requires runtime checks to be enabled";
        const requiresNative = "requires the hosted native target";
        failed(ws, "out", verify(ws, "export", "package.toml", "out"), requiresChecks);

        run(verify(ws, "export", "package.toml", "out", ["--runtime-checks", "on"]));
        const data = report(ws, "out", "exported");
        assert.equal(data.inputs.target_name, "app");
        assert.equal(data.inputs.effective_profile.runtime_checks, true);
        assert.ok(data.inputs.functions.some(({ selector }: { selector: Selector }) =>
            selector.declaration === "next" && selector.source.endsWith(":math/increment.zeo")));

        const unchecked = verify(ws, "check", "package.toml", "out", ["--profile", "shipping", "--runtime-checks", "off"]);
        failed(ws, "out", unchecked, requiresChecks);
        const wasm = verify(ws, "export", "package.toml", "out", ["--runtime-checks", "on", "--target", "wasm"]);
        failed(ws, "out", wasm, requiresNative);
        const foreign = process.platform === "linux" ? "x86_64-windows" : "x86_64-linux";
        failed(ws, "out", verify(ws, "export", "input.zeo", "out", ["--native-target", foreign]), requiresNative);
    },

    ordinary_compiler_runs_without_a_lean_installation(ws) {
        bumpFixture(ws);
        ws.source("fn main() -> i32 { return 0; }");
        const env = { PATH: ws.path("empty-path") };
        run(ws.zeo(["check", "input.zeo"], { env }));
        run(ws.zeo(["emit-c", "input.zeo", "-o", "c"], { env }));
        const executable = ws.path("program" + suffix);
        run(ws.zeo(["build", "input.zeo", "-o", executable], { env: { PATH: pathWithoutLean() } }));
        run(ws.exec(executable));
    },

    exports_shared_library_targets_to_a_directory(ws) {
        sharedLibraryFixture(ws);
        ws.mkdir("empty-path");
        if (windows) {
            const build = (output: string) => ws.zeo(["build", "package.toml", "--target", "lib", "-o", output]);
            includes(run(build("native"), 1).stderr, "Windows shared-library output must use .dll");
            run(build("native.dll"));
            assert.ok(ws.isFile("native.dll"));
            assert.ok(ws.isFile("native.lib"));
        }
        run(verify(ws, "export", "package.toml", "out", ["--target", "lib"], { PATH: ws.path("empty-path") }));
        assert.equal(report(ws, "out", "exported").inputs.target_name, "lib");
        assert.ok(ws.isFile("out/Model.lean"));
    },
} satisfies Cases;
