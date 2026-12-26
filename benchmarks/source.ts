import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, extname, join } from "node:path";

export type Edit = { file: string; before: string; after: string; count?: number };

export type Fixture = {
    name: string;
    native?: boolean;
    modules: number;
    size: number;
    expected_exit: number;
    generated?: boolean;
    variants?: Record<string, string>;
    handwritten_templates?: string[];
    edits: Record<string, Edit[]>;
    baseline_edits?: Record<string, Edit[]>;
    expected_errors?: Record<string, string>;
};

export type SourceFormat = "current" | "archived";
export type Writer = (name: string, source: string) => void;

export function archivedZeo(source: string): string {
    // The published corpus used implicit intrinsic names and explicit constructors.
    return source.replace(/^use intrinsic;\n/gm, "").replaceAll("intrinsic.", "")
        .replace(/(= |Result\.Ok\()((?:First|Second|Packet|Request|Response|State) \{)/g, "$1new $2")
        .replace(/^Request \{/, "new Request {");
}

export function fixtureWriter(root: string, format: SourceFormat): Writer {
    return (name, source) => {
        const path = join(root, name);
        mkdirSync(dirname(path), { recursive: true });
        if (extname(path) === ".zeo") {
            if (format === "archived") source = archivedZeo(source);
            else if (source.includes("intrinsic.") && !source.split("\n").includes("use intrinsic;")) {
                source = "use intrinsic;\n" + source;
            }
        }
        // The published manifest hashes bytes written by Python on Windows.
        writeFileSync(path, format === "archived" ? source.replaceAll("\n", "\r\n") : source, "utf8");
    };
}

export function prelude(): string {
    return `extern C fn bench_seed() -> i32;
extern C fn bench_rounds() -> i32;
extern C fn bench_begin() -> void;
extern C fn bench_end(value: i32) -> i32;
`;
}

export function mainSource(modules: number): string {
    let imports = "", calls = "";
    for (let index = 0; index < modules; index++) {
        imports += `use part${index};\n`;
        calls += `        sum = intrinsic.num.wrapping_add(sum, part${index}.run(seed + round));\n`;
    }
    return imports + prelude() + `fn main() -> i32 {
    var seed: i32;
    var rounds: i32;
    unsafe { seed = bench_seed(); rounds = bench_rounds(); bench_begin(); }
    var sum: i32 = 0;
    var round: i32 = 0;
    while round < rounds {
` + calls + `        round = round + 1;
    }
    unsafe { return bench_end(sum); }
}
`;
}
