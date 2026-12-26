import { writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { UsageError, cli, median, runCli } from "../shared/harness.ts";
import { checked, exeSuffix, scratch } from "../shared/specialty.ts";

function source(length: number, mixed: boolean, rounds: number): string {
    // Keep keys equal in byte length with a common prefix and distinct tails.
    const prefix = (mixed ? String.raw`\xc3\xa9` : "ab").repeat((length - 2) / 2);
    return `use intrinsic;
fn lookups() -> Result<usize, AllocError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    var map = try intrinsic.map.heap(Text, usize, &heap, 16);
    defer intrinsic.map.end(move map);
    try intrinsic.map.insert(&mut map, "${prefix}ok", 1);
    var hits: usize = 0;
    var i: usize = 0;
    while i < ${rounds} {
        const key = if i % 2 == 0 { "${prefix}ok" } else { "${prefix}no" };
        match intrinsic.map.get(&map, key) {
            Option.Some(v) => { hits = hits + *v; }
            Option.None => {}
        }
        i = i + 1;
    }
    return Result.Ok(hits);
}
fn main() -> i32 {
    match lookups() {
        Result.Ok(hits) => { if hits == ${rounds / 2} { return 0; } return 1; }
        Result.Err(_) => { return 2; }
    }
}
`;
}

await runCli(import.meta.main, async () => {
    const args = cli("src/runtime/runtime_map.ts COMPILER", {}, true);
    if (!args) return 0;
    if (args.positionals.length !== 1 || !args.positionals[0]) throw new UsageError("expected one compiler path");
    const compiler = resolve(args.positionals[0]);
    await scratch("runtime-map-", async cwd => {
        const program = join(cwd, "map.zeo"), executable = join(cwd, "map" + exeSuffix);
        for (const length of [8, 24, 256, 16_384]) {
            const rounds = Math.floor(Math.max(8192, Math.floor(32_000_000 / length)) / 2) * 2;
            for (const mixed of [false, true]) {
                writeFileSync(program, source(length, mixed, rounds));
                await checked([compiler, "build", program, "--profile", "shipping", "-o", executable], { cwd });
                const samples = [];
                for (let sample = 0; sample < 5; sample++) samples.push((await checked([executable], { cwd })).seconds * 1e9 / rounds);
                console.log(`${length} bytes ${mixed ? "mixed" : "ASCII"}: ${median(samples)!.toFixed(2)} ns per lookup`);
            }
        }
    });
    return 0;
});
