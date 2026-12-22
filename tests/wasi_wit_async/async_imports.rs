use crate::common::wasi::{Trial, installed_tools};
use std::process::Command;

#[test]
fn concurrent_async_exports_cancel_independently() {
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
            manifest.replace("wasi:cli/command@0.3.0", "demo:asynctest/hello@0.1.0")
        ),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("src/native")).unwrap();
    std::fs::write(
        trial.0.join("src/native/counter.c"),
        r"#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <wasi/__generated_wasip3.h>
extern bool zeo_wit_register_waitable(uint32_t, uint32_t, void (*)(void *, uint32_t), void (*)(void *), void *);
extern void zeo_wit_unregister_waitable(uint32_t);
extern void zeo_wit_detach_waitable(uint32_t);
extern void zeo_wit_rejoin_waitable(uint32_t);
typedef struct { wasip3_subtask_t task; bool registered; bool done; } NativeWait;
static uint32_t drops[2], cancels;
void record_drop(uint32_t id) { if (id == 40) ++drops[0]; else if (id == 50) ++drops[1]; else abort(); }
uint32_t count_drops(uint32_t id) { if (id == 40) return drops[0]; if (id == 50) return drops[1]; abort(); }
uint32_t count_cancels(void) { return cancels; }
static void complete(void *raw, uint32_t code) {
  NativeWait *wait = raw;
  if (code != WASIP3_SUBTASK_RETURNED_CANCELLED) abort();
  wait->done = true;
}
static void cancel(void *raw) {
  NativeWait *wait = raw;
  ++cancels;
  zeo_wit_detach_waitable(wait->task);
  wasip3_subtask_status_t status = wasip3_subtask_cancel(wait->task);
  switch (WASIP3_SUBTASK_STATE(status)) {
    case WASIP3_SUBTASK_RETURNED:
    case WASIP3_SUBTASK_RETURNED_CANCELLED:
      zeo_wit_unregister_waitable(wait->task);
      wait->registered = false;
      wait->done = true;
      break;
    case WASIP3_SUBTASK_STARTED_CANCELLED:
      zeo_wit_rejoin_waitable(wait->task);
      break;
    default: abort();
  }
}
void *native_wait_start(void) {
  NativeWait *wait = calloc(1, sizeof(*wait));
  if (!wait) abort();
  wasip3_subtask_status_t status = monotonic_clock_wait_for(10000000000ULL);
  if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort();
  wait->task = WASIP3_SUBTASK_HANDLE(status);
  wait->registered = zeo_wit_register_waitable(wait->task, WASIP3_EVENT_SUBTASK, complete, cancel, wait);
  if (!wait->registered) abort();
  return wait;
}
bool native_wait_done(void *raw) { return ((NativeWait *)raw)->done; }
void native_wait_release(void *raw) {
  NativeWait *wait = raw;
  if (!wait->done) abort();
  if (wait->registered) zeo_wit_unregister_waitable(wait->task);
  wasip3_subtask_drop(wait->task);
  free(wait);
}
",
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/app.wit"),
        "package demo:asynctest@0.1.0; world hello { export run: async func(value: u32) -> u32; export drops: func(value: u32) -> u32; export cancels: func() -> u32; }",
    )
    .unwrap();
    trial.source("use intrinsic; extern C fn record_drop(id: u32) -> void; extern C fn count_drops(id: u32) -> u32; extern C fn count_cancels() -> u32; extern C fn native_wait_start() -> RawPointer; extern C fn native_wait_done(wait: RawPointer) -> bool; extern C fn native_wait_release(wait: RawPointer) -> void; fn start_wait() -> RawPointer { unsafe { return native_wait_start(); } } fn wait_done(wait: RawPointer) -> bool { unsafe { return native_wait_done(wait); } } fn release_wait(wait: RawPointer) -> void { unsafe { native_wait_release(wait); } } resource struct Owned { id: u32 } fn release(value: Owned) -> void { const id = value.id; unsafe { intrinsic.ownership.assume_released(move value); record_drop(id); } } pub async fn run(value: u32) -> u32 { const owned = Owned { id: value }; defer release(move owned); if value == 40 { const wait = start_wait(); while !wait_done(wait) { await intrinsic.task.suspend(); } release_wait(wait); } else { await intrinsic.task.suspend(); } return value + 2; } pub fn drops(value: u32) -> u32 { unsafe { return count_drops(value); } } pub fn cancels() -> u32 { unsafe { return count_cancels(); } }");
    let guest = trial.build("iteration");
    let peer = trial.0.join("peer");
    let wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(wit.join("app.wit"), "package demo:asynctest@0.1.0; world consumer { import run: async func(value: u32) -> u32; import drops: func(value: u32) -> u32; import cancels: func() -> u32; export check: async func() -> u32; }").unwrap();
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
  consumer_subtask_status_t a = consumer_run(40, &first_result);
  consumer_subtask_status_t b = consumer_run(50, &second_result);
  if (CONSUMER_SUBTASK_STATE(a) != CONSUMER_SUBTASK_STARTED || CONSUMER_SUBTASK_STATE(b) != CONSUMER_SUBTASK_STARTED) abort();
  first = CONSUMER_SUBTASK_HANDLE(a); second = CONSUMER_SUBTASK_HANDLE(b);
  set = consumer_waitable_set_new();
  a = consumer_subtask_cancel(first);
  if (CONSUMER_SUBTASK_STATE(a) == CONSUMER_SUBTASK_RETURNED_CANCELLED) { consumer_subtask_drop(first); first_done = true; }
  else if (CONSUMER_SUBTASK_STATE(a) == CONSUMER_SUBTASK_STARTED_CANCELLED) consumer_waitable_join(first, set);
  else abort();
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
  exports_consumer_check_return(second_result == 52 && consumer_drops(40) == 1 && consumer_drops(50) == 1 && consumer_cancels() == 1 ? 42 : 0);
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
    let started = std::time::Instant::now();
    let checked = Command::new(&tools.runtime)
        .args(["run", "--invoke", "check()"])
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        started.elapsed().as_secs() < 5,
        "cancel waited for native timer"
    );
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&checked.stdout).trim(), "42");
}

#[test]
fn zeo_async_named_interface_import_resumes_from_independent_component() {
    let Some(composer) = crate::common::wasi::composer() else {
        return;
    };
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:asyncimport/hello@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    let package = "package demo:asyncimport@0.1.0; interface math { resource token { constructor(id: u32); read: func() -> u32; } add: async func(value: u32) -> u32; compute: async func(value: u32) -> result<u32, u32>; move-token: async func(token: token) -> token; enable: async func(); drops: func() -> u32; }";
    std::fs::write(
        trial.0.join("wit/app.wit"),
        format!(
            "{package} world hello {{ import math; export run: async func(value: u32) -> u32; export cancel-run: async func(mode: u32) -> u32; export drops: func() -> u32; }}"
        ),
    )
    .unwrap();
    trial.source("use intrinsic; use wit; pub async fn run(value: u32) -> u32 { const sum = await wit.math_add(value); match await wit.math_compute(50) { Result.Err(code) => { if code != 7 { return 0; } } Result.Ok(_) => { return 0; } } const token = wit.math_token_new(11); var valid = false; match await wit.math_move_token(move token) { Result.Ok(returned) => { valid = wit.math_token_read(&returned) == 11; wit.math_token_drop(move returned); } Result.Err(_) => { return 0; } } if !valid || wit.math_drops() != 1 { return 0; } match await wit.math_compute(value) { Result.Ok(answer) => { return sum + answer - value; } Result.Err(_) => { return 0; } } } pub async fn cancel_run(mode: u32) -> u32 { if mode == 1 { await wit.math_enable(); } const token = wit.math_token_new(22 + mode); match await wit.math_move_token(move token) { Result.Ok(returned) => { wit.math_token_drop(move returned); return 0; } Result.Err(_) => { return 42; } } } pub fn drops() -> u32 { return wit.math_drops(); }");
    let artifact = trial.build("iteration");
    let peer = trial.0.join("peer");
    let generated = peer.join("generated");
    std::fs::create_dir_all(peer.join("wit")).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(
        peer.join("wit/app.wit"),
        format!("{package} world provider {{ export math; }}"),
    )
    .unwrap();
    let bound = Command::new(&tools.bindgen)
        .arg("c")
        .arg(peer.join("wit"))
        .args(["--world", "provider", "--out-dir"])
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        bound.status.success(),
        "{}",
        String::from_utf8_lossy(&bound.stderr)
    );
    std::fs::write(
        peer.join("provider.c"),
        r#"#include "provider.h"
#include <wasi/__generated_wasip3.h>
#include <stdlib.h>
static provider_waitable_set_t set;
static wasip3_subtask_t timer;
static uint32_t answer;
provider_callback_code_t exports_demo_asyncimport_math_add(uint32_t value) {
  answer = value + 1;
  set = provider_waitable_set_new();
  wasip3_subtask_status_t status = monotonic_clock_wait_for(1000000);
  if (WASIP3_SUBTASK_STATE(status) == WASIP3_SUBTASK_RETURNED) {
    provider_waitable_set_drop(set);
    exports_demo_asyncimport_math_add_return(answer);
    return PROVIDER_CALLBACK_CODE_EXIT;
  }
  if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort();
  timer = WASIP3_SUBTASK_HANDLE(status);
  provider_waitable_join(timer, set);
  return PROVIDER_CALLBACK_CODE_WAIT(set);
}
provider_callback_code_t exports_demo_asyncimport_math_add_callback(provider_event_t *event) {
  if (event->event != PROVIDER_EVENT_SUBTASK || event->waitable != timer) abort();
  provider_subtask_drop(timer);
  provider_waitable_set_drop(set);
  exports_demo_asyncimport_math_add_return(answer);
  return PROVIDER_CALLBACK_CODE_EXIT;
}
static exports_demo_asyncimport_math_result_u32_u32_t computed;
provider_callback_code_t exports_demo_asyncimport_math_compute(uint32_t value) {
  computed.is_err = value == 50;
  if (computed.is_err) computed.val.err = 7; else computed.val.ok = value + 1;
  set = provider_waitable_set_new();
  wasip3_subtask_status_t status = monotonic_clock_wait_for(1000000);
  if (WASIP3_SUBTASK_STATE(status) == WASIP3_SUBTASK_RETURNED) {
    provider_waitable_set_drop(set);
    exports_demo_asyncimport_math_compute_return(computed);
    return PROVIDER_CALLBACK_CODE_EXIT;
  }
  if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort();
  timer = WASIP3_SUBTASK_HANDLE(status);
  provider_waitable_join(timer, set);
  return PROVIDER_CALLBACK_CODE_WAIT(set);
}
provider_callback_code_t exports_demo_asyncimport_math_compute_callback(provider_event_t *event) {
  if (event->event != PROVIDER_EVENT_SUBTASK || event->waitable != timer) abort();
  provider_subtask_drop(timer);
  provider_waitable_set_drop(set);
  exports_demo_asyncimport_math_compute_return(computed);
  return PROVIDER_CALLBACK_CODE_EXIT;
}
struct exports_demo_asyncimport_math_token_t { uint32_t id; };
static uint32_t drop_count;
static exports_demo_asyncimport_math_own_token_t pending_token;
static bool token_cancelled;
static bool backpressure_enabled;
provider_callback_code_t exports_demo_asyncimport_math_enable(void) {
  if (backpressure_enabled) abort();
  wasip3_backpressure_inc();
  backpressure_enabled = true;
  set = provider_waitable_set_new();
  wasip3_subtask_status_t status = monotonic_clock_wait_for(100000000);
  if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort();
  timer = WASIP3_SUBTASK_HANDLE(status);
  provider_waitable_join(timer, set);
  exports_demo_asyncimport_math_enable_return();
  return PROVIDER_CALLBACK_CODE_WAIT(set);
}
provider_callback_code_t exports_demo_asyncimport_math_enable_callback(provider_event_t *event) {
  if (event->event != PROVIDER_EVENT_SUBTASK || event->waitable != timer) abort();
  provider_subtask_drop(timer);
  provider_waitable_set_drop(set);
  wasip3_backpressure_dec();
  backpressure_enabled = false;
  return PROVIDER_CALLBACK_CODE_EXIT;
}
exports_demo_asyncimport_math_own_token_t exports_demo_asyncimport_math_constructor_token(uint32_t id) {
  exports_demo_asyncimport_math_token_t *token = malloc(sizeof(*token));
  if (!token) abort();
  token->id = id;
  return exports_demo_asyncimport_math_token_new(token);
}
uint32_t exports_demo_asyncimport_math_method_token_read(exports_demo_asyncimport_math_borrow_token_t token) { return token->id; }
uint32_t exports_demo_asyncimport_math_drops(void) { return drop_count; }
void exports_demo_asyncimport_math_token_destructor(exports_demo_asyncimport_math_token_t *token) { ++drop_count; free(token); }
provider_callback_code_t exports_demo_asyncimport_math_move_token(exports_demo_asyncimport_math_own_token_t token) {
  uint32_t id = exports_demo_asyncimport_math_token_rep(token)->id;
  if (id != 11 && id != 22) abort();
  pending_token = token;
  token_cancelled = false;
  set = provider_waitable_set_new();
  wasip3_subtask_status_t status = monotonic_clock_wait_for(id == 22 ? 10000000000ULL : 1000000);
  if (WASIP3_SUBTASK_STATE(status) == WASIP3_SUBTASK_RETURNED) {
    provider_waitable_set_drop(set);
    exports_demo_asyncimport_math_move_token_return(pending_token);
    return PROVIDER_CALLBACK_CODE_EXIT;
  }
  if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort();
  timer = WASIP3_SUBTASK_HANDLE(status);
  provider_waitable_join(timer, set);
  return PROVIDER_CALLBACK_CODE_WAIT(set);
}
provider_callback_code_t exports_demo_asyncimport_math_move_token_callback(provider_event_t *event) {
  if (event->event == PROVIDER_EVENT_CANCEL) {
    token_cancelled = true;
    provider_waitable_join(timer, 0);
    wasip3_subtask_status_t status = wasip3_subtask_cancel(timer);
    if (WASIP3_SUBTASK_STATE(status) == WASIP3_SUBTASK_STARTED_CANCELLED) {
      provider_waitable_join(timer, set);
      return PROVIDER_CALLBACK_CODE_WAIT(set);
    }
    if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_RETURNED_CANCELLED &&
        WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_RETURNED) abort();
  } else if (event->event != PROVIDER_EVENT_SUBTASK || event->waitable != timer) abort();
  provider_subtask_drop(timer);
  provider_waitable_set_drop(set);
  if (token_cancelled) {
    exports_demo_asyncimport_math_token_drop_own(pending_token);
    provider_task_cancel();
  } else exports_demo_asyncimport_math_move_token_return(pending_token);
  return PROVIDER_CALLBACK_CODE_EXIT;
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
    let plugged = Command::new(&composer)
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
        .args(["run", "--invoke", "run(40)"])
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");
    let consumer = trial.0.join("consumer");
    let consumer_generated = consumer.join("generated");
    std::fs::create_dir_all(consumer.join("wit")).unwrap();
    std::fs::create_dir_all(&consumer_generated).unwrap();
    std::fs::write(consumer.join("wit/app.wit"), "package demo:asyncimport@0.1.0; world consumer { import cancel-run: async func(mode: u32) -> u32; import drops: func() -> u32; export check: async func() -> u32; }").unwrap();
    let bound = Command::new(&tools.bindgen)
        .arg("c")
        .arg(consumer.join("wit"))
        .args(["--world", "consumer", "--out-dir"])
        .arg(&consumer_generated)
        .output()
        .unwrap();
    assert!(
        bound.status.success(),
        "{}",
        String::from_utf8_lossy(&bound.stderr)
    );
    std::fs::write(
        consumer.join("consumer.c"),
        r#"#include "consumer.h"
#include <stdlib.h>
static consumer_subtask_t task;
static consumer_waitable_set_t set;
static uint32_t result;
static uint32_t stage;
static consumer_callback_code_t finished(void) {
  exports_consumer_check_return(consumer_drops() == 2 ? 42 : 0);
  return CONSUMER_CALLBACK_CODE_EXIT;
}
static consumer_callback_code_t begin(uint32_t mode) {
  stage = mode;
  consumer_subtask_status_t status = consumer_cancel_run(mode, &result);
  if (CONSUMER_SUBTASK_STATE(status) != CONSUMER_SUBTASK_STARTED) abort();
  task = CONSUMER_SUBTASK_HANDLE(status);
  status = consumer_subtask_cancel(task);
  if (CONSUMER_SUBTASK_STATE(status) == CONSUMER_SUBTASK_RETURNED_CANCELLED) {
    consumer_subtask_drop(task);
    return mode == 0 ? begin(1) : finished();
  }
  if (CONSUMER_SUBTASK_STATE(status) != CONSUMER_SUBTASK_STARTED_CANCELLED) abort();
  set = consumer_waitable_set_new();
  consumer_waitable_join(task, set);
  return CONSUMER_CALLBACK_CODE_WAIT(set);
}
consumer_callback_code_t exports_consumer_check(void) { return begin(0); }
consumer_callback_code_t exports_consumer_check_callback(consumer_event_t *event) {
  if (event->event != CONSUMER_EVENT_SUBTASK || event->waitable != task) abort();
  consumer_subtask_drop(task);
  consumer_waitable_set_drop(set);
  return stage == 0 ? begin(1) : finished();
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
    let with_consumer = trial.0.join("with-consumer.wasm");
    let plugged = Command::new(&composer)
        .arg("plug")
        .arg(&consumer_component)
        .arg("--plug")
        .arg(&artifact)
        .arg("-o")
        .arg(&with_consumer)
        .output()
        .unwrap();
    assert!(
        plugged.status.success(),
        "{}",
        String::from_utf8_lossy(&plugged.stderr)
    );
    let completed = trial.0.join("completed.wasm");
    let plugged = Command::new(&composer)
        .arg("plug")
        .arg(&with_consumer)
        .arg("--plug")
        .arg(&peer_component)
        .arg("-o")
        .arg(&completed)
        .output()
        .unwrap();
    assert!(
        plugged.status.success(),
        "{}",
        String::from_utf8_lossy(&plugged.stderr)
    );
    let started = std::time::Instant::now();
    let mut checked = Command::new(&tools.runtime)
        .args(["run", "--invoke", "check()"])
        .arg(&completed)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    while checked.try_wait().unwrap().is_none() && started.elapsed().as_secs() < 5 {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if checked.try_wait().unwrap().is_none() {
        checked.kill().unwrap();
    }
    let checked = checked.wait_with_output().unwrap();
    assert!(
        started.elapsed().as_secs() < 5,
        "cancel waited for provider timer: {}",
        String::from_utf8_lossy(&checked.stderr)
    );
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&checked.stdout).trim(), "42");
}

#[test]
fn zeo_async_import_resumes_from_independent_component_waitable() {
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
            manifest.replace("wasi:cli/command@0.3.0", "demo:asyncimport/hello@0.1.0")
        ),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("src/native")).unwrap();
    std::fs::write(
        trial.0.join("src/native/counter.c"),
        "#include <stdint.h>\n#include <stdlib.h>\nstatic uint32_t counts[2];\nvoid record_drop(uint32_t id) { if (id == 40) ++counts[0]; else if (id == 50) ++counts[1]; else abort(); }\nuint32_t count_drops(uint32_t id) { if (id == 40) return counts[0]; if (id == 50) return counts[1]; abort(); }\n",
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(trial.0.join("wit/app.wit"), "package demo:asyncimport@0.1.0; world hello { import add: async func(value: u32) -> u32; export run: async func(value: u32) -> u32; export drops: func(value: u32) -> u32; }").unwrap();
    trial.source("use intrinsic; use wit; extern C fn record_drop(id: u32) -> void; extern C fn count_drops(id: u32) -> u32; resource struct Owned { id: u32 } fn release(value: Owned) -> void { const id = value.id; unsafe { intrinsic.ownership.assume_released(move value); record_drop(id); } } pub async fn run(value: u32) -> u32 { const owned = Owned { id: value }; defer release(move owned); const added = await wit.add(value); return added + 1; } pub fn drops(value: u32) -> u32 { unsafe { return count_drops(value); } }");
    let artifact = trial.build("iteration");

    let peer = trial.0.join("peer");
    let peer_wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&peer_wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(peer_wit.join("app.wit"), "package demo:asyncimport@0.1.0; world provider { export add: async func(value: u32) -> u32; }").unwrap();
    let binding = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&peer_wit)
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
#include <wasi/__generated_wasip3.h>
#include <stdlib.h>
static provider_waitable_set_t set;
static wasip3_subtask_t timer;
static uint32_t answer;
static bool cancelled;
provider_callback_code_t exports_provider_add(uint32_t value) {
  answer = value + 1;
  cancelled = false;
  set = provider_waitable_set_new();
  wasip3_subtask_status_t status = monotonic_clock_wait_for(value == 50 ? 10000000000ULL : 1000000);
  if (WASIP3_SUBTASK_STATE(status) == WASIP3_SUBTASK_RETURNED) {
    provider_waitable_set_drop(set);
    exports_provider_add_return(answer);
    return PROVIDER_CALLBACK_CODE_EXIT;
  }
  if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort();
  timer = WASIP3_SUBTASK_HANDLE(status);
  provider_waitable_join(timer, set);
  return PROVIDER_CALLBACK_CODE_WAIT(set);
}

provider_callback_code_t exports_provider_add_callback(provider_event_t *event) {
  if (event->event == PROVIDER_EVENT_CANCEL) {
    cancelled = true;
    provider_waitable_join(timer, 0);
    wasip3_subtask_status_t status = wasip3_subtask_cancel(timer);
    switch (WASIP3_SUBTASK_STATE(status)) {
      case WASIP3_SUBTASK_RETURNED:
      case WASIP3_SUBTASK_RETURNED_CANCELLED: break;
      case WASIP3_SUBTASK_STARTED_CANCELLED:
        provider_waitable_join(timer, set);
        return PROVIDER_CALLBACK_CODE_WAIT(set);
      default: abort();
    }
  } else if (event->event != PROVIDER_EVENT_SUBTASK || event->waitable != timer) abort();
  provider_subtask_drop(timer);
  provider_waitable_set_drop(set);
  if (cancelled) provider_task_cancel();
  else exports_provider_add_return(answer);
  return PROVIDER_CALLBACK_CODE_EXIT;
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
    let plugged = Command::new(&composer)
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
        .args(["run", "--invoke", "run(40)"])
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");

    let consumer = trial.0.join("consumer");
    let consumer_wit = consumer.join("wit");
    let consumer_generated = consumer.join("generated");
    std::fs::create_dir_all(&consumer_wit).unwrap();
    std::fs::create_dir_all(&consumer_generated).unwrap();
    std::fs::write(consumer_wit.join("app.wit"), "package demo:asyncimport@0.1.0; world consumer { import run: async func(value: u32) -> u32; import drops: func(value: u32) -> u32; export check: async func() -> u32; }").unwrap();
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
  consumer_subtask_status_t status = consumer_run(50, &result);
  if (CONSUMER_SUBTASK_STATE(status) != CONSUMER_SUBTASK_STARTED) abort();
  task = CONSUMER_SUBTASK_HANDLE(status);
  status = consumer_subtask_cancel(task);
  if (CONSUMER_SUBTASK_STATE(status) == CONSUMER_SUBTASK_RETURNED_CANCELLED) {
    consumer_subtask_drop(task);
    exports_consumer_check_return(consumer_drops(40) == 0 && consumer_drops(50) == 1 ? 42 : 0);
    return CONSUMER_CALLBACK_CODE_EXIT;
  }
  if (CONSUMER_SUBTASK_STATE(status) != CONSUMER_SUBTASK_STARTED_CANCELLED) abort();
  set = consumer_waitable_set_new();
  consumer_waitable_join(task, set);
  return CONSUMER_CALLBACK_CODE_WAIT(set);
}
consumer_callback_code_t exports_consumer_check_callback(consumer_event_t *event) {
  if (event->event != CONSUMER_EVENT_SUBTASK || event->waitable != task) abort();
  consumer_subtask_drop(task);
  consumer_waitable_set_drop(set);
  exports_consumer_check_return(consumer_drops(40) == 0 && consumer_drops(50) == 1 ? 42 : 0);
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
    let with_consumer = trial.0.join("with-consumer.wasm");
    let plugged = Command::new(&composer)
        .arg("plug")
        .arg(&consumer_component)
        .arg("--plug")
        .arg(&artifact)
        .arg("-o")
        .arg(&with_consumer)
        .output()
        .unwrap();
    assert!(
        plugged.status.success(),
        "{}",
        String::from_utf8_lossy(&plugged.stderr)
    );
    let completed = trial.0.join("completed.wasm");
    let plugged = Command::new(&composer)
        .arg("plug")
        .arg(&with_consumer)
        .arg("--plug")
        .arg(&peer_component)
        .arg("-o")
        .arg(&completed)
        .output()
        .unwrap();
    assert!(
        plugged.status.success(),
        "{}",
        String::from_utf8_lossy(&plugged.stderr)
    );
    let started = std::time::Instant::now();
    let checked = Command::new(&tools.runtime)
        .args(["run", "--invoke", "check()"])
        .arg(&completed)
        .output()
        .unwrap();
    assert!(
        started.elapsed().as_secs() < 5,
        "cancel waited for provider timer"
    );
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&checked.stdout).trim(), "42");
}
