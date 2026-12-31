import assert from "node:assert/strict";
import { array, includes } from "../cli/support.ts";
import {
    byteOffset, checkedNative, failed, fixtureText, report, run, verify, type Cases, type Workspace,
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
ensures = "True"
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
