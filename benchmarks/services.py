"""Deterministic scoped I/O and parallel CPU request processing."""
from source import write, main_source


def generate(root, modules, size):
    for module in range(modules):
        service = f"""struct Request {{ value: i32 }}
resource struct Response {{ value: i32 }}
fn release(response: Response, count: &mut i32) -> void {{
    *count = *count + 1;
    unsafe {{ intrinsic.ownership.assume_released(move response); }}
}}
fn mix(value: i32) -> i32 {{ return intrinsic.num.wrapping_add(intrinsic.num.wrapping_mul(value, 1664525), 1013904223); }}
async fn permission_probe(seed: i32) -> i32 {{
    const request = Request {{ value: seed % 1000 + {module} }};
    await intrinsic.task.suspend();
    return request.value;
}}
async fn body(fail: bool, value: i32) -> Result<i32, i32> {{
    if fail {{ return Result.Err(value + 1); }}
    return Result.Ok(value);
}}
async fn receive(input: Text, output: &mut [u8; 3], token: CancelToken) -> Result<Response, Cancelled> {{
    await intrinsic.task.suspend();
    const bytes = intrinsic.text.bytes(input);
    (*output)[0] = bytes[0]; (*output)[1] = bytes[1]; (*output)[2] = bytes[2];
    return Result.Ok(Response {{ value: intrinsic.num.assert_exact(i32, bytes[0]) + intrinsic.num.assert_exact(i32, bytes[1]) + intrinsic.num.assert_exact(i32, bytes[2]) }});
}}
async fn shutdown(token: CancelToken, count: &mut i32) -> void {{
    await intrinsic.task.suspend();
    match intrinsic.cancel.check(token) {{ Result.Ok => {{ *count = *count + 1; }} Result.Err(error) => {{ *count = -100; }} }}
}}
async fn serve(seed: i32, input: Text, output: &mut [u8; 3], released: &mut i32, stopped: &mut i32) -> i32 {{
    const request = Request {{ value: seed % 1000 + {module} }};
    const source = intrinsic.cancel.source();
    const fail = seed % 2 == 1;
    const outcomes = await intrinsic.task.scoped(body(fail, request.value), receive(input, &mut *output, intrinsic.cancel.token(&source)), &source);
    var value: i32 = 0;
    match outcomes.0 {{ Result.Ok(result) => {{ value = result; }} Result.Err(error) => {{ value = error; }} }}
    await shutdown(intrinsic.cancel.shield(intrinsic.cancel.token(&source)), &mut *stopped);
    match move outcomes.1 {{
        Result.Ok(response) => {{ value = value + response.value; release(move response, &mut *released); }}
        Result.Err(error) => {{ value = -1000000; }}
    }}
    if intrinsic.cancel.requested(intrinsic.cancel.token(&source)) != fail {{ return -1000000; }}
    if request.value != seed % 1000 + {module} {{ return -1000000; }}
    return value;
}}
portable async fn job(seed: i32, entered: &AtomicI32) -> i32 {{
    intrinsic.atomic.wrapping_fetch_add(entered, 1);
    while intrinsic.atomic.load(entered) < 2 {{ await intrinsic.task.suspend(); }}
    var value = seed;
    var index = 0;
    while index < {size} {{ value = mix(value); index = index + 1; }}
    return value;
}}
"""
        write(root, f"part{module}/service.zeo", service)
        caller = f"""pub fn run(seed: i32) -> i32 {{
    var permission_slot = intrinsic.task.storage(permission_probe);
    const permission_future = permission_probe(seed);
    const permission_running = intrinsic.task.start(&mut permission_slot, move permission_future);
    if intrinsic.task.run(move permission_running) != seed % 1000 + {module} {{ return -1000000; }}
    const bytes: [u8; 3] = [intrinsic.num.truncate(u8, 48 + seed % 10), 65, 66];
    var output: [u8; 3] = [0; 3];
    var released = 0; var stopped = 0; var result: i32 = 0;
    var slot = intrinsic.task.storage(serve);
    match intrinsic.text.validate(&bytes) {{
        Result.Err(error) => {{ return -1000000; }}
        Result.Ok(input) => {{
            const future = serve(seed, input, &mut output, &mut released, &mut stopped);
            const running = intrinsic.task.start(&mut slot, move future);
            result = intrinsic.task.run(move running);
        }}
    }}
    if released != 1 || stopped != 1 || output[0] != bytes[0] || output[1] != 65 || output[2] != 66 {{ return -1000000; }}
    const entered = intrinsic.atomic.i32(0);
    var left = intrinsic.cpu.storage(job); var right = intrinsic.cpu.storage(job);
    match intrinsic.cpu.start(&mut left, job(seed % 1000 + {module}, &entered)) {{
        Result.Err(future) => {{ intrinsic.task.discard(move future); intrinsic.cpu.shutdown(&mut left); intrinsic.cpu.shutdown(&mut right); return -1000000; }}
        Result.Ok(first) => {{
            match intrinsic.cpu.start(&mut right, job(seed % 1000 + {module + 1}, &entered)) {{
                Result.Err(future) => {{
                    intrinsic.atomic.store(&entered, 2); intrinsic.task.discard(move future); intrinsic.cpu.run(move first);
                    intrinsic.cpu.shutdown(&mut left); intrinsic.cpu.shutdown(&mut right); return -1000000;
                }}
                Result.Ok(second) => {{
                    const a = intrinsic.cpu.run(move first); const b = intrinsic.cpu.run(move second);
                    intrinsic.cpu.shutdown(&mut left); intrinsic.cpu.shutdown(&mut right);
                    if intrinsic.atomic.load(&entered) != 2 {{ return -1000000; }}
                    return intrinsic.num.wrapping_add(intrinsic.num.wrapping_add(result + released + stopped, a), b);
                }}
            }}
        }}
    }}
}}
"""
        write(root, f"part{module}/run.zeo", caller)
    write(root, "main.zeo", main_source(modules))
    local = {"file": "part0/service.zeo", "before": "struct Request", "after": "local struct Request"}
    return {"tasks_per_round": modules * 7, "workers_started_per_round": modules * 2,
            "storage_per_request": {"task_slots": 2, "cpu_slots": 2, "input_bytes": 3, "output_bytes": 3},
            "cpu_steps_per_round": modules * 2 * size,
            "handwritten_templates": [],
            "edits": {
                "private": [{"file": "part0/service.zeo", "before": "1013904223);", "after": "(1013904222 + 1));"}],
                "frame": [{"file": "part0/service.zeo", "before": "struct Request { value: i32 }", "after": "struct Request { value: i32, extra: [i32; 8] }"},
                          {"file": "part0/service.zeo", "before": "Request { value: seed % 1000 + 0 }", "after": "Request { value: seed % 1000 + 0, extra: [0; 8] }", "count": 2}],
                "permission": [local],
                "permission_rejected": [local]
            }, "baseline_edits": {"permission_rejected": [{"file": "part0/run.zeo", "before": "const permission_running =", "after": "intrinsic.thread.require_send(&permission_future);\n    const permission_running ="}]},
            "expected_errors": {"permission_rejected": "thread-affine"}}
