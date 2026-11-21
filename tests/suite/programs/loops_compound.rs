use crate::common::{self, Workspace};

#[test]
fn for_range_loops_exclusive_inclusive_and_labeled_control_flow() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
use intrinsic;

fn main() -> i32 {
    var storage: [u8; 64] = [0; 64];
    var alloc = intrinsic.mem.fixed(&mut storage);
    defer intrinsic.mem.end(move alloc);
    var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 4, 0);
    {
        var ma = intrinsic.mem.slice_mut(&mut buf);
        for i in 0..intrinsic.mem.len(ma) {
            ma[i] = 10;
            if i == 1 { ma[i] += 10; }
            if i == 2 { ma[i] += 20; }
            if i == 3 { ma[i] += 30; }
        }
    }
    var slice_sum: u8 = 0;
    {
        var view = intrinsic.mem.slice(&buf);
        for i in 0..intrinsic.mem.len(view) {
            slice_sum += view[i];
        }
    }
    intrinsic.mem.release(move buf);
    if slice_sum != 100 { return 1; }

    // Type inference from end (i32) and start (u8)
    var n: i32 = 6;
    var acc: i32 = 0;
    for i in 1..n {
        acc += i;
    }
    if acc != 15 { return 2; }

    var start_u8: u8 = 250;
    var end_u8: u8 = 255;
    var count_excl: i32 = 0;
    for _i in start_u8..end_u8 {
        count_excl += 1;
    }
    if count_excl != 5 { return 3; }

    // Inclusive range up to u8::MAX without overflow
    var count_incl: i32 = 0;
    for _i in start_u8..=end_u8 {
        count_incl += 1;
    }
    if count_incl != 6 { return 4; }

    // Empty ranges
    var empty: i32 = 0;
    for _i in 5..5 { empty += 1; }
    for _i in 5..3 { empty += 1; }
    for _i in 5..=4 { empty += 1; }
    if empty != 0 { return 5; }

    // Unlabeled break and continue
    var odd_sum: usize = 0;
    for i in 0..10 {
        if i == 8 { break; }
        if (i % 2) == 0 { continue; }
        odd_sum += i;
    }
    // 1 + 3 + 5 + 7 = 16
    if odd_sum != 16 { return 6; }

    // Labeled outer and inner for loops
    var labeled_total: i32 = 0;
    'outer: for o in 0..5 {
        'inner: for j in 0..4 {
            if o == 1 && j == 2 { continue 'inner; }
            if o == 2 && j == 1 { continue 'outer; }
            if o == 4 && j == 1 { break 'outer; }
            if j == 3 { break 'inner; }
            labeled_total += 1;
        }
        labeled_total += 10;
    }
    // o=0: j=0,1,2 (+3), j=3 break 'inner, +10 => 13
    // o=1: j=0,1 (+2), j=2 continue 'inner, j=3 break 'inner, +10 => 25
    // o=2: j=0 (+1), j=1 continue 'outer => 26
    // o=3: j=0,1,2 (+3), j=3 break 'inner, +10 => 39
    // o=4: j=0 (+1), j=1 break 'outer => 40
    if labeled_total != 40 { return 7; }

    return 42;
}
",
    );
    let build = workspace.build_program(&source);
    assert!(build.status.success(), "{build:?}");
    let status = workspace.run_exe();
    assert_eq!(status.code(), Some(42), "{status:?}");
}

#[test]
fn for_loop_variable_is_immutable() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
fn main() -> i32 {
    for i in 0..5 {
        i += 1;
    }
    return 0;
}
",
    );
    let output = workspace.build_program(&source);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("cannot assign to a const binding"),
        "{stderr}"
    );
}

#[test]
fn compound_assignments_on_locals_pointers_slices_and_floats() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
use intrinsic;

struct Vm {
    pc: usize,
    acc: i32,
}

fn step_vm(vm: &mut Vm) -> void {
    (*vm).pc += 1;
    (*vm).acc -= 3;
}

fn main() -> i32 {
    var x: i32 = 10;
    x += 5;   // 15
    x -= 3;   // 12
    x *= 4;   // 48
    x /= 3;   // 16
    x %= 7;   // 2
    x <<= 3;  // 16
    x >>= 1;  // 8
    x |= 3;   // 11
    x &= 14;  // 10
    x ^= 6;   // 12
    if x != 12 { return 1; }

    var vm = Vm { pc: 2, acc: 10 };
    step_vm(&mut vm);
    if vm.pc != 3 { return 2; }
    if vm.acc != 7 { return 3; }

    var storage: [u8; 64] = [0; 64];
    var alloc = intrinsic.mem.fixed(&mut storage);
    defer intrinsic.mem.end(move alloc);
    var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 3, 0);
    {
        var ma = intrinsic.mem.slice_mut(&mut buf);
        ma[0] = 1;
        ma[1] = 2;
        ma[2] = 3;
        ma[1] |= 4;   // 6
        ma[1] &= 15;  // 6
        ma[1] += 1;   // 7
    }
    {
        var view = intrinsic.mem.slice(&buf);
        if view[1] != 7 {
            intrinsic.mem.release(move buf);
            return 4;
        }
    }
    intrinsic.mem.release(move buf);

    var f: f64 = 1.5;
    f += 2.5;
    f *= 2.0;
    if f != 8.0 { return 5; }

    return 42;
}
",
    );
    let build = workspace.build_program(&source);
    assert!(build.status.success(), "{build:?}");
    let status = workspace.run_exe();
    assert_eq!(status.code(), Some(42), "{status:?}");
}

#[test]
fn compound_assignments_enforce_checked_overflow_and_initialization() {
    let workspace = Workspace::new("zeo-programs");
    let overflow = workspace.source(
        r"
fn bump(x: u8, d: u8) -> u8 {
    var v: u8 = x;
    v += d;
    return v;
}

fn main() -> i32 {
    var _r: u8 = bump(250, 10);
    return 0;
}
",
    );
    let exe = workspace.0.join("overflow.exe");
    let build = common::zeo_bin()
        .arg("build")
        .arg(&overflow)
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(build.status.success(), "{build:?}");
    let run = std::process::Command::new(&exe).output().unwrap();
    assert!(
        !run.status.success(),
        "expected overflow panic, got {run:?}"
    );

    let uninit = workspace.source(
        r"
fn main() -> i32 {
    var x: i32;
    x += 1;
    return x;
}
",
    );
    let build_uninit = workspace.build_program(&uninit);
    assert!(!build_uninit.status.success());
}
