import { readFileSync } from "node:fs";
import { join } from "node:path";
import { generate as containers } from "./containers.ts";
import { generate as services } from "./services.ts";
import { generate as vm } from "./vm.ts";
import { cli, integer, newDirectory, runCli, UsageError } from "../../src/shared/harness.ts";
import { archivedZeo, fixtureWriter, mainSource } from "./source.ts";
import type { Fixture, SourceFormat, Writer } from "./source.ts";

function parser(write: Writer, modules: number, size: number) {
    const template = readFileSync(join(import.meta.dirname, "../templates/parser.zeo"), "utf8");
    write("parser/parse.zeo", template.replaceAll("\r\n", "\n"));
    let totalBytes = 0;
    for (let module = 0; module < modules; module++) {
        const numbers = Array.from({ length: size }, (_, index) => (module * 17 + index * 13) % 65536);
        const data = [...Buffer.from("0," + numbers.join(","))];
        totalBytes += data.length;
        const code = `use parser;
pub fn run(seed: i32) -> i32 {
    var input: [u8; ${data.length}] = ${`[${data.join(", ")}]`};
    input[0] = intrinsic.num.truncate(u8, 48 + seed % 10);
    match intrinsic.text.validate(&input) {
        Result.Ok(value) => {
            match parser.parse(value) {
                Result.Ok(total) => { return total; }
                Result.Err(error) => { return -1000000; }
            }
        }
        Result.Err(error) => { return -2000000; }
    }
}
`;
        write(`part${module}/run.zeo`, code);
    }
    // Reject distinct invalid inputs once before timing.
    const checks: [number[], string][] = [
        [[], "Empty"], [[44, 49], "Syntax"], [[49, 44], "Syntax"],
        [[49, 44, 44, 50], "Syntax"], [[...Buffer.from("65536")], "Range"],
        [[...Buffer.from("12x")], "Syntax"],
    ];
    let body = "use parser;\nfn verify() -> bool {\n";
    for (const [data, error] of checks) {
        body += `    { const bytes: [u8; ${data.length}] = ${`[${data.join(", ")}]`};
        match intrinsic.text.validate(&bytes) {
            Result.Ok(value) => { match parser.parse(value) {
                Result.Ok(total) => { return false; }
                Result.Err(error) => { match error { parser.ParseError.${error} => {} _ => { return false; } } }
            } }
            Result.Err(error) => { return false; }
        }
    }
`;
    }
    body += "    return true;\n}\n";
    write("verify.zeo", body);
    const source = mainSource(modules).replace("    var seed: i32;", "    if !verify() { return 3; }\n    var seed: i32;");
    write("main.zeo", source);
    return {
        input_bytes_per_round: totalBytes, numbers_per_round: modules * (size + 1),
        invalid_inputs: checks.length, handwritten_templates: ["templates/parser.zeo"],
        edits: { private: [{ file: "parser/parse.zeo", before: "number * 10", after: "number * (5 + 5)" }] },
    };
}

const generators = { parser, containers, services, vm };
export type Workload = keyof typeof generators;

export function sourceFormat(value: string): SourceFormat {
    if (value !== "current" && value !== "archived") throw new UsageError("--source-format requires current or archived");
    return value;
}

export function generate(workload: Workload, root: string, modules: number, size: number, format: SourceFormat = "current") {
    if (!Number.isInteger(modules) || modules < 1 || modules > 1000 ||
        !Number.isInteger(size) || size < 1 || size > 4096) {
        throw new UsageError("module count must be 1..1000 and size 1..4096");
    }
    if (workload === "containers" && size > 128) throw new UsageError("serializer supports 1..128 fields");
    newDirectory(root);
    const write = fixtureWriter(root, format);
    const details = generators[workload](write, modules, size);
    // The template names are part of the frozen fixture.json hashes.
    const spec: Fixture & { handwritten_templates: string[] } = {
        name: workload, native: true, modules, size, expected_exit: 42, generated: true, ...details,
    };
    if (format === "archived") {
        for (const edits of [spec.edits, spec.baseline_edits ?? {}]) {
            for (const patches of Object.values(edits)) {
                for (const patch of patches) {
                    patch.before = archivedZeo(patch.before);
                    patch.after = archivedZeo(patch.after);
                }
            }
        }
    }
    write("fixture.json", JSON.stringify(spec, null, 2));
    return spec;
}

await runCli(import.meta.main, async () => {
    const args = cli("fixtures/generators/generate.ts <parser|containers|services|vm> --output PATH [--modules 2] [--size 16] [--source-format current|archived]", {
        output: { type: "string" }, modules: { type: "string", default: "2" }, size: { type: "string", default: "16" },
        "source-format": { type: "string", default: "current" },
    }, true);
    if (!args) return 0;
    const workload = args.positionals[0] as Workload;
    if (args.positionals.length !== 1 || !Object.hasOwn(generators, workload)) throw new UsageError("specify one workload");
    generate(workload, args.required("output"), integer(args.values.modules!), integer(args.values.size!), sourceFormat(args.values["source-format"]!));
    return 0;
});
