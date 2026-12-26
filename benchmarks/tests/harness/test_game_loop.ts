import assert from "node:assert/strict";
import { readFileSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { applyEdit, fixture, oracle } from "../../src/interop/game_loop.ts";
import { dumps } from "../../src/shared/report_paths.ts";
import { scratch } from "../../src/shared/specialty.ts";

test("generates the C++ fixture and applies the private and signature edits", () => scratch("test-game-loop-", async root => {
    const library = join(root, "vendor_math.lib");
    writeFileSync(library, "fake-static-lib");
    const pkg = join(root, "pkg");
    fixture(pkg, 4, 4, 10, {
        path: library, rel_asset: "src/native/windows/vendor_math.lib",
        manifest_section: '[native-assets.windows-x64]\nlink-inputs = ["src/native/windows/vendor_math.lib"]',
        sha256: "abc", source_sha256: "def",
    });
    const read = (path: string) => readFileSync(join(pkg, path), "utf8");
    assert.match(read("package.toml"), /\[cpp\]/);
    assert.match(read("package.toml"), /\[native-assets\.windows-x64\]/);
    for (const path of ["sim0/update.zeo", "sim3/update.zeo", "math/vec3.zeo", "ecs/storage.zeo", "bridge/physics.zeo"]) {
        assert.ok(statSync(join(pkg, "src", path)).isFile(), path);
    }
    const before = read("src/app/main.zeo");
    applyEdit(pkg, "private", 4, 4, 10);
    assert.match(read("src/sim0/update.zeo"), /0\.0005 \+ 0\.0005/);
    assert.equal(read("src/app/main.zeo"), before);
    applyEdit(pkg, "signature", 4, 4, 10);
    assert.match(read("src/sim0/update.zeo"), /extra_drag: f32/);
    assert.match(read("src/app/main.zeo"), /, 0\.0\);/);
}));

test("game-loop oracle is deterministic and reports use portable paths", () => {
    const first = oracle(4, 4, 10);
    assert.deepEqual(first, oracle(4, 4, 10));
    assert.equal(first.steps, 40);
    assert.ok(first.energy > 0);
    assert.match(JSON.parse(dumps({ compiler: join(homedir(), "zeo.exe") })).compiler, /^<home>/);
});
