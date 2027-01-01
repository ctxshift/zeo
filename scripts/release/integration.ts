import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, writeFileSync } from "node:fs";
import { delimiter, dirname, join, resolve } from "node:path";
import { configureLibclang } from "../cli/runtime.ts";
import { fileInventorySha256, inventory } from "./corpus.ts";
import { ROOT, hex, readJson, require, sha, shaBytes, windows, writeJson } from "./evidence.ts";

const suffix = windows ? ".exe" : "";
const editor = join(ROOT, "editors/vscode");
const node = process.execPath;
const lspCase = "analysis::analyzes_a_saved_file_without_native_tools_or_build_artifacts";

function execute(directory: string, name: string, cwd: string, argv: string[], input: string, compiler: string) {
    console.log(name);
    const compiler_sha256 = sha(compiler);
    const result = spawnSync(argv[0], argv.slice(1), { cwd, encoding: "utf8", windowsHide: true,
        timeout: 240_000, maxBuffer: 8 * 1024 * 1024 });
    const { stdout, stderr, status: exit } = result;
    writeJson(join(directory, name + ".json"), { argv, cwd, compiler_sha256, input_sha256: input, exit, stdout, stderr });
    if (result.error) throw result.error;
    require(exit === 0 && sha(compiler) === compiler_sha256, name + " failed: " + (stdout + stderr).slice(-1200));
    return stdout;
}

export function collect(bin: string, lean: string, destination: string, lane: "candidate" | "rust") {
    configureLibclang();
    const compiler = join(bin, (lane === "rust" ? "zeo" : "zeo-dev") + suffix);
    const server = join(bin, "zeo-lsp" + suffix);
    const dir = join(destination, lane);
    mkdirSync(dir, { recursive: true });
    const run = (name: string, cwd: string, argv: string[], input: string) =>
        execute(dir, name, cwd, argv, input, compiler);
    for (const language of ["c", "cpp"]) {
        const work = join(dir, language);
        mkdirSync(work);
        const cpp = language === "cpp";
        const header = cpp ? "answer.hpp" : "answer.h";
        writeFileSync(join(work, header), cpp
            ? "namespace demo { inline int answer(int x) noexcept { return x + 1; } }\n"
            : "int abs(int x);\n");
        writeFileSync(join(work, "main.zeo"), language + ' import api from "' + header + '" { '
            + (cpp ? "demo::answer" : "abs") + "; }\nfn main() -> i32 { unsafe { return api." + (cpp ? "answer(41)" : "abs(-42)") + " - 42; } }\n");
        const input = fileInventorySha256(inventory(work));
        const image = join(work, "answer" + suffix);
        run(language, work, [compiler, "build", "main.zeo", "-o", image], input);
        run(language + "-run", work, [image], input);
    }

    const work = join(dir, "law");
    mkdirSync(work);
    copyFileSync(join(ROOT, "scripts/self-hosted-release/law-probe.zeo"), join(work, "input.zeo"));
    run("law-export", work, [compiler, "verify", "export", "input.zeo", "-o", "export"], sha(join(work, "input.zeo")));
    const { laws } = readJson(join(work, "export/manifest.json"));
    require(laws.length === 1 && hex(laws[0].id), "Expected a single exported law");
    mkdirSync(join(work, "proofs"));
    const law = join(work, "proofs/law-" + laws[0].id);
    writeFileSync(law + ".lean", "rfl\n");
    writeFileSync(law + ".witness.lean", "True.intro\n");
    const proof = shaBytes(sha(join(work, "input.zeo")) + fileInventorySha256(inventory(join(work, "proofs"))));
    // Lean ships a linker that can shadow the host SDK toolchain.
    const path = process.env.PATH;
    try {
        process.env.PATH = dirname(lean) + delimiter + path;
        run("proof", work, [compiler, "verify", "check", "input.zeo", "--proofs", "proofs", ...(lane === "rust" ? [] : ["--lean", lean]), "-o", "proof"], proof);
    } finally {
        process.env.PATH = path;
    }
    const report = readJson(join(work, "proof/report.json"));
    require(report.state === "verified" && report.inputs.zeo_executable_sha256 === sha(compiler)
        && report.inputs.laws.length === 1 && report.inputs.laws[0].id === laws[0].id, "Missing verified law");

    const serverDigest = sha(server);
    const protocol = run("lsp", ROOT, [node, "tests/editor/run.ts", "--compiler", compiler, "--lsp", server, "--case", lspCase],
        shaBytes(lspCase + fileInventorySha256(inventory(join(ROOT, "tests/editor")))));
    require(protocol.includes("Editor protocol: 1 passed, 0 failed, 0 skipped"), "Missing editor case");
    const client = shaBytes(["package.json", "package-lock.json", "dist/extension.cjs", "test/run-smoke.mjs", "test/smoke.cjs"]
        .map(file => sha(join(editor, file))).join(""));
    run("package", editor, [node, "scripts/package.mjs", "--native-server", server], client);
    const smoke = run("activation", editor, [node, "test/run-smoke.mjs", "--native", ...(lane === "rust" ? ["--reference"] : [])], client);
    require(smoke.includes("highlighting and lifecycle passed.") && sha(server) === serverDigest, "Missing editor activation");
    writeJson(join(dir, "tools.json"), { server_sha256: serverDigest, lean_sha256: sha(lean), compiler_sha256: sha(compiler) });
}

if (import.meta.main) {
    require(process.argv.length === 5, "Expected installed bin directory, Lean executable and fresh evidence directory");
    const [bin, lean, destination] = process.argv.slice(2).map(value => resolve(value));
    mkdirSync(destination);
    execute(destination, "client", editor, [node, "scripts/build.mjs"], sha(join(editor, "package-lock.json")), join(bin, "zeo-dev" + suffix));
    for (const lane of ["rust", "candidate"] as const) {
        console.log(lane);
        collect(lane === "rust" ? join(ROOT, "target/release") : bin, lean, destination, lane);
    }
}
