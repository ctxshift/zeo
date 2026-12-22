// Shared by snapshot replay and release qualification. The replay kit ships this directory.
export const MATRIX = 1;
export const FIXTURE_SOURCES = {
    valid: "tests/fixtures/test_layout",
    verification: "examples/verified-parity",
    probe: "tests/fixtures/compiler-prerequisites",
};
export const FIXTURE_IGNORES = new Set(["build", ".zeo-cache", ".zeo-packages", "__pycache__"]);
export const GENERATED_FIXTURE_CONTENTS = {
    invalid: {
        "package.toml": 'manifest-version = 1\n[package]\nname = "invalid"\nversion = "0.1.0"\nsource-root = "src"\n[targets.app]\nkind = "executable"\nroot-module = "app"\n',
        "src/app/main.zeo": '// café\r\nfn main() -> i32 { return "é"; }\r\n',
    },
    runtime: { "trap.zeo": "fn divide(x: i32) -> i32 {\n    return 42 / x;\n}\nfn main() -> i32 { return 84 / divide(0); }\n" },
};

export type Artifact = "c" | "native" | "proof" | null;
export type Stream = "compiler" | "test-list" | "verification-export" | "diagnostic" | "program" | "trap";
const MANIFEST = "package.toml";
const CHECKED = ["--runtime-checks", "on", "--float-mode", "strict"];
const NATIVE = [...CHECKED, "--linker", "system"];
const LOCKED = ["--locked", "--package-cache", "../packages"];
const REJECTIONS = {
    missing_module: "E0204", integer_width: "E0001", incomplete_match: "E0302", recursive_value: "E0001",
    borrowed_node: "E0302", missing_cleanup: "E0302", live_region: "E0302",
};

type Step = { name: string; fixture: string; args: string[]; exit: number; stream: Stream;
    artifact: Artifact; expected?: string };

export function* corpus(): Generator<Step> {
    const step = (name: string, fixture: string, args: string[], fields: Partial<Step> = {}): Step =>
        ({ name, fixture, args, exit: 0, stream: "compiler", artifact: null, ...fields });
    yield step("valid-check", "valid", ["check", MANIFEST, "--target", "app"]);
    yield step("valid-tests", "valid", ["test", MANIFEST, "--list"], { stream: "test-list" });
    yield step("valid-emit", "valid", ["emit-c", MANIFEST, "--target", "app", ...CHECKED], { artifact: "c" });
    for (const profile of ["debug", "iteration", "shipping"]) {
        yield step("valid-" + profile, "valid", ["build", MANIFEST, "--target", "app", "--profile", profile, ...NATIVE],
            { artifact: "native" });
        yield step("trap-" + profile, "runtime", ["build", "trap.zeo", "--profile", profile, ...NATIVE], { artifact: "native" });
    }
    yield step("valid-unchecked", "valid", ["build", MANIFEST, "--target", "app", "--profile", "iteration",
        "--runtime-checks", "off", "--float-mode", "strict", "--linker", "system"], { artifact: "native" });
    for (const command of ["check", "emit-c", "build"]) {
        const artifact: Artifact = command === "emit-c" ? "c" : command === "build" ? "native" : null;
        const fields = { exit: 1, stream: "diagnostic" as const, artifact };
        yield step("invalid-" + command, "invalid", [command, MANIFEST, "--diagnostic-format=json"], { ...fields, expected: "E0301" });
        for (const [name, expected] of Object.entries(REJECTIONS)) {
            yield step(name + "-" + command, "probe", [command, "reject/" + name + ".zeo", "--diagnostic-format=json"],
                { ...fields, expected });
        }
    }
    for (const [name, ...options] of [["laws"], ["contracts", "--contracts", "--total"]]) {
        yield step("verify-" + name, "verification", ["verify", "export", MANIFEST, ...options],
            { stream: "verification-export", artifact: "proof" });
    }
    yield step("verify-tests", "verification", ["test", MANIFEST], { expected: "3 passed; 0 failed" });
    yield step("probe-check", "probe", ["check", MANIFEST, "--target", "probe", ...LOCKED]);
    yield step("probe-tests", "probe", ["test", MANIFEST, ...LOCKED], { expected: "1 passed; 0 failed" });
    yield step("probe-emit", "probe", ["emit-c", MANIFEST, "--target", "probe", ...LOCKED, ...CHECKED], { artifact: "c" });
    yield step("probe-build", "probe", ["build", MANIFEST, "--target", "probe", ...LOCKED, "--profile", "iteration", ...NATIVE],
        { artifact: "native" });
}
