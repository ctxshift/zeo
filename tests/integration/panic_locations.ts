import assert from "node:assert/strict";
import { describe, read, succeed, lines, type Context, type Output } from "./support.ts";
import type { Suite } from "./run.ts";

function run(
    context: Context,
    workspace: ReturnType<Context["workspace"]>,
    source: string,
    options: string[],
) {
    succeed(context.zeo(["build", source, "-o", workspace.executable(), ...options]));
    return workspace.runExe();
}

function assertPanic(result: Output, message: string, site?: string): void {
    assert.equal(result.status, 101, describe(result));
    assert.equal(result.stdout, "", describe(result));
    const diagnostic = lines(result.stderr);
    assert.equal(diagnostic[0], message, describe(result));
    if (site) {
        assert.ok(diagnostic[1]?.startsWith("  at ") && diagnostic[1].endsWith(site), describe(result));
    }
    assert.equal(diagnostic.length, site ? 2 : 1, describe(result));
}

export const cases: Suite = {
    reports_the_innermost_division_in_debug_and_preserves_profile_controls(context) {
        const work = context.workspace();
        const text = `fn divide(x: i32) -> i32 {
    return 42 / x;
}
fn main() -> i32 { return 84 / divide(0); }
`;
        const source = work.source(text);
        const message = "Zeo panic: division by zero";
        for (const profile of ["debug", "iteration", "shipping"]) {
            const output = run(context, work, source, ["--profile", profile]);
            assertPanic(output, message, profile === "debug" ? "input.zeo:2" : undefined);
        }
        work.source(
            text.replaceAll(
                "    return 42",
                `
    return 42`,
            ),
        );
        assertPanic(run(context, work, source, ["--profile", "debug"]), message, "input.zeo:3");
        work.source(text.replaceAll("divide(0)", "divide(2)"));
        const valid = run(context, work, source, ["--profile", "debug", "--runtime-checks", "off"]);
        assert.equal(valid.status, 4, `${JSON.stringify(valid)}`);
        assert.ok(valid.stderr.length === 0, `${JSON.stringify(valid)}`);
    },
    explicit_checks_keep_their_debug_site_with_implicit_checks_off(context) {
        const work = context.workspace();
        for (const [text, message] of [
            [
                `fn narrow(x: i32) -> u8 {
    return intrinsic.num.assert_exact(u8, x);
}
fn main() -> i32 { _ = narrow(256); return 0; }
`,
                "Zeo panic: numeric conversion failed",
            ],
            [
                `fn shift(x: u128, n: u8) -> u128 {
    return intrinsic.num.wrapping_shl(x, n);
}
fn main() -> i32 { _ = shift(1, 128); return 0; }
`,
                "Zeo panic: invalid shift count",
            ],
        ]) {
            const source = work.source(text);
            assertPanic(
                run(context, work, source, ["--profile", "debug", "--runtime-checks", "off"]),
                message,
                "input.zeo:2",
            );
        }
    },
    reports_the_failing_site_on_a_worker_thread(context) {
        const work = context.workspace();
        const source = work.source(`use intrinsic;
portable async fn work(x: i32) -> i32 {
    await intrinsic.task.suspend();
    return 42 / x;
}
fn main() -> i32 {
    var storage = intrinsic.cpu.storage(work);
    match intrinsic.cpu.start(&mut storage, work(0)) {
        Result.Ok(worker) => {
            const value = intrinsic.cpu.run(move worker);
            intrinsic.cpu.shutdown(&mut storage);
            return value;
        }
        Result.Err(pending) => {
            intrinsic.task.discard(move pending);
            return 1;
        }
    }
}
`);
        assertPanic(
            run(context, work, source, ["--profile", "debug"]),
            "Zeo panic: division by zero",
            "input.zeo:4",
        );
    },
    async_poll_restores_generated_lines_and_reports_the_reached_array_access(context) {
        const work = context.workspace();
        const text = `use intrinsic;
async fn work(x: usize) -> i32 {
    const a: [i32; 2] = [10, 20];
    const first = a[0];
    await intrinsic.task.suspend();
    if x == 0 {
        return first;
    }
    return a[x];
}
fn main() -> i32 {
    const future = work(0);
    var storage = intrinsic.task.storage(work);
    const running = intrinsic.task.start(&mut storage, move future);
    return intrinsic.task.run(move running);
}
`;
        const source = work.source(text);
        const skipped = run(context, work, source, ["--profile", "debug"]);
        assert.equal(skipped.status, 10, `${JSON.stringify(skipped)}`);
        assert.ok(skipped.stderr.length === 0, `${JSON.stringify(skipped)}`);
        let c = work.path("code.c");
        const emitted = context.zeo(["emit-c", source, "-o", c]);
        succeed(emitted);
        c = read(c);
        for (const line of [4, 9]) {
            const directiveEntry = lines(c)
                .entries()
                .find(([, directive]) => {
                    return directive.startsWith(`#line ${line} `) && directive.includes("input.zeo");
                });
            assert.ok(directiveEntry, c);
            const tail = lines(c).slice(directiveEntry[0] + 1);
            assert.ok(tail[0].includes("zeo_bounds_failure"));
            assert.equal(tail[1], '#line 1 "<zeo-generated>"');
        }
        work.source(text.replaceAll("work(0)", "work(5)"));
        assertPanic(
            run(context, work, source, ["--profile", "debug"]),
            "Zeo panic: array index out of bounds",
            "input.zeo:9",
        );
    },
    debug_panic_preserves_trigraph_spelling_in_source_filenames: {
        unavailable: () => (process.platform !== "win32" ? undefined : "requires unix"),
        run(context) {
            const work = context.workspace();
            const source = work.write(
                "pick??!.zeo",
                `fn pick(x: usize) -> i32 {
    const a = [10, 20];
    return a[x];
}
fn main() -> i32 { return pick(5); }
`,
            );
            assertPanic(
                run(context, work, source, ["--profile", "debug"]),
                "Zeo panic: array index out of bounds",
                "pick??!.zeo:3",
            );
        },
    },
};
