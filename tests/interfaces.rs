mod support;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Workspace(PathBuf);
impl Workspace {
    fn compare_manual_table(&self, generated: &str) {
        let view = generated
            .lines()
            .find(|line| line.starts_with("typedef struct {") && line.contains("data; const "))
            .unwrap()
            .split_whitespace()
            .last()
            .unwrap()
            .trim_end_matches(';');
        let driver = self.0.join("manual.c");
        support::write(&driver, format!(r#"
#define main zeo_run
#include "output.c"
#undef main
typedef struct {{ int32_t (*read)(const void *); int32_t (*bias)(const void *); }} ManualTable;
typedef struct {{ const void *data; const ManualTable *table; }} ManualView;
_Static_assert(sizeof({view}) == sizeof(ManualView), "view equals manual two-pointer storage");
static int32_t manual_first(const void *data) {{ return *(const int32_t *)data; }}
static int32_t manual_second(const void *data) {{ return *(const int32_t *)data + 1; }}
static int32_t manual_bias(const void *data) {{ (void)data; return 1; }}
static const ManualTable first_table = {{ manual_first, manual_bias }};
static const ManualTable second_table = {{ manual_second, manual_bias }};
static int32_t consume(ManualView view) {{ return view.table->read(view.data) + view.table->bias(view.data); }}
int main(void) {{ int32_t first = 20, second = 19; ManualView a = {{ &first, &first_table }}, b = {{ &second, &second_table }}; return zeo_run() == 42 && consume(a) + consume(b) == 42 ? 42 : 1; }}
"#)).unwrap();
        let compiler = std::env::var_os("CC")
            .unwrap_or_else(|| if cfg!(windows) { "cl" } else { "cc" }.into());
        let output = self
            .0
            .join(format!("manual{}", std::env::consts::EXE_SUFFIX));
        let mut command = Command::new(&compiler);
        command.current_dir(&self.0);
        if matches!(
            std::path::Path::new(&compiler)
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .as_ref(),
            "cl" | "clang-cl"
        ) {
            command
                .args(["/nologo", "/std:c11", "/O2"])
                .arg(format!("/Fe{}", output.display()));
        } else {
            command
                .args(["-std=c11", "-pedantic-errors", "-O2"])
                .arg("-o")
                .arg(&output);
        }
        let result = command.arg(driver).output().unwrap();
        assert!(
            result.status.success(),
            "{} {}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(Command::new(output).status().unwrap().code(), Some(42));
    }
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "zeo interfaces {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn command(&self, source: &str, build: bool) -> Output {
        let path = self.0.join("input.zeo");
        support::write(&path, source).unwrap();
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg(if build { "build" } else { "emit-c" })
            .arg(path)
            .arg("-o")
            .arg(self.0.join(if build {
                if cfg!(windows) {
                    "program.exe"
                } else {
                    "program"
                }
            } else {
                "output.c"
            }))
            .output()
            .unwrap()
    }
    fn run(&self, source: &str) {
        let output = self.command(source, true);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            Command::new(
                self.0
                    .join(format!("program{}", std::env::consts::EXE_SUFFIX))
            )
            .status()
            .unwrap()
            .code(),
            Some(42)
        );
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const READERS: &str = r#"
interface Reader {
    type Output;
    const BIAS: i32 = 1;
    fn read(value: &Self) -> Self.Output;
    fn bias(value: &Self) -> i32 { return Self.BIAS; }
    fn duplicate(value: &Self) -> Self;
}
struct First { value: i32 }
struct Second { value: i32 }
impl Reader for First {
    type Output = i32;
    fn read(value: &Self) -> i32 { return (*value).value; }
    fn duplicate(value: &Self) -> Self { return new First { value: (*value).value }; }
}
impl Reader for Second {
    type Output = i32;
    fn read(value: &Self) -> i32 { return (*value).value + 1; }
    fn duplicate(value: &Self) -> Self { return new Second { value: (*value).value }; }
}
"#;

#[test]
fn selects_borrowed_implementations_with_bound_types_and_constant_accessors() {
    let work = Workspace::new();
    let source = format!(
        "{READERS}{}",
        r#"
fn choose<'a>(first: bool, a: &'a First, b: &'a Second) -> View<'a, Reader, i32> {
    if first { return dyn Reader(a); }
    return dyn Reader(b);
}
fn use_view(value: View<Reader, i32>) -> i32 { return value.read() + value.bias(); }
fn main() -> i32 {
    const first = new First { value: 20 };
    const second = new Second { value: 19 };
    return use_view(choose(true, &first, &second)) + use_view(choose(false, &first, &second));
}
"#
    );
    work.run(&source);
    let output = work.command(&source, false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let c = std::fs::read_to_string(work.0.join("output.c")).unwrap();
    assert!(c.contains(".table->m0("));
    assert!(c.contains("const void * data; const "));
    assert!(c.contains("static const zeo_type_"));
    assert!(!c.contains("malloc("));
    assert!(!c.contains("zeo_fixed_allocate("));
    work.compare_manual_table(&c);
}

#[test]
fn invokes_exclusive_views_without_copying_or_allocating() {
    let work = Workspace::new();
    work.run(
        r#"
interface Counter {
    fn add(value: &mut Self, amount: i32) -> void;
    fn read(value: &Self) -> i32;
}
struct Number { value: i32 }
impl Counter for Number {
    fn add(value: &mut Self, amount: i32) -> void { (*value).value = (*value).value + amount; }
    fn read(value: &Self) -> i32 { return (*value).value; }
}
fn operate(view: ViewMut<Counter>) -> i32 { view.add(std.comptime.eval(1 + 1)); return view.read(); }
fn main() -> i32 {
    var number = new Number { value: 40 };
    const view = dyn Counter(&mut number);
    return operate(move view);
}
"#,
    );
}

#[test]
fn rejects_view_escapes_conflicts_unbound_types_and_static_only_calls() {
    for (body, expected) in [
        (
            "interface Recursive { fn call(value: &Self, other: View<Recursive>) -> i32; } fn use_view(view: View<Recursive>) -> i32 { return view.call(view); } fn main() -> i32 { return 0; }",
            "static-only",
        ),
        (
            "fn main() -> i32 { var first = new First { value: 20 }; const view = dyn Reader(&mut first); const copied = view; return copied.read(); }",
            "explicit move",
        ),
        (
            "fn main() -> i32 { const first = new First { value: 20 }; const view = dyn Reader(&first); return view.BIAS; }",
            "field",
        ),
        (
            "interface Generic { fn work<T>(value: &Self, arg: T) -> i32; } fn main() -> i32 { return 0; }",
            "non-generic",
        ),
        (
            "fn main() -> i32 { var first = new First { value: 20 }; const view = dyn Reader(&first); first.value = 2; return view.read(); }",
            "borrow",
        ),
        (
            "fn main() -> i32 { const first = new First { value: 20 }; const view = dyn Reader(&first); const copy = view.duplicate(); return 0; }",
            "static-only",
        ),
        (
            "fn consume(view: View<Reader>) -> i32 { return 0; } fn main() -> i32 { return 0; }",
            "every associated type",
        ),
        (
            "fn bad<'a>(outer: &'a First) -> View<'a, Reader, i32> { const local = new First { value: 20 }; return dyn Reader(&local); } fn main() -> i32 { return 0; }",
            "borrow",
        ),
        (
            "fn main() -> i32 { const first = new First { value: 20 }; const view: View<Reader, u32> = dyn Reader(&first); return 0; }",
            "expected",
        ),
        (
            "fn main() -> i32 { const view = dyn Reader(42); return 0; }",
            "checked reference",
        ),
        (
            "fn main() -> i32 { const number = 42; const view = dyn Reader(&number); return 0; }",
            "does not implement",
        ),
    ] {
        let work = Workspace::new();
        let output = work.command(&format!("{READERS}{body}"), false);
        assert!(!output.status.success(), "accepted {body}");
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(
            diagnostic.contains(expected),
            "expected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn preserves_runtime_interfaces_across_module_boundaries() {
    let work = Workspace::new();
    std::fs::create_dir(work.0.join("api")).unwrap();
    support::write(
        work.0.join("api/api.zeo"),
        r#"
pub interface Read { fn read(value: &Self) -> i32; }
pub struct Number { pub value: i32 }
impl Read for Number { fn read(value: &Self) -> i32 { return (*value).value; } }
"#,
    )
    .unwrap();
    work.run(r#"
use api;
fn read(view: View<api.Read>) -> i32 { return view.read(); }
fn main() -> i32 { const number = new api.Number { value: 42 }; return read(dyn api.Read(&number)); }
"#);
}

#[test]
fn keeps_a_dynamic_receiver_live_while_checking_arguments() {
    let work = Workspace::new();
    let output = work.command(
        r#"
interface Sink { fn consume(value: &Self, amount: i32) -> i32; }
struct Number { value: i32 }
impl Sink for Number { fn consume(value: &Self, amount: i32) -> i32 { return amount; } }
fn take(value: ViewMut<Sink>) -> i32 { return 0; }
fn main() -> i32 {
    var number = new Number { value: 42 };
    const view = dyn Sink(&mut number);
    return view.consume(take(move view));
}
"#,
        false,
    );
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("live borrow"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn respects_user_types_shadowing_view_names() {
    Workspace::new().run(
        r#"
        struct View { value: i32 }
        struct ViewMut { value: i32 }
        fn make() -> View { return new View { value: 40 }; }
        interface Combine { fn add(value: &Self, other: ViewMut) -> View; }
        struct Number { value: i32 }
        impl Combine for Number {
            fn add(value: &Self, other: ViewMut) -> View {
                return new View { value: (*value).value + other.value };
            }
        }
        fn main() -> i32 {
            const value = make();
            const number = new Number { value: value.value };
            const view = dyn Combine(&number);
            return view.add(new ViewMut { value: 2 }).value;
        }
    "#,
    );
}

#[test]
fn owns_runtime_interfaces_in_explicit_storage_and_cleans_result_paths() {
    let work = Workspace::new();
    let source = include_str!("../examples/owned_interfaces.zeo");
    work.run(source);
    let output = work.command(source, false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let c = std::fs::read_to_string(work.0.join("output.c")).unwrap();
    assert!(c.contains(".release("));
    assert!(c.contains("(*release)(void *)"));
    assert!(!c.contains("malloc("));
    assert!(!c.contains("zeo_fixed_allocate("));
}

#[test]
fn rejects_erased_owner_copies_drops_and_live_borrow_release() {
    let original = include_str!("../examples/owned_interfaces.zeo");
    let cases = [
        (
            original.replace(
                "const one = std.view.borrow(&first);",
                "const copied = first; const one = std.view.borrow(&first);",
            ),
            "move",
        ),
        (
            original.replace("\n        std.view.release(move first);", ""),
            "resource",
        ),
        (
            original.replace(
                "answer = one.read() + two.read();",
                "std.view.release(move first); answer = one.read() + two.read();",
            ),
            "borrow",
        ),
        (
            original.replace(
                "const one = std.view.borrow(&first);",
                "std.region.reset(&mut a); const one = std.view.borrow(&first);",
            ),
            "borrow",
        ),
        (
            original.replace("errdefer std.view.release(move owner);", ""),
            "resource",
        ),
        (
            original.replace(
                "fn release(value: Self) -> void",
                "fn finish(value: Self) -> void",
            ),
            "requires release",
        ),
        (
            original.replace(
                "const one = std.view.borrow(&first);",
                "const invalid = dyn own Reader(&first); const one = std.view.borrow(&first);",
            ),
            "RegionOwner",
        ),
    ];
    for (source, message) in cases {
        let output = Workspace::new().command(&source, false);
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && diagnostic.contains(message),
            "expected {message}: {diagnostic}"
        );
    }
}
