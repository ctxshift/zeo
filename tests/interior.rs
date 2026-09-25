mod support;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Workspace(PathBuf);
impl Workspace {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "zeo interior {} {}",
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

#[test]
fn accesses_shared_atomics_and_local_cells() {
    Workspace::new().run(include_str!("../examples/atomics.zeo"));
    Workspace::new().run(
        r#"
        struct State{counter:AtomicI32}
        fn inspect(value:&AtomicI32)->i32{return std.atomic.load(value);}
        fn main()->i32{
            const counter=std.atomic.i32(2147483647);
            const old=std.atomic.wrapping_fetch_add(&counter,1);
            if old!=2147483647 || std.atomic.load(&counter)!=-2147483648{return 1;}
            std.atomic.store(&counter,42);
            const state=new State{counter:move counter};
            std.thread.require_send(&state);std.thread.require_sync(&state);
            return inspect(&state.counter);
        }
    "#,
    );
}

#[test]
fn rejects_cell_sharing_state_copies_and_aliasing_even_in_unsafe() {
    for source in [
        "fn main()->i32{const local=std.cell.i32(42);std.thread.require_sync(&local);return std.cell.get(&local);}",
        "fn main()->i32{const local=std.cell.i32(42);const shared=&local;std.thread.require_send(&shared);return std.cell.get(shared);}",
        "fn main()->i32{const value=std.atomic.i32(42);const copy=value;return std.atomic.load(&copy);}",
        "struct S{value:AtomicI32}fn main()->i32{const value=new S{value:std.atomic.i32(42)};const copy=value;return 42;}",
        "fn main()->i32{const value=std.atomic.i32(42);const shared=&value;const moved=move value;return std.atomic.load(shared);}",
        "fn main()->i32{var value=std.atomic.i32(42);const exclusive=&mut value;unsafe{std.atomic.store(&value,1);}return std.atomic.load(&*exclusive);}",
        "fn main()->i32{const value=std.atomic.i64(42);return 42;}",
    ] {
        let output = Workspace::new().command(source, false);
        assert!(!output.status.success(), "accepted {source}");
    }
}

#[test]
fn rejects_missing_target_capabilities_without_lock_fallback() {
    let work = Workspace::new();
    let input = work.0.join("input.zeo");
    support::write(&input, include_str!("../examples/atomics.zeo")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("emit-c")
        .arg(&input)
        .arg("-o")
        .arg(work.0.join("out.c"))
        .args(["--target-atomics", "none"])
        .output()
        .unwrap();
    assert!(
        !output.status.success()
            && String::from_utf8_lossy(&output.stderr).contains("lock-free 32-bit")
    );
    support::write(
        &input,
        "fn main()->i32{const value=std.cell.i32(42);return std.cell.get(&value);}",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("emit-c")
        .arg(&input)
        .arg("-o")
        .arg(work.0.join("out.c"))
        .args(["--target-atomics", "none"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let c = std::fs::read_to_string(work.0.join("out.c")).unwrap();
    assert!(!c.contains("Interlocked") && !c.contains("__atomic"));
}

#[test]
fn atomic_borrows_remain_portable_across_suspension() {
    Workspace::new().run(
        r#"
        portable async fn work(counter:&AtomicI32)->i32{
            await std.task.suspend();
            std.atomic.wrapping_fetch_add(counter,2);
            return std.atomic.load(counter);
        }
        fn main()->i32{
            const counter=std.atomic.i32(40);const future=work(&counter);
            std.thread.require_send(&future);
            var slot=std.task.storage(work);const running=std.task.start(&mut slot,move future);
            return std.task.run(move running);
        }
    "#,
    );
}
