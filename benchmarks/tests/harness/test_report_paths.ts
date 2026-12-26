import assert from "node:assert/strict";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { test } from "node:test";
import { dumps, portableText } from "../../src/shared/report_paths.ts";

test("makes nested commands and keys portable and preserves measurements", () => {
    const source = resolve(import.meta.dirname, "../../../examples/main.zeo");
    const tool = join(homedir(), "tools", "cc");
    const report = { command: [tool, source], sources: { [source]: 42 }, seconds: 1.25 };
    const saved = JSON.parse(dumps(report));
    assert.deepEqual(saved.command.map((path: string) => path.replaceAll("\\", "/")),
        ["<home>/tools/cc", "<repo>/examples/main.zeo"]);
    assert.deepEqual(saved.sources, { [saved.command[1]]: 42 });
    assert.equal(saved.seconds, report.seconds);
    assert.deepEqual(report.command, [tool, source]);
});

test("makes historical checkout, home, and tool paths portable", () => {
    assert.equal(portableText("C:\\Users\\example\\source\\chalk\\main.zeo"), "<repo>\\main.zeo");
    assert.equal(portableText("/home/example/tools/cc"), "<home>/tools/cc");
    assert.equal(portableText("C:/Program Files (x86)/tool"), "<program-files-x86>/tool");
});
