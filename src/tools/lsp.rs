//! Editor protocol adapter. Compiler rules remain in the shared analysis library.
mod edits;
mod features;
mod positions;
mod presentation;
pub(crate) mod std_namespace;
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
use workspace::{ProjectAnalysis, Workspace};

type Error = Box<dyn std::error::Error + Send + Sync>;

/// Runs the Zeo language server over stdio until the client shuts it down.
///
/// # Errors
/// Returns an error if LSP initialization, message decoding, or stdio I/O fails.
///
/// # Panics
/// Panics if the underlying LSP channel or worker state invariants are broken.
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
                "signatureHelpProvider":{"triggerCharacters":["(",","],"retriggerCharacters":[","]},
                "documentSymbolProvider":true,"workspaceSymbolProvider":true,
                "referencesProvider":true,"renameProvider":{"prepareProvider":true},
                "completionProvider":{"triggerCharacters":["."]},
                "codeActionProvider":{"codeActionKinds":["quickfix"]},
                "semanticTokensProvider":{"legend":{"tokenTypes":presentation::TOKEN_TYPES,"tokenModifiers":["declaration","generated"]},"full":true},
                "textDocumentSync":{"openClose":true,"change":1,"save":{"includeText":false}},
                "workspace":{"workspaceFolders":{"supported":true,"changeNotifications":true}}
            }
        }),
    )?;
    let mut workspace = Workspace::new(&params);
    let (send, receive) = unbounded::<(
        u64,
        (
            Vec<ProjectAnalysis>,
            std::collections::BTreeSet<std::path::PathBuf>,
        ),
    )>();
    let mut worker: Option<std::thread::JoinHandle<()>> = None;
    let mut cancellation = Arc::new(AtomicBool::new(false));
    let mut revision = 0_u64;
    let mut analyzed_revision = 0_u64;
    let mut analyses = Arc::new(Vec::new());
    let mut checked_analyses = analyses.clone();
    let mut pending: Option<Instant> = None;
    let mut published = BTreeMap::<String, Value>::new();
    let mut shutdown = false;
    let mut clean_exit = false;
    let dynamic_watches =
        params["capabilities"]["workspace"]["didChangeWatchedFiles"]["dynamicRegistration"]
            .as_bool()
            == Some(true);
    let mut input_directories = std::collections::BTreeSet::<std::path::PathBuf>::new();
    let mut watch_id: Option<String> = None;
    let (query_send, query_receive) = unbounded::<(
        u64,
        lsp_server::RequestId,
        Result<Value, (i32, &'static str)>,
    )>();
    let mut query_worker: Option<std::thread::JoinHandle<()>> = None;
    let mut query_cancel = Arc::new(AtomicBool::new(false));
    let mut query_id = None;
    let mut query_pending: Option<(u64, Request)> = None;
    loop {
        let timer = pending
            .filter(|_| !shutdown && worker.is_none())
            .map_or_else(crossbeam_channel::never, crossbeam_channel::at);
        crossbeam_channel::select! {
            recv(connection.receiver) -> message => {
                let Ok(message) = message else { break; };
                match message {
                    Message::Request(request) => {
                        if !shutdown && request.method=="textDocument/completion" {
                            query_cancel.store(true,Ordering::Relaxed);
                            if let Some((_,previous))=query_pending.replace((revision,request)) {
                                connection.sender.send(Response::new_err(previous.id,-32800,"superseded completion request".into()).into())?;
                            }
                        } else {
                            let response = if request.method == "shutdown" && !shutdown {
                                shutdown = true;
                                cancellation.store(true, Ordering::Relaxed);
                                query_cancel.store(true,Ordering::Relaxed);
                                Response::new_ok(request.id, Value::Null)
                            } else if !shutdown {
                                if analyzed_revision == revision {
                                    match workspace.feature(&analyses,&request.method,&request.params) {
                                        Ok(value) => Response::new_ok(request.id,value),
                                        Err((code,message)) => Response::new_err(request.id,code,message.into()),
                                    }
                                } else {
                                    Response::new_err(request.id,-32801,"analysis is pending for the current document version".into())
                                }
                            } else {
                                Response::new_err(request.id, if shutdown { -32600 } else { -32601 },
                                    if shutdown { "server has shut down" } else { "method not supported" }.into())
                            };
                            connection.sender.send(response.into())?;
                        }
                    }
                    Message::Notification(notification) => {
                        if notification.method == "exit" { clean_exit = shutdown; break; }
                        if notification.method=="$/cancelRequest" {
                            let id=notification.params.get("id").cloned().and_then(|id|serde_json::from_value::<lsp_server::RequestId>(id).ok());
                            if id==query_id {query_cancel.store(true,Ordering::Relaxed);}
                            if query_pending.as_ref().is_some_and(|(_,request)|Some(&request.id)==id.as_ref()) {
                                let (_,request)=query_pending.take().unwrap();
                                connection.sender.send(Response::new_err(request.id,-32800,"request cancelled".into()).into())?;
                            }
                        }
                        if !shutdown && workspace.update(&notification) {
                            revision += 1;
                            cancellation.store(true, Ordering::Relaxed);
                            query_cancel.store(true,Ordering::Relaxed);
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
                    checked_analyses = Arc::new(ProjectAnalysis::retain_checked(&results, &checked_analyses));
                    analyses = Arc::new(results);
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
            recv(query_receive) -> result => {
                let Ok((completed,id,result))=result else {break;};
                if let Some(worker)=query_worker.take() {let _=worker.join();}
                query_id=None;
                let response=if completed!=revision {Response::new_err(id,-32801,"source changed during completion".into())}
                else if query_cancel.load(Ordering::Relaxed) {Response::new_err(id,-32800,"request cancelled".into())}
                else {match result {Ok(value)=>Response::new_ok(id,value),Err((code,message))=>Response::new_err(id,code,message.into())}};
                connection.sender.send(response.into())?;
            }
            recv(timer) -> _ => {}
        }
        if !shutdown
            && query_worker.is_none()
            && let Some((requested, request)) = query_pending.take()
        {
            query_cancel = Arc::new(AtomicBool::new(false));
            let cancel = query_cancel.clone();
            let workspace = workspace.clone();
            let analyses = analyses.clone();
            let checked_analyses = checked_analyses.clone();
            let send = query_send.clone();
            query_id = Some(request.id.clone());
            query_worker = Some(std::thread::spawn(move || {
                let result =
                    workspace.completion(&request.params, &cancel, &analyses, &checked_analyses);
                let _ = send.send((requested, request.id, result));
            }));
        }
        if !shutdown && worker.is_none() && pending.is_some_and(|due| Instant::now() >= due) {
            pending = None;
            cancellation = Arc::new(AtomicBool::new(false));
            let cancel = cancellation.clone();
            let workspace = workspace.clone();
            let send = send.clone();
            worker = Some(std::thread::spawn(move || {
                let results = workspace.analyze(&cancel);
                let _ = send.send((revision, results));
            }));
        }
    }
    cancellation.store(true, Ordering::Relaxed);
    query_cancel.store(true, Ordering::Relaxed);
    if let Some(worker) = query_worker {
        let _ = worker.join();
    }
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
