use crate::common;
use common::Workspace;
use std::fmt::Write as _;
use std::process::{Command, Output};

trait TextExt {
    fn compile(&self, source: &str, build: bool, checks: bool) -> Output;
    fn run(&self, source: &str, checks: bool);
}

#[test]
fn text_release_follows_heap_text_across_cached_c_units() {
    let ws = Workspace::new("zeo-text-release-cache");
    ws.write_file("app/main.zeo", "fn main() -> i32 { return run(); }");
    ws.write_file(
        "app/dispose.zeo",
        "fn dispose(owner: CString) -> void { intrinsic.text.release(move owner); }",
    );
    for (step, heap) in [false, true, false].into_iter().enumerate() {
        let (setup, allocate) = if heap {
            (
                "var allocator = intrinsic.mem.heap();",
                "intrinsic.text.c_string_heap(&allocator, \"x\")",
            )
        } else {
            (
                "var storage: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut storage);",
                "intrinsic.text.c_string(&mut allocator, \"x\")",
            )
        };
        ws.write_file("app/run.zeo", &format!("fn run() -> i32 {{ {setup} defer intrinsic.mem.end(move allocator); match {allocate} {{ Result.Ok(owner) => {{ dispose(move owner); return 42; }} Result.Err(error) => {{ return 1; }} }} }}"));
        let out = ws.join(format!("generated-{step}"));
        let emitted = common::zeo_bin()
            .arg("emit-c")
            .arg(ws.join("app"))
            .arg("-o")
            .arg(&out)
            .output()
            .unwrap();
        assert!(
            emitted.status.success(),
            "{}",
            String::from_utf8_lossy(&emitted.stderr)
        );
        let (unit, code) = std::fs::read_dir(&out)
            .unwrap()
            .map(|file| {
                let path = file.unwrap().path();
                let code = std::fs::read_to_string(&path).unwrap();
                (path, code)
            })
            .find(|(_, code)| code.contains("dispose.zeo"))
            .expect("release-only C unit");
        if !heap {
            let cc = common::c_compiler();
            let compiler = std::path::Path::new(&cc)
                .file_stem()
                .unwrap()
                .to_string_lossy();
            let msvc =
                compiler.eq_ignore_ascii_case("cl") || compiler.eq_ignore_ascii_case("clang-cl");
            let object = ws.join(format!("dispose-{step}.obj"));
            let mut compile = Command::new(cc);
            compile.current_dir(&ws.0);
            if msvc {
                compile
                    .args(["/nologo", "/std:c11", "/c", "/Od"])
                    .arg(format!("/Fo{}", object.display()));
            } else {
                compile.args(["-std=c11", "-c", "-O0", "-o"]).arg(&object);
            }
            let compiled = compile.arg(unit).output().unwrap();
            assert!(compiled.status.success(), "{compiled:?}");
            let symbols = if msvc {
                Command::new("dumpbin")
                    .args(["/nologo", "/symbols"])
                    .arg(object)
                    .output()
                    .unwrap()
            } else {
                Command::new("nm").arg(object).output().unwrap()
            };
            assert!(symbols.status.success(), "{symbols:?}");
            let symbols = String::from_utf8_lossy(&symbols.stdout);
            assert!(
                !symbols.lines().any(|line| matches!(
                    line.split_whitespace().last(),
                    Some(
                        "free"
                            | "_free"
                            | "__imp_free"
                            | "__imp__free"
                            | "zeo_release"
                            | "_zeo_release"
                    )
                )),
                "{symbols}"
            );
        }
        assert_eq!(
            code.contains("zeo_release("),
            heap,
            "heap text at step {step}"
        );
        if !heap {
            assert!(!code.contains("free("), "fixed-only text release");
        }
        let output = common::zeo_bin()
            .arg("build")
            .arg(ws.join("app"))
            .arg("-o")
            .arg(ws.executable())
            .arg("--cache-dir")
            .arg(ws.join("build-cache"))
            .arg("--explain")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        if step > 0 {
            assert!(stderr.contains("C 1 reused, 2 generated"), "{stderr}");
        }
        assert_eq!(ws.run_exe().code(), Some(42));
    }
}

#[test]
fn heap_text_shares_allocator_and_releases_across_units() {
    let ws = Workspace::new("zeo-heap-text");
    ws.write_file(
        "app/factory/factory.zeo",
        r#"
pub fn make<'a>(heap: &'a HeapAllocator) -> Result<CString<'a>, TextError> {
    return intrinsic.text.c_string_heap(heap, "");
}
"#,
    );
    ws.write_file(
        "app/strings/strings.zeo",
        "pub fn release(owner: CString) -> void { intrinsic.text.release(move owner); }",
    );
    ws.write_file(
        "app/main.zeo",
        r#"
use factory;
use strings;
fn exercise() -> Result<i32, TextError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    const empty = try factory.make(&heap);
    defer strings.release(move empty);
    const greeting = try intrinsic.text.c_string_heap(&heap, "abc");
    defer strings.release(move greeting);
    const copy = try intrinsic.text.copy_heap(&heap, "a\0b");
    defer intrinsic.text.release(move copy);
    const bytes = intrinsic.text.c_bytes(&greeting);
    if intrinsic.mem.len(bytes) != 4 || bytes[0] != b'a' || bytes[3] != 0 { return Result.Ok(1); }
    const text = intrinsic.text.view(&copy);
    if !intrinsic.text.equals(text, "a\0b") { return Result.Ok(2); }
    unsafe {
        if intrinsic.mem.raw_read(intrinsic.text.c_ptr(&empty), 0) != 0 { return Result.Ok(3); }
    }
    match intrinsic.text.c_string_heap(&heap, "\0") {
        Result.Ok(unexpected) => { intrinsic.text.release(move unexpected); return Result.Ok(4); }
        Result.Err(error) => {
            match error {
                TextError.EmbeddedZero => {}
                _ => { return Result.Ok(5); }
            }
        }
    }
    return Result.Ok(42);
}
fn main() -> i32 {
    match exercise() { Result.Ok(code) => return code, Result.Err(error) => return 6, }
}
"#,
    );
    let output = ws.build_program(&ws.join("app"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(ws.run_exe().code(), Some(42));
}

#[test]
fn freestanding_text_release_links_fixed_and_heap_owners_across_units() {
    if common::wasi::installed_tools().is_none() {
        return;
    }
    let ws = Workspace::new("zeo-freestanding-text");
    ws.write_file(
        "app/dispose.zeo",
        "fn dispose(owner: CString) -> void { intrinsic.text.release(move owner); }",
    );
    for (setup, allocate) in [
        (
            "var bytes: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut bytes);",
            r#"intrinsic.text.c_string(&mut allocator, "x")"#,
        ),
        (
            "var allocator = intrinsic.mem.heap();",
            r#"intrinsic.text.c_string_heap(&allocator, "x")"#,
        ),
    ] {
        ws.write_file(
            "app/main.zeo",
            &format!(
                r"
export C fn exercise() -> i32 {{
    {setup}
    defer intrinsic.mem.end(move allocator);
    match {allocate} {{
        Result.Ok(owner) => {{ dispose(move owner); return 42; }}
        Result.Err(error) => {{ return 1; }}
    }}
}}
"
            ),
        );
        assert_freestanding_text_result(&ws, "exercise");
    }
}

fn assert_freestanding_text_result(ws: &Workspace, export: &str) {
    let artifact = ws.join("app.wasm");
    let output = common::zeo_bin()
        .arg("build")
        .arg(ws.join("app"))
        .arg("-o")
        .arg(&artifact)
        .args([
            "--platform",
            "wasm32-freestanding",
            "--kind",
            "shared-library",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let engine = wasmi::Engine::default();
    let module = wasmi::Module::new(&engine, &std::fs::read(artifact).unwrap()[..]).unwrap();
    assert_eq!(module.imports().count(), 0);
    let mut store = wasmi::Store::new(&engine, ());
    let instance = wasmi::Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let exercise = instance.get_typed_func::<(), i32>(&store, export).unwrap();
    assert_eq!(exercise.call(&mut store, ()).unwrap(), 42);
}

#[test]
fn heap_text_requires_shared_heap_and_explicit_release() {
    let ws = Workspace::new("zeo-heap-text-invalid");
    for (setup, body, message) in [
        (
            "var heap = intrinsic.mem.heap(); errdefer intrinsic.mem.end(move heap);",
            "const owner = try intrinsic.text.c_string_heap(&heap, \"\"); intrinsic.mem.end(move heap); intrinsic.text.release(move owner);",
            "live borrow",
        ),
        (
            "var heap = intrinsic.mem.heap(); defer intrinsic.mem.end(move heap);",
            "const owner = try intrinsic.text.c_string_heap(&heap, \"\");",
            "unreleased resource owner 'owner'",
        ),
        (
            "var bytes: [u8; 4] = [0; 4]; var fixed = intrinsic.mem.fixed(&mut bytes); defer intrinsic.mem.end(move fixed);",
            "const owner = try intrinsic.text.c_string_heap(&mut fixed, \"\"); intrinsic.text.release(move owner);",
            "expected &HeapAllocator",
        ),
    ] {
        let output = ws.compile(&format!("fn exercise() -> Result<void, TextError> {{ {setup} {body} return Result.Ok(); }} fn main() -> i32 {{ return 0; }}"), false, true);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{body}");
        assert!(stderr.contains(message), "{stderr}");
    }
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
    Workspace::new("zeo-text").run(r#"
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
                        Result.Ok(owner) => {
                            const bytes = intrinsic.text.bytes(intrinsic.text.view(&owner));
                            const valid: bool;
                            unsafe { valid = !intrinsic.mem.raw_is_null(intrinsic.mem.raw_slice(bytes)); }
                            intrinsic.text.release(move owner);
                            if !valid { intrinsic.mem.end(move zero); return 10; }
                        }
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
            var heap = intrinsic.mem.heap();
            defer intrinsic.mem.end(move heap);
            match intrinsic.text.copy_heap(&heap, "") {
                Result.Ok(owner) => {
                    defer intrinsic.text.release(move owner);
                    const bytes = intrinsic.text.bytes(intrinsic.text.view(&owner));
                    unsafe {
                        if intrinsic.mem.raw_is_null(intrinsic.mem.raw_slice(bytes)) { return 11; }
                    }
                    return 42;
                }
                Result.Err(_) => return 12,
            }
        }
    "#, true);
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

#[test]
fn c_string_into_writes_only_the_terminated_prefix() {
    let ws = Workspace::new("zeo-c-string-into");
    ws.run(
        r#"
const CAPACITY: usize = 4;

fn error_code(error: TextError) -> i32 {
    match error {
        TextError.InvalidUtf8 => return 1,
        TextError.EmbeddedZero => return 2,
        TextError.OutOfMemory => return 3,
    }
}

fn expect_error(result: Result<Slice, TextError>, expected: TextError) -> bool {
    match result {
        Result.Ok(_) => return false,
        Result.Err(error) => return error_code(error) == error_code(expected),
    }
}

fn exercise() -> Result<i32, TextError> {
    var storage: [u8; CAPACITY] = [b'x'; CAPACITY];
    {
        const bytes = try intrinsic.text.c_string_into(&mut storage, "");
        if intrinsic.mem.len(bytes) != 1 || bytes[0] != 0 { return Result.Ok(1); }
    }
    if storage[1] != b'x' { return Result.Ok(2); }
    {
        const bytes = try intrinsic.text.c_string_into(&mut storage, "abc");
        if intrinsic.mem.len(bytes) != CAPACITY || bytes[0] != b'a' || bytes[3] != 0 {
            return Result.Ok(3);
        }
        if storage[2] != b'c' { return Result.Ok(4); }
    }
    if !expect_error(intrinsic.text.c_string_into(&mut storage, "abcd"), TextError.OutOfMemory) {
        return Result.Ok(5);
    }
    if !expect_error(intrinsic.text.c_string_into(&mut storage, "z\0"), TextError.EmbeddedZero) {
        return Result.Ok(6);
    }
    if storage[0] != b'a' || storage[1] != b'b' || storage[2] != b'c' || storage[3] != 0 {
        return Result.Ok(7);
    }
    {
        var allocator = intrinsic.mem.fixed(&mut storage);
        defer intrinsic.mem.end(move allocator);
        var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, CAPACITY, 0);
        defer intrinsic.mem.release(move buffer);
        var view = intrinsic.mem.slice_mut(&mut buffer);
        const bytes = try intrinsic.text.c_string_into(&mut view, "\u{E9}");
        if intrinsic.mem.len(bytes) != 3 || bytes[0] != 0xC3 || bytes[1] != 0xA9 || bytes[2] != 0 {
            return Result.Ok(8);
        }
    }
    var zero: [u8; 0] = [0; 0];
    if !expect_error(intrinsic.text.c_string_into(&mut zero, ""), TextError.OutOfMemory) {
        return Result.Ok(9);
    }
    if !expect_error(intrinsic.text.c_string_into(&mut zero, "\0"), TextError.EmbeddedZero) {
        return Result.Ok(10);
    }
    return Result.Ok(42);
}

fn main() -> i32 {
    match exercise() { Result.Ok(code) => return code, Result.Err(_) => return 11, }
}
"#,
        false,
    );
    let stack_only = r#"
fn call(value: Text) -> i32 {
    var buffer: [u8; 4] = [0; 4];
    match intrinsic.text.c_string_into(&mut buffer, value) {
        Result.Ok(bytes) => {
            if intrinsic.mem.slices_equal(bytes, b"abc\0") { return 42; }
            return 1;
        }
        Result.Err(_) => return 2,
    }
}
"#;
    let c = ws.compile(
        &format!("{stack_only}\nfn main() -> i32 {{ return call(\"abc\"); }}"),
        false,
        true,
    );
    assert!(c.status.success(), "{}", String::from_utf8_lossy(&c.stderr));
    let generated = std::fs::read_to_string(ws.join("out.c")).unwrap();
    assert!(!generated.contains("zeo_text_copy_small("));
    assert!(!generated.contains("zeo_heap_allocate("));
    assert!(!generated.contains("zeo_release("));
    if common::wasi::installed_tools().is_some() {
        ws.write_file(
            "app/main.zeo",
            &format!("{stack_only}\nexport C fn run() -> i32 {{ return call(\"abc\"); }}"),
        );
        assert_freestanding_text_result(&ws, "run");
    }
}

#[test]
fn c_string_into_rejects_invalid_destinations_and_aliases() {
    let ws = Workspace::new("zeo-c-string-into-invalid");
    for (body, message) in [
        (
            "_ = intrinsic.text.c_string_into(&buf, \"\");",
            "requires &mut [u8; N] or &mut SliceMut",
        ),
        (
            "_ = intrinsic.text.c_string_into(buf, \"\");",
            "requires &mut [u8; N] or &mut SliceMut",
        ),
        (
            "var words: [u16; 1] = [0; 1]; _ = intrinsic.text.c_string_into(&mut words, \"\");",
            "requires &mut [u8; N] or &mut SliceMut",
        ),
        (
            "const slice = b\"x\"; _ = intrinsic.text.c_string_into(&slice, \"\");",
            "requires &mut [u8; N] or &mut SliceMut",
        ),
        (
            "const bytes = try intrinsic.text.c_string_into(&mut buf, \"\"); buf[0] = b'x'; _ = bytes[0];",
            "live borrow",
        ),
        (
            "const text = try intrinsic.text.validate(&buf); _ = try intrinsic.text.c_string_into(&mut buf, text);",
            "live borrow",
        ),
        (
            "var allocator = intrinsic.mem.fixed(&mut buf); defer intrinsic.mem.end(move allocator); var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 4, 0); defer intrinsic.mem.release(move buffer); var view = intrinsic.mem.slice_mut(&mut buffer); const bytes = try intrinsic.text.c_string_into(&mut view, \"\"); view[0] = b'x'; _ = bytes[0];",
            "live borrow",
        ),
    ] {
        let output = ws.compile(
            &format!(
                "fn exercise() -> Result<void, TextError> {{ var buf: [u8; 4] = [0; 4]; {body} return Result.Ok(); }} fn main() -> i32 {{ return 0; }}"
            ),
            false,
            true,
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{body}");
        assert!(stderr.contains(message), "{body}: {stderr}");
    }
}

#[test]
fn small_c_string_moves_inline_bytes_and_releases_spills_across_units() {
    let ws = Workspace::new("zeo-small-c-string");
    ws.write_file(
        "app/factory/factory.zeo",
        r#"
const INLINE_CAPACITY: usize = 4;

pub fn exact<'a>(heap: &'a HeapAllocator, value: Text) -> Result<SmallCString<'a, INLINE_CAPACITY>, TextError> {
    return intrinsic.text.c_string_small(heap, value);
}

pub fn generic<'a, const N: usize>(heap: &'a HeapAllocator, value: Text) -> Result<SmallCString<'a, N>, TextError> {
    return intrinsic.text.c_string_small((N + 0), heap, value);
}

pub fn doubled<const N: usize>(heap: &HeapAllocator, value: Text) -> Result<bool, TextError> {
    const owner = try intrinsic.text.c_string_small(comptime if N > 0 { N * 2 } else { 1 }, heap, value);
    defer intrinsic.text.release(move owner);
    return Result.Ok(intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&owner), b"abcdefg\0"));
}
"#,
    );
    ws.write_file(
        "app/dispose/dispose.zeo",
        r"
pub fn release(owner: SmallCString<4>) -> void {
    intrinsic.text.release(move owner);
}
",
    );
    let body = r#"
use factory;
use dispose;
const INLINE_CAPACITY: usize = 4;
const LONG_LENGTH: usize = 4097;
const LONG_TEXT: Text = "@LONG@";

fn exercise() -> Result<i32, TextError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    const EMPTY_CAPACITY: usize = 1;
    const empty_result: Result<SmallCString<EMPTY_CAPACITY>, TextError> = intrinsic.text.c_string_small(1, &heap, "");
    const empty = try move empty_result;
    defer intrinsic.text.release(move empty);
    const exact = try factory.exact(&heap, "abc");
    defer dispose.release(move exact);
    const spilled = try factory.generic::<comptime 4>(&heap, "abcd");
    defer dispose.release(move spilled);
    const long = try intrinsic.text.c_string_small(INLINE_CAPACITY, &heap, LONG_TEXT);
    defer dispose.release(move long);

    const empty_bytes = intrinsic.text.c_bytes(&empty);
    if intrinsic.mem.len(empty_bytes) != 1 || empty_bytes[0] != 0 { return Result.Ok(1); }
    const exact_bytes = intrinsic.text.c_bytes(&exact);
    if intrinsic.mem.len(exact_bytes) != INLINE_CAPACITY || exact_bytes[0] != b'a' || exact_bytes[2] != b'c' || exact_bytes[3] != 0 {
        return Result.Ok(2);
    }
    // SAFETY: exact owns the terminated bytes and stays in place through these reads.
    unsafe {
        const ptr = intrinsic.text.c_ptr(&exact);
        if intrinsic.mem.raw_read(ptr, 0) != b'a' || intrinsic.mem.raw_read(ptr, 3) != 0 {
            return Result.Ok(3);
        }
    }
    const spilled_bytes = intrinsic.text.c_bytes(&spilled);
    if intrinsic.mem.len(spilled_bytes) != INLINE_CAPACITY + 1 || spilled_bytes[3] != b'd' || spilled_bytes[4] != 0 {
        return Result.Ok(4);
    }
    const long_bytes = intrinsic.text.c_bytes(&long);
    if intrinsic.mem.len(long_bytes) != LONG_LENGTH + 1 || long_bytes[LONG_LENGTH] != 0 {
        return Result.Ok(5);
    }
    for i in 0..LONG_LENGTH {
        if long_bytes[i] != b'x' { return Result.Ok(6); }
    }
    match intrinsic.text.c_string_small(1, &heap, "a\0b") {
        Result.Ok(unexpected) => {
            intrinsic.text.release(move unexpected);
            return Result.Ok(7);
        }
        Result.Err(error) => {
            match error {
                TextError.EmbeddedZero => {}
                TextError.InvalidUtf8 => return Result.Ok(8),
                TextError.OutOfMemory => return Result.Ok(8),
            }
        }
    }
    if !(try factory.doubled::<comptime 4>(&heap, "abcdefg")) { return Result.Ok(11); }
    @LEGACY@
    return Result.Ok(42);
}
"#.replace("@LONG@", &"x".repeat(4097));
    let native = body.replace(
        "@LEGACY@",
        r#"
    const legacy = try intrinsic.text.c_string_heap(&heap, "legacy");
    defer intrinsic.text.release(move legacy);
    const legacy_bytes = intrinsic.text.c_bytes(&legacy);
    if legacy_bytes[0] != b'l' { return Result.Ok(9); }
"#,
    );
    let entry = "fn entry() -> i32 { match exercise() { Result.Ok(code) => return code, Result.Err(_) => return 10, } }";
    ws.write_file(
        "app/main.zeo",
        &format!("{native}\n{entry}\nfn main() -> i32 {{ return entry(); }}"),
    );
    let result = ws.build_program(&ws.join("app"));
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(ws.run_exe().code(), Some(42));

    if common::wasi::installed_tools().is_some() {
        let wasm = body.replace("@LEGACY@", "");
        ws.write_file(
            "app/main.zeo",
            &format!("{wasm}\n{entry}\nexport C fn run() -> i32 {{ return entry(); }}"),
        );
        assert_freestanding_text_result(&ws, "run");
    }
}

#[test]
fn small_c_string_requires_valid_capacity_and_linear_ownership() {
    let ws = Workspace::new("zeo-small-c-string-invalid");
    for (declaration, body, message) in [
        (
            "fn dispose(s: SmallCString) -> void {}",
            "",
            "requires a usize capacity",
        ),
        (
            "fn dispose<'a>(s: SmallCString<'a>) -> void {}",
            "",
            "optional lifetime and one usize capacity",
        ),
        (
            "fn dispose(s: SmallCString<0>) -> void {}",
            "",
            "capacity must be at least 1",
        ),
        (
            "fn dispose(s: SmallCString<1, 2>) -> void {}",
            "",
            "optional lifetime and one usize capacity",
        ),
        (
            "",
            "const owner = try intrinsic.text.c_string_small(0, &heap, \"\"); intrinsic.text.release(move owner);",
            "capacity must be at least 1",
        ),
        (
            "",
            "const owner = try intrinsic.text.c_string_small(&heap, \"\"); intrinsic.text.release(move owner);",
            "requires a capacity argument",
        ),
        (
            "",
            "var cap: usize = 1; const owner = try intrinsic.text.c_string_small(cap, &heap, \"\"); intrinsic.text.release(move owner);",
            "compile-time usize",
        ),
        (
            "",
            "const owner = try intrinsic.text.c_string_small(1, &heap, \"\");",
            "unreleased resource owner 'owner'",
        ),
        (
            "",
            "const owner = try intrinsic.text.c_string_small(1, &heap, \"\"); const bytes = intrinsic.text.c_bytes(&owner); intrinsic.text.release(move owner); _ = bytes[0];",
            "live borrow",
        ),
        (
            "",
            "const owner = try intrinsic.text.c_string_small(1, &heap, \"\"); intrinsic.mem.end(move heap); intrinsic.text.release(move owner);",
            "live borrow",
        ),
        (
            "",
            "var owner = try intrinsic.text.c_string_small(1, &heap, \"\"); _ = intrinsic.text.c_ptr(&mut owner); intrinsic.text.release(move owner);",
            "expected &CString or &SmallCString<N>",
        ),
        (
            "",
            "var owner = try intrinsic.text.c_string_small(1, &heap, \"\"); _ = intrinsic.text.c_bytes(&mut owner); intrinsic.text.release(move owner);",
            "expected &CString or &SmallCString<N>",
        ),
    ] {
        let cleanup = if body.contains("intrinsic.mem.end(move heap)") {
            "errdefer intrinsic.mem.end(move heap);"
        } else {
            "defer intrinsic.mem.end(move heap);"
        };
        let output = ws.compile(
            &format!(
                "{declaration}\nfn exercise() -> Result<void, TextError> {{ var heap = intrinsic.mem.heap(); {cleanup} {body} return Result.Ok(); }} fn main() -> i32 {{ return 0; }}"
            ),
            false,
            true,
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{declaration} {body}");
        assert!(stderr.contains(message), "{declaration} {body}: {stderr}");
    }
}

#[test]
fn small_c_string_rejects_non_usize_capacity_types_and_runtime_expressions() {
    let ws = Workspace::new("zeo-small-c-string-capacity-types");
    for (source, message) in [
        (
            r#"const N: i32 = 4;
fn make<'a>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, N>, TextError> {
    return intrinsic.text.c_string_small(heap, "a");
}"#,
            "SmallCString capacity must have type usize",
        ),
        (
            r#"fn check(heap: &HeapAllocator) -> Result<void, TextError> {
    const N: i32 = 4;
    const result: Result<SmallCString<N>, TextError> = intrinsic.text.c_string_small(heap, "a");
    const owner = try move result;
    intrinsic.text.release(move owner);
    return Result.Ok();
}"#,
            "SmallCString capacity must have type usize",
        ),
        (
            r#"fn make<'a, const N: u8>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, N>, TextError> {
    return intrinsic.text.c_string_small(heap, "a");
}"#,
            "SmallCString capacity must have type usize",
        ),
        (
            r#"const N: i32 = 4;
fn make<'a>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, 4>, TextError> {
    return intrinsic.text.c_string_small(N, heap, "a");
}"#,
            "expected usize, found i32",
        ),
        (
            r#"fn make<'a>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, 4>, TextError> {
    const N: i32 = 4;
    return intrinsic.text.c_string_small(N, heap, "a");
}"#,
            "expected usize, found i32",
        ),
        (
            r#"fn make<'a, const N: u8>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, 4>, TextError> {
    return intrinsic.text.c_string_small(N, heap, "a");
}"#,
            "expected usize, found u8",
        ),
        (
            r#"fn make<'a, const M: i32>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, 4>, TextError> {
    return intrinsic.text.c_string_small(M + 0, heap, "a");
}"#,
            "expected usize, found i32",
        ),
        (
            r#"fn make<'a>(heap: &'a HeapAllocator, runtime_n: usize) -> Result<SmallCString<'a, 4>, TextError> {
    return intrinsic.text.c_string_small(runtime_n + 0, heap, "a");
}"#,
            "text.c_string_small capacity must be a compile-time usize",
        ),
    ] {
        let output = ws.compile(
            &format!("{source}\nfn main() -> i32 {{ return 0; }}"),
            false,
            true,
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{source}");
        assert!(stderr.contains(message), "{source}\n{stderr}");
    }
}

#[test]
fn small_c_string_evaluates_const_generic_capacities_after_specialization() {
    let ws = Workspace::new("zeo-small-c-string-generic-expressions");
    ws.run(
        r#"
interface Convert {
    fn verify(heap: &HeapAllocator) -> Result<bool, TextError>;
}

struct Capacity<const N: usize> { marker: bool }

impl<const N: usize> Convert for Capacity<N> {
    fn verify(heap: &HeapAllocator) -> Result<bool, TextError> {
        const inline_owner = try intrinsic.text.c_string_small(N - 1, heap, "ab");
        defer intrinsic.text.release(move inline_owner);
        const spilled = try intrinsic.text.c_string_small(N - 2, heap, "ab");
        defer intrinsic.text.release(move spilled);
        const divided = try intrinsic.text.c_string_small(N / 2, heap, "a");
        defer intrinsic.text.release(move divided);
        return Result.Ok(
            intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&inline_owner), b"ab\0")
            && intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&spilled), b"ab\0")
            && intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&divided), b"a\0")
        );
    }
}

fn verify_impl<T: Convert>(heap: &HeapAllocator) -> Result<bool, TextError> {
    return T.verify(heap);
}

fn verify_function<const N: usize>(heap: &HeapAllocator) -> Result<bool, TextError> {
    const INLINE: usize = N - 1;
    const result: Result<SmallCString<INLINE>, TextError> = intrinsic.text.c_string_small(INLINE, heap, "ab");
    const inline_owner = try move result;
    defer intrinsic.text.release(move inline_owner);
    const spilled = try intrinsic.text.c_string_small(comptime if N > 2 { N - 2 } else { 1 }, heap, "ab");
    defer intrinsic.text.release(move spilled);
    const divided = try intrinsic.text.c_string_small(N / 2, heap, "a");
    defer intrinsic.text.release(move divided);
    return Result.Ok(
        intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&inline_owner), b"ab\0")
        && intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&spilled), b"ab\0")
        && intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&divided), b"a\0")
    );
}

fn exercise() -> Result<i32, TextError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    if !(try verify_function::<comptime 4>(&heap)) { return Result.Ok(1); }
    if !(try verify_impl::<Capacity<4>>(&heap)) { return Result.Ok(2); }
    return Result.Ok(42);
}

fn main() -> i32 {
    match exercise() { Result.Ok(code) => return code, Result.Err(_) => return 3, }
}
"#,
        true,
    );
}

#[test]
fn small_c_string_rejects_invalid_generic_capacities() {
    let ws = Workspace::new("zeo-small-c-string-invalid-generic-expressions");
    for (capacity, specialize, message) in [
        ("N - 1", true, "capacity must be at least 1"),
        ("N - 2", true, "capacity must be a compile-time usize"),
        ("N - N", false, "capacity must be at least 1"),
        ("N * 0", false, "capacity must be at least 1"),
        ("N / 0", false, "capacity must be a compile-time usize"),
        (
            "N + runtime_x",
            false,
            "capacity must be a compile-time usize",
        ),
    ] {
        let main = if specialize {
            r"
fn main() -> i32 {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    match convert::<comptime 1>(&heap, 0) {
        Result.Ok => return 42,
        Result.Err(_) => return 1,
    }
}
"
        } else {
            "fn main() -> i32 { return 42; }"
        };
        let source = format!(
            r#"
fn convert<const N: usize>(heap: &HeapAllocator, runtime_x: usize) -> Result<void, TextError> {{
    const owner = try intrinsic.text.c_string_small({capacity}, heap, "a");
    intrinsic.text.release(move owner);
    return Result.Ok();
}}
{main}
"#
        );
        let result = ws.compile(&source, false, true);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && stderr.contains(message),
            "{capacity}: {stderr}"
        );
    }
}

#[test]
fn small_c_string_evaluates_associated_constants_in_types_and_calls() {
    let ws = Workspace::new("zeo-small-c-string-associated-constants");
    ws.run(
        r#"
interface Capacity {
    const N: usize = 8;
    fn make<'a>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, Self.N>, TextError> {
        return intrinsic.text.c_string_small(Self.N, heap, "abc");
    }
}
impl Capacity for i32 { const N: usize = 4; }
impl Capacity for i64 {
    const N: usize = 5;
    fn make<'a>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, Self.N>, TextError> {
        return intrinsic.text.c_string_small(heap, "abc");
    }
}

fn explicit<'a, T: Capacity>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, T.N>, TextError> {
    return intrinsic.text.c_string_small(T.N, heap, "abc");
}

fn inferred<'a, T: Capacity>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, T.N>, TextError> {
    return intrinsic.text.c_string_small(heap, "abc");
}

fn verify<T: Capacity>(heap: &HeapAllocator) -> Result<bool, TextError> {
    const CAP: usize = T.N;
    const result: Result<SmallCString<CAP>, TextError> = intrinsic.text.c_string_small(CAP, heap, "abc");
    const local = try move result;
    defer intrinsic.text.release(move local);
    const spilled = try intrinsic.text.c_string_small(T.N - 1, heap, "abc");
    defer intrinsic.text.release(move spilled);
    const conditional = try intrinsic.text.c_string_small(comptime if T.N > 2 { T.N - 2 } else { 1 }, heap, "abc");
    defer intrinsic.text.release(move conditional);
    const TRIMMED: usize = T.N - 1;
    const via_alias = try intrinsic.text.c_string_small(comptime if TRIMMED > 2 { TRIMMED - 2 } else { 1 }, heap, "abc");
    defer intrinsic.text.release(move via_alias);
    const from_method = try T.make(heap);
    defer intrinsic.text.release(move from_method);
    return Result.Ok(
        intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&local), b"abc\0")
        && intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&spilled), b"abc\0")
        && intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&conditional), b"abc\0")
        && intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&from_method), b"abc\0")
    );
}

fn exercise() -> Result<i32, TextError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    const a: SmallCString<4> = try explicit::<i32>(&heap);
    defer intrinsic.text.release(move a);
    const b: SmallCString<4> = try inferred::<i32>(&heap);
    defer intrinsic.text.release(move b);
    if !intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&a), b"abc\0") { return Result.Ok(1); }
    if !intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&b), b"abc\0") { return Result.Ok(2); }
    if !(try verify::<i32>(&heap)) { return Result.Ok(3); }
    if !(try verify::<i64>(&heap)) { return Result.Ok(5); }
    return Result.Ok(42);
}

fn main() -> i32 {
    match exercise() { Result.Ok(code) => return code, Result.Err(_) => return 4, }
}
"#,
        true,
    );
}

#[test]
fn small_c_string_rejects_invalid_associated_capacities() {
    let ws = Workspace::new("zeo-small-c-string-invalid-associated-constants");
    for (interface, implementation, annotation, capacity, specialize, message) in [
        (
            "const BAD: i32 = 4;",
            "",
            "",
            "T.BAD",
            false,
            "expected usize, found i32",
        ),
        (
            "const BAD: i32 = 4;",
            "",
            ": Result<SmallCString<T.BAD>, TextError>",
            "",
            false,
            "SmallCString capacity must have type usize",
        ),
        (
            "const N: usize = 4;",
            "const N: usize = 0;",
            "",
            "T.N",
            true,
            "capacity must be at least 1",
        ),
        (
            "const N: usize = 4;",
            "",
            "",
            "T.N - T.N",
            false,
            "capacity must be at least 1",
        ),
        (
            "fn size() -> usize { return 4; }",
            "",
            "",
            "T.size()",
            false,
            "capacity must be a compile-time usize",
        ),
    ] {
        let argument = if capacity.is_empty() {
            String::new()
        } else {
            format!("{capacity}, ")
        };
        let main = if specialize {
            r"
fn main() -> i32 {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    match convert::<i32>(&heap) {
        Result.Ok => return 42,
        Result.Err(_) => return 1,
    }
}
"
        } else {
            "fn main() -> i32 { return 42; }"
        };
        let source = format!(
            r#"
interface Capacity {{ {interface} }}
impl Capacity for i32 {{ {implementation} }}
fn convert<T: Capacity>(heap: &HeapAllocator) -> Result<void, TextError> {{
    const result{annotation} = intrinsic.text.c_string_small({argument}heap, "a");
    const owner = try move result;
    intrinsic.text.release(move owner);
    return Result.Ok();
}}
{main}
"#
        );
        let result = ws.compile(&source, false, true);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && stderr.contains(message),
            "{capacity}{annotation}: {stderr}"
        );
    }
}

#[test]
fn small_c_string_comptime_conditionals_accept_const_generic_aliases() {
    let ws = Workspace::new("zeo-small-c-string-conditional-aliases");
    ws.run(
        r#"
fn verify<const N: usize>(heap: &HeapAllocator, expected_capacity: usize) -> Result<bool, TextError> {
    const CAP: usize = N - 1;
    const FLAG: bool = CAP > 2;
    const SELECTED: usize = comptime if FLAG { CAP - 2 } else { 1 };
    const result: Result<SmallCString<SELECTED>, TextError> =
        intrinsic.text.c_string_small(comptime if CAP > 2 { CAP - 2 } else { 1 }, heap, "a");
    const direct = try move result;
    defer intrinsic.text.release(move direct);

    const FROM_IF: usize = comptime if N > 2 { N - 2 } else { 1 };
    const aliased = try intrinsic.text.c_string_small(FROM_IF, heap, "a");
    defer intrinsic.text.release(move aliased);

    comptime if FLAG {
        if SELECTED != expected_capacity { return Result.Ok(false); }
    } else {
        if SELECTED != 1 || SELECTED != expected_capacity { return Result.Ok(false); }
    }
    return Result.Ok(
        intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&direct), b"a\0")
        && intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&aliased), b"a\0")
    );
}

fn exercise() -> Result<i32, TextError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    if !(try verify::<comptime 4>(&heap, 1)) { return Result.Ok(1); }
    if !(try verify::<comptime 6>(&heap, 3)) { return Result.Ok(2); }
    if !(try verify::<comptime 3>(&heap, 1)) { return Result.Ok(4); }
    return Result.Ok(42);
}

fn main() -> i32 {
    match exercise() { Result.Ok(code) => return code, Result.Err(_) => return 3, }
}
"#,
        true,
    );
}

#[test]
fn small_c_string_rejects_runtime_conditionals_in_uncalled_generics() {
    let ws = Workspace::new("zeo-small-c-string-runtime-conditionals");
    for (setup, capacity, message) in [
        (
            "",
            "if N > 2 { N - 2 } else { 1 }",
            "capacity must be a compile-time usize",
        ),
        (
            "const CAP: usize = if N > 2 { N - 2 } else { 1 };",
            "CAP",
            "capacity must be a compile-time usize",
        ),
        (
            "",
            "comptime if N > 2 { if N > 3 { N - 2 } else { 1 } } else { 1 }",
            "capacity must be a compile-time usize",
        ),
        (
            "var cap: usize = N - 1;",
            "comptime if cap > 2 { 2 } else { 1 }",
            "comptime if requires a compile-time boolean condition",
        ),
    ] {
        let body = format!(
            r#"{{
    {setup}
    const owner = try intrinsic.text.c_string_small({capacity}, heap, "a");
    intrinsic.text.release(move owner);
    return Result.Ok();
}}"#
        );
        let function = format!(
            "fn convert<const N: usize>(heap: &HeapAllocator) -> Result<void, TextError> {body}"
        );
        let implementation = format!(
            r"
interface Convert {{ fn convert(heap: &HeapAllocator) -> Result<void, TextError>; }}
struct Capacity<const N: usize> {{ marker: bool }}
impl<const N: usize> Convert for Capacity<N> {{
    fn convert(heap: &HeapAllocator) -> Result<void, TextError> {body}
}}
"
        );
        for definition in [function, implementation] {
            let source = format!("{definition}\nfn main() -> i32 {{ return 42; }}");
            let output = ws.compile(&source, false, true);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                !output.status.success() && stderr.contains(message),
                "{source}\n{stderr}"
            );
        }
    }
}

#[test]
fn small_c_string_comptime_conditions_resolve_lexical_constants() {
    let ws = Workspace::new("zeo-small-c-string-comptime-shadow");
    ws.run(
        r#"
const CAP: usize = 0;
const N: usize = 0;

fn expression<const N: usize>() -> i32 {
    const CAP: usize = N - 1;
    return comptime if CAP > 2 { 42 } else { 1 };
}

fn statement<const N: usize>() -> i32 {
    const CAP: usize = N - 1;
    comptime if CAP > 2 { return 42; } else { return 1; }
}

fn parameter<const N: usize>() -> i32 {
    return comptime if N > 2 { 42 } else { 1 };
}

fn plain() -> i32 {
    const CAP: usize = 5;
    { var CAP: usize = 1; _ = CAP; }
    comptime if CAP > 2 { return 42; } else { return 1; }
}

fn plain_expression() -> i32 {
    return comptime if true {
        const CAP: usize = 5;
        comptime if CAP > 2 { 42 } else { 1 }
    } else { 1 };
}

fn convert<const N: usize>(heap: &HeapAllocator) -> Result<bool, TextError> {
    const CAP: usize = N - 1;
    const owner = try intrinsic.text.c_string_small(comptime if CAP > 2 { CAP - 2 } else { 1 }, heap, "ab");
    defer intrinsic.text.release(move owner);
    return Result.Ok(intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&owner), b"ab\0"));
}

fn exercise() -> Result<i32, TextError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    if expression::<comptime 6>() != 42 { return Result.Ok(1); }
    if statement::<comptime 6>() != 42 { return Result.Ok(2); }
    if parameter::<comptime 6>() != 42 { return Result.Ok(3); }
    if plain() != 42 || plain_expression() != 42 { return Result.Ok(4); }
    if !(try convert::<comptime 6>(&heap)) { return Result.Ok(5); }
    return Result.Ok(42);
}

fn main() -> i32 {
    match exercise() { Result.Ok(code) => return code, Result.Err(_) => return 6, }
}
"#,
        true,
    );
}

#[test]
fn comptime_conditions_reject_mutable_locals_shadowing_module_constants() {
    let ws = Workspace::new("zeo-text-comptime-mutable-shadow");
    for source in [
        "fn choose<const N: usize>() -> i32 { var cap: usize = N - 1; return comptime if cap > 2 { 42 } else { 1 }; }",
        "fn choose() -> i32 { var cap: usize = 5; comptime if cap > 2 { return 42; } else { return 1; } }",
        "fn choose(cap: usize) -> i32 { return comptime if cap > 2 { 42 } else { 1 }; }",
    ] {
        let output = ws.compile(
            &format!("const cap: usize = 0; {source} fn main() -> i32 {{ return 0; }}"),
            false,
            true,
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success()
                && stderr.contains("comptime if requires a compile-time boolean condition"),
            "{stderr}"
        );
    }
}

#[test]
fn comptime_local_aliases_only_specialize_the_selected_branch() {
    let ws = Workspace::new("zeo-text-comptime-local-branch");
    let source = r"
interface Capacity { const N: usize; }
impl Capacity for i32 { const N: usize = 6; }

fn literal_expression<const N: usize>() -> i32 {
    const FLAG: bool = true;
    return comptime if FLAG { 42 } else { missing::<i32>() };
}

fn literal_statement<const N: usize>() -> i32 {
    const FLAG: bool = true;
    comptime if FLAG { return 42; } else { return missing::<i32>(); }
}

fn parameter_alias<const N: usize>() -> i32 {
    const CAP: usize = N - 1;
    return comptime if CAP > 2 { 42 } else { missing::<i32>() };
}

fn associated_alias<T: Capacity>() -> i32 {
    const CAP: usize = T.N - 1;
    comptime if CAP > 2 { return 42; } else { return missing::<i32>(); }
}

fn main() -> i32 {
    if literal_expression::<comptime 6>() != 42 { return 1; }
    if literal_statement::<comptime 6>() != 42 { return 2; }
    if parameter_alias::<comptime @N@>() != 42 { return 3; }
    return associated_alias::<i32>();
}
";
    ws.run(&source.replace("@N@", "6"), true);
    let output = ws.compile(&source.replace("@N@", "2"), false, true);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success()
            && stderr.contains("generic call requires one visible generic function"),
        "{stderr}"
    );
}

#[test]
fn comptime_conditions_reject_intermediate_integer_overflow_and_underflow() {
    let ws = Workspace::new("zeo-text-comptime-intermediate-widths");
    for (locals, condition) in [
        (
            "const MAX: u8 = 255; const CAP: u8 = (MAX + 1) / 2;",
            "CAP == 128",
        ),
        (
            "const ZERO: u8 = 0; const CAP: u8 = (ZERO - 1) + 1;",
            "CAP == 0",
        ),
        ("const CAP: u8 = (255 + 1) / 2;", "CAP == 128"),
    ] {
        for (generics, arguments) in [("", ""), ("<const N: usize>", "::<comptime 1>")] {
            let source = format!(
                "fn choose{generics}() -> bool {{ {locals} return comptime if {condition} {{ true }} else {{ false }}; }} fn main() -> i32 {{ if choose{arguments}() {{ return 42; }} return 1; }}"
            );
            let output = ws.compile(&source, false, true);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                !output.status.success()
                    && stderr.contains("comptime if requires a compile-time boolean condition"),
                "{source}\n{stderr}"
            );
        }
    }
}

#[test]
fn comptime_branches_defer_generic_bound_errors_and_nonscalar_results() {
    let ws = Workspace::new("zeo-text-comptime-deferred-types");
    let source = r#"
interface Limit { fn limit() -> i32; }

fn constrained<T: Limit>() -> i32 {
    return 0;
}

fn choose<const N: usize>() -> i32 {
    const CAP: usize = N - 1;
    return comptime if CAP > 2 { 42 } else { constrained::<i32>() };
}

struct Pair { x: i32 }

fn explicit<const N: usize>() -> Pair {
    const CAP: usize = N - 1;
    return comptime if CAP > 2 { Pair { x: 42 } } else { missing::<i32>() };
}

fn inferred<const N: usize>() -> Pair {
    const CAP: usize = N - 1;
    const value = comptime if CAP <= 2 { missing::<i32>() } else { Pair { x: 42 } };
    return value;
}

fn borrowed<'a, const N: usize>(bytes: Slice<'a>) -> Slice<'a> {
    const CAP: usize = N - 1;
    return comptime if CAP > 2 { bytes } else { missing::<i32>() };
}

fn main() -> i32 {
    if choose::<comptime @N@>() != 42 { return 1; }
    const left = explicit::<comptime 6>();
    const right = inferred::<comptime 6>();
    if left.x != 42 || right.x != 42 { return 2; }
    const view = borrowed::<comptime 6>(b"a");
    if view[0] != b'a' { return 3; }
    return 42;
}
"#;
    ws.run(&source.replace("@N@", "6"), true);
    let output = ws.compile(&source.replace("@N@", "2"), false, true);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success()
            && stderr.contains("type does not implement required interface 'Limit'"),
        "{stderr}"
    );
}

#[test]
fn comptime_liveness_uses_preceding_constant_values() {
    let ws = Workspace::new("zeo-text-comptime-prefix-liveness");
    let statement = r"
const FLAG: bool = @FLAG@;
fn main() -> i32 {
    var x: i32 = 0;
    const r = &x;
    x = 1;
    const FLAG: bool = !FLAG;
    comptime if FLAG { return *r; } else { return 42; }
}
";
    ws.run(&statement.replace("@FLAG@", "true"), true);
    let output = ws.compile(&statement.replace("@FLAG@", "false"), false, true);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && stderr.contains("access conflicts with a live borrow"),
        "{stderr}"
    );

    ws.run(
        r"
const FLAG: bool = true;
fn main() -> i32 {
    var x: i32 = 0;
    const r = &x;
    x = 1;
    return if x == 1 {
        const FLAG: bool = false;
        comptime if FLAG { *r } else { 42 }
    } else { 1 };
}
",
        true,
    );
}

#[test]
fn comptime_integer_shifts_and_bitwise_operations_match_across_specialization() {
    let ws = Workspace::new("zeo-text-comptime-shift-widths");
    for (parameters, arguments) in [("", ""), ("<const N: usize>", "::<comptime 6>")] {
        let run = |body| {
            format!(
                "fn pick{parameters}() -> i32 {{ {body} }} fn main() -> i32 {{ return pick{arguments}(); }}"
            )
        };
        ws.run(&run(r"
            const S: u8 = 2;
            const CAP: u8 = 1 << 2;
            const SMALL: u8 = CAP >> 1;
            const MASKED: u8 = CAP & 6;
            const JOINED: u8 = MASKED | SMALL;
            const RESULT: u8 = JOINED ^ 2;
            return comptime if (1 << S) == 4 && CAP == 4 && SMALL == 2 && RESULT == 4 { 42 } else { 1 };
        "), true);
        for (body, message) in [
            (
                "return comptime if (1 << ((2147483647 + 1) - 2147483647)) == 2 { 42 } else { 1 };",
                "comptime if requires a compile-time boolean condition",
            ),
            (
                "const BAD: u8 = 1 << 8; return comptime if BAD == 0 { 42 } else { 1 };",
                "comptime if requires a compile-time boolean condition",
            ),
            (
                "const BAD: u8 = 2 << 7; return comptime if BAD == 0 { 42 } else { 1 };",
                "comptime if requires a compile-time boolean condition",
            ),
            (
                "const ZERO: u8 = 0; const BAD: u8 = -ZERO; return comptime if BAD == 0 { 42 } else { 1 };",
                "comptime if requires a compile-time boolean condition",
            ),
        ] {
            let source = run(body);
            let result = ws.compile(&source, false, true);
            let stderr = String::from_utf8_lossy(&result.stderr);
            assert!(
                !result.status.success() && stderr.contains(message),
                "{source}\n{stderr}"
            );
        }
    }
}

#[test]
fn comptime_abstract_validation_skips_whole_deferred_branches() {
    let ws = Workspace::new("zeo-text-comptime-deferred-blocks");
    let source = r"
struct Pair { x: i32 }

fn local<const N: usize>() -> i32 {
    const CAP: usize = N - 1;
    const p = comptime if CAP <= 2 {
        const t = missing::<i32>();
        t
    } else { Pair { x: 42 } };
    return p.x;
}

fn nested<const N: usize>() -> i32 {
    const CAP: usize = N - 1;
    const p = comptime if CAP <= 2 {
        comptime if CAP <= 1 { missing::<i32>() } else { missing::<i32>() }
    } else { Pair { x: 42 } };
    return p.x;
}

fn statement<const N: usize>() -> i32 {
    const CAP: usize = N - 1;
    var out: Pair;
    comptime if CAP <= 2 {
        const t = missing::<i32>();
        out = t;
    } else { out = Pair { x: 42 }; }
    return out.x;
}

fn main() -> i32 {
    if local::<comptime @LOCAL@>() != 42 { return 1; }
    if nested::<comptime @NESTED@>() != 42 { return 2; }
    return statement::<comptime @STATEMENT@>();
}
";
    let specialize = |local, nested, statement| {
        source
            .replace("@LOCAL@", local)
            .replace("@NESTED@", nested)
            .replace("@STATEMENT@", statement)
    };
    ws.run(&specialize("6", "6", "6"), true);
    for source in [
        specialize("2", "6", "6"),
        specialize("6", "2", "6"),
        specialize("6", "6", "2"),
    ] {
        let output = ws.compile(&source, false, true);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success()
                && stderr.contains("generic call requires one visible generic function"),
            "{stderr}"
        );
    }
    let result = ws.compile(r#"
fn choose<const N: usize>(heap: &HeapAllocator) -> Result<void, TextError> {
    const CAP: usize = N - 1;
    const owner = try intrinsic.text.c_string_small(comptime if CAP <= 2 { missing::<i32>() } else { CAP - 2 }, heap, "a");
    intrinsic.text.release(move owner);
    return Result.Ok();
}
fn main() -> i32 { return 42; }
"#, false, true);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success() && stderr.contains("capacity must be a compile-time usize"),
        "{stderr}"
    );
}

#[test]
fn small_c_string_retains_borrow_from_one_sided_deferred_branch() {
    let ws = Workspace::new("zeo-small-c-string-deferred-owner");
    ws.run(
        r#"
fn verify<const N: usize>(heap: &HeapAllocator) -> Result<bool, TextError> {
    const CAP: usize = N - 1;
    const owner_res = comptime if CAP <= 2 {
        const t = missing::<i32>();
        t
    } else {
        intrinsic.text.c_string_small(N, heap, "a")
    };
    const owner = try move owner_res;
    const equal = intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&owner), b"a\0");
    intrinsic.text.release(move owner);
    return Result.Ok(equal);
}

fn main() -> i32 {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    match verify::<comptime 6>(&heap) {
        Result.Ok(equal) => { if equal { return 42; } return 1; }
        Result.Err(_) => return 2,
    }
}
"#,
        true,
    );
}
