import { copyFileSync, globSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { UsageError, cli, median, msvcStyle, nativeCompiler, runCli } from "../shared/harness.ts";
import { checked, scratch } from "../shared/specialty.ts";

const driver = `#define main zeo_fixture_main
#include "unit.c"
#undef main
extern int observe(const uint8_t *, uintptr_t, uint8_t);
int main(void) {
    uint8_t bytes[4096];
    zeo_fixed_allocator allocator = {bytes, sizeof(bytes), 0};
    for (unsigned i = 0; i < 50000; ++i) {
        zeo_buffer output;
        uint8_t value = (uint8_t)i;
        if (!zeo_allocate(&allocator, sizeof(bytes), value, true, &output)) return 1;
        if (!observe(output.data, output.length, value)) return 2;
        allocator.used = false;
    }
    return 42;
}
`;
const oracle = `#include <stdint.h>
int observe(const uint8_t *bytes, uintptr_t length, uint8_t expected) {
    return bytes[0] == expected && bytes[length - 1] == expected;
}
`;

await runCli(import.meta.main, async () => {
    const args = cli("src/runtime/runtime_fill.ts REPORT_DIR [REPORT_DIR ...]", {}, true);
    if (!args) return 0;
    if (!args.positionals.length || args.positionals.some(path => !path)) throw new UsageError("expected at least one report directory");
    for (const path of args.positionals.map(path => resolve(path))) {
        const generated = join(path, "work/shipping/cold/0/cache/generated");
        const units = globSync("*.c", { cwd: generated });
        if (units.length !== 1) throw new Error(`expected one generated C unit in ${generated}`);
        const result = await scratch("runtime-fill-", async cwd => {
            copyFileSync(join(generated, units[0]), join(cwd, "unit.c"));
            writeFileSync(join(cwd, "driver.c"), driver);
            writeFileSync(join(cwd, "oracle.c"), oracle);
            const cc = nativeCompiler(), exe = "bench.exe";
            const flags = msvcStyle(cc) ? ["/nologo", "/std:c11", "/O2", "/Fe" + exe] : ["-std=c11", "-O2", "-o", exe];
            await checked([cc, ...flags, "driver.c", "oracle.c"], { cwd });
            const timings = [];
            for (let sample = 0; sample < 7; sample++) timings.push((await checked([join(cwd, exe)], { expected: 42, cwd })).seconds);
            return median(timings)!;
        });
        console.log(`${basename(path)} ${result.toFixed(6)}`);
    }
    return 0;
});
