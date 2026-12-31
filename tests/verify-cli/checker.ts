import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { existsSync, linkSync, renameSync, unlinkSync, writeFileSync } from "node:fs";
import { delimiter } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { array, excludes, includes } from "../cli/support.ts";
import { pairedFixture } from "./source-laws.ts";
import {
    assertDigestLength, bumpFixture, bumpLaws, bumpProof, bumpSource, bumpWitness, failed, fixtureSha256, fixtureText, inlineVerify,
    noLean, record, report, run, suffix, verify, verifyArgs, windows, type Cases, type Workspace,
} from "./support.ts";

const routeSource = "fn route(x: i8, up: bool) -> i8 { if up { return x + 1; } return x - 1; }";
const routeLaw = `
[[law]]
id = "route"
source = "input.zeo"
function = "route"
parameters = [{name = "x", type = "i8"}, {name = "up", type = "bool"}]
result = "i8"
mode = "total"
requires = "if up then toInt x < 127 else -128 < toInt x"
ensures = "toInt result = (if up then toInt x + 1 else toInt x - 1)"
`;

export const liveChecker = {
    rejects_file_reads_and_nested_elaboration_in_verification_terms(ws) {
        bumpFixture(ws);
        ws.write("flag.txt", "allowed");
        ws.write("LawInput.lean", fixtureText("verification/lean/Zeo/LawInput.lean"));
        run(ws.compileLean(["-o", "LawInput.olean", "LawInput.lean"]));
        ws.write("Terms.lean", String.raw`
import LawInput

example : 1 + 1 = 2 := zeo_law_term% "ordinary tactic" "by omega"
#check zeo_law_term% "./requires" "(include_str \"flag.txt\") = \"allowed\""
#check zeo_law_term% "./ensures" "(zeo_law_term% \"./nested\" \"include_str \\\"flag.txt\\\"\" : String) = \"allowed\""
example : True := zeo_law_term% "./proof" "by\n  let flag := include_str \"flag.txt\"\n  trivial"
example : True := zeo_law_term% "./witness" "zeo_law_term% \"./nested\" \"by trivial\""
example : True := zeo_law_term% "./certificate" "by bv_check \"flag.txt\""
example : True := zeo_law_term% "./certificate output" "by bv_decide?"
`);
        const { stdout } = run(ws.compileLean(["./Terms.lean"]), 1);
        for (const label of ["requires", "ensures", "proof", "witness", "certificate", "certificate output"]) {
            includes(stdout, `./${label}: verification terms cannot access external files or invoke nested verifier elaboration`);
        }
        excludes(stdout, "ordinary tactic");
    },

    suggests_bounded_proofs_and_reports_partial_progress(ws) {
        bumpFixture(ws);
        const source = `${bumpSource}\n${routeSource}\n`;
        const laws = `${bumpLaws}\n${routeLaw}`;
        ws.source(source);
        ws.write("laws.toml", laws);
        run(verify(ws, "suggest", "input.zeo", "out"));
        const suggestions = report(ws, "out", "candidates").suggestions;
        assert.equal(array(suggestions.solved).length, 4);
        assert.deepEqual(suggestions.remaining, []);
        assert.equal(ws.read("proofs/law-bump.lean"), bumpProof);

        const check = (proofs: string) => ws.zeo(verifyArgs("check", "input.zeo", "checked", ["--laws", "laws.toml"], proofs));
        for (const file of ws.files("out/candidates")) {
            ws.write(`copied/${file}`, `\uFEFF\n/- reviewed copy -/\n\n${ws.read(`out/candidates/${file}`)}`);
        }
        run(check("copied"));
        assert.equal(Object.keys(report(ws, "checked", "verified").theorem_axioms).length, 4);

        ws.source(`${source}// edited\n`);
        failed(ws, "checked", check("out/candidates"), "stale candidate");
        ws.source(source);
        ws.write("laws.toml", laws.replace("toInt x < 127", "toInt x < 126"));
        failed(ws, "checked", check("copied"), "stale candidate");

        ws.write("laws.toml", laws.replaceAll('toInt x < 127"', 'False"')
            .replaceAll("then toInt x + 1 else toInt x - 1", "then toInt x - 1 else toInt x + 1"));
        run(verify(ws, "suggest", "input.zeo", "out"), 1);
        const partial = report(ws, "out", "incomplete").suggestions;
        assert.equal(array(partial.solved).length, 2);
        assert.deepEqual(partial.remaining.map(row => row.filename), ["law-bump.witness.lean", "law-route.lean"]);
        for (const file of ["law-bump.witness.lean", "law-route.lean"]) {
            assert.ok(!existsSync(ws.path(`out/candidates/${file}`)));
        }

        ws.write("out/candidates/law-route.witness.lean", "sorry\n");
        includes(run(verify(ws, "suggest", "input.zeo", "out"), 1).stderr, "edited or unrecognized files");
        assert.equal(ws.read("out/candidates/law-route.witness.lean"), "sorry\n");
    },

    conditional_search_failure_leaves_later_obligations_eligible(ws) {
        bumpFixture(ws);
        ws.source(`${bumpSource}\n${routeSource}\n`);
        const conditional = bumpLaws.replaceAll('mode = "total"', 'mode = "conditional"').replaceAll("toInt x < 127", "True");
        ws.write("laws.toml", `${conditional}\n${routeLaw}`);
        run(verify(ws, "suggest", "input.zeo", "out"), 1);
        const data = report(ws, "out", "incomplete");
        assert.deepEqual(data.suggestions.remaining, [{
            theorem: "ZeoProofs.law_bump.property", filename: "law-bump.lean", reason: "no proof found",
        }]);
        for (const file of ["law-bump.witness.lean", "law-route.lean", "law-route.witness.lean"]) {
            assert.ok(ws.isFile(`out/candidates/${file}`), `missing ${file}`);
        }
        assert.equal(array(data.suggestions.solved).length, 3);
        assert.ok(!existsSync(ws.path("out/candidates/law-bump.lean")));
    },

    isolates_lean_imports_when_output_contains_a_path_list_separator(ws) {
        bumpFixture(ws);
        const output = `neighbor${delimiter}work`;
        const unrelated = "neighbor/Zeo/Outcome.olean";
        ws.write(unrelated, "unrelated file");
        run(verify(ws, "check", "input.zeo", output));
        report(ws, output, "verified");
        assert.equal(ws.read(unrelated), "unrelated file");
    },

    checks_real_proofs_and_rejects_invalid_laws_and_terms(ws) {
        bumpFixture(ws);
        const out = "out with spaces";
        const output = run(verify(ws, "check", "input.zeo", out, [], {
            LEAN_PATH: ws.path("bogus search path"), LEAN_SYSROOT: ws.path("bogus system root"),
        }));
        assert.ok(output.stdout.startsWith("verified:"), output.stdout);
        const data = report(ws, out, "verified");
        assert.ok(ws.lean);
        includes(data.lean.version, ws.lean.version);
        assert.equal(array(data.inputs.proofs).length, 2);
        array(data.used_axioms);
        assert.deepEqual(data.permitted_axioms, ["Classical.choice", "Quot.sound", "propext"]);
        assert.equal(data.dependencies.embedded_modules["Zeo/Integer.lean"], fixtureSha256("verification/lean/Zeo/Integer.lean"));
        assert.equal(Object.keys(record(data.inputs.checker_modules)).length, 2);

        for (const [laws, term, witness, message] of [
            [bumpLaws.replaceAll("toInt x + 1", "toInt x + 2"), bumpProof, bumpWitness, "Proofs.lean failed"],
            [bumpLaws.replaceAll("toInt x < 127", "37"), bumpProof, bumpWitness, "Obligations.lean failed"],
            [bumpLaws, "sorry", bumpWitness, "sorry"],
            [bumpLaws, "by exact sorryAx _ false", bumpWitness, "sorry"],
            [bumpLaws, bumpProof, bumpWitness.replaceAll("decide", "native_decide"), "depends on forbidden axiom"],
            [bumpLaws, bumpProof, 'by fail "witness rejected"', "witness rejected"],
            [bumpLaws, "True.intro\naxiom injected : False", bumpWitness, "expected end of input"],
            [bumpLaws, "True.intro\ntheorem ZeoProofs.law_bump.property : True := True.intro", bumpWitness, "expected end of input"],
            [bumpLaws, "by\n  run_tac do\n    Lean.addDecl (.axiomDecl { name := `injected, levelParams := [], type := Lean.mkConst `False, isUnsafe := false })",
                bumpWitness, "verification terms cannot run custom elaborators"],
        ]) {
            ws.write("laws.toml", laws);
            ws.write("proofs/law-bump.lean", term);
            ws.write("proofs/law-bump.witness.lean", witness);
            failed(ws, out, verify(ws, "check", "input.zeo", out), message);
        }
        unlinkSync(ws.path("proofs/law-bump.witness.lean"));
        failed(ws, out, verify(ws, "check", "input.zeo", out), "cannot read proof law-bump.witness.lean");
    },
} satisfies Cases;

function mockInstallation(ws: Workspace) {
    ws.write("tool/lib/lean/Init.olean", "test import");
    ws.mkdir("tool/bin");
    const executable = ws.path(`tool/bin/lean${suffix}`);
    for (const file of ["package.toml", "rename.c", "src/app/main.zeo"]) {
        ws.write(`mock-lean/${file}`, fixtureText(`tests/verify-cli/mock-lean/${file}`));
    }
    run(ws.zeo(["build", "mock-lean/package.toml", "--no-cache", "-o", executable]));
    return { PATH: ws.path("tool/bin") };
}

function mutation(ws: Workspace, file: string, text?: string) {
    ws.write("tool/mutate-path", ws.path(file));
    if (text !== undefined) ws.write("tool/mutate-text", text);
}

export const checker = {
    paired_laws_recheck_standalone_discovery_before_publishing_success(ws) {
        pairedFixture(ws);
        const env = mockInstallation(ws);
        ws.write("tool/mode", "rename-law");
        failed(ws, "out", inlineVerify(ws, "check", "input.zeo", "out", [], env), "project inputs changed");
        assert.ok(ws.isFile("moved_law.zeo"));
        run(inlineVerify(ws, "export", "input.zeo", "out", [], noLean));
        const laws = report(ws, "out", "exported").inputs.laws;
        assert.equal(array(laws).length, 1);
        assert.equal(laws[0].selector.source, "input.zeo");
    },

    rejects_comptime_inputs_aliasing_verifier_outputs(ws) {
        bumpFixture(ws);
        const env = mockInstallation(ws);
        ws.write("tool/mode", "success");
        ws.write("meta.txt", "ordinary input");
        ws.mkdir("alternate");
        for (const action of ["export", "check"]) {
            const out = `${action}-out`;
            const absent = `${action}-absent`;
            const conflicting = verify(ws, action, "input.zeo", absent,
                ["--comptime-input", `meta=alternate/../${absent}/report.json`], env);
            includes(run(conflicting, 1).stderr, "aliases verification output");
            assert.ok(!existsSync(ws.path(absent)));

            const attempt = (input: string) => verify(ws, action, "input.zeo", out, ["--comptime-input", input], env);
            run(attempt("meta=meta.txt"));
            const reportPath = `${out}/report.json`;
            const previous = ws.bytes(reportPath);
            const staged = `${out}/.zeo-verify/keep.txt`;
            ws.write(staged, "staged input");
            const alias = windows ? "REPORT.JSON" : "report.json";
            for (const input of [
                `meta=alternate/../${out}/./${alias}`, `meta=${staged}`, `meta=${out}/manifest.json`,
            ]) {
                includes(run(attempt(input), 1).stderr, "aliases verification output");
                assert.deepEqual(ws.bytes(reportPath), previous);
                assert.equal(ws.read(staged), "staged input");
            }
            run(attempt("meta=meta.txt"));
            assert.ok(!existsSync(ws.path(staged)));
        }
    },

    rejects_other_inputs_aliasing_verifier_outputs(ws) {
        bumpFixture(ws);
        run(verify(ws, "export", "input.zeo", "out"));
        const reportPath = "out/report.json";
        const previous = ws.bytes(reportPath);
        for (const [action, ...args] of [
            ["export", "out/report.json", "--laws", "laws.toml"],
            ["export", "input.zeo", "--laws", "out/./report.json"],
            ["check", "input.zeo", "--laws", "laws.toml", "--proofs", "out/.zeo-verify/proofs"],
        ]) {
            const output = run(ws.zeo(["verify", action, "-o", "out", ...args]), 1);
            includes(output.stderr, "aliases verification output");
            assert.deepEqual(ws.bytes(reportPath), previous);
        }
        const hardlink = ws.path("proofs/law-bump.lean.hardlink");
        linkSync(ws.path(reportPath), hardlink);
        renameSync(hardlink, ws.path("proofs/law-bump.lean"));
        includes(run(verify(ws, "check", "input.zeo", "out"), 1).stderr, "aliases verification output");
        assert.deepEqual(ws.bytes(reportPath), previous);
    },

    bounds_checker_resources_and_fails_closed_on_process_errors(ws) {
        bumpFixture(ws);
        const env = mockInstallation(ws);
        const shortTimeout = { ...env, ZEO_VERIFY_TIMEOUT_MS: "1000" };
        for (const [mode, message] of [
            ["wrong", "expected Lean 4.24.0"],
            ["timeout", "timed out"],
            ["output", "checker output exceeded"],
            ["failure", "fixture checker error"],
            ["incomplete", "did not return exactly one theorem audit"],
            ["spoof-proof-output", "did not return exactly one theorem audit"],
            ["partial", "did not include every expected theorem"],
            ["wrong-theorem", "did not include every expected theorem"],
            ["alter-semantic-import", "staged Lean import changed"],
            ["alter-ir-import", "staged Lean import changed"],
            ["alter-model-import", "staged Lean import changed"],
            ["translation-forbidden-axiom", "depends on forbidden axiom sorryAx"],
            ["no-artifact", "without producing Zeo/Outcome.olean"],
        ]) {
            ws.write("tool/mode", mode);
            const started = performance.now();
            const output = verify(ws, "check", "input.zeo", "out", [], mode === "timeout" ? shortTimeout : env);
            failed(ws, "out", output, message);
            if (mode === "timeout") assert.ok(performance.now() - started < 15_000, "checker timeout took 15 seconds or more");
        }
        ws.write("tool/mode", "timeout");
        failed(ws, "out", verify(ws, "suggest", "input.zeo", "out", [], shortTimeout), "timed out");
        assert.ok(!existsSync(ws.path("out/candidates")));
        ws.write("tool/mode", "suggest-audit-error");
        failed(ws, "out", verify(ws, "suggest", "input.zeo", "out", [], env), "Lean Audit.lean failed");
        assert.equal(report(ws, "out", "failed").suggestions.remaining[0].reason, "checker failed");
    },

    rejects_law_proof_comptime_and_installation_edits_during_validation(ws) {
        bumpFixture(ws);
        const env = mockInstallation(ws);
        ws.write("mode.txt", "original");
        const check = (...args: string[]) =>
            verify(ws, "check", "input.zeo", "out", ["--comptime-input", "mode=mode.txt", ...args], env);
        ws.write("tool/mode", "success");
        run(check());
        const previous = report(ws, "out", "verified");
        assertDigestLength(previous.lean.installation_files["lib/lean/Init.olean"]);
        ws.write("tool/mode", "mutate");
        for (const [file, original, message] of [
            ["input.zeo", bumpSource, "project inputs changed"],
            ["laws.toml", bumpLaws, "law set changed"],
            ["proofs/law-bump.lean", bumpProof, "proof input law-bump.lean changed"],
            ["proofs/law-bump.witness.lean", bumpWitness, "proof input law-bump.witness.lean changed"],
            ["mode.txt", "original", "comptime inputs changed"],
            ["tool/lib/lean/Init.olean", "test import", "Lean installation changed"],
        ]) {
            mutation(ws, file, original + "\n");
            failed(ws, "out", check(), message);
            ws.write(file, original);
        }
        mutation(ws, "tool/lib/lean/New.olean");
        failed(ws, "out", check(), "Lean installation changed");
        const executable = `tool/bin/lean${suffix}`;
        const original = ws.bytes(executable);
        mutation(ws, executable);
        failed(ws, "out", check(), "Lean installation changed");
        writeFileSync(ws.path(executable), original);

        ws.write("out/.zeo-verify/abandoned", "interrupted attempt");
        ws.write("tool/mode", "success");
        ws.write("mode.txt", "changed");
        run(check("--profile", "shipping"));
        const current = report(ws, "out", "verified");
        assert.notDeepEqual(previous.inputs.comptime_input_sha256, current.inputs.comptime_input_sha256);
        assert.notDeepEqual(previous.inputs.effective_profile, current.inputs.effective_profile);
        assert.notDeepEqual(previous.lean.installation_files, current.lean.installation_files);
    },

    async serializes_attempts_and_withholds_success_while_checking(ws) {
        bumpFixture(ws);
        const env = mockInstallation(ws);
        const check = () => verify(ws, "check", "input.zeo", "out", [], env);
        ws.write("tool/mode", "success");
        run(check());
        report(ws, "out", "verified");

        ws.write("tool/mode", "hold");
        const childEnv = Object.fromEntries(Object.entries(process.env).filter(([key]) =>
            !["PATH", "ZEO_OUTPUT"].includes(windows ? key.toUpperCase() : key)));
        const timeout = Math.min(30_000, Math.floor(ws.deadline - performance.now()));
        assert.ok(timeout > 0, "case deadline reached before starting concurrent verification");
        const done = new Promise<{ error: Error | null; stderr: string }>(resolve => {
            execFile(ws.compiler, verifyArgs("check", "input.zeo", "out", ["--laws", "laws.toml"]), {
                cwd: ws.cwd, env: { ...childEnv, ...env }, timeout, encoding: "utf8",
                killSignal: "SIGKILL", windowsHide: true, maxBuffer: 4 * 1024 * 1024,
            }, (error, _stdout, stderr) => resolve({ error, stderr }));
        });
        let output;
        try {
            const deadline = Math.min(performance.now() + 10_000, ws.deadline);
            while (!ws.isFile("tool/ready") && performance.now() < deadline) await delay(10);
            assert.ok(ws.isFile("tool/ready"), "checker did not reach the audit");
            const data = report(ws, "out", "in_progress");
            assert.equal(data.manifest_sha256 ?? null, null);
            assert.equal(data.used_axioms ?? null, null);
            includes(run(check(), 1).stderr, "cannot lock verification output");
            report(ws, "out", "in_progress");
        } finally {
            ws.write("tool/release", "");
            output = await done;
        }
        assert.equal(output.error, null, output.stderr);
        report(ws, "out", "verified");
    },

    rechecks_package_resolution_and_module_membership_before_success(ws) {
        bumpFixture(ws);
        const env = mockInstallation(ws);
        const manifest = `
manifest-version = 1
[package]
name = "verify-app"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
[dependencies.math]
path = "../math"
`;
        const dependency = `
manifest-version = 1
[package]
name = "verify-math"
version = "0.1.0"
source-root = "src"
`;
        const implementation = "pub fn next(x: i8) -> i8 { return x + 1; }";
        ws.write("app/package.toml", manifest);
        ws.write("app/src/app/main.zeo",
            "use math; fn bump(x: i8) -> i8 { return math.next(x); } fn main() -> i32 { return 0; }");
        ws.write("math/package.toml", dependency);
        ws.write("math/src/increment.zeo", implementation);
        run(ws.zeo(["lock", "app/package.toml"]));
        const graph = JSON.parse(run(ws.zeo(["check", "app/package.toml", "--emit-graph=json"])).stdout);
        ws.write("laws.toml", bumpLaws.replaceAll("input.zeo", `${graph.targets[0].entry}/main.zeo`));
        const check = () => verify(ws, "check", "app/package.toml", "out", ["--locked"], env);
        ws.write("tool/mode", "success");
        run(check());
        const previous = report(ws, "out", "verified");
        assert.equal(Object.keys(record(previous.inputs.project.packages)).length, 2);
        assert.equal(array(previous.inputs.sources).length, 2);
        assertDigestLength(previous.inputs.project.lock_sha256);
        const lock = ws.read("app/package.lock");
        ws.write("tool/mode", "mutate");
        for (const [file, original, change] of [
            ["app/package.toml", manifest, manifest + "\n# edited"],
            ["app/package.lock", lock, lock + "\n# edited"],
            ["math/package.toml", dependency, dependency + "\n# edited"],
            ["math/src/increment.zeo", implementation, implementation.replaceAll("+ 1", "+ 2")],
        ]) {
            mutation(ws, file, change);
            failed(ws, "out", check(), "project inputs changed");
            ws.write(file, original);
        }
        mutation(ws, "math/src/extra.zeo", "pub fn unused() -> bool { return true; }");
        failed(ws, "out", check(), "project inputs changed");

        ws.write("tool/mode", "success");
        run(check());
        const current = report(ws, "out", "verified");
        assert.equal(array(current.inputs.sources).length, 3);
        assert.notEqual(previous.inputs.project.source_snapshot_sha256, current.inputs.project.source_snapshot_sha256);
    },
} satisfies Cases;
