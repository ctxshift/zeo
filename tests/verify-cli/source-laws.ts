import assert from "node:assert/strict";
import { existsSync, linkSync, renameSync, symlinkSync } from "node:fs";
import { isDeepStrictEqual } from "node:util";
import { array, excludes, includes } from "../cli/support.ts";
import {
    copyProofs, crlf, failed, inlineVerify, leanFixture, noLean, pathWithoutLean,
    report, run, subWorkspace, windows, type Cases, type Selector, type Workspace,
} from "./support.ts";

const pairedImplementation = leanFixture("paired-laws/input.zeo");
const pairedLaw = leanFixture("paired-laws/input_law.zeo");
const pairedPackage = `
manifest-version = 1
[package]
name = "paired-laws"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
`;
const lawTargetPackage = leanFixture("package-laws/package.toml");
const roundTrip = "src/laws/serialization/roundtrip.zeo";

export function pairedFixture(ws: Workspace) {
    ws.source(crlf(pairedImplementation));
    ws.write("input_law.zeo", crlf(pairedLaw));
    copyProofs(ws, "paired-laws");
}

function packageLawFixture(ws: Workspace) {
    for (const file of [
        "package.toml", "src/app/main.zeo", "src/app/main_law.zeo", "src/encode/encode.zeo",
        "src/decode/decode.zeo", "src/arithmetic/arithmetic.zeo",
        "src/laws/arithmetic/increment.zeo", roundTrip,
    ]) {
        ws.write(file, crlf(leanFixture(`package-laws/${file}`)));
    }
    copyProofs(ws, "package-laws");
}

function assertPackageLaws(result: { inputs: { laws: { selector: Selector }[] } }, expected: string[]) {
    assert.deepEqual(result.inputs.laws.map(law => law.selector.declaration), expected);
}

function assertOrdinaryUnits(ws: Workspace, forbidden: string[]) {
    const units = ws.files("ordinary-c");
    assert.ok(units.length > 0);
    for (const file of units) {
        const c = ws.read(`ordinary-c/${file}`);
        for (const text of forbidden) excludes(c, text);
    }
}

export const liveSourceLaws = {
    inline_laws_check_symmetry_identity_and_reject_false_or_vacuous_claims(ws) {
        copyProofs(ws, "inline-laws");
        for (const file of ["input.zeo", "false.zeo", "empty.zeo", "overflow.zeo", "partial_domain.zeo"]) {
            ws.write(file, crlf(leanFixture(`inline-laws/${file}`)));
        }
        run(inlineVerify(ws, "check", "input.zeo", "passed"));
        assert.equal(Object.keys(report(ws, "passed", "verified").theorem_axioms).length, 4);
        for (const [file, output, message] of [
            ["false.zeo", "false_property", "unresolved law property"],
            ["empty.zeo", "empty_domain", "unresolved input witness"],
            ["overflow.zeo", "both_calls_fail", "unresolved law property"],
            ["partial_domain.zeo", "partial_domain", "unresolved law property"],
        ]) {
            const result = inlineVerify(ws, "check", file, output);
            failed(ws, output, result, message);
            includes(result.stderr, `${file}:`);
            includes(result.stderr, output);
            assert.equal(result.stderr.includes("unresolved input witness"), file === "empty.zeo");
            assert.equal(result.stderr.includes("unresolved law property"), file !== "empty.zeo");
            if (file === "partial_domain.zeo") includes(result.stderr, "partial_domain.zeo:5:5:");
        }
    },

    paired_laws_check_with_inline_laws_and_reject_a_false_paired_property(ws) {
        pairedFixture(ws);
        const check = (input = "input.zeo") => inlineVerify(ws, "check", input, "out");
        run(check());
        const result = report(ws, "out", "verified");
        assert.equal(array(result.inputs.laws).length, 2);
        assert.equal(Object.keys(result.theorem_axioms).length, 4);

        ws.write("input_law.zeo", "law enabled_paired() ensures(!enabled());\r\n");
        const failure = check();
        failed(ws, "out", failure, "unresolved law property");
        includes(failure.stderr, "input_law.zeo:");
        includes(failure.stderr, "enabled_paired");
        if (ws.isFile("Input.zeo")) {
            failed(ws, "out", check("Input.zeo"), "use the exact on-disk filename");
        }
    },

    package_law_targets_check_the_suite_and_reject_a_broken_round_trip(ws) {
        packageLawFixture(ws);
        run(inlineVerify(ws, "check", "package.toml", "out"));
        const result = report(ws, "out", "verified");
        assertPackageLaws(result, ["inline_true", "paired_false", "twice_from_zero", "flag_round_trip"]);
        assert.equal(Object.keys(result.theorem_axioms).length, 8);

        const check = () => inlineVerify(ws, "check", "package.toml", "selected", ["--target", "serialization"]);
        run(check());
        const selected = report(ws, "selected", "verified");
        assertPackageLaws(selected, ["flag_round_trip"]);
        assert.equal(Object.keys(selected.theorem_axioms).length, 2);

        ws.write("src/decode/decode.zeo", "pub fn flag(byte: u8) -> bool { return byte != 1; }\r\n");
        const failure = check();
        failed(ws, "selected", failure, "unresolved law property");
        includes(failure.stderr, "roundtrip.zeo:");
    },
} satisfies Cases;

export const sourceLaws = {
    inline_laws_discover_deterministically_and_keep_law_dependencies_out_of_builds(ws) {
        for (const file of [
            "app/package.toml", "app/src/app/main.zeo", "app/src/app/second.zeo",
            "spec/package.toml", "spec/src/rules/rules.zeo",
        ]) ws.write(file, leanFixture(`inline-laws/package/${file}`));
        run(ws.zeo(["lock", "app/package.toml"], { env: noLean }));
        for (const output of ["first", "second"]) {
            run(inlineVerify(ws, "export", "app/package.toml", output, [], noLean));
        }
        const first = report(ws, "first", "exported");
        const laws = first.inputs.laws;
        assert.deepEqual(laws, report(ws, "second", "exported").inputs.laws);
        assert.equal(array(laws).length, 2);
        assert.notEqual(laws[0].id, laws[1].id);
        assert.ok(laws.every((law: { selector: Selector }) => law.selector.declaration === "agreement"));
        for (const artifact of ["Model.lean", "Obligations.lean"]) {
            assert.deepEqual(ws.bytes(`first/${artifact}`), ws.bytes(`second/${artifact}`));
        }
        assert.ok(first.inputs.functions.some((fn: { selector: Selector }) =>
            fn.selector.declaration === "proof_helper"));

        ws.write("spec/src/rules/rules.zeo", "pub fn proof_helper(value: u8) -> u8 { return true; }");
        failed(ws, "changed", inlineVerify(ws, "export", "app/package.toml", "changed", [], noLean), "rules.zeo");
        run(ws.zeo(["check", "app/package.toml"], { env: noLean }));
        run(ws.zeo(["emit-c", "app/package.toml", "-o", "ordinary-c"], { env: noLean }));
        assertOrdinaryUnits(ws, ["rules.zeo", "proof_helper", "$law_"]);
        run(ws.zeo(["build", "app/package.toml", "-o", "ordinary.exe"]));
        run(ws.exec(ws.path("ordinary.exe")));
    },

    inline_laws_format_and_report_source_errors(ws) {
        ws.source("law law(x:bool)requires(x)ensures(x);\r\nfn main()->i32{return 0;}\r\n");
        const fmt = (...args: string[]) => ws.zeo(["fmt", "input.zeo", ...args]);
        run(fmt("--check"), 1);
        run(fmt());
        const formatted = ws.read("input.zeo");
        assert.ok(formatted.startsWith("law law(x: bool) requires(x) ensures(x);\r\n"), JSON.stringify(formatted));
        run(fmt("--check"));
        assert.equal(ws.read("input.zeo"), formatted);

        for (const [source, message] of [
            ["law missing(x: bool) requires(x);", "expected 'ensures'"],
            ["law again() ensures(true);\nlaw again() ensures(true);", "duplicate law 'again'"],
            ["law bad() ensures(123);", "bool"],
            ["use helpers; law bad() ensures(helpers.hidden());", "hidden"],
        ]) {
            ws.source(`${source}\nfn main() -> i32 { return 0; }`);
            ws.write("helpers/helper.zeo", "private fn hidden() -> bool { return true; }");
            const output = inlineVerify(ws, "export", "input.zeo", "rejected", [], noLean);
            failed(ws, "rejected", output, message);
            includes(output.stderr, "input.zeo:");
        }
        ws.source(leanFixture("inline-laws/effect.zeo"));
        const output = inlineVerify(ws, "export", "input.zeo", "effect", [], noLean);
        failed(ws, "effect", output, "static storage is unsupported");
        includes(output.stderr, "input.zeo:3:");
    },

    paired_laws_discover_and_validate_in_the_selected_module(ws) {
        ws.write("package.toml", pairedPackage);
        ws.write("src/app/input.zeo", pairedImplementation);
        ws.write("src/app/other.zeo", [
            "private fn enabled() -> bool { return false; }",
            "private fn hidden() -> bool { return true; }",
            "fn shared() -> bool { return true; }",
            'test "ordinary" {}',
        ].join("\n"));
        ws.write("src/helpers/helpers.zeo",
            "pub fn exposed() -> bool { return true; }\nfn internal() -> bool { return true; }");
        const paired = "use helpers;\nlaw enabled_inline() ensures(enabled() && shared() && helpers.exposed());";
        const sidecar = "src/app/input_law.zeo";
        ws.write(sidecar, paired);
        const exportPackage = () => inlineVerify(ws, "export", "package.toml", "out", [], noLean);
        run(exportPackage());
        const exported = report(ws, "out", "exported");
        const laws = exported.inputs.laws;
        assert.equal(array(laws).length, 2);
        assert.notEqual(laws[0].id, laws[1].id);
        for (const [index, file] of ["/input.zeo", "/input_law.zeo"].entries()) {
            assert.equal(laws[index].selector.declaration, "enabled_inline");
            assert.ok(laws[index].selector.source.endsWith(file));
        }
        const enabled = exported.inputs.functions.filter((fn: { selector: Selector }) =>
            fn.selector.declaration === "enabled");
        assert.equal(enabled.length, 1);
        assert.ok(enabled[0].selector.source.endsWith("/input.zeo"));

        for (const [source, message] of [
            ["law wrong_file() ensures(hidden());", "function 'hidden' is not visible"],
            ["use helpers; law wrong_module() ensures(helpers.internal());", "only public functions"],
            ["law repeat() ensures(true);\r\nlaw repeat() ensures(true);", "duplicate law 'repeat'"],
            ["fn shared() -> bool { return false; }", "may contain only laws and imports"],
        ]) {
            ws.write(sidecar, source);
            const output = exportPackage();
            failed(ws, "out", output, message);
            includes(output.stderr, "input_law.zeo:");
        }

        ws.write(sidecar, "use nonexistent; invalid syntax");
        run(ws.zeo(["check", "package.toml"], { env: noLean }));
        includes(run(ws.zeo(["test", "--list", "package.toml"], { env: noLean })).stdout, "ordinary");
        run(ws.zeo(["emit-c", "package.toml", "-o", "ordinary-c"], { env: noLean }));
        assertOrdinaryUnits(ws, ["input_law.zeo", "$law_", "nonexistent"]);
        run(ws.zeo(["build", "package.toml", "-o", "ordinary.exe"], { env: { PATH: pathWithoutLean() } }));
        run(ws.exec(ws.path("ordinary.exe")));

        ws.write(sidecar, paired);
        for (const [moved, expected] of [
            ["src/app/orphan_law.zeo", "'orphan.zeo'"],
            ["src/app/Input_law.zeo", "'Input.zeo'"],
        ]) {
            const temporary = ws.path("src/app/swap");
            renameSync(ws.path(sidecar), temporary);
            renameSync(temporary, ws.path(moved));
            const output = exportPackage();
            failed(ws, "out", output, expected);
            includes(output.stderr, "same directory with exact case");
            renameSync(ws.path(moved), temporary);
            renameSync(temporary, ws.path(sidecar));
        }
        renameSync(ws.path("src/app/input.zeo"), ws.path("src/app/moved.zeo"));
        failed(ws, "out", exportPackage(), "requires 'input.zeo'");
        renameSync(ws.path(sidecar), ws.path("src/app/moved_law.zeo"));
        run(exportPackage());
        const renamed = report(ws, "out", "exported").inputs.laws;
        assert.equal(array(renamed).length, 2);
        for (const [index, old] of laws.entries()) {
            assert.notEqual(old.id, renamed[index].id);
            includes(renamed[index].selector.source, "/moved");
        }
    },

    paired_laws_reject_standalone_case_mismatches(ws) {
        pairedFixture(ws);
        const exportFile = (file: string) => inlineVerify(ws, "export", file, "out", [], noLean);
        if (ws.isFile("Input.zeo")) {
            failed(ws, "out", exportFile("Input.zeo"), "use the exact on-disk filename");
        }
        run(exportFile("input.zeo"));
        assert.equal(array(report(ws, "out", "exported").inputs.laws).length, 2);
        renameSync(ws.path("input_law.zeo"), ws.path("temporary"));
        renameSync(ws.path("temporary"), ws.path("Input_law.zeo"));
        const output = exportFile("input.zeo");
        failed(ws, "out", output, "same directory with exact case");
        includes(output.stderr, "Input_law.zeo");
    },

    paired_laws_reject_production_inputs_under_alternate_spellings(ws) {
        ws.write("demo.zeo", "fn main() -> i32 { return 0; }");
        ws.write("demo_law.zeo", "fn main() -> i32 { return 37; }");
        for (const input of ["demo_law.zeo", "demo_LAW.zeo", "DEMO_LAW.ZEO"]) {
            if (!ws.isFile(input)) continue;
            for (const args of [
                ["check", input], ["emit-c", input, "-o", "side.c"], ["build", input, "-o", "side.exe"],
            ]) includes(run(ws.zeo(args), 1).stderr, "paired law file");
            assert.ok(!existsSync(ws.path("side.c")));
            assert.ok(!existsSync(ws.path("side.exe")));
        }
        if (ws.isFile("Demo.zeo")) {
            run(ws.zeo(["check", "Demo.zeo"]));
            ws.write("cached_LAW.zeo", "fn main() -> i32 { return 0; }");
            run(ws.zeo(["build", "cached_LAW.zeo", "-o", "cached.exe"]));
            renameSync(ws.path("cached_LAW.zeo"), ws.path("temporary"));
            renameSync(ws.path("temporary"), ws.path("cached_law.zeo"));
            includes(run(ws.zeo(["build", "cached_LAW.zeo", "-o", "side.exe"]), 1).stderr, "paired law file");
            assert.ok(!existsSync(ws.path("side.exe")));
        }
    },

    paired_laws_distinguish_module_names_by_resolved_directory(ws) {
        ws.write("package.toml", pairedPackage);
        ws.write("src/app/main.zeo", "use Lib; use lib; fn main() -> i32 { return 0; }");
        const writeModule = (name: string) => {
            ws.write(`src/${name}/library.zeo`, "private fn enabled() -> bool { return true; }");
            ws.write(`src/${name}/library_law.zeo`, "law enabled() ensures(enabled());");
        };
        writeModule("lib");
        const exportPackage = () => inlineVerify(ws, "export", "package.toml", "out", [], noLean);
        if (ws.isDir("src/Lib")) {
            failed(ws, "out", exportPackage(), "resolve to the same directory");
        } else {
            writeModule("Lib");
            run(exportPackage());
            const laws = report(ws, "out", "exported").inputs.laws;
            assert.equal(array(laws).length, 2);
            assert.notEqual(laws[0].id, laws[1].id);
        }
    },

    paired_laws_are_not_unit_test_implementations(ws) {
        ws.write("package.toml", pairedPackage);
        ws.write("src/app/input.zeo", pairedImplementation);
        ws.write("src/app/input_law_test.zeo", 'test "invalid pair" {}');
        for (const withLaw of [false, true]) {
            if (withLaw) ws.write("src/app/input_law.zeo", pairedLaw);
            for (const args of [["test", "package.toml", "--list"], ["test", "package.toml"]]) {
                const { stderr } = run(ws.zeo(args), 1);
                includes(stderr, "unit-test sidecar needs paired implementation file");
                includes(stderr, "input_law.zeo");
            }
        }
    },

    package_law_targets_select_and_discover_each_layout_once(ws) {
        packageLawFixture(ws);
        run(inlineVerify(ws, "export", "package.toml", "suite", [], noLean));
        const suite = report(ws, "suite", "exported");
        assertPackageLaws(suite, ["inline_true", "paired_false", "twice_from_zero", "flag_round_trip"]);
        const targets = {
            serialization: ["flag_round_trip"], arithmetic: ["twice_from_zero"], app: ["inline_true", "paired_false"],
        };
        for (const [target, expected] of Object.entries(targets)) {
            run(inlineVerify(ws, "export", "package.toml", target, ["--target", target], noLean));
            const selected = report(ws, target, "exported");
            assertPackageLaws(selected, expected);
            for (const law of selected.inputs.laws) {
                assert.ok(suite.inputs.laws.some((candidate: unknown) => isDeepStrictEqual(candidate, law)),
                    JSON.stringify(law));
            }
        }
        const buildTarget = lawTargetPackage.indexOf("[targets.app]");
        const lawTarget = lawTargetPackage.indexOf("[law-targets.serialization]", buildTarget);
        assert.ok(buildTarget >= 0 && lawTarget > buildTarget);
        ws.write("package.toml", lawTargetPackage.slice(0, buildTarget) + lawTargetPackage.slice(lawTarget));
        run(inlineVerify(ws, "export", "package.toml", "laws-only", [], noLean));
        assertPackageLaws(report(ws, "laws-only", "exported"), ["twice_from_zero", "flag_round_trip"]);
    },

    package_law_targets_require_explicit_imports_and_public_declarations(ws) {
        packageLawFixture(ws);
        for (const [source, message] of [
            ["use encode;\r\nlaw hidden() ensures(encode.encode_flag(false) == 0);", "only public functions"],
            ["law missing() ensures(decode.flag(1));", "decode"],
            ["use laws.arithmetic;\r\nlaw sibling() ensures(true);", "verification-only law target"],
            ["pub fn helper() -> bool { return true; }\r\nlaw helper_law() ensures(helper());",
                "may contain only laws and imports"],
        ]) {
            ws.write(roundTrip, source);
            const output = inlineVerify(ws, "export", "package.toml", "out", ["--target", "serialization"], noLean);
            failed(ws, "out", output, message);
            includes(output.stderr, "roundtrip.zeo:");
        }
        for (const mode of [["--contracts"], ["--laws", "external.toml"]]) {
            const output = inlineVerify(ws, "export", "package.toml", "out", ["--target", "serialization", ...mode]);
            failed(ws, "out", output, "law targets require source-law verification");
        }
    },

    package_law_targets_reject_overlaps_and_duplicate_files(ws) {
        packageLawFixture(ws);
        const modules = ["laws.serialization", "laws", "laws.serialization.nested", "app"];
        if (windows) modules.push("Laws.Serialization");
        for (const module of modules) {
            ws.write("package.toml", lawTargetPackage.replaceAll('"laws.arithmetic"', `"${module}"`));
            failed(ws, "out", inlineVerify(ws, "export", "package.toml", "out"), "overlaps target");
        }
        ws.write("package.toml", lawTargetPackage);
        linkSync(ws.path(roundTrip), ws.path("src/laws/arithmetic/alias.zeo"));
        failed(ws, "out", inlineVerify(ws, "export", "package.toml", "out"), "duplicate source discovery");
    },

    package_law_targets_reject_inline_and_paired_file_aliases_in_build_target_selection(parent) {
        for (const alias of ["second.zeo", "first_law.zeo"]) {
            const ws = subWorkspace(parent, alias);
            packageLawFixture(ws);
            ws.write("src/app/first.zeo", "law duplicate() ensures(true);\r\n");
            linkSync(ws.path("src/app/first.zeo"), ws.path(`src/app/${alias}`));
            for (const args of [[], ["--target", "app"]]) {
                const output = inlineVerify(ws, "export", "package.toml", "out", args, noLean);
                failed(ws, "out", output, "duplicate source discovery");
                includes(output.stderr, "first.zeo");
                includes(output.stderr, alias);
            }
            run(inlineVerify(ws, "export", "package.toml", "isolated", ["--target", "serialization"], noLean));
            assertPackageLaws(report(ws, "isolated", "exported"), ["flag_round_trip"]);
            run(ws.zeo(["emit-c", "package.toml", "-o", "ordinary-c", "--target", "app"], { env: noLean }));
        }
    },

    source_laws_reject_file_aliases_without_package_law_targets(ws) {
        ws.write("package.toml", pairedPackage);
        ws.write("src/app/main.zeo", "fn main() -> i32 { return 0; }\r\n");
        ws.write("src/app/first.zeo", "law duplicate() ensures(true);\r\n");
        linkSync(ws.path("src/app/first.zeo"), ws.path("src/app/first_law.zeo"));
        for (const input of ["package.toml", "src/app"]) {
            const output = inlineVerify(ws, "export", input, "out", [], noLean);
            failed(ws, "out", output, "duplicate source discovery");
            includes(output.stderr, "first.zeo");
            includes(output.stderr, "first_law.zeo");
        }
    },

    package_law_targets_recheck_directory_aliases_on_a_warm_build(ws) {
        packageLawFixture(ws);
        ws.write("src/app/main.zeo",
            "use arithmetic;\r\nfn main() -> i32 { _ = arithmetic.increment(0); return 0; }\r\n");
        const emit = (output: string) =>
            ws.zeo(["emit-c", "package.toml", "-o", output], { env: noLean });
        run(emit("cold-c"));
        const lawRoot = ws.path("src/laws/serialization");
        renameSync(lawRoot, ws.path("src/laws/original"));
        symlinkSync(ws.path("src/arithmetic"), lawRoot, windows ? "junction" : "dir");
        includes(run(emit("warm-c"), 1).stderr, "verification-only law target");
    },

    package_law_targets_stay_out_of_ordinary_build_and_test_without_lean(ws) {
        packageLawFixture(ws);
        ws.write(roundTrip, "use missing_proof_dependency;\r\ninvalid syntax");
        const ordinary = (args: string[]) => ws.zeo(args, { env: { PATH: pathWithoutLean() } });
        run(ordinary(["check", "package.toml"]));
        run(ordinary(["build", "package.toml", "-o", "ordinary.exe"]));
        run(ws.exec(ws.path("ordinary.exe")));
        includes(run(ordinary(["test", "package.toml"])).stdout, "1 passed");
        run(ordinary(["emit-c", "package.toml", "-o", "ordinary-c"]));
        assertOrdinaryUnits(ws, ["roundtrip.zeo", "main_law.zeo", "increment", "flag_round_trip", "$law_"]);
        ws.write("src/app/main.zeo", "use laws.serialization;\r\nfn main() -> i32 { return 0; }");
        includes(run(ordinary(["check", "package.toml"]), 1).stderr, "verification-only law target");
    },
} satisfies Cases;
