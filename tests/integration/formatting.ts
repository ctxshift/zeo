import assert from "node:assert/strict";
import { read, write, succeed, reject } from "./support.ts";
import type { Suite } from "./run.ts";

export const cases: Suite = {
    formats_a_package_without_changing_program_behavior(context) {
        const trial = context.workspace();
        assert.ok(trial.zeo(["init"]).status === 0);
        const manifest = trial.path("package.toml");
        const text = read(manifest);
        const dependencies = text.indexOf(`[dependencies]
`);
        const targets = text.indexOf("[targets.app]");
        write(manifest, `${text.slice(0, dependencies)}${text.slice(targets)}`);
        const main = trial.path("src/app/main.zeo");
        const math = trial.path("src/app/math/answer.zeo");
        const source = `// Keep this comment\x20\x20
use app.math as math;

fn main() -> i32 {
	if math.answer() == 42 {\x20\x20
		return 0;
	}
	return 1;
}
`;
        write(main, source);
        write(
            math,
            `pub fn answer() -> i32 {
	return 42;\x20\x20
}
`,
        );
        const check = trial.zeo(["fmt", "--check"]);
        assert.equal(check.status, 1, check.stderr);
        assert.equal(read(main), source);
        assert.ok(check.stdout.includes("main.zeo"));
        assert.ok(check.stdout.includes("answer.zeo"));
        assert.ok(trial.zeo(["fmt"]).status === 0);
        const formatted = read(main);
        assert.ok(
            formatted.includes(`// Keep this comment
`),
        );
        assert.ok(
            formatted.includes(`    if math.answer() == 42 {
`),
        );
        assert.ok(!formatted.includes("\t"));
        assert.ok(trial.zeo(["fmt", "--check"]).status === 0);
        assert.ok(trial.zeo(["fmt"]).status === 0);
        assert.equal(read(main), formatted);
        const executable = trial.path(process.platform === "win32" ? "build/app.exe" : "build/app");
        const build = context.zeo(
            ["build", "package.toml", "-o", executable, "--target", "app", "--profile", "iteration"],
            { cwd: trial.directory },
        );
        succeed(build);
        assert.equal(context.run(executable).status, 0);
    },
    preserves_crlf_and_comments_in_a_direct_file(context) {
        const trial = context.workspace();
        const source = trial.path("one.zeo");
        write(
            source,
            `/* keep block */
fn main() -> i32 {
	return 0;\x20\x20
}
`,
        );
        const format = trial.zeo(["fmt", "one.zeo"]);
        succeed(format);
        assert.equal(
            read(source),
            `/* keep block */
fn main() -> i32 {
    return 0;
}
`,
        );
    },
    formats_named_test_declarations(context) {
        const trial = context.workspace();
        const source = trial.path("named.zeo");
        write(
            source,
            `use testing;
test "one" {
	try testing.expect(true);\x20\x20
}
`,
        );
        const result = trial.zeo(["fmt", "named.zeo"]);
        succeed(result);
        assert.equal(
            read(source),
            `use testing;

test "one" {
    try testing.expect(true);
}
`,
        );
    },
    formats_cpp_imports_without_silently_accepting_unbound_calls(context) {
        const trial = context.workspace();
        const source = trial.path("cpp.zeo");
        write(trial.path("math.hpp"), "");
        write(
            source,
            `cpp import math from "math.hpp" { demo::Accumulator; std::vector<int32_t> as IntVector; demo::Box { read<demo::Number>( ) const as read_number; } macro DEMO_COUNT as count; }
fn main() -> i32 { return 0; }
`,
        );
        let result = trial.zeo(["fmt", "cpp.zeo"]);
        succeed(result);
        const formatted = read(source);
        assert.ok(
            formatted.includes(`cpp import math from "math.hpp" {
    demo::Accumulator;
`),
            `${formatted}`,
        );
        assert.ok(
            formatted.includes(`std::vector<int32_t> as IntVector;
`),
            `${formatted}`,
        );
        assert.ok(
            formatted.includes(`    demo::Box {
        read<demo::Number>() const as read_number;
    }`),
            `${formatted}`,
        );
        assert.ok(formatted.includes("macro DEMO_COUNT as count;"), `${formatted}`);
        assert.ok(trial.zeo(["fmt", "--check", "cpp.zeo"]).status === 0);
        result = trial.zeo(["check", "cpp.zeo"]);
        reject(result);
        const error = result.stderr;
        assert.ok(
            error.includes("requires libclang") || error.includes("not found or is unsupported"),
            `${error}`,
        );
        write(
            source,
            `cpp import math from "math.hpp";
fn main() -> i32 { return 0; }
`,
        );
        assert.ok(trial.zeo(["fmt", "cpp.zeo"]).status === 0);
        assert.ok(read(source).startsWith('cpp import math from "math.hpp";'));
    },
    locates_cpp_headers_before_importing_declarations(context) {
        const trial = context.workspace();
        write(trial.path("cpp.zeo"), 'cpp import math from "missing.hpp" { demo::answer; }');
        const result = trial.zeo(["check", "cpp.zeo"]);
        reject(result);
        const error = result.stderr;
        assert.ok(error.includes("missing.hpp"), `${error}`);
        assert.ok(error.includes("cpp.zeo:1"), `${error}`);
    },
    formats_nested_cpp_member_selections_idempotently(context) {
        const trial = context.workspace();
        const source = trial.path("members.zeo");
        write(
            source,
            `cpp /* native */ import api from "api.hpp" { demo::Box<unsigned int, double> as Box { new; operator() as next; operator[] as get; operator<=> as compare; operator, as comma; operator bool as ready; value; } value demo::Point as Point; value; value as item; value { size; } demo::answer; }
`,
        );
        const result = trial.zeo(["fmt", "members.zeo"]);
        succeed(result);
        assert.equal(
            read(source),
            `cpp /* native */ import api from "api.hpp" {
` +
                `    demo::Box<unsigned int, double> as Box {
` +
                `        new;
` +
                `        operator() as next;
` +
                `        operator[] as get;
` +
                `        operator<=> as compare;
` +
                `        operator, as comma;
` +
                `        operator bool as ready;
` +
                `        value;
` +
                `    }
` +
                `    value demo::Point as Point;
` +
                `    value;
` +
                `    value as item;
` +
                `    value {
` +
                `        size;
` +
                `    }
` +
                `    demo::answer;
` +
                `}
`,
        );
        assert.ok(trial.zeo(["fmt", "--check", "members.zeo"]).status === 0);
    },
    formats_cpp_signatures_idempotently(context) {
        const trial = context.workspace();
        const source = trial.path("overloads.zeo");
        write(
            source,
            `cpp import api from "api.hpp" { find ( const ns :: Box< ns::Box<ns::Box<int>>> * , unsigned long &, int [2] )as test_find; View { operator() as implicit; operator() ( )const as zero; operator()(int) as one; at(void); } ns :: Sized<int, - 2, true> as Sized { read ( ns::Sized<int, + 3> )const; } ns :: Default<> as Default; }
`,
        );
        const result = trial.zeo(["fmt", "overloads.zeo"]);
        succeed(result);
        assert.equal(
            read(source),
            `cpp import api from "api.hpp" {
` +
                `    find(const ns::Box<ns::Box<ns::Box<int>>>*, unsigned long&, int[2]) as test_find;
` +
                `    View {
` +
                `        operator() as implicit;
` +
                `        operator()() const as zero;
` +
                `        operator()(int) as one;
` +
                `        at(void);
` +
                `    }
` +
                `    ns::Sized<int, -2, true> as Sized {
` +
                `        read(ns::Sized<int, +3>) const;
` +
                `    }
` +
                `    ns::Default<> as Default;
` +
                `}
`,
        );
        assert.ok(trial.zeo(["fmt", "--check", "overloads.zeo"]).status === 0);
    },
    rejects_malformed_cpp_imports_at_the_declaration(context) {
        const trial = context.workspace();
        const source = trial.path("invalid.zeo");
        for (const [text, expected] of [
            ["cpp import math from math.hpp { demo::Accumulator; }", "quoted header"],
            ['cpp import math from "math.hpp" {}', "at least one declaration"],
            ['cpp import math from "math.hpp" { std::vector<i32; }', "unclosed '<'"],
            ['cpp import math from "math.hpp" { demo::::Accumulator; }', "invalid C++ namespace separator"],
            [
                'cpp import math from "math.hpp" { Counter {} }',
                "C++ class selection block must list at least one member",
            ],
            [
                'cpp import math from "math.hpp" { macro COUNT { value; } }',
                "C++ macro selection cannot list class members",
            ],
            [
                'cpp import math from "math.hpp" { value Point { x; } }',
                "C++ value selection cannot list class members",
            ],
            [
                'cpp import math from "math.hpp" { macro value Point; }',
                "C++ value selection cannot be combined with macro",
            ],
            [
                'cpp import math from "math.hpp" { value macro Point; }',
                "C++ value selection cannot be combined with macro",
            ],
            [
                'cpp import math from "math.hpp" { Counter { operator+; } }',
                "C++ operator selection requires an alias",
            ],
            ['cpp import math from "math.hpp" { f(int,); }', "expected a C++ parameter type"],
            ['cpp import math from "math.hpp" { f(, int); }', "expected a C++ parameter type"],
            ['cpp import math from "math.hpp" { f(Owner<int); }', "expected a C++ parameter type"],
            ['cpp import math from "math.hpp" { macro FLAG(); }', "signatures can only select functions"],
            ['cpp import math from "math.hpp" { value Point(); }', "signatures can only select functions"],
            [
                'cpp import math from "math.hpp" { Counter() { new; } }',
                "signatures can only select functions",
            ],
            [
                'cpp import math from "math.hpp" { f() const; }',
                "free function selections cannot specify const",
            ],
            [
                'cpp import math from "math.hpp" { Counter { new() const; } }',
                "constructors cannot specify const",
            ],
        ]) {
            write(source, text);
            const result = trial.zeo(["check", "invalid.zeo"]);
            reject(result);
            const diagnostic = result.stderr;
            assert.ok(diagnostic.includes(expected), `${diagnostic}`);
            assert.ok(diagnostic.includes("invalid.zeo:1:"), `${diagnostic}`);
            assert.ok(diagnostic.includes("E0001"), `${diagnostic}`);
        }
    },
    formats_wrapped_lists_records_and_match_arms(context) {
        const trial = context.workspace();
        const source = trial.path("layout.zeo");
        write(
            source,
            `struct Reply { code: i32, length: usize }
fn choose(first: i32, second: i32, third: i32, fourth: i32, fifth: i32, sixth: i32, seventh: i32) -> i32 { match first { Result.Ok(value) => { return value; } Result.Err(error) => { const fallback = second; return fallback; } } }
`,
        );
        const result = trial.zeo(["fmt", "layout.zeo"]);
        succeed(result);
        const formatted = read(source);
        assert.ok(
            formatted.includes(`struct Reply {
    code: i32,
    length: usize,
}`),
            `${formatted}`,
        );
        assert.ok(
            formatted.includes(`fn choose(
    first: i32,
`),
        );
        assert.ok(
            formatted.includes(`    seventh: i32,
) -> i32 {`),
        );
        assert.ok(formatted.includes("Result.Ok(value) => { return value; }"));
        assert.ok(
            formatted.includes(`Result.Err(error) => {
`),
        );
        assert.ok(trial.zeo(["fmt", "--check", "layout.zeo"]).status === 0);
    },
    keeps_comments_and_indents_code_after_them(context) {
        const trial = context.workspace();
        const source = trial.path("comments.zeo");
        write(
            source,
            `fn main() -> i32 { // keep this
return 0; }
`,
        );
        const result = trial.zeo(["fmt", "comments.zeo"]);
        succeed(result);
        assert.equal(
            read(source),
            `fn main() -> i32 { // keep this
    return 0;
}
`,
        );
        assert.ok(trial.zeo(["fmt", "comments.zeo", "--check"]).status === 0);
    },
    keeps_array_types_inline_and_wraps_long_record_values(context) {
        const trial = context.workspace();
        const source = trial.path("records.zeo");
        write(
            source,
            `struct Wide { first: usize, second: usize, third: usize, fourth: usize }
fn make() -> Wide { var slots: [u8; 256] = [0; 256]; return Wide { first: 123456789, second: 123456789, third: 123456789, fourth: 123456789 }; }
`,
        );
        const result = trial.zeo(["fmt", "records.zeo"]);
        succeed(result);
        const formatted = read(source);
        assert.ok(formatted.includes("var slots: [u8; 256] = [0; 256];"), `${formatted}`);
        assert.ok(
            formatted.includes(`return Wide {
`),
            `${formatted}`,
        );
        assert.ok(
            formatted.includes(`        fourth: 123456789,
    };`),
            `${formatted}`,
        );
        assert.ok(trial.zeo(["fmt", "records.zeo", "--check"]).status === 0);
    },
    wraps_a_signature_whose_result_was_on_the_next_line(context) {
        const trial = context.workspace();
        const source = trial.path("signature.zeo");
        write(
            source,
            `fn compute(first: i32, second: i32, third: i32, fourth: i32, fifth: i32)
    -> Result<(i32, i32, i32, i32, i32), i32> { return Result.Ok((first, second, third, fourth, fifth)); }
`,
        );
        const result = trial.zeo(["fmt", "signature.zeo"]);
        succeed(result);
        const formatted = read(source);
        assert.ok(
            formatted.startsWith(`fn compute(
`),
            `${formatted}`,
        );
        assert.ok(trial.zeo(["fmt", "signature.zeo", "--check"]).status === 0);
    },
    keeps_specialization_and_keyword_parentheses_together(context) {
        const trial = context.workspace();
        const source = trial.path("spacing.zeo");
        write(
            source,
            `fn value<'a>(ptr: &'a mut i32) -> i32 { const copy = core.num.assert_exact::<i32>(1); return (*ptr) + copy; }
`,
        );
        const result = trial.zeo(["fmt", "spacing.zeo"]);
        succeed(result);
        const formatted = read(source);
        assert.ok(formatted.includes("assert_exact::<i32>(1)"), `${formatted}`);
        assert.ok(formatted.includes("return (*ptr) + copy;"), `${formatted}`);
        assert.ok(trial.zeo(["fmt", "spacing.zeo", "--check"]).status === 0);
    },
    preserves_byte_character_literals(context) {
        const trial = context.workspace();
        const source = trial.path("bytes.zeo");
        write(
            source,
            `fn main() -> i32 {
	const slash: u8 = b'/';\x20\x20
	return 0;
}
`,
        );
        const result = trial.zeo(["fmt", "bytes.zeo"]);
        succeed(result);
        assert.equal(
            read(source),
            `fn main() -> i32 {
    const slash: u8 = b'/';
    return 0;
}
`,
        );
    },
    formats_comptime_if_chains_idempotently(context) {
        const trial = context.workspace();
        const source = trial.path("comptime_if.zeo");
        write(
            source,
            `fn main() -> i32 {
	const x = comptime if intrinsic.comptime.is_host() { 1 } else if false { 2 } else comptime if false { 3 } else { 4 };
	comptime if intrinsic.comptime.is_wasm() {
		return 99;
	} else {
		return x;
	}
}
`,
        );
        const result = trial.zeo(["fmt", "comptime_if.zeo"]);
        succeed(result);
        const formatted = read(source);
        assert.ok(formatted.includes("comptime if intrinsic.comptime.is_host()"), `${formatted}`);
        assert.ok(formatted.includes("else comptime if false"), `${formatted}`);
        assert.ok(trial.zeo(["fmt", "comptime_if.zeo", "--check"]).status === 0);
        assert.ok(trial.zeo(["fmt", "comptime_if.zeo"]).status === 0);
        assert.equal(read(source), formatted);
    },
    formats_bare_struct_literals_tuple_structs_and_generic_blocks_idempotently(context) {
        const trial = context.workspace();
        const source = trial.path("structs.zeo");
        write(
            source,
            `pub struct Port(private u16);
struct Point { x: i32, y: i32 }
fn build_pair(flag: bool) -> Result<i32, i32> { return Result.Ok(1); }
fn use_literals(r: i32, x: i32, y: i32) -> Point {
	const p = Point { x, y };
	const sum = Point { x: 1, y: 2 } + Point { x: 3, y: 4 };
	match r {
		Reading.Point { x, y } => Point { x, y },
		_ => p,
	}
	return sum;
}
`,
        );
        const result = trial.zeo(["fmt", "structs.zeo"]);
        succeed(result);
        const formatted = read(source);
        assert.ok(formatted.includes("pub struct Port(private u16);"), `${formatted}`);
        assert.ok(formatted.includes("const p = Point { x, y };"), `${formatted}`);
        assert.ok(
            formatted.includes("const sum = Point { x: 1, y: 2 } + Point { x: 3, y: 4 };"),
            `${formatted}`,
        );
        assert.ok(formatted.includes("Reading.Point { x, y } => Point { x, y },"), `${formatted}`);
        assert.ok(
            formatted.includes(`fn build_pair(flag: bool) -> Result<i32, i32> {
`),
            `${formatted}`,
        );
        assert.ok(trial.zeo(["fmt", "structs.zeo", "--check"]).status === 0);
        assert.ok(trial.zeo(["fmt", "structs.zeo"]).status === 0);
        assert.equal(read(source), formatted);
    },
    formats_transparent_derive_and_ord_impls_idempotently(context) {
        const trial = context.workspace();
        const source = trial.path("transparent_derive.zeo");
        write(
            source,
            `pub repr( transparent ) derive( Eq , Ord ) struct Port(private u16);
derive(Eq, Ord) enum Alg { Sha256, Blake3 }
struct Num(pub i32);
impl Eq for Num {
fn eq(left: &Self, right: &Self) -> bool { return left.0 == right.0; }
}
impl Ord for Num {
fn cmp(left: &Self, right: &Self) -> Order {
	if left.0 < right.0 { return Order.Less; }
	if left.0 > right.0 { return Order.Greater; }
	return Order.Equal;
}
}
`,
        );
        const result = trial.zeo(["fmt", "transparent_derive.zeo"]);
        succeed(result);
        const formatted = read(source);
        assert.ok(
            formatted.includes("pub repr(transparent) derive(Eq, Ord) struct Port(private u16);"),
            `${formatted}`,
        );
        assert.ok(formatted.includes("derive(Eq, Ord) enum Alg { Sha256, Blake3 }"), `${formatted}`);
        assert.ok(
            formatted.includes(`    fn cmp(left: &Self, right: &Self) -> Order {
`),
            `${formatted}`,
        );
        assert.ok(trial.zeo(["fmt", "transparent_derive.zeo", "--check"]).status === 0);
        assert.ok(trial.zeo(["fmt", "transparent_derive.zeo"]).status === 0);
        assert.equal(read(source), formatted);
    },
};
