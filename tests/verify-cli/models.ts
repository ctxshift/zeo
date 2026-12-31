import assert from "node:assert/strict";
import { unlinkSync } from "node:fs";
import { array, includes } from "../cli/support.ts";
import {
    byteOffset, checkedNative, failed, fixtureSha256, fixtureText, report, run, verify, type Cases, type Workspace,
} from "./support.ts";

const parity = fixtureText("examples/verified-recursion/parity.zeo");
const parityLaws = fixtureText("examples/verified-recursion/laws.toml");
const count = fixtureText("examples/verified-loops/count.zeo");
const countLaws = fixtureText("examples/verified-loops/laws.toml");
const borrowUpdate = fixtureText("examples/verified-borrows/update.zeo");
const borrowLaws = fixtureText("examples/verified-borrows/laws.toml");
const search = fixtureText("examples/verified-sequences/search.zeo");
const searchLaws = fixtureText("examples/verified-sequences/laws.toml");
const sequenceLaw = `
schema = 1
[[law]]
id = "sequence"
source = "input.zeo"
function = "sequence"
parameters = []
result = "u8"
mode = "total"
requires = "True"
ensures = "toInt result = 17"
`;

function recursiveFixture(ws: Workspace) {
    ws.write("parity.zeo", parity);
    ws.write("laws.toml", parityLaws);
    for (const part of ["recursion.lean", "lean", "witness.lean"]) {
        const proof = `proofs/law-odd.${part}`;
        ws.write(proof, fixtureText(`examples/verified-recursion/${proof}`));
    }
}

function loopFixture(ws: Workspace) {
    ws.write("count.zeo", count);
    ws.write("laws.toml", countLaws);
    for (const part of ["loop.lean", "lean", "witness.lean"]) {
        const proof = `proofs/law-count.${part}`;
        ws.write(proof, fixtureText(`examples/verified-loops/${proof}`));
    }
}

function arrayFixture(ws: Workspace, source: string, roots: string[]) {
    ws.source(source);
    const [functions] = source.split("fn main()");
    ws.write("failure.zeo", `${functions}fn main() -> i32 { _ = first_failure(); return 0; }`);
    let laws = "schema = 1\n";
    for (const name of roots) {
        const failure = name === "first_failure";
        const mode = failure ? "conditional" : "total";
        laws += `
[[law]]
id = "${name}"
source = "input.zeo"
function = "${name}"
parameters = []
result = "u8"
mode = "${mode}"
requires = "True"
ensures = "toInt result = 17"

`;
        const property = failure
            ? "by\n  rintro ⟨⟩ result _ returned\n  change Outcome.failed .arrayIndexOutOfBounds = .ok result at returned\n  cases returned"
            : "by rintro ⟨⟩ _; exact ⟨Word.ofInt _ 17, rfl, rfl⟩";
        ws.write(`proofs/law-${name}.lean`, property);
        ws.write(`proofs/law-${name}.witness.lean`, "True.intro");
    }
    ws.write("laws.toml", laws);
}

function largeArrayFixture(ws: Workspace) {
    const literals = [256, 2048].map(length => {
        const items = Array(length).fill("17").join(", ");
        return `fn literal_${length}() -> u8 { const a: [u8; ${length}] = [${items}]; return a[0]; }\n`;
    });
    const items = Array(32).fill("0");
    items[15] = "if true { n = 17; n } else { 0 }";
    items[16] = "if true { n += 1; n } else { 0 }";
    const ordered = items.join(", ");
    items[15] = "if true { i += 1; 0 } else { 0 }";
    items[16] = "backing[i]";
    items[17] = "if true { return 17; } else { 0 }";
    arrayFixture(ws, `${literals.join("")}struct Record { a: [u8; 2], }
fn make() -> Record { return Record { a: [17, 18] }; }
fn read_field() -> u8 { return make().a[0]; }
fn ordered() -> u8 {
    var n: u8 = 0; const a: [u8; 32] = [${ordered}];
    if a[15] == 17 && a[16] == 18 && n == 18 { return 17; } return 0;
}
fn first_failure() -> u8 {
    var i: usize = 0; const backing: [u8; 1] = [7];
    const a: [u8; 32] = [${items.join(", ")}]; return a[0];
}
fn main() -> i32 {
    if literal_256() == 17 && literal_2048() == 17 && read_field() == 17 && ordered() == 17 {
        return 0;
    }
    return 1;
}
`, ["literal_256", "literal_2048", "read_field", "ordered", "first_failure"]);
}

function nestedArrayFixture(ws: Workspace) {
    const row = `[${Array(16).fill("17").join(", ")}]`;
    const plane = `[${Array(16).fill(row).join(", ")}]`;
    const cubes = [2, 8].map(depth => `fn cube_${depth}() -> u8 {
    const a: [[[u8; 16]; 16]; ${depth}] = [${Array(depth).fill(plane).join(", ")}];
    const plane = a[0]; const row = plane[0]; return row[0];
}\n`);
    const callRow = `[${Array(16).fill("get()").join(", ")}]`;
    arrayFixture(ws, `${cubes.join("")}fn get() -> u8 { return 17; }
fn grid() -> u8 {
    const a: [[u8; 16]; 16] = [${Array(16).fill(callRow).join(", ")}];
    const row = a[0]; return row[0];
}

fn keep(row: [u8; 2]) -> [u8; 2] { return row; }

fn ordered() -> u8 {
    var n: u8 = 0;
    const a: [[u8; 2]; 2] = [keep([if true { n = 16; n } else { 0 }, n]),
                             [if true { n += 1; n } else { 0 }, n]];
    const left = a[0];
    const right = a[1];
    if left[1] == 16 && right[1] == 17 && n == 17 { return 17; }
    return 0;
}

fn early_return() -> u8 {
    const i: usize = 1;
    const backing: [u8; 1] = [7];
    const a: [[u8; 2]; 2] = [keep([0, if true { return 17; } else { 0 }]),
                             [backing[i], 0]];
    const row = a[0];
    return row[0];
}

fn first_failure() -> u8 {
    var i: usize = 0;
    const backing: [u8; 1] = [7];
    const a: [[u8; 2]; 2] = [keep([if true { i += 1; 0 } else { 0 }, 0]),
                             [backing[i], if true { return 17; } else { 0 }]];
    const row = a[0];
    return row[0];
}

fn main() -> i32 {
    if cube_2() == 17 && cube_8() == 17 && grid() == 17 &&
        ordered() == 17 && early_return() == 17 { return 0; }
    return 1;
}
`, ["cube_2", "cube_8", "grid", "ordered", "early_return", "first_failure"]);
}

export const models = {
    recursion_export_records_self_calls_and_rejects_missing_measure_or_unsupported_edges(ws) {
        recursiveFixture(ws);
        ws.mkdir("empty-path");
        const exportParity = () => verify(ws, "export", "parity.zeo", "out");
        run(verify(ws, "export", "parity.zeo", "out", [], { PATH: ws.path("empty-path") }));
        const data = report(ws, "out", "exported");
        const recursion = data.inputs.functions[0].recursion;
        assert.deepEqual(recursion.call_offsets, [byteOffset(parity, "odd(n - 1)")]);
        assert.equal(typeof recursion.stack_assumption, "string");
        includes(recursion.stack_assumption, "stack");
        assert.equal(data.inputs.laws[0].recursion_proof.theorem, "ZeoProofs.law_odd.recursionValid");

        const [noMeasure] = parityLaws.split("[law.recursion]");
        ws.write("laws.toml", noMeasure);
        const output = exportParity();
        failed(ws, "out", output, "direct recursion requires a [law.recursion] measure");
        includes(output.stderr, "parity.zeo:7:13:");

        const helper = "\nfn hop(x: u8) -> bool { return odd(x); }";
        ws.write("laws.toml", parityLaws);
        ws.write("parity.zeo", parity.replaceAll("!odd(n - 1)", "!hop(n - 1)") + helper);
        failed(ws, "out", exportParity(), "recursive call cycle parity.zeo#odd -> parity.zeo#hop -> parity.zeo#odd");

        ws.write("parity.zeo", parity + helper);
        ws.write("laws.toml", noMeasure.replaceAll('function = "odd"', 'function = "hop"'));
        failed(ws, "out", exportParity(), "calls into recursive functions are unsupported");
    },

    checked_native_parity_matches_the_proved_law_on_bounded_inputs(ws) {
        recursiveFixture(ws);
        checkedNative(ws, "parity.zeo", 0, "parity");
    },

    while_export_requires_evidence_and_rejects_unsupported_control_with_source_locations(ws) {
        loopFixture(ws);
        const exportCount = () => verify(ws, "export", "count.zeo", "out");
        const [withoutLoop] = countLaws.split("[law.loop]");
        ws.write("laws.toml", withoutLoop);
        const missing = exportCount();
        failed(ws, "out", missing, "requires a [law.loop] invariant and measure");
        includes(missing.stderr, "count.zeo:3:");

        ws.write("laws.toml", countLaws);
        run(exportCount());
        const data = report(ws, "out", "exported");
        const model = data.inputs.functions[0].while_loop;
        assert.equal(model.header_slots[2].lean_name, "slot_2");
        assert.equal(model.header_slots[2].ty.zeo, "u8");
        assert.equal(data.inputs.laws[0].loop_proof.theorem, "ZeoProofs.law_count.loopValid");
        for (const [jump, message] of [
            ["break;", "break and continue are unsupported"],
            ["continue;", "break and continue are unsupported"],
            ["while index < stop { index += 1; }", "one top-level while"],
        ]) {
            ws.write("count.zeo", count.replaceAll("index += 1;", jump));
            const output = exportCount();
            failed(ws, "out", output, message);
            includes(output.stderr, "count.zeo:7:");
        }
    },

    loop_diagnostics_retain_declaration_fallback_and_complete_cycles(ws) {
        loopFixture(ws);
        const exportCount = () => verify(ws, "export", "count.zeo", "out");
        for (const [statement, message] of [
            ["for n in 0..2 { _ = n; }", "for loops are unsupported"],
            ["while false {}", "one top-level while"],
            ["unsafe {}", "unsafe blocks are unsupported"],
        ]) {
            ws.write("count.zeo", count.replaceAll("index += 1;", statement));
            const output = exportCount();
            failed(ws, "out", output, message);
            assert.match(output.stderr, /count\.zeo:(?:1|7):/);
        }
        for (const [callee, body, message] of [
            ["count", "", "calls to functions with loops are unsupported: count.zeo#count"],
            ["hop", "return count(x, y);", "recursive call cycle count.zeo#count -> count.zeo#hop -> count.zeo#count"],
            ["hop", "while false {} return x;", "calls to functions with loops are unsupported: count.zeo#hop"],
        ]) {
            let source = count.replaceAll("index += 1;", `return ${callee}(limit, stop);`);
            if (body) source += `\nfn hop(x: u8, y: u8) -> u8 { ${body} }\n`;
            ws.write("count.zeo", source);
            failed(ws, "out", exportCount(), message);
        }
    },

    checked_native_count_matches_proved_boundary_results(ws) {
        loopFixture(ws);
        checkedNative(ws, "count.zeo", 0, "count");
    },

    borrowed_update_exports_without_lean_and_runs_with_checks(ws) {
        ws.write("update.zeo", borrowUpdate);
        ws.write("laws.toml", borrowLaws);
        ws.mkdir("empty-path");
        run(verify(ws, "export", "update.zeo", "out", [], { PATH: ws.path("empty-path") }));
        const data = report(ws, "out", "exported");
        const loans = data.inputs.functions[0].local_borrows;
        assert.equal(array(loans).length, 4);
        assert.ok(loans.every((loan: { owner: unknown }) => loan.owner === loans[0].owner));
        assert.equal(loans[0].exclusive, true);
        assert.equal(loans[1].exclusive, true);
        assert.equal(loans[1].from, loans[0].binding);
        assert.equal(loans[2].exclusive, false);
        assert.equal(loans[3].exclusive, false);
        assert.equal(loans[3].from, loans[2].binding);
        const translation = data.inputs.translation_validation;
        assert.deepEqual(translation.covered, []);
        assert.equal(typeof translation.uncovered[0].reason, "string");
        includes(translation.uncovered[0].reason, "local borrow");
        checkedNative(ws, "update.zeo");

        const main = borrowUpdate.indexOf("\nfn main()");
        assert.ok(main >= 0);
        const implementation = borrowUpdate.slice(0, main);
        for (const [index, expected] of [[2, "array index out of bounds"], [0, "integer overflow"]] as const) {
            ws.write("update.zeo",
                `${implementation}\nfn main() -> i32 { _ = update([255, 42], ${index}, 1, 7); return 0; }`);
            includes(checkedNative(ws, "update.zeo", 101).stderr, expected);
        }
    },

    borrowed_verification_rejects_invalid_loans_and_unmodeled_effects(ws) {
        ws.write("laws.toml", `
schema = 1
[[law]]
id = "borrow"
source = "input.zeo"
function = "borrow"
parameters = []
result = "u8"
mode = "total"
requires = "True"
ensures = "True"
`);
        for (const [body, reason] of [
            ["var cell: u8 = 0; const a = &mut cell; const b = &cell; *a = 1; return *b;", "live borrow"],
            ["var cell: u8 = 0; const a = &mut cell; const b = move a; *a = 1; return *b;", "moved value"],
            ["var cell: u8 = 0; var loan = &cell; { var inner: u8 = 1; loan = &inner; } return *loan;", "outlive"],
            ["var heap = intrinsic.mem.heap(); intrinsic.mem.end(move heap); intrinsic.mem.end(move heap); return 0;",
                "moved value"],
        ]) {
            ws.source(`use intrinsic; fn borrow() -> u8 { ${body} } fn main() -> i32 { return 0; }`);
            includes(run(ws.zeo(["check", "input.zeo"]), 1).stderr, reason);
            failed(ws, "out", verify(ws, "export", "input.zeo", "out"), reason);
        }
        for (const [source, reason] of [
            ["use intrinsic; fn borrow() -> u8 { unsafe { _ = intrinsic.mem.raw_ptr_null(u8); } return 0; }",
                "unsafe blocks"],
            ["extern C fn borrow() -> u8;", "foreign function boundaries"],
            ["fn borrow() -> u8 { var cell: u8 = 0; const a = &mut cell; const b = &mut *a; *b = 1; return cell; }",
                "named owned binding"],
        ]) {
            ws.source(`${source} fn main() -> i32 { return 0; }`);
            run(ws.zeo(["check", "input.zeo"]));
            failed(ws, "out", verify(ws, "export", "input.zeo", "out"), reason);
        }
    },

    sequence_search_native_and_export_agree_on_the_signature(ws) {
        ws.write("search.zeo", search);
        ws.write("laws.toml", searchLaws);
        run(verify(ws, "export", "search.zeo", "out"));
        const data = report(ws, "out", "exported");
        const fn = data.inputs.functions[0];
        assert.equal(fn.parameters[0].ty.zeo, "Slice<u8>");
        assert.equal(fn.result.zeo, "Option<usize>");
        const type = data.inputs.types.find((entry: { ty: { zeo: string } }) => entry.ty.zeo === "Slice<u8>");
        assert.ok(type, "missing Slice<u8> in the type table");
        assert.equal(type.shape.kind, "read_only_slice");
        assert.equal(typeof type.shape.input_assumption, "string");
        includes(type.shape.input_assumption, "live and unchanged");
        assert.equal(fn.while_loop.header_slots[3].ty.zeo, "usize");
        ws.write("laws.toml", searchLaws.replaceAll("Slice<u8>", "Slice<u16>"));
        failed(ws, "out", verify(ws, "export", "search.zeo", "out"), "has checked type");
        checkedNative(ws, "search.zeo");
    },

    rejects_unmodeled_slice_provenance_and_mutation(ws) {
        ws.write("laws.toml", sequenceLaw);
        for (const [body, reason] of [
            ["const view = intrinsic.mem.slice_from_array(&STATIC_VALUES); return view[0];", "direct shared borrow"],
            ["var values: [u8; 2] = [1; 2]; const view = intrinsic.mem.slice_mut_from_array(&mut values); return view[0];",
                "unsupported type"],
            ["var values: [u8; 2] = [1; 2]; { const view = intrinsic.mem.slice_from_array(&values); _ = view[0]; } values[0] = 2; return values[0];",
                "backing array must remain unchanged"],
            ["const values: [u8; 2] = [1; 2]; const alias = &values; const view = intrinsic.mem.slice_from_array(alias); return view[0];",
                "direct shared borrow"],
        ]) {
            ws.source(`use intrinsic; static STATIC_VALUES: [u8; 2] = [1, 2]; fn sequence() -> u8 { ${body} } fn main() -> i32 { return 0; }`);
            run(ws.zeo(["check", "input.zeo"]));
            const output = verify(ws, "export", "input.zeo", "out");
            failed(ws, "out", output, reason);
            includes(output.stderr, "input.zeo:1:");
        }
    },

    exports_large_array_literals_with_checked_native_parity(ws) {
        largeArrayFixture(ws);
        run(verify(ws, "export", "input.zeo", "out"));
        assert.equal(array(report(ws, "out", "exported").inputs.laws).length, 5);
        checkedNative(ws, "input.zeo");
        includes(checkedNative(ws, "failure.zeo", 101).stderr, "array index out of bounds");
    },

    exports_nested_array_literals_with_checked_native_parity(ws) {
        nestedArrayFixture(ws);
        run(verify(ws, "export", "input.zeo", "out"));
        report(ws, "out", "exported");
        checkedNative(ws, "input.zeo");
        includes(checkedNative(ws, "failure.zeo", 101).stderr, "array index out of bounds");
    },
} satisfies Cases;

function assertRefutation(ws: Workspace, input: string, proposition: string) {
    failed(ws, "out", verify(ws, "check", input, "out"), "Lean Proofs.lean failed");
    const diagnostic = JSON.stringify(report(ws, "out", "failed").failure);
    includes(diagnostic, `¬${proposition}`);
    assert.equal(diagnostic.split("error:").length - 1, 1, diagnostic);
}

function assertAudit(audit: Record<string, unknown>, law: string, theorems: string[]) {
    for (const theorem of theorems) array(audit[`ZeoProofs.law_${law}.${theorem}`]);
}

export const liveModels = {
    audits_recursion_certificate_property_and_witness_and_rejects_missing_certificate(ws) {
        recursiveFixture(ws);
        const check = () => verify(ws, "check", "parity.zeo", "out");
        run(check());
        const data = report(ws, "out", "verified");
        assert.equal(Object.keys(data.theorem_axioms).length, 3);
        assertAudit(data.theorem_axioms, "odd", ["recursionValid", "property", "hasInput"]);
        const certificate = "law-odd.recursion.lean";
        const proof = data.inputs.proofs[0];
        assert.equal(proof.filename, certificate);
        assert.equal(proof.sha256, fixtureSha256(`examples/verified-recursion/proofs/${certificate}`));
        assert.equal(data.dependencies.embedded_modules["Zeo/Recursion.lean"], fixtureSha256("verification/lean/Zeo/Recursion.lean"));

        unlinkSync(ws.path(`proofs/${certificate}`));
        failed(ws, "out", check(), `cannot read proof ${certificate}`);
        assert.equal(report(ws, "out", "failed").manifest_sha256 ?? null, null);
    },

    rejects_a_nondecreasing_self_call_and_underflow_in_a_total_law(ws) {
        recursiveFixture(ws);
        ws.write("parity.zeo", parity.replaceAll("odd(n - 1)", "odd(n)"));
        ws.write("laws.toml", parityLaws.replaceAll('mode = "total"', 'mode = "conditional"')
            .replaceAll("result = decide (toInt n % 2 = 1)", "True"));
        ws.write("proofs/law-odd.lean", "by intro _ _ _ _; trivial");
        ws.write("proofs/law-odd.recursion.lean", `
by
  have refutation : ¬ZeoLaws.law_odd.recursionValid := by
    intro valid
    let one := Word.ofInt (IntType.u 8) 1
    have reached := valid one trivial
    change Recursion.Decreases _ _ _ one (.call _ one fun value => .ok (!value)) at reached
    cases reached with
    | call _ smaller _ => exact Nat.lt_irrefl _ smaller
  exact refutation
`);
        assertRefutation(ws, "parity.zeo", "ZeoLaws.law_odd.recursionValid");

        ws.write("parity.zeo", `fn odd(n: u8) -> bool { if n <= 0 { return !odd(n - 1); } return true; }
fn main() -> i32 { return 0; }`);
        const laws = parityLaws.replaceAll('requires = "True"', 'requires = "n = Word.ofInt (IntType.u 8) 0"');
        ws.write("laws.toml", laws);
        ws.write("proofs/law-odd.witness.lean", "by exact ⟨Word.ofInt (IntType.u 8) 0, rfl⟩");
        ws.write("proofs/law-odd.recursion.lean", `
by
  intro n allowed
  change n = Word.ofInt (IntType.u 8) 0 at allowed
  subst n
  exact .failed
`);
        ws.write("proofs/law-odd.lean", `
by
  have refutation : ¬ZeoLaws.law_odd.property := by
    intro law
    let zero := Word.ofInt (IntType.u 8) 0
    obtain ⟨result, evaluated, _⟩ := law zero rfl
    have failed : Recursion.Evaluates ZeoLaws.law_odd.body (ZeoLaws.law_odd.body zero)
        (.failed .integerOverflow) := .failed
    cases evaluated.deterministic failed
  exact refutation
`);
        assertRefutation(ws, "parity.zeo", "ZeoLaws.law_odd.property");

        ws.write("laws.toml", laws.replaceAll('mode = "total"', 'mode = "conditional"'));
        ws.write("proofs/law-odd.lean", `
by
  intro n result allowed evaluated
  change n = Word.ofInt (IntType.u 8) 0 at allowed
  subst n
  have failed : Recursion.Evaluates ZeoLaws.law_odd.body
      (ZeoLaws.law_odd.body (Word.ofInt (IntType.u 8) 0)) (.failed .integerOverflow) := .failed
  cases evaluated.deterministic failed
`);
        run(verify(ws, "check", "parity.zeo", "out"));
        report(ws, "out", "verified");
    },

    recursive_calls_preserve_argument_callee_and_continuation_failure_order(ws) {
        const source = `
fn route(n: u2, flag: bool) -> bool {
    const divisor: u2 = if flag { 1 } else { 0 };
    if n == 0 { return 1 / divisor == 1; }
    if n == 2 { return route(n - 3, 1 / divisor == 1); }
    const values: [bool; 2] = [route(n - 1, flag), n + 3 == 0];
    return values[0];
}
`;
        ws.write("ordered.zeo", `${source}\nfn main() -> i32 { return 0; }`);
        ws.write("laws.toml", `
schema = 1
[[law]]
id = "route"
source = "ordered.zeo"
function = "route"
parameters = [{ name = "n", type = "u2" }, { name = "flag", type = "bool" }]
result = "bool"
mode = "conditional"
requires = "n = Word.ofInt (IntType.u 2) 0 ∨ n = Word.ofInt (IntType.u 2) 1 ∨ n = Word.ofInt (IntType.u 2) 2"
ensures = "result = true"
[law.recursion]
measure = "(toInt n).toNat"
`);
        ws.write("proofs/law-route.witness.lean", "by exact ⟨(Word.ofInt (IntType.u 2) 0, true), Or.inl rfl⟩");
        ws.write("proofs/law-route.recursion.lean", `
by
  let body := ZeoLaws.law_route.body
  let zero := Word.ofInt (IntType.u 2) 0
  rintro ⟨n, flag⟩ (rfl | rfl | rfl)
  · cases flag
    · exact .failed
    · exact .ok
  · cases flag
    · refine .call (Or.inl rfl) (by decide) ?_
      intro _ evaluated
      have failed : Recursion.Evaluates body (body (zero, false)) (.failed .divisionByZero) := .failed
      cases evaluated.deterministic failed
    · exact .call (Or.inl rfl) (by decide) (fun _ _ => .failed)
  · cases flag <;> exact .failed
`);
        ws.write("proofs/law-route.lean", `
by
  let body := ZeoLaws.law_route.body
  let zero := Word.ofInt (IntType.u 2) 0
  rintro ⟨n, flag⟩ result (rfl | rfl | rfl) evaluated
  · cases flag
    · have expected : Recursion.Evaluates body (body (zero, false)) (.failed .divisionByZero) := .failed
      cases evaluated.deterministic expected
    · have expected : Recursion.Evaluates body (body (zero, true)) (.ok true) := .ok
      cases Outcome.ok.inj (evaluated.deterministic expected)
      rfl
  · let one := Word.ofInt (IntType.u 2) 1
    cases flag
    · have expected : Recursion.Evaluates body (body (one, false)) (.failed .divisionByZero) :=
        .callFailed .failed
      cases evaluated.deterministic expected
    · have expected : Recursion.Evaluates body (body (one, true)) (.failed .integerOverflow) :=
        .callOk .ok .failed
      cases evaluated.deterministic expected
  · let two := Word.ofInt (IntType.u 2) 2
    cases flag
    · have expected : Recursion.Evaluates body (body (two, false)) (.failed .integerOverflow) := .failed
      cases evaluated.deterministic expected
    · have expected : Recursion.Evaluates body (body (two, true)) (.failed .integerOverflow) := .failed
      cases evaluated.deterministic expected
`);
        run(verify(ws, "check", "ordered.zeo", "out"));
        report(ws, "out", "verified");

        for (const [args, diagnostic] of [
            ["1, false", "division by zero"],
            ["1, true", "integer overflow"],
            ["2, false", "integer overflow"],
        ]) {
            ws.write("ordered.zeo", `${source}\nfn main() -> i32 { _ = route(${args}); return 0; }`);
            includes(checkedNative(ws, "ordered.zeo", 101, "ordered").stderr, diagnostic);
        }
    },

    audits_loop_certificate_property_and_witness_and_invalidates_stale_evidence(ws) {
        loopFixture(ws);
        const check = () => verify(ws, "check", "count.zeo", "out");
        run(check());
        const data = report(ws, "out", "verified");
        assert.equal(Object.keys(data.theorem_axioms).length, 3);
        assertAudit(data.theorem_axioms, "count", ["loopValid", "property", "hasInput"]);
        const proof = data.inputs.proofs[0];
        const certificate = "law-count.loop.lean";
        assert.equal(proof.filename, certificate);
        assert.equal(proof.sha256, fixtureSha256(`examples/verified-loops/proofs/${certificate}`));

        ws.write("laws.toml", countLaws.replaceAll("(toInt limit - toInt state.slot_2).toNat",
            "(fun (_ : (2 : Nat) = 2) => (toInt limit - toInt state.slot_2).toNat) (by native_decide)"));
        failed(ws, "out", check(), "depends on forbidden axiom");

        ws.write("laws.toml", countLaws);
        unlinkSync(ws.path(`proofs/${certificate}`));
        failed(ws, "out", check(), `cannot read proof ${certificate}`);
        assert.equal(report(ws, "out", "failed").manifest_sha256 ?? null, null);
    },

    rejects_provably_broken_loop_invariant_and_nondecreasing_edge(ws) {
        loopFixture(ws);
        const source = count.split("fn main()")[0].replaceAll("u8", "u2") + "fn main() -> i32 { return 0; }";
        const stuttering = source.replaceAll("index += 1;", "index += 0;");
        const laws = countLaws.replaceAll("u8", "u2").replaceAll("total", "conditional")
            .replaceAll("toInt result = min (toInt limit) (toInt stop)", "True");
        ws.write("proofs/law-count.lean", "by rintro _ _ _ _; exact True.intro");
        ws.write("proofs/law-count.witness.lean",
            fixtureText("examples/verified-loops/proofs/law-count.witness.lean").replaceAll("u 8", "u 2"));
        for (const [body, specification, successor, contradiction] of [
            [source, laws.replaceAll("toInt state.slot_2 ≤ toInt limit", "toInt state.slot_2 = 0"),
                "one", "have : (1 : Int) = 0 := preserved.2.2.1\n    omega"],
            [stuttering, laws, "zero", "exact Nat.lt_irrefl _ smaller"],
        ]) {
            ws.write("count.zeo", body);
            ws.write("laws.toml", specification);
            ws.write("proofs/law-count.loop.lean", `
by
  have refutation : ¬ZeoLaws.law_count.loopValid := by
    intro valid
    let zero := Word.ofInt (IntType.u 2) 0
    let one := Word.ofInt (IntType.u 2) 1
    let two := Word.ofInt (IntType.u 2) 2
    have entered : ZeoLaws.law_count.invariant two two ⟨two, two, zero⟩ :=
      valid.entry (two, two) ⟨two, two, zero⟩ trivial rfl
    have edge : ZeoLaws.law_count.plan.advance ⟨two, two, zero⟩ = .inl ⟨two, two, ${successor}⟩ := rfl
    obtain ⟨preserved, smaller⟩ := valid.backEdge (two, two) _ _ trivial entered edge
    ${contradiction}
  exact refutation
`);
            assertRefutation(ws, "count.zeo", "ZeoLaws.law_count.loopValid");
        }
    },

    overflowing_loop_step_has_a_checked_failure_that_refutes_totality(ws) {
        loopFixture(ws);
        ws.write("count.zeo", `
fn count(limit: u2, stop: u2) -> u2 {
    _ = stop;
    var index: u2 = 3;
    while index == limit { index += 1; }
    return index;
}

fn main() -> i32 {
    _ = count(3, 0);
    return 0;
}
`);
        const laws = `
schema = 1
[[law]]
id = "count"
source = "count.zeo"
function = "count"
parameters = [{ name = "limit", type = "u2" }, { name = "stop", type = "u2" }]
result = "u2"
mode = "total"
requires = "limit = Word.ofInt (IntType.u 2) 3 ∧ stop = Word.ofInt (IntType.u 2) 0"
ensures = "True"
[law.loop]
invariant = "state.slot_0 = limit ∧ state.slot_1 = stop ∧ state.slot_2 = Word.ofInt (IntType.u 2) 3"
measure = "0"
`;
        ws.write("laws.toml", laws);
        ws.write("proofs/law-count.witness.lean", "⟨(Word.ofInt (IntType.u 2) 3, Word.ofInt (IntType.u 2) 0), rfl, rfl⟩");
        ws.write("proofs/law-count.loop.lean", `
by
  constructor
  · rintro ⟨limit, stop⟩ state _ entered
    have start : ZeoLaws.law_count.plan.start (limit, stop) =
        .ok (.inr ⟨limit, stop, Word.ofInt (IntType.u 2) 3⟩) := rfl
    rw [start] at entered
    cases entered
    exact ⟨rfl, rfl, rfl⟩
  · rintro ⟨limit, stop⟩ ⟨bound, cutoff, index⟩ next allowed inv edge
    change limit = Word.ofInt (IntType.u 2) 3 ∧ stop = Word.ofInt (IntType.u 2) 0 at allowed
    change bound = limit ∧ cutoff = stop ∧ index = Word.ofInt (IntType.u 2) 3 at inv
    obtain ⟨rfl, rfl, rfl⟩ := inv
    obtain ⟨rfl, rfl⟩ := allowed
    change Sum.inr (Outcome.failed .integerOverflow) = Sum.inl next at edge
    cases edge
`);
        ws.write("proofs/law-count.lean", `
by
  have refutation : ¬ZeoLaws.law_count.property := by
    intro total
    let max := Word.ofInt (IntType.u 2) 3
    let zero := Word.ofInt (IntType.u 2) 0
    let plan := ZeoLaws.law_count.plan
    have step : plan.advance ⟨max, zero, max⟩ = .inr (.failed .integerOverflow) := rfl
    have failed : plan.runs (max, zero) (.failed .integerOverflow) := Loop.Evaluates.done step
    obtain ⟨result, ran, _⟩ := total (max, zero) ⟨rfl, rfl⟩
    cases plan.deterministic failed ran
  exact refutation
`);
        assertRefutation(ws, "count.zeo", "ZeoLaws.law_count.property");

        ws.write("laws.toml", laws.replaceAll("total", "conditional"));
        ws.write("proofs/law-count.lean", `
by
  rintro ⟨limit, stop⟩ result ⟨rfl, rfl⟩ ran
  let plan := ZeoLaws.law_count.plan
  let max := Word.ofInt (IntType.u 2) 3
  let zero := Word.ofInt (IntType.u 2) 0
  have step : plan.advance ⟨max, zero, max⟩ = .inr (.failed .integerOverflow) := rfl
  have failed : plan.runs (max, zero) (.failed .integerOverflow) := Loop.Evaluates.done step
  cases plan.deterministic failed ran
`);
        run(verify(ws, "check", "count.zeo", "out"));
        report(ws, "out", "verified");
        includes(checkedNative(ws, "count.zeo", 101, "count").stderr, "integer overflow");
    },

    loop_guard_can_initialize_storage_used_after_a_false_test(ws) {
        loopFixture(ws);
        ws.write("count.zeo", `
fn count() -> bool {
    var carried: bool;
    var flag: bool = false;
    while if true { carried = flag; !flag } else { carried = false; false } {
        flag = true;
    }
    return carried;
}
fn main() -> i32 { if count() { return 0; } return 1; }
`);
        ws.write("laws.toml", `
schema = 1
[[law]]
id = "count"
source = "count.zeo"
function = "count"
parameters = []
result = "bool"
mode = "total"
requires = "True"
ensures = "result = true"
[law.loop]
invariant = "True"
measure = "if state.slot_1 then 0 else 1"
`);
        ws.write("proofs/law-count.witness.lean", "trivial");
        ws.write("proofs/law-count.loop.lean", `
by
  let plan := ZeoLaws.law_count.plan
  constructor
  · intros; trivial
  · rintro ⟨⟩ ⟨flag⟩ next _ _ edge
    cases flag
    · change Sum.inl ⟨true⟩ = Sum.inl next at edge
      cases edge
      exact ⟨trivial, by decide⟩
    · change Sum.inr (Outcome.ok true) = Sum.inl next at edge
      cases edge
`);
        ws.write("proofs/law-count.lean", `
by
  rintro ⟨⟩ _
  exact ⟨true, Loop.Evaluates.again rfl (Loop.Evaluates.done rfl), rfl⟩
`);
        run(verify(ws, "check", "count.zeo", "out"));
        const model = report(ws, "out", "verified").inputs.functions[0].while_loop;
        assert.equal(array(model.header_slots).length, 1);
        assert.equal(array(model.exit_slots).length, 2);
        checkedNative(ws, "count.zeo", 0, "count");
    },

    audits_borrowed_frame_law_and_checked_failures(ws) {
        let source = borrowUpdate;
        let laws = borrowLaws;
        for (const [name, index, failure] of [
            ["bounds", 2, "arrayIndexOutOfBounds"],
            ["overflow", 0, "integerOverflow"],
        ]) {
            source += `fn ${name}() -> Snapshot { return update([255, 42], ${index}, 1, 7); }\n`;
            laws += `
[[law]]
id = "${name}"
source = "update.zeo"
function = "${name}"
parameters = []
result = "update.zeo#Snapshot"
mode = "conditional"
requires = "True"
ensures = "False"
`;
            ws.write(`proofs/law-${name}.witness.lean`, "True.intro");
            ws.write(`proofs/law-${name}.lean`, `by
  rintro ⟨⟩ out _ completed
  change ZeoLaws.law_${name}.run () = .ok out at completed
  have trapped : ZeoLaws.law_${name}.run () = .failed .${failure} := rfl
  rw [trapped] at completed
  cases completed`);
        }
        ws.write("update.zeo", source);
        ws.write("laws.toml", laws);
        for (const part of ["lean", "witness.lean"]) {
            const proof = `proofs/law-update.${part}`;
            ws.write(proof, fixtureText(`examples/verified-borrows/${proof}`));
        }
        run(verify(ws, "check", "update.zeo", "out"));
        const data = report(ws, "out", "verified");
        assert.equal(data.dependencies.embedded_modules["Zeo/Memory.lean"], fixtureSha256("verification/lean/Zeo/Memory.lean"));
        assert.deepEqual(data.translation_theorem_axioms, {});
        for (const law of ["update", "bounds", "overflow"]) assertAudit(data.theorem_axioms, law, ["property", "hasInput"]);
    },

    verifies_total_first_match_and_audits_sequence_inputs(ws) {
        ws.write("search.zeo", search);
        ws.write("laws.toml", searchLaws);
        for (const part of ["lean", "loop.lean", "witness.lean"]) {
            const proof = `proofs/law-search.${part}`;
            ws.write(proof, fixtureText(`examples/verified-sequences/${proof}`));
        }
        run(verify(ws, "check", "search.zeo", "out"));
        const data = report(ws, "out", "verified");
        assert.equal(data.dependencies.embedded_modules["Zeo/Sequence.lean"], fixtureSha256("verification/lean/Zeo/Sequence.lean"));
        assertAudit(data.theorem_axioms, "search", ["property", "hasInput", "loopValid"]);
    },

    verifies_owned_updates_and_refutes_out_of_range_total_laws(ws) {
        ws.write("laws.toml", sequenceLaw);
        ws.write("proofs/law-sequence.witness.lean", "True.intro");
        const source = (body: string, main: string) =>
            `use intrinsic; fn sequence() -> u8 { ${body} } fn main() -> i32 { ${main} }`;
        ws.source(source(
            "const initial: [u8; 3] = [8, 10, 12]; var copy = initial; copy[1] += 7; const view = intrinsic.mem.slice_from_array(&initial); const middle = intrinsic.mem.subslice(view, 1, 2); return copy[1] + middle[0] - 10;",
            "if sequence() == 17 { return 0; } return 2;"));
        ws.write("proofs/law-sequence.lean", "by rintro ⟨⟩ _; exact ⟨Word.ofInt _ 17, rfl, rfl⟩");
        run(verify(ws, "check", "input.zeo", "out"));
        report(ws, "out", "verified");
        checkedNative(ws, "input.zeo");

        ws.source("fn rewrite(a: [u8; 3]) -> [u8; 3] { var copy = a; copy[1] = 17; return copy; } fn main() -> i32 { return 0; }");
        ws.write("laws.toml", `
schema = 1
[[law]]
id = "sequence"
source = "input.zeo"
function = "rewrite"
parameters = [{ name = "a", type = "[u8; 3]" }]
result = "[u8; 3]"
mode = "total"
requires = "True"
ensures = "result.items = a.items.set 1 (Word.ofInt _ 17)"
`);
        ws.write("proofs/law-sequence.witness.lean", "⟨FixedArray.replicate (Word.ofInt _ 0) 3, trivial⟩");
        ws.write("proofs/law-sequence.lean", "by intro a _; exact ⟨⟨a.items.set 1 (Word.ofInt _ 17), by simp [a.size_eq]⟩, rfl, rfl⟩");
        run(verify(ws, "check", "input.zeo", "out"));
        assert.equal(report(ws, "out", "verified").inputs.functions[0].result.zeo, "[u8; 3]");

        ws.write("laws.toml", sequenceLaw);
        ws.write("proofs/law-sequence.witness.lean", "True.intro");
        for (const [body, failure, panic] of [
            ["var values: [u8; 2] = [1; 2]; const index: i16 = -1; values[index] = 17; return values[0];",
                "arrayIndexOutOfBounds", "array index out of bounds"],
            ["const values: [u8; 0] = []; const index: u128 = 0; return values[index];",
                "arrayIndexOutOfBounds", "array index out of bounds"],
            ["const values: [u8; 2] = [1; 2]; const view = intrinsic.mem.slice_from_array(&values); return intrinsic.mem.subslice(view, 2, 0)[0];",
                "sliceIndexOutOfBounds", "slice index out of bounds"],
            ["const values: [u8; 2] = [1; 2]; const view = intrinsic.mem.slice_from_array(&values); return intrinsic.mem.subslice(view, 1, 2)[0];",
                "subsliceOutOfBounds", "subslice out of bounds"],
        ]) {
            ws.source(source(body, "_ = sequence(); return 0;"));
            ws.write("proofs/law-sequence.lean", `
by
  have refutation : ¬ZeoLaws.law_sequence.property := by
    intro total
    obtain ⟨result, returned, _⟩ := total () trivial
    change Outcome.failed .${failure} = .ok result at returned
    cases returned
  exact refutation
`);
            assertRefutation(ws, "input.zeo", "ZeoLaws.law_sequence.property");
            includes(checkedNative(ws, "input.zeo", 101).stderr, panic);
        }
    },

    checks_large_array_literals_with_pinned_lean(ws) {
        largeArrayFixture(ws);
        run(verify(ws, "check", "input.zeo", "out"));
        assert.equal(Object.keys(report(ws, "out", "verified").theorem_axioms).length, 10);
    },

    checks_nested_array_literals_with_pinned_lean(ws) {
        nestedArrayFixture(ws);
        run(verify(ws, "check", "input.zeo", "out"));
        assert.equal(Object.keys(report(ws, "out", "verified").theorem_axioms).length, 12);
    },
} satisfies Cases;
