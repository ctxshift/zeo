use crate::common;
use common::Workspace;
use common::wasi::installed_tools;
use std::process::Command;

#[test]
fn fmt_package_modules_coexist_with_legacy_intrinsics() {
    let workspace = Workspace::new("zeo-fmt-packages");
    let manifest = workspace.write_file(
        "app/package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies]\ncore = { path = '../core' }\nstd = { path = '../std' }\n",
    );
    for namespace in ["core", "std"] {
        workspace.write_file(
            format!("{namespace}/package.toml"),
            &format!(
                "manifest-version = 1\n[package]\nname = 'zeo-{namespace}'\nversion = '0.1.0'\nsource-root = 'src'\nnamespace = '{namespace}'\n",
            ),
        );
    }
    workspace.write_file(
        "core/src/fmt/fmt.zeo",
        r#"
        pub struct BufWriter { pub value: i32 }
        pub interface Writer { fn write(dst: &mut Self, value: i32) -> void; }
        impl Writer for BufWriter {
            fn write(dst: &mut Self, value: i32) -> void { write_i32(dst, value); }
        }
        pub fn write_i32(dst: &mut BufWriter, value: i32) -> void { (*dst).value = value; }
        pub fn write_text<W: Writer>(dst: &mut W, value: Text) -> void {
            if intrinsic.text.equals(value, "42") { W.write(dst, 42); }
        }
        "#,
    );
    workspace.write_file(
        "std/src/fmt/fmt.zeo",
        "pub fn write_i32(value: i32) -> i32 { return value + 2; }",
    );
    let main = "app/src/main.zeo";
    workspace.write_file(
        main,
        r#"
        use core;
        use core.fmt as core_fmt;
        use std;
        use std.fmt as hosted_fmt;
        use intrinsic;

        fn set<W: core.fmt.Writer>(dst: &mut W, value: Text) -> void {
            core_fmt.write_text::<W>(dst, value);
        }

        fn length_is(result: Option<usize>, expected: usize) -> bool {
            match result {
                Option.Some(length) => { return length == expected; }
                Option.None => { return false; }
            }
        }

        fn main() -> i32 {
            var writer = core.fmt.BufWriter { value: 0 };
            core.fmt.write_i32(&mut writer, 40);
            if std.fmt.write_i32(writer.value) != 42 || hosted_fmt.write_i32(writer.value) != 42 {
                return 1;
            }
            set::<core.fmt.BufWriter>(&mut writer, "42");
            if writer.value != 42 { return 2; }

            var storage: [u8; 16] = [0; 16];
            var alloc = intrinsic.mem.fixed(&mut storage);
            defer intrinsic.mem.end(move alloc);
            var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 16, 0);
            defer intrinsic.mem.release(move buf);

            if !length_is(std.fmt.format_i64(-42, intrinsic.mem.slice_mut(&mut buf)), 3) { return 3; }
            if !length_is(std.fmt.format_u64(42, intrinsic.mem.slice_mut(&mut buf)), 2) { return 4; }
            if !length_is(std.fmt.format_usize(123, intrinsic.mem.slice_mut(&mut buf)), 3) { return 5; }
            if !length_is(std.fmt.format_hex_u64(255, intrinsic.mem.slice_mut(&mut buf)), 2) { return 6; }
            if !length_is(std.fmt.format_f64(1.5, 2, intrinsic.mem.slice_mut(&mut buf)), 4) { return 7; }
            if !length_is(std.fmt.format_bool(false, intrinsic.mem.slice_mut(&mut buf)), 5) { return 8; }
            if !length_is(std.fmt.write_text(intrinsic.mem.slice_mut(&mut buf), 0, "42"), 2) { return 9; }
            match std.fmt.parse_i64_slice(intrinsic.mem.subslice(intrinsic.mem.slice(&buf), 0, 2)) {
                Option.Some(value) => { if value != 42 { return 10; } }
                Option.None => { return 11; }
            }
            return 0;
        }
        "#,
    );
    let lock = workspace.zeo(&["lock", "app/package.toml"]);
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let build = workspace.build_program(&manifest);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(0));

    workspace.write_file(
        main,
        "use std; fn main() -> i32 { return std.fmt.missing(); }",
    );
    let check = workspace.zeo(&["check", "app/package.toml"]);
    let diagnostic = String::from_utf8_lossy(&check.stderr);
    assert!(
        !check.status.success() && diagnostic.contains("unknown function 'std.fmt.missing'"),
        "{diagnostic}"
    );
}

#[test]
fn fmt_integers_and_hex() {
    let ws = Workspace::new("zeo-fmt-ints");
    let source = r#"
        fn eq_bytes(buf: Slice, len: usize, expected: Text) -> bool {
            const exp = intrinsic.text.bytes(expected);
            if len != intrinsic.mem.len(exp) {
                return false;
            }
            var i: usize = 0;
            while i < len {
                if buf[i] != exp[i] {
                    return false;
                }
                i = i + 1;
            }
            return true;
        }

        fn main() -> i32 {
            var storage: [u8; 64] = [0; 64];
            var alloc = intrinsic.mem.fixed(&mut storage);
            defer intrinsic.mem.end(move alloc);
            var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 64, 0);
            defer intrinsic.mem.release(move buf);

            match intrinsic.fmt.format_i64(0, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "0") { return 1; } }
                Option.None => { return 2; }
            }
            match intrinsic.fmt.format_i64(-42, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "-42") { return 3; } }
                Option.None => { return 4; }
            }
            const min_i64: i64 = -9223372036854775807 - 1;
            match intrinsic.fmt.format_i64(min_i64, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "-9223372036854775808") { return 5; } }
                Option.None => { return 6; }
            }
            const max_i64: i64 = 9223372036854775807;
            match intrinsic.fmt.format_i64(max_i64, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "9223372036854775807") { return 7; } }
                Option.None => { return 8; }
            }

            match intrinsic.fmt.format_u64(0, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "0") { return 9; } }
                Option.None => { return 10; }
            }
            const max_u64: u64 = 18446744073709551615;
            match intrinsic.fmt.format_u64(max_u64, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "18446744073709551615") { return 11; } }
                Option.None => { return 12; }
            }

            match intrinsic.fmt.format_usize(12345, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "12345") { return 13; } }
                Option.None => { return 14; }
            }

            match intrinsic.fmt.format_hex_u64(0, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "0") { return 15; } }
                Option.None => { return 16; }
            }
            match intrinsic.fmt.format_hex_u64(255, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "ff") { return 17; } }
                Option.None => { return 18; }
            }
            match intrinsic.fmt.format_hex_u64(0xdeadbeef, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "deadbeef") { return 19; } }
                Option.None => { return 20; }
            }
            match intrinsic.fmt.format_hex_u64(max_u64, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "ffffffffffffffff") { return 21; } }
                Option.None => { return 22; }
            }

            return 0;
        }
    "#;
    let build = ws.program_command(source, true);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(ws.executable()).output().unwrap();
    assert_eq!(run.status.code(), Some(0));
}

#[test]
fn fmt_f64_values_and_edge_cases() {
    let ws = Workspace::new("zeo-fmt-f64");
    let source = r#"
        fn eq_bytes(buf: Slice, len: usize, expected: Text) -> bool {
            const exp = intrinsic.text.bytes(expected);
            if len != intrinsic.mem.len(exp) {
                return false;
            }
            var i: usize = 0;
            while i < len {
                if buf[i] != exp[i] {
                    return false;
                }
                i = i + 1;
            }
            return true;
        }

        fn main() -> i32 {
            var storage: [u8; 64] = [0; 64];
            var alloc = intrinsic.mem.fixed(&mut storage);
            defer intrinsic.mem.end(move alloc);
            var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 64, 0);
            defer intrinsic.mem.release(move buf);

            match intrinsic.fmt.format_f64(0.0, 2, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "0.00") { return 1; } }
                Option.None => { return 2; }
            }
            match intrinsic.fmt.format_f64(-0.0, 2, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "-0.00") { return 3; } }
                Option.None => { return 4; }
            }
            match intrinsic.fmt.format_f64(3.14159, 2, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "3.14") { return 5; } }
                Option.None => { return 6; }
            }
            match intrinsic.fmt.format_f64(-12.345, 2, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "-12.35") { return 7; } }
                Option.None => { return 8; }
            }
            match intrinsic.fmt.format_f64(1.999, 2, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "2.00") { return 9; } }
                Option.None => { return 10; }
            }
            match intrinsic.fmt.format_f64(0.05, 2, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "0.05") { return 11; } }
                Option.None => { return 12; }
            }
            match intrinsic.fmt.format_f64(42.7, 0, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "43") { return 13; } }
                Option.None => { return 14; }
            }

            const zero: f64 = 0.0;
            const nan_val: f64 = zero / zero;
            const inf_val: f64 = 1.0 / zero;
            const neg_inf_val: f64 = -1.0 / zero;

            match intrinsic.fmt.format_f64(nan_val, 2, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "NaN") { return 15; } }
                Option.None => { return 16; }
            }
            match intrinsic.fmt.format_f64(inf_val, 2, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "Inf") { return 17; } }
                Option.None => { return 18; }
            }
            match intrinsic.fmt.format_f64(neg_inf_val, 2, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "-Inf") { return 19; } }
                Option.None => { return 20; }
            }

            return 0;
        }
    "#;
    let build = ws.program_command(source, true);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(ws.executable()).output().unwrap();
    assert_eq!(run.status.code(), Some(0));
}

#[test]
fn fmt_bool_and_write_text() {
    let ws = Workspace::new("zeo-fmt-bool-text");
    let source = r#"
        fn eq_bytes(buf: Slice, len: usize, expected: Text) -> bool {
            const exp = intrinsic.text.bytes(expected);
            if len != intrinsic.mem.len(exp) {
                return false;
            }
            var i: usize = 0;
            while i < len {
                if buf[i] != exp[i] {
                    return false;
                }
                i = i + 1;
            }
            return true;
        }

        fn main() -> i32 {
            var storage: [u8; 64] = [0; 64];
            var alloc = intrinsic.mem.fixed(&mut storage);
            defer intrinsic.mem.end(move alloc);
            var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 64, 0);
            defer intrinsic.mem.release(move buf);

            match intrinsic.fmt.format_bool(true, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "true") { return 1; } }
                Option.None => { return 2; }
            }
            match intrinsic.fmt.format_bool(false, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(n) => { if !eq_bytes(intrinsic.mem.slice(&buf), n, "false") { return 3; } }
                Option.None => { return 4; }
            }

            var off: usize = 0;
            match intrinsic.fmt.write_text(intrinsic.mem.slice_mut(&mut buf), off, "hello") {
                Option.Some(next) => { off = next; }
                Option.None => { return 5; }
            }
            if off != 5 { return 6; }
            match intrinsic.fmt.write_text(intrinsic.mem.slice_mut(&mut buf), off, ", world") {
                Option.Some(next) => { off = next; }
                Option.None => { return 7; }
            }
            if off != 12 { return 8; }
            match intrinsic.fmt.write_text(intrinsic.mem.slice_mut(&mut buf), off, "") {
                Option.Some(next) => { off = next; }
                Option.None => { return 9; }
            }
            if off != 12 { return 10; }
            if !eq_bytes(intrinsic.mem.slice(&buf), off, "hello, world") { return 11; }

            return 0;
        }
    "#;
    let build = ws.program_command(source, true);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(ws.executable()).output().unwrap();
    assert_eq!(run.status.code(), Some(0));
}

#[test]
fn fmt_buffer_too_small_returns_none() {
    let ws = Workspace::new("zeo-fmt-small");
    let source = r#"
        fn main() -> i32 {
            var storage: [u8; 3] = [0; 3];
            var alloc = intrinsic.mem.fixed(&mut storage);
            defer intrinsic.mem.end(move alloc);
            var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 3, 0);
            defer intrinsic.mem.release(move buf);

            match intrinsic.fmt.format_i64(-100, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(_) => { return 1; }
                Option.None => {}
            }
            match intrinsic.fmt.format_u64(1000, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(_) => { return 2; }
                Option.None => {}
            }
            match intrinsic.fmt.format_usize(1000, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(_) => { return 3; }
                Option.None => {}
            }
            match intrinsic.fmt.format_hex_u64(0x1000, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(_) => { return 4; }
                Option.None => {}
            }
            match intrinsic.fmt.format_f64(1.25, 2, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(_) => { return 5; }
                Option.None => {}
            }
            const zero: f64 = 0.0;
            match intrinsic.fmt.format_f64(-1.0 / zero, 2, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(_) => { return 6; }
                Option.None => {}
            }
            match intrinsic.fmt.format_bool(true, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(_) => { return 7; }
                Option.None => {}
            }
            match intrinsic.fmt.format_bool(false, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(_) => { return 8; }
                Option.None => {}
            }
            match intrinsic.fmt.write_text(intrinsic.mem.slice_mut(&mut buf), 0, "abcd") {
                Option.Some(_) => { return 9; }
                Option.None => {}
            }
            match intrinsic.fmt.write_text(intrinsic.mem.slice_mut(&mut buf), 2, "ab") {
                Option.Some(_) => { return 10; }
                Option.None => {}
            }
            match intrinsic.fmt.write_text(intrinsic.mem.slice_mut(&mut buf), 4, "") {
                Option.Some(_) => { return 11; }
                Option.None => {}
            }

            var storage2: [u8; 2] = [0; 2];
            var alloc2 = intrinsic.mem.fixed(&mut storage2);
            defer intrinsic.mem.end(move alloc2);
            var buf2 = intrinsic.mem.allocate_or_panic(&mut alloc2, 2, 0);
            defer intrinsic.mem.release(move buf2);

            match intrinsic.fmt.format_f64(zero / zero, 2, intrinsic.mem.slice_mut(&mut buf2)) {
                Option.Some(_) => { return 12; }
                Option.None => {}
            }
            match intrinsic.fmt.format_f64(1.0 / zero, 2, intrinsic.mem.slice_mut(&mut buf2)) {
                Option.Some(_) => { return 13; }
                Option.None => {}
            }

            return 0;
        }
    "#;
    let build = ws.program_command(source, true);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(ws.executable()).output().unwrap();
    assert_eq!(run.status.code(), Some(0));
}

#[test]
fn fmt_freestanding_wasm_emit_c_and_build() {
    let directory = common::next_temp_dir("zeo-fmt-wasm-freestanding");
    let source = directory.join("fmt_freestanding.zeo");
    std::fs::write(
        &source,
        r#"
        use intrinsic;
        export C fn format_summary(val: i64, ratio: f64, ok: bool) -> usize {
            var storage: [u8; 128] = [0; 128];
            var alloc = intrinsic.mem.fixed(&mut storage);
            defer intrinsic.mem.end(move alloc);
            var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 128, 0);
            defer intrinsic.mem.release(move buf);

            var total: usize = 0;
            match intrinsic.fmt.write_text(intrinsic.mem.slice_mut(&mut buf), 0, "val=") {
                Option.Some(n) => { total = n; }
                Option.None => { return 0; }
            }
            match intrinsic.fmt.format_i64(val, intrinsic.mem.subslice_mut(intrinsic.mem.slice_mut(&mut buf), total, 128 - total)) {
                Option.Some(n) => { total = total + n; }
                Option.None => { return 0; }
            }
            match intrinsic.fmt.format_u64(42, intrinsic.mem.subslice_mut(intrinsic.mem.slice_mut(&mut buf), total, 128 - total)) {
                Option.Some(n) => { total = total + n; }
                Option.None => { return 0; }
            }
            match intrinsic.fmt.format_usize(total, intrinsic.mem.subslice_mut(intrinsic.mem.slice_mut(&mut buf), total, 128 - total)) {
                Option.Some(n) => { total = total + n; }
                Option.None => { return 0; }
            }
            match intrinsic.fmt.format_hex_u64(0xbeef, intrinsic.mem.subslice_mut(intrinsic.mem.slice_mut(&mut buf), total, 128 - total)) {
                Option.Some(n) => { total = total + n; }
                Option.None => { return 0; }
            }
            match intrinsic.fmt.format_f64(ratio, 2, intrinsic.mem.subslice_mut(intrinsic.mem.slice_mut(&mut buf), total, 128 - total)) {
                Option.Some(n) => { total = total + n; }
                Option.None => { return 0; }
            }
            match intrinsic.fmt.format_bool(ok, intrinsic.mem.subslice_mut(intrinsic.mem.slice_mut(&mut buf), total, 128 - total)) {
                Option.Some(n) => { total = total + n; }
                Option.None => { return 0; }
            }
            return total;
        }
        "#,
    )
    .unwrap();

    for (platform, c_name, wasm_name) in [
        ("wasm32-freestanding", "fmt32.c", "fmt32.wasm"),
        ("wasm64-freestanding", "fmt64.c", "fmt64.wasm"),
    ] {
        let out_c = directory.join(c_name);
        let emit = common::zeo_bin()
            .args(["emit-c", source.to_str().unwrap(), "-o"])
            .arg(&out_c)
            .args(["--platform", platform, "--kind", "shared-library"])
            .output()
            .unwrap();
        assert!(
            emit.status.success(),
            "{platform}: {}",
            String::from_utf8_lossy(&emit.stderr)
        );
        let c_code = std::fs::read_to_string(&out_c).unwrap();
        assert!(c_code.contains("zeo_fmt_i64("), "{c_code}");
        assert!(c_code.contains("zeo_fmt_u64("), "{c_code}");
        assert!(c_code.contains("zeo_fmt_usize("), "{c_code}");
        assert!(c_code.contains("zeo_fmt_hex_u64("), "{c_code}");
        assert!(c_code.contains("zeo_fmt_f64("), "{c_code}");
        assert!(c_code.contains("zeo_fmt_bool("), "{c_code}");
        assert!(c_code.contains("zeo_fmt_write_text("), "{c_code}");
        assert!(!c_code.contains("snprintf"), "{c_code}");
        let fmt_section = c_code
            .split("/* Freestanding-safe formatting primitives")
            .nth(1)
            .expect("fmt.c runtime section should be emitted");
        assert!(!fmt_section.contains("<stdio.h>"), "{fmt_section}");
        assert!(!fmt_section.contains("<stdlib.h>"), "{fmt_section}");
        assert!(!fmt_section.contains("<string.h>"), "{fmt_section}");

        if installed_tools().is_some() {
            let out_wasm = directory.join(wasm_name);
            let build = common::zeo_bin()
                .args(["build", source.to_str().unwrap(), "-o"])
                .arg(&out_wasm)
                .args(["--platform", platform, "--kind", "shared-library"])
                .output()
                .unwrap();
            assert!(
                build.status.success(),
                "{platform} wasm build failed: {}",
                String::from_utf8_lossy(&build.stderr)
            );
            let bytes = std::fs::read(&out_wasm).unwrap();
            assert!(bytes.starts_with(b"\0asm\x01\0\0\0"));
        }
    }

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn fmt_parse_i64_slice() {
    let ws = Workspace::new("zeo-fmt-parse-i64-slice");
    let source = r#"
        fn main() -> i32 {
            match intrinsic.fmt.parse_i64_slice(b"0") {
                Option.Some(v) => { if v != 0 { return 1; } }
                Option.None => { return 2; }
            }
            match intrinsic.fmt.parse_i64_slice(b"-123456") {
                Option.Some(v) => { if v != -123456 { return 3; } }
                Option.None => { return 4; }
            }
            const min_i64: i64 = -9223372036854775807 - 1;
            match intrinsic.fmt.parse_i64_slice(b"-9223372036854775808") {
                Option.Some(v) => { if v != min_i64 { return 5; } }
                Option.None => { return 6; }
            }
            const max_i64: i64 = 9223372036854775807;
            match intrinsic.fmt.parse_i64_slice(b"9223372036854775807") {
                Option.Some(v) => { if v != max_i64 { return 7; } }
                Option.None => { return 8; }
            }
            match intrinsic.fmt.parse_i64_slice(b"9223372036854775808") {
                Option.Some(_) => { return 9; }
                Option.None => {}
            }
            match intrinsic.fmt.parse_i64_slice(b"") {
                Option.Some(_) => { return 10; }
                Option.None => {}
            }
            match intrinsic.fmt.parse_i64_slice(b"-") {
                Option.Some(_) => { return 11; }
                Option.None => {}
            }
            match intrinsic.fmt.parse_i64_slice(b"42x") {
                Option.Some(_) => { return 12; }
                Option.None => {}
            }
            return 42;
        }
    "#;
    ws.write_file("input.zeo", source);
    let exe = ws.0.join("app.exe");
    let build = common::zeo_bin()
        .args(["build", ws.0.join("input.zeo").to_str().unwrap(), "-o"])
        .arg(&exe)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(Command::new(&exe).status().unwrap().code(), Some(42));
}
