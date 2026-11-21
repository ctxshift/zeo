use crate::common;
use common::Workspace;
use std::fmt::Write as _;
use std::process::{Command, Output};

trait TextExt {
    fn compile(&self, source: &str, build: bool, checks: bool) -> Output;
    fn run(&self, source: &str, checks: bool);
}

impl TextExt for Workspace {
    fn compile(&self, source: &str, build: bool, checks: bool) -> Output {
        self.write_file("input.zeo", source);
        let mut command = common::zeo_bin();
        command
            .arg(if build { "build" } else { "emit-c" })
            .arg(self.0.join("input.zeo"))
            .arg("-o")
            .arg(self.0.join(if build { "app.exe" } else { "out.c" }));
        if build {
            command.arg("--no-cache");
        } else {
            command.arg("--cache-dir").arg(self.0.join("cache"));
        }
        command
            .args(["--runtime-checks", if checks { "on" } else { "off" }])
            .output()
            .unwrap()
    }
    fn run(&self, source: &str, checks: bool) {
        let output = self.compile(source, true, checks);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            Command::new(self.0.join("app.exe"))
                .status()
                .unwrap()
                .code(),
            Some(42)
        );
    }
}

#[test]
fn string_literals_have_static_storage_and_checked_escapes() {
    let source = r#"
        fn message() -> Text<'static> { return "A\n\u{e9}\0"; }
        fn main() -> i32 {
            const value = message();
            const text_bytes = intrinsic.text.bytes(value);
            if intrinsic.text.len(value) != 5 || text_bytes[0] != 65 || text_bytes[1] != 10
                || text_bytes[2] != 195 || text_bytes[3] != 169 || text_bytes[4] != 0 { return 1; }
            const raw = b"\xFF\0Z";
            if intrinsic.mem.len(raw) != 3 || raw[0] != 255 || raw[1] != 0 || raw[2] != 90 { return 2; }
            if intrinsic.text.len("é") != 2 || intrinsic.text.len("") != 0 { return 3; }
            return 42;
        }
    "#;
    let workspace = Workspace::new("zeo-text");
    workspace.run(source, true);
    workspace.run(source, false);
}

#[test]
fn string_literals_reject_malformed_escapes_and_invalid_utf8() {
    for (source, reason) in [
        (
            r#"fn main() -> i32 { const x = "\q"; return 0; }"#,
            "unknown string escape",
        ),
        (
            r#"fn main() -> i32 { const x = "\xG0"; return 0; }"#,
            "invalid hex byte escape",
        ),
        (
            r#"fn main() -> i32 { const x = "\xFF"; return 0; }"#,
            "text literal is not valid UTF-8",
        ),
        (
            r#"fn main() -> i32 { const x = "\u{d800}"; return 0; }"#,
            "invalid Unicode scalar value",
        ),
        (
            r#"fn main() -> i32 { const x = b"\u{41}"; return 0; }"#,
            "unknown string escape",
        ),
        (
            "fn main() -> i32 { const x = \"unterminated; return 0; }",
            "unterminated string literal",
        ),
    ] {
        let output = Workspace::new("zeo-text").compile(source, false, true);
        assert!(!output.status.success(), "accepted {source}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(reason),
            "{source}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let borrowed = "fn bad<'a>(value: Text<'a>) -> Text<'static> { return value; } fn main() -> i32 { return 0; }";
    let output = Workspace::new("zeo-text").compile(borrowed, false, true);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("returned borrow is not justified"));
}

#[test]
fn byte_character_literals_have_u8_type_and_checked_escapes() {
    let workspace = Workspace::new("zeo-text");
    let source = r"
        fn main() -> i32 {
            const a: u8 = b'A';
            if a != 65 || b'\n' != 10 || b'\'' != 39 || b'\\' != 92
                || b'\xFF' != 255 || b'0' != 48 { return 1; }
            return 42;
        }
    ";
    workspace.run(source, true);
    for (literal, reason) in [
        ("b''", "exactly one byte"),
        ("b'AB'", "exactly one byte"),
        ("b'é'", "ASCII or escapes"),
        ("b'\\q'", "unknown string escape"),
        ("b'\\xGG'", "invalid hex byte escape"),
        ("b'\\u{41}'", "unknown string escape"),
        ("b'A", "unterminated byte character literal"),
    ] {
        let source = format!("fn main() -> i32 {{ const value = {literal}; return 0; }}");
        let output = Workspace::new("zeo-text").compile(&source, false, true);
        assert!(!output.status.success(), "accepted {literal}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(reason),
            "{literal}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let output = Workspace::new("zeo-text").compile(
        "fn main() -> i32 { const value: i32 = b'A'; return value; }",
        false,
        true,
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("expected i32, found u8"));
}

#[test]
fn validates_utf8_boundaries_even_without_runtime_checks() {
    let cases: &[(&[u8], bool)] = &[
        (&[], true),
        (&[0, 65, 127], true),
        (&[0xc2, 0x80], true),
        (&[0xdf, 0xbf], true),
        (&[0xe0, 0xa0, 0x80], true),
        (&[0xed, 0x9f, 0xbf], true),
        (&[0xef, 0xbf, 0xbf], true),
        (&[0xf0, 0x90, 0x80, 0x80], true),
        (&[0xf4, 0x8f, 0xbf, 0xbf], true),
        (&[0x80], false),
        (&[0xc0, 0x80], false),
        (&[0xc1, 0xbf], false),
        (&[0xc2], false),
        (&[0xe0, 0x9f, 0xbf], false),
        (&[0xed, 0xa0, 0x80], false),
        (&[0xf0, 0x8f, 0xbf, 0xbf], false),
        (&[0xf4, 0x90, 0x80, 0x80], false),
        (&[0xf5, 0x80, 0x80, 0x80], false),
        (&[0xff], false),
        (&[0xe2, 0x82], false),
        (&[0xe2, 0x28, 0xa1], false),
        (&[0x41, 0xc2, 0x42], false),
    ];
    let mut source = String::from("fn main() -> i32 {");
    let mut runs = Vec::new();
    for offset in [7, 8, 15, 16, 31, 32, 63] {
        for tail in [&b"\xc3\xa9end"[..], &b"\xc3"[..], &b"\x80"[..]] {
            let mut bytes = vec![b'a'; offset];
            bytes.extend_from_slice(tail);
            runs.push(bytes);
        }
    }
    for (bytes, valid) in cases.iter().copied().chain(
        runs.iter()
            .map(|bytes| (bytes.as_slice(), std::str::from_utf8(bytes).is_ok())),
    ) {
        let _ = write!(
            source,
            "{{ const bytes: [u8; {}] = {:?}; match intrinsic.text.validate(&bytes) {{ Result.Ok(value) => {{ if {} {{ return 1; }} if intrinsic.text.len(value) != {} {{ return 2; }} }} Result.Err(error) => {{ if {} {{ return 3; }} match error {{ TextError.InvalidUtf8 => {{}} _ => {{ return 4; }} }} }} }} }}",
            bytes.len(),
            bytes,
            !valid,
            bytes.len(),
            valid
        );
    }
    source.push_str("return 42; }");
    let workspace = Workspace::new("zeo-text");
    workspace.run(&source, true);
    workspace.run(&source, false);
}

#[test]
fn validates_borrowed_buffer_slices_without_allocating() {
    Workspace::new("zeo-text").run(
        r"
        fn main() -> i32 {
            var storage: [u8; 3] = [0; 3];
            var allocator = intrinsic.mem.fixed(&mut storage);
            const buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 3, 65);
            match intrinsic.text.validate(intrinsic.mem.slice(&buffer)) {
                Result.Ok(value) => {
                    const bytes = intrinsic.text.bytes(value);
                    const valid = intrinsic.text.len(value) == 3 && bytes[2] == 65;
                    intrinsic.mem.release(move buffer);
                    intrinsic.mem.end(move allocator);
                    if valid { return 42; }
                    return 1;
                }
                Result.Err(error) => {
                    intrinsic.mem.release(move buffer);
                    intrinsic.mem.end(move allocator);
                    return 2;
                }
            }
        }
        ",
        true,
    );
}

#[test]
fn copies_text_and_c_strings_with_explicit_allocator_cleanup() {
    let workspace = Workspace::new("zeo-text");
    for checks in [true, false] {
        workspace.run(include_str!("../../examples/text.zeo"), checks);
    }
}

#[test]
fn handles_empty_text_capacity_failure_and_independent_owned_storage() {
    Workspace::new("zeo-text").run(r"
        fn copy<'a>(allocator: &'a mut FixedAllocator) -> Result<OwnedString<'a>, TextError> {
            const source: [u8; 2] = [65, 66];
            match intrinsic.text.validate(&source) {
                Result.Ok(value) => {
                    return intrinsic.text.copy(move allocator, value);
                }
                Result.Err(error) => { return Result.Err(error); }
            }
        }
        fn main() -> i32 {
            var storage: [u8; 2] = [0; 2];
            var allocator = intrinsic.mem.fixed(&mut storage);
            match copy(&mut allocator) {
                Result.Ok(owner) => {
                    const view = intrinsic.text.view(&owner);
                    const bytes = intrinsic.text.bytes(view);
                    const valid = bytes[0] == 65 && bytes[1] == 66;
                    intrinsic.text.release(move owner);
                    intrinsic.mem.end(move allocator);
                    if !valid { return 1; }
                }
                Result.Err(error) => { intrinsic.mem.end(move allocator); return 9; }
            }
            var empty: [u8; 0] = [];
            var zero = intrinsic.mem.fixed(&mut empty);
            const input: [u8; 0] = [];
            match intrinsic.text.validate(&input) {
                Result.Ok(value) => {
                    match intrinsic.text.copy(&mut zero, value) {
                        Result.Ok(owner) => { intrinsic.text.release(move owner); }
                        Result.Err(error) => { intrinsic.mem.end(move zero); return 2; }
                    }
                    match intrinsic.text.c_string(&mut zero, value) {
                        Result.Ok(owner) => { intrinsic.text.release(move owner); intrinsic.mem.end(move zero); return 3; }
                        Result.Err(error) => {
                            match error { TextError.OutOfMemory => {} _ => { intrinsic.mem.end(move zero); return 4; } }
                        }
                    }
                    intrinsic.mem.end(move zero);
                    var byte: [u8; 1] = [99];
                    var one = intrinsic.mem.fixed(&mut byte);
                    match intrinsic.text.c_string(&mut one, value) {
                        Result.Ok(owner) => {
                            const bytes = intrinsic.text.c_bytes(&owner);
                            const valid = intrinsic.mem.len(bytes) == 1 && bytes[0] == 0;
                            const pointer = intrinsic.text.c_ptr(&owner);
                            unsafe { const first = intrinsic.mem.raw_read(pointer, 0); if first != 0 { intrinsic.text.release(move owner); intrinsic.mem.end(move one); return 5; } }
                            intrinsic.text.release(move owner); intrinsic.mem.end(move one);
                            if !valid { return 6; }
                        }
                        Result.Err(error) => { intrinsic.mem.end(move one); return 7; }
                    }
                }
                Result.Err(error) => { intrinsic.mem.end(move zero); return 8; }
            }
            return 42;
        }
    ", true);
}

#[test]
fn permits_user_types_to_shadow_text_names() {
    let workspace = Workspace::new("zeo-text");
    for name in ["Text", "OwnedString", "CString", "TextError"] {
        let source = format!(
            "struct {name} {{ value: i32 }} fn make() -> {name} {{ return {name} {{ value: 42 }}; }} fn main() -> i32 {{ const value = make(); return value.value; }}"
        );
        let output = workspace.compile(&source, false, true);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn rejects_text_aliasing_escapes_and_unreleased_owners() {
    let workspace = Workspace::new("zeo-text");
    let cases = [
        (
            "fn escape() -> Text { const bytes: [u8; 1] = [65]; match intrinsic.text.validate(&bytes) { Result.Ok(value) => { return value; } Result.Err(error) => { return escape(); } } } fn main() -> i32 { return 42; }",
            "returned borrow",
        ),
        (
            "fn main() -> i32 { var bytes: [u8; 1] = [65]; match intrinsic.text.validate(&bytes) { Result.Ok(value) => { bytes[0] = 0; const length = intrinsic.text.len(value); return 42; } Result.Err(error) => { return 1; } } }",
            "live borrow",
        ),
        (
            "fn main() -> i32 { var storage: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut storage); const bytes: [u8; 1] = [65]; match intrinsic.text.validate(&bytes) { Result.Ok(value) => { match intrinsic.text.copy(&mut allocator, value) { Result.Ok(owner) => { return 42; } Result.Err(error) => {} } } Result.Err(error) => {} } intrinsic.mem.end(move allocator); return 1; }",
            "resource",
        ),
        (
            "fn main() -> i32 { const bytes: [u8; 1] = [65]; const invalid: Text = bytes; return 42; }",
            "expected Text",
        ),
        (
            "fn main() -> i32 { var storage: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut storage); const bytes: [u8; 1] = [65]; match intrinsic.text.validate(&bytes) { Result.Ok(value) => { match intrinsic.text.copy(&mut allocator, value) { Result.Ok(owner) => { const view = intrinsic.text.view(&owner); intrinsic.text.release(move owner); const length = intrinsic.text.len(view); } Result.Err(error) => {} } } Result.Err(error) => {} } intrinsic.mem.end(move allocator); return 42; }",
            "live borrow",
        ),
        (
            "fn main() -> i32 { var storage: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut storage); const bytes: [u8; 1] = [65]; match intrinsic.text.validate(&bytes) { Result.Ok(value) => { match intrinsic.text.copy(&mut allocator, value) { Result.Ok(owner) => { intrinsic.mem.end(move allocator); intrinsic.text.release(move owner); return 42; } Result.Err(error) => {} } } Result.Err(error) => {} } intrinsic.mem.end(move allocator); return 1; }",
            "live borrow",
        ),
    ];
    for (source, message) in cases {
        let output = workspace.compile(source, false, true);
        assert!(!output.status.success(), "accepted: {source}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(message),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn text_equals_and_parse_integers() {
    let source = r#"
        fn main() -> i32 {
            if !intrinsic.text.equals("hello", "hello") { return 1; }
            if intrinsic.text.equals("hello", "world") { return 2; }
            if intrinsic.text.equals("hello", "hell") { return 3; }
            if !intrinsic.text.equals("", "") { return 4; }

            match intrinsic.text.parse_i64("0") {
                Option.Some(v) => { if v != 0 { return 5; } }
                Option.None => { return 6; }
            }
            match intrinsic.text.parse_i64("-42") {
                Option.Some(v) => { if v != -42 { return 7; } }
                Option.None => { return 8; }
            }
            const min_i64: i64 = -9223372036854775807 - 1;
            match intrinsic.text.parse_i64("-9223372036854775808") {
                Option.Some(v) => { if v != min_i64 { return 9; } }
                Option.None => { return 10; }
            }
            const max_i64: i64 = 9223372036854775807;
            match intrinsic.text.parse_i64("9223372036854775807") {
                Option.Some(v) => { if v != max_i64 { return 11; } }
                Option.None => { return 12; }
            }
            match intrinsic.text.parse_i64("9223372036854775808") {
                Option.Some(_) => { return 13; }
                Option.None => {}
            }
            match intrinsic.text.parse_i64("-9223372036854775809") {
                Option.Some(_) => { return 14; }
                Option.None => {}
            }
            match intrinsic.text.parse_i64("") {
                Option.Some(_) => { return 15; }
                Option.None => {}
            }
            match intrinsic.text.parse_i64("-") {
                Option.Some(_) => { return 16; }
                Option.None => {}
            }
            match intrinsic.text.parse_i64("12a") {
                Option.Some(_) => { return 17; }
                Option.None => {}
            }

            match intrinsic.text.parse_u64("0") {
                Option.Some(v) => { if v != 0 { return 18; } }
                Option.None => { return 19; }
            }
            const max_u64: u64 = 18446744073709551615;
            match intrinsic.text.parse_u64("18446744073709551615") {
                Option.Some(v) => { if v != max_u64 { return 20; } }
                Option.None => { return 21; }
            }
            match intrinsic.text.parse_u64("18446744073709551616") {
                Option.Some(_) => { return 22; }
                Option.None => {}
            }
            match intrinsic.text.parse_u64("-1") {
                Option.Some(_) => { return 23; }
                Option.None => {}
            }
            match intrinsic.text.parse_u64("") {
                Option.Some(_) => { return 24; }
                Option.None => {}
            }
            return 42;
        }
    "#;
    let workspace = Workspace::new("zeo-text-parse");
    workspace.run(source, true);
    workspace.run(source, false);
}

#[test]
fn text_search_returns_utf8_byte_offsets() {
    let source = concat!(
        "use intrinsic;\n",
        include_str!("../fixtures/text_search.zeo"),
        "fn main() -> i32 { return probe_text(169); }"
    );
    let workspace = Workspace::new("zeo-text-search");
    workspace.run(source, true);
    workspace.run(source, false);
}
