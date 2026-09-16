use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

struct Client {
    child: Child,
    messages: Receiver<Value>,
}

impl Client {
    fn new() -> Self {
        Self::initialize(json!({"capabilities":{}}))
    }
    fn initialize(params: Value) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_zeo-lsp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (send, messages) = channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.strip_prefix("Content-Length: ") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                if reader.read_exact(&mut body).is_err() {
                    return;
                }
                if send.send(serde_json::from_slice(&body).unwrap()).is_err() {
                    return;
                }
            }
        });
        let mut client = Self { child, messages };
        client.send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":params}));
        let result = client.receive();
        assert_eq!(result["id"], 1);
        assert_eq!(
            result["result"]["capabilities"]["positionEncoding"],
            "utf-16"
        );
        client.notify("initialized", json!({}));
        client
    }
    fn send(&mut self, value: Value) {
        let bytes = serde_json::to_vec(&value).unwrap();
        let input = self.child.stdin.as_mut().unwrap();
        write!(input, "Content-Length: {}\r\n\r\n", bytes.len()).unwrap();
        input.write_all(&bytes).unwrap();
        input.flush().unwrap();
    }
    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc":"2.0","method":method,"params":params}));
    }
    fn receive(&self) -> Value {
        self.messages
            .recv_timeout(Duration::from_secs(15))
            .expect("server response")
    }
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.send(json!({"jsonrpc":"2.0","id":42,"method":method,"params":params}));
        loop {
            let message = self.receive();
            if message["id"] == 42 {
                return message;
            }
        }
    }
    fn diagnostics(&self, uri: &str, version: i32) -> Value {
        loop {
            let message = self.receive();
            if message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["uri"] == uri
                && message["params"]["version"] == version
            {
                return message["params"]["diagnostics"].clone();
            }
        }
    }
    fn shutdown(&mut self) {
        self.send(json!({"jsonrpc":"2.0","id":99,"method":"shutdown","params":null}));
        loop {
            if self.receive()["id"] == 99 {
                break;
            }
        }
        self.notify("exit", json!(null));
        assert!(self.child.wait().unwrap().success());
    }
}

#[test]
fn semantic_navigation_uses_current_buffers_and_real_definitions() {
    let project = Project::new();
    project.write("helper/value.zeo", "pub fn value() -> i32 { return 42; }");
    let uri = project.uri("main.zeo");
    let text = "use helper as h;\nfn main() -> i32 { return h.value(); }";
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":text}}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));
    let params = json!({"textDocument":{"uri":uri},"position":{"line":1,"character":29}});
    let hover = client.request("textDocument/hover", params.clone());
    assert!(
        hover["result"]["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("i32"),
        "{hover}"
    );
    let definition = client.request("textDocument/definition", params.clone());
    assert_eq!(definition["result"]["uri"], project.uri("helper/value.zeo"));
    assert_eq!(definition["result"]["range"]["start"]["character"], 7);
    let symbols = client.request("workspace/symbol", json!({"query":"value"}));
    assert_eq!(symbols["result"].as_array().unwrap().len(), 1);
    client.notify("textDocument/didChange",json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"fn retained() -> i32 { return 0; } fn main("}]}));
    let stale = client.request("textDocument/hover", params);
    assert_eq!(stale["error"]["code"], -32801);
    client.diagnostics(&uri, 2);
    let symbols = client.request(
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":uri}}),
    );
    assert!(
        symbols["result"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "retained")
    );
    client.shutdown();
}
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Project(std::path::PathBuf);
impl Project {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "zeo lsp ü {} {}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn uri(&self, path: &str) -> String {
        url::Url::from_file_path(self.0.join(path)).unwrap().into()
    }
    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn unsaved_imports_restore_disk_on_close_without_spurious_entry_errors() {
    let project = Project::new();
    let main = project.uri("main.zeo");
    let helper = project.uri("helper/value.zeo");
    project.write("helper/value.zeo", "pub fn value() -> i32 { return true; }");
    let mut client = Client::new();
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":main,"version":1,"text":"use helper; fn main() -> i32 { return helper.value(); }"}}));
    loop {
        let message = client.receive();
        if message["params"]["uri"] == helper {
            assert!(
                !message["params"]["diagnostics"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
            break;
        }
    }
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":helper,"version":1,"text":"pub fn value() -> i32 { return 42; }"}}));
    assert_eq!(client.diagnostics(&helper, 1), json!([]));
    client.notify(
        "textDocument/didClose",
        json!({"textDocument":{"uri":helper}}),
    );
    loop {
        let message = client.receive();
        if message["params"]["uri"] == helper && message["params"].get("version").is_none() {
            assert!(
                !message["params"]["diagnostics"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
            break;
        }
    }
    std::fs::remove_file(project.0.join("helper/value.zeo")).unwrap();
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes":[{"uri":helper,"type":3}]}),
    );
    let mut cleared = false;
    let mut missing = false;
    while !cleared || !missing {
        let message = client.receive();
        if message["params"]["uri"] == helper {
            assert_eq!(message["params"]["diagnostics"], json!([]));
            cleared = true;
        }
        if message["params"]["uri"] == main
            && !message["params"]["diagnostics"]
                .as_array()
                .unwrap()
                .is_empty()
        {
            missing = true;
        }
    }
    client.shutdown();
    assert!(!project.0.join(".zeo-cache").exists());
}

#[test]
fn unsaved_diagnostics_use_utf16_and_clear_after_fix() {
    let mut client = Client::new();
    let uri = "untitled:unicode.zeo";
    client.notify("textDocument/didOpen", json!({"textDocument":{"uri":uri,"languageId":"zeo","version":1,"text":"// 🦀\r\nfn main() -> i32 { /* 🦀 */ return true; }"}}));
    let diagnostics = client.diagnostics(uri, 1);
    assert_eq!(diagnostics.as_array().unwrap().len(), 1);
    assert_eq!(
        diagnostics[0]["range"]["start"],
        json!({"line":1,"character":35})
    );
    client.notify("textDocument/didChange", json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"fn main() -> i32 { return 42; }"}]}));
    assert_eq!(client.diagnostics(uri, 2), json!([]));
    client.shutdown();
}

#[test]
fn workspace_targets_are_isolated_and_removal_clears_diagnostics() {
    let small = Project::new();
    let large = Project::new();
    let small_root = small.uri("");
    let large_root = large.uri("");
    let mut client = Client::initialize(
        json!({"capabilities":{},"workspaceFolders":[{"uri":small_root},{"uri":large_root}],"initializationOptions":{"projects":{small_root.clone():{"pointerBits":16},large_root.clone():{"pointerBits":64}}}}),
    );
    let source = "fn main() -> i32 { const value: usize = 70000; return 42; }";
    let small_uri = small.uri("main.zeo");
    let large_uri = large.uri("main.zeo");
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":small_uri,"version":1,"text":source}}),
    );
    assert!(
        !client
            .diagnostics(&small_uri, 1)
            .as_array()
            .unwrap()
            .is_empty()
    );
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":large_uri,"version":1,"text":source}}),
    );
    assert_eq!(client.diagnostics(&large_uri, 1), json!([]));
    client.notify(
        "workspace/didChangeWorkspaceFolders",
        json!({"event":{"removed":[{"uri":small_root}],"added":[]}}),
    );
    loop {
        let message = client.receive();
        if message["params"]["uri"] == small_uri && message["params"].get("version").is_none() {
            assert_eq!(message["params"]["diagnostics"], json!([]));
            break;
        }
    }
    client.shutdown();
}

#[test]
fn an_imported_workspace_still_uses_its_own_target_settings() {
    let app = Project::new();
    let dependency = Project::new();
    dependency.write("package.toml","manifest-version = 1\n[package]\nname = 'dep'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n");
    let source = "pub fn value() -> i32 { const big: usize = 70000; return 42; } fn main() -> i32 { return value(); }";
    dependency.write("src/main.zeo", source);
    app.write("package.toml",&format!("manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = '.'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies.dep]\npath = {}\n",serde_json::to_string(&dependency.0).unwrap()));
    let main = "use dep; fn main() -> i32 { return dep.value(); }";
    app.write("main.zeo", main);
    for project in [&app, &dependency] {
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("lock")
            .arg(project.0.join("package.toml"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let app_root = app.uri("");
    let dep_root = dependency.uri("");
    let app_uri = app.uri("main.zeo");
    let dep_uri = dependency.uri("src/main.zeo");
    let mut client = Client::initialize(
        json!({"capabilities":{},"workspaceFolders":[{"uri":app_root},{"uri":dep_root}],"initializationOptions":{"projects":{app_root.clone():{"pointerBits":64},dep_root.clone():{"pointerBits":16}}}}),
    );
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":app_uri,"version":1,"text":main}}),
    );
    assert_eq!(client.diagnostics(&app_uri, 1), json!([]));
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":dep_uri,"version":1,"text":source}}),
    );
    let diagnostics = client.diagnostics(&dep_uri, 1);
    assert!(
        diagnostics.to_string().contains("outside usize range"),
        "{diagnostics}"
    );
    client.shutdown();
}

#[test]
fn newest_dependency_version_wins_and_outdated_changes_are_ignored() {
    let project = Project::new();
    let main = project.uri("main.zeo");
    let helper = project.uri("helper/value.zeo");
    let mut client = Client::new();
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":main,"version":1,"text":"use helper; fn main() -> i32 { return helper.value(); }"}}));
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":helper,"version":1,"text":"pub fn value() -> i32 { return true; }"}}));
    assert!(
        !client
            .diagnostics(&helper, 1)
            .as_array()
            .unwrap()
            .is_empty()
    );
    for version in 2..40 {
        client.notify("textDocument/didChange",json!({"textDocument":{"uri":helper,"version":version},"contentChanges":[{"text":"pub fn value() -> i32 { return false; }"}]}));
    }
    client.notify("textDocument/didChange",json!({"textDocument":{"uri":helper,"version":40},"contentChanges":[{"text":"pub fn value() -> i32 { return 42; }"}]}));
    client.notify("textDocument/didChange",json!({"textDocument":{"uri":helper,"version":39},"contentChanges":[{"text":"pub fn value() -> i32 { return false; }"}]}));
    assert_eq!(client.diagnostics(&helper, 40), json!([]));
    client.notify("workspace/didChangeWatchedFiles", json!({"changes":[]}));
    assert_eq!(client.diagnostics(&helper, 40), json!([]));
    client.shutdown();
}

#[test]
fn watched_inputs_reload_and_project_errors_do_not_write_files() {
    let project = Project::new();
    project.write("choice.txt", "true");
    let uri = project.uri("main.zeo");
    let root = project.uri("");
    let mut client = Client::initialize(
        json!({"capabilities":{},"rootUri":root,"initializationOptions":{"comptimeInputs":{"choice":"choice.txt"}}}),
    );
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":uri,"version":1,"text":"fn main() -> i32 { return comptime.input.choice(); }"}}));
    assert!(!client.diagnostics(&uri, 1).as_array().unwrap().is_empty());
    project.write("choice.txt", "42");
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes":[{"uri":project.uri("choice.txt"),"type":2}]}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));
    project.write("package.toml","manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = '.'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies]\nmissing = { path = 'missing' }\n");
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes":[{"uri":project.uri("package.toml"),"type":1}]}),
    );
    let missing = client.diagnostics(&uri, 1);
    assert!(missing.to_string().contains("lockfile"), "{missing}");
    client.shutdown();
    assert!(!project.0.join("package.lock").exists());
    assert!(!project.0.join(".zeo-packages").exists());
    assert!(!project.0.join(".zeo-cache").exists());
}

#[test]
fn ownership_related_locations_and_close_clearing_use_editor_uri() {
    let mut client = Client::new();
    let uri = "untitled:ownership.zeo";
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":uri,"version":1,"text":"resource struct Thing { value: i32 }\r\nfn main() -> i32 { const value = new Thing { value: 1 }; ownership.leak(move value); return value.value; }"}}));
    let diagnostics = client.diagnostics(uri, 1);
    let related: Vec<_> = diagnostics
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|d| d["relatedInformation"].as_array().unwrap())
        .collect();
    assert!(!related.is_empty(), "{diagnostics}");
    assert!(related.iter().all(|label| label["location"]["uri"] == uri));
    client.notify("textDocument/didClose", json!({"textDocument":{"uri":uri}}));
    loop {
        let message = client.receive();
        if message["params"]["uri"] == uri {
            assert_eq!(message["params"]["diagnostics"], json!([]));
            break;
        }
    }
    client.shutdown();
}

#[test]
fn comptime_is_bounded_and_server_recovers_from_an_invalid_program() {
    let mut client = Client::initialize(
        json!({"capabilities":{},"initializationOptions":{"comptimeSteps":100}}),
    );
    let uri = "untitled:loop.zeo";
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":uri,"version":1,"text":"fn loop_forever() -> i32 { while true {} return 0; } fn main() -> i32 { return comptime.eval(loop_forever()); }"}}));
    let diagnostics = client.diagnostics(uri, 1);
    assert!(diagnostics.to_string().contains("limit"), "{diagnostics}");
    client.notify("textDocument/didChange",json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"fn main() -> i32 { return 0; }"}]}));
    assert_eq!(client.diagnostics(uri, 2), json!([]));
    client.shutdown();
}
