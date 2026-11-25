mod common;

#[path = "lsp/editing_and_tokens.rs"]
mod editing_and_tokens;
#[path = "lsp/example_corpus.rs"]
mod example_corpus;
#[path = "lsp/interop_navigation.rs"]
mod interop_navigation;
#[path = "lsp/modules_and_std.rs"]
mod modules_and_std;
#[path = "lsp/surface_parity.rs"]
mod surface_parity;
#[path = "lsp/workspace_targets.rs"]
mod workspace_targets;

use common::Workspace;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

pub(crate) struct Client {
    child: Child,
    messages: Receiver<Value>,
}

impl Client {
    pub(crate) fn new() -> Self {
        Self::initialize(json!({"capabilities":{}}))
    }
    pub(crate) fn initialize(params: impl std::borrow::Borrow<Value>) -> Self {
        let mut child = common::zeo_lsp_bin()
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
        client.send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":params.borrow()}));
        let result = client.receive();
        assert_eq!(result["id"], 1);
        assert_eq!(
            result["result"]["capabilities"]["positionEncoding"],
            "utf-16"
        );
        client.notify("initialized", json!({}));
        client
    }
    pub(crate) fn send(&mut self, value: impl std::borrow::Borrow<Value>) {
        let bytes = serde_json::to_vec(value.borrow()).unwrap();
        let input = self.child.stdin.as_mut().unwrap();
        write!(input, "Content-Length: {}\r\n\r\n", bytes.len()).unwrap();
        input.write_all(&bytes).unwrap();
        input.flush().unwrap();
    }
    pub(crate) fn notify(&mut self, method: &str, params: impl std::borrow::Borrow<Value>) {
        self.send(json!({"jsonrpc":"2.0","method":method,"params":params.borrow()}));
    }
    pub(crate) fn receive(&self) -> Value {
        self.messages
            .recv_timeout(Duration::from_secs(15))
            .expect("server response")
    }
    pub(crate) fn request(
        &mut self,
        method: &str,
        params: impl std::borrow::Borrow<Value>,
    ) -> Value {
        self.send(json!({"jsonrpc":"2.0","id":42,"method":method,"params":params.borrow()}));
        loop {
            let message = self.receive();
            if message["id"] == 42 {
                return message;
            }
        }
    }
    pub(crate) fn diagnostics(&self, uri: &str, version: i32) -> Value {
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
    pub(crate) fn shutdown(&mut self) {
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

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) trait LspWorkspaceExt {
    fn uri(&self, path: &str) -> String;
    fn write(&self, path: &str, text: &str);
}

impl LspWorkspaceExt for Workspace {
    fn uri(&self, path: &str) -> String {
        url::Url::from_file_path(self.join(path)).unwrap().into()
    }

    fn write(&self, path: &str, text: &str) {
        self.write_file(path, text);
    }
}
