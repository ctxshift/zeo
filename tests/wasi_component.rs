use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Trial(PathBuf);

impl Trial {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!(
            "zeo-wasi-component-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(directory.join("src/app")).unwrap();
        std::fs::write(
            directory.join("package.toml"),
            "manifest-version = 1\n[package]\nname = 'wasi-command-test'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'component'\nroot-module = 'app'\nworld = 'wasi:cli/command@0.3.0'\n",
        ).unwrap();
        std::fs::write(
            directory.join("src/app/main.zeo"),
            "fn main() -> i32 { return 0; }\n",
        )
        .unwrap();
        Self(directory)
    }

    fn source(&self, source: &str) {
        std::fs::write(self.0.join("src/app/main.zeo"), source).unwrap();
    }

    fn build(&self, profile: &str) -> PathBuf {
        let artifact = self.0.join(format!("build/{profile}.wasm"));
        let built = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .current_dir(&self.0)
            .args(["build", "--profile", profile, "-o"])
            .arg(&artifact)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        artifact
    }
}

impl Drop for Trial {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct InstalledTools {
    sdk: String,
    runtime: String,
    validator: String,
    bindgen: String,
}

fn installed_tools() -> Option<InstalledTools> {
    let doctor = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .args(["doctor", "wasm"])
        .output()
        .unwrap();
    if !doctor.status.success() {
        assert!(
            std::env::var_os("ZEO_REQUIRE_WASM_TESTS").is_none(),
            "{}",
            String::from_utf8_lossy(&doctor.stderr)
        );
        eprintln!("skipping installed WASI toolchain test; run `zeo setup wasm` to enable it");
        return None;
    }
    let receipt_path = if let Some(directory) = std::env::var_os("ZEO_WASM_TOOLCHAIN_DIR") {
        PathBuf::from(directory).join("selection.json")
    } else if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
            .join("Zeo/toolchains/wasm32-wasip3/selection.json")
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap()).join(".cache"))
            .join("zeo/toolchains/wasm32-wasip3/selection.json")
    };
    let receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(receipt_path).unwrap()).unwrap();
    Some(InstalledTools {
        sdk: receipt["sdk"]["path"].as_str().unwrap().to_owned(),
        runtime: receipt["runtime"]["path"].as_str().unwrap().to_owned(),
        validator: receipt["validator"]["path"].as_str().unwrap().to_owned(),
        bindgen: receipt["bindgen"]["path"].as_str().unwrap().to_owned(),
    })
}

#[test]
fn native_wit_adapter_serves_http_with_zeo_export() {
    native_wit_adapter_serves_http("0.3.0");
}

#[test]
fn native_wit_adapter_serves_http_031_with_zeo_export() {
    native_wit_adapter_serves_http("0.3.1");
}

fn native_wit_adapter_serves_http(version: &str) {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::Duration;

    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = std::fs::read_to_string(trial.0.join("package.toml")).unwrap();
    std::fs::write(
        trial.0.join("package.toml"),
        format!(
            "wasi-sources = ['src/native/http.c']\n{}wit-bindings = 'native'\n",
            manifest.replace(
                "wasi:cli/command@0.3.0",
                &format!("wasi:http/service@{version}")
            )
        ),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("src/native")).unwrap();
    std::fs::write(
        trial.0.join("src/native/http.c"),
        include_str!("fixtures/http_native_service.c"),
    )
    .unwrap();
    trial.source("export C fn http_probe_status() -> u16 { return 200; } export C fn http_probe_outbound_enabled() -> i32 { return 0; }");
    let artifact = trial.build("iteration");
    let inspected = Command::new(&tools.validator)
        .args(["component", "wit"])
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(inspected.status.success());
    let wit = String::from_utf8_lossy(&inspected.stdout);
    assert!(
        wit.contains(&format!("export wasi:http/handler@{version};")),
        "{wit}"
    );
    assert!(
        wit.contains(&format!("import wasi:http/client@{version};")),
        "{wit}"
    );
    let occupied = TcpListener::bind("127.0.0.1:0").unwrap();
    let denied = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args([
            "serve",
            "--target",
            "app",
            "--addr",
            &occupied.local_addr().unwrap().to_string(),
        ])
        .output()
        .unwrap();
    drop(occupied);
    assert!(!denied.status.success());
    assert!(
        String::from_utf8_lossy(&denied.stderr)
            .contains("pass --allow-net all to grant outbound HTTP")
    );

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let shutdown_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let shutdown_address = shutdown_listener.local_addr().unwrap();
    drop(listener);
    drop(shutdown_listener);
    let stderr_path = trial.0.join("server-stderr.txt");
    let mut server = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args([
            "serve",
            "--target",
            "app",
            "--addr",
            &address.to_string(),
            "--shutdown-addr",
            &shutdown_address.to_string(),
            "--allow-net",
            "all",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create(&stderr_path).unwrap())
        .spawn()
        .unwrap();
    let response = (0..300).find_map(|_| {
        let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_millis(100))
        else {
            std::thread::sleep(Duration::from_millis(100));
            return None;
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        Some(bytes)
    });
    let response = response.unwrap_or_else(|| {
        let _ = server.kill();
        let _ = server.wait();
        panic!(
            "Wasmtime did not start HTTP service within 30 seconds: {}",
            std::fs::read_to_string(&stderr_path).unwrap()
        );
    });
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                let mut stream =
                    TcpStream::connect_timeout(&address, Duration::from_secs(2)).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                stream
                    .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                    .unwrap();
                let mut bytes = String::new();
                stream.read_to_string(&mut bytes).unwrap();
                assert!(bytes.starts_with("HTTP/1.1 200"), "{bytes}");
                assert!(bytes.split_once("\r\n\r\n").unwrap().1.contains("ok\n"));
            });
        }
    });
    TcpStream::connect(shutdown_address).unwrap();
    let status = (0..50).find_map(|_| {
        let done = server.try_wait().unwrap();
        if done.is_none() {
            std::thread::sleep(Duration::from_millis(100));
        }
        done
    });
    if status.is_none() {
        let _ = server.kill();
        let _ = server.wait();
        panic!(
            "service did not stop cleanly within 5 seconds ({address}, {shutdown_address}): {}",
            std::fs::read_to_string(stderr_path).unwrap()
        );
    }
    assert!(
        status.is_some_and(|status| status.success()),
        "service did not stop cleanly within 5 seconds: {status:?}"
    );
    let response = String::from_utf8(response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.split_once("\r\n\r\n").unwrap().1.contains("ok\n"));
}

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
    trial.source("use std; pub async fn run(value: u32) -> u32 { await std.task.suspend(); return value + 2; }");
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

    if let Some(composer) = std::env::var_os("ZEO_WAC") {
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
    let mismatch = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
    trial.source("use std; pub async fn handler_ping(value: u32) -> u32 { await std.task.suspend(); return value + 2; }");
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
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
    trial.source("use std; pub async fn handler_ping(value: u32) -> Result<u32, u32> { await std.task.suspend(); if value == 0 { return Result.Err(7); } return Result.Ok(value + 2); }");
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
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
    trial.source("use std; extern C fn resource_drop_record(id: u32) -> void; extern C fn resource_drop_count() -> u32; pub resource struct HandlesFile { id: u32 } pub fn handles_file_new(id: u32) -> HandlesFile { return new HandlesFile { id: id }; } pub fn handles_file_destructor(value: HandlesFile) -> void { const id = value.id; unsafe { std.ownership.assume_released(move value); resource_drop_record(id); } } pub async fn handles_accept(value: HandlesFile) -> u32 { const id = value.id; defer handles_file_destructor(move value); await std.task.suspend(); return id + 2; } pub fn handles_drops() -> u32 { unsafe { return resource_drop_count(); } }");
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
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
    trial.source("use std; extern C fn resource_drop_record(id: u32) -> void; extern C fn resource_drop_count() -> u32; pub resource struct HandlesFile { id: u32 } pub fn handles_file_new(id: u32) -> HandlesFile { return new HandlesFile { id: id }; } pub fn handles_file_destructor(value: HandlesFile) -> void { const id = value.id; unsafe { std.ownership.assume_released(move value); resource_drop_record(id); } } pub async fn handles_open(id: u32) -> Result<HandlesFile, u32> { await std.task.suspend(); if id == 0 { return Result.Err(7); } return Result.Ok(handles_file_new(id)); } pub fn handles_drops() -> u32 { unsafe { return resource_drop_count(); } }");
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
        r#"#include <stdbool.h>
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
"#,
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/app.wit"),
        "package demo:wait@0.1.0; world hello { export run: async func() -> u32; export cancel: async func() -> u32; }",
    )
    .unwrap();
    trial.source("use std; extern C fn native_wait_start() -> RawPointer; extern C fn native_wait_done(wait: RawPointer) -> bool; extern C fn native_wait_cancel(wait: RawPointer) -> void; extern C fn native_wait_release(wait: RawPointer) -> u32; fn start() -> RawPointer { unsafe { return native_wait_start(); } } fn done(wait: RawPointer) -> bool { unsafe { return native_wait_done(wait); } } fn cancel_wait(wait: RawPointer) -> void { unsafe { native_wait_cancel(wait); } } fn release(wait: RawPointer) -> u32 { unsafe { return native_wait_release(wait); } } pub async fn run() -> u32 { const wait = start(); while !done(wait) { await std.task.suspend(); } return release(wait) + 41; } pub async fn cancel() -> u32 { const wait = start(); cancel_wait(wait); while !done(wait) { await std.task.suspend(); } return release(wait) + 41; }");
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

#[test]
fn concurrent_async_exports_cancel_independently() {
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
        r#"#include <stdbool.h>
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
"#,
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/app.wit"),
        "package demo:asynctest@0.1.0; world hello { export run: async func(value: u32) -> u32; export drops: func(value: u32) -> u32; export cancels: func() -> u32; }",
    )
    .unwrap();
    trial.source("use std; extern C fn record_drop(id: u32) -> void; extern C fn count_drops(id: u32) -> u32; extern C fn count_cancels() -> u32; extern C fn native_wait_start() -> RawPointer; extern C fn native_wait_done(wait: RawPointer) -> bool; extern C fn native_wait_release(wait: RawPointer) -> void; fn start_wait() -> RawPointer { unsafe { return native_wait_start(); } } fn wait_done(wait: RawPointer) -> bool { unsafe { return native_wait_done(wait); } } fn release_wait(wait: RawPointer) -> void { unsafe { native_wait_release(wait); } } resource struct Owned { id: u32 } fn release(value: Owned) -> void { const id = value.id; unsafe { std.ownership.assume_released(move value); record_drop(id); } } pub async fn run(value: u32) -> u32 { const owned = new Owned { id: value }; defer release(move owned); if value == 40 { const wait = start_wait(); while !wait_done(wait) { await std.task.suspend(); } release_wait(wait); } else { await std.task.suspend(); } return value + 2; } pub fn drops(value: u32) -> u32 { unsafe { return count_drops(value); } } pub fn cancels() -> u32 { unsafe { return count_cancels(); } }");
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
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
    trial.source("use std; use wit; pub async fn run(value: u32) -> u32 { const sum = await wit.math_add(value); match await wit.math_compute(50) { Result.Err(code) => { if code != 7 { return 0; } } Result.Ok(_) => { return 0; } } const token = wit.math_token_new(11); var valid = false; match await wit.math_move_token(move token) { Result.Ok(returned) => { valid = wit.math_token_read(&returned) == 11; wit.math_token_drop(move returned); } Result.Err(_) => { return 0; } } if !valid || wit.math_drops() != 1 { return 0; } match await wit.math_compute(value) { Result.Ok(answer) => { return sum + answer - value; } Result.Err(_) => { return 0; } } } pub async fn cancel_run(mode: u32) -> u32 { if mode == 1 { await wit.math_enable(); } const token = wit.math_token_new(22 + mode); match await wit.math_move_token(move token) { Result.Ok(returned) => { wit.math_token_drop(move returned); return 0; } Result.Err(_) => { return 42; } } } pub fn drops() -> u32 { return wit.math_drops(); }");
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
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
    trial.source("use std; use wit; extern C fn record_drop(id: u32) -> void; extern C fn count_drops(id: u32) -> u32; resource struct Owned { id: u32 } fn release(value: Owned) -> void { const id = value.id; unsafe { std.ownership.assume_released(move value); record_drop(id); } } pub async fn run(value: u32) -> u32 { const owned = new Owned { id: value }; defer release(move owned); const added = await wit.add(value); return added + 1; } pub fn drops(value: u32) -> u32 { unsafe { return count_drops(value); } }");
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

#[test]
fn zeo_reads_a_wit_future_from_an_independent_component() {
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
    trial.source(r#"use std;
use wit;
async fn trigger() -> Result<u32, u32> { return Result.Ok(wit.trigger()); }
async fn trigger_result(kind: u32) -> Result<u32, u32> { return Result.Ok(wit.trigger_result(kind)); }
pub async fn run() -> u32 {
    const pending = wit.source();
    const cancel = std.cancel.source();
    const outcomes = await std.task.scoped(wit.future_u32_read(move pending), trigger(), &cancel);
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
    const answer_cancel = std.cancel.source();
    const answer_outcomes = await std.task.scoped(wit.future_result_u32_read(move answer), trigger_result(0), &answer_cancel);
    match answer_outcomes.0 {
        Result.Ok(payload) => { match payload { Result.Ok(number) => { if number != 40 { ok = false; } } Result.Err(_) => { ok = false; } } }
        Result.Err(_) => { ok = false; }
    }
    match answer_outcomes.1 { Result.Ok(sent) => { if sent != 1 { ok = false; } } Result.Err(_) => { ok = false; } }
    const error = wit.source_result(1);
    const error_cancel = std.cancel.source();
    const error_outcomes = await std.task.scoped(wit.future_result_u32_read(move error), trigger_result(1), &error_cancel);
    match error_outcomes.0 {
        Result.Ok(payload) => { match payload { Result.Err(code) => { if code != 7 { ok = false; } } Result.Ok(_) => { ok = false; } } }
        Result.Err(_) => { ok = false; }
    }
    match error_outcomes.1 { Result.Ok(sent) => { if sent != 1 { ok = false; } } Result.Err(_) => { ok = false; } }
    if !ok { return 0; }
    return value + 1;
}
"#);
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
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
        r#"use std;
use wit;
async fn trigger() -> Result<u32, u32> { return Result.Ok(wit.trigger()); }
async fn trigger_terminal() -> Result<u32, u32> { return Result.Ok(wit.trigger_terminal()); }
pub async fn run() -> u32 {
    var storage: [u8; 8] = [0; 8];
    var storage_b: [u8; 8] = [0; 8];
    var allocator = std.mem.fixed(&mut storage);
    var allocator_b = std.mem.fixed(&mut storage_b);
    defer std.mem.end(move allocator);
    defer std.mem.end(move allocator_b);
    var buffer = std.mem.allocate_or_panic(&mut allocator, 8, 0);
    var buffer_b = std.mem.allocate_or_panic(&mut allocator_b, 8, 0);
    defer std.mem.release(move buffer);
    defer std.mem.release(move buffer_b);
    const stream = wit.source();
    const stream_b = wit.source();
    defer wit.stream_u8_drop(move stream);
    defer wit.stream_u8_drop(move stream_b);
    const cancel = std.cancel.source();
    const outcomes = await std.task.scoped(wit.stream_u8_read(&stream, std.mem.slice_mut(&mut buffer)), wit.stream_u8_read(&stream_b, std.mem.slice_mut(&mut buffer_b)), trigger(), &cancel);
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
    { const bytes = std.mem.slice(&buffer); if bytes[0] != 1 || bytes[1] != 2 || bytes[2] != 3 || bytes[3] != 4 { return 0; } }
    { const bytes = std.mem.slice(&buffer_b); if bytes[0] != 5 || bytes[1] != 6 || bytes[2] != 7 { return 0; } }
    if wit.finish() != 1 { return 0; }
    match await wit.stream_u8_read(&stream, std.mem.slice_mut(&mut buffer)) {
        Result.Ok(part) => { if !part.eof || part.count != 0 { return 0; } }
        Result.Err(_) => { return 0; }
    }
    match await wit.stream_u8_read(&stream_b, std.mem.slice_mut(&mut buffer_b)) {
        Result.Ok(part) => { if !part.eof || part.count != 0 { return 0; } }
        Result.Err(_) => { return 0; }
    }
    const terminal = wit.terminal();
    const terminal_cancel = std.cancel.source();
    const outcome = await std.task.scoped(wit.future_result_u32_read(move terminal), trigger_terminal(), &terminal_cancel);
    var terminal_error = false;
    match outcome.0 {
        Result.Ok(result) => { match result { Result.Err(code) => { terminal_error = code == 7; } Result.Ok(_) => {} } }
        Result.Err(_) => {}
    }
    match outcome.1 { Result.Ok(sent) => { if sent != 1 { terminal_error = false; } } Result.Err(_) => { terminal_error = false; } }
    if terminal_error { return 42; }
    return 0;
}
"#,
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
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
        r#"use std;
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
    var allocator = std.mem.fixed(&mut storage);
    defer std.mem.end(move allocator);
    var buffer = std.mem.allocate_or_panic(&mut allocator, 4, 0);
    defer std.mem.release(move buffer);
    { var bytes = std.mem.slice_mut(&mut buffer); bytes[0] = 5; bytes[1] = 6; bytes[2] = 7; bytes[3] = 8; }
    const sent = await wit.stream_u8_write(&writer, std.mem.slice(&buffer));
    wit.stream_u8_drop_writer(move writer);
    match sent { Result.Ok(count) => { if count != 4 { valid = false; } } Result.Err(_) => { valid = false; } }
    if wit.finish() != 1 { valid = false; }
    if !valid { return 0; }
    return 42;
}
"#,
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
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
        r#"use std;
use wit;
pub async fn run() -> u32 {
    var storage: [u8; 8] = [0; 8];
    var allocator = std.mem.fixed(&mut storage);
    defer std.mem.end(move allocator);
    var buffer = std.mem.allocate_or_panic(&mut allocator, 8, 0);
    defer std.mem.release(move buffer);
    const stream = wit.source();
    defer wit.stream_u8_drop(move stream);
    match await wit.stream_u8_read(&stream, std.mem.slice_mut(&mut buffer)) {
        Result.Err(error) => { match error { wit.WitStreamError.Cancelled => { return wit.ack(); } } }
        _ => { return 0; }
    }
}
pub fn acks() -> u32 { return wit.count(); }
"#,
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

#[test]
fn named_wasi_tests_run_in_separate_components_with_source_diagnostics() {
    let Some(_) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    std::fs::create_dir_all(trial.0.join("src/testing")).unwrap();
    std::fs::write(
        trial.0.join("src/testing/testing.zeo"),
        "pub fn expect(value: bool) -> Result<void, i32> { if !value { return Result.Err(1); } return Result.Ok; }\n",
    ).unwrap();
    trial.source(
        "use testing;\nfn secret() -> i32 { return 42; }\nfn zero() -> i32 { return 0; }\ntest \"passes\" { try testing.expect(secret() == 42); }\ntest \"fails\" { try testing.expect(false); }\ntest \"trap\" { const value = 1 / zero(); try testing.expect(value == 0); }\n",
    );
    let list = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["test", "--target", "app", "--list"])
        .output()
        .unwrap();
    assert!(
        list.status.success(),
        "{}",
        String::from_utf8_lossy(&list.stderr)
    );
    let listed = String::from_utf8_lossy(&list.stdout);
    assert!(listed.contains("app::main::passes"), "{listed}");
    assert!(listed.contains("app::main::fails"), "{listed}");

    let pass = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["test", "--target", "app", "--filter", "passes"])
        .output()
        .unwrap();
    assert!(
        pass.status.success(),
        "{}{}",
        String::from_utf8_lossy(&pass.stdout),
        String::from_utf8_lossy(&pass.stderr)
    );
    assert!(String::from_utf8_lossy(&pass.stdout).contains("1 passed; 0 failed"));
    assert!(
        std::fs::read_dir(trial.0.join("build/tests"))
            .unwrap()
            .any(|entry| entry
                .unwrap()
                .path()
                .extension()
                .is_some_and(|extension| extension == "wasm"))
    );

    let failure = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["test", "--target", "app", "--filter", "fails"])
        .output()
        .unwrap();
    assert!(!failure.status.success());
    let report = String::from_utf8_lossy(&failure.stdout);
    assert!(
        report.contains("FAIL app::main::fails: propagated Result error"),
        "{report}"
    );
    assert!(report.contains("main.zeo:5:"), "{report}");
    assert!(report.contains("try testing.expect(false)"), "{report}");

    let trap = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["test", "--target", "app", "--filter", "trap"])
        .output()
        .unwrap();
    assert!(!trap.status.success());
    let report = String::from_utf8_lossy(&trap.stdout);
    assert!(
        report.contains("FAIL app::main::trap: runtime trap; exit"),
        "{report}"
    );
    assert!(report.contains("main.zeo:6:"), "{report}");

    let mut manifest = std::fs::read_to_string(trial.0.join("package.toml")).unwrap();
    manifest.push_str("\n[targets.guest_checks]\nkind = 'component'\nroot-module = 'tests.guest'\nworld = 'wasi:cli/command@0.3.0'\nintegration-test = true\n");
    std::fs::write(trial.0.join("package.toml"), manifest).unwrap();
    std::fs::create_dir_all(trial.0.join("src/tests/guest")).unwrap();
    std::fs::write(
        trial.0.join("src/tests/guest/main.zeo"),
        "use testing;\ntest \"integration\" { try testing.expect(true); }\n",
    )
    .unwrap();
    let integration = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["test", "--target", "guest_checks", "--allow-dir"])
        .arg(format!("{}::/fixture", trial.0.display()))
        .args(["--allow-env", "GUEST_CHECK=1"])
        .output()
        .unwrap();
    assert!(
        integration.status.success(),
        "{}{}",
        String::from_utf8_lossy(&integration.stdout),
        String::from_utf8_lossy(&integration.stderr)
    );
    assert!(
        String::from_utf8_lossy(&integration.stdout).contains("PASS guest_checks::integration")
    );

    let invalid_net = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args([
            "test",
            "--target",
            "guest_checks",
            "--allow-net",
            "example.com",
        ])
        .output()
        .unwrap();
    assert!(!invalid_net.status.success());
    assert!(String::from_utf8_lossy(&invalid_net.stderr).contains("--allow-net all"));
}

#[test]
fn component_packages_select_only_wasi_c_sources() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    std::fs::create_dir_all(trial.0.join("src/native")).unwrap();
    std::fs::write(
        trial.0.join("src/native/host.c"),
        "#error host source selected for WASI\n",
    )
    .unwrap();
    std::fs::write(
        trial.0.join("src/native/guest.c"),
        "int fixture_wasi_package_backend(void) { return 3; }\n",
    )
    .unwrap();
    std::fs::write(
        trial.0.join("src/native/common.c"),
        "int fixture_common_package_helper(void) { return 4; }\n",
    )
    .unwrap();
    for (host, archive) in [("windows-x64", "fake.lib"), ("linux-x64", "fake.a")] {
        let directory = trial.0.join("src/native/assets").join(host);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join(archive), b"not a real host archive").unwrap();
    }
    trial.source("extern C fn fixture_wasi_package_backend() -> i32;\nextern C fn fixture_common_package_helper() -> i32;\nfn main() -> i32 { unsafe { const value = fixture_wasi_package_backend() + fixture_common_package_helper(); if value != 7 { return 1; } } return 0; }\n");
    let manifest = std::fs::read_to_string(trial.0.join("package.toml")).unwrap();
    std::fs::write(
        trial.0.join("package.toml"),
        format!("common-sources = ['src/native/common.c']\nnative-sources = ['src/native/host.c']\nwasi-sources = ['src/native/guest.c']\n{manifest}\n[native-assets.windows-x64]\nlink-inputs = ['src/native/assets/windows-x64/fake.lib']\n[native-assets.linux-x64]\nlink-inputs = ['src/native/assets/linux-x64/fake.a']\n"),
    ).unwrap();
    let artifact = trial.build("iteration");
    let ran = Command::new(&tools.runtime)
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );

    let manifest = std::fs::read_to_string(trial.0.join("package.toml")).unwrap();
    std::fs::write(
        trial.0.join("package.toml"),
        manifest.replace("wasi-sources = ['src/native/guest.c']\n", ""),
    )
    .unwrap();
    let missing = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["build", "--profile", "iteration"])
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("no wasi-sources backend"));
    let inspection = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["component", "inspect"])
        .output()
        .unwrap();
    assert!(!inspection.status.success());
    let message = String::from_utf8_lossy(&inspection.stderr);
    assert!(message.contains("no wasi-sources backend"), "{message}");
    assert!(message.contains("add a wasi-sources backend"), "{message}");
}

#[test]
fn builds_and_runs_a_preview_three_command_component() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    for _ in 0..2 {
        trial.build("iteration");
    }
    let lock = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["lock", "package.toml"])
        .output()
        .unwrap();
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let locked = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["build", "--locked", "-o", "build/locked.wasm"])
        .output()
        .unwrap();
    assert!(
        locked.status.success(),
        "{}",
        String::from_utf8_lossy(&locked.stderr)
    );
    let artifact = trial.0.join("build/iteration.wasm");
    let binary = std::fs::read(&artifact).unwrap();
    assert!(binary.starts_with(b"\0asm\x0d\0\x01\0"));
    let run = Command::new(&tools.runtime)
        .arg("run")
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let wit = Command::new(&tools.validator)
        .args(["component", "wit"])
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(wit.status.success());
    assert!(
        String::from_utf8(wit.stdout)
            .unwrap()
            .contains("export wasi:cli/run@0.3.0;")
    );
}

#[test]
fn wasi_component_cache_reuses_valid_output_and_rebuilds_changed_or_damaged_inputs() {
    if installed_tools().is_none() {
        return;
    }
    let trial = Trial::new();
    let build = |profile: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .current_dir(&trial.0)
            .args(["build", "--profile", profile, "--explain", "--timings"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stderr).unwrap()
    };
    assert!(build("iteration").contains("link: linked"));
    let reused = build("iteration");
    assert!(reused.contains("link: reused"), "{reused}");
    assert!(reused.contains("\"wasm_backend\""), "{reused}");
    assert!(
        reused.contains("objects 0 reused, 0 compiled; link reused"),
        "{reused}"
    );

    trial.source("fn main() -> i32 { return 7; }\n");
    assert!(build("iteration").contains("link: linked"));
    assert!(build("shipping").contains("link: linked"));

    let directory = trial.0.join("build/.zeo-cache/wasm-components");
    for entry in std::fs::read_dir(directory).unwrap() {
        std::fs::write(entry.unwrap().path(), b"damaged cache entry").unwrap();
    }
    assert!(build("iteration").contains("link: linked"));
}

#[test]
fn zeo_run_requires_explicit_filesystem_environment_and_network_grants() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let zeo = env!("CARGO_BIN_EXE_zeo");
    let command = Command::new(zeo)
        .current_dir(&trial.0)
        .arg("run")
        .output()
        .unwrap();
    assert!(
        command.status.success(),
        "{}",
        String::from_utf8_lossy(&command.stderr)
    );

    let data = trial.0.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("hello.txt"), "hello").unwrap();
    let filesystem = trial.0.join("filesystem.c");
    std::fs::write(&filesystem, r#"#include <stdio.h>
#include <stdlib.h>
#include <string.h>
int main(void) {
    FILE *file = fopen("/data/hello.txt", "rb");
    if (!file) return 7;
    char data[6] = {0};
    size_t count = fread(data, 1, 5, file);
    fclose(file);
    const char *value = getenv("ZEO_PROBE");
    return count == 5 && memcmp(data, "hello", 5) == 0 && value && strcmp(value, "yes") == 0 ? 0 : 8;
}"#).unwrap();
    let filesystem_component = trial.0.join("filesystem.wasm");
    let compile = Command::new(&tools.sdk)
        .arg("--target=wasm32-wasip3")
        .arg(&filesystem)
        .arg("-o")
        .arg(&filesystem_component)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let allowed = Command::new(zeo)
        .args(["run"])
        .arg(&filesystem_component)
        .arg("--allow-dir")
        .arg(&data)
        .args(["--allow-env", "ZEO_PROBE=yes"])
        .output()
        .unwrap();
    assert!(
        allowed.status.success(),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    let denied = Command::new(zeo)
        .args(["run"])
        .arg(&filesystem_component)
        .args(["--allow-env", "ZEO_PROBE=yes"])
        .output()
        .unwrap();
    assert!(!denied.status.success());
    assert!(!String::from_utf8_lossy(&denied.stderr).contains("WASI host grants"));
    let denied = Command::new(zeo)
        .args(["run"])
        .arg(&filesystem_component)
        .arg("--allow-dir")
        .arg(&data)
        .output()
        .unwrap();
    assert!(!denied.status.success());

    let application = trial.0.join("application_error.c");
    std::fs::write(
        &application,
        "#include <stdio.h>\nint main(void) { fputs(\"ordinary app error\\n\", stderr); return 17; }\n",
    )
    .unwrap();
    let application_component = trial.0.join("application_error.wasm");
    let compile = Command::new(&tools.sdk)
        .arg("--target=wasm32-wasip3")
        .arg(&application)
        .arg("-o")
        .arg(&application_component)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let failed = Command::new(zeo)
        .arg("run")
        .arg(&application_component)
        .arg("--allow-dir")
        .arg(&data)
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert_eq!(
        String::from_utf8_lossy(&failed.stderr),
        "ordinary app error\n"
    );

    let network = trial.0.join("network.c");
    std::fs::write(
        &network,
        r#"#include <wasi/__generated_wasip3.h>
#include <sys/socket.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <errno.h>
#include <unistd.h>
int main(void) {
    wasip3_string_t name = {(uint8_t *)"localhost", 9};
    ip_name_lookup_list_ip_address_t addresses = {0};
    ip_name_lookup_error_code_t lookup_error = {0};
    if (!ip_name_lookup_resolve_addresses(&name, &addresses, &lookup_error)) return 4;
    if (!addresses.len) return 5;
    ip_name_lookup_list_ip_address_free(&addresses);
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) return 2;
    struct sockaddr_in address = {0};
    address.sin_family = AF_INET;
    address.sin_port = htons(1);
    address.sin_addr.s_addr = htonl(0x7f000001);
    int result = connect(fd, (struct sockaddr *)&address, sizeof(address));
    int failure = errno;
    close(fd);
    return result == 0 || failure == ECONNREFUSED ? 0 : 3;
}"#,
    )
    .unwrap();
    let network_component = trial.0.join("network.wasm");
    let compile = Command::new(&tools.sdk)
        .arg("--target=wasm32-wasip3")
        .arg(&network)
        .arg("-o")
        .arg(&network_component)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let denied = Command::new(zeo)
        .arg("run")
        .arg(&network_component)
        .output()
        .unwrap();
    assert!(!denied.status.success());
    assert!(!String::from_utf8_lossy(&denied.stderr).contains("WASI host grants"));
    let allowed = Command::new(zeo)
        .arg("run")
        .arg(&network_component)
        .args(["--allow-net", "all"])
        .output()
        .unwrap();
    assert!(
        allowed.status.success(),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    let domain = Command::new(zeo)
        .arg("run")
        .arg(&network_component)
        .args(["--allow-net", "example.com"])
        .output()
        .unwrap();
    assert!(!domain.status.success());
    assert!(String::from_utf8_lossy(&domain.stderr).contains("full network inheritance"));
}

#[test]
fn wasm_guest_preserves_numeric_ownership_and_checked_failure_semantics() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    trial.source(
        r#"use std;
fn main() -> i32 {
    const tiny: f32 = 1.401298464324817e-45;
    const zero: f32 = 0.0;
    const a: f32 = 1.00000011920928955078125;
    const b: f32 = 0.99999988079071044921875;
    const tiny64: f64 = 4.9406564584124654e-324;
    const max64: f64 = 1.7976931348623157e308;
    const c: f64 = 1.0000000000000002220446049250313080847263336181640625;
    const d: f64 = 0.9999999999999997779553950749686919152736663818359375;
    const wide: u128 = 18446744073709551616;
    if tiny <= zero || tiny * 0.5 != zero { return 1; }
    if !std.num.signbit(-zero) || std.num.signbit(zero) { return 2; }
    if std.num.to_bits(std.num.from_bits(f32, 0x80000000)) != 0x80000000 { return 9; }
    if std.num.to_bits(std.num.from_bits(f64, 0x7ff8000000001234)) != 0x7ff8000000001234 { return 10; }
    if std.num.fma(a, b, -1.0) != -1.4210854715202004e-14 { return 3; }
    if tiny64 <= 0.0 || tiny64 * 0.5 != 0.0 { return 6; }
    if !std.num.is_inf(max64 * 2.0) || !std.num.is_nan(0.0 / 0.0) { return 7; }
    if std.num.fma(c, d, -1.0) != -4.930380657631324e-32 { return 8; }
    if wide / 2 != 9223372036854775808 { return 4; }
    if !std.num.is_ok(std.num.exact(u8, 255)) { return 5; }
    return 0;
}"#,
    );
    for profile in ["debug", "iteration", "shipping"] {
        let artifact = trial.build(profile);
        let run = Command::new(&tools.runtime)
            .arg("run")
            .arg(&artifact)
            .output()
            .unwrap();
        assert_eq!(
            run.status.code(),
            Some(0),
            "{profile}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
    trial.source(
        r#"use std;
resource struct Handle { id: i32 }
fn release(handle: Handle) -> void { unsafe { std.ownership.assume_released(move handle); } }
fn compute() -> Result<i32, i32> {
    const handle = new Handle { id: 42 };
    const answer = handle.id;
    release(move handle);
    return Result.Ok(answer);
}
fn main() -> i32 {
    match compute() {
        Result.Ok(value) => { return value - 42; }
        Result.Err(_) => { return 1; }
    }
}"#,
    );
    let artifact = trial.build("iteration");
    let run = Command::new(&tools.runtime)
        .arg("run")
        .arg(&artifact)
        .output()
        .unwrap();
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );

    trial.source("fn divide(a: i32, b: i32) -> i32 { return a / b; } fn main() -> i32 { return divide(1, 0); }");
    let artifact = trial.build("iteration");
    let run = Command::new(&tools.runtime)
        .arg("run")
        .arg(&artifact)
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(101));
    assert!(String::from_utf8_lossy(&run.stderr).contains("Zeo panic: division by zero"));

    trial.source("fn at(index: usize) -> i32 { const values = [1, 2]; return values[index]; } fn main() -> i32 { return at(2); }");
    let artifact = trial.build("iteration");
    let run = Command::new(&tools.runtime)
        .arg("run")
        .arg(&artifact)
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(101));
    assert!(String::from_utf8_lossy(&run.stderr).contains("Zeo panic: array index out of bounds"));
}

#[test]
fn wasm_target_rejects_host_ffi_and_shared_atomics_before_linking() {
    let trial = Trial::new();
    for (source, expected) in [
        (
            "extern C fn answer() -> i32; fn main() -> i32 { return 0; }",
            "C declarations on this target require package-local common-sources or wasi-sources",
        ),
        (
            "use std; static VALUE: AtomicI32 = std.atomic.i32(42); fn main() -> i32 { return std.atomic.load(&VALUE); }",
            "target does not provide declared lock-free 32-bit atomics",
        ),
    ] {
        trial.source(source);
        let check = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .current_dir(&trial.0)
            .args(["check", "package.toml", "--target", "app"])
            .output()
            .unwrap();
        assert!(!check.status.success());
        assert!(
            String::from_utf8_lossy(&check.stderr).contains(expected),
            "{}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
}

#[test]
fn dependency_c_backend_does_not_authorize_root_c_declarations() {
    let trial = Trial::new();
    let support = trial.0.join("support");
    std::fs::create_dir_all(support.join("src/native")).unwrap();
    std::fs::create_dir_all(support.join("src/api")).unwrap();
    std::fs::write(
        support.join("package.toml"),
        "manifest-version = 1\nwasi-sources = ['src/native/support.c']\n[package]\nname = 'support'\nversion = '0.1.0'\nsource-root = 'src'\nnamespace = 'support'\n",
    )
    .unwrap();
    std::fs::write(
        support.join("src/native/support.c"),
        "int support_answer(void) { return 42; }\n",
    )
    .unwrap();
    std::fs::write(
        support.join("src/api/api.zeo"),
        "extern C fn support_answer() -> i32;\npub fn answer() -> i32 { unsafe { return support_answer(); } }\n",
    )
    .unwrap();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        format!("{text}\n[dependencies]\nsupport = {{ path = 'support' }}\n"),
    )
    .unwrap();
    trial.source("use support.api as api;\nextern C fn unauthorized() -> i32;\nfn main() -> i32 { return api.answer(); }\n");
    let lock = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["lock", "package.toml"])
        .output()
        .unwrap();
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let check = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!check.status.success());
    let message = String::from_utf8_lossy(&check.stderr);
    assert!(
        message.contains("C declarations on this target require package-local"),
        "{message}"
    );
    assert!(message.contains("unauthorized"), "{message}");

    trial.source("use support.api as api;\nexport C fn callback() -> i32 { return api.answer(); }\nfn main() -> i32 { return callback() - 42; }\n");
    let check = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
}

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
    let check = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let mismatch = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let check = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let mismatch = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
    let interface = r#"interface handles {
        resource file { constructor(id: u32); read: func() -> u32; }
        record holder { file: file, marker: u32 }
        variant choice { file(file), empty }
        take: func(file: file) -> u32;
        open: func(id: u32) -> result<file, u32>;
        inspect: func(value: result<file, u32>) -> u32;
        hold: func(value: holder) -> u32;
        choose: func(value: choice) -> choice;
        drops: func() -> u32;
    }"#;
    let package = format!("package demo:resourceprobe@0.1.0; {interface}");
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/app.wit"),
        format!("{package} world app {{ import handles; export run: func() -> u32; }}"),
    )
    .unwrap();
    trial.source(
        "use wit; pub fn run() -> u32 { const first = wit.handles_file_new(21); const read = wit.handles_file_read(&first); const taken = wit.handles_take(move first); const second = wit.handles_file_new(7); wit.handles_file_drop(move second); var opened: u32 = 0; match wit.handles_open(9) { Result.Ok(file) => { opened = wit.handles_file_read(&file); wit.handles_file_drop(move file); } Result.Err(error) => { return error; } } match wit.handles_open(0) { Result.Ok(file) => { wit.handles_file_drop(move file); return 900; } Result.Err(error) => { if error != 7 { return 901; } } } const inspected = wit.handles_inspect(Result.Ok(wit.handles_file_new(11))); const failed = wit.handles_inspect(Result.Err(7)); const held = wit.handles_hold(new wit.HandlesHolder { file: wit.handles_file_new(13), marker: 4 }); var chosen: u32 = 0; match wit.handles_choose(wit.HandlesChoice.File(wit.handles_file_new(15))) { wit.HandlesChoice.File(file) => { chosen = wit.handles_file_read(&file); wit.handles_file_drop(move file); } wit.HandlesChoice.Empty => { return 902; } } match wit.handles_choose(wit.HandlesChoice.Empty) { wit.HandlesChoice.Empty => {} wit.HandlesChoice.File(file) => { wit.handles_file_drop(move file); return 903; } } return read + taken + opened + inspected + failed + held + chosen + wit.handles_drops() * 100; }",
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

    trial.source("use wit; pub fn run() -> u32 { const file = new wit.HandlesFile { handle: 1 }; wit.handles_file_drop(move file); return 0; }");
    let forge = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let escape = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    trial.source("use wit; pub fn run() -> u32 { const holder = new wit.HandlesHolder { file: wit.handles_file_new(13), marker: 4 }; const copy = holder; wit.handles_hold(move holder); return wit.handles_hold(move copy); }");
    let copied = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let copied_variant = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
    trial.source("use std; use wit; fn fail() -> Result<u32, u32> { const file = wit.handles_file_new(41); defer wit.handles_file_drop(move file); return Result.Err(7); } pub async fn run() -> u32 { match fail() { Result.Err(code) => { if code != 7 { return 0; } } Result.Ok(value) => { return value; } } const file = wit.handles_file_new(42); defer wit.handles_file_drop(move file); await std.task.suspend(); return 42; } pub fn drops() -> u32 { return wit.handles_drops(); }");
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
    trial.source("use std; extern C fn resource_drop_record(id: u32) -> void; extern C fn resource_drop_count() -> u32; pub resource struct HandlesFile { id: u32 } pub struct HandlesHolder { pub file: HandlesFile, pub marker: u32 } pub enum HandlesChoice { File(HandlesFile), Empty } pub fn handles_file_new(id: u32) -> HandlesFile { return new HandlesFile { id: id }; } pub fn handles_file_read(file: &HandlesFile) -> u32 { return (*file).id; } pub fn handles_take(file: HandlesFile) -> u32 { const id = file.id; handles_file_destructor(move file); return id; } pub fn handles_open(id: u32) -> Result<HandlesFile, u32> { if id == 0 { return Result.Err(7); } return Result.Ok(handles_file_new(id)); } pub fn handles_receive(value: Result<HandlesFile, u32>) -> u32 { match move value { Result.Ok(file) => { const id = file.id; handles_file_destructor(move file); return id; } Result.Err(error) => { return error; } } } pub fn handles_make_holder(id: u32) -> HandlesHolder { return new HandlesHolder { file: handles_file_new(id), marker: 5 }; } pub fn handles_use_holder(value: HandlesHolder) -> u32 { const answer = value.file.id + value.marker; handles_file_destructor(move value.file); return answer; } pub fn handles_echo_choice(value: HandlesChoice) -> HandlesChoice { return move value; } pub fn handles_file_destructor(file: HandlesFile) -> void { const id = file.id; unsafe { std.ownership.assume_released(move file); resource_drop_record(id); } } pub fn drops() -> u32 { unsafe { return resource_drop_count(); } }");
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
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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

    trial.source("use std; pub resource struct HandlesFile { id: u32 } pub struct HandlesHolder { pub file: HandlesFile, pub marker: u32 } pub enum HandlesChoice { File(HandlesFile), Empty } pub fn handles_file_new(id: u32) -> HandlesFile { return new HandlesFile { id: id }; } pub fn handles_file_read(file: &HandlesFile) -> u32 { return (*file).id; } pub fn handles_take(file: HandlesFile) -> u32 { const id = file.id; unsafe { std.ownership.assume_released(move file); } return id; } pub fn handles_open(id: u32) -> Result<HandlesFile, u32> { return Result.Ok(handles_file_new(id)); } pub fn handles_receive(value: Result<HandlesFile, u32>) -> u32 { match move value { Result.Ok(file) => { const id = file.id; unsafe { std.ownership.assume_released(move file); } return id; } Result.Err(error) => { return error; } } } pub fn handles_make_holder(id: u32) -> HandlesHolder { return new HandlesHolder { file: handles_file_new(id), marker: 5 }; } pub fn handles_use_holder(value: HandlesHolder) -> u32 { const answer = value.file.id + value.marker; unsafe { std.ownership.assume_released(move value.file); } return answer; } pub fn handles_echo_choice(value: HandlesChoice) -> HandlesChoice { return move value; } pub fn drops() -> u32 { return 0; }");
    let missing_destructor = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    trial.source("use std; pub resource struct HandlesFile { id: u32 } pub fn handles_file_destructor(file: HandlesFile) -> void { unsafe { std.ownership.assume_released(move file); } }");
    let missing_record = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    trial.source("use std; pub resource struct HandlesFile { id: u32 } pub struct HandlesHolder { pub file: HandlesFile, pub marker: u32 } pub fn handles_file_destructor(file: HandlesFile) -> void { unsafe { std.ownership.assume_released(move file); } }");
    let missing_variant = Command::new(env!("CARGO_BIN_EXE_zeo"))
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

fn record_round_trip(zeo_imports: bool) {
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
        text.replace("wasi:cli/command@0.3.0", "demo:shapes/app@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    let interface =
        "interface math { record pair { x: s32, y: s32 } add: func(value: pair) -> pair; }";
    let package = format!("package demo:shapes@0.1.0; {interface} ");
    let (guest_world, peer_world, guest_source, peer_body, peer_name) = if zeo_imports {
        (
            "world app { import math; export run: func(a: s32, b: s32) -> s32; }",
            "world provider { export math; }",
            "use wit; pub fn run(a: i32, b: i32) -> i32 { const pair = new wit.MathPair { x: a, y: b }; const answer = wit.math_add(pair); return answer.x + answer.y; }",
            "#include \"provider.h\"\nvoid exports_demo_shapes_math_add(exports_demo_shapes_math_pair_t *value, exports_demo_shapes_math_pair_t *ret) { ret->x = value->x + 1; ret->y = value->y + 1; }",
            "provider",
        )
    } else {
        (
            "world app { export math; }",
            "world consumer { import math; export run: func(a: s32, b: s32) -> s32; }",
            "use wit; pub fn math_add(value: wit.MathPair) -> wit.MathPair { return new wit.MathPair { x: value.x + 1, y: value.y + 1 }; }",
            "#include \"consumer.h\"\nint32_t exports_consumer_run(int32_t a, int32_t b) { demo_shapes_math_pair_t input = { a, b }; demo_shapes_math_pair_t output; demo_shapes_math_add(&input, &output); return output.x + output.y; }",
            "consumer",
        )
    };
    std::fs::write(
        trial.0.join("wit/api.wit"),
        format!("{package}{guest_world}"),
    )
    .unwrap();
    trial.source(guest_source);
    let guest = trial.build("iteration");
    let peer = trial.0.join("peer");
    let wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(wit.join("peer.wit"), format!("{package}{peer_world}")).unwrap();
    let generation = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&wit)
        .arg("--world")
        .arg(format!("demo:shapes/{peer_name}@0.1.0"))
        .arg("--out-dir")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        generation.status.success(),
        "{}",
        String::from_utf8_lossy(&generation.stderr)
    );
    let implementation = peer.join("impl.c");
    std::fs::write(&implementation, peer_body).unwrap();
    let peer_component = peer.join("peer.wasm");
    let compile = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg(&implementation)
        .arg(generated.join(format!("{peer_name}.c")))
        .arg(generated.join(format!("{peer_name}_component_type.o")))
        .arg("-I")
        .arg(&generated)
        .arg("-o")
        .arg(&peer_component)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let composed = trial.0.join("composed.wasm");
    let (root, plug) = if zeo_imports {
        (&guest, &peer_component)
    } else {
        (&peer_component, &guest)
    };
    let composition = Command::new(composer)
        .arg("plug")
        .arg(root)
        .arg("--plug")
        .arg(plug)
        .arg("-o")
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        composition.status.success(),
        "{}",
        String::from_utf8_lossy(&composition.stderr)
    );
    let run = Command::new(&tools.runtime)
        .args(["run", "--invoke", "run(20,21)"])
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8(run.stdout).unwrap().trim(), "43");
}

#[test]
fn zeo_imports_an_independent_c_record_interface() {
    record_round_trip(true);
}

#[test]
fn zeo_exports_a_record_interface_to_an_independent_c_component() {
    record_round_trip(false);
}

#[test]
fn world_type_aliases_round_trip_with_an_independent_c_component() {
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
        text.replace("wasi:cli/command@0.3.0", "demo:alias/app@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    let shapes = "interface shapes { record pair { left: s32, right: s32 } record box { item: pair, extra: s32 } variant choice { no, number(s32), pair(pair) } }";
    std::fs::write(trial.0.join("wit/api.wit"), format!("package demo:alias@0.1.0; {shapes} world app {{ use shapes.{{pair, box, choice}}; export inspect: func(value: pair) -> s32; export total: func(value: box) -> s32; export choose: func(value: choice) -> s32; export echo-choice: func(value: choice) -> choice; export bounce: func(value: option<pair>) -> option<pair>; export outcome: func(value: result<pair, s32>) -> result<pair, s32>; }}")).unwrap();
    trial.source("use wit; pub fn inspect(value: wit.ShapesPair) -> i32 { return value.left + value.right; } pub fn total(value: wit.ShapesBox) -> i32 { return value.item.left + value.item.right + value.extra; } pub fn choose(value: wit.ShapesChoice) -> i32 { match value { wit.ShapesChoice.No => { return 0; } wit.ShapesChoice.Number(number) => { return number; } wit.ShapesChoice.Pair(pair) => { return pair.left + pair.right; } } } pub fn echo_choice(value: wit.ShapesChoice) -> wit.ShapesChoice { return value; } pub fn bounce(value: Option<wit.ShapesPair>) -> Option<wit.ShapesPair> { return value; } pub fn outcome(value: Result<wit.ShapesPair, i32>) -> Result<wit.ShapesPair, i32> { return value; }");
    let guest = trial.build("iteration");

    let peer = trial.0.join("peer");
    let wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(wit.join("peer.wit"), format!("package demo:alias@0.1.0; {shapes} world consumer {{ use shapes.{{pair, box, choice}}; import inspect: func(value: pair) -> s32; import total: func(value: box) -> s32; import choose: func(value: choice) -> s32; import echo-choice: func(value: choice) -> choice; import bounce: func(value: option<pair>) -> option<pair>; import outcome: func(value: result<pair, s32>) -> result<pair, s32>; export run: func() -> s32; export invalid-tag: func() -> s32; }}")).unwrap();
    let generation = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&wit)
        .args(["--world", "consumer", "--out-dir"])
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        generation.status.success(),
        "{}",
        String::from_utf8_lossy(&generation.stderr)
    );
    std::fs::write(peer.join("peer.c"), "#include \"consumer.h\"\n__attribute__((__import_module__(\"$root\"), __import_name__(\"choose\"))) extern int32_t __wasm_import_consumer_choose(int32_t, int32_t, int32_t);\nint32_t exports_consumer_run(void) { consumer_pair_t value = {2, 3}; consumer_pair_t bounced = {0}; consumer_pair_t out = {0}; int32_t error = 0; consumer_result_pair_s32_t good = {0}; good.val.ok = value; consumer_result_pair_s32_t bad = {0}; bad.is_err = true; bad.val.err = 7; consumer_box_t box = { .item = {2, 3}, .extra = 37 }; consumer_choice_t choice = {0}; choice.tag = 1; choice.val.number = 37; consumer_choice_t pair_choice = {0}; pair_choice.tag = 2; pair_choice.val.pair = value; consumer_choice_t echoed = {0}; if (consumer_bounce(NULL, &bounced)) return -1; if (!consumer_bounce(&value, &bounced)) return -2; if (!consumer_outcome(&good, &out, &error)) return -3; if (consumer_outcome(&bad, &out, &error)) return -4; consumer_echo_choice(&pair_choice, &echoed); if (echoed.tag != 2) return -5; return consumer_inspect(&value) + consumer_total(&box) + consumer_choose(&choice) + consumer_choose(&pair_choice) + echoed.val.pair.left + echoed.val.pair.right + bounced.left + bounced.right + out.left + out.right + error; }\nint32_t exports_consumer_invalid_tag(void) { return __wasm_import_consumer_choose(3, 0, 0); }\n").unwrap();
    let component = peer.join("peer.wasm");
    let compile = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg(peer.join("peer.c"))
        .arg(generated.join("consumer.c"))
        .arg(generated.join("consumer_component_type.o"))
        .arg("-I")
        .arg(&generated)
        .arg("-o")
        .arg(&component)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let composed = trial.0.join("composed.wasm");
    let composition = Command::new(composer)
        .arg("plug")
        .arg(&component)
        .arg("--plug")
        .arg(&guest)
        .arg("-o")
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        composition.status.success(),
        "{}",
        String::from_utf8_lossy(&composition.stderr)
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
    assert_eq!(String::from_utf8(run.stdout).unwrap().trim(), "111");
    let invalid = Command::new(&tools.runtime)
        .args(["run", "--invoke", "invalid-tag()"])
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        !invalid.status.success(),
        "invalid WIT tag was accepted: stdout={} stderr={}",
        String::from_utf8_lossy(&invalid.stdout),
        String::from_utf8_lossy(&invalid.stderr)
    );
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("invalid variant discriminant"));
}

#[test]
fn component_inspection_reports_host_imports_and_world_mismatches() {
    let Some(_) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let built = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .arg("build")
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let inspected = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["component", "inspect"])
        .output()
        .unwrap();
    assert!(
        inspected.status.success(),
        "{}",
        String::from_utf8_lossy(&inspected.stderr)
    );
    let report = String::from_utf8(inspected.stdout).unwrap();
    assert!(report.contains("world: wasi:cli/command@0.3.0"), "{report}");
    assert!(report.contains("sha256: "), "{report}");
    assert!(report.contains("imports (host requirements):"), "{report}");
    assert!(report.contains("wasi:cli/run@0.3.0"), "{report}");
    let artifact = trial.0.join("build/app.wasm");
    let mismatch = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .args(["component", "inspect"])
        .arg(&artifact)
        .args(["--world", "wasi:cli/command@0.3.1"])
        .output()
        .unwrap();
    assert!(!mismatch.status.success());
    assert!(
        String::from_utf8_lossy(&mismatch.stderr).contains("does not export wasi:cli/run@0.3.1")
    );
    let prerelease = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .args(["component", "inspect"])
        .arg(&artifact)
        .args(["--world", "wasi:cli/command@0.3.0-rc.1"])
        .output()
        .unwrap();
    assert!(!prerelease.status.success());
    assert!(String::from_utf8_lossy(&prerelease.stderr).contains("prerelease WIT version"));

    let custom = Trial::new();
    let manifest = custom.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:inspect/app@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(custom.0.join("wit")).unwrap();
    std::fs::write(custom.0.join("wit/api.wit"), "package demo:inspect@0.1.0; world app { export answer: func() -> s32; } world other { export different: func() -> s32; }").unwrap();
    custom.source("pub fn answer() -> i32 { return 42; }");
    let built = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&custom.0)
        .arg("build")
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let inspected = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&custom.0)
        .args(["component", "inspect"])
        .output()
        .unwrap();
    assert!(
        inspected.status.success(),
        "{}",
        String::from_utf8_lossy(&inspected.stderr)
    );
    assert!(String::from_utf8_lossy(&inspected.stdout).contains("answer:"));
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("demo:inspect/app@0.1.0", "demo:inspect/other@0.1.0"),
    )
    .unwrap();
    let wrong_world = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&custom.0)
        .args(["component", "inspect"])
        .output()
        .unwrap();
    assert!(!wrong_world.status.success());
    assert!(String::from_utf8_lossy(&wrong_world.stderr).contains("missing WIT export different:"));
}

#[test]
fn wasi_031_command_builds_with_patched_startup() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let source = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, source.replace("command@0.3.0", "command@0.3.1")).unwrap();
    let checked = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .arg("check")
        .arg(&manifest)
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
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
    let wit = String::from_utf8(wit.stdout).unwrap();
    assert!(wit.contains("export wasi:cli/run@0.3.1;"), "{wit}");
    assert!(!wit.contains("export wasi:cli/run@0.3.0;"), "{wit}");
    let run = Command::new(&tools.runtime)
        .arg("run")
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn unsupported_nested_wit_shape_points_to_source() {
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:nested/app@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/api.wit"),
        "package demo:nested@0.1.0; world app { export consume: func(values: list<option<s32>>) -> s32; }",
    )
    .unwrap();
    trial.source("pub fn consume(values: i32) -> i32 { return values; }");
    let check = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!check.status.success());
    let message = String::from_utf8_lossy(&check.stderr);
    assert!(message.contains("api.wit:1:"), "{message}");
    assert!(message.contains("WIT lists currently require"), "{message}");

    std::fs::write(trial.0.join("wit/api.wit"), "package demo:nested@0.1.0; interface shapes { resource file; record inner { file: file } record outer { inner: inner } consume: func(value: outer); } world app { import shapes; }").unwrap();
    let nested_owner = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!nested_owner.status.success());
    let message = String::from_utf8_lossy(&nested_owner.stderr);
    assert!(message.contains("api.wit:1:"), "{message}");
    assert!(message.contains("nested WIT resource records"), "{message}");

    std::fs::write(trial.0.join("wit/api.wit"), "package demo:nested@0.1.0; interface shapes { resource file; record holder { file: borrow<file> } consume: func(value: holder); } world app { import shapes; }").unwrap();
    let borrowed_field = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!borrowed_field.status.success());
    let message = String::from_utf8_lossy(&borrowed_field.stderr);
    assert!(message.contains("api.wit:1:"), "{message}");
    assert!(
        message.contains("borrowed WIT resource fields"),
        "{message}"
    );

    std::fs::write(trial.0.join("wit/api.wit"), "package demo:nested@0.1.0; world app { export consume: async func(value: result<s32, s32>) -> result<s32, s32>; }").unwrap();
    let async_parameter = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!async_parameter.status.success());
    let message = String::from_utf8_lossy(&async_parameter.stderr);
    assert!(message.contains("api.wit:1:"), "{message}");
    assert!(
        message.contains("freestanding scalar signature"),
        "{message}"
    );
}

#[test]
fn record_export_signature_mismatch_points_to_wit_contract() {
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:shapes/app@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(trial.0.join("wit/api.wit"), "package demo:shapes@0.1.0; interface math { record pair { x: s32, y: s32 } add: func(value: pair) -> pair; } world app { export math; }").unwrap();
    trial.source("pub fn math_add(value: i32) -> i32 { return value; }");
    let check = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!check.status.success());
    let message = String::from_utf8_lossy(&check.stderr);
    assert!(message.contains("MathPair"), "{message}");
    assert!(message.contains("WIT contract declared here"), "{message}");
}

fn aggregate_round_trip(zeo_imports: bool, kind: &str) {
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
        return;
    };
    let Some(tools) = installed_tools() else {
        return;
    };
    let (declaration, signature, import_source, export_source, provider_body, consumer_body) =
        match kind {
            "option" => (
                "",
                "option<s32>",
                "use wit; pub fn run(value: i32) -> i32 { match wit.ops_bounce(Option.None) { Option.None => {} _ => { return -1; } } match wit.ops_bounce(Option.Some(value)) { Option.Some(n) => { return n; } _ => { return -2; } } }",
                "use wit; pub fn ops_bounce(value: Option<i32>) -> Option<i32> { match value { Option.None => { return Option.None; } Option.Some(n) => { return Option.Some(n + 1); } } }",
                "#include \"provider.h\"\nbool exports_demo_sum_ops_bounce(int32_t *value, int32_t *ret) { if (!value) return false; *ret = *value + 1; return true; }",
                "#include \"consumer.h\"\nint32_t exports_consumer_run(int32_t value) { int32_t out = 0; if (demo_sum_ops_bounce(NULL, &out)) return -1; if (!demo_sum_ops_bounce(&value, &out)) return -2; return out; }",
            ),
            "result" => (
                "",
                "result<s32, s32>",
                "use wit; pub fn run(value: i32) -> i32 { match wit.ops_bounce(Result.Err(7)) { Result.Err(n) => { if n != 8 { return -1; } } _ => { return -2; } } match wit.ops_bounce(Result.Ok(value)) { Result.Ok(n) => { return n; } _ => { return -3; } } }",
                "use wit; pub fn ops_bounce(value: Result<i32, i32>) -> Result<i32, i32> { match value { Result.Ok(n) => { return Result.Ok(n + 1); } Result.Err(n) => { return Result.Err(n + 1); } } }",
                "#include \"provider.h\"\nbool exports_demo_sum_ops_bounce(exports_demo_sum_ops_result_s32_s32_t *value, int32_t *ret, int32_t *err) { if (value->is_err) { *err = value->val.err + 1; return false; } *ret = value->val.ok + 1; return true; }",
                "#include \"consumer.h\"\nint32_t exports_consumer_run(int32_t value) { demo_sum_ops_result_s32_s32_t in = {0}; int32_t ok = 0, err = 0; in.is_err = true; in.val.err = 7; if (demo_sum_ops_bounce(&in, &ok, &err) || err != 8) return -1; in.is_err = false; in.val.ok = value; if (!demo_sum_ops_bounce(&in, &ok, &err)) return -2; return ok; }",
            ),
            "variant" => (
                "variant pick { no, number(s32), flag(bool) }",
                "pick",
                "use wit; pub fn run(value: i32) -> i32 { match wit.ops_bounce(wit.OpsPick.No) { wit.OpsPick.No => {} _ => { return -1; } } match wit.ops_bounce(wit.OpsPick.Flag(true)) { wit.OpsPick.Flag(b) => { if !b { return -2; } } _ => { return -3; } } match wit.ops_bounce(wit.OpsPick.Number(value)) { wit.OpsPick.Number(n) => { return n; } _ => { return -4; } } }",
                "use wit; pub fn ops_bounce(value: wit.OpsPick) -> wit.OpsPick { match value { wit.OpsPick.No => { return wit.OpsPick.No; } wit.OpsPick.Flag(b) => { return wit.OpsPick.Flag(b); } wit.OpsPick.Number(n) => { return wit.OpsPick.Number(n + 1); } } }",
                "#include \"provider.h\"\nvoid exports_demo_sum_ops_bounce(exports_demo_sum_ops_pick_t *value, exports_demo_sum_ops_pick_t *ret) { *ret = *value; if (ret->tag == 1) ret->val.number += 1; }",
                "#include \"consumer.h\"\nint32_t exports_consumer_run(int32_t value) { demo_sum_ops_pick_t in = {0}, out = {0}; demo_sum_ops_bounce(&in, &out); if (out.tag != 0) return -1; in.tag = 2; in.val.flag = true; demo_sum_ops_bounce(&in, &out); if (out.tag != 2 || !out.val.flag) return -2; in.tag = 1; in.val.number = value; demo_sum_ops_bounce(&in, &out); return out.tag == 1 ? out.val.number : -3; }",
            ),
            _ => unreachable!(),
        };
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:sum/app@0.1.0"),
    )
    .unwrap();
    let interface = format!(
        "interface ops {{ {declaration} bounce: func(value: {signature}) -> {signature}; }}"
    );
    let package = format!("package demo:sum@0.1.0; {interface}");
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/api.wit"),
        format!(
            "{package} world app {{ {} }}",
            if zeo_imports {
                "import ops; export run: func(value: s32) -> s32;"
            } else {
                "export ops;"
            }
        ),
    )
    .unwrap();
    trial.source(if zeo_imports {
        import_source
    } else {
        export_source
    });
    let guest = trial.build("iteration");
    let peer_name = if zeo_imports { "provider" } else { "consumer" };
    let peer = trial.0.join("peer");
    let wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(
        wit.join("peer.wit"),
        format!(
            "{package} world {peer_name} {{ {} }}",
            if zeo_imports {
                "export ops;"
            } else {
                "import ops; export run: func(value: s32) -> s32;"
            }
        ),
    )
    .unwrap();
    let generation = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&wit)
        .arg("--world")
        .arg(format!("demo:sum/{peer_name}@0.1.0"))
        .arg("--out-dir")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        generation.status.success(),
        "{}",
        String::from_utf8_lossy(&generation.stderr)
    );
    let implementation = peer.join("impl.c");
    std::fs::write(
        &implementation,
        if zeo_imports {
            provider_body
        } else {
            consumer_body
        },
    )
    .unwrap();
    let peer_component = peer.join("peer.wasm");
    let compile = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg(&implementation)
        .arg(generated.join(format!("{peer_name}.c")))
        .arg(generated.join(format!("{peer_name}_component_type.o")))
        .arg("-I")
        .arg(&generated)
        .arg("-o")
        .arg(&peer_component)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let composed = trial.0.join("composed.wasm");
    let (root, plug) = if zeo_imports {
        (&guest, &peer_component)
    } else {
        (&peer_component, &guest)
    };
    let composition = Command::new(composer)
        .arg("plug")
        .arg(root)
        .arg("--plug")
        .arg(plug)
        .arg("-o")
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        composition.status.success(),
        "{}",
        String::from_utf8_lossy(&composition.stderr)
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
fn zeo_imports_options_results_and_variants_from_c() {
    for kind in ["option", "result", "variant"] {
        aggregate_round_trip(true, kind);
    }
}

#[test]
fn zeo_exports_options_results_and_variants_to_c() {
    for kind in ["option", "result", "variant"] {
        aggregate_round_trip(false, kind);
    }
}

#[test]
fn zeo_forwards_strings_and_byte_lists_between_independent_c_components() {
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
        return;
    };
    let Some(tools) = installed_tools() else {
        return;
    };
    for kind in ["string", "list<u8>"] {
        let trial = Trial::new();
        let manifest = trial.0.join("package.toml");
        let text = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(
            &manifest,
            text.replace("wasi:cli/command@0.3.0", "demo:relay/app@0.1.0"),
        )
        .unwrap();
        let interface = format!("bounce: func(value: {kind}) -> {kind};");
        let package = format!(
            "package demo:relay@0.1.0; interface echo {{ {interface} }} interface ops {{ {interface} }}"
        );
        std::fs::create_dir_all(trial.0.join("wit")).unwrap();
        std::fs::write(
            trial.0.join("wit/api.wit"),
            format!("{package} world app {{ import echo; export ops; }}"),
        )
        .unwrap();
        trial.source(if kind == "string" {
            "use wit; pub fn ops_bounce(value: Text) -> OwnedString<'static> { return wit.echo_bounce(value); }"
        } else {
            "use wit; pub fn ops_bounce<'a>(value: Slice<'a>) -> Buffer<'static> { return wit.echo_bounce(value); }"
        });
        let guest = trial.build("iteration");
        let mut peers = Vec::new();
        for peer_name in ["provider", "consumer"] {
            let peer = trial.0.join(peer_name);
            let wit = peer.join("wit");
            let generated = peer.join("generated");
            std::fs::create_dir_all(&wit).unwrap();
            std::fs::create_dir_all(&generated).unwrap();
            let world = if peer_name == "provider" {
                "export echo;"
            } else if kind == "string" {
                "import ops; export run: func() -> s32; export run-bad-return: func() -> s32; export run-bad-input: func() -> s32;"
            } else {
                "import ops; export run: func() -> s32;"
            };
            std::fs::write(
                wit.join("api.wit"),
                format!("{package} world {peer_name} {{ {world} }}"),
            )
            .unwrap();
            let generation = Command::new(&tools.bindgen)
                .arg("c")
                .arg(&wit)
                .arg("--world")
                .arg(format!("demo:relay/{peer_name}@0.1.0"))
                .arg("--out-dir")
                .arg(&generated)
                .output()
                .unwrap();
            assert!(
                generation.status.success(),
                "{}",
                String::from_utf8_lossy(&generation.stderr)
            );
            let body = match (peer_name, kind) {
                ("provider", "string") => {
                    "#include \"provider.h\"\n#include <string.h>\nvoid exports_demo_relay_echo_bounce(provider_string_t *value, provider_string_t *ret) { if (value->len == 3 && memcmp(value->ptr, \"bad\", 3) == 0) { provider_string_dup_n(ret, \"\\xff\", 1); return; } provider_string_dup_n(ret, (const char*)value->ptr, value->len); }"
                }
                ("provider", _) => {
                    "#include \"provider.h\"\n#include <stdlib.h>\n#include <string.h>\nvoid exports_demo_relay_echo_bounce(provider_list_u8_t *value, provider_list_u8_t *ret) { ret->len=value->len; ret->ptr=value->len ? malloc(value->len) : NULL; if(value->len) memcpy(ret->ptr,value->ptr,value->len); }"
                }
                ("consumer", "string") => {
                    "#include \"consumer.h\"\n#include <string.h>\nint32_t exports_consumer_run(void) { consumer_string_t in={0}, out={0}; consumer_string_set(&in, \"\"); demo_relay_ops_bounce(&in,&out); if(out.len) return -1; consumer_string_set(&in, \"A\\xc3\\xa9\"); demo_relay_ops_bounce(&in,&out); int ok=out.len==3 && memcmp(out.ptr,\"A\\xc3\\xa9\",3)==0; consumer_string_free(&out); return ok ? 42 : -2; }\nint32_t exports_consumer_run_bad_return(void) { consumer_string_t in={0}, out={0}; consumer_string_set(&in, \"bad\"); demo_relay_ops_bounce(&in,&out); return 0; }\nint32_t exports_consumer_run_bad_input(void) { consumer_string_t in={(uint8_t*)\"\\xff\",1}, out={0}; demo_relay_ops_bounce(&in,&out); return 0; }"
                }
                ("consumer", _) => {
                    "#include \"consumer.h\"\n#include <string.h>\nint32_t exports_consumer_run(void) { consumer_list_u8_t in={0}, out={0}; demo_relay_ops_bounce(&in,&out); if(out.len) return -1; uint8_t bytes[3]={0,127,255}; in.ptr=bytes; in.len=3; demo_relay_ops_bounce(&in,&out); int ok=out.len==3 && memcmp(out.ptr,bytes,3)==0; consumer_list_u8_free(&out); return ok ? 42 : -2; }"
                }
                _ => unreachable!(),
            };
            let implementation = peer.join("impl.c");
            std::fs::write(&implementation, body).unwrap();
            let component = peer.join("peer.wasm");
            let compile = Command::new(&tools.sdk)
                .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
                .arg(&implementation)
                .arg(generated.join(format!("{peer_name}.c")))
                .arg(generated.join(format!("{peer_name}_component_type.o")))
                .arg("-I")
                .arg(&generated)
                .arg("-o")
                .arg(&component)
                .output()
                .unwrap();
            assert!(
                compile.status.success(),
                "{}",
                String::from_utf8_lossy(&compile.stderr)
            );
            peers.push(component);
        }
        let with_provider = trial.0.join("with-provider.wasm");
        let plug = Command::new(&composer)
            .arg("plug")
            .arg(&guest)
            .arg("--plug")
            .arg(&peers[0])
            .arg("-o")
            .arg(&with_provider)
            .output()
            .unwrap();
        assert!(
            plug.status.success(),
            "{}",
            String::from_utf8_lossy(&plug.stderr)
        );
        let composed = trial.0.join("composed.wasm");
        let plug = Command::new(&composer)
            .arg("plug")
            .arg(&peers[1])
            .arg("--plug")
            .arg(&with_provider)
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
        assert_eq!(String::from_utf8(run.stdout).unwrap().trim(), "42");
        if kind == "string" {
            for name in ["run-bad-return()", "run-bad-input()"] {
                let run = Command::new(&tools.runtime)
                    .args(["run", "--invoke", name])
                    .arg(&composed)
                    .output()
                    .unwrap();
                assert!(
                    !run.status.success(),
                    "{name} unexpectedly accepted malformed UTF-8"
                );
            }
        }
    }
}

#[test]
fn zeo_forwards_typed_lists_between_independent_c_components() {
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
        return;
    };
    let Some(tools) = installed_tools() else {
        return;
    };
    for record in [false, true] {
        let trial = Trial::new();
        let manifest = trial.0.join("package.toml");
        let text = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(
            &manifest,
            text.replace("wasi:cli/command@0.3.0", "demo:arrays/app@0.1.0"),
        )
        .unwrap();
        let declaration = if record {
            "record point { x: s32, y: s32 } record pair { point: point }"
        } else {
            ""
        };
        let element = if record { "pair" } else { "s32" };
        let package = format!(
            "package demo:arrays@0.1.0; interface shapes {{ {declaration} bounce: func(value: list<{element}>) -> list<{element}>; }}"
        );
        std::fs::create_dir_all(trial.0.join("wit")).unwrap();
        std::fs::write(
            trial.0.join("wit/api.wit"),
            format!("{package} world app {{ import shapes; export shapes; }}"),
        )
        .unwrap();
        trial.source(if record {
            "use wit; pub fn shapes_bounce(value: VectorStorage<wit.ShapesPair>) -> VectorStorage<wit.ShapesPair> { return wit.shapes_bounce(move value); }"
        } else {
            "use wit; pub fn shapes_bounce(value: VectorStorage<i32>) -> VectorStorage<i32> { return wit.shapes_bounce(move value); }"
        });
        let guest = trial.build("iteration");
        let mut peers = Vec::new();
        for peer_name in ["provider", "consumer"] {
            let peer = trial.0.join(peer_name);
            let wit = peer.join("wit");
            let generated = peer.join("generated");
            std::fs::create_dir_all(&wit).unwrap();
            std::fs::create_dir_all(&generated).unwrap();
            let world = if peer_name == "provider" {
                "export shapes;"
            } else {
                "import shapes; export check: func() -> s32;"
            };
            std::fs::write(
                wit.join("api.wit"),
                format!("{package} world {peer_name} {{ {world} }}"),
            )
            .unwrap();
            let generation = Command::new(&tools.bindgen)
                .arg("c")
                .arg(&wit)
                .arg("--world")
                .arg(format!("demo:arrays/{peer_name}@0.1.0"))
                .arg("--out-dir")
                .arg(&generated)
                .output()
                .unwrap();
            assert!(
                generation.status.success(),
                "{}",
                String::from_utf8_lossy(&generation.stderr)
            );
            let body = match (peer_name, record) {
                ("provider", false) => {
                    "#include \"provider.h\"\n#include <stdlib.h>\nvoid exports_demo_arrays_shapes_bounce(provider_list_s32_t *value, provider_list_s32_t *ret) { ret->len=value->len; ret->ptr=value->len?malloc(value->len*sizeof(*ret->ptr)):NULL; for(size_t i=0;i<value->len;i++) ret->ptr[i]=value->ptr[i]+1; }"
                }
                ("provider", true) => {
                    "#include \"provider.h\"\n#include <stdlib.h>\nvoid exports_demo_arrays_shapes_bounce(exports_demo_arrays_shapes_list_pair_t *value, exports_demo_arrays_shapes_list_pair_t *ret) { ret->len=value->len; ret->ptr=value->len?malloc(value->len*sizeof(*ret->ptr)):NULL; for(size_t i=0;i<value->len;i++){ret->ptr[i]=value->ptr[i];ret->ptr[i].point.x++;ret->ptr[i].point.y++;} }"
                }
                ("consumer", false) => {
                    "#include \"consumer.h\"\nint32_t exports_consumer_check(void) { consumer_list_s32_t in={0}, out={0}; demo_arrays_shapes_bounce(&in,&out); if(out.len) return -1; int32_t data[2]={20,21}; in.ptr=data; in.len=2; demo_arrays_shapes_bounce(&in,&out); int ok=out.len==2 && out.ptr[0]==21 && out.ptr[1]==22; consumer_list_s32_free(&out); return ok?42:-2; }"
                }
                ("consumer", true) => {
                    "#include \"consumer.h\"\nint32_t exports_consumer_check(void) { demo_arrays_shapes_list_pair_t in={0}, out={0}; demo_arrays_shapes_bounce(&in,&out); if(out.len) return -1; demo_arrays_shapes_pair_t pair[1]={{{20,21}}}; in.ptr=pair; in.len=1; demo_arrays_shapes_bounce(&in,&out); int ok=out.len==1 && out.ptr[0].point.x==21 && out.ptr[0].point.y==22; demo_arrays_shapes_list_pair_free(&out); return ok?42:-2; }"
                }
                _ => unreachable!(),
            };
            let implementation = peer.join("impl.c");
            std::fs::write(&implementation, body).unwrap();
            let component = peer.join("peer.wasm");
            let compile = Command::new(&tools.sdk)
                .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
                .arg(&implementation)
                .arg(generated.join(format!("{peer_name}.c")))
                .arg(generated.join(format!("{peer_name}_component_type.o")))
                .arg("-I")
                .arg(&generated)
                .arg("-o")
                .arg(&component)
                .output()
                .unwrap();
            assert!(
                compile.status.success(),
                "{}",
                String::from_utf8_lossy(&compile.stderr)
            );
            peers.push(component);
        }
        let with_provider = trial.0.join("with-provider.wasm");
        let plug = Command::new(&composer)
            .arg("plug")
            .arg(&guest)
            .arg("--plug")
            .arg(&peers[0])
            .arg("-o")
            .arg(&with_provider)
            .output()
            .unwrap();
        assert!(
            plug.status.success(),
            "{}",
            String::from_utf8_lossy(&plug.stderr)
        );
        let composed = trial.0.join("composed.wasm");
        let plug = Command::new(&composer)
            .arg("plug")
            .arg(&peers[1])
            .arg("--plug")
            .arg(&with_provider)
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
            .args(["run", "--invoke", "check()"])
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
}

#[test]
fn zeo_and_c_components_interoperate_wit_scalar_maps() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:maps/app@0.3.1"),
    )
    .unwrap();
    let package = "package demo:maps@0.3.1; interface values { bounce: func(value: map<u32,u32>) -> map<u32,u32>; }";
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/api.wit"),
        format!("{package} world app {{ import values; export values; }}"),
    )
    .unwrap();
    trial.source("use wit; pub fn values_bounce(value: VectorStorage<wit.WitMapU32U32Entry>) -> VectorStorage<wit.WitMapU32U32Entry> { return wit.values_bounce(move value); }");
    let guest = trial.build("iteration");
    let mut peers = Vec::new();
    for peer_name in ["provider", "consumer"] {
        let peer = trial.0.join(peer_name);
        let wit = peer.join("wit");
        let generated = peer.join("generated");
        std::fs::create_dir_all(&wit).unwrap();
        std::fs::create_dir_all(&generated).unwrap();
        let world = if peer_name == "provider" {
            "export values;"
        } else {
            "import values; export check: func() -> s32;"
        };
        std::fs::write(
            wit.join("api.wit"),
            format!("{package} world {peer_name} {{ {world} }}"),
        )
        .unwrap();
        let generation = Command::new(&tools.bindgen)
            .arg("c")
            .arg(&wit)
            .arg("--world")
            .arg(format!("demo:maps/{peer_name}@0.3.1"))
            .arg("--out-dir")
            .arg(&generated)
            .output()
            .unwrap();
        assert!(
            generation.status.success(),
            "{}",
            String::from_utf8_lossy(&generation.stderr)
        );
        let body = if peer_name == "provider" {
            "#include \"provider.h\"\n#include <stdlib.h>\nvoid exports_demo_maps_values_bounce(provider_map_u32_u32_t *value, provider_map_u32_u32_t *ret) { ret->len=value->len; ret->ptr=value->len?malloc(value->len*sizeof(*ret->ptr)):NULL; for(size_t i=0;i<value->len;i++){ ret->ptr[i]=value->ptr[i]; ret->ptr[i].value++; } }"
        } else {
            "#include \"consumer.h\"\nint32_t exports_consumer_check(void) { consumer_map_u32_u32_t in={0}, out={0}; demo_maps_values_bounce(&in,&out); if(out.len) return -1; consumer_map_u32_u32_entry_t entries[2]={{3,20},{7,21}}; in.ptr=entries; in.len=2; demo_maps_values_bounce(&in,&out); int ok=out.len==2 && out.ptr[0].key==3 && out.ptr[0].value==21 && out.ptr[1].key==7 && out.ptr[1].value==22; consumer_map_u32_u32_free(&out); return ok?42:-2; }"
        };
        let implementation = peer.join("impl.c");
        std::fs::write(&implementation, body).unwrap();
        let component = peer.join("peer.wasm");
        let compile = Command::new(&tools.sdk)
            .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
            .arg(&implementation)
            .arg(generated.join(format!("{peer_name}.c")))
            .arg(generated.join(format!("{peer_name}_component_type.o")))
            .arg("-I")
            .arg(&generated)
            .arg("-o")
            .arg(&component)
            .output()
            .unwrap();
        assert!(
            compile.status.success(),
            "{}",
            String::from_utf8_lossy(&compile.stderr)
        );
        peers.push(component);
    }
    for component in std::iter::once(&guest).chain(peers.iter()) {
        let validation = Command::new(&tools.validator)
            .arg("validate")
            .arg(component)
            .output()
            .unwrap();
        assert!(
            validation.status.success(),
            "{}",
            String::from_utf8_lossy(&validation.stderr)
        );
    }
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
        return;
    };
    let with_provider = trial.0.join("with-provider.wasm");
    let plug = Command::new(&composer)
        .arg("plug")
        .arg(&guest)
        .arg("--plug")
        .arg(&peers[0])
        .arg("-o")
        .arg(&with_provider)
        .output()
        .unwrap();
    assert!(
        plug.status.success(),
        "{}",
        String::from_utf8_lossy(&plug.stderr)
    );
    let composed = trial.0.join("composed.wasm");
    let plug = Command::new(&composer)
        .arg("plug")
        .arg(&peers[1])
        .arg("--plug")
        .arg(&with_provider)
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
        .args(["run", "-W", "component-model-map=y", "--invoke", "check()"])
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
fn plain_named_wit_interfaces_keep_labels_and_external_ids() {
    let Some(composer) = std::env::var_os("ZEO_WAC") else {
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
        text.replace("wasi:cli/command@0.3.0", "demo:labels/app@0.3.1"),
    )
    .unwrap();
    let package = "package demo:labels@0.3.1; interface store { get: func(key: u32) -> u32; }";
    let world = "world app { @external-id(\"//One\") import one: store; @external-id(\"//Two\") import two: store; @external-id(\"//Three\") export three: store; export run: func(value: u32) -> u32; }";
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(trial.0.join("wit/api.wit"), format!("{package} {world}")).unwrap();
    trial.source("use wit; pub fn three_get(value: u32) -> u32 { return value + 3; } pub fn run(value: u32) -> u32 { return wit.one_get(value) + wit.two_get(value); }");
    let guest = trial.build("iteration");
    let validation = Command::new(&tools.validator)
        .arg("validate")
        .arg(&guest)
        .output()
        .unwrap();
    assert!(
        validation.status.success(),
        "{}",
        String::from_utf8_lossy(&validation.stderr)
    );
    let printed = Command::new(&tools.validator)
        .arg("print")
        .arg(&guest)
        .output()
        .unwrap();
    assert!(
        printed.status.success(),
        "{}",
        String::from_utf8_lossy(&printed.stderr)
    );
    let wat = String::from_utf8(printed.stdout).unwrap();
    for marker in [
        "(import \"one\"",
        "(import \"two\"",
        "\"three\" (implements \"demo:labels/store@0.3.1\")",
        "(external-id \"//One\")",
        "(external-id \"//Two\")",
        "(external-id \"//Three\")",
    ] {
        assert!(wat.contains(marker), "missing {marker} in component output");
    }
    let peer = trial.0.join("peer");
    let peer_wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&peer_wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(peer_wit.join("api.wit"), format!("{package} {world}")).unwrap();
    let generation = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&peer_wit)
        .arg("--world")
        .arg("demo:labels/app@0.3.1")
        .arg("--out-dir")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        generation.status.success(),
        "{}",
        String::from_utf8_lossy(&generation.stderr)
    );
    let header = std::fs::read_to_string(generated.join("app.h")).unwrap();
    assert!(header.contains("one_get(uint32_t key)"));
    assert!(header.contains("two_get(uint32_t key)"));
    let implementation = peer.join("impl.c");
    std::fs::write(&implementation, "#include \"app.h\"\nuint32_t exports_app_run(uint32_t value) { return one_get(value) + two_get(value); }\nuint32_t three_get(uint32_t key) { return key + 3; }").unwrap();
    let component = peer.join("peer.wasm");
    let compile = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg(&implementation)
        .arg(generated.join("app.c"))
        .arg(generated.join("app_component_type.o"))
        .arg("-I")
        .arg(&generated)
        .arg("-o")
        .arg(&component)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let validation = Command::new(&tools.validator)
        .arg("validate")
        .arg(&component)
        .output()
        .unwrap();
    assert!(
        validation.status.success(),
        "{}",
        String::from_utf8_lossy(&validation.stderr)
    );
    let mut peers = Vec::new();
    for name in ["provider", "consumer"] {
        let peer = trial.0.join(name);
        let wit = peer.join("wit");
        let generated = peer.join("generated");
        std::fs::create_dir_all(&wit).unwrap();
        std::fs::create_dir_all(&generated).unwrap();
        let world = if name == "provider" {
            "world provider { @external-id(\"//One\") export one: store; @external-id(\"//Two\") export two: store; }"
        } else {
            "world consumer { @external-id(\"//Three\") import three: store; import run: func(value: u32) -> u32; export check: func() -> u32; }"
        };
        std::fs::write(wit.join("api.wit"), format!("{package} {world}")).unwrap();
        let binding = Command::new(&tools.bindgen)
            .arg("c")
            .arg(&wit)
            .arg("--world")
            .arg(format!("demo:labels/{name}@0.3.1"))
            .arg("--out-dir")
            .arg(&generated)
            .output()
            .unwrap();
        assert!(
            binding.status.success(),
            "{}",
            String::from_utf8_lossy(&binding.stderr)
        );
        let body = if name == "provider" {
            "#include \"provider.h\"\nuint32_t one_get(uint32_t key) { return key + 1; }\nuint32_t two_get(uint32_t key) { return key + 2; }"
        } else {
            "#include \"consumer.h\"\nuint32_t exports_consumer_check(void) { return three_get(39) == 42 && consumer_run(20) == 43 ? 42 : 0; }"
        };
        std::fs::write(peer.join("impl.c"), body).unwrap();
        let component = peer.join("peer.wasm");
        let compiled = Command::new(&tools.sdk)
            .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
            .arg("-I")
            .arg(&generated)
            .arg(peer.join("impl.c"))
            .arg(generated.join(format!("{name}.c")))
            .arg(generated.join(format!("{name}_component_type.o")))
            .arg("-o")
            .arg(&component)
            .output()
            .unwrap();
        assert!(
            compiled.status.success(),
            "{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        peers.push(component);
    }
    let with_provider = trial.0.join("with-provider.wasm");
    let plugged = Command::new(&composer)
        .arg("plug")
        .arg(&guest)
        .arg("--plug")
        .arg(&peers[0])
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
        .arg(&peers[1])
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
        .args([
            "run",
            "-W",
            "component-model-implements=y",
            "--invoke",
            "check()",
        ])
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
