use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn reads_and_mutates_references_matched_from_parameters() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
struct Inner { value: i32 }
struct Record { value: i32, inner: Inner, arr: [i32; 2] }
impl Record {
    pub fn read(self: &Self) -> i32 { return self.value; }
}

fn read(opt: Option<&Record>) -> i32 {
    match opt {
        Option.Some(item) => { return item.value; }
        Option.None => { return -1; }
    }
}
fn project(opt: Option<&Record>) -> i32 {
    return match opt {
        Option.Some(item) => (*item).value + item.read() + item.inner.value + item.arr[0],
        Option.None => -2,
    };
}
fn field<'a>(opt: Option<&'a Record>) -> Option<&'a i32> {
    return match opt {
        Option.Some(item) => Option.Some(&item.value),
        Option.None => Option.None,
    };
}
fn read_field(opt: Option<&i32>) -> i32 {
    return match opt { Option.Some(p) => *p, Option.None => -3 };
}
fn write(opt: Option<&mut Record>) -> void {
    match move opt {
        Option.Some(item) => { item.value += 1; }
        Option.None => {}
    }
}
fn read_result(res: Result<&Record, i32>) -> i32 {
    return match res { Result.Ok(item) => item.value, Result.Err(code) => code };
}
fn read_try(res: Result<&Record, i32>) -> Result<i32, i32> {
    const item = try res;
    return Result.Ok(item.value);
}
fn propagate_borrow<'a>(item: &'a Record) -> Result<i32, &'a Record> {
    const res: Result<i32, &Record> = Result.Err(item);
    return Result.Ok(try res);
}

struct Holder<'a> { item: Option<&'a Record> }
enum Choice<'a> {
    Tuple(Option<&'a Record>),
    Named { item: Option<&'a mut Record> },
}
fn read_choice(choice: Choice) -> i32 {
    return match move choice {
        Choice.Tuple(opt) => read(opt),
        Choice.Named { item: opt } => match move opt {
            Option.Some(item) => {
                item.value += 1;
                item.value
            }
            Option.None => -4,
        },
    };
}
fn read_aggregates(holder: Holder, pair: (Option<&Record>, i32), items: [Option<&Record>; 2]) -> i32 {
    const a = match holder.item { Option.Some(item) => item.value, Option.None => 0 };
    const b = match pair.0 { Option.Some(item) => item.value, Option.None => 0 };
    const c = match items[1] { Option.Some(item) => item.value, Option.None => 0 };
    return a + b + c + pair.1;
}
fn read_indirect(opt: &Option<&Record>) -> i32 {
    return match *opt { Option.Some(item) => item.value, Option.None => -5 };
}

fn main() -> i32 {
    var record = Record { value: 10, inner: Inner { value: 3 }, arr: [4, 0] };
    if read(Option.Some(&record)) != 10 || read(Option.None) != -1 { return 1; }
    if project(Option.Some(&record)) != 27 || project(Option.None) != -2 { return 2; }
    if read_field(field(Option.Some(&record))) != 10 || read_field(field(Option.None)) != -3 { return 3; }
    if read_result(Result.Ok(&record)) != 10 || read_result(Result.Err(-6)) != -6 { return 4; }
    match read_try(Result.Ok(&record)) {
        Result.Ok(value) => { if value != 10 { return 5; } }
        Result.Err(_) => return 6,
    }
    match read_try(Result.Err(-7)) {
        Result.Ok(_) => return 7,
        Result.Err(code) => { if code != -7 { return 8; } }
    }
    if read_choice(Choice.Tuple(Option.Some(&record))) != 10 { return 9; }
    const opt: Option<&Record> = Option.Some(&record);
    if read_aggregates(Holder { item: opt }, (opt, 5), [Option.None, opt]) != 35 { return 10; }
    if read_indirect(&opt) != 10 { return 11; }
    if read_choice(Choice.Named { item: Option.Some(&mut record) }) != 11 { return 12; }
    write(Option.Some(&mut record));
    write(Option.None);
    match propagate_borrow(&record) {
        Result.Ok(_) => return 13,
        Result.Err(item) => { if item.value != 12 { return 14; } }
    }
    return record.value + 30;
}
",
    );
    for checks in ["on", "off"] {
        let build = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .arg("--no-cache")
            .args(["--runtime-checks", checks])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "runtime checks {checks}: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(
            workspace.run_exe().code(),
            Some(42),
            "runtime checks {checks}"
        );
    }
}

const MIXED_BORROW_RESULT: &str = "
struct Record { value: i32 }
fn choose<'a>(item: &'a mut Record, shared: bool) -> Result<&'a Record, &'a mut Record> {
    if shared { return Result.Ok(&*item); }
    return Result.Err(move item);
}
";

#[test]
fn permits_shared_reads_in_the_shared_arm_of_a_mixed_borrow() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(&format!(
        "{MIXED_BORROW_RESULT}{}",
        r"
fn main() -> i32 {
    var record = Record { value: 21 };
    const result = choose(&mut record, true);
    const shared = match move result {
        Result.Ok(item) => record.value + item.value,
        Result.Err(item) => item.value,
    };
    const exclusive = choose(&mut record, false);
    match move exclusive {
        Result.Ok(_) => return 1,
        Result.Err(item) => { item.value += 1; }
    }
    if record.value != 22 { return 2; }
    return shared;
}
"
    ));
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_unsound_access_through_matched_references() {
    let cases = [
        (
            "fn bad(opt: Option<&Record>) -> void {
                match opt { Option.Some(item) => { item.value = 2; } Option.None => {} }
            }",
            "cannot mutate through a shared reference",
        ),
        (
            "fn bad(opt: Option<&mut Record>) -> i32 {
                return match move opt {
                    Option.Some(item) => {
                        const first = &mut item.value;
                        const second = &mut item.value;
                        *first + *second
                    }
                    Option.None => 0,
                };
            }",
            "live borrow",
        ),
        (
            "fn bad<'a>(input: &'a Record) -> Option<&'a i32> {
                const local = Record { value: 1 };
                const opt: Option<&Record> = Option.Some(&local);
                match opt {
                    Option.Some(item) => return Option.Some(&item.value),
                    Option.None => return Option.Some(&input.value),
                }
            }",
            "input lifetime relationships",
        ),
        (
            "fn bad<'a>(input: &'a Record) -> Result<i32, &'a Record> {
                const local = Record { value: 1 };
                const res: Result<i32, &Record> = Result.Err(&local);
                const value = try res;
                return Result.Ok(value + input.value);
            }",
            "input lifetime relationships",
        ),
        (
            "fn bad(item: & &Record) -> i32 { return item.value; }",
            "aggregate elements require sized values",
        ),
        (
            "resource struct Owner { value: i32 }
            fn bad(opt: Option<&Owner>) -> Owner {
                match opt {
                    Option.Some(item) => return move *item,
                    Option.None => return Owner { value: 0 },
                }
            }",
            "cannot move a non-copy value out of borrowed storage",
        ),
        (
            "fn bad(shared: bool) -> i32 {
                var record = Record { value: 10 };
                const result = choose(&mut record, shared);
                return match move result {
                    Result.Ok(item) => item.value,
                    Result.Err(item) => record.value + item.value,
                };
            }",
            "live borrow",
        ),
    ];
    for (body, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!(
            "{MIXED_BORROW_RESULT}{body} fn main() -> i32 {{ return 0; }}"
        ));
        let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let diagnostic = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn try_borrows_only_the_selected_payload_and_permits_shared_cleanup_reads() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
struct Record { value: i32 }
fn known_ok<'a>(input: &'a Record, fail: bool) -> Result<i32, &'a Record> {
    if fail { return Result.Err(input); }
    const local = Record { value: 42 };
    const item: &Record = try Result.Ok(&local);
    return Result.Ok(item.value);
}
fn conditional<'a>(input: &'a Record, fail: bool) -> Result<i32, &'a Record> {
    const local = Record { value: 42 };
    const item: &Record = try (if fail { Result.Err(input) } else { Result.Ok(&local) });
    return Result.Ok(item.value);
}
fn matched<'a>(input: &'a Record, tag: i32) -> Result<i32, &'a Record> {
    const local = Record { value: 42 };
    const item: &Record = try (match tag {
        0 => Result.Ok(&local),
        _ => Result.Err(input),
    });
    return Result.Ok(item.value);
}
fn shared_cleanup<'a>(input: &'a mut Record) -> Result<i32, &'a Record> {
    errdefer { const _value = input.value; }
    const failure: Result<i32, &Record> = Result.Err(&*input);
    return Result.Ok(try failure);
}
fn observe(result: Result<i32, &Record>) -> i32 {
    return match result { Result.Ok(value) => value, Result.Err(item) => item.value };
}
fn main() -> i32 {
    var input = Record { value: 7 };
    if observe(known_ok(&input, false)) != 42 { return 1; }
    if observe(conditional(&input, false)) != 42 { return 2; }
    if observe(conditional(&input, true)) != 7 { return 3; }
    if observe(matched(&input, 0)) != 42 || observe(matched(&input, 1)) != 7 { return 4; }
    if observe(shared_cleanup(&mut input)) != 7 { return 5; }
    return 42;
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_conflicts_and_escapes_through_try_borrows() {
    let cases = [
        (
            "fn bad<'a>(input: &'a mut Record) -> Result<i32, &'a Record> {
                errdefer { input.value = 3; }
                const failure: Result<i32, &Record> = Result.Err(&*input);
                return Result.Ok(try failure);
            }",
            "live borrow",
        ),
        (
            "fn bad<'a>(input: &'a mut Record) -> Result<i32, &'a Record> {
                defer { input.value = 3; }
                const failure: Result<i32, &Record> = Result.Err(&*input);
                return Result.Ok(try failure);
            }",
            "live borrow",
        ),
        (
            "fn bad<'a>(input: &'a mut Record) -> Result<i32, &'a mut Record> {
                errdefer { const _value = input.value; }
                const failure: Result<i32, &mut Record> = Result.Err(&mut *input);
                return Result.Ok(try move failure);
            }",
            "live borrow",
        ),
        (
            "fn bad<'a>(input: &'a Record) -> Result<i32, &'a Record> {
                const local = Record { value: 1 };
                return Result.Ok(try Result.Err(&local));
            }",
            "input lifetime relationships",
        ),
        (
            "fn bad<'a>(input: &'a Record, fail: bool) -> Result<i32, &'a Record> {
                const local = Record { value: 1 };
                return Result.Ok(try (if fail { Result.Err(&local) } else { Result.Ok(42) }));
            }",
            "input lifetime relationships",
        ),
        (
            "fn bad<'a>(input: &'a Record) -> Result<&'a Record, i32> {
                const local = Record { value: 1 };
                return Result.Ok(try Result.Ok(&local));
            }",
            "input lifetime relationships",
        ),
        (
            "fn bad() -> Result<i32, i32> {
                var local = Record { value: 1 };
                const item: &Record = try Result.Ok(&local);
                local.value = 2;
                return Result.Ok(item.value);
            }",
            "live borrow",
        ),
        (
            "fn bad() -> Option<i32> {
                var local = Record { value: 1 };
                const item: &Record = try Option.Some(&local);
                local.value = 2;
                return Option.Some(item.value);
            }",
            "live borrow",
        ),
    ];
    for (body, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!(
            "struct Record {{ value: i32 }}\n{body}\nfn main() -> i32 {{ return 0; }}"
        ));
        let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let diagnostic = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn tracks_result_variant_borrows_through_bindings_and_map_err() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
struct Record { value: i32 }
fn identity(item: &Record) -> &Record { return item; }
fn named<'a>(input: &'a Record) -> Result<i32, &'a Record> {
    const local = Record { value: 42 };
    const success: Result<&Record, &Record> = Result.Ok(&local);
    const item = try success;
    return Result.Ok(item.value);
}
fn mapped<'a>(input: &'a Record) -> Result<i32, &'a Record> {
    const local = Record { value: 42 };
    const success: Result<&Record, &Record> = Result.Ok(&local);
    const item = try success.map_err(identity);
    return Result.Ok(item.value);
}
fn rebound<'a>(input: &'a Record, fail: bool) -> Result<i32, &'a Record> {
    const local = Record { value: 42 };
    var result: Result<&Record, &Record> = Result.Ok(&local);
    if fail {
        _ = result;
        result = Result.Err(input);
    }
    const item = try result;
    return Result.Ok(item.value);
}
fn nested<'a>(input: &'a Record) -> Result<i32, &'a Record> {
    const local = Record { value: 42 };
    const outer: Result<Result<&Record, &Record>, &Record> = Result.Ok(Result.Ok(&local));
    const inner = try outer;
    const item = try inner;
    return Result.Ok(item.value);
}
fn observe(result: Result<i32, &Record>) -> i32 {
    return match result { Result.Ok(value) => value, Result.Err(item) => item.value };
}
fn main() -> i32 {
    const input = Record { value: 7 };
    if observe(named(&input)) != 42 { return 4; }
    if observe(mapped(&input)) != 42 { return 1; }
    if observe(rebound(&input, false)) != 42 { return 2; }
    if observe(rebound(&input, true)) != 7 { return 3; }
    return observe(nested(&input));
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn preserves_option_success_borrows_across_conditional_errdefer() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
struct Record { value: i32 }
fn read(item: &mut Record, fail: bool) -> Option<i32> {
    errdefer { item.value = 3; }
    const shared: &Record = try (if fail { Option.None } else { Option.Some(&*item) });
    return Option.Some(shared.value);
}
fn main() -> i32 {
    var item = Record { value: 42 };
    match read(&mut item, false) {
        Option.Some(value) => { if value != 42 { return 1; } }
        Option.None => return 2,
    }
    if item.value != 42 { return 3; }
    match read(&mut item, true) {
        Option.Some(_) => return 4,
        Option.None => { if item.value != 3 { return 5; } }
    }
    return 42;
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_borrow_conflicts_after_mapping_or_branching_a_try_operand() {
    let cases = [
        (
            "fn bad<'a>(input: &'a Record) -> Result<i32, &'a Record> {
                const local = Record { value: 42 };
                const item = try make(&local, false).map_err(identity);
                return Result.Ok(item.value);
            }",
            "input lifetime relationships",
        ),
        (
            "fn bad<'a>(input: &'a Record) -> Result<&'a Record, &'a Record> {
                const local = Record { value: 42 };
                const item = try make(&local, true).map_err(identity);
                return Result.Ok(item);
            }",
            "input lifetime relationships",
        ),
        (
            "fn bad<'a>(input: &'a Record) -> Result<&'a Record, i32> {
                const local = Record { value: 42 };
                const item = try make(&local, true).map_err(read);
                return Result.Ok(item);
            }",
            "input lifetime relationships",
        ),
        (
            "fn bad<'a>(item: &'a mut Record, ok: bool) -> Result<i32, &'a mut Record> {
                errdefer { item.value = 3; }
                const shared = try choose(&mut *item, ok).map_err(passthrough);
                return Result.Ok(shared.value);
            }",
            "live borrow",
        ),
        (
            "fn bad(item: &mut Record, fail: bool) -> Option<i32> {
                errdefer { item.value = 3; }
                const shared: &Record = try (if fail { Option.None } else { Option.Some(&*item) });
                item.value = 9;
                return Option.Some(shared.value);
            }",
            "live borrow",
        ),
        (
            "fn bad<'a>(item: &'a mut Record, fail: bool) -> Option<&'a Record> {
                defer { item.value = 3; }
                const shared: &Record = try (if fail { Option.None } else { Option.Some(&*item) });
                return Option.Some(shared);
            }",
            "live borrow",
        ),
    ];
    for (body, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!(
            "{MIXED_BORROW_RESULT}
fn identity(item: &Record) -> &Record {{ return item; }}
fn read(item: &Record) -> i32 {{ return item.value; }}
fn make(item: &Record, ok: bool) -> Result<&Record, &Record> {{
    if ok {{ return Result.Ok(item); }}
    return Result.Err(item);
}}
fn passthrough(item: &mut Record) -> &mut Record {{ return move item; }}
{body}
fn main() -> i32 {{ return 0; }}"
        ));
        let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let diagnostic = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn mutates_exclusive_enum_payloads_after_loop_reassignment() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
struct Record { value: i32 }
fn matched(p: &mut Record) -> i32 {
    var res: Result<&mut Record, i32> = Result.Err(0);
    var i: i32 = 0;
    while i < 2 {
        match move res {
            Result.Ok(item) => { item.value = 42; }
            Result.Err(_) => {}
        }
        res = Result.Ok(&mut *p);
        i += 1;
    }
    return match move res { Result.Ok(item) => item.value, Result.Err(_) => 0 };
}
fn tried(p: &mut Record) -> Result<i32, i32> {
    var res: Result<&mut Record, i32> = Result.Err(0);
    var i: i32 = 0;
    while i < 2 {
        if i == 0 { _ = move res; }
        else {
            const item = try move res;
            item.value = 42;
        }
        res = Result.Ok(&mut *p);
        i += 1;
    }
    const item = try move res;
    return Result.Ok(item.value);
}
fn optional(p: &mut Record) -> i32 {
    var opt: Option<&mut Record> = Option.None;
    for i in 0..2 {
        match move opt {
            Option.Some(item) => { item.value = 42; }
            Option.None => {}
        }
        opt = Option.Some(&mut *p);
    }
    return match move opt { Option.Some(item) => item.value, Option.None => 0 };
}
fn main() -> i32 {
    var p = Record { value: 0 };
    if matched(&mut p) != 42 { return 1; }
    p.value = 0;
    match tried(&mut p) {
        Result.Ok(value) => { if value != 42 { return 2; } }
        Result.Err(_) => return 3,
    }
    p.value = 0;
    return optional(&mut p);
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn preserves_nested_result_borrows_in_enum_and_record_fields() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
struct Record { value: i32 }
struct Holder<'a> { res: Result<&'a Record, &'a Record> }
enum Mixed<'a> { Pair(&'a Record, &'a mut Record), Empty }
fn wrapped<'a>(input: &'a Record, yes: bool) -> Result<i32, &'a Record> {
    const local = Record { value: 42 };
    const outer: Option<Result<&Record, &Record>> =
        if yes { Option.Some(Result.Ok(&local)) } else { Option.None };
    match outer {
        Option.Some(result) => {
            const item = try result;
            return Result.Ok(item.value);
        }
        Option.None => return Result.Ok(0),
    }
}
fn directly_wrapped<'a>(input: &'a Record) -> Result<i32, &'a Record> {
    const local = Record { value: 42 };
    const outer: Option<Result<&Record, &Record>> = Option.Some(Result.Ok(&local));
    match outer {
        Option.Some(result) => { const item = try result; return Result.Ok(item.value); }
        Option.None => return Result.Ok(0),
    }
}
fn held<'a>(input: &'a Record) -> Result<i32, &'a Record> {
    const local = Record { value: 42 };
    const holder = Holder { res: Result.Ok(&local) };
    const item = try holder.res;
    return Result.Ok(item.value);
}
fn mixed(p: &mut Record) -> i32 {
    const local = Record { value: 21 };
    const pair: Mixed = Mixed.Pair(&local, &mut *p);
    return match move pair {
        Mixed.Pair(shared, exclusive) => {
            exclusive.value = shared.value + local.value;
            exclusive.value
        }
        Mixed.Empty => 0,
    };
}
fn observe(result: Result<i32, &Record>) -> i32 {
    return match result { Result.Ok(value) => value, Result.Err(_) => -1 };
}
fn main() -> i32 {
    var p = Record { value: 0 };
    if observe(wrapped(&p, true)) != 42 || observe(wrapped(&p, false)) != 0 { return 1; }
    if observe(held(&p)) != 42 { return 2; }
    if observe(directly_wrapped(&p)) != 42 { return 3; }
    return mixed(&mut p);
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_escaping_nested_payloads_and_concurrent_loop_access() {
    let cases = [
        (
            "fn bad<'a>(input: &'a Record, repeat: bool) -> &'a Record {
                const local = Record { value: 42 };
                var saved = input;
                var res: Result<&Record, i32> = Result.Err(0);
                while repeat {
                    match res {
                        Result.Ok(item) => { saved = item; break; }
                        Result.Err(_) => {}
                    }
                    res = Result.Ok(&local);
                }
                _ = res;
                return saved;
            }",
            "input lifetime relationships",
        ),
        (
            "fn bad(p: &mut Record, repeat: bool) -> i32 {
                var opt: Option<&mut Record> = Option.None;
                while repeat {
                    match move opt {
                        Option.Some(item) => {
                            const first = &mut item.value;
                            const second = &mut item.value;
                            return *first + *second;
                        }
                        Option.None => {}
                    }
                    opt = Option.Some(&mut *p);
                }
                return match move opt { Option.Some(item) => item.value, Option.None => 0 };
            }",
            "live borrow",
        ),
        (
            "fn bad<'a>(input: &'a Record, repeat: bool) -> &'a Record {
                const local = Record { value: 42 };
                var res: Result<&Record, i32> = Result.Err(0);
                while repeat {
                    match res {
                        Result.Ok(item) => return item,
                        Result.Err(_) => {}
                    }
                    res = Result.Ok(&local);
                }
                _ = res;
                return input;
            }",
            "input lifetime relationships",
        ),
        (
            "fn bad(p: &mut Record) -> i32 {
                var res: Result<&mut Record, i32> = Result.Err(0);
                var i: i32 = 0;
                while i < 2 {
                    p.value = 5;
                    match move res {
                        Result.Ok(item) => { item.value = 42; }
                        Result.Err(_) => {}
                    }
                    res = Result.Ok(&mut *p);
                    i += 1;
                }
                return match move res { Result.Ok(item) => item.value, Result.Err(_) => 0 };
            }",
            "live borrow",
        ),
        (
            "fn bad<'a>(input: &'a Record) -> Result<i32, &'a Record> {
                const local = Record { value: 42 };
                const outer: Option<Result<&Record, &Record>> = Option.Some(Result.Err(&local));
                match outer {
                    Option.Some(result) => { const item = try result; return Result.Ok(item.value); }
                    Option.None => return Result.Ok(0),
                }
            }",
            "input lifetime relationships",
        ),
        (
            "fn bad<'a>(input: &'a Record, yes: bool) -> Result<i32, &'a Record> {
                const local = Record { value: 42 };
                const outer: Option<Result<&Record, &Record>> =
                    if yes { Option.Some(Result.Err(&local)) } else { Option.None };
                match outer {
                    Option.Some(result) => { const item = try result; return Result.Ok(item.value); }
                    Option.None => return Result.Ok(0),
                }
            }",
            "input lifetime relationships",
        ),
        (
            "fn bad<'a>(input: &'a Record) -> Result<i32, &'a Record> {
                const local = Record { value: 42 };
                const holder = Holder { res: Result.Err(&local) };
                const item = try holder.res;
                return Result.Ok(item.value);
            }",
            "input lifetime relationships",
        ),
        (
            "fn bad<'a>(input: &'a Record) -> Result<i32, &'a Record> {
                const local = Record { value: 42 };
                var holder = Holder { res: Result.Ok(input) };
                _ = holder.res;
                holder.res = Result.Err(&local);
                const item = try holder.res;
                return Result.Ok(item.value);
            }",
            "input lifetime relationships",
        ),
    ];
    for (body, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!(
            "struct Record {{ value: i32 }}
struct Holder<'a> {{ res: Result<&'a Record, &'a Record> }}
{body}
fn main() -> i32 {{ return 0; }}"
        ));
        let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let diagnostic = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success()
                && diagnostic.contains(expected)
                && diagnostic.contains("E0302"),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn preserves_result_field_loans_after_reassignment() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
struct Record { value: i32 }
struct Holder<'a> { res: Result<&'a Record, &'a Record> }
struct Pair<'a> { a: Holder<'a>, b: Result<&'a Record, &'a Record> }
fn held<'a>(input: &'a Record) -> Result<i32, &'a Record> {
    var local = Record { value: 40 };
    var holder = Holder { res: Result.Err(input) };
    _ = holder.res;
    holder.res = Result.Ok(&local);
    const item = try holder.res;
    return Result.Ok(item.value + 2);
}
fn nested<'a>(input: &'a Record) -> Result<i32, &'a Record> {
    var old = Record { value: 1 };
    const local = Record { value: 42 };
    var pair = Pair { a: Holder { res: Result.Err(&old) }, b: Result.Ok(&local) };
    _ = pair.a.res;
    pair.a.res = Result.Ok(input);
    old.value = 2;
    const other = match pair.a.res { Result.Ok(value) => value, Result.Err(value) => value };
    const item = try pair.b;
    return Result.Ok(item.value + other.value + old.value);
}
fn main() -> i32 {
    const input = Record { value: 1 };
    match nested(&input) {
        Result.Ok(value) => { if value != 45 { return 1; } }
        Result.Err(_) => return 2,
    }
    return match held(&input) { Result.Ok(value) => value, Result.Err(_) => 3 };
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));

    let source = workspace.source(
        r"
struct Record { value: i32 }
struct Pair<'a> { a: Result<&'a Record, &'a Record>, b: Result<&'a Record, &'a Record> }
fn bad<'a>(input: &'a Record) -> Result<i32, &'a Record> {
    const local = Record { value: 1 };
    var pair = Pair { a: Result.Err(input), b: Result.Err(&local) };
    _ = pair.a;
    pair.a = Result.Ok(input);
    _ = pair.a;
    const item = try pair.b;
    return Result.Ok(item.value);
}
fn main() -> i32 { return 0; }
",
    );
    let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
    let diagnostic = String::from_utf8_lossy(&check.stderr);
    assert!(
        !check.status.success()
            && diagnostic.contains("input lifetime relationships")
            && diagnostic.contains("E0302"),
        "{diagnostic}"
    );
}

const LOOP_PAYLOAD_TRANSFER: &str = "
struct Record { value: i32 }
fn pick<'a>(input: &'a Record) -> &'a Record {
    LOCAL
    var saved = input;
    var res: Result<&Record, i32> = Result.Err(0);
    var i: i32 = 0;
    while i < 2 {
        i += 1;
        match res {
            Result.Ok(item) => { saved = item; JUMP }
            Result.Err(_) => {}
        }
        res = Result.Ok(REFERENT);
    }
    _ = res;
    return saved;
}
fn main() -> i32 { const item = Record { value: 42 }; return pick(&item).value; }
";

#[test]
fn resolves_loop_payload_transfers_before_break_continue_and_fallthrough() {
    for jump in ["break;", "continue;", ""] {
        let workspace = Workspace::new("zeo-programs");
        let program = LOOP_PAYLOAD_TRANSFER.replace("JUMP", jump);
        let source = workspace.source(&program.replace("LOCAL", "").replace("REFERENT", "input"));
        let build = workspace.build_program(&source);
        assert!(
            build.status.success(),
            "{jump}: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run_exe().code(), Some(42));

        let source = workspace.source(
            &program
                .replace("LOCAL", "var outer_local = Record { value: 1 };")
                .replace("REFERENT", "&outer_local"),
        );
        let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let diagnostic = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success()
                && diagnostic.contains("input lifetime relationships")
                && diagnostic.contains("E0302"),
            "{jump}: {diagnostic}"
        );
    }
}

#[test]
fn resolves_multihop_and_labeled_loop_payload_transfers() {
    let workspace = Workspace::new("zeo-programs");
    let program = r"
struct Record { value: i32 }
fn chained<'a>(input: &'a Record) -> &'a Record {
    var saved = input;
    var first: Result<&Record, i32> = Result.Err(0);
    var second: Result<&Record, i32> = Result.Err(0);
    for i in 0..3 {
        match second {
            Result.Ok(item) => { saved = item; break; }
            Result.Err(_) => {}
        }
        match first {
            Result.Ok(item) => { second = Result.Ok(item); }
            Result.Err(_) => { second = Result.Err(0); }
        }
        first = Result.Ok(input);
    }
    _ = first;
    _ = second;
    return saved;
}
fn labeled<'a>(input: &'a Record) -> &'a Record {
    var saved = input;
    'outer: for i in 0..2 {
        var res: Result<&Record, i32> = Result.Err(0);
        for j in 0..2 {
            match res {
                Result.Ok(item) => { saved = item; break 'outer; }
                Result.Err(_) => {}
            }
            res = Result.Ok(input);
        }
        _ = res;
    }
    return saved;
}
fn main() -> i32 {
    const item = Record { value: 42 };
    if chained(&item).value != 42 { return 1; }
    return labeled(&item).value;
}
";
    let source = workspace.source(program);
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
    for (function, assignment) in [
        ("chained", "first = Result.Ok(input);"),
        ("labeled", "res = Result.Ok(input);"),
    ] {
        let declaration = format!("fn {function}<'a>(input: &'a Record) -> &'a Record {{");
        let source = workspace.source(
            &program
                .replace(
                    &declaration,
                    &format!("{declaration}\n    const local = Record {{ value: 7 }};"),
                )
                .replace(assignment, &assignment.replace("(input)", "(&local)")),
        );
        let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let diagnostic = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success()
                && diagnostic.contains("input lifetime relationships")
                && diagnostic.contains("E0302"),
            "{function}: {diagnostic}"
        );
    }
}

#[test]
fn rejects_loop_local_escape_and_post_loop_mutation_through_payloads() {
    let cases = [
        (
            "fn bad<'a>(input: &'a Record) -> &'a Record {
                const local = Record { value: 7 };
                var saved = input;
                var res: Result<&Record, i32> = Result.Ok(input);
                for i in 0..2 {
                    if i == 1 {
                        match res {
                            Result.Ok(item) => { saved = item; break; }
                            Result.Err(_) => {}
                        }
                    } else {
                        _ = res;
                    }
                    res = Result.Ok(&local);
                }
                _ = res;
                return saved;
            }",
            "input lifetime relationships",
        ),
        (
            "fn bad() -> i32 {
                var res: Result<&Record, i32> = Result.Err(0);
                for i in 0..2 {
                    _ = res;
                    var inner = Record { value: 1 };
                    res = Result.Ok(&inner);
                }
                return match res { Result.Ok(item) => item.value, Result.Err(_) => 0 };
            }",
            "cannot outlive its referent scope",
        ),
        (
            "fn bad() -> i32 {
                var x = Record { value: 1 };
                const initial = Record { value: 0 };
                var saved = &initial;
                var res: Result<&Record, i32> = Result.Err(0);
                for i in 0..2 {
                    match res {
                        Result.Ok(item) => { saved = item; break; }
                        Result.Err(_) => {}
                    }
                    res = Result.Ok(&x);
                }
                _ = res;
                x.value = 2;
                return saved.value;
            }",
            "access conflicts with a live borrow",
        ),
    ];
    for (body, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!(
            "struct Record {{ value: i32 }}\n{body}\nfn main() -> i32 {{ return 0; }}"
        ));
        let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let diagnostic = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success()
                && diagnostic.contains(expected)
                && diagnostic.contains("E0302"),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn tracks_whole_holder_copies_across_loop_edges() {
    let cases = [
        (
            "var second: Option<&Record> = Option.None;",
            "match second { Option.Some(item) => { saved = item; break; } Option.None => {} }",
            "second = first;",
            "",
        ),
        (
            "var second: Option<&Record> = Option.None;",
            "",
            "second = first;",
            "match second { Option.Some(item) => { saved = item; } Option.None => {} }",
        ),
        (
            "var second: Option<&Record> = Option.None; var third: Option<&Record> = Option.None;",
            "match third { Option.Some(item) => { saved = item; break; } Option.None => {} }",
            "third = second; second = first;",
            "",
        ),
        (
            "var second: Option<&Record> = Option.None; const flag = true;",
            "match second { Option.Some(item) => { saved = item; break; } Option.None => {} }",
            "second = if flag { first } else { Option.None };",
            "",
        ),
        (
            "var second: Option<Option<&Record>> = Option.None;",
            "match second {
                Option.Some(inner) => {
                    match inner { Option.Some(item) => { saved = item; break; } Option.None => {} }
                }
                Option.None => {}
            }",
            "second = Option.Some(first);",
            "",
        ),
        (
            "var holder = Holder { field: Option.None };",
            "",
            "holder.field = first;",
            "match holder.field { Option.Some(item) => { saved = item; } Option.None => {} }",
        ),
    ];
    for (declarations, body, transfer, after) in cases {
        let workspace = Workspace::new("zeo-programs");
        let program = format!(
            "
struct Record {{ value: i32 }}
struct Holder<'a> {{ field: Option<&'a Record> }}
fn main() -> i32 {{
    var x = Record {{ value: 1 }};
    const initial = Record {{ value: 0 }};
    var saved = &initial;
    var first: Option<&Record> = Option.None;
    {declarations}
    for i in 0..4 {{
        {body}
        {transfer}
        first = Option.Some(&x);
    }}
    {after}
    MUTATION
    return saved.value + 41;
}}"
        );
        let source = workspace.source(&program.replace("MUTATION", "x.value = 2;"));
        let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let diagnostic = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success()
                && diagnostic.contains("access conflicts with a live borrow")
                && diagnostic.contains("E0302"),
            "{transfer}: {diagnostic}"
        );
        let source = workspace.source(&program.replace("MUTATION", ""));
        let build = workspace.build_program(&source);
        assert!(
            build.status.success(),
            "{transfer}: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run_exe().code(), Some(42), "{transfer}");
    }
}

#[test]
fn tracks_nested_loop_payloads_separately_for_try() {
    let cases = [
        (
            "Option.Some(Result.Ok(&local))",
            "w = Option.Some(Result.Ok(input));",
            "",
        ),
        (
            "Option.Some(Result.Ok(&local))",
            "w = Option.Some(Result.Ok(input));",
            "defer { const _read = local.value; } errdefer { const _read = input.value; }",
        ),
        ("Option.None", "w = Option.Some(Result.Ok(&local));", ""),
    ];
    for (initial, next, cleanup) in cases {
        let workspace = Workspace::new("zeo-programs");
        let program = format!(
            "
struct Record {{ value: i32 }}
fn read<'a>(input: &'a Record) -> Result<OUTPUT, &'a Record> {{
    const local = Record {{ value: 42 }};
    {cleanup}
    var w: Option<Result<&Record, &Record>> = {initial};
    for i in 0..2 {{
        match w {{
            Option.Some(r) => {{ const p = try r; return Result.Ok(PAYLOAD); }}
            Option.None => {{}}
        }}
        {next}
    }}
    _ = w;
    return Result.Ok(FALLBACK);
}}
fn main() -> i32 {{
    const input = Record {{ value: 1 }};
    return match read(&input) {{ Result.Ok(value) => OBSERVED, Result.Err(_) => 0 }};
}}"
        );
        for (ty, payload, fallback, observed, escape) in [
            ("i32", "p.value", "0", "value", false),
            ("&'a Record", "p", "input", "value.value", true),
        ] {
            let source = workspace.source(
                &program
                    .replace("OUTPUT", ty)
                    .replace("PAYLOAD", payload)
                    .replace("FALLBACK", fallback)
                    .replace("OBSERVED", observed),
            );
            if escape {
                let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
                let diagnostic = String::from_utf8_lossy(&check.stderr);
                assert!(
                    !check.status.success()
                        && diagnostic.contains("input lifetime relationships")
                        && diagnostic.contains("E0302"),
                    "{initial}, {next}: {diagnostic}"
                );
            } else {
                let build = workspace.build_program(&source);
                assert!(
                    build.status.success(),
                    "{initial}, {next}: {}",
                    String::from_utf8_lossy(&build.stderr)
                );
                assert_eq!(workspace.run_exe().code(), Some(42));
            }
        }
    }
}

#[test]
fn rejects_nested_loop_error_borrows_after_direct_and_copied_updates() {
    for transfer in [
        "w = Option.Some(Result.Err(&local));",
        "w = first; first = Option.Some(Result.Err(&local));",
    ] {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!(
            "
struct Record {{ value: i32 }}
fn read<'a>(input: &'a Record) -> Result<i32, &'a Record> {{
    const local = Record {{ value: 42 }};
    var first: Option<Result<&Record, &Record>> = Option.None;
    var w: Option<Result<&Record, &Record>> = Option.None;
    for i in 0..3 {{
        _ = first;
        match w {{
            Option.Some(r) => {{ const p = try r; return Result.Ok(p.value); }}
            Option.None => {{}}
        }}
        {transfer}
    }}
    _ = first;
    _ = w;
    return Result.Ok(0);
}}
fn main() -> i32 {{ return 0; }}"
        ));
        let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let diagnostic = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success()
                && diagnostic.contains("input lifetime relationships")
                && diagnostic.contains("const p = try r")
                && diagnostic.contains("E0302"),
            "{transfer}: {diagnostic}"
        );
    }
}

#[test]
fn tracks_field_copies_and_swaps_across_loop_edges() {
    let cases = [
        (
            "const initial = R { value: 0 }; var h = empty(&initial);",
            "second = h.f; h.f = Option.Some(&x);",
            "second",
        ),
        (
            "var h = H { f: Option.None };",
            "second = h.f; h.f = Option.Some(&x);",
            "second",
        ),
        (
            "var h = Outer { inner: H { f: Option.None } };",
            "second = h.inner.f; h.inner.f = Option.Some(&x);",
            "second",
        ),
        (
            "var pair: (Option<&R>, i32) = (Option.None, 0);",
            "second = pair.0; pair.0 = Option.Some(&x);",
            "second",
        ),
        (
            "var h = H { f: Option.None };",
            "second = h.f; h = H { f: Option.Some(&x) };",
            "second",
        ),
        (
            "var h1 = H { f: Option.None }; var h2 = H { f: Option.None };",
            "h2.f = h1.f; h1.f = Option.Some(&x);",
            "h2.f",
        ),
        (
            "var h = H { f: Option.None }; var wrapped: Option<Option<&R>> = Option.None;",
            "wrapped = Option.Some(h.f); h.f = Option.Some(&x);",
            "inner",
        ),
        (
            "var h1 = H { f: Option.Some(&x) }; var h2 = H { f: Option.None };",
            "const tmp = h1.f; h1.f = h2.f; h2.f = tmp;",
            "h2.f",
        ),
        (
            "var w: Option<H> = Option.Some(H { f: Option.None });",
            "match w { Option.Some(h2) => { second = h2.f; } Option.None => {} }
             w = Option.Some(H { f: Option.Some(&x) });",
            "second",
        ),
    ];
    for (declarations, body, observed) in cases {
        let workspace = Workspace::new("zeo-programs");
        let unwrap = if observed == "inner" {
            "const inner = match wrapped { Option.Some(value) => value, Option.None => Option.None };"
        } else {
            ""
        };
        let program = format!(
            "
struct R {{ value: i32 }}
struct H<'a> {{ f: Option<&'a R> }}
struct Outer<'a> {{ inner: H<'a> }}
fn empty<'a>(input: &'a R) -> H<'a> {{ return H {{ f: Option.None }}; }}
fn main() -> i32 {{
    var x = R {{ value: 42 }};
    var second: Option<&R> = Option.None;
    {declarations}
    for i in 0..3 {{ {body} }}
    {unwrap}
    match {observed} {{
        Option.Some(saved) => {{ WRITE return saved.value; }}
        Option.None => return 9,
    }}
}}"
        );
        let source = workspace.source(&program.replace("WRITE", "x.value = 2;"));
        let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let diagnostic = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success()
                && diagnostic.contains("access conflicts with a live borrow")
                && diagnostic.contains("x.value = 2")
                && diagnostic.contains("E0302"),
            "{body}: {diagnostic}"
        );
        let source = workspace.source(&program.replace("WRITE", ""));
        let build = workspace.build_program(&source);
        assert!(
            build.status.success(),
            "{body}: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run_exe().code(), Some(42), "{body}");
    }
}

#[test]
fn tracks_field_copies_matched_inside_the_loop() {
    let workspace = Workspace::new("zeo-programs");
    let program = r"
struct R { value: i32 }
struct H<'a> { f: Option<&'a R> }
fn main() -> i32 {
    var x = R { value: 42 };
    const initial = R { value: 0 };
    var out = &initial;
    var h = H { f: Option.None };
    var second: Option<&R> = Option.None;
    for i in 0..3 {
        match second {
            Option.Some(saved) => { out = saved; break; }
            Option.None => {}
        }
        second = h.f;
        h.f = Option.Some(&x);
    }
    WRITE
    return out.value;
}";
    let source = workspace.source(&program.replace("WRITE", "x.value = 2;"));
    let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
    let diagnostic = String::from_utf8_lossy(&check.stderr);
    assert!(
        !check.status.success()
            && diagnostic.contains("access conflicts with a live borrow")
            && diagnostic.contains("x.value = 2")
            && diagnostic.contains("E0302"),
        "{diagnostic}"
    );
    let source = workspace.source(&program.replace("WRITE", ""));
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn loop_field_copies_keep_sibling_borrows_separate() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
struct R { value: i32 }
struct H<'a> { f: Option<&'a R>, g: Option<&'a R> }
fn read<'a>(input: &'a R) -> Option<&'a R> {
    const local = R { value: 1 };
    var h = H { f: Option.Some(input), g: Option.None };
    var second: Option<&R> = Option.None;
    for i in 0..2 {
        second = h.f;
        h.g = Option.Some(&local);
    }
    return second;
}
fn main() -> i32 {
    const input = R { value: 42 };
    return match read(&input) { Option.Some(saved) => saved.value, Option.None => 9 };
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn loop_carried_calls_keep_the_borrowed_field_prefix() {
    let program = r"
struct R { value: i32 }
struct Pair { a: R, b: R }
fn keep<'a>(p: Option<&'a R>) -> Option<&'a R> { return p; }
fn keep_ref<'a>(p: &'a R) -> &'a R { return p; }
fn main() -> i32 {
    var x = Pair { a: R { value: 1 }, b: R { value: 0 } };
    const initial = R { value: 0 };
    var out = &initial;
    var first: Option<&R> = Option.None;
    var second: Option<&R> = Option.None;
    for i in 0..ITERATIONS {
        EARLY_MATCH
        second = keep(first);
        first = Option.Some(&x.a);
    }
    match OBSERVED {
        Option.Some(saved) => { WRITE return saved.value; }
        Option.None => return 9,
    }
}";
    for (iterations, early_match, observed) in [
        ("2", "", "second"),
        (
            "3",
            "match second {
                Option.Some(item) => { out = keep_ref(item); break; }
                Option.None => {}
            }",
            "Option.Some(out)",
        ),
    ] {
        let workspace = Workspace::new("zeo-programs");
        let program = program
            .replace("ITERATIONS", iterations)
            .replace("EARLY_MATCH", early_match)
            .replace("OBSERVED", observed);
        let source = workspace.source(&program.replace("WRITE", "x.b.value = 2;"));
        let build = workspace.build_program(&source);
        assert!(
            build.status.success(),
            "{observed}: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run_exe().code(), Some(1), "{observed}");

        for write in [
            "x.a.value = 2;",
            "x = Pair { a: R { value: 2 }, b: R { value: 0 } };",
        ] {
            let source = workspace.source(&program.replace("WRITE", write));
            let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
            let diagnostic = String::from_utf8_lossy(&check.stderr);
            assert!(
                !check.status.success()
                    && diagnostic.contains("access conflicts with a live borrow")
                    && diagnostic.contains("E0302")
                    && diagnostic.contains(write),
                "{observed}, {write}: {diagnostic}"
            );
        }
    }
}

#[test]
fn tracks_loop_borrows_through_calls_and_arrays() {
    let cases = [
        ("second = keep(h.f);", "", "second"),
        (
            "second = Option.Some(extract(h.f, &initial));",
            "",
            "second",
        ),
        ("second = keep(first); first = keep(h.f);", "", "second"),
        ("second = [h.f][0];", "", "second"),
        (
            "second = keep(h.f);",
            "match second { Option.Some(value) => { out = value; break; } Option.None => {} }",
            "Option.Some(out)",
        ),
    ];
    for (transfer, before, result) in cases {
        let workspace = Workspace::new("zeo-programs");
        let program = format!(
            "
struct R {{ value: i32 }}
struct H<'a> {{ f: Option<&'a R> }}
fn keep<'a>(p: Option<&'a R>) -> Option<&'a R> {{ return p; }}
fn extract<'a>(p: Option<&'a R>, fb: &'a R) -> &'a R {{
    return match p {{ Option.Some(value) => value, Option.None => fb }};
}}
fn main() -> i32 {{
    var x = R {{ value: 1 }};
    const initial = R {{ value: 0 }};
    var h = H {{ f: Option.None }};
    var first: Option<&R> = Option.None;
    var second: Option<&R> = Option.None;
    var out = &initial;
    for i in 0..3 {{
        {before}
        {transfer}
        h.f = Option.Some(&x);
    }}
    const observed: Option<&R> = {result};
    match observed {{
        Option.Some(saved) => {{ WRITE return saved.value; }}
        Option.None => return 9,
    }}
}}"
        );
        let source = workspace.source(&program.replace("WRITE", "x.value = 2;"));
        let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let diagnostic = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success()
                && diagnostic.contains("access conflicts with a live borrow")
                && diagnostic.contains("x.value = 2")
                && diagnostic.contains("E0302"),
            "{transfer}: {diagnostic}"
        );
        let source = workspace.source(&program.replace("WRITE", ""));
        let build = workspace.build_program(&source);
        assert!(
            build.status.success(),
            "{transfer}: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run_exe().code(), Some(1), "{transfer}");
    }
}

#[test]
fn loop_call_borrows_preserve_lifetimes_and_sibling_precision() {
    let workspace = Workspace::new("zeo-programs");
    let program = r"
struct R { value: i32 }
struct H<'a> { f: Option<&'a R>, g: Option<&'a R> }
fn keep<'a>(p: Option<&'a R>) -> Option<&'a R> { return p; }
fn pick<'a>(input: &'a R) -> Option<&'a R> {
    const local = R { value: 7 };
    var h = H { f: Option.Some(input), g: Option.None };
    var second: Option<&R> = Option.None;
    for i in 0..2 {
        TRANSFER
    }
    return second;
}
fn main() -> i32 {
    const input = R { value: 42 };
    return match pick(&input) { Option.Some(value) => value.value, Option.None => 9 };
}";
    let source = workspace
        .source(&program.replace("TRANSFER", "second = keep(h.f); h.g = Option.Some(&local);"));
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));

    let source = workspace.source(&program.replace(
        "TRANSFER",
        "if i == 1 { return keep(h.f); } h.f = Option.Some(&local);",
    ));
    let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
    let diagnostic = String::from_utf8_lossy(&check.stderr);
    assert!(
        !check.status.success()
            && diagnostic.contains("input lifetime relationships")
            && diagnostic.contains("return keep(h.f)")
            && diagnostic.contains("E0302"),
        "{diagnostic}"
    );
}

#[test]
fn tracks_loop_map_err_borrows_without_widening_success() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
struct R { value: i32 }
fn id_ref<'a>(p: &'a R) -> &'a R { return p; }
fn read<'a>(input: &'a R) -> Result<i32, &'a R> {
    const local = R { value: 42 };
    var first: Result<&R, &R> = Result.Ok(input);
    var second: Result<&R, &R> = Result.Ok(input);
    for i in 0..2 {
        _ = second;
        second = first.map_err(id_ref);
        first = Result.Ok(&local);
    }
    _ = first;
    const value = try second;
    return Result.Ok(value.value);
}
fn main() -> i32 {
    const input = R { value: 9 };
    return match read(&input) { Result.Ok(value) => value, Result.Err(_) => 0 };
}",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));

    let source = workspace.source(
        r"
struct R { value: i32 }
fn id_ref<'a>(p: &'a R) -> &'a R { return p; }
fn main() -> i32 {
    var x = R { value: 1 };
    const initial = R { value: 9 };
    var first: Result<&R, &R> = Result.Ok(&initial);
    var second: Result<&R, &R> = Result.Ok(&initial);
    for i in 0..2 {
        _ = second;
        second = first.map_err(id_ref);
        first = Result.Err(&x);
    }
    _ = first;
    match second {
        Result.Ok(value) => return value.value,
        Result.Err(saved) => { x.value = 2; return saved.value; }
    }
}",
    );
    let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
    let diagnostic = String::from_utf8_lossy(&check.stderr);
    assert!(
        !check.status.success()
            && diagnostic.contains("access conflicts with a live borrow")
            && diagnostic.contains("x.value = 2")
            && diagnostic.contains("E0302"),
        "{diagnostic}"
    );
}

#[test]
fn while_condition_borrows_check_back_edge_lifetimes() {
    for condition in [
        "try gate(next)",
        "match next {
            Option.Some(r) => return Result.Err(r),
            Option.None => true,
        }",
    ] {
        let workspace = Workspace::new("zeo-programs");
        let program = format!(
            "
struct R {{ value: i32 }}
fn gate<'a>(p: Option<&'a R>) -> Result<bool, &'a R> {{
    match p {{
        Option.Some(r) => return Result.Err(r),
        Option.None => return Result.Ok(true),
    }}
}}
fn read<'a>(input: &'a R) -> Result<i32, &'a R> {{
    const local = R {{ value: 1 }};
    var next: Option<&R> = Option.None;
    while {condition} {{
        next = Option.Some(REFERENT);
    }}
    return Result.Ok(input.value);
}}
fn main() -> i32 {{
    const input = R {{ value: 42 }};
    return match read(&input) {{ Result.Ok(_) => 9, Result.Err(value) => value.value }};
}}"
        );
        let source = workspace.source(&program.replace("REFERENT", "&local"));
        let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let diagnostic = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success()
                && diagnostic.contains("input lifetime relationships")
                && diagnostic.contains("E0302"),
            "{condition}: {diagnostic}"
        );
        let source = workspace.source(&program.replace("REFERENT", "input"));
        let build = workspace.build_program(&source);
        assert!(
            build.status.success(),
            "{condition}: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run_exe().code(), Some(42), "{condition}");
    }
}

#[test]
fn while_condition_assignments_keep_borrows_live_after_exit() {
    let workspace = Workspace::new("zeo-programs");
    let program = r"
struct R { value: i32 }
fn keep<'a>(p: Option<&'a R>) -> Option<&'a R> { return p; }
fn main() -> i32 {
    var x = R { value: 42 };
    var first: Option<&R> = Option.None;
    var second: Option<&R> = Option.None;
    var again = true;
    while if again { second = keep(first); true }
          else { second = keep(first); false } {
        first = Option.Some(&x);
        again = false;
    }
    match second {
        Option.Some(saved) => { WRITE return saved.value; }
        Option.None => return 9,
    }
}";
    let source = workspace.source(&program.replace("WRITE", "x.value = 2;"));
    let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
    let diagnostic = String::from_utf8_lossy(&check.stderr);
    assert!(
        !check.status.success()
            && diagnostic.contains("access conflicts with a live borrow")
            && diagnostic.contains("x.value = 2")
            && diagnostic.contains("E0302"),
        "{diagnostic}"
    );
    let source = workspace.source(&program.replace("WRITE", ""));
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn while_condition_control_targets_the_enclosing_loop() {
    let workspace = Workspace::new("zeo-programs");
    for jump in ["break", "continue"] {
        let source = workspace.source(&format!(
            "fn main() -> i32 {{ while if true {{ {jump}; }} else {{ false }} {{}} return 0; }}"
        ));
        let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let diagnostic = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success() && diagnostic.contains("loop control outside a loop"),
            "{jump}: {diagnostic}"
        );
    }
    let source = workspace.source(
        r"
fn break_outer() -> i32 {
    for i in 0..1 {
        while if i == 0 { break; } else { false } {}
        return 9;
    }
    return 42;
}
fn continue_outer() -> i32 {
    for i in 0..2 {
        while if i == 0 { continue; } else { false } {}
        return 42;
    }
    return 9;
}
fn main() -> i32 {
    if break_outer() != 42 { return 1; }
    return continue_outer();
}",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn shortens_exclusive_borrows_across_fields_loops_and_cleanup() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
fn increment(value: &mut i32) -> void { *value = *value + 1; }
fn shorten<'a, 'b>(value: &'a mut i32) -> &'b mut i32 where 'a: 'b {
    return move value;
}
resource struct Handle { id: i32 }
fn release(handle: Handle) -> void { unsafe { intrinsic.ownership.assume_released(move handle); } }
fn main() -> i32 {
    var values = [19, 20];
    const left = &mut values[0];
    const right = &mut values[1];
    const child = shorten(&mut *left);
    increment(&mut *child);
    increment(&mut *left);
    increment(move right);
    var count = 0;
    while count < 2 {
        const item = &mut values[0];
        increment(move item);
        count = count + 1;
    }
    const stop = &values[0];
    while true {
        const saved = *stop;
        values[0] = saved;
        break;
    }
    const handle = Handle { id: 1 };
    const borrowed = &handle;
    var observed = 0;
    {
        defer { release(move handle); }
        defer { observed = (*borrowed).id; }
    }
    return values[0] + values[1] - observed - 1;
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_conflicting_borrows_and_unjustified_lifetimes() {
    for (source, message) in [
        (
            "fn bad() -> i32 { var x = 1; const p = &x; { x = 2; { const p = 0; } } return *p; }",
            "live borrow",
        ),
        (
            "struct P { value: i32, pending: Result<i32, i32> } fn get(p: &P) -> &i32 { return &(*p).value; } fn bad() -> i32 { const p = P { value: 0, pending: Result.Err(1) }; return move *get(&p); }",
            "unhandled Result",
        ),
        (
            "enum E { A, B } fn change(p: &mut i32) -> bool { *p = 2; return true; } fn bad() -> i32 { var x = 1; const p = &x; match E.B { E.A => {} E.B if change(&mut x) => { return *p; } E.B => {} } return 0; }",
            "live borrow",
        ),
        (
            "struct Inner { x: i32 } struct Outer { dummy: i32, inner: Inner } fn get(p: &mut Outer) -> &mut Inner { return &mut (*p).inner; } fn bad() -> void { var v = Outer { dummy: 0, inner: Inner { x: 0 } }; const p = get(&mut v); const a = &mut (*p).x; const b = &mut v.inner.x; *a = 1; *b = 2; }",
            "live borrow",
        ),
        (
            "fn bad() -> i32 { var x = 1; const p = &x; { const p = 0; x = 2; } return *p; }",
            "live borrow",
        ),
        (
            "fn bad<'a>(p: &'a i32) -> void { const x = 1; const invalid: &'a i32 = &x; }",
            "declared lifetime relationship",
        ),
        (
            "fn consume(p: &mut i32) -> void { *p = 2; } fn bad() -> void { var x = 1; const p = &mut x; const child = &*p; consume(move p); const y = *child; }",
            "live borrow",
        ),
        (
            "fn bad(p: &mut i32) -> &i32 { defer { *p = 3; } return &*p; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &x; defer { const y = *p; } { defer { x = 2; } } }",
            "live borrow",
        ),
        (
            "resource struct H { id: i32 } fn bad() -> void { const h = H { id: 1 }; const p = &h; defer { const y = (*p).id; } defer { intrinsic.ownership.leak(move h); } }",
            "live borrow",
        ),
        (
            "fn bad(a: &i32, b: &i32) -> &i32 { return a; }",
            "ambiguous returned borrow",
        ),
        (
            "fn bad<'a>(a: &'a i32) -> &'a i32 { const local = 1; return &local; }",
            "input lifetime relationships",
        ),
        (
            "fn bad<'a, 'b>(a: &'a i32, b: &'b i32) -> &'a i32 { return b; }",
            "input lifetime relationships",
        ),
        (
            "fn bad(a: &'missing i32) -> void {}",
            "undeclared parameter lifetime",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &x; x = 2; const y = *p; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &mut x; const y = x; *p = 2; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { const x = 1; const p = &mut x; }",
            "mutable storage",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &x; *p = 2; }",
            "shared reference",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &mut x; const child = &mut *p; *p = 2; *child = 3; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &mut x; const q = move p; *p = 2; *q = 3; }",
            "moved value",
        ),
        (
            "fn both(a: &mut i32, b: &i32) -> void {} fn bad() -> void { var x = 1; both(&mut x, &x); }",
            "live borrow",
        ),
        (
            "fn bad(i: usize) -> void { var x = [1, 2]; const p = &mut x[i]; const q = &x[0]; *p = *q; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &x; defer { const y = *p; } x = 2; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &x; while x < 3 { const y = *p; x = x + 1; } }",
            "live borrow",
        ),
    ] {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("{source}\nfn main() -> i32 {{ return 0; }}"));
        let result = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && diagnostic.contains(message),
            "expected {message}: {diagnostic}"
        );
    }
}

#[test]
fn returns_borrows_using_declared_lifetime_relationships() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
fn choose<'a>(left: &'a i32, right: &'a i32, take_left: bool) -> &'a i32 {
    if take_left { return left; }
    return right;
}
fn identity(value: &i32) -> &i32 { return value; }
fn main() -> i32 {
    var left = 41;
    const right = 7;
    const selected = choose(&left, &right, true);
    const value = *identity(selected);
    left = 1;
    return value + left;
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn executes_returned_borrows_with_runtime_c_inputs() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
fn choose<'a>(a: &'a i32, b: &'a i32, first: bool) -> &'a i32 {
    if first { return a; } return b;
}
fn increment(value: &mut i32) -> void { *value = *value + 1; }
fn scenario(input: i32) -> i32 {
    var left = 40;
    const right = 6;
    const selected = choose(&left, &right, input == 0);
    const answer = *selected;
    increment(&mut left);
    const second = choose(&answer, &left, true);
    return *second + 2;
}
fn main() -> i32 { return 0; }
",
    );
    for checks in ["on", "off"] {
        let generated = workspace.0.join("generated.c");
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(&source)
            .arg("-o")
            .arg(&generated)
            .args(["--runtime-checks", checks])
            .output()
            .unwrap();
        assert!(
            emit.status.success(),
            "{}",
            String::from_utf8_lossy(&emit.stderr)
        );
        let code = std::fs::read_to_string(&generated).unwrap();
        let prototypes: Vec<_> = code
            .lines()
            .filter(|line| {
                line.ends_with(';') && line.contains("zeo_v0") && line.contains("zeo_v2")
            })
            .collect();
        assert_eq!(
            prototypes.len(),
            1,
            "one version of the lifetime-parameterized choose function"
        );
        let prototype = code
            .lines()
            .find(|line| line.starts_with("int32_t zeo_") && line.ends_with("(int32_t zeo_v0);"))
            .unwrap();
        let scenario = prototype
            .trim_start_matches("int32_t ")
            .trim_end_matches("(int32_t zeo_v0);");
        let driver = workspace.write_file("driver.c", &format!("#define main zeo_generated_main\n#include \"generated.c\"\n#undef main\nint main(int argc, char **argv) {{ if (argc != 2) return 1; return {scenario}((int32_t)strtol(argv[1], 0, 10)); }}"));
        for optimized in [false, true] {
            let compile = super::compile_float_driver(&workspace, &driver, optimized);
            assert!(
                compile.status.success(),
                "{}",
                String::from_utf8_lossy(&compile.stderr)
            );
            for (input, expected) in [("0", 42), ("1", 8)] {
                assert_eq!(
                    Command::new(workspace.executable())
                        .arg(input)
                        .status()
                        .unwrap()
                        .code(),
                    Some(expected)
                );
            }
        }
    }
}

#[test]
fn rebinds_local_references_and_views_across_control_flow() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
use intrinsic;
fn pick<'a>(first: &'a i32, second: &'a i32, choose_second: bool) -> &'a i32 {
    var current: &'a i32 = first;
    if choose_second {
        current = second;
    }
    return current;
}
fn main() -> i32 {
    var a: i32 = 10;
    var b: i32 = 32;
    var r = &a;
    if *r != 10 { return 1; }
    r = &b;
    a = 1;
    if *r != 32 { return 2; }
    var m = &mut a;
    *m = 5;
    m = &mut b;
    *m = 37;
    a = 4;
    if *m != 37 { return 3; }
    if a != 4 || b != 37 { return 3; }

    var storage_a: [u8; 8] = [0; 8];
    var storage_b: [u8; 8] = [0; 8];
    var alloc_a = intrinsic.mem.fixed(&mut storage_a);
    defer intrinsic.mem.end(move alloc_a);
    var alloc_b = intrinsic.mem.fixed(&mut storage_b);
    defer intrinsic.mem.end(move alloc_b);
    var buf_a = intrinsic.mem.allocate_or_panic(&mut alloc_a, 4, 0);
    var buf_b = intrinsic.mem.allocate_or_panic(&mut alloc_b, 4, 0);
    {
        const ma = intrinsic.mem.slice_mut(&mut buf_a);
        ma[0] = 10;
        ma[1] = 20;
        ma[2] = 30;
        ma[3] = 40;
    }
    var ok: bool = true;
    var view = intrinsic.mem.slice(&buf_a);
    var i: usize = 0;
    while i < 2 {
        view = intrinsic.mem.subslice(view, 1, intrinsic.mem.len(view) - 1);
        i = i + 1;
    }
    if view[0] != 30 { ok = false; }
    view = intrinsic.mem.slice(&buf_b);
    intrinsic.mem.release(move buf_a);
    if intrinsic.mem.len(view) != 4 { ok = false; }
    var mut_view = intrinsic.mem.slice_mut(&mut buf_b);
    mut_view = intrinsic.mem.subslice_mut(move mut_view, 1, 2);
    mut_view[0] = 12;
    intrinsic.mem.release(move buf_b);
    if !ok { return 4; }

    var text: Text = "first";
    text = "second";
    if intrinsic.text.len(text) != 6 { return 6; }

    const chosen = pick(&a, &b, true);
    return *chosen + 5;
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_unsound_local_reference_reassignment() {
    let cases = [
        (
            "fn bad() -> i32 { var a: i32 = 1; var r = &a; { var b: i32 = 2; r = &b; } return *r; }",
            "outlive",
        ),
        (
            "fn bad() -> i32 { var a: i32 = 1; var i: i32 = 0; var r = &a; while i < 1 { var b: i32 = 2; r = &b; break; } return *r; }",
            "outlive",
        ),
        (
            "fn bad(flag: bool) -> i32 { var a: i32 = 1; var b: i32 = 2; var r = &a; if flag { r = &b; } b = 9; return *r; }",
            "live borrow",
        ),
        (
            "fn bad() -> i32 { var a: i32 = 1; var b: i32 = 2; var r = &a; var i: i32 = 0; while i < 2 { const prev = *r; b = 9; r = &b; i = i + 1; } return 0; }",
            "live borrow",
        ),
        (
            "fn bad<'a>(p: &'a i32) -> &'a i32 { var r: &'a i32 = p; var local: i32 = 1; r = &local; return r; }",
            "local initializer",
        ),
        (
            "fn bad() -> i32 { var a: i32 = 1; var b: i32 = 2; var r = &a; r = &b; b = 9; return *r; }",
            "live borrow",
        ),
    ];
    for (body, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("{body} fn main() -> i32 {{ return 0; }}"));
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn stores_borrows_in_options_structs_enums_and_tuples() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
use intrinsic;
struct SlicePair {
    head: Slice,
    label: Text,
}
enum EitherView {
    Bytes(Slice),
    Empty,
}
enum MutView {
    Writable(SliceMut),
    Done,
}
fn main() -> i32 {
    var storage: [u8; 16] = [0; 16];
    var alloc = intrinsic.mem.fixed(&mut storage);
    var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 4, 0);
    {
        const s = intrinsic.mem.slice_mut(&mut buf);
        s[0] = 20;
        s[1] = 22;
    }
    const opt: Option<Slice> = Option.Some(intrinsic.mem.slice(&buf));
    const pair = SlicePair { head: intrinsic.mem.slice(&buf), label: "ok" };
    const tuple: (Slice, Text) = (pair.head, pair.label);
    const either: EitherView = EitherView.Bytes(tuple.0);
    var total: i32 = 0;
    var ok: bool = true;
    match opt {
        Option.Some(s) => { total = total + intrinsic.num.assert_exact(i32, s[0]); }
        Option.None => { ok = false; }
    }
    match either {
        EitherView.Bytes(s) => { total = total + intrinsic.num.assert_exact(i32, s[1]); }
        EitherView.Empty => { ok = false; }
    }
    if intrinsic.text.len(tuple.1) != 2 { ok = false; }

    const wrapped: Option<SliceMut> = Option.Some(intrinsic.mem.slice_mut(&mut buf));
    match move wrapped {
        Option.Some(mut_s) => { mut_s[2] = 42; }
        Option.None => { ok = false; }
    }
    const tagged = MutView.Writable(intrinsic.mem.slice_mut(&mut buf));
    match move tagged {
        MutView.Writable(mut_s) => {
            if mut_s[2] != 42 { ok = false; }
        }
        MutView.Done => { ok = false; }
    }
    intrinsic.mem.release(move buf);
    intrinsic.mem.end(move alloc);
    if !ok { return 1; }
    return total;
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_aliasing_and_escape_through_borrow_containers() {
    let cases = [
        (
            "fn bad() -> void { var storage: [u8; 8] = [0; 8]; var alloc = intrinsic.mem.fixed(&mut storage); var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 4, 0); const opt: Option<Slice> = Option.Some(intrinsic.mem.slice(&buf)); intrinsic.mem.release(move buf); match opt { Option.Some(s) => { const _x = s[0]; } Option.None => {} } intrinsic.mem.end(move alloc); }",
            "live borrow",
        ),
        (
            "struct BoxedSlice { slice: Slice } fn bad() -> void { var storage: [u8; 8] = [0; 8]; var alloc = intrinsic.mem.fixed(&mut storage); var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 4, 0); const boxed = BoxedSlice { slice: intrinsic.mem.slice(&buf) }; intrinsic.mem.release(move buf); const _x = boxed.slice[0]; intrinsic.mem.end(move alloc); }",
            "live borrow",
        ),
        (
            "struct MutBox { slice: SliceMut } fn bad() -> void { var storage: [u8; 8] = [0; 8]; var alloc = intrinsic.mem.fixed(&mut storage); var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 4, 0); const boxed = MutBox { slice: intrinsic.mem.slice_mut(&mut buf) }; const other = intrinsic.mem.slice(&buf); const _y = other[0]; const _x = boxed.slice[0]; intrinsic.mem.release(move buf); intrinsic.mem.end(move alloc); }",
            "live borrow",
        ),
        (
            "fn bad<'a>(p: &'a i32) -> Option<Slice<'a>> { var storage: [u8; 8] = [0; 8]; var alloc = intrinsic.mem.fixed(&mut storage); var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 4, 0); const opt = Option.Some(intrinsic.mem.slice(&buf)); intrinsic.mem.release(move buf); intrinsic.mem.end(move alloc); return opt; }",
            "live borrow",
        ),
    ];
    for (body, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!(
            "use intrinsic; {body} fn main() -> i32 {{ return 0; }}"
        ));
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn validates_second_pass_assign_continue_and_defer_borrows() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
use intrinsic;
fn next_slice_idx(idx: &mut usize) -> u8 {
    *idx = 2;
    return 10;
}
fn main() -> i32 {
    var x: i32 = 10;
    var y: i32 = 20;
    var p = &mut x;
    *p = *p + 5;
    if x != 15 { return 1; }

    var storage: [u8; 8] = [0; 8];
    var alloc = intrinsic.mem.fixed(&mut storage);
    defer intrinsic.mem.end(move alloc);
    var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 4, 0);
    defer intrinsic.mem.release(move buf);
    const s = intrinsic.mem.slice_mut(&mut buf);
    s[0] = 7;
    s[1] = s[0] + 3;
    var si: usize = 0;
    s[si] = next_slice_idx(&mut si);
    if s[1] != 10 || s[2] != 10 { return 2; }

    var r = &x;
    var i: i32 = 0;
    while i < 2 {
        if i == 0 {
            r = &y;
            i = i + 1;
            continue;
        }
        i = i + 1;
    }
    if *r != 20 { return 3; }

    var a: i32 = 1;
    var b: i32 = 2;
    var dr = &a;
    {
        defer { a = 9; }
        defer { dr = &b; }
    }
    if a != 9 || *dr != 2 { return 4; }
    return *r + a + intrinsic.num.assert_exact(i32, s[2]) + 3;
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_second_pass_assign_continue_and_defer_borrow_holes() {
    let cases = [
        (
            "fn take_mut(r: &mut i32) -> i32 { return *r; } fn bad() -> i32 { var x = 1; var p = &mut x; *p = take_mut(move p); return 0; }",
            "live borrow",
        ),
        (
            "fn take_mut(r: &mut i32) -> i32 { return *r; } fn bad() -> i32 { var x = 1; var p = &mut x; *p = take_mut(move p); return 0; }",
            "live borrow",
        ),
        (
            "fn take_mut(r: &mut i32) -> i32 { return *r; } fn bad() -> i32 { var x = 1; const p = &mut x; *p = take_mut(&mut *p); return *p; }",
            "live borrow",
        ),
        (
            "fn take_slice(s: SliceMut) -> u8 { return s[0]; } fn bad() -> void { var storage: [u8; 8] = [0; 8]; var alloc = intrinsic.mem.fixed(&mut storage); var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 4, 0); const s = intrinsic.mem.slice_mut(&mut buf); s[0] = take_slice(move s); intrinsic.mem.release(move buf); intrinsic.mem.end(move alloc); }",
            "live borrow",
        ),
        (
            "fn rebind_slice<'a>(s: &mut SliceMut<'a>, next: SliceMut<'a>) -> u8 { *s = move next; return 1; } fn bad() -> void { var st_a: [u8; 8] = [0; 8]; var st_b: [u8; 8] = [0; 8]; var al_a = intrinsic.mem.fixed(&mut st_a); var al_b = intrinsic.mem.fixed(&mut st_b); var buf_a = intrinsic.mem.allocate_or_panic(&mut al_a, 4, 0); var buf_b = intrinsic.mem.allocate_or_panic(&mut al_b, 4, 0); var s = intrinsic.mem.slice_mut(&mut buf_a); s[0] = rebind_slice(&mut s, intrinsic.mem.slice_mut(&mut buf_b)); intrinsic.mem.release(move buf_a); intrinsic.mem.release(move buf_b); intrinsic.mem.end(move al_a); intrinsic.mem.end(move al_b); }",
            "live borrow",
        ),
        (
            "fn drop_buf<'a>(b: Buffer<'a>) -> u8 { intrinsic.mem.release(move b); return 1; } fn bad() -> void { var storage: [u8; 8] = [0; 8]; var alloc = intrinsic.mem.fixed(&mut storage); var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 4, 0); const s = intrinsic.mem.slice_mut(&mut buf); s[0] = drop_buf(move buf); intrinsic.mem.end(move alloc); }",
            "live borrow",
        ),
        (
            "resource struct Idx { val: usize } fn drop_idx(i: Idx) -> i32 { unsafe { intrinsic.ownership.assume_released(move i); } return 1; } fn bad() -> i32 { var arr = [0, 0]; const r = Idx { val: 0 }; arr[r.val] = drop_idx(move r); return arr[0]; }",
            "moved value",
        ),
        (
            "fn bad() -> i32 { var x = 1; var y = 2; var r = &mut x; var i = 0; while i < 2 { if i == 0 { r = &mut y; i = i + 1; continue; } y = 9; i = i + 1; } return *r; }",
            "live borrow",
        ),
        (
            "fn bad(c: bool) -> i32 { var x = 1; var y = 2; var r = &mut x; var i = 0; while i < 2 { r = &mut y; if c { i = i + 1; continue; } else { r = &mut x; } y = 9; i = i + 1; } return *r; }",
            "live borrow",
        ),
        (
            "fn bad(c: bool) -> i32 { var a = 1; var b = 2; var r = &a; while true { if c { r = &b; continue; } break; } b = 9; return *r; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var a = 1; var b = 2; var r = &a; defer { b = 9; const _v = *r; } defer { r = &b; } }",
            "live borrow",
        ),
        (
            "fn bad() -> Result<i32, i32> { var a = 1; var b = 2; var r = &a; errdefer { a = 9; const _v = *r; } r = &b; return Result.Ok(0); }",
            "live borrow",
        ),
        (
            "fn bad() -> i32 { var a = 1; var b = 2; var r = &a; { defer { r = &b; } } b = 9; return *r; }",
            "live borrow",
        ),
    ];
    for (body, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!(
            "use intrinsic; {body} fn main() -> i32 {{ return 0; }}"
        ));
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn auto_reborrows_mut_ref_arguments_across_nested_calls() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
use intrinsic;
fn leaf(pos: &mut usize) -> void {
    *pos = *pos + 1;
}
fn middle(pos: &mut usize) -> void {
    leaf(pos);
    leaf(&mut *pos);
}
fn outer(pos: &mut usize) -> void {
    middle(pos);
    leaf(pos);
}
fn shorten<'a, 'b>(value: &'a mut usize) -> &'b mut usize where 'a: 'b {
    return move value;
}
fn main() -> i32 {
    var count: usize = 30;
    const p = &mut count;
    outer(p);
    middle(p);
    const child = shorten(p);
    leaf(child);
    leaf(p);
    return intrinsic.num.assert_exact(i32, count);
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    // 30 + outer(3) + middle(2) + child(1) + leaf(1) = 37
    assert_eq!(workspace.run_exe().code(), Some(37));
}

#[test]
fn rejects_double_mut_borrow_and_aliasing_with_auto_reborrow() {
    let cases = [
        (
            "fn pair(a: &mut i32, b: &mut i32) -> i32 { return *a + *b; } fn bad(p: &mut i32) -> i32 { return pair(p, p); }",
            "live borrow",
        ),
        (
            "fn pair(a: &mut i32, b: &mut i32) -> i32 { return *a + *b; } fn bad() -> i32 { var x = 1; const p = &mut x; return pair(p, p); }",
            "live borrow",
        ),
        (
            "fn pair(a: &mut i32, b: &mut i32) -> i32 { return *a + *b; } fn bad(p: &mut i32) -> i32 { return pair(p, &mut *p); }",
            "live borrow",
        ),
        (
            "fn mix(a: &mut i32, b: &i32) -> i32 { return *a + *b; } fn bad(p: &mut i32) -> i32 { return mix(p, &*p); }",
            "live borrow",
        ),
        (
            "fn leaf(p: &mut i32) -> void { *p = 2; } fn shorten<'a, 'b>(v: &'a mut i32) -> &'b mut i32 where 'a: 'b { return move v; } fn bad(p: &mut i32) -> i32 { const r = shorten(p); leaf(p); return *r; }",
            "live borrow",
        ),
    ];
    for (body, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("{body} fn main() -> i32 {{ return 0; }}"));
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn autoderefs_checked_references_for_fields_nested_paths_arrays_and_slices() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
use intrinsic;
struct Inner { value: i32 }
struct Outer { left: i32, right: i32, inner: Inner }
fn bump_inner(outer: &mut Outer, delta: i32) -> i32 {
    outer.inner.value += delta;
    const shared: &Outer = &*outer;
    return shared.inner.value;
}
fn main() -> i32 {
    var outer = Outer {
        left: 10,
        right: 5,
        inner: Inner { value: 4 },
    };
    const r = &mut outer;
    r.left = 12;
    {
        const a = &mut r.left;
        const b = r.right;
        *a += b;
    }
    const inner_total = bump_inner(r, 3);
    var pair = [1, 2];
    const arr_mut = &mut pair;
    arr_mut[1] += 3;
    const arr_ref = &pair;
    var items = [Inner { value: 6 }, Inner { value: 2 }];
    const items_mut = &mut items;
    items_mut[1].value += 3;
    const items_ref = &items;
    var allocator = intrinsic.mem.heap();
    var buf = intrinsic.mem.allocate_heap_or_panic(&allocator, 2, 0);
    {
        var view_mut = intrinsic.mem.slice_mut(&mut buf);
        const s_mut = &mut view_mut;
        s_mut[0] = 2;
        s_mut[1] += 1;
    }
    const view = intrinsic.mem.slice(&buf);
    const s_ref = &view;
    const slice_sum = intrinsic.num.assert_exact(i32, s_ref[0])
        + intrinsic.num.assert_exact(i32, s_ref[1]);
    intrinsic.mem.release(move buf);
    intrinsic.mem.end(move allocator);
    // 17 + 7 + (1 + 5) + (6 + 5) + 3 - 2 = 42
    return outer.left
        + inner_total
        + arr_ref[0]
        + arr_ref[1]
        + items_ref[0].value
        + items_ref[1].value
        + slice_sum
        - 2;
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));

    let rejected = [
        (
            "struct Point { x: i32 } fn bad(p: &Point) -> void { p.x = 1; }",
            "cannot mutate through a shared reference",
        ),
        (
            "struct Point { x: i32 } fn bad(p: &mut Point) -> i32 { const a = &mut p.x; p.x = 2; return *a; }",
            "live borrow",
        ),
        (
            "use intrinsic; fn bad() -> void { var allocator = intrinsic.mem.heap(); var buf = intrinsic.mem.allocate_heap_or_panic(&allocator, 2, 0); { var view = intrinsic.mem.slice_mut(&mut buf); const s_shared = &view; s_shared[0] = 1; } intrinsic.mem.release(move buf); intrinsic.mem.end(move allocator); }",
            "cannot mutate through a shared reference",
        ),
    ];
    for (body, expected) in rejected {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("{body} fn main() -> i32 {{ return 0; }}"));
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn autoderefs_reference_returning_expressions_and_preserves_borrow_safety() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
use intrinsic;

struct Sub { val: i32, arr: [i32; 2] }
impl Sub {
    pub fn total(self: &Self) -> i32 { return self.val + self.arr[0] + self.arr[1]; }
    pub fn add(self: &mut Self, delta: i32) -> void { self.val += delta; }
}

struct Item { sub: Sub, count: i32 }
impl Item {
    pub fn score(self: &Self) -> i32 { return self.sub.total() + self.count; }
    pub fn bump(self: &mut Self, delta: i32) -> void {
        self.count += delta;
        self.sub.add(delta);
    }
}

struct SliceBox<'a> { bytes: Slice<'a> }

fn get_sbox_ref<'a>(b: &'a SliceBox<'a>) -> &'a SliceBox<'a> { return b; }
fn get_sub_ref<'a>(item: &'a Item) -> &'a Sub { return &item.sub; }
fn get_sub_mut<'a>(item: &'a mut Item) -> &'a mut Sub { return &mut item.sub; }

fn make_sub(v: i32) -> Sub { return Sub { val: v, arr: [1, 2] }; }

fn work() -> Result<i32, AllocError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    var items = try intrinsic.storage.heap(Item, &heap, 2);
    _ = intrinsic.storage.push(&mut items, Item { sub: Sub { val: 3, arr: [1, 2] }, count: 4 });

    intrinsic.storage.get_mut(&mut items, 0).count = 5;
    intrinsic.storage.get_mut(&mut items, 0).count += 1;
    intrinsic.storage.get_mut(&mut items, 0).sub.val = 4;
    intrinsic.storage.get_mut(&mut items, 0).sub.arr[1] = 3;
    intrinsic.storage.get_mut(&mut items, 0).bump(1);
    intrinsic.storage.get_mut(&mut items, 0).sub.add(1);

    const direct_field = intrinsic.storage.get(&items, 0).count;
    const nested_field = intrinsic.storage.get(&items, 0).sub.val;
    const nested_arr = intrinsic.storage.get(&items, 0).sub.arr[1];
    const method_val = intrinsic.storage.get(&items, 0).score();
    const nested_method = intrinsic.storage.get(&items, 0).sub.total();

    var ref_total: i32 = 0;
    {
        const cf = &intrinsic.storage.get(&items, 0).sub.val;
        ref_total += *cf;
    }
    {
        const mf = &mut intrinsic.storage.get_mut(&mut items, 0).count;
        *mf += 1;
        ref_total += *mf;
    }

    var local_item = Item { sub: Sub { val: 2, arr: [0, 0] }, count: 1 };
    get_sub_mut(&mut local_item).arr[0] = 3;
    const via_fn = get_sub_ref(&local_item).val + get_sub_ref(&local_item).arr[0];
    const copied_sub = *get_sub_ref(&local_item);
    const deref_val = copied_sub.val;

    var bstorage: [u8; 2] = [2, 3];
    var alloc = intrinsic.mem.fixed(&mut bstorage);
    var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 2, 0);
    {
        const sm = intrinsic.mem.slice_mut(&mut buf);
        sm[0] = 2;
        sm[1] = 3;
    }
    const sbox = SliceBox { bytes: intrinsic.mem.slice(&buf) };
    const slice_byte = intrinsic.num.assert_exact(i32, get_sbox_ref(&sbox).bytes[0]);
    const rvalue_field = make_sub(1).arr[1];
    intrinsic.mem.release(move buf);
    intrinsic.mem.end(move alloc);
    intrinsic.storage.clear(&mut items);
    intrinsic.storage.end(move items);

    return Result.Ok(direct_field + nested_field + nested_arr + method_val + nested_method + ref_total + via_fn + deref_val + slice_byte + rvalue_field - 26);
}

fn main() -> i32 {
    return match work() {
        Result.Ok(v) => v,
        Result.Err(_) => 99,
    };
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));

    let rejected = [
        (
            "use intrinsic; struct P { x: i32 } fn bad() -> void { var b = [intrinsic.region.storage(P); 1]; var v = intrinsic.storage.fixed(&mut b); _ = intrinsic.storage.push(&mut v, P { x: 1 }); intrinsic.storage.get(&v, 0).x = 2; intrinsic.storage.clear(&mut v); intrinsic.storage.end(move v); }",
            "cannot mutate through a shared reference",
        ),
        (
            "use intrinsic; struct P { x: i32 } fn bad() -> i32 { var b = [intrinsic.region.storage(P); 1]; var v = intrinsic.storage.fixed(&mut b); _ = intrinsic.storage.push(&mut v, P { x: 1 }); const r = &mut intrinsic.storage.get(&v, 0).x; const out = *r; intrinsic.storage.clear(&mut v); intrinsic.storage.end(move v); return out; }",
            "exclusive parent reference",
        ),
        (
            "struct P { x: i32 } fn mk() -> P { return P { x: 1 }; } fn bad() -> void { mk().x = 2; }",
            "requires a local place",
        ),
        (
            "use intrinsic; resource struct R { x: i32 } fn drop_r(r: R) -> void { unsafe { intrinsic.ownership.assume_released(move r); } } fn bad() -> void { var b = [intrinsic.region.storage(R); 1]; var v = intrinsic.storage.fixed(&mut b); match intrinsic.storage.push(&mut v, R { x: 1 }) { Result.Ok => {} Result.Err(x) => drop_r(move x) } drop_r(intrinsic.storage.get(&v, 0)); match intrinsic.storage.pop(&mut v) { Option.Some(x) => drop_r(move x), Option.None => {} } intrinsic.storage.end(move v); }",
            "expected ::R, found &::R",
        ),
        (
            "use intrinsic; resource struct R { x: i32 } struct W { r: R } fn drop_r(r: R) -> void { unsafe { intrinsic.ownership.assume_released(move r); } } fn drop_w(w: W) -> void { drop_r(move w.r); } fn bad() -> void { var b = [intrinsic.region.storage(W); 1]; var v = intrinsic.storage.fixed(&mut b); match intrinsic.storage.push(&mut v, W { r: R { x: 1 } }) { Result.Ok => {} Result.Err(x) => drop_w(move x) } drop_r(intrinsic.storage.get(&v, 0).r); match intrinsic.storage.pop(&mut v) { Option.Some(x) => drop_w(move x), Option.None => {} } intrinsic.storage.end(move v); }",
            "explicit move or reborrow",
        ),
        (
            "use intrinsic; struct P { x: i32 } fn bad() -> i32 { var b = [intrinsic.region.storage(P); 2]; var v = intrinsic.storage.fixed(&mut b); _ = intrinsic.storage.push(&mut v, P { x: 1 }); const r = &intrinsic.storage.get(&v, 0).x; _ = intrinsic.storage.push(&mut v, P { x: 2 }); const out = *r; intrinsic.storage.clear(&mut v); intrinsic.storage.end(move v); return out; }",
            "live borrow",
        ),
    ];
    for (body, expected) in rejected {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("{body} fn main() -> i32 {{ return 0; }}"));
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn mutates_through_borrowed_parameter_method_and_field_autoderef() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
use intrinsic;

struct Slot {
    val: i32,
    arr: [i32; 2],
}

resource struct VecHolder {
    slots: VectorStorage<Slot>,
}

struct Holder {
    inline_slot: Slot,
    fallback_slot: Slot,
}

impl Holder {
    pub fn slot<'a>(self: &'a Self, idx: usize) -> &'a Slot {
        if idx == 0 {
            return &self.inline_slot;
        }
        return &self.fallback_slot;
    }

    pub fn slot_mut<'a>(self: &'a mut Self, idx: usize) -> &'a mut Slot {
        if idx == 0 {
            return &mut self.inline_slot;
        }
        return &mut self.fallback_slot;
    }
}

fn mutate_holder(h: &mut Holder, vh: &mut VecHolder) -> i32 {
    h.slot_mut(0).val = 10;
    h.slot_mut(0).arr[1] = 12;
    *h.slot_mut(1) = Slot { val: 5, arr: [6, 0] };
    intrinsic.storage.get_mut(&mut vh.slots, 0).val = 9;
    return h.slot(0).val + h.slot(0).arr[1] + h.slot(1).val + h.slot(1).arr[0] + intrinsic.storage.get(&vh.slots, 0).val;
}

fn main() -> i32 {
    var heap = intrinsic.mem.heap();
    var slots = match intrinsic.storage.heap(Slot, &heap, 1) {
        Result.Ok(v) => move v,
        Result.Err(_) => {
            intrinsic.mem.end(move heap);
            return 1;
        }
    };
    _ = intrinsic.storage.push(&mut slots, Slot { val: 1, arr: [0, 0] });
    var h = Holder {
        inline_slot: Slot { val: 0, arr: [0, 0] },
        fallback_slot: Slot { val: 0, arr: [0, 0] },
    };
    var vh = VecHolder { slots: move slots };
    const total = mutate_holder(&mut h, &mut vh);
    intrinsic.storage.clear(&mut vh.slots);
    intrinsic.storage.end(move vh.slots);
    intrinsic.mem.end(move heap);
    return total;
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));

    let bad = "struct Slot { val: i32 } struct Holder { s: Slot } impl Holder { pub fn get<'a>(self: &'a Self) -> &'a Slot { return &self.s; } pub fn get_mut<'a>(self: &'a mut Self) -> &'a mut Slot { return &mut self.s; } } fn bad(h: &mut Holder) -> void { h.get_mut().val = h.get().val; } fn main() -> i32 { return 0; }";
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(bad);
    let emit = common::zeo_bin()
        .arg("emit-c")
        .arg(source)
        .arg("-o")
        .arg(workspace.0.join("bad.c"))
        .output()
        .unwrap();
    let diagnostic = String::from_utf8_lossy(&emit.stderr);
    assert!(
        !emit.status.success() && diagnostic.contains("live borrow"),
        "Expected live borrow rejection: {diagnostic}"
    );
}
