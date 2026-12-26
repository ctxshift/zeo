import { readFileSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { cacheInventory, execute } from "./build_equivalence.ts";
import { cli, digest, median, newDirectory, runCli, sha256 } from "../shared/harness.ts";
import { save } from "../shared/report_paths.ts";
import { durationOption, host, outputOptions, textOption, writeText } from "../shared/specialty.ts";
import { fixtureRoot } from "../shared/paths.ts";

const fixture = join(fixtureRoot, "test-runner");
const targetCase = "mod_0_case_0";

export function writeFixture(workspace: string, inputDirectory = fixture) {
    const files: Record<string, string> = Object.fromEntries(["package.toml", "package.lock"]
        .map(name => [name, readFileSync(join(inputDirectory, name), "utf8").replaceAll("\r\n", "\n")]));
    files["src/app/main.zeo"] = "fn main() -> i32 { return 0; }\n";
    const labels = new Set<string>();
    for (let module = 0; module < 10; module++) {
        const name = `mod_${module}`;
        const cases = [];
        for (let index = 0; index < 10; index++) {
            const label = `${name}_case_${index}`;
            labels.add(`${name}::${name}::${label}`);
            cases.push(`test "${label}" {\n    try core.testing.expect(val() + ${index} == ${module} + ${index});\n}`);
        }
        files[`src/${name}/${name}.zeo`] = `use core;\n\npub fn val() -> i32 { return ${module}; }\n\n${cases.join("\n\n")}\n`;
    }
    for (const [path, content] of Object.entries(files)) writeText(join(workspace, path), content);
    return { hashes: Object.fromEntries(Object.entries(files).map(([path, content]) => [path, sha256(content)])), labels };
}

await runCli(import.meta.main, async () => {
    const args = cli("src/build/zeo_test_scaling.ts --compiler PATH --output DIR --notes TEXT [--package-cache DIR] [--timeout SECONDS]", {
        ...outputOptions, "package-cache": textOption, timeout: durationOption(300),
    });
    if (!args) return 0;
    const compiler = resolve(args.required("compiler")), output = resolve(args.required("output")), notes = args.required("notes");
    const timeout = Number(args.required("timeout"));
    if (!statSync(compiler, { throwIfNoEntry: false })?.isFile()) throw new Error(`compiler does not exist: ${compiler}`);
    const workspace = join(output, "workspace");
    const packages = args.values["package-cache"] ? resolve(args.values["package-cache"]) : join(output, "packages");
    newDirectory(output);
    const reportPath = join(output, "summary.json");
    async function recordCommand(name: string, argv: string[]) {
        const result = await execute(argv, timeout, undefined, workspace);
        for (const stream of ["stdout", "stderr"] as const) {
            const filename = `${name}.${stream}.log`;
            writeFileSync(join(output, filename), result[stream]);
            result[stream] = filename;
        }
        return { ...result, passed: undefined as number | undefined };
    }
    const report = {
        schema: "zeo.test-scaling.v1", compiler_sha256: digest(compiler), host: host(), notes, timeout_seconds: timeout,
        runs: {} as Record<string, Awaited<ReturnType<typeof recordCommand>>>,
        fixture_sha256: undefined as Record<string, string> | undefined, dependency_setup: undefined as unknown,
        edited_sha256: undefined as Record<string, string> | undefined, warm_median_seconds: undefined as number | null | undefined,
        build: undefined as ReturnType<typeof cacheInventory> | undefined, error: undefined as string | undefined,
    };
    try {
        const { hashes, labels } = writeFixture(workspace);
        report.fixture_sha256 = hashes;
        const lock = join(workspace, "package.lock"), pinnedLock = readFileSync(lock);
        const cached = statSync(join(packages, "zeo/zeo-core/0.2.7"), { throwIfNoEntry: false })?.isDirectory() ?? false;
        const fetch = await recordCommand("fetch", [compiler, "fetch", "package.toml", "--package-cache", packages]);
        report.dependency_setup = { ...fetch, cached_before_fetch: cached };
        if (fetch.exit !== 0 || fetch.interrupted) throw new Error("dependency setup failed; see fetch.stderr.log");
        if (!readFileSync(lock).equals(pinnedLock)) throw new Error("dependency setup changed the pinned package.lock");
        const command = [compiler, "test", "package.toml", "--locked", "--profile", "debug", "--jobs", "8", "--package-cache", packages];
        const filtered = [...command, "--filter", targetCase];
        const filterCases = new Set([`mod_0::mod_0::${targetCase}`]);
        async function sample(name: string, argv: string[], expected: Set<string>) {
            const record = await recordCommand(name, argv);
            report.runs[name] = record;
            const lines = readFileSync(join(output, record.stdout), "utf8").split(/\r?\n/);
            if (lines.at(-1) === "") lines.pop();
            const passed = lines.filter(line => line.startsWith("PASS ")).map(line => line.slice(5));
            record.passed = passed.length;
            const unique = new Set(passed);
            if (record.exit !== 0 || record.interrupted || passed.length !== expected.size || unique.size !== expected.size
                || [...expected].some(label => !unique.has(label)) || lines.at(-1) !== `${expected.size} passed; 0 failed`) {
                throw new Error(`expected ${expected.size} passing cases; see ${record.stdout} and ${record.stderr}`);
            }
            if (!readFileSync(lock).equals(pinnedLock)) throw new Error(`${name} changed the pinned package.lock`);
            console.log(`${name.padEnd(10)} ${record.seconds.toFixed(3)} s  ${record.passed} passed`);
        }
        await sample("cold", command, labels);
        for (let index = 1; index <= 3; index++) await sample(`warm-${index}`, command, labels);
        for (let index = 1; index <= 3; index++) await sample(`filter-${index}`, filtered, filterCases);
        const edited = join(workspace, "src/mod_4/mod_4.zeo");
        writeFileSync(edited, readFileSync(edited, "utf8").replace("return 4;", "return 2 + 2;"));
        report.edited_sha256 = { "src/mod_4/mod_4.zeo": digest(edited) };
        await sample("edited", command, labels);
        report.warm_median_seconds = median([1, 2, 3].map(index => report.runs[`warm-${index}`].seconds));
        report.build = cacheInventory(join(workspace, "build"));
        console.log(`Results saved to ${reportPath}`);
    } catch (error) {
        report.error = error instanceof Error ? error.message : String(error);
        console.error(`Benchmark failed. See ${reportPath}`);
    } finally {
        save(reportPath, report);
    }
    return Number(report.error !== undefined);
});
