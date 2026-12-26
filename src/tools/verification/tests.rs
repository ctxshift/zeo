use super::*;
use crate::check;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "law_tests.rs"]
mod law_tests;

const OPTIONS: Options<'_> = Options {
    profile: "iteration",
    runtime_checks: true,
};
const WITNESSES: &str = include_str!("../../../verification/lean/tests/witnesses.zeo");
const CONTROL: &str = include_str!("../../../verification/lean/tests/export-control.zeo");

fn directory() -> (PathBuf, crate::Scratch) {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = PathBuf::from(format!(
        "target/lean-export-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
    ));
    std::fs::create_dir_all(&path).unwrap();
    (path.clone(), crate::Scratch(path))
}

pub(super) fn source(text: &str) -> (Project, Program) {
    let (path, _scratch) = directory();
    let input = path.join("input.zeo");
    std::fs::write(
        &input,
        format!("{text}\nfn main() -> i32 {{ return 0; }}\n"),
    )
    .unwrap();
    checked(&input)
}

fn checked(input: &Path) -> (Project, Program) {
    let project = Project::load(input).unwrap_or_else(|failure| panic!("{}", failure.render()));
    let program = check::check(&project).unwrap_or_else(|failure| panic!("{}", failure.render()));
    (project, program)
}

fn export_one(project: &Project, program: &Program, name: &str) -> Result<Export, Failure> {
    export(
        project,
        program,
        &[Selector::new(logical_source(&project.sources[0]), name)],
        OPTIONS,
    )
}

fn reject(text: &str, name: &str, expected: &[&str]) {
    let (project, program) = source(text);
    let failure = export_one(&project, &program, name)
        .err()
        .expect("export should fail");
    let message = failure.render();
    for expected in expected {
        assert!(message.contains(expected), "{message}");
    }
    assert!(failure.diagnostics[0].primary.is_some(), "{message}");
}

fn witnesses(project: &Project) -> Vec<Selector> {
    let source = &project.sources[0];
    source
        .unit
        .functions
        .iter()
        .filter(|decl| decl.parameters.is_empty() && decl.result.token.text == "i128")
        .map(|decl| Selector::new(logical_source(source), &decl.name.text))
        .collect()
}

#[test]
fn deterministic_semantic_export_keeps_native_c() {
    let (project, program) = source(WITNESSES);
    let profile = crate::config::Profile::named("iteration").unwrap();
    let before = crate::c::emit(&program, &project, &profile, false, None)
        .unwrap()
        .into_iter()
        .map(|unit| unit.code)
        .collect::<Vec<_>>();
    let mut roots = witnesses(&project);
    assert!(roots.len() > 40);
    let first = export(&project, &program, &roots, OPTIONS).unwrap();
    roots.reverse();
    let second = export(&project, &check::check(&project).unwrap(), &roots, OPTIONS).unwrap();
    assert_eq!(first.model, second.model);
    assert_eq!(
        first.manifest.json().unwrap(),
        second.manifest.json().unwrap()
    );
    assert_eq!(first.manifest.state, "exported");
    assert_eq!(first.manifest.sources[0].logical, "input.zeo");
    assert!(!first.model.contains("sorry"));
    let callee = first
        .manifest
        .function(&Selector::new("input.zeo", "read_reading"))
        .unwrap();
    let caller = first
        .manifest
        .function(&Selector::new("input.zeo", "guarded_scope"))
        .unwrap();
    assert!(
        first
            .model
            .find(&format!("def {}", callee.lean_name))
            .unwrap()
            < first
                .model
                .find(&format!("def {}", caller.lean_name))
                .unwrap()
    );
    assert_eq!(callee.parameters[0].ty.zeo, "input.zeo#Reading");
    assert_eq!(callee.result.zeo, "i7");
    assert!(
        first
            .manifest
            .types
            .iter()
            .any(|entry| matches!(entry.shape, TypeShape::Enum { .. }))
    );
    let after = crate::c::emit(&program, &project, &profile, false, None)
        .unwrap()
        .into_iter()
        .map(|unit| unit.code)
        .collect::<Vec<_>>();
    assert_eq!(before, after);
}

#[test]
fn private_functions_and_types_use_logical_identities() {
    let (path, _scratch) = directory();
    for (file, literal, root) in [("a.zeo", 2, "first"), ("b.zeo", 3, "second")] {
        std::fs::write(
            path.join(file),
            format!(
                "private struct Value {{ item: i8 }}\n\
             private fn helper(value: Value) -> i8 {{ return value.item; }}\n\
             fn {root}() -> i8 {{ return helper(Value {{ item: {literal} }}); }}\n"
            ),
        )
        .unwrap();
    }
    std::fs::write(path.join("main.zeo"), "fn main() -> i32 { return 0; }").unwrap();
    let (project, program) = checked(&path);
    let first = Selector::new("a.zeo", "helper");
    let second = Selector::new("b.zeo", "helper");
    let roots = [
        Selector::new("a.zeo", "first"),
        Selector::new("b.zeo", "second"),
    ];
    let result = export(&project, &program, &roots, OPTIONS).unwrap();
    let names = [
        result.manifest.function(&first).unwrap(),
        result.manifest.function(&second).unwrap(),
    ];
    assert_ne!(names[0].lean_name, names[1].lean_name);
    assert_ne!(
        names[0].parameters[0].ty.lean,
        names[1].parameters[0].ty.lean
    );
    assert_eq!(names[0].parameters[0].ty.zeo, "a.zeo#Value");
    assert_eq!(names[1].parameters[0].ty.zeo, "b.zeo#Value");
    let mut ambiguous = program.clone();
    ambiguous
        .functions
        .push(ambiguous.functions[names[0].checked_index].clone());
    let error = export(&project, &ambiguous, &[first], OPTIONS)
        .err()
        .unwrap();
    assert!(error.render().contains("ambiguous checked body"));
}

#[test]
fn rejects_reachable_effects_and_recursive_calls() {
    for (text, expected) in [
        (
            "fn root() -> void { for i in 0..4 { _ = i; } }",
            "for loops",
        ),
        ("fn root() -> void { unsafe {} }", "unsafe blocks"),
        ("fn root() -> void { defer {} }", "defer"),
        (
            "fn take(x: i8) -> i8 { return x; }\n\
             fn root() -> i8 { tail return take(if true { return 1; } else { return 2; }); }",
            "tail-return directives",
        ),
        (
            "fn take(x: i8) -> i8 { return x; }\n\
             fn root() -> i8 { dispatch match take(if true { return 1; } else { return 2; }) { _ => { return 3; } } }",
            "dispatch match",
        ),
        ("fn root(x: isize) -> isize { return x; }", "isize"),
        (
            "fn root() -> i8 { return root(); }",
            "requires a [law.recursion] measure",
        ),
        (
            "fn root() -> i8 { return helper(); } fn helper() -> i8 { return root(); }",
            "input.zeo#root -> input.zeo#helper -> input.zeo#root",
        ),
        (
            "extern C fn foreign() -> i8; fn root() -> i8 { return unsafe_value(); } fn unsafe_value() -> i8 { unsafe { return foreign(); } }",
            "unsafe blocks",
        ),
        (
            "use intrinsic; fn root() -> i8 { return intrinsic.num.assert_exact(i8, 1.0); }",
            "integer literal spelling",
        ),
        (
            "use intrinsic; fn root() -> Option<i8> { return intrinsic.num.round(i8, 1, intrinsic.num.nearest_even); }",
            "rounding conversions",
        ),
    ] {
        reject(text, "root", &[expected]);
    }
    reject(
        "extern C fn foreign() -> i8;",
        "foreign",
        &["foreign function boundaries"],
    );
    reject(
        "fn helper() -> bool { while false {} return true; } fn root() -> bool { return false && helper(); }",
        "root",
        &["calls to functions with loops", "input.zeo#helper"],
    );
    reject(
        "fn helper() -> void { var x: f32 = 1.0; _ = x; } fn root() -> void { if false { helper(); } }",
        "root",
        &["f32", "input.zeo#root -> input.zeo#helper"],
    );
    reject(
        "enum E { A, B(f32), } fn root(x: E) -> E { return x; }",
        "root",
        &["f32", "through checked types"],
    );
}

#[test]
fn final_checked_program_omits_eliminated_operations() {
    let (project, program) = source(
        "use intrinsic; const chosen: bool = true; fn constant() -> i8 { return 6; }\n\
         fn root() -> i8 {\n\
           const x = comptime if chosen { const n: i8 = intrinsic.comptime.eval(constant()); n } else { unsafe {} 3 };\n\
           return x;\n\
           while false {}\n\
         }",
    );
    let result = export_one(&project, &program, "root").unwrap();
    assert_eq!(result.manifest.functions.len(), 1);
    assert!(result.model.contains("Word.ofInt (Zeo.IntType.i 8) (6)"));
    assert!(
        result.manifest.sources[0].sha256 == fingerprint::bytes(project.sources[0].text.as_bytes())
    );
}

#[test]
fn unresolved_roots_targets_and_types_fail_closed() {
    let (project, program) = source("fn root(x: i8) -> i8 { return x; }");
    let error = export_one(&project, &program, "missing").err().unwrap();
    assert!(error.render().contains("no Zeo declaration"));
    let index = program
        .functions
        .iter()
        .position(|f| f.offset == project.sources[0].unit.functions[0].name.offset)
        .unwrap();
    let mut bad_call = program.clone();
    let check::Statement::Return {
        value: Some(value), ..
    } = &mut bad_call.functions[index].body[0]
    else {
        panic!("return missing");
    };
    value.kind = check::ExpressionKind::Call(usize::MAX, Vec::new());
    let error = export_one(&project, &bad_call, "root").err().unwrap();
    assert!(error.render().contains("unresolved checked call"));
    let (project, mut program) = source("struct T { x: i8 } fn root(x: T) -> T { return x; }");
    program.types.definitions.clear();
    let error = export_one(&project, &program, "root").err().unwrap();
    assert!(error.render().contains("unresolved checked type"));
}

#[test]
#[ignore = "writes Lean models for the opt-in pinned toolchain comparison"]
fn generate_comparison_models() {
    let output = Path::new("target/lean-export-tests");
    std::fs::create_dir_all(output).unwrap();
    let (project, program) = source(WITNESSES);
    let result = export(&project, &program, &witnesses(&project), OPTIONS).unwrap();
    let mut model = result.model;
    model.push_str(
        "private def printWitness (name : String) (outcome : Zeo.Outcome (Zeo.Word (Zeo.IntType.i 128))) : IO Unit :=\n\
         \x20 match outcome with\n\
         \x20 | .ok value => IO.println (name ++ \"\\t\" ++ toString (Zeo.toInt value))\n\
         \x20 | .failed reason =>\n\
         \x20   let message := match reason with\n\
         \x20   | .integerOverflow => \"integer overflow\"\n\
         \x20   | .divisionByZero => \"division by zero\"\n\
         \x20   | .invalidShiftCount => \"invalid shift count\"\n\
         \x20   | .numericConversionFailed => \"numeric conversion failed\"\n\
         \x20   | .arrayIndexOutOfBounds => \"array index out of bounds\"\n\
         \x20   | .sliceIndexOutOfBounds => \"slice index out of bounds\"\n\
         \x20   | .subsliceOutOfBounds => \"subslice out of bounds\"\n\
         \x20   IO.println (name ++ \"\\t\" ++ message)\n\n\
         def main : IO Unit := do\n",
    );
    for root in &result.manifest.roots {
        let entry = result.manifest.function(root).unwrap();
        let _ = writeln!(
            model,
            "  printWitness \"{}\" {}",
            root.declaration, entry.lean_name
        );
    }
    std::fs::write(output.join("Witnesses.lean"), model).unwrap();
    std::fs::write(
        output.join("manifest.json"),
        result.manifest.json().unwrap(),
    )
    .unwrap();

    let (directory, _scratch) = directory();
    let input = directory.join("export-control.zeo");
    std::fs::write(&input, CONTROL).unwrap();
    let (project, program) = checked(&input);
    let result = export_one(&project, &program, "main").unwrap();
    let main = result
        .manifest
        .function(&Selector::new("export-control.zeo", "main"))
        .unwrap();
    std::fs::write(
        output.join("Control.lean"),
        format!(
            "{}#guard decide ({} = .ok (Zeo.Word.ofInt (Zeo.IntType.i 32) 0))\n",
            result.model, main.lean_name
        ),
    )
    .unwrap();

    let stress_input = output.join("Stress.zeo");
    let mut source = guarded_literals(20).replace("fn f(", "fn guarded(");
    source.push_str(&increments(1000).replace("fn f(", "fn increment("));
    source.push_str(&nested_increments(20).replace("fn f(", "fn nested_short("));
    source.push_str(&nested_increments(100).replace("fn f(", "fn nested_long("));
    source.push_str(
        "\nfn main() -> i32 {\n\
         if guarded(20, true) != 20 || guarded(20, false) != 0 || guarded(21, true) != 0 { return 1; }\n\
         if increment(7) != 1007 { return 2; }\n\
         if nested_short(1, true) != 21 || nested_short(1, false) != 1 { return 3; }\n\
         if nested_long(1, true) != 101 || nested_long(1, false) != 1 { return 4; }\n\
         return 0; }\n",
    );
    std::fs::write(&stress_input, source).unwrap();
    let (project, program) = checked(&stress_input);
    let result = export_one(&project, &program, "main").unwrap();
    let main = result
        .manifest
        .function(&Selector::new("Stress.zeo", "main"))
        .unwrap();
    std::fs::write(output.join("Stress.lean"), format!(
        "{}#eval show IO Unit from do\n  unless decide ({} = .ok (Zeo.Word.ofInt (Zeo.IntType.i 32) 0)) do\n    throw (IO.userError \"stress witness returned an unexpected outcome\")\n",
        result.model, main.lean_name,
    )).unwrap();
}

#[test]
fn defer_in_selected_constant_keeps_folding_and_rejects_export() {
    let with_defer = "fn f(x: i8) -> i8 {\n\
        const limit: i8 = comptime if true { defer {} 42 } else { 0 };\n\
        return match x { limit => { 1 } _ => { 2 } };\n\
        }";
    let (project, program) = source(with_defer);
    let diagnostic = export_one(&project, &program, "f")
        .err()
        .expect("defer must reject export");
    assert!(
        diagnostic
            .render()
            .contains("defer and errdefer are unsupported")
    );
    let (plain_project, plain_program) = source(&with_defer.replace("defer {} ", ""));
    let profile = crate::config::Profile::named("iteration").unwrap();
    let emit = |project, program| {
        crate::c::emit(program, project, &profile, false, None)
            .unwrap()
            .into_iter()
            .map(|unit| unit.code)
            .collect::<Vec<_>>()
    };
    for body in [&program.functions[0].body, &plain_program.functions[0].body] {
        assert!(body.iter().any(|stmt| matches!(stmt,
            check::Statement::Local(_, check::Expression {
                kind: check::ExpressionKind::Integer(value), ..
            }) if value == "42")));
    }
    let without_locations = |code: &[String]| {
        code.iter()
            .flat_map(|unit| unit.lines())
            .filter(|line| !line.starts_with("#line "))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(
        without_locations(&emit(&project, &program)),
        without_locations(&emit(&plain_project, &plain_program)),
    );
}

fn guarded_literals(count: usize) -> String {
    let mut program = String::from("fn f(x: i8, b: bool) -> i8 { return match x {\n");
    for value in 1..=count {
        let _ = writeln!(program, "{value} if b => {{ {value} }}");
    }
    program.push_str("_ => { 0 } }; }");
    program
}

#[test]
fn guarded_literal_match_output_grows_proportionally() {
    let size = |count| {
        let (project, program) = source(&guarded_literals(count));
        export_one(&project, &program, "f").unwrap().model.len()
    };
    let (small, large) = (size(5), size(10));
    assert!(
        large < 3 * small,
        "5 arms: {small} bytes, 10 arms: {large} bytes"
    );
}

#[test]
fn branch_joins_share_suffixes_with_different_initialized_slots() {
    let mut text = "fn f(b: bool) -> i8 {\nvar total: i8 = 0;\n".to_owned();
    for id in 0..20 {
        let _ = writeln!(
            text,
            "var x{id}: i8;\nif b {{ x{id} = 1; total += x{id}; }}"
        );
    }
    text.push_str("return total; }");
    let (project, program) = source(&text);
    let model = export_one(&project, &program, "f").unwrap().model;
    assert_eq!(model.matches("Zeo.Word.binary .trap .add").count(), 20);
}

fn increments(count: usize) -> String {
    format!(
        "fn f(x: i32) -> i32 {{ var n = x; {} return n; }}",
        "n += 1; ".repeat(count)
    )
}

#[test]
fn long_statement_sequence_exports_on_the_debug_stack() {
    let (project, program) = source(&increments(1000));
    let result = export_one(&project, &program, "f").unwrap();
    assert_eq!(
        result.model.matches("Zeo.Word.binary .trap .add").count(),
        1000
    );
}

fn nested_increments(count: usize) -> String {
    format!(
        "fn f(x: i32, b: bool) -> i32 {{ var n = x; if b {{ {} }} return n; }}",
        "n += 1; ".repeat(count),
    )
}

#[test]
fn nested_and_guarded_continuations_use_shared_definitions() {
    for text in [guarded_literals(20), nested_increments(100)] {
        let (project, program) = source(&text);
        let body = export_one(&project, &program, "f").unwrap().model;
        assert!(!body.contains("have _step"));
        assert!(body.contains("@[noinline, zeo_model_unfold] private def"));
        assert!(!body.contains('\u{1f}'));
    }
}
