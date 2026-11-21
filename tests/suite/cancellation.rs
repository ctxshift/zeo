use crate::common;
use common::Workspace;
#[test]
fn cancellation_before_poll_awaits_shielded_shutdown_and_retains_request() {
    Workspace::new("zeo-cancellation").run_program(include_str!("../../examples/cancellation.zeo"));
}

#[test]
fn noncooperating_work_finishes_and_returns_its_owning_result() {
    Workspace::new("zeo-cancellation").run_program(r"
        resource struct File { id:i32 }
        fn close(file:File)->void{unsafe{intrinsic.ownership.assume_released(move file);}}
        async fn foreign_operation(token:CancelToken, value:&mut i32)->Result<File,Cancelled>{
            await intrinsic.task.suspend();
            *value=42;
            return Result.Ok(File{id:42});
        }
        fn main()->i32{
            const source=intrinsic.cancel.source();var value=0;
            const future=foreign_operation(intrinsic.cancel.token(&source),&mut value);
            var slot=intrinsic.task.storage(foreign_operation);
            const running=intrinsic.task.start(&mut slot,move future);
            const ready=intrinsic.task.poll(&running);
            intrinsic.cancel.request(&source);
            match intrinsic.task.run(move running){
                Result.Ok(file)=>{const id=file.id;close(move file);if ready || value!=42{return 2;}return id;}
                Result.Err(error)=>{return 3;}
            }
        }
    ");
}

#[test]
fn cancellation_does_not_waive_completion_or_token_lifetimes() {
    let cases = [
        (
            "fn bad()->CancelToken{const source=intrinsic.cancel.source();return intrinsic.cancel.token(&source);}fn main()->i32{return 42;}",
            "returned borrow",
        ),
        (
            "fn main()->i32{var source=intrinsic.cancel.source();const token=intrinsic.cancel.token(&source);source=intrinsic.cancel.source();if intrinsic.cancel.requested(token){return 0;}return 42;}",
            "borrow",
        ),
        (
            "async fn work(token:CancelToken)->void{await intrinsic.task.suspend();} fn main()->i32{const source=intrinsic.cancel.source();var slot=intrinsic.task.storage(work);const running=intrinsic.task.start(&mut slot,work(intrinsic.cancel.token(&source)));intrinsic.cancel.request(&source);intrinsic.ownership.leak(move running);return 42;}",
            "must complete",
        ),
        (
            "async fn work()->void{defer {await intrinsic.task.suspend();}}fn main()->i32{return 42;}",
            "deferred",
        ),
    ];
    for (source, expected) in cases {
        let output = Workspace::new("zeo-cancellation").program_command(source, false);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(expected),
            "expected {expected}: {error}"
        );
    }
}

#[test]
fn explicit_checks_propagate_typed_errors_after_a_suspension() {
    Workspace::new("zeo-cancellation").run_program(
        r"
        fn token<'a>(source:&'a CancelSource)->CancelToken<'a>{return intrinsic.cancel.token(source);}
        async fn work(token:CancelToken)->Result<i32,Cancelled>{
            try intrinsic.cancel.check(token);
            await intrinsic.task.suspend();
            try intrinsic.cancel.check(token);
            return Result.Ok(0);
        }
        fn main()->i32{
            const source=intrinsic.cancel.source();var slot=intrinsic.task.storage(work);
            const running=intrinsic.task.start(&mut slot,work(token(&source)));
            const ready=intrinsic.task.poll(&running);
            intrinsic.cancel.request(&source);
            match intrinsic.task.run(move running){
                Result.Ok(value)=>{return value;}
                Result.Err(error)=>{if ready{return 1;}return 42;}
            }
        }
    ",
    );
}

#[test]
fn mixed_task_captures_preserve_exclusive_data_access() {
    for access in ["const copied=value;", "value=7;"] {
        let source = format!(
            r"
            async fn work(token:CancelToken,value:&mut i32)->void{{await intrinsic.task.suspend();*value=42;}}
            fn main()->i32{{
                const source=intrinsic.cancel.source();var value=0;var slot=intrinsic.task.storage(work);
                const running=intrinsic.task.start(&mut slot,work(intrinsic.cancel.token(&source),&mut value));
                intrinsic.cancel.request(&source);{access}
                intrinsic.task.run(move running);return value;
            }}
        "
        );
        let output = Workspace::new("zeo-cancellation").program_command(&source, false);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains("live borrow"),
            "{error}"
        );
    }
}

#[test]
fn exclusive_reborrows_of_region_storage_exclude_independent_reads() {
    let output = Workspace::new("zeo-cancellation").program_command(
        r"fn run() -> Result<i32,AllocError> {
 var backing:[u8;4]=[0,0,0,0];
 var arena=intrinsic.arena.init(&mut backing); defer intrinsic.arena.end(move arena);
 var session=intrinsic.arena.begin(&mut arena); defer intrinsic.region.end(move session);
 const bytes=try intrinsic.region.allocate(&session,4,0);
 const exclusive=&mut bytes[0];
 const observed=bytes[0];
 *exclusive=42;
 return Result.Ok(intrinsic.num.assert_exact(i32,observed));
}
fn main()->i32{match run(){Result.Ok(value)=>{return value;}Result.Err(error)=>{return 1;}}}
",
        false,
    );
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && error.contains("live borrow"),
        "{error}"
    );
}
