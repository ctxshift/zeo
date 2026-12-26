import assert from "node:assert/strict";
import { join, resolve } from "node:path";
import { exactTools, LANGUAGES, measureOne, ROTATIONS } from "../../src/build/build_equivalence.ts";
import { cli, runCli } from "../../src/shared/harness.ts";
import { scratch } from "../../src/shared/specialty.ts";

await runCli(import.meta.main, async () => {
    const args = cli("tests/compiler/build_equivalence.ts --compiler PATH", {
        compiler: { type: "string", default: process.env.ZEO_BUILD_EQ_SMOKE_COMPILER },
    });
    if (!args) return 0;
    const compiler = resolve(args.required("compiler"));
    await scratch("test-build-eq-live-", async root => {
        const tools = await exactTools(compiler);
        const previous = process.env.LINK;
        process.env.LINK = "/invalid";
        try {
            for (const language of LANGUAGES) {
                const record = await measureOne(language, "cold", 0, ROTATIONS[0], tools.paths, join(root, language), 300, 30);
                assert.equal(record.failure, undefined, JSON.stringify(record));
                assert.equal(record.oracle?.exit, 42);
                assert.ok(!record.build?.stderr.includes("/invalid"));
                console.log(`${language}: built and exited 42`);
            }
        } finally {
            if (previous === undefined) delete process.env.LINK;
            else process.env.LINK = previous;
        }
    });
    return 0;
});
