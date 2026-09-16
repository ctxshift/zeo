//! Editor protocol adapter. Compiler rules remain in the shared analysis library.
mod features;
mod positions;
mod workspace;

use crossbeam_channel::unbounded;
use lsp_server::{Connection, Message, Notification, Request, Response};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use workspace::Workspace;

type Error = Box<dyn std::error::Error + Send + Sync>;

pub fn run() -> Result<(), Error> {
    let (connection, io) = Connection::stdio();
    let (id, params) = connection.initialize_start()?;
    connection.initialize_finish(
        id,
        json!({
            "serverInfo":{"name":"zeo-lsp","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{
                "positionEncoding":"utf-16",
                "hoverProvider":true,"definitionProvider":true,
                "documentSymbolProvider":true,"workspaceSymbolProvider":true,
                "textDocumentSync":{"openClose":true,"change":1,"save":{"includeText":false}},
                "workspace":{"workspaceFolders":{"supported":true,"changeNotifications":true}}
            }
        }),
    )?;
    let mut workspace = Workspace::new(&params);
    let (send, receive) = unbounded::<(
        u64,
        (
            Vec<(String, crate::analysis::Analysis)>,
            std::collections::BTreeSet<std::path::PathBuf>,
        ),
    )>();
    let mut worker: Option<std::thread::JoinHandle<()>> = None;
    let mut cancellation = Arc::new(AtomicBool::new(false));
    let mut revision = 0_u64;
    let mut analyzed_revision = 0_u64;
    let mut analyses = Vec::new();
    let mut pending = None;
    let mut published = BTreeMap::<String, Value>::new();
    let mut shutdown = false;
    let mut clean_exit = false;
    let dynamic_watches =
        params["capabilities"]["workspace"]["didChangeWatchedFiles"]["dynamicRegistration"]
            .as_bool()
            == Some(true);
    let mut input_directories = std::collections::BTreeSet::<std::path::PathBuf>::new();
    let mut watch_id: Option<String> = None;
    loop {
        crossbeam_channel::select! {
            recv(connection.receiver) -> message => {
                let Ok(message) = message else { break; };
                match message {
                    Message::Request(request) => {
                        let response = if request.method == "shutdown" && !shutdown {
                            shutdown = true;
                            cancellation.store(true, Ordering::Relaxed);
                            Response::new_ok(request.id, Value::Null)
                        } else if !shutdown {
                            if analyzed_revision != revision {
                                Response::new_err(request.id,-32801,"analysis is pending for the current document version".into())
                            } else {
                                match workspace.feature(&analyses,&request.method,&request.params) {
                                    Ok(value) => Response::new_ok(request.id,value),
                                    Err((code,message)) => Response::new_err(request.id,code,message.into()),
                                }
                            }
                        } else {
                            Response::new_err(request.id, if shutdown { -32600 } else { -32601 },
                                if shutdown { "server has shut down" } else { "method not supported" }.into())
                        };
                        connection.sender.send(response.into())?;
                    }
                    Message::Notification(notification) => {
                        if notification.method == "exit" { clean_exit = shutdown; break; }
                        if !shutdown && workspace.update(&notification) {
                            revision += 1;
                            cancellation.store(true, Ordering::Relaxed);
                            pending = Some(Instant::now() + Duration::from_millis(30));
                        }
                    }
                    Message::Response(response) => {
                        if !shutdown && response.response_result.is_ok() && watch_id.as_ref().is_some_and(|id| response.id == id.clone().into()) {
                            revision += 1;
                            cancellation.store(true, Ordering::Relaxed);
                            pending = Some(Instant::now());
                        }
                    }
                }
            }
            recv(receive) -> result => {
                let Ok((completed, (results, directories))) = result else { break; };
                if let Some(handle) = worker.take() { let _: std::thread::Result<()> = handle.join(); }
                if !shutdown && completed == revision {
                    if dynamic_watches && directories != input_directories {
                        input_directories = directories;
                        if let Some(id) = watch_id.take() {
                            connection.sender.send(Request::new(format!("unregister-{completed}").into(),"client/unregisterCapability".into(),json!({"unregisterations":[{"id":id,"method":"workspace/didChangeWatchedFiles"}]})).into())?;
                        }
                        if !input_directories.is_empty() {
                            let id = format!("zeo-inputs-{completed}");
                            let watchers: Vec<_> = input_directories.iter().filter_map(|directory| Some(json!({"globPattern":{"baseUri":positions::uri(directory)?,"pattern":"*"},"kind":7}))).collect();
                            connection.sender.send(Request::new(id.clone().into(),"client/registerCapability".into(),json!({"registrations":[{"id":id,"method":"workspace/didChangeWatchedFiles","registerOptions":{"watchers":watchers}}]})).into())?;
                            watch_id = Some(id);
                        }
                    }
                    let diagnostics = workspace.diagnostics(&results);
                    analyses = results;
                    analyzed_revision = completed;
                    for (uri, value) in &diagnostics {
                        connection.sender.send(Notification::new("textDocument/publishDiagnostics".into(), value.clone()).into())?;
                        published.remove(uri);
                    }
                    for uri in published.keys() {
                        connection.sender.send(Notification::new("textDocument/publishDiagnostics".into(),
                            json!({"uri":uri,"diagnostics":[]})).into())?;
                    }
                    published = diagnostics;
                }
            }
            default(Duration::from_millis(10)) => {}
        }
        if !shutdown && worker.is_none() && pending.is_some_and(|due| Instant::now() >= due) {
            pending = None;
            cancellation = Arc::new(AtomicBool::new(false));
            let cancel = cancellation.clone();
            let workspace = workspace.clone();
            let send = send.clone();
            worker = Some(std::thread::spawn(move || {
                let results = workspace.analyze(cancel);
                let _ = send.send((revision, results));
            }));
        }
    }
    cancellation.store(true, Ordering::Relaxed);
    if let Some(worker) = worker {
        let _ = worker.join();
    }
    drop(connection);
    io.join()?;
    if clean_exit {
        Ok(())
    } else {
        Err("connection ended without shutdown".into())
    }
}
