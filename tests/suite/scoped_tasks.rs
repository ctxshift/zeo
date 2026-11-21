use crate::common;
use common::Workspace;
#[test]
fn body_failure_preserves_owning_child_success_and_borrowed_buffer() {
    Workspace::new("zeo-scoped").run_program(include_str!("../../examples/scoped_tasks.zeo"));
}

#[test]
fn cooperative_children_complete_shutdown_before_scope_returns() {
    Workspace::new("zeo-scoped").run_program(r"
        async fn body(fail:bool)->Result<i32,i32>{await intrinsic.task.suspend();if fail{return Result.Err(40);}return Result.Ok(40);}
        async fn shutdown(value:&mut i32)->void{await intrinsic.task.suspend();*value=*value+1;}
        async fn child(token:CancelToken,value:&mut i32)->Result<i32,Cancelled>{
            await intrinsic.task.suspend();
            match intrinsic.cancel.check(token){
                Result.Ok=>{*value=2;return Result.Ok(2);}
                Result.Err(error)=>{*value=1;await shutdown(&mut *value);return Result.Err(error);}
            }
        }
        async fn observer(token:CancelToken)->Result<i32,Cancelled>{
            await intrinsic.task.suspend();
            match intrinsic.cancel.check(token){
                Result.Ok=>{return Result.Ok(0);}
                Result.Err(error)=>{await intrinsic.task.suspend();return Result.Err(error);}
            }
        }
        async fn scope(fail:bool,value:&mut i32)->i32{
            const source=intrinsic.cancel.source();
            const results=await intrinsic.task.scoped(body(fail),child(intrinsic.cancel.token(&source),&mut *value),observer(intrinsic.cancel.token(&source)),&source);
            var output=0;
            match results.0{Result.Ok(v)=>{output=v;}Result.Err(e)=>{output=e;}}
            match results.2{Result.Ok(v)=>{output=output+v;}Result.Err(e)=>{}}
            match results.1{Result.Ok(v)=>{return output+v;}Result.Err(e)=>{return output+*value;}}
        }
        fn run(fail:bool)->i32{var value=0;var slot=intrinsic.task.storage(scope);const future=scope(fail,&mut value);const running=intrinsic.task.start(&mut slot,move future);return intrinsic.task.run(move running);}
        fn main()->i32{if run(false)!=42{return 1;}return run(true);}
    ");
}

#[test]
fn sibling_task_failure_cancels_earlier_tasks() {
    Workspace::new("zeo-scoped").run_program(r"
        async fn earlier(token:CancelToken,saw_cancel:&mut i32)->Result<i32,Cancelled>{
            await intrinsic.task.suspend();
            await intrinsic.task.suspend();
            match intrinsic.cancel.check(token){
                Result.Ok=>{*saw_cancel=0;return Result.Ok(1);}
                Result.Err(error)=>{*saw_cancel=40;return Result.Err(error);}
            }
        }
        async fn later()->Result<i32,i32>{await intrinsic.task.suspend();return Result.Err(2);}
        async fn scope(saw_cancel:&mut i32)->i32{
            const source=intrinsic.cancel.source();
            const results=await intrinsic.task.scoped(earlier(intrinsic.cancel.token(&source),&mut *saw_cancel),later(),&source);
            var out=0;
            match results.0{Result.Ok(v)=>{out=v;}Result.Err(e)=>{out=*saw_cancel;}}
            match results.1{Result.Ok(v)=>{return out+v;}Result.Err(e)=>{return out+e;}}
        }
        fn main()->i32{var saw_cancel=0;var slot=intrinsic.task.storage(scope);const future=scope(&mut saw_cancel);const running=intrinsic.task.start(&mut slot,move future);return intrinsic.task.run(move running);}
    ");
}

#[test]
fn rejects_implicit_completion_conflicting_captures_and_lost_results() {
    let prefix = "resource struct File{id:i32} async fn body()->Result<i32,i32>{return Result.Err(2);}async fn child(value:&mut i32)->Result<File,i32>{await intrinsic.task.suspend();*value=40;return Result.Ok(File{id:40});}";
    for body in [
        "async fn scope(value:&mut i32)->void{const source=intrinsic.cancel.source();defer {await intrinsic.task.scoped(body(),child(value),&source);}}",
        "async fn scope(value:&mut i32)->void{const source=intrinsic.cancel.source();const results=await intrinsic.task.scoped(child(&mut *value),child(&mut *value),&source);}",
        "async fn scope(value:&mut i32)->void{const source=intrinsic.cancel.source();const results=await intrinsic.task.scoped(body(),child(value),&source);match results.0{Result.Ok(v)=>{}Result.Err(e)=>{}}}",
        "async fn scope(value:&mut i32)->void{const source=intrinsic.cancel.source();intrinsic.task.scoped(body(),child(value),&source);}",
    ] {
        let output = Workspace::new("zeo-scoped").program_command(
            &format!("{prefix}{body}fn main()->i32{{return 42;}}"),
            false,
        );
        assert!(!output.status.success(), "{body}");
    }
    let too_many = Workspace::new("zeo-scoped").program_command(
        "async fn child()->Result<i32,i32>{return Result.Ok(1);} async fn scope()->void{const source=intrinsic.cancel.source();const results=await intrinsic.task.scoped(child(),child(),child(),child(),child(),child(),child(),child(),child(),&source);} fn main()->i32{return 0;}",
        false,
    );
    assert!(!too_many.status.success());
    assert!(String::from_utf8_lossy(&too_many.stderr).contains("2 to 8 tasks"));
    let source = include_str!("../../examples/scoped_tasks.zeo").replace(
        "const value=intrinsic.task.run(move running);",
        "buffer=7;const value=intrinsic.task.run(move running);",
    );
    let output = Workspace::new("zeo-scoped").program_command(&source, false);
    assert!(
        !output.status.success() && String::from_utf8_lossy(&output.stderr).contains("live borrow")
    );
}
