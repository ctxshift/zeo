use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Workspace(PathBuf);
impl Workspace {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "zeo cancellation {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn command(&self, source: &str, build: bool) -> Output {
        let path = self.0.join("input.zeo");
        std::fs::write(&path, source).unwrap();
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
fn cancellation_before_poll_awaits_shielded_shutdown_and_retains_request() {
    Workspace::new().run(include_str!("../examples/cancellation.zeo"));
}

#[test]
fn noncooperating_work_finishes_and_returns_its_owning_result() {
    Workspace::new().run(r#"
        resource struct File { id:i32 }
        fn close(file:File)->void{unsafe{ownership.assume_released(move file);}}
        async fn foreign_operation(token:CancelToken, value:&mut i32)->Result<File,Cancelled>{
            await task.suspend();
            *value=42;
            return Result.Ok(new File{id:42});
        }
        fn main()->i32{
            const source=cancel.source();var value=0;
            const future=foreign_operation(cancel.token(&source),&mut value);
            var slot=task.storage(foreign_operation);
            const running=task.start(&mut slot,move future);
            const ready=task.poll(&running);
            cancel.request(&source);
            match task.run(move running){
                Result.Ok(file)=>{const id=file.id;close(move file);if ready || value!=42{return 2;}return id;}
                Result.Err(error)=>{return 3;}
            }
        }
    "#);
}

#[test]
fn cancellation_does_not_waive_completion_or_token_lifetimes() {
    let cases = [
        (
            "fn bad()->CancelToken{const source=cancel.source();return cancel.token(&source);}fn main()->i32{return 42;}",
            "returned borrow",
        ),
        (
            "fn main()->i32{var source=cancel.source();const token=cancel.token(&source);source=cancel.source();if cancel.requested(token){return 0;}return 42;}",
            "borrow",
        ),
        (
            "async fn work(token:CancelToken)->void{await task.suspend();} fn main()->i32{const source=cancel.source();var slot=task.storage(work);const running=task.start(&mut slot,work(cancel.token(&source)));cancel.request(&source);ownership.leak(move running);return 42;}",
            "must complete",
        ),
        (
            "async fn work()->void{defer {await task.suspend();}}fn main()->i32{return 42;}",
            "deferred",
        ),
    ];
    for (source, expected) in cases {
        let output = Workspace::new().command(source, false);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(expected),
            "expected {expected}: {error}"
        );
    }
}

#[test]
fn explicit_checks_propagate_typed_errors_after_a_suspension() {
    Workspace::new().run(
        r#"
        fn token<'a>(source:&'a CancelSource)->CancelToken<'a>{return cancel.token(source);}
        async fn work(token:CancelToken)->Result<i32,Cancelled>{
            try cancel.check(token);
            await task.suspend();
            try cancel.check(token);
            return Result.Ok(0);
        }
        fn main()->i32{
            const source=cancel.source();var slot=task.storage(work);
            const running=task.start(&mut slot,work(token(&source)));
            const ready=task.poll(&running);
            cancel.request(&source);
            match task.run(move running){
                Result.Ok(value)=>{return value;}
                Result.Err(error)=>{if ready{return 1;}return 42;}
            }
        }
    "#,
    );
}

#[test]
fn mixed_task_captures_preserve_exclusive_data_access() {
    for access in ["const copied=value;", "value=7;"] {
        let source = format!(
            r#"
            async fn work(token:CancelToken,value:&mut i32)->void{{await task.suspend();*value=42;}}
            fn main()->i32{{
                const source=cancel.source();var value=0;var slot=task.storage(work);
                const running=task.start(&mut slot,work(cancel.token(&source),&mut value));
                cancel.request(&source);{access}
                task.run(move running);return value;
            }}
        "#
        );
        let output = Workspace::new().command(&source, false);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains("live borrow"),
            "{error}"
        );
    }
}

#[test]
fn exclusive_reborrows_of_region_storage_exclude_independent_reads() {
    let output = Workspace::new().command(
        r#"fn run() -> Result<i32,AllocError> {
 var backing:[u8;4]=[0,0,0,0];
 var arena=arena.init(&mut backing); defer arena.end(move arena);
 var session=arena.begin(&mut arena); defer region.end(move session);
 const bytes=try region.allocate(&session,4,0);
 const exclusive=&mut bytes[0];
 const observed=bytes[0];
 *exclusive=42;
 return Result.Ok(num.assert_exact(i32,observed));
}
fn main()->i32{match run(){Result.Ok(value)=>{return value;}Result.Err(error)=>{return 1;}}}
"#,
        false,
    );
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && error.contains("live borrow"),
        "{error}"
    );
}
