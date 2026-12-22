use crate::common;
use crate::common::wasi::{Trial, installed_tools};
use std::process::Command;

#[test]
fn wasi_host_drives_async_export_callback() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let wit = trial.0.join("wit");
    let generated = trial.0.join("generated");
    std::fs::create_dir_all(&wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(
        wit.join("app.wit"),
        "package demo:asynctest@0.1.0; world app { export run: async func() -> s32; }",
    )
    .unwrap();
    let bindings = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&wit)
        .args(["--world", "app", "--out-dir"])
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        bindings.status.success(),
        "{}",
        String::from_utf8_lossy(&bindings.stderr)
    );
    std::fs::write(
        trial.0.join("async.c"),
        r#"#include "app.h"
#include <wasi/__generated_wasip3.h>
#include <stdlib.h>

static app_waitable_set_t set;
static wasip3_subtask_t timer;

app_callback_code_t exports_app_run(void) {
    set = app_waitable_set_new();
    wasip3_subtask_status_t status = monotonic_clock_wait_for(1000000);
    if (WASIP3_SUBTASK_STATE(status) == WASIP3_SUBTASK_RETURNED) {
        app_waitable_set_drop(set);
        exports_app_run_return(42);
        return APP_CALLBACK_CODE_EXIT;
    }
    if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort();
    timer = WASIP3_SUBTASK_HANDLE(status);
    app_waitable_join(timer, set);
    return APP_CALLBACK_CODE_WAIT(set);
}

app_callback_code_t exports_app_run_callback(app_event_t *event) {
    if (event->event != APP_EVENT_SUBTASK || event->waitable != timer) abort();
    app_subtask_drop(timer);
    app_waitable_set_drop(set);
    exports_app_run_return(42);
    return APP_CALLBACK_CODE_EXIT;
}
"#,
    )
    .unwrap();
    let artifact = trial.0.join("async.wasm");
    let linked = Command::new(&tools.sdk)
        .current_dir(&trial.0)
        .args(["--target=wasm32-wasip3", "-std=c17", "-mexec-model=reactor"])
        .arg("-I")
        .arg(&generated)
        .arg(trial.0.join("async.c"))
        .arg(generated.join("app.c"))
        .arg(generated.join("app_component_type.o"))
        .arg("-o")
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(
        linked.status.success(),
        "{}",
        String::from_utf8_lossy(&linked.stderr)
    );
    let validated = Command::new(&tools.validator)
        .arg("validate")
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(
        validated.status.success(),
        "{}",
        String::from_utf8_lossy(&validated.stderr)
    );
    let run = Command::new(&tools.runtime)
        .args(["run", "--invoke", "run()"])
        .arg(&artifact)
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
fn zeo_async_scalar_export_uses_host_callback() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = std::fs::read_to_string(trial.0.join("package.toml")).unwrap();
    std::fs::write(
        trial.0.join("package.toml"),
        manifest.replace("wasi:cli/command@0.3.0", "demo:asynctest/hello@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/app.wit"),
        "package demo:asynctest@0.1.0; world hello { export run: async func(value: u32) -> u32; }",
    )
    .unwrap();
    trial.source("use intrinsic; pub async fn run(value: u32) -> u32 { await intrinsic.task.suspend(); return value + 2; }");
    let artifact = trial.build("iteration");
    let run = Command::new(&tools.runtime)
        .args(["run", "--invoke", "run(40)"])
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");

    if let Some(composer) = crate::common::wasi::composer() {
        let peer = trial.0.join("peer");
        let peer_wit = peer.join("wit");
        let generated = peer.join("generated");
        std::fs::create_dir_all(&peer_wit).unwrap();
        std::fs::create_dir_all(&generated).unwrap();
        std::fs::write(peer_wit.join("app.wit"), "package demo:asynctest@0.1.0; world consumer { import run: async func(value: u32) -> u32; export check: async func() -> u32; }").unwrap();
        let binding = Command::new(&tools.bindgen)
            .arg("c")
            .arg(&peer_wit)
            .args(["--world", "consumer", "--out-dir"])
            .arg(&generated)
            .output()
            .unwrap();
        assert!(
            binding.status.success(),
            "{}",
            String::from_utf8_lossy(&binding.stderr)
        );
        std::fs::write(peer.join("consumer.c"), "#include \"consumer.h\"\n#include <stdlib.h>\nstatic consumer_waitable_set_t set; static consumer_subtask_t task; static uint32_t result;\nconsumer_callback_code_t exports_consumer_check(void) { consumer_subtask_status_t status = consumer_run(40, &result); if (CONSUMER_SUBTASK_STATE(status) == CONSUMER_SUBTASK_RETURNED) { exports_consumer_check_return(result); return CONSUMER_CALLBACK_CODE_EXIT; } if (CONSUMER_SUBTASK_STATE(status) != CONSUMER_SUBTASK_STARTED) abort(); task = CONSUMER_SUBTASK_HANDLE(status); set = consumer_waitable_set_new(); consumer_waitable_join(task, set); return CONSUMER_CALLBACK_CODE_WAIT(set); }\nconsumer_callback_code_t exports_consumer_check_callback(consumer_event_t *event) { if (event->event != CONSUMER_EVENT_SUBTASK || event->waitable != task) abort(); consumer_subtask_drop(task); consumer_waitable_set_drop(set); exports_consumer_check_return(result); return CONSUMER_CALLBACK_CODE_EXIT; }\n").unwrap();
        let peer_component = peer.join("consumer.wasm");
        let compiled = Command::new(&tools.sdk)
            .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
            .arg("-I")
            .arg(&generated)
            .arg(peer.join("consumer.c"))
            .arg(generated.join("consumer.c"))
            .arg(generated.join("consumer_component_type.o"))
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
            .arg(&peer_component)
            .arg("--plug")
            .arg(&artifact)
            .arg("-o")
            .arg(&composed)
            .output()
            .unwrap();
        assert!(
            plugged.status.success(),
            "{}",
            String::from_utf8_lossy(&plugged.stderr)
        );
        let checked = Command::new(&tools.runtime)
            .args(["run", "--invoke", "check()"])
            .arg(&composed)
            .output()
            .unwrap();
        assert!(
            checked.status.success(),
            "{}",
            String::from_utf8_lossy(&checked.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&checked.stdout).trim(), "42");
    }

    trial.source("pub fn run(value: u32) -> u32 { return value + 2; }");
    let mismatch = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["build", "--profile", "iteration"])
        .output()
        .unwrap();
    assert!(!mismatch.status.success());
    let diagnostic = String::from_utf8_lossy(&mismatch.stderr);
    assert!(
        diagnostic.contains("expects a public async fn run"),
        "{diagnostic}"
    );
    assert!(
        diagnostic.contains("WIT contract declared here"),
        "{diagnostic}"
    );
}

#[test]
fn zeo_async_named_interface_export_uses_host_callback() {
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
        manifest.replace("wasi:cli/command@0.3.0", "demo:service/hello@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(trial.0.join("wit/app.wit"), "package demo:service@0.1.0; interface handler { ping: async func(value: u32) -> u32; } world hello { export handler; }").unwrap();
    trial.source("use intrinsic; pub async fn handler_ping(value: u32) -> u32 { await intrinsic.task.suspend(); return value + 2; }");
    let guest = trial.build("iteration");
    let peer = trial.0.join("peer");
    let wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(wit.join("app.wit"), "package demo:service@0.1.0; interface handler { ping: async func(value: u32) -> u32; } world consumer { import handler; export check: async func() -> u32; }").unwrap();
    let binding = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&wit)
        .args(["--world", "consumer", "--out-dir"])
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        binding.status.success(),
        "{}",
        String::from_utf8_lossy(&binding.stderr)
    );
    std::fs::write(
        peer.join("consumer.c"),
        r#"#include "consumer.h"
#include <stdlib.h>
static consumer_waitable_set_t set;
static consumer_subtask_t task;
static uint32_t result;
consumer_callback_code_t exports_consumer_check(void) {
  consumer_subtask_status_t status = demo_service_handler_ping(40, &result);
  if (CONSUMER_SUBTASK_STATE(status) == CONSUMER_SUBTASK_RETURNED) {
    exports_consumer_check_return(result);
    return CONSUMER_CALLBACK_CODE_EXIT;
  }
  if (CONSUMER_SUBTASK_STATE(status) != CONSUMER_SUBTASK_STARTED) abort();
  task = CONSUMER_SUBTASK_HANDLE(status);
  set = consumer_waitable_set_new();
  consumer_waitable_join(task, set);
  return CONSUMER_CALLBACK_CODE_WAIT(set);
}
consumer_callback_code_t exports_consumer_check_callback(consumer_event_t *event) {
  if (event->event != CONSUMER_EVENT_SUBTASK || event->waitable != task) abort();
  consumer_subtask_drop(task);
  consumer_waitable_set_drop(set);
  exports_consumer_check_return(result);
  return CONSUMER_CALLBACK_CODE_EXIT;
}
"#,
    )
    .unwrap();
    let peer_component = peer.join("consumer.wasm");
    let compiled = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg("-I")
        .arg(&generated)
        .arg(peer.join("consumer.c"))
        .arg(generated.join("consumer.c"))
        .arg(generated.join("consumer_component_type.o"))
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
        .arg(&peer_component)
        .arg("--plug")
        .arg(&guest)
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

#[test]
fn zeo_async_named_interface_export_returns_result_values() {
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
        manifest.replace("wasi:cli/command@0.3.0", "demo:asyncresult/hello@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(trial.0.join("wit/app.wit"), "package demo:asyncresult@0.1.0; interface handler { ping: async func(value: u32) -> result<u32, u32>; } world hello { export handler; }").unwrap();
    trial.source("use intrinsic; pub async fn handler_ping(value: u32) -> Result<u32, u32> { await intrinsic.task.suspend(); if value == 0 { return Result.Err(7); } return Result.Ok(value + 2); }");
    let guest = trial.build("iteration");
    let peer = trial.0.join("peer");
    let wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(wit.join("app.wit"), "package demo:asyncresult@0.1.0; interface handler { ping: async func(value: u32) -> result<u32, u32>; } world consumer { import handler; export check: async func() -> u32; }").unwrap();
    let binding = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&wit)
        .args(["--world", "consumer", "--out-dir"])
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        binding.status.success(),
        "{}",
        String::from_utf8_lossy(&binding.stderr)
    );
    std::fs::write(peer.join("consumer.c"), r#"#include "consumer.h"
#include <stdlib.h>
static consumer_waitable_set_t set;
static consumer_subtask_t first, second;
static demo_asyncresult_handler_result_u32_u32_t ok, err;
static bool first_done, second_done;
consumer_callback_code_t exports_consumer_check(void) {
  consumer_subtask_status_t a = demo_asyncresult_handler_ping(40, &ok);
  consumer_subtask_status_t b = demo_asyncresult_handler_ping(0, &err);
  if (CONSUMER_SUBTASK_STATE(a) != CONSUMER_SUBTASK_STARTED ||
      CONSUMER_SUBTASK_STATE(b) != CONSUMER_SUBTASK_STARTED) abort();
  first = CONSUMER_SUBTASK_HANDLE(a);
  second = CONSUMER_SUBTASK_HANDLE(b);
  set = consumer_waitable_set_new();
  consumer_waitable_join(first, set);
  consumer_waitable_join(second, set);
  return CONSUMER_CALLBACK_CODE_WAIT(set);
}
consumer_callback_code_t exports_consumer_check_callback(consumer_event_t *event) {
  if (event->event != CONSUMER_EVENT_SUBTASK) abort();
  if (event->waitable == first) { if (first_done) abort(); first_done = true; consumer_subtask_drop(first); }
  else if (event->waitable == second) { if (second_done) abort(); second_done = true; consumer_subtask_drop(second); }
  else abort();
  if (!first_done || !second_done) return CONSUMER_CALLBACK_CODE_WAIT(set);
  consumer_waitable_set_drop(set);
  exports_consumer_check_return(!ok.is_err && ok.val.ok == 42 && err.is_err && err.val.err == 7 ? 42 : 0);
  return CONSUMER_CALLBACK_CODE_EXIT;
}
"#).unwrap();
    let peer_component = peer.join("consumer.wasm");
    let compiled = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg("-I")
        .arg(&generated)
        .arg(peer.join("consumer.c"))
        .arg(generated.join("consumer.c"))
        .arg(generated.join("consumer_component_type.o"))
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
        .arg(&peer_component)
        .arg("--plug")
        .arg(&guest)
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

#[test]
fn async_wit_export_releases_owned_resource_after_success_and_cancellation() {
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
        format!(
            "wasi-sources = ['src/native/counter.c']\n{}",
            manifest.replace("wasi:cli/command@0.3.0", "demo:resourceasync/hello@0.1.0")
        ),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("src/native")).unwrap();
    std::fs::write(trial.0.join("src/native/counter.c"), "#include <stdint.h>\nstatic uint32_t drops;\nvoid resource_drop_record(uint32_t id) { if (id == 40 || id == 50) ++drops; }\nuint32_t resource_drop_count(void) { return drops; }\n").unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(trial.0.join("wit/app.wit"), "package demo:resourceasync@0.1.0; interface handles { resource file { constructor(id: u32); } accept: async func(value: file) -> u32; drops: func() -> u32; } world hello { export handles; }").unwrap();
    trial.source("use intrinsic; extern C fn resource_drop_record(id: u32) -> void; extern C fn resource_drop_count() -> u32; pub resource struct HandlesFile { id: u32 } pub fn handles_file_new(id: u32) -> HandlesFile { return HandlesFile { id: id }; } pub fn handles_file_destructor(value: HandlesFile) -> void { const id = value.id; unsafe { intrinsic.ownership.assume_released(move value); resource_drop_record(id); } } pub async fn handles_accept(value: HandlesFile) -> u32 { const id = value.id; defer handles_file_destructor(move value); await intrinsic.task.suspend(); return id + 2; } pub fn handles_drops() -> u32 { unsafe { return resource_drop_count(); } }");
    let guest = trial.build("iteration");
    let peer = trial.0.join("peer");
    let wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(wit.join("app.wit"), "package demo:resourceasync@0.1.0; interface handles { resource file { constructor(id: u32); } accept: async func(value: file) -> u32; drops: func() -> u32; } world consumer { import handles; export check: async func() -> u32; }").unwrap();
    let binding = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&wit)
        .args(["--world", "consumer", "--out-dir"])
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        binding.status.success(),
        "{}",
        String::from_utf8_lossy(&binding.stderr)
    );
    std::fs::write(peer.join("consumer.c"), r#"#include "consumer.h"
#include <stdlib.h>
static consumer_waitable_set_t set;
static consumer_subtask_t first, second;
static uint32_t first_result, second_result;
static bool first_done, second_done;
consumer_callback_code_t exports_consumer_check(void) {
  demo_resourceasync_handles_own_file_t a = demo_resourceasync_handles_constructor_file(40);
  demo_resourceasync_handles_own_file_t b = demo_resourceasync_handles_constructor_file(50);
  consumer_subtask_status_t x = demo_resourceasync_handles_accept(a, &first_result);
  consumer_subtask_status_t y = demo_resourceasync_handles_accept(b, &second_result);
  if (CONSUMER_SUBTASK_STATE(x) != CONSUMER_SUBTASK_STARTED ||
      CONSUMER_SUBTASK_STATE(y) != CONSUMER_SUBTASK_STARTED) abort();
  first = CONSUMER_SUBTASK_HANDLE(x);
  second = CONSUMER_SUBTASK_HANDLE(y);
  set = consumer_waitable_set_new();
  consumer_waitable_join(first, set);
  y = consumer_subtask_cancel(second);
  if (CONSUMER_SUBTASK_STATE(y) == CONSUMER_SUBTASK_RETURNED_CANCELLED) {
    consumer_subtask_drop(second); second_done = true;
  } else if (CONSUMER_SUBTASK_STATE(y) == CONSUMER_SUBTASK_STARTED_CANCELLED) {
    consumer_waitable_join(second, set);
  } else abort();
  return CONSUMER_CALLBACK_CODE_WAIT(set);
}
consumer_callback_code_t exports_consumer_check_callback(consumer_event_t *event) {
  if (event->event != CONSUMER_EVENT_SUBTASK) abort();
  if (event->waitable == first) { if (first_done) abort(); first_done = true; consumer_subtask_drop(first); }
  else if (event->waitable == second) { if (second_done) abort(); second_done = true; consumer_subtask_drop(second); }
  else abort();
  if (!first_done || !second_done) return CONSUMER_CALLBACK_CODE_WAIT(set);
  consumer_waitable_set_drop(set);
  exports_consumer_check_return(first_result == 42 && demo_resourceasync_handles_drops() == 2 ? 42 : 0);
  return CONSUMER_CALLBACK_CODE_EXIT;
}
"#).unwrap();
    let peer_component = peer.join("consumer.wasm");
    let compiled = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg("-I")
        .arg(&generated)
        .arg(peer.join("consumer.c"))
        .arg(generated.join("consumer.c"))
        .arg(generated.join("consumer_component_type.o"))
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
        .arg(&peer_component)
        .arg("--plug")
        .arg(&guest)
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

#[test]
fn async_wit_export_returns_owned_resource_and_error() {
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
        format!(
            "wasi-sources = ['src/native/counter.c']\n{}",
            manifest.replace("wasi:cli/command@0.3.0", "demo:asyncopen/hello@0.1.0")
        ),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("src/native")).unwrap();
    std::fs::write(trial.0.join("src/native/counter.c"), "#include <stdint.h>\n#include <stdlib.h>\nstatic uint32_t drops;\nvoid resource_drop_record(uint32_t id) { if (id != 42) abort(); ++drops; }\nuint32_t resource_drop_count(void) { return drops; }\n").unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(trial.0.join("wit/app.wit"), "package demo:asyncopen@0.1.0; interface handles { resource file { constructor(id: u32); } open: async func(id: u32) -> result<file, u32>; drops: func() -> u32; } world hello { export handles; }").unwrap();
    trial.source("use intrinsic; extern C fn resource_drop_record(id: u32) -> void; extern C fn resource_drop_count() -> u32; pub resource struct HandlesFile { id: u32 } pub fn handles_file_new(id: u32) -> HandlesFile { return HandlesFile { id: id }; } pub fn handles_file_destructor(value: HandlesFile) -> void { const id = value.id; unsafe { intrinsic.ownership.assume_released(move value); resource_drop_record(id); } } pub async fn handles_open(id: u32) -> Result<HandlesFile, u32> { await intrinsic.task.suspend(); if id == 0 { return Result.Err(7); } return Result.Ok(handles_file_new(id)); } pub fn handles_drops() -> u32 { unsafe { return resource_drop_count(); } }");
    let guest = trial.build("iteration");
    let peer = trial.0.join("peer");
    let wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(wit.join("app.wit"), "package demo:asyncopen@0.1.0; interface handles { resource file { constructor(id: u32); } open: async func(id: u32) -> result<file, u32>; drops: func() -> u32; } world consumer { import handles; export check: async func() -> u32; }").unwrap();
    let binding = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&wit)
        .args(["--world", "consumer", "--out-dir"])
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        binding.status.success(),
        "{}",
        String::from_utf8_lossy(&binding.stderr)
    );
    std::fs::write(peer.join("consumer.c"), r#"#include "consumer.h"
#include <stdlib.h>
static consumer_waitable_set_t set;
static consumer_subtask_t first, second;
static demo_asyncopen_handles_result_own_file_u32_t ok, err;
static bool first_done, second_done;
consumer_callback_code_t exports_consumer_check(void) {
  consumer_subtask_status_t a = demo_asyncopen_handles_open(42, &ok);
  consumer_subtask_status_t b = demo_asyncopen_handles_open(0, &err);
  if (CONSUMER_SUBTASK_STATE(a) != CONSUMER_SUBTASK_STARTED ||
      CONSUMER_SUBTASK_STATE(b) != CONSUMER_SUBTASK_STARTED) abort();
  first = CONSUMER_SUBTASK_HANDLE(a);
  second = CONSUMER_SUBTASK_HANDLE(b);
  set = consumer_waitable_set_new();
  consumer_waitable_join(first, set);
  consumer_waitable_join(second, set);
  return CONSUMER_CALLBACK_CODE_WAIT(set);
}
consumer_callback_code_t exports_consumer_check_callback(consumer_event_t *event) {
  if (event->event != CONSUMER_EVENT_SUBTASK) abort();
  if (event->waitable == first) { if (first_done) abort(); first_done = true; consumer_subtask_drop(first); }
  else if (event->waitable == second) { if (second_done) abort(); second_done = true; consumer_subtask_drop(second); }
  else abort();
  if (!first_done || !second_done) return CONSUMER_CALLBACK_CODE_WAIT(set);
  consumer_waitable_set_drop(set);
  if (ok.is_err || !err.is_err || err.val.err != 7) abort();
  demo_asyncopen_handles_file_drop_own(ok.val.ok);
  exports_consumer_check_return(demo_asyncopen_handles_drops() == 1 ? 42 : 0);
  return CONSUMER_CALLBACK_CODE_EXIT;
}
"#).unwrap();
    let peer_component = peer.join("consumer.wasm");
    let compiled = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg("-I")
        .arg(&generated)
        .arg(peer.join("consumer.c"))
        .arg(generated.join("consumer.c"))
        .arg(generated.join("consumer_component_type.o"))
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
        .arg(&peer_component)
        .arg("--plug")
        .arg(&guest)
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

#[test]
fn zeo_async_export_waits_for_registered_native_subtask() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = std::fs::read_to_string(trial.0.join("package.toml")).unwrap();
    std::fs::write(
        trial.0.join("package.toml"),
        format!(
            "wasi-sources = ['src/native/wait.c']\n{}",
            manifest.replace("wasi:cli/command@0.3.0", "demo:wait/hello@0.1.0")
        ),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("src/native")).unwrap();
    std::fs::write(
        trial.0.join("src/native/wait.c"),
        r"#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <wasi/__generated_wasip3.h>
extern bool zeo_wit_register_waitable(uint32_t, uint32_t, void (*)(void *, uint32_t), void (*)(void *), void *);
extern void zeo_wit_unregister_waitable(uint32_t);
extern void zeo_wit_detach_waitable(uint32_t);
extern void zeo_wit_rejoin_waitable(uint32_t);
typedef struct { wasip3_subtask_t task; uint32_t callbacks; } NativeWait;
static void completed(void *context, uint32_t code) {
    NativeWait *wait = context;
    if (code != WASIP3_SUBTASK_RETURNED && code != WASIP3_SUBTASK_RETURNED_CANCELLED) abort();
    ++wait->callbacks;
}
void *native_wait_start(void) {
    NativeWait *wait = calloc(1, sizeof(*wait));
    if (!wait) abort();
    wasip3_subtask_status_t status = monotonic_clock_wait_for(30000000);
    if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort();
    wait->task = WASIP3_SUBTASK_HANDLE(status);
    if (!zeo_wit_register_waitable(wait->task, WASIP3_EVENT_SUBTASK, completed, NULL, wait)) abort();
    return wait;
}
bool native_wait_done(void *raw) { return ((NativeWait *)raw)->callbacks != 0; }
void native_wait_cancel(void *raw) {
    NativeWait *wait = raw;
    zeo_wit_detach_waitable(wait->task);
    wasip3_subtask_status_t status = wasip3_subtask_cancel(wait->task);
    switch (WASIP3_SUBTASK_STATE(status)) {
        case WASIP3_SUBTASK_RETURNED:
        case WASIP3_SUBTASK_RETURNED_CANCELLED: ++wait->callbacks; break;
        case WASIP3_SUBTASK_STARTED_CANCELLED:
            zeo_wit_rejoin_waitable(wait->task); break;
        default: abort();
    }
}
uint32_t native_wait_release(void *raw) {
    NativeWait *wait = raw;
    zeo_wit_unregister_waitable(wait->task);
    wasip3_subtask_drop(wait->task);
    uint32_t count = wait->callbacks;
    free(wait);
    return count;
}
",
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/app.wit"),
        "package demo:wait@0.1.0; world hello { export run: async func() -> u32; export cancel: async func() -> u32; }",
    )
    .unwrap();
    trial.source("use intrinsic; extern C fn native_wait_start() -> RawPointer; extern C fn native_wait_done(wait: RawPointer) -> bool; extern C fn native_wait_cancel(wait: RawPointer) -> void; extern C fn native_wait_release(wait: RawPointer) -> u32; fn start() -> RawPointer { unsafe { return native_wait_start(); } } fn done(wait: RawPointer) -> bool { unsafe { return native_wait_done(wait); } } fn cancel_wait(wait: RawPointer) -> void { unsafe { native_wait_cancel(wait); } } fn release(wait: RawPointer) -> u32 { unsafe { return native_wait_release(wait); } } pub async fn run() -> u32 { const wait = start(); while !done(wait) { await intrinsic.task.suspend(); } return release(wait) + 41; } pub async fn cancel() -> u32 { const wait = start(); cancel_wait(wait); while !done(wait) { await intrinsic.task.suspend(); } return release(wait) + 41; }");
    let artifact = trial.build("iteration");
    let run = Command::new(&tools.runtime)
        .args(["run", "--invoke", "run()"])
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");
    let cancelled = Command::new(&tools.runtime)
        .args(["run", "--invoke", "cancel()"])
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(
        cancelled.status.success(),
        "{}",
        String::from_utf8_lossy(&cancelled.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&cancelled.stdout).trim(), "42");
}
