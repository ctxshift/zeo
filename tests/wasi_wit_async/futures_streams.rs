use crate::common::wasi::{Trial, installed_tools};
use std::process::Command;

#[test]
fn zeo_reads_a_wit_future_from_an_independent_component() {
    let Some(composer) = crate::common::wasi::composer() else {
        return;
    };
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = std::fs::read_to_string(trial.0.join("package.toml")).unwrap();
    std::fs::write(
        trial.0.join("package.toml"),
        manifest.replace("wasi:cli/command@0.3.0", "demo:futures/hello@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(trial.0.join("wit/app.wit"), "package demo:futures@0.1.0; world hello { import source: func() -> future<u32>; import trigger: func() -> u32; import finish: func() -> u32; import source-result: func(kind: u32) -> future<result<u32, u32>>; import trigger-result: func(kind: u32) -> u32; export run: async func() -> u32; }").unwrap();
    trial.source(r"use intrinsic;
use wit;
async fn trigger() -> Result<u32, u32> { return Result.Ok(wit.trigger()); }
async fn trigger_result(kind: u32) -> Result<u32, u32> { return Result.Ok(wit.trigger_result(kind)); }
pub async fn run() -> u32 {
    const pending = wit.source();
    const cancel = intrinsic.cancel.source();
    const outcomes = await intrinsic.task.scoped(wit.future_u32_read(move pending), trigger(), &cancel);
    var value: u32 = 0;
    var ok = true;
    match outcomes.0 {
        Result.Ok(answer) => { value = answer; }
        Result.Err(_) => { ok = false; }
    }
    match outcomes.1 { Result.Ok(sent) => { if sent != 1 { ok = false; } } Result.Err(_) => { ok = false; } }
    if !ok { return 0; }
    if wit.finish() != 1 { return 0; }
    const answer = wit.source_result(0);
    const answer_cancel = intrinsic.cancel.source();
    const answer_outcomes = await intrinsic.task.scoped(wit.future_result_u32_read(move answer), trigger_result(0), &answer_cancel);
    match answer_outcomes.0 {
        Result.Ok(payload) => { match payload { Result.Ok(number) => { if number != 40 { ok = false; } } Result.Err(_) => { ok = false; } } }
        Result.Err(_) => { ok = false; }
    }
    match answer_outcomes.1 { Result.Ok(sent) => { if sent != 1 { ok = false; } } Result.Err(_) => { ok = false; } }
    const error = wit.source_result(1);
    const error_cancel = intrinsic.cancel.source();
    const error_outcomes = await intrinsic.task.scoped(wit.future_result_u32_read(move error), trigger_result(1), &error_cancel);
    match error_outcomes.0 {
        Result.Ok(payload) => { match payload { Result.Err(code) => { if code != 7 { ok = false; } } Result.Ok(_) => { ok = false; } } }
        Result.Err(_) => { ok = false; }
    }
    match error_outcomes.1 { Result.Ok(sent) => { if sent != 1 { ok = false; } } Result.Err(_) => { ok = false; } }
    if !ok { return 0; }
    return value + 1;
}
");
    let artifact = trial.build("iteration");
    let peer = trial.0.join("peer");
    let wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(wit.join("app.wit"), "package demo:futures@0.1.0; world provider { export source: func() -> future<u32>; export trigger: func() -> u32; export finish: func() -> u32; export source-result: func(kind: u32) -> future<result<u32, u32>>; export trigger-result: func(kind: u32) -> u32; }").unwrap();
    let binding = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&wit)
        .args(["--world", "provider", "--out-dir"])
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        binding.status.success(),
        "{}",
        String::from_utf8_lossy(&binding.stderr)
    );
    std::fs::write(
        peer.join("provider.c"),
        r#"#include "provider.h"
#include <stdlib.h>
static provider_future_u32_writer_t writer;
static provider_future_result_u32_u32_writer_t result_writer;
static uint32_t value = 41;
static bool writing;
provider_future_u32_t exports_provider_source(void) {
  provider_future_u32_t reader = provider_future_u32_new(&writer);
  return reader;
}
uint32_t exports_provider_trigger(void) {
  provider_waitable_status_t status = provider_future_u32_write(writer, &value);
  if (status == PROVIDER_WAITABLE_STATUS_BLOCKED ||
      PROVIDER_WAITABLE_STATE(status) != PROVIDER_WAITABLE_COMPLETED) abort();
  writing = true;
  return 1;
}
uint32_t exports_provider_finish(void) {
  if (!writing) abort();
  provider_future_u32_drop_writable(writer);
  writing = false;
  return 1;
}
provider_future_result_u32_u32_t exports_provider_source_result(uint32_t kind) {
  if (kind > 1) abort();
  return provider_future_result_u32_u32_new(&result_writer);
}
uint32_t exports_provider_trigger_result(uint32_t kind) {
  provider_result_u32_u32_t result = {0};
  result.is_err = kind != 0;
  if (result.is_err) result.val.err = 7; else result.val.ok = 40;
  provider_waitable_status_t status = provider_future_result_u32_u32_write(result_writer, &result);
  if (status == PROVIDER_WAITABLE_STATUS_BLOCKED ||
      PROVIDER_WAITABLE_STATE(status) != PROVIDER_WAITABLE_COMPLETED) abort();
  provider_future_result_u32_u32_drop_writable(result_writer);
  return 1;
}
"#,
    )
    .unwrap();
    let peer_component = peer.join("provider.wasm");
    let compiled = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg("-I")
        .arg(&generated)
        .arg(peer.join("provider.c"))
        .arg(generated.join("provider.c"))
        .arg(generated.join("provider_component_type.o"))
        .arg("-o")
        .arg(&peer_component)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let composed = trial.0.join("composed.wasm");
    let plugged = Command::new(composer)
        .arg("plug")
        .arg(&artifact)
        .arg("--plug")
        .arg(&peer_component)
        .arg("-o")
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        plugged.status.success(),
        "{}",
        String::from_utf8_lossy(&plugged.stderr)
    );
    let run = Command::new(&tools.runtime)
        .args(["run", "--invoke", "run()"])
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");
}

#[test]
fn zeo_reads_partial_wit_byte_stream_from_an_independent_component() {
    let Some(composer) = crate::common::wasi::composer() else {
        return;
    };
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = std::fs::read_to_string(trial.0.join("package.toml")).unwrap();
    std::fs::write(
        trial.0.join("package.toml"),
        manifest.replace("wasi:cli/command@0.3.0", "demo:streams/hello@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(trial.0.join("wit/app.wit"), "package demo:streams@0.1.0; world hello { import source: func() -> stream<u8>; import trigger: func() -> u32; import finish: func() -> u32; import terminal: func() -> future<result<u32, u32>>; import trigger-terminal: func() -> u32; export run: async func() -> u32; }").unwrap();
    trial.source(
        r"use intrinsic;
use wit;
async fn trigger() -> Result<u32, u32> { return Result.Ok(wit.trigger()); }
async fn trigger_terminal() -> Result<u32, u32> { return Result.Ok(wit.trigger_terminal()); }
pub async fn run() -> u32 {
    var storage: [u8; 8] = [0; 8];
    var storage_b: [u8; 8] = [0; 8];
    var allocator = intrinsic.mem.fixed(&mut storage);
    var allocator_b = intrinsic.mem.fixed(&mut storage_b);
    defer intrinsic.mem.end(move allocator);
    defer intrinsic.mem.end(move allocator_b);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 8, 0);
    var buffer_b = intrinsic.mem.allocate_or_panic(&mut allocator_b, 8, 0);
    defer intrinsic.mem.release(move buffer);
    defer intrinsic.mem.release(move buffer_b);
    const stream = wit.source();
    const stream_b = wit.source();
    defer wit.stream_u8_drop(move stream);
    defer wit.stream_u8_drop(move stream_b);
    const cancel = intrinsic.cancel.source();
    const outcomes = await intrinsic.task.scoped(wit.stream_u8_read(&stream, intrinsic.mem.slice_mut(&mut buffer)), wit.stream_u8_read(&stream_b, intrinsic.mem.slice_mut(&mut buffer_b)), trigger(), &cancel);
    var valid = true;
    match outcomes.0 {
        Result.Ok(part) => { if part.count != 4 || part.eof { valid = false; } }
        Result.Err(_) => { valid = false; }
    }
    match outcomes.1 {
        Result.Ok(part) => { if part.count != 3 || part.eof { valid = false; } }
        Result.Err(_) => { valid = false; }
    }
    match outcomes.2 { Result.Ok(sent) => { if sent != 1 { valid = false; } } Result.Err(_) => { valid = false; } }
    if !valid { return 0; }
    { const bytes = intrinsic.mem.slice(&buffer); if bytes[0] != 1 || bytes[1] != 2 || bytes[2] != 3 || bytes[3] != 4 { return 0; } }
    { const bytes = intrinsic.mem.slice(&buffer_b); if bytes[0] != 5 || bytes[1] != 6 || bytes[2] != 7 { return 0; } }
    if wit.finish() != 1 { return 0; }
    match await wit.stream_u8_read(&stream, intrinsic.mem.slice_mut(&mut buffer)) {
        Result.Ok(part) => { if !part.eof || part.count != 0 { return 0; } }
        Result.Err(_) => { return 0; }
    }
    match await wit.stream_u8_read(&stream_b, intrinsic.mem.slice_mut(&mut buffer_b)) {
        Result.Ok(part) => { if !part.eof || part.count != 0 { return 0; } }
        Result.Err(_) => { return 0; }
    }
    const terminal = wit.terminal();
    const terminal_cancel = intrinsic.cancel.source();
    const outcome = await intrinsic.task.scoped(wit.future_result_u32_read(move terminal), trigger_terminal(), &terminal_cancel);
    var terminal_error = false;
    match outcome.0 {
        Result.Ok(result) => { match result { Result.Err(code) => { terminal_error = code == 7; } Result.Ok(_) => {} } }
        Result.Err(_) => {}
    }
    match outcome.1 { Result.Ok(sent) => { if sent != 1 { terminal_error = false; } } Result.Err(_) => { terminal_error = false; } }
    if terminal_error { return 42; }
    return 0;
}
",
    );
    let artifact = trial.build("iteration");
    let peer = trial.0.join("peer");
    let wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(wit.join("app.wit"), "package demo:streams@0.1.0; world provider { export source: func() -> stream<u8>; export trigger: func() -> u32; export finish: func() -> u32; export terminal: func() -> future<result<u32, u32>>; export trigger-terminal: func() -> u32; }").unwrap();
    let binding = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&wit)
        .args(["--world", "provider", "--out-dir"])
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        binding.status.success(),
        "{}",
        String::from_utf8_lossy(&binding.stderr)
    );
    std::fs::write(
        peer.join("provider.c"),
        r#"#include "provider.h"
#include <stdlib.h>
static provider_stream_u8_writer_t writer[2];
static provider_future_result_u32_u32_writer_t terminal_writer;
static uint8_t bytes[4] = { 1, 2, 3, 4 };
static uint8_t bytes_b[3] = { 5, 6, 7 };
static bool writing;
static uint32_t sources;
provider_stream_u8_t exports_provider_source(void) {
  if (sources >= 2) abort();
  return provider_stream_u8_new(&writer[sources++]);
}
uint32_t exports_provider_trigger(void) {
  if (sources != 2) abort();
  provider_waitable_status_t status = provider_stream_u8_write(writer[0], bytes, 4);
  if (status == PROVIDER_WAITABLE_STATUS_BLOCKED ||
      PROVIDER_WAITABLE_STATE(status) != PROVIDER_WAITABLE_COMPLETED ||
      PROVIDER_WAITABLE_COUNT(status) != 4) abort();
  status = provider_stream_u8_write(writer[1], bytes_b, 3);
  if (status == PROVIDER_WAITABLE_STATUS_BLOCKED ||
      PROVIDER_WAITABLE_STATE(status) != PROVIDER_WAITABLE_COMPLETED ||
      PROVIDER_WAITABLE_COUNT(status) != 3) abort();
  writing = true;
  return 1;
}
uint32_t exports_provider_finish(void) {
  if (!writing) abort();
  provider_stream_u8_drop_writable(writer[0]);
  provider_stream_u8_drop_writable(writer[1]);
  writing = false;
  return 1;
}
provider_future_result_u32_u32_t exports_provider_terminal(void) {
  return provider_future_result_u32_u32_new(&terminal_writer);
}
uint32_t exports_provider_trigger_terminal(void) {
  provider_result_u32_u32_t result = {0};
  result.is_err = true;
  result.val.err = 7;
  provider_waitable_status_t status = provider_future_result_u32_u32_write(terminal_writer, &result);
  if (status == PROVIDER_WAITABLE_STATUS_BLOCKED ||
      PROVIDER_WAITABLE_STATE(status) != PROVIDER_WAITABLE_COMPLETED) abort();
  provider_future_result_u32_u32_drop_writable(terminal_writer);
  return 1;
}
"#,
    )
    .unwrap();
    let peer_component = peer.join("provider.wasm");
    let compiled = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg("-I")
        .arg(&generated)
        .arg(peer.join("provider.c"))
        .arg(generated.join("provider.c"))
        .arg(generated.join("provider_component_type.o"))
        .arg("-o")
        .arg(&peer_component)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let composed = trial.0.join("composed.wasm");
    let plugged = Command::new(composer)
        .arg("plug")
        .arg(&artifact)
        .arg("--plug")
        .arg(&peer_component)
        .arg("-o")
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        plugged.status.success(),
        "{}",
        String::from_utf8_lossy(&plugged.stderr)
    );
    let run = Command::new(&tools.runtime)
        .args(["run", "--invoke", "run()"])
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");
}

#[test]
fn zeo_writes_a_wit_byte_stream_to_an_independent_component() {
    let Some(composer) = crate::common::wasi::composer() else {
        return;
    };
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = std::fs::read_to_string(trial.0.join("package.toml")).unwrap();
    std::fs::write(
        trial.0.join("package.toml"),
        manifest.replace("wasi:cli/command@0.3.0", "demo:streamwrite/hello@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(trial.0.join("wit/app.wit"), "package demo:streamwrite@0.1.0; world hello { import sink: func(input: stream<u8>) -> u32; import trigger: func() -> u32; import finish: func() -> u32; export run: async func() -> u32; }").unwrap();
    trial.source(
        r"use intrinsic;
use wit;
pub async fn run() -> u32 {
    var writer = wit.stream_u8_new();
    var valid = true;
    match wit.stream_u8_take_reader(&mut writer) {
        Result.Ok(reader) => { if wit.sink(move reader) != 1 { valid = false; } }
        Result.Err(_) => { valid = false; }
    }
    if valid && wit.trigger() != 1 { valid = false; }
    var storage: [u8; 4] = [0; 4];
    var allocator = intrinsic.mem.fixed(&mut storage);
    defer intrinsic.mem.end(move allocator);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 4, 0);
    defer intrinsic.mem.release(move buffer);
    { var bytes = intrinsic.mem.slice_mut(&mut buffer); bytes[0] = 5; bytes[1] = 6; bytes[2] = 7; bytes[3] = 8; }
    const sent = await wit.stream_u8_write(&writer, intrinsic.mem.slice(&buffer));
    wit.stream_u8_drop_writer(move writer);
    match sent { Result.Ok(count) => { if count != 4 { valid = false; } } Result.Err(_) => { valid = false; } }
    if wit.finish() != 1 { valid = false; }
    if !valid { return 0; }
    return 42;
}
",
    );
    let artifact = trial.build("iteration");
    let peer = trial.0.join("peer");
    let wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(wit.join("app.wit"), "package demo:streamwrite@0.1.0; world provider { export sink: func(input: stream<u8>) -> u32; export trigger: func() -> u32; export finish: func() -> u32; }").unwrap();
    let binding = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&wit)
        .args(["--world", "provider", "--out-dir"])
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        binding.status.success(),
        "{}",
        String::from_utf8_lossy(&binding.stderr)
    );
    std::fs::write(
        peer.join("provider.c"),
        r#"#include "provider.h"
#include <stdlib.h>
static provider_stream_u8_t reader;
static uint8_t bytes[8];
uint32_t exports_provider_sink(provider_stream_u8_t input) { reader = input; return 1; }
uint32_t exports_provider_trigger(void) {
  if (provider_stream_u8_read(reader, bytes, 8) != PROVIDER_WAITABLE_STATUS_BLOCKED) abort();
  return 1;
}
uint32_t exports_provider_finish(void) {
  if (bytes[0] != 5 || bytes[1] != 6 || bytes[2] != 7 || bytes[3] != 8) abort();
  provider_waitable_status_t status = provider_stream_u8_cancel_read(reader);
  if (PROVIDER_WAITABLE_STATE(status) != PROVIDER_WAITABLE_DROPPED ||
      PROVIDER_WAITABLE_COUNT(status) != 4) abort();
  provider_stream_u8_drop_readable(reader);
  return 1;
}
"#,
    )
    .unwrap();
    let peer_component = peer.join("provider.wasm");
    let compiled = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg("-I")
        .arg(&generated)
        .arg(peer.join("provider.c"))
        .arg(generated.join("provider.c"))
        .arg(generated.join("provider_component_type.o"))
        .arg("-o")
        .arg(&peer_component)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let composed = trial.0.join("composed.wasm");
    let plugged = Command::new(composer)
        .arg("plug")
        .arg(&artifact)
        .arg("--plug")
        .arg(&peer_component)
        .arg("-o")
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        plugged.status.success(),
        "{}",
        String::from_utf8_lossy(&plugged.stderr)
    );
    let run = Command::new(&tools.runtime)
        .args(["run", "--invoke", "run()"])
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");
}

#[test]
fn host_cancels_a_pending_zeo_wit_byte_stream_read() {
    let Some(composer) = crate::common::wasi::composer() else {
        return;
    };
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = std::fs::read_to_string(trial.0.join("package.toml")).unwrap();
    std::fs::write(
        trial.0.join("package.toml"),
        manifest.replace("wasi:cli/command@0.3.0", "demo:streamcancel/hello@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(trial.0.join("wit/app.wit"), "package demo:streamcancel@0.1.0; world hello { import source: func() -> stream<u8>; import ack: func() -> u32; import count: func() -> u32; export run: async func() -> u32; export acks: func() -> u32; }").unwrap();
    trial.source(
        r"use intrinsic;
use wit;
pub async fn run() -> u32 {
    var storage: [u8; 8] = [0; 8];
    var allocator = intrinsic.mem.fixed(&mut storage);
    defer intrinsic.mem.end(move allocator);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 8, 0);
    defer intrinsic.mem.release(move buffer);
    const stream = wit.source();
    defer wit.stream_u8_drop(move stream);
    match await wit.stream_u8_read(&stream, intrinsic.mem.slice_mut(&mut buffer)) {
        Result.Err(error) => { match error { wit.WitStreamError.Cancelled => { return wit.ack(); } } }
        _ => { return 0; }
    }
}
pub fn acks() -> u32 { return wit.count(); }
",
    );
    let guest = trial.build("iteration");
    let peer = trial.0.join("peer");
    std::fs::create_dir_all(&peer).unwrap();

    let provider = peer.join("provider");
    let provider_wit = provider.join("wit");
    let provider_generated = provider.join("generated");
    std::fs::create_dir_all(&provider_wit).unwrap();
    std::fs::create_dir_all(&provider_generated).unwrap();
    std::fs::write(provider_wit.join("app.wit"), "package demo:streamcancel@0.1.0; world provider { export source: func() -> stream<u8>; export ack: func() -> u32; export count: func() -> u32; }").unwrap();
    let binding = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&provider_wit)
        .args(["--world", "provider", "--out-dir"])
        .arg(&provider_generated)
        .output()
        .unwrap();
    assert!(
        binding.status.success(),
        "{}",
        String::from_utf8_lossy(&binding.stderr)
    );
    std::fs::write(
        provider.join("provider.c"),
        r#"#include "provider.h"
#include <stdlib.h>
static provider_stream_u8_writer_t writer;
static uint32_t acks;
provider_stream_u8_t exports_provider_source(void) { return provider_stream_u8_new(&writer); }
uint32_t exports_provider_ack(void) { provider_stream_u8_drop_writable(writer); return ++acks; }
uint32_t exports_provider_count(void) { return acks; }
"#,
    )
    .unwrap();
    let provider_component = provider.join("provider.wasm");
    let compiled = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg("-I")
        .arg(&provider_generated)
        .arg(provider.join("provider.c"))
        .arg(provider_generated.join("provider.c"))
        .arg(provider_generated.join("provider_component_type.o"))
        .arg("-o")
        .arg(&provider_component)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let guest_with_provider = trial.0.join("guest-with-provider.wasm");
    let plugged = Command::new(&composer)
        .arg("plug")
        .arg(&guest)
        .arg("--plug")
        .arg(&provider_component)
        .arg("-o")
        .arg(&guest_with_provider)
        .output()
        .unwrap();
    assert!(
        plugged.status.success(),
        "{}",
        String::from_utf8_lossy(&plugged.stderr)
    );

    let consumer = peer.join("consumer");
    let consumer_wit = consumer.join("wit");
    let consumer_generated = consumer.join("generated");
    std::fs::create_dir_all(&consumer_wit).unwrap();
    std::fs::create_dir_all(&consumer_generated).unwrap();
    std::fs::write(consumer_wit.join("app.wit"), "package demo:streamcancel@0.1.0; world consumer { import run: async func() -> u32; import acks: func() -> u32; export check: async func() -> u32; }").unwrap();
    let binding = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&consumer_wit)
        .args(["--world", "consumer", "--out-dir"])
        .arg(&consumer_generated)
        .output()
        .unwrap();
    assert!(
        binding.status.success(),
        "{}",
        String::from_utf8_lossy(&binding.stderr)
    );
    std::fs::write(
        consumer.join("consumer.c"),
        r#"#include "consumer.h"
#include <stdlib.h>
static consumer_waitable_set_t set;
static consumer_subtask_t task;
static uint32_t result;
consumer_callback_code_t exports_consumer_check(void) {
  consumer_subtask_status_t status = consumer_run(&result);
  if (CONSUMER_SUBTASK_STATE(status) != CONSUMER_SUBTASK_STARTED) abort();
  task = CONSUMER_SUBTASK_HANDLE(status);
  status = consumer_subtask_cancel(task);
  if (CONSUMER_SUBTASK_STATE(status) == CONSUMER_SUBTASK_RETURNED_CANCELLED) {
    consumer_subtask_drop(task);
    exports_consumer_check_return(consumer_acks() == 1 ? 42 : 0);
    return CONSUMER_CALLBACK_CODE_EXIT;
  }
  if (CONSUMER_SUBTASK_STATE(status) != CONSUMER_SUBTASK_STARTED_CANCELLED) abort();
  set = consumer_waitable_set_new();
  consumer_waitable_join(task, set);
  return CONSUMER_CALLBACK_CODE_WAIT(set);
}
consumer_callback_code_t exports_consumer_check_callback(consumer_event_t *event) {
  if (event->event != CONSUMER_EVENT_SUBTASK || event->waitable != task ||
      CONSUMER_SUBTASK_STATE(event->code) != CONSUMER_SUBTASK_RETURNED_CANCELLED) abort();
  consumer_subtask_drop(task);
  consumer_waitable_set_drop(set);
  exports_consumer_check_return(consumer_acks() == 1 ? 42 : 0);
  return CONSUMER_CALLBACK_CODE_EXIT;
}
"#,
    )
    .unwrap();
    let consumer_component = consumer.join("consumer.wasm");
    let compiled = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg("-I")
        .arg(&consumer_generated)
        .arg(consumer.join("consumer.c"))
        .arg(consumer_generated.join("consumer.c"))
        .arg(consumer_generated.join("consumer_component_type.o"))
        .arg("-o")
        .arg(&consumer_component)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let composed = trial.0.join("composed.wasm");
    let plugged = Command::new(composer)
        .arg("plug")
        .arg(&consumer_component)
        .arg("--plug")
        .arg(&guest_with_provider)
        .arg("-o")
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        plugged.status.success(),
        "{}",
        String::from_utf8_lossy(&plugged.stderr)
    );
    let run = Command::new(&tools.runtime)
        .args(["run", "--invoke", "check()"])
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");
}
