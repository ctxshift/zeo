use super::Workspace;

pub const MEMBER_PATH: &str = r"
use core;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
struct Outer { core: Layer }
fn main() -> i32 {
    const x = Outer { core: Layer { fmt: Format { format_i64: 42 } } };
    return x.core.fmt.format_i64 - 42;
}
";

pub const LOCAL_PATH: &str = r"
use core;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
fn main() -> i32 {
    const core = Layer { fmt: Format { format_i64: 42 } };
    return core.fmt.format_i64 - 42;
}
";

pub const STATIC_PATH: &str = r"
use core;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
static core: Layer = Layer { fmt: Format { format_i64: 42 } };
fn main() -> i32 {
    return core.fmt.format_i64 - 42;
}
";

pub const STATIC_FIELDS: &str = r"
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
static core: Layer = Layer { fmt: Format { format_i64: 7 } };
";

pub const FIELD_RECEIVERS: &str = r"
interface Read {
    fn borrowed(self: &Self) -> i32;
    fn copied(self: Self) -> i32;
}
impl Read for i32 {
    fn borrowed(self: &Self) -> i32 { return *self; }
    fn copied(self: Self) -> i32 { return self; }
}
";

pub const CONSTANT_AND_TYPE: &str =
    "pub const format_i64: i32 = 42; pub struct Marker { pub n: i32 }";

pub const ORDINARY_MEM_PATH: &str = r"
use core;
use helper as mem;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
fn main() -> i32 {
    const core = Layer { fmt: Format { format_i64: 42 } };
    return mem.size_of(core.fmt.format_i64) - 42;
}
";

pub const TYPE_OPERAND_PATH: &str = r"
use core;
fn main() -> i32 {
    const core = 0;
    if core.mem.size_of(core.fmt.BufWriter) == 4 { return core; }
    return 1;
}
";

pub const FIELD_METHOD: &str = r"
use core;
struct Format { n: i32 }
impl Format {
    fn read(self: &Self) -> i32 { return self.n; }
    fn callback_null(self: &Self, n: i32) -> i32 { return self.n - n; }
}
struct Layer { fmt: Format, ffi: Format }
fn main() -> i32 {
    const value = Format { n: 42 };
    const core = Layer { fmt: value, ffi: value };
    return core.fmt.read() - 42 + core.ffi.callback_null(core.fmt.n);
}
";

pub const CYCLE_ENTRY_FMT: &str =
    "use core.fmt as formatting; fn main() -> i32 { return formatting.answer() - 42; }";
pub const CYCLE_ENTRY_READER: &str =
    "use core.reader as reader; fn main() -> i32 { return reader.value() - 42; }";
pub const CYCLE_FMT: &str =
    "use core.reader as reader; pub fn answer() -> i32 { return reader.value(); }";
pub const CYCLE_READER: &str = r"
use core;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
pub fn value() -> i32 {
    const core = Layer { fmt: Format { format_i64: 42 } };
    return core.fmt.format_i64;
}
";

pub fn cycle_fixture() -> Workspace {
    let workspace = fixture();
    workspace.write_file("core/src/fmt/fmt.zeo", CYCLE_FMT);
    workspace.write_file("core/src/reader/reader.zeo", CYCLE_READER);
    workspace
}

pub const SIBLING_PACKAGE_PATH: &str = r"
use core;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
fn main() -> i32 {
    var value: i32 = 0;
    {
        const core = Layer { fmt: Format { format_i64: 42 } };
        value = core.fmt.format_i64;
    }
    return core.fmt.write_i32(value) - 42;
}
";

pub fn without_core_fmt() -> Workspace {
    let workspace = fixture();
    std::fs::rename(workspace.join("core/src/fmt"), workspace.join("core/fmt")).unwrap();
    workspace
}

pub fn fixture() -> Workspace {
    let workspace = Workspace::new("zeo-fmt-packages");
    workspace.write_file(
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
        "app/src/helper/helper.zeo",
        "pub fn size_of(value: i32) -> i32 { return value; }",
    );
    workspace.write_file(
        "core/src/fmt/fmt.zeo",
        r#"
        use intrinsic;

        pub struct BufWriter { pub value: i32 }
        pub interface Writer { fn write(dst: &mut Self, value: i32) -> void; }
        impl Writer for i32 {
            fn write(dst: &mut Self, value: i32) -> void { *dst = value; }
        }
        pub fn write_text<W: Writer>(dst: &mut W, value: Text) -> void {
            if intrinsic.text.equals(value, "42") { W.write(dst, 42); }
        }
        pub fn write_i32(value: i32) -> i32 { return value; }
        "#,
    );
    workspace.write_file(
        "std/src/fmt/fmt.zeo",
        "pub fn format_i64(value: i64) -> i64 { return value + 2; }",
    );
    let lock = workspace.zeo(&["lock", "app/package.toml"]);
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    workspace
}
