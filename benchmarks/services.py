"""Deterministic scoped I/O and parallel CPU request processing."""
from source import write, main_source


def generate(root, modules, size):
    for module in range(modules):
        service = f"""struct Request {{ value: i32 }}
resource struct Response {{ value: i32 }}
fn release(response: Response, count: &mut i32) -> void {{
    *count = *count + 1;
    unsafe {{ ownership.assume_released(move response); }}
}}
fn mix(value: i32) -> i32 {{ return num.wrapping_add(num.wrapping_mul(value, 1664525), 1013904223); }}
async fn permission_probe(seed: i32) -> i32 {{
    const request = new Request {{ value: seed % 1000 + {module} }};
    await task.suspend();
    return request.value;
}}
async fn body(fail: bool, value: i32) -> Result<i32, i32> {{
    if fail {{ return Result.Err(value + 1); }}
    return Result.Ok(value);
}}
async fn receive(input: Text, output: &mut [u8; 3], token: CancelToken) -> Result<Response, Cancelled> {{
    await task.suspend();
    const bytes = text.bytes(input);
    (*output)[0] = bytes[0]; (*output)[1] = bytes[1]; (*output)[2] = bytes[2];
    return Result.Ok(new Response {{ value: num.assert_exact(i32, bytes[0]) + num.assert_exact(i32, bytes[1]) + num.assert_exact(i32, bytes[2]) }});
}}
async fn shutdown(token: CancelToken, count: &mut i32) -> void {{
    await task.suspend();
    match cancel.check(token) {{ Result.Ok => {{ *count = *count + 1; }} Result.Err(error) => {{ *count = -100; }} }}
}}
async fn serve(seed: i32, input: Text, output: &mut [u8; 3], released: &mut i32, stopped: &mut i32) -> i32 {{
    const request = new Request {{ value: seed % 1000 + {module} }};
    const source = cancel.source();
    const fail = seed % 2 == 1;
    const outcomes = await task.scoped(body(fail, request.value), receive(input, &mut *output, cancel.token(&source)), &source);
    var value: i32 = 0;
    match outcomes.0 {{ Result.Ok(result) => {{ value = result; }} Result.Err(error) => {{ value = error; }} }}
    await shutdown(cancel.shield(cancel.token(&source)), &mut *stopped);
    match move outcomes.1 {{
        Result.Ok(response) => {{ value = value + response.value; release(move response, &mut *released); }}
        Result.Err(error) => {{ value = -1000000; }}
    }}
    if cancel.requested(cancel.token(&source)) != fail {{ return -1000000; }}
    if request.value != seed % 1000 + {module} {{ return -1000000; }}
    return value;
}}
portable async fn job(seed: i32, entered: &AtomicI32) -> i32 {{
    atomic.wrapping_fetch_add(entered, 1);
    while atomic.load(entered) < 2 {{ await task.suspend(); }}
    var value = seed;
    var index = 0;
    while index < {size} {{ value = mix(value); index = index + 1; }}
    return value;
}}
"""
        write(root, f"part{module}/service.zeo", service)
        caller = f"""pub fn run(seed: i32) -> i32 {{
    var permission_slot = task.storage(permission_probe);
    const permission_future = permission_probe(seed);
    const permission_running = task.start(&mut permission_slot, move permission_future);
    if task.run(move permission_running) != seed % 1000 + {module} {{ return -1000000; }}
    const bytes: [u8; 3] = [num.truncate(u8, 48 + seed % 10), 65, 66];
    var output: [u8; 3] = [0; 3];
    var released = 0; var stopped = 0; var result: i32 = 0;
    var slot = task.storage(serve);
    match text.validate(&bytes) {{
        Result.Err(error) => {{ return -1000000; }}
        Result.Ok(input) => {{
            const future = serve(seed, input, &mut output, &mut released, &mut stopped);
            const running = task.start(&mut slot, move future);
            result = task.run(move running);
        }}
    }}
    if released != 1 || stopped != 1 || output[0] != bytes[0] || output[1] != 65 || output[2] != 66 {{ return -1000000; }}
    const entered = atomic.i32(0);
    var left = cpu.storage(job); var right = cpu.storage(job);
    match cpu.start(&mut left, job(seed % 1000 + {module}, &entered)) {{
        Result.Err(future) => {{ task.discard(move future); cpu.shutdown(&mut left); cpu.shutdown(&mut right); return -1000000; }}
        Result.Ok(first) => {{
            match cpu.start(&mut right, job(seed % 1000 + {module + 1}, &entered)) {{
                Result.Err(future) => {{
                    atomic.store(&entered, 2); task.discard(move future); cpu.run(move first);
                    cpu.shutdown(&mut left); cpu.shutdown(&mut right); return -1000000;
                }}
                Result.Ok(second) => {{
                    const a = cpu.run(move first); const b = cpu.run(move second);
                    cpu.shutdown(&mut left); cpu.shutdown(&mut right);
                    if atomic.load(&entered) != 2 {{ return -1000000; }}
                    return num.wrapping_add(num.wrapping_add(result + released + stopped, a), b);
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
                          {"file": "part0/service.zeo", "before": "new Request { value: seed % 1000 + 0 }", "after": "new Request { value: seed % 1000 + 0, extra: [0; 8] }", "count": 2}],
                "permission": [local],
                "permission_rejected": [local]
            }, "baseline_edits": {"permission_rejected": [{"file": "part0/run.zeo", "before": "const permission_running =", "after": "thread.require_send(&permission_future);\n    const permission_running ="}]},
            "expected_errors": {"permission_rejected": "thread-affine"}}
