use crate::common;
use common::Workspace;
use std::process::Command;
#[test]
fn executes_parallel_jobs_on_explicit_worker_storage() {
    Workspace::new("zeo-cpu").run_program(include_str!("../../examples/parallel.zeo"));
}

#[test]
fn awaits_worker_completion_and_preserves_owning_results() {
    Workspace::new("zeo-cpu").run_program(r"
        resource struct File{id:i32}
        fn close(file:File)->void{unsafe{intrinsic.ownership.assume_released(move file);}}
        portable async fn job(file:File)->File{await intrinsic.task.suspend();return move file;}
        async fn launch()->i32{
            var executor=intrinsic.cpu.storage(job);
            match intrinsic.cpu.start(&mut executor,job(File{id:42})){
                Result.Ok(worker)=>{
                    const file=await intrinsic.cpu.join(move worker);
                    const id=file.id;close(move file);intrinsic.cpu.shutdown(&mut executor);return id;
                }
                Result.Err(future)=>{
                    const file=await move future;const id=file.id;close(move file);return id;
                }
            }
        }
        fn main()->i32{var slot=intrinsic.task.storage(launch);const running=intrinsic.task.start(&mut slot,launch());return intrinsic.task.run(move running);}
    ");
}

#[test]
fn rejects_affine_inputs_leaks_and_premature_shutdown() {
    let source = include_str!("../../examples/parallel.zeo");
    for replacement in [
        "intrinsic.ownership.leak(move first);return 42;",
        "intrinsic.cpu.shutdown(&mut left);intrinsic.cpu.run(move first);return 42;",
        "left=intrinsic.cpu.storage(job);intrinsic.cpu.run(move first);return 42;",
        "return 42;",
    ] {
        let start = source
            .find("            match intrinsic.cpu.start(&mut right")
            .unwrap();
        let bad = format!("{}{replacement}}}}}}}", &source[..start]);
        let output = Workspace::new("zeo-cpu").program_command(&bad, false);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success()
                && (error.contains("borrow")
                    || error.contains("complete")
                    || error.contains("unreleased")),
            "{error}"
        );
    }
    for source in [
        "local struct Handle{id:i32}async fn job(h:Handle)->i32{return h.id;}fn main()->i32{var executor=intrinsic.cpu.storage(job);match intrinsic.cpu.start(&mut executor,job(Handle{id:42})){Result.Ok(w)=>{return intrinsic.cpu.run(move w);}Result.Err(f)=>{intrinsic.task.discard(move f);return 1;}}}",
        "async fn job(value:&CellI32)->i32{return intrinsic.cell.get(value);}fn main()->i32{const c=intrinsic.cell.i32(42);var executor=intrinsic.cpu.storage(job);match intrinsic.cpu.start(&mut executor,job(&c)){Result.Ok(w)=>{return intrinsic.cpu.run(move w);}Result.Err(f)=>{intrinsic.task.discard(move f);return 1;}}}",
    ] {
        let output = Workspace::new("zeo-cpu").program_command(source, false);
        assert!(
            !output.status.success()
                && String::from_utf8_lossy(&output.stderr).contains("thread-affine"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn failed_worker_admission_returns_the_original_owning_task() {
    let work = Workspace::new("zeo-cpu");
    let source = r"
        resource struct File{id:i32}
        fn close(file:File)->void{unsafe{intrinsic.ownership.assume_released(move file);}}
        portable async fn job(file:File)->File{return move file;}
        async fn launch()->i32{
            var executor=intrinsic.cpu.storage(job);
            match intrinsic.cpu.start(&mut executor,job(File{id:42})){
                Result.Ok(worker)=>{const file=await intrinsic.cpu.join(move worker);close(move file);return 1;}
                Result.Err(future)=>{const file=await move future;const id=file.id;close(move file);intrinsic.cpu.shutdown(&mut executor);return id;}
            }
        }
        fn main()->i32{var slot=intrinsic.task.storage(launch);const running=intrinsic.task.start(&mut slot,launch());return intrinsic.task.run(move running);}
    ";
    let output = work.program_command(source, false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let path = work.0.join("output.c");
    let c = std::fs::read_to_string(&path).unwrap();
    assert!(c.contains("if (zeo_worker_start("));
    common::write_source(
        &path,
        c.replace("if (zeo_worker_start(", "if (false && zeo_worker_start("),
    )
    .unwrap();
    let exe = work
        .0
        .join(format!("failed{}", std::env::consts::EXE_SUFFIX));
    let mut compiler = Command::new(std::env::var_os("CC").unwrap_or_else(|| {
        if cfg!(windows) {
            "cl".into()
        } else {
            "cc".into()
        }
    }));
    if cfg!(windows) {
        compiler
            .args(["/nologo", "/std:c11", "/TC"])
            .arg(&path)
            .arg(format!("/Fe{}", exe.display()))
            .arg(format!("/Fo{}", work.0.join("failed.obj").display()));
    } else {
        compiler
            .args(["-std=c11", "-pedantic-errors", "-pthread"])
            .arg(&path)
            .arg("-o")
            .arg(&exe);
    }
    let output = compiler.output().unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(Command::new(exe).status().unwrap().code(), Some(42));
}
