mod support;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Workspace(PathBuf);
impl Workspace {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "zeo scoped {} {}",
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
fn body_failure_preserves_owning_child_success_and_borrowed_buffer() {
    Workspace::new().run(include_str!("../examples/scoped_tasks.zeo"));
}

#[test]
fn cooperative_children_complete_shutdown_before_scope_returns() {
    Workspace::new().run(r#"
        async fn body(fail:bool)->Result<i32,i32>{await std.task.suspend();if fail{return Result.Err(40);}return Result.Ok(40);}
        async fn shutdown(value:&mut i32)->void{await std.task.suspend();*value=*value+1;}
        async fn child(token:CancelToken,value:&mut i32)->Result<i32,Cancelled>{
            await std.task.suspend();
            match std.cancel.check(token){
                Result.Ok=>{*value=2;return Result.Ok(2);}
                Result.Err(error)=>{*value=1;await shutdown(&mut *value);return Result.Err(error);}
            }
        }
        async fn observer(token:CancelToken)->Result<i32,Cancelled>{
            await std.task.suspend();
            match std.cancel.check(token){
                Result.Ok=>{return Result.Ok(0);}
                Result.Err(error)=>{await std.task.suspend();return Result.Err(error);}
            }
        }
        async fn scope(fail:bool,value:&mut i32)->i32{
            const source=std.cancel.source();
            const results=await std.task.scoped(body(fail),child(std.cancel.token(&source),&mut *value),observer(std.cancel.token(&source)),&source);
            var output=0;
            match results.0{Result.Ok(v)=>{output=v;}Result.Err(e)=>{output=e;}}
            match results.2{Result.Ok(v)=>{output=output+v;}Result.Err(e)=>{}}
            match results.1{Result.Ok(v)=>{return output+v;}Result.Err(e)=>{return output+*value;}}
        }
        fn run(fail:bool)->i32{var value=0;var slot=std.task.storage(scope);const future=scope(fail,&mut value);const running=std.task.start(&mut slot,move future);return std.task.run(move running);}
        fn main()->i32{if run(false)!=42{return 1;}return run(true);}
    "#);
}

#[test]
fn rejects_implicit_completion_conflicting_captures_and_lost_results() {
    let prefix = "resource struct File{id:i32} async fn body()->Result<i32,i32>{return Result.Err(2);}async fn child(value:&mut i32)->Result<File,i32>{await std.task.suspend();*value=40;return Result.Ok(new File{id:40});}";
    for body in [
        "async fn scope(value:&mut i32)->void{const source=std.cancel.source();defer {await std.task.scoped(body(),child(value),&source);}}",
        "async fn scope(value:&mut i32)->void{const source=std.cancel.source();const results=await std.task.scoped(child(&mut *value),child(&mut *value),&source);}",
        "async fn scope(value:&mut i32)->void{const source=std.cancel.source();const results=await std.task.scoped(body(),child(value),&source);match results.0{Result.Ok(v)=>{}Result.Err(e)=>{}}}",
        "async fn scope(value:&mut i32)->void{const source=std.cancel.source();std.task.scoped(body(),child(value),&source);}",
    ] {
        let output = Workspace::new().command(
            &format!("{prefix}{body}fn main()->i32{{return 42;}}"),
            false,
        );
        assert!(!output.status.success(), "{body}");
    }
    let too_many = Workspace::new().command(
        "async fn child()->Result<i32,i32>{return Result.Ok(1);} async fn scope()->void{const source=std.cancel.source();const results=await std.task.scoped(child(),child(),child(),child(),child(),child(),child(),child(),child(),&source);} fn main()->i32{return 0;}",
        false,
    );
    assert!(!too_many.status.success());
    assert!(String::from_utf8_lossy(&too_many.stderr).contains("2 to 8 tasks"));
    let source = include_str!("../examples/scoped_tasks.zeo").replace(
        "const value=std.task.run(move running);",
        "buffer=7;const value=std.task.run(move running);",
    );
    let output = Workspace::new().command(&source, false);
    assert!(
        !output.status.success() && String::from_utf8_lossy(&output.stderr).contains("live borrow")
    );
}
