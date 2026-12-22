use crate::common;
use crate::common::wasi::{Trial, installed_tools};
use std::process::Command;

#[test]
fn custom_wit_world_is_resolved_before_component_linking() {
    let trial = Trial::new();
    trial.source("pub fn answer() -> i32 { return 42; }");
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:api/hello@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/api.wit"),
        "package demo:api@0.1.0; world hello { export answer: func() -> s32; }",
    )
    .unwrap();
    let check = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, text.replace("hello@0.1.0", "hello@0.2.0")).unwrap();
    let mismatch = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!mismatch.status.success());
    assert!(
        String::from_utf8_lossy(&mismatch.stderr).contains("WIT package demo:api@0.2.0 is missing")
    );
}

#[test]
fn custom_world_can_import_wasi_filesystem_without_zeo_bindings() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:filesystem/hello@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/api.wit"),
        "package demo:filesystem@0.1.0; world hello { import wasi:filesystem/preopens@0.3.0; export run: async func() -> u32; }",
    )
    .unwrap();
    trial.source("pub async fn run() -> u32 { return 42; }");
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
}

#[test]
fn custom_wit_scalar_import_and_export_generate_a_valid_component() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:api/hello@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/api.wit"),
        "package demo:api@0.1.0; world hello { import add: func(a: s32, b: s32) -> s32; export run: func(value: s32) -> s32; }",
    )
    .unwrap();
    trial.source("use wit; pub fn run(value: i32) -> i32 { return wit.add(value, 1); }");
    let check = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let artifact = trial.build("iteration");
    let wit = Command::new(&tools.validator)
        .args(["component", "wit"])
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(
        wit.status.success(),
        "{}",
        String::from_utf8_lossy(&wit.stderr)
    );
    let actual = String::from_utf8(wit.stdout).unwrap();
    assert!(
        actual.contains("import add: func(a: s32, b: s32) -> s32;"),
        "{actual}"
    );
    assert!(
        actual.contains("export run: func(value: s32) -> s32;"),
        "{actual}"
    );

    trial.source("use wit; pub fn run(value: i64) -> i32 { return 0; }");
    let mismatch = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!mismatch.status.success());
    let diagnostic = String::from_utf8_lossy(&mismatch.stderr);
    assert!(
        diagnostic.contains("WIT export `run` expects"),
        "{diagnostic}"
    );
    assert!(
        diagnostic.contains("WIT contract declared here"),
        "{diagnostic}"
    );
}

#[test]
fn independent_c_component_exchanges_values_with_zeo() {
    let Some(composer) = crate::common::wasi::composer() else {
        eprintln!("set ZEO_WAC to the pinned wac 0.10.1 executable for component round-trip tests");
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
        text.replace("wasi:cli/command@0.3.0", "demo:api/hello@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(trial.0.join("wit/api.wit"), "package demo:api@0.1.0; world hello { import add: func(a: s32, b: s32) -> s32; export run: func(value: s32) -> s32; }").unwrap();
    trial.source("use wit; pub fn run(value: i32) -> i32 { return wit.add(value, 1); }");
    let guest = trial.build("iteration");

    let provider = trial.0.join("provider");
    let wit = provider.join("wit");
    let generated = provider.join("generated");
    std::fs::create_dir_all(&wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(
        wit.join("provider.wit"),
        "package demo:provider@0.1.0; world provider { export add: func(a: s32, b: s32) -> s32; }",
    )
    .unwrap();
    let generation = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&wit)
        .args(["--world", "demo:provider/provider@0.1.0", "--out-dir"])
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        generation.status.success(),
        "{}",
        String::from_utf8_lossy(&generation.stderr)
    );
    let body = provider.join("provider.c");
    std::fs::write(
        &body,
        "int exports_provider_add(int a, int b) { return a + b; }",
    )
    .unwrap();
    let provider_component = provider.join("provider.wasm");
    let compile = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg(&body)
        .arg(generated.join("provider.c"))
        .arg(generated.join("provider_component_type.o"))
        .arg("-o")
        .arg(&provider_component)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let composed = trial.0.join("composed.wasm");
    let plug = Command::new(composer)
        .arg("plug")
        .arg(&guest)
        .arg("--plug")
        .arg(&provider_component)
        .arg("-o")
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        plug.status.success(),
        "{}",
        String::from_utf8_lossy(&plug.stderr)
    );
    let run = Command::new(&tools.runtime)
        .args(["run", "--invoke", "run(41)"])
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8(run.stdout).unwrap().trim(), "42");
}

#[test]
fn imported_wit_resource_preserves_ownership_and_borrows() {
    let Some(composer) = crate::common::wasi::composer() else {
        eprintln!("set ZEO_WAC for cross-component resource tests");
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
        text.replace("wasi:cli/command@0.3.0", "demo:resourceprobe/app@0.1.0"),
    )
    .unwrap();
    let interface = r"interface handles {
        resource file { constructor(id: u32); read: func() -> u32; }
        record holder { file: file, marker: u32 }
        variant choice { file(file), empty }
        take: func(file: file) -> u32;
        open: func(id: u32) -> result<file, u32>;
        inspect: func(value: result<file, u32>) -> u32;
        hold: func(value: holder) -> u32;
        choose: func(value: choice) -> choice;
        drops: func() -> u32;
    }";
    let package = format!("package demo:resourceprobe@0.1.0; {interface}");
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/app.wit"),
        format!("{package} world app {{ import handles; export run: func() -> u32; }}"),
    )
    .unwrap();
    trial.source(
        "use wit; pub fn run() -> u32 { const first = wit.handles_file_new(21); const read = wit.handles_file_read(&first); const taken = wit.handles_take(move first); const second = wit.handles_file_new(7); wit.handles_file_drop(move second); var opened: u32 = 0; match wit.handles_open(9) { Result.Ok(file) => { opened = wit.handles_file_read(&file); wit.handles_file_drop(move file); } Result.Err(error) => { return error; } } match wit.handles_open(0) { Result.Ok(file) => { wit.handles_file_drop(move file); return 900; } Result.Err(error) => { if error != 7 { return 901; } } } const inspected = wit.handles_inspect(Result.Ok(wit.handles_file_new(11))); const failed = wit.handles_inspect(Result.Err(7)); const held = wit.handles_hold(wit.HandlesHolder { file: wit.handles_file_new(13), marker: 4 }); var chosen: u32 = 0; match wit.handles_choose(wit.HandlesChoice.File(wit.handles_file_new(15))) { wit.HandlesChoice.File(file) => { chosen = wit.handles_file_read(&file); wit.handles_file_drop(move file); } wit.HandlesChoice.Empty => { return 902; } } match wit.handles_choose(wit.HandlesChoice.Empty) { wit.HandlesChoice.Empty => {} wit.HandlesChoice.File(file) => { wit.handles_file_drop(move file); return 903; } } return read + taken + opened + inspected + failed + held + chosen + wit.handles_drops() * 100; }",
    );
    let guest = trial.build("iteration");
    let peer = trial.0.join("provider");
    let peer_wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&peer_wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(
        peer_wit.join("provider.wit"),
        format!("{package} world provider {{ export handles; }}"),
    )
    .unwrap();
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
#include <stdlib.h>
struct exports_demo_resourceprobe_handles_file_t { uint32_t id; };
static uint32_t drop_count;
exports_demo_resourceprobe_handles_own_file_t exports_demo_resourceprobe_handles_constructor_file(uint32_t id) {
    exports_demo_resourceprobe_handles_file_t *file = malloc(sizeof(*file));
    if (!file) abort();
    file->id = id;
    return exports_demo_resourceprobe_handles_file_new(file);
}

bool exports_demo_resourceprobe_handles_open(uint32_t id, exports_demo_resourceprobe_handles_own_file_t *ret, uint32_t *err) {
    if (id == 0) { *err = 7; return false; }
    *ret = exports_demo_resourceprobe_handles_constructor_file(id);
    return true;
}
uint32_t exports_demo_resourceprobe_handles_method_file_read(exports_demo_resourceprobe_handles_borrow_file_t file) { return file->id; }
uint32_t exports_demo_resourceprobe_handles_take(exports_demo_resourceprobe_handles_own_file_t file) {
    uint32_t id = exports_demo_resourceprobe_handles_file_rep(file)->id;
    exports_demo_resourceprobe_handles_file_drop_own(file);
    return id;
}
uint32_t exports_demo_resourceprobe_handles_inspect(exports_demo_resourceprobe_handles_result_own_file_u32_t *value) {
    if (value->is_err) return value->val.err;
    uint32_t id = exports_demo_resourceprobe_handles_file_rep(value->val.ok)->id;
    exports_demo_resourceprobe_handles_file_drop_own(value->val.ok);
    return id;
}
uint32_t exports_demo_resourceprobe_handles_hold(exports_demo_resourceprobe_handles_holder_t *value) {
    uint32_t id = exports_demo_resourceprobe_handles_file_rep(value->file)->id;
    exports_demo_resourceprobe_handles_file_drop_own(value->file);
    return id + value->marker;
}
void exports_demo_resourceprobe_handles_choose(exports_demo_resourceprobe_handles_choice_t *value, exports_demo_resourceprobe_handles_choice_t *ret) { *ret = *value; }
uint32_t exports_demo_resourceprobe_handles_drops(void) { return drop_count; }
void exports_demo_resourceprobe_handles_file_destructor(exports_demo_resourceprobe_handles_file_t *file) { ++drop_count; free(file); }
"#,
    )
    .unwrap();
    let provider = peer.join("provider.wasm");
    let compiled = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg("-I")
        .arg(&generated)
        .arg(peer.join("provider.c"))
        .arg(generated.join("provider.c"))
        .arg(generated.join("provider_component_type.o"))
        .arg("-o")
        .arg(&provider)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let composed = trial.0.join("composed.wasm");
    let plug = Command::new(composer)
        .arg("plug")
        .arg(&guest)
        .arg("--plug")
        .arg(&provider)
        .arg("-o")
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        plug.status.success(),
        "{}",
        String::from_utf8_lossy(&plug.stderr)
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
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "701");

    trial.source("use wit; pub fn run() -> u32 { const file = wit.HandlesFile { handle: 1 }; wit.handles_file_drop(move file); return 0; }");
    let forge = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!forge.status.success());
    assert!(
        String::from_utf8_lossy(&forge.stderr).contains("field is not visible"),
        "{}",
        String::from_utf8_lossy(&forge.stderr)
    );
    trial.source("use wit; pub fn run() -> u32 { const file = wit.handles_file_new(21); const borrowed = &file; wit.handles_file_drop(move file); return wit.handles_file_read(borrowed); }");
    let escape = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!escape.status.success());
    assert!(
        String::from_utf8_lossy(&escape.stderr).contains("access conflicts with a live borrow"),
        "{}",
        String::from_utf8_lossy(&escape.stderr)
    );
    trial.source("use wit; pub fn run() -> u32 { const holder = wit.HandlesHolder { file: wit.handles_file_new(13), marker: 4 }; const copy = holder; wit.handles_hold(move holder); return wit.handles_hold(move copy); }");
    let copied = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!copied.status.success());
    assert!(
        String::from_utf8_lossy(&copied.stderr).contains("resource"),
        "{}",
        String::from_utf8_lossy(&copied.stderr)
    );
    trial.source("use wit; pub fn run() -> u32 { const choice = wit.HandlesChoice.File(wit.handles_file_new(15)); const copy = choice; match move choice { wit.HandlesChoice.File(file) => { wit.handles_file_drop(move file); } wit.HandlesChoice.Empty => {} } match move copy { wit.HandlesChoice.File(file) => { wit.handles_file_drop(move file); } wit.HandlesChoice.Empty => {} } return 0; }");
    let copied_variant = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!copied_variant.status.success());
    assert!(
        String::from_utf8_lossy(&copied_variant.stderr).contains("resource"),
        "{}",
        String::from_utf8_lossy(&copied_variant.stderr)
    );
}

#[test]
fn imported_wit_resource_releases_after_async_cancellation() {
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
        manifest.replace("wasi:cli/command@0.3.0", "demo:resourcecancel/app@0.1.0"),
    )
    .unwrap();
    let package = "package demo:resourcecancel@0.1.0; interface handles { resource file { constructor(id: u32); } drops: func() -> u32; }";
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(trial.0.join("wit/api.wit"), format!("{package} world app {{ import handles; export run: async func() -> u32; export drops: func() -> u32; }}")).unwrap();
    trial.source("use intrinsic; use wit; fn fail() -> Result<u32, u32> { const file = wit.handles_file_new(41); defer wit.handles_file_drop(move file); return Result.Err(7); } pub async fn run() -> u32 { match fail() { Result.Err(code) => { if code != 7 { return 0; } } Result.Ok(value) => { return value; } } const file = wit.handles_file_new(42); defer wit.handles_file_drop(move file); await intrinsic.task.suspend(); return 42; } pub fn drops() -> u32 { return wit.handles_drops(); }");
    let guest = trial.build("iteration");
    let provider = trial.0.join("provider");
    let provider_wit = provider.join("wit");
    let provider_generated = provider.join("generated");
    std::fs::create_dir_all(&provider_wit).unwrap();
    std::fs::create_dir_all(&provider_generated).unwrap();
    std::fs::write(
        provider_wit.join("api.wit"),
        format!("{package} world provider {{ export handles; }}"),
    )
    .unwrap();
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
    std::fs::write(provider.join("provider.c"), r#"#include "provider.h"
#include <stdlib.h>
struct exports_demo_resourcecancel_handles_file_t { uint32_t id; };
static uint32_t drop_count[2];
exports_demo_resourcecancel_handles_own_file_t exports_demo_resourcecancel_handles_constructor_file(uint32_t id) {
  exports_demo_resourcecancel_handles_file_t *file = malloc(sizeof(*file));
  if (!file) abort();
  file->id = id;
  return exports_demo_resourcecancel_handles_file_new(file);
}
uint32_t exports_demo_resourcecancel_handles_drops(void) { return drop_count[0] * 10 + drop_count[1]; }
void exports_demo_resourcecancel_handles_file_destructor(exports_demo_resourcecancel_handles_file_t *file) {
  if (file->id != 41 && file->id != 42) abort();
  ++drop_count[file->id - 41];
  free(file);
}
"#).unwrap();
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
    let consumer = trial.0.join("consumer");
    let consumer_wit = consumer.join("wit");
    let consumer_generated = consumer.join("generated");
    std::fs::create_dir_all(&consumer_wit).unwrap();
    std::fs::create_dir_all(&consumer_generated).unwrap();
    std::fs::write(consumer_wit.join("api.wit"), format!("{package} world consumer {{ import run: async func() -> u32; import drops: func() -> u32; export check: async func() -> u32; }}")).unwrap();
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
static consumer_subtask_t task;
static consumer_waitable_set_t set;
static uint32_t result;
consumer_callback_code_t exports_consumer_check(void) {
  consumer_subtask_status_t status = consumer_run(&result);
  if (CONSUMER_SUBTASK_STATE(status) != CONSUMER_SUBTASK_STARTED) abort();
  task = CONSUMER_SUBTASK_HANDLE(status);
  status = consumer_subtask_cancel(task);
  if (CONSUMER_SUBTASK_STATE(status) == CONSUMER_SUBTASK_RETURNED_CANCELLED) {
    consumer_subtask_drop(task);
    exports_consumer_check_return(consumer_drops() == 11 ? 42 : 0);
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
  exports_consumer_check_return(consumer_drops() == 11 ? 42 : 0);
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
    let with_provider = trial.0.join("with-provider.wasm");
    let plugged = Command::new(&composer)
        .arg("plug")
        .arg(&guest)
        .arg("--plug")
        .arg(&provider_component)
        .arg("-o")
        .arg(&with_provider)
        .output()
        .unwrap();
    assert!(
        plugged.status.success(),
        "{}",
        String::from_utf8_lossy(&plugged.stderr)
    );
    let composed = trial.0.join("composed.wasm");
    let plugged = Command::new(&composer)
        .arg("plug")
        .arg(&consumer_component)
        .arg("--plug")
        .arg(&with_provider)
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
fn exports_owned_wit_resource_and_borrowed_method() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        format!(
            "wasi-sources = ['src/native/counter.c']\n{}",
            text.replace("wasi:cli/command@0.3.0", "demo:resourceexport/app@0.1.0")
        ),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("src/native")).unwrap();
    std::fs::write(
        trial.0.join("src/native/counter.c"),
        "#include <stdint.h>\n#include <stdlib.h>\nstatic uint32_t count;\nvoid resource_drop_record(uint32_t id) { if (id != 42) abort(); ++count; }\nuint32_t resource_drop_count(void) { return count; }\n",
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/app.wit"),
        "package demo:resourceexport@0.1.0; interface handles { resource file { constructor(id: u32); read: func() -> u32; } record holder { file: file, marker: u32 } variant choice { file(file), empty } take: func(file: file) -> u32; open: func(id: u32) -> result<file, u32>; receive: func(value: result<file, u32>) -> u32; make-holder: func(id: u32) -> holder; use-holder: func(value: holder) -> u32; echo-choice: func(value: choice) -> choice; } world app { export handles; export drops: func() -> u32; }",
    )
    .unwrap();
    trial.source("use intrinsic; extern C fn resource_drop_record(id: u32) -> void; extern C fn resource_drop_count() -> u32; pub resource struct HandlesFile { id: u32 } pub struct HandlesHolder { pub file: HandlesFile, pub marker: u32 } pub enum HandlesChoice { File(HandlesFile), Empty } pub fn handles_file_new(id: u32) -> HandlesFile { return HandlesFile { id: id }; } pub fn handles_file_read(file: &HandlesFile) -> u32 { return (*file).id; } pub fn handles_take(file: HandlesFile) -> u32 { const id = file.id; handles_file_destructor(move file); return id; } pub fn handles_open(id: u32) -> Result<HandlesFile, u32> { if id == 0 { return Result.Err(7); } return Result.Ok(handles_file_new(id)); } pub fn handles_receive(value: Result<HandlesFile, u32>) -> u32 { match move value { Result.Ok(file) => { const id = file.id; handles_file_destructor(move file); return id; } Result.Err(error) => { return error; } } } pub fn handles_make_holder(id: u32) -> HandlesHolder { return HandlesHolder { file: handles_file_new(id), marker: 5 }; } pub fn handles_use_holder(value: HandlesHolder) -> u32 { const answer = value.file.id + value.marker; handles_file_destructor(move value.file); return answer; } pub fn handles_echo_choice(value: HandlesChoice) -> HandlesChoice { return move value; } pub fn handles_file_destructor(file: HandlesFile) -> void { const id = file.id; unsafe { intrinsic.ownership.assume_released(move file); resource_drop_record(id); } } pub fn drops() -> u32 { unsafe { return resource_drop_count(); } }");
    let artifact = trial.build("iteration");
    let inspection = Command::new(&tools.validator)
        .args(["component", "wit"])
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(
        inspection.status.success(),
        "{}",
        String::from_utf8_lossy(&inspection.stderr)
    );
    let Some(composer) = crate::common::wasi::composer() else {
        return;
    };
    let peer = trial.0.join("consumer");
    let peer_wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&peer_wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(
        peer_wit.join("app.wit"),
        "package demo:resourceexport@0.1.0; interface handles { resource file { constructor(id: u32); read: func() -> u32; } record holder { file: file, marker: u32 } variant choice { file(file), empty } take: func(file: file) -> u32; open: func(id: u32) -> result<file, u32>; receive: func(value: result<file, u32>) -> u32; make-holder: func(id: u32) -> holder; use-holder: func(value: holder) -> u32; echo-choice: func(value: choice) -> choice; } world consumer { import handles; import drops: func() -> u32; export run: func() -> u32; }",
    )
    .unwrap();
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
    std::fs::write(
        peer.join("consumer.c"),
        "#include \"consumer.h\"\nuint32_t exports_consumer_run(void) { demo_resourceexport_handles_own_file_t file = demo_resourceexport_handles_constructor_file(42); demo_resourceexport_handles_borrow_file_t borrow = demo_resourceexport_handles_borrow_file(file); uint32_t read = demo_resourceexport_handles_method_file_read(borrow); demo_resourceexport_handles_file_drop_own(file); demo_resourceexport_handles_own_file_t second = demo_resourceexport_handles_constructor_file(42); uint32_t taken = demo_resourceexport_handles_take(second); demo_resourceexport_handles_own_file_t opened; uint32_t error = 0; if (!demo_resourceexport_handles_open(42, &opened, &error)) return 900; uint32_t opened_id = demo_resourceexport_handles_method_file_read(demo_resourceexport_handles_borrow_file(opened)); demo_resourceexport_handles_file_drop_own(opened); if (demo_resourceexport_handles_open(0, &opened, &error) || error != 7) return 901; demo_resourceexport_handles_result_own_file_u32_t accepted = { .is_err = false, .val.ok = demo_resourceexport_handles_constructor_file(42) }; uint32_t received = demo_resourceexport_handles_receive(&accepted); demo_resourceexport_handles_result_own_file_u32_t rejected = { .is_err = true, .val.err = 7 }; uint32_t rejected_code = demo_resourceexport_handles_receive(&rejected); demo_resourceexport_handles_holder_t made; demo_resourceexport_handles_make_holder(42, &made); uint32_t made_value = demo_resourceexport_handles_method_file_read(demo_resourceexport_handles_borrow_file(made.file)) + made.marker; demo_resourceexport_handles_file_drop_own(made.file); demo_resourceexport_handles_holder_t passed = { .file = demo_resourceexport_handles_constructor_file(42), .marker = 2 }; uint32_t used = demo_resourceexport_handles_use_holder(&passed); demo_resourceexport_handles_choice_t chosen = { .tag = 0, .val.file = demo_resourceexport_handles_constructor_file(42) }; demo_resourceexport_handles_choice_t echoed; demo_resourceexport_handles_echo_choice(&chosen, &echoed); if (echoed.tag != 0) return 904; uint32_t chosen_read = demo_resourceexport_handles_method_file_read(demo_resourceexport_handles_borrow_file(echoed.val.file)); demo_resourceexport_handles_file_drop_own(echoed.val.file); demo_resourceexport_handles_choice_t empty = { .tag = 1 }; demo_resourceexport_handles_echo_choice(&empty, &echoed); if (echoed.tag != 1) return 905; return read + taken + opened_id + error + received + rejected_code + made_value + used + chosen_read + consumer_drops() * 100; }\n",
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
    let plug = Command::new(composer)
        .arg("plug")
        .arg(&peer_component)
        .arg("--plug")
        .arg(&artifact)
        .arg("-o")
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        plug.status.success(),
        "{}",
        String::from_utf8_lossy(&plug.stderr)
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
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "1015");

    trial.source("use intrinsic; pub resource struct HandlesFile { id: u32 } pub struct HandlesHolder { pub file: HandlesFile, pub marker: u32 } pub enum HandlesChoice { File(HandlesFile), Empty } pub fn handles_file_new(id: u32) -> HandlesFile { return HandlesFile { id: id }; } pub fn handles_file_read(file: &HandlesFile) -> u32 { return (*file).id; } pub fn handles_take(file: HandlesFile) -> u32 { const id = file.id; unsafe { intrinsic.ownership.assume_released(move file); } return id; } pub fn handles_open(id: u32) -> Result<HandlesFile, u32> { return Result.Ok(handles_file_new(id)); } pub fn handles_receive(value: Result<HandlesFile, u32>) -> u32 { match move value { Result.Ok(file) => { const id = file.id; unsafe { intrinsic.ownership.assume_released(move file); } return id; } Result.Err(error) => { return error; } } } pub fn handles_make_holder(id: u32) -> HandlesHolder { return HandlesHolder { file: handles_file_new(id), marker: 5 }; } pub fn handles_use_holder(value: HandlesHolder) -> u32 { const answer = value.file.id + value.marker; unsafe { intrinsic.ownership.assume_released(move value.file); } return answer; } pub fn handles_echo_choice(value: HandlesChoice) -> HandlesChoice { return move value; } pub fn drops() -> u32 { return 0; }");
    let missing_destructor = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["build", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!missing_destructor.status.success());
    assert!(
        String::from_utf8_lossy(&missing_destructor.stderr)
            .contains("requires public fn handles_file_destructor"),
        "{}",
        String::from_utf8_lossy(&missing_destructor.stderr)
    );
    trial.source("use intrinsic; pub resource struct HandlesFile { id: u32 } pub fn handles_file_destructor(file: HandlesFile) -> void { unsafe { intrinsic.ownership.assume_released(move file); } }");
    let missing_record = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["build", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!missing_record.status.success());
    assert!(
        String::from_utf8_lossy(&missing_record.stderr)
            .contains("requires root-module `pub struct HandlesHolder`"),
        "{}",
        String::from_utf8_lossy(&missing_record.stderr)
    );
    trial.source("use intrinsic; pub resource struct HandlesFile { id: u32 } pub struct HandlesHolder { pub file: HandlesFile, pub marker: u32 } pub fn handles_file_destructor(file: HandlesFile) -> void { unsafe { intrinsic.ownership.assume_released(move file); } }");
    let missing_variant = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["build", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!missing_variant.status.success());
    assert!(
        String::from_utf8_lossy(&missing_variant.stderr)
            .contains("requires root-module `pub enum HandlesChoice`"),
        "{}",
        String::from_utf8_lossy(&missing_variant.stderr)
    );
}
