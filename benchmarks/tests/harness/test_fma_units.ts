import assert from "node:assert/strict";
import test from "node:test";
import { nativeJobUnits, phases } from "../../src/self-host/fma_units.ts";

const arm64 = "(defined(_M_ARM64EC) || defined(__arm64ec__)) || !(defined(__aarch64__) || defined(_M_ARM64))";
const x64 = "(defined(_M_ARM64EC) || defined(__arm64ec__)) || !(defined(__x86_64__) || defined(_M_X64))";
const darwin = "!defined(__ENVIRONMENT_MAC_OS_X_VERSION_MIN_REQUIRED__)";
const windows = "!defined(_WIN32)";

function source(arch: string, os: string) {
    const preamble = `#ifndef ZEO_PROGRAM_H
#define ZEO_PROGRAM_H
#if ${arch}
#error C target architecture disagrees with the selected Zeo target
#endif
#if ${os}
#error C target OS disagrees with the selected Zeo target
#endif
#endif
`;
    const body = ["bits", ...phases].map(name => `#line 1 "fixture.zeo"
uint64_t zeo_fn_fixture_wasm_fma_${name}(void) {
    return 1;
}
`).join("");
    return preamble + body;
}

test("native Mac archive keeps the generated OS and architecture guards", () => {
    const split = nativeJobUnits(source(arm64, darwin), "darwin", "arm64");
    assert.deepEqual([...split.keys()], ["main", ...phases]);
    for (const part of split.values()) {
        assert.ok(part.includes(arm64));
        assert.ok(part.includes(darwin));
    }
});

test("native Mac archive rejects captures with the wrong OS or architecture", () => {
    assert.throws(() => nativeJobUnits(source(arm64, windows), "darwin", "arm64"), /native macOS arm64/);
    assert.throws(() => nativeJobUnits(source(x64, darwin), "darwin", "arm64"), /native macOS arm64/);
});

test("Windows and Linux retain their handling of Windows captures", () => {
    const captured = source(x64, windows);
    for (const part of nativeJobUnits(captured, "win32", "x64").values()) assert.ok(part.includes(windows));
    for (const part of nativeJobUnits(captured, "linux", "x64").values()) {
        assert.ok(part.includes(x64));
        assert.ok(!part.includes(windows));
    }
});
