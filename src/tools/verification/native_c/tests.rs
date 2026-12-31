use super::*;
use crate::verification::{Options, export, tests::source};

const PILOT: &str = "
fn bump(x: i8) -> i8 { return x + 1; }
fn route(x: i3, flag: bool) -> i3 {
    const raised = x + 1;
    if flag && x < 2 { return raised; }
    return x - 1;
}
fn compete(x: i3) -> i3 { return (x + 1) + (x / 0); }
fn short(flag: bool) -> bool { return flag && 1 / 0 == 0; }
fn raw_mul() -> u16 { return 65535 * 65535; }
fn uncovered(x: u16) -> u16 { return x; }
";

fn artifacts(profile: &str) -> (Program, Vec<FunctionEntry>, String) {
    let (project, program) = source(PILOT);
    let entries = export(
        &project,
        &program,
        &["bump", "route", "compete", "short", "raw_mul", "uncovered"]
            .map(|name| Selector::new("input.zeo", name)),
        Options {
            profile,
            runtime_checks: true,
        },
    )
    .unwrap()
    .manifest
    .functions;
    let profile = crate::config::Profile::named(profile).unwrap();
    let c = crate::c::emit(&program, &project, &profile, false, None)
        .unwrap()
        .remove(0)
        .code;
    (program, entries, c)
}

fn changed(c: &str, from: &str, to: &str) -> String {
    assert!(c.contains(from), "{from}");
    c.replacen(from, to, 1)
}

#[test]
fn covers_finite_ir_functions_over_real_c_in_both_profiles() {
    for profile in ["iteration", "debug"] {
        let (program, entries, c) = artifacts(profile);
        let evidence = validate(&program, &entries, &c).unwrap();
        assert_eq!(evidence.covered.len(), 5);
        assert_eq!(
            evidence
                .covered
                .iter()
                .map(|entry| entry.inputs_checked)
                .sum::<usize>(),
            283
        );
        assert_eq!(evidence.uncovered[0].function.declaration, "uncovered");
        assert_ne!(
            evidence.covered[0].checked_function_sha256,
            evidence.c_sha256
        );
    }
}

#[test]
fn rejects_mutations_to_c_operators_helpers_traps_and_definedness() {
    let (program, entries, c) = artifacts("iteration");
    let cases = [
        ("zeo_calculate(0,", "zeo_calculate(1,", "outcome mismatch"),
        (
            "zeo_calculate(0,",
            "zeo_wrong_calculate(0,",
            "unexpected token",
        ),
        ("zeo_t4 < zeo_t5", "zeo_t4 > zeo_t5", "outcome mismatch"),
        ("if (value.error != 0)", "if (0)", "runtime envelope"),
        ("ZEO_CHECK(!b)", "ZEO_CHECK(b)", "runtime envelope"),
        (
            "zeo_decode_signed(zeo_require_number(zeo_calculate(0, (uint64_t)(zeo_t0), (uint64_t)(zeo_t1), 8, true), NULL, 0), 8)",
            "(zeo_t0 + zeo_t1)",
            "out-of-range conversion",
        ),
        (
            "return zeo_t2;",
            "int8_t zeo_t90; return zeo_t90;",
            "uninitialized C local",
        ),
    ];
    for (from, to, diagnostic) in cases {
        let mutant = changed(&c, from, to);
        let err = validate(&program, &entries, &mutant)
            .err()
            .expect("accepted a C mutation")
            .render();
        assert!(err.contains(diagnostic), "{err}");
    }
    let raw_mul = c
        .lines()
        .find(|line| line.contains("zeo_calculate(2,"))
        .unwrap();
    let mutant = changed(&c, raw_mul, "uint16_t zeo_t2 = zeo_t0 * zeo_t1;");
    let err = validate(&program, &entries, &mutant)
        .err()
        .unwrap()
        .render();
    assert!(err.contains("signed C arithmetic overflow"), "{err}");
}

#[test]
fn observes_first_trap_and_lazy_boolean_rhs() {
    let (program, entries, c) = artifacts("iteration");
    let entry = entries
        .iter()
        .find(|entry| entry.selector.declaration == "compete")
        .unwrap();
    let function = &program.functions[entry.checked_index];
    let definitions = c.split_once("#define ZEO_EXPORT\n").unwrap().1;
    let tokens = syntax::tokens(definitions).unwrap();
    let defs = syntax::Definitions::new(&tokens).unwrap();
    let definition = defs.function(&function.symbol).unwrap();
    let selected = syntax::parse(definition).unwrap();
    assert_eq!(
        machine::run(&selected, &[3]),
        Err(Fault::Trap(Trap::Overflow))
    );
    assert_eq!(
        machine::run(&selected, &[2]),
        Err(Fault::Trap(Trap::DivisionByZero))
    );

    let definition = c
        .find(&format!(" {}(int8_t zeo_v0) {{", function.symbol))
        .unwrap();
    let relative = |marker| definition + c[definition..].find(marker).unwrap();
    let left = relative("int8_t zeo_t0 =");
    let right = relative("int8_t zeo_t4 =");
    let join = relative("int8_t zeo_t8 =");
    let reordered = format!(
        "{}{}{}{}",
        &c[..left],
        &c[right..join],
        &c[left..right],
        &c[join..]
    );
    let error = validate(&program, &entries, &reordered)
        .err()
        .unwrap()
        .render();
    assert!(
        error.contains("outcome mismatch") && error.contains("C Err(Trap(DivisionByZero))"),
        "{error}"
    );

    let mutant = changed(&c, "if (zeo_t0) {", "if (!zeo_t0) {");
    let error = validate(&program, &entries, &mutant)
        .err()
        .unwrap()
        .render();
    assert!(error.contains("outcome mismatch"), "{error}");
}

#[test]
fn c_promotions_and_short_circuit_are_independent_of_helper_shapes() {
    let run = |c| machine::run(&syntax::parse(&syntax::tokens(c).unwrap()).unwrap(), &[]);
    assert_eq!(
        run("int32_t zeo_f(void) { return (uint8_t)255 + (uint8_t)1; }"),
        Ok(256)
    );
    assert_eq!(
        run("int32_t zeo_f(void) { return -1 < (uint32_t)1; }"),
        Ok(0)
    );
    assert_eq!(
        run("int32_t zeo_f(void) { return (uint8_t)0 && 1 / 0; }"),
        Ok(0)
    );
    assert_eq!(
        run("int32_t zeo_f(void) { return (uint8_t)1 && 1 / 0; }"),
        Err(Fault::Undefined("zero divisor in raw C arithmetic")),
    );
    assert!(
        syntax::parse(&syntax::tokens("int32_t zeo_f(void) { return --1; }").unwrap()).is_err()
    );
}
