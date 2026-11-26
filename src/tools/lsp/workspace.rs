use super::positions;
use crate::analysis::{Analysis, Overlays, Session, Settings};
use lsp_server::Notification;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone)]
pub(super) struct Buffer {
    pub path: PathBuf,
    pub version: i32,
    pub text: String,
}

#[derive(Clone, Default)]
pub(super) struct Workspace {
    pub(super) buffers: BTreeMap<String, Buffer>,
    pub(super) roots: BTreeSet<PathBuf>,
    options: Value,
}

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
enum ManifestSelection {
    Target(String),
    Module(String),
}

impl Workspace {
    pub fn new(params: &Value) -> Self {
        let mut roots = BTreeSet::new();
        if let Some(folders) = params["workspaceFolders"].as_array() {
            for folder in folders {
                if let Some(path) = folder["uri"].as_str().and_then(positions::path) {
                    roots.insert(path);
                }
            }
        } else if let Some(root) = params["rootUri"].as_str().and_then(positions::path) {
            roots.insert(root);
        }
        Self {
            roots,
            options: params["initializationOptions"].clone(),
            ..Self::default()
        }
    }

    pub fn update(&mut self, notification: &Notification) -> bool {
        let params = &notification.params;
        let document = &params["textDocument"];
        match notification.method.as_str() {
            "textDocument/didOpen" => {
                let (Some(uri), Some(version), Some(text)) = (
                    document["uri"].as_str(),
                    document["version"].as_i64(),
                    document["text"].as_str(),
                ) else {
                    return false;
                };
                let path = positions::path(uri).or_else(|| {
                    if !uri.starts_with("untitled:") {
                        return None;
                    }
                    Some(
                        std::env::temp_dir()
                            .join("zeo-unsaved")
                            .join(crate::fingerprint::bytes(uri.as_bytes()))
                            .join("main.zeo"),
                    )
                });
                let Some(path) = path else {
                    return false;
                };
                let Ok(version) = i32::try_from(version) else {
                    return false;
                };
                self.buffers.insert(
                    uri.into(),
                    Buffer {
                        path,
                        version,
                        text: text.into(),
                    },
                );
                true
            }
            "textDocument/didChange" => {
                let Some(buffer) = document["uri"]
                    .as_str()
                    .and_then(|uri| self.buffers.get_mut(uri))
                else {
                    return false;
                };
                let Some(version) = document["version"]
                    .as_i64()
                    .and_then(|n| i32::try_from(n).ok())
                else {
                    return false;
                };
                if version <= buffer.version {
                    return false;
                }
                let Some(changes) = params["contentChanges"].as_array() else {
                    return false;
                };
                if changes.is_empty()
                    || changes
                        .iter()
                        .any(|change| change.get("range").is_some() || !change["text"].is_string())
                {
                    return false;
                }
                buffer.text = changes.last().unwrap()["text"].as_str().unwrap().into();
                buffer.version = version;
                true
            }
            "textDocument/didClose" => document["uri"]
                .as_str()
                .is_some_and(|uri| self.buffers.remove(uri).is_some()),
            "textDocument/didSave" => true,
            "workspace/didChangeWatchedFiles" => {
                crate::cpp_import::clear_memory_cache();
                true
            }
            "workspace/didChangeConfiguration" => {
                self.options = params["settings"]["zeo"].clone();
                crate::cpp_import::clear_memory_cache();
                true
            }
            "workspace/didChangeWorkspaceFolders" => {
                for folder in params["event"]["removed"].as_array().into_iter().flatten() {
                    if let Some(root) = folder["uri"].as_str().and_then(positions::path) {
                        self.roots.remove(&root);
                        self.buffers
                            .retain(|_, buffer| !buffer.path.starts_with(&root));
                    }
                }
                for folder in params["event"]["added"].as_array().into_iter().flatten() {
                    if let Some(root) = folder["uri"].as_str().and_then(positions::path) {
                        self.roots.insert(root);
                    }
                }
                true
            }
            _ => false,
        }
    }

    pub(super) fn project(&self, path: &Path) -> (PathBuf, Value) {
        let root = self
            .roots
            .iter()
            .filter(|root| path.starts_with(root))
            .max_by_key(|root| root.components().count());
        let options = root
            .and_then(|root| positions::uri(root))
            .and_then(|uri| self.options["projects"].get(&uri))
            .unwrap_or(&self.options)
            .clone();
        if let Some(manifest) = options["manifest"].as_str() {
            let base =
                root.map_or_else(|| path.parent().unwrap_or(Path::new(".")), PathBuf::as_path);
            return (base.join(manifest), options);
        }
        for ancestor in path.ancestors().skip(1) {
            let manifest = ancestor.join("package.toml");
            if manifest.is_file() {
                return (manifest, options);
            }
            if root.is_some_and(|root| root == ancestor) {
                break;
            }
        }
        (path.to_owned(), options)
    }

    fn target_for_document(
        manifest_path: &Path,
        document: &Path,
        overlays: &Overlays,
        package_cache: Option<&Path>,
    ) -> Option<ManifestSelection> {
        let manifest = crate::config::Manifest::load(manifest_path).ok()?;
        let source_root = manifest_path.parent()?.join(&manifest.package.source_root);
        let mut matches = manifest
            .targets
            .iter()
            .filter_map(|(name, target)| {
                let module = crate::config::module_path(&target.root_module).ok()?;
                let root = source_root.join(module);
                document.starts_with(&root).then_some((
                    root.components().count(),
                    name,
                    target.effective_platform(),
                ))
            })
            .collect::<Vec<_>>();
        matches.sort_by_key(|(depth, _, _)| std::cmp::Reverse(*depth));
        if let Some((depth, name, _)) = matches.first() {
            let tied: Vec<_> = matches
                .iter()
                .take_while(|(candidate_depth, _, _)| candidate_depth == depth)
                .collect();
            if tied.len() == 1 {
                return Some(ManifestSelection::Target((*name).clone()));
            }
            let host: Vec<_> = tied
                .iter()
                .filter(|(_, _, platform)| *platform == crate::config::Platform::Host)
                .collect();
            if host.len() == 1 {
                return Some(ManifestSelection::Target((*host[0].1).clone()));
            }
        }
        let mut target_names: Vec<_> = manifest.targets.keys().collect();
        target_names.sort_by_key(|name| {
            manifest.targets[*name].effective_platform() != crate::config::Platform::Host
        });
        if let Some(name) = target_names.into_iter().find(|name| {
            Session {
                target: Some((*name).clone()),
                package_cache: package_cache.map(Path::to_path_buf),
                ..Session::default()
            }
            .target_contains_document(manifest_path, overlays, document)
        }) {
            return Some(ManifestSelection::Target(name.clone()));
        }
        let module = document.parent()?.strip_prefix(&source_root).ok()?;
        let module = module
            .components()
            .map(|part| part.as_os_str().to_str())
            .collect::<Option<Vec<_>>>()?
            .join(".");
        crate::config::module_path(&module).ok()?;
        Some(ManifestSelection::Module(module))
    }

    pub fn analyze(
        &self,
        cancel: &Arc<AtomicBool>,
    ) -> (Vec<(String, Analysis)>, BTreeSet<PathBuf>) {
        self.analyze_at(cancel, None)
    }
    fn analyze_at(
        &self,
        cancel: &Arc<AtomicBool>,
        completion: Option<(&Path, usize)>,
    ) -> (Vec<(String, Analysis)>, BTreeSet<PathBuf>) {
        let mut input_directories = BTreeSet::new();
        let mut overlays = Overlays::default();
        for buffer in self.buffers.values() {
            let _ = overlays.set(&buffer.path, buffer.version, &buffer.text);
        }
        let mut projects = BTreeSet::new();
        let mut results: Vec<(String, Analysis)> = Vec::new();
        let mut contexts = Vec::new();
        let mut buffers: Vec<_> = self.buffers.iter().collect();
        buffers.sort_by_key(|(_, buffer)| buffer.path.components().count());
        for (uri, buffer) in buffers {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let (input, options) = self.project(&buffer.path);
            let root = self
                .roots
                .iter()
                .filter(|root| buffer.path.starts_with(root))
                .max_by_key(|root| root.components().count())
                .cloned();
            let loose = input
                .extension()
                .is_none_or(|extension| extension != "toml");
            if loose
                && contexts.iter().zip(&results).any(
                    |((previous_loose, previous_root, previous_options), (_, analysis))| {
                        *previous_loose
                            && previous_root == &root
                            && previous_options == &options
                            && analysis.document(&buffer.path).is_some()
                    },
                )
            {
                continue;
            }
            let input_dir = input.parent().unwrap_or(Path::new("."));
            let selection = options["target"]
                .as_str()
                .filter(|name| !name.is_empty())
                .map(|name| ManifestSelection::Target(name.to_owned()))
                .or_else(|| {
                    (!loose)
                        .then(|| {
                            Self::target_for_document(
                                &input,
                                &buffer.path,
                                &overlays,
                                options["packageCache"]
                                    .as_str()
                                    .map(|p| input_dir.join(p))
                                    .as_deref(),
                            )
                        })
                        .flatten()
                });
            if !projects.insert((input.clone(), options.to_string(), selection.clone())) {
                continue;
            }
            contexts.push((loose, root, options.clone()));
            let mut settings = Settings {
                cancellation: cancel.clone(),
                ..Settings::default()
            };
            if let Some(bits) = options["pointerBits"].as_u64() {
                settings.pointer_bits = u8::try_from(bits).unwrap_or(0);
            }
            for (name, limit, ceiling) in [
                ("comptimeSteps", &mut settings.steps, 100_000),
                ("comptimeMemory", &mut settings.memory, 16 * 1024 * 1024),
                ("comptimeMilliseconds", &mut settings.milliseconds, 1000),
            ] {
                if let Some(value) = options[name].as_u64() {
                    *limit = value.min(ceiling);
                }
            }
            let mut input_error = None;
            if let Some(inputs) = options["comptimeInputs"].as_object() {
                for (name, file) in inputs {
                    if let Some(file) = file.as_str() {
                        let path = input_dir.join(file);
                        if let Some(parent) = path.parent() {
                            input_directories.insert(parent.to_owned());
                        }
                        if let Err(error) = settings.option(
                            "--comptime-input",
                            &std::ffi::OsString::from(format!("{name}={}", path.display())),
                        ) {
                            input_error = Some(error);
                            break;
                        }
                    }
                }
            }
            let session = Session {
                settings,
                target: match &selection {
                    Some(ManifestSelection::Target(name)) => Some(name.clone()),
                    _ => None,
                },
                module: match &selection {
                    Some(ManifestSelection::Module(name)) => Some(name.clone()),
                    _ => None,
                },
                package_cache: options["packageCache"].as_str().map(|p| input_dir.join(p)),
            };
            let snapshot = session.capture(&input, &overlays);
            let mut analysis = if let Some((path, offset)) = completion {
                snapshot.complete(path, offset)
            } else {
                snapshot.analyze()
            };
            if let Some(error) = input_error {
                analysis.diagnostics = error.into();
            }
            results.push((uri.clone(), analysis));
        }
        (results, input_directories)
    }

    pub fn completion(
        &self,
        params: &Value,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Value, (i32, &'static str)> {
        let uri = params["textDocument"]["uri"]
            .as_str()
            .ok_or((-32602, "document URI is required"))?;
        let buffer = self
            .buffers
            .get(uri)
            .ok_or((-32602, "completion requires an open document"))?;
        let offset = positions::offset(&buffer.text, &params["position"])
            .ok_or((-32602, "invalid UTF-16 position"))?;
        let identifier = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
        let start = offset
            - buffer.text.as_bytes()[..offset]
                .iter()
                .rev()
                .take_while(|byte| identifier(byte))
                .count();
        let end = offset
            + buffer.text.as_bytes()[offset..]
                .iter()
                .take_while(|byte| identifier(byte))
                .count();
        let prefix = &buffer.text[start..offset];
        let range = positions::range(&buffer.text, start, end);
        if let Some(items) = self.c_import_completion(buffer, start, offset, end, prefix, &range) {
            return Ok(json!({"isIncomplete":false,"items":items}));
        }
        if let Some(items) = self.std_completion(buffer, start, prefix, &range) {
            return Ok(json!({"isIncomplete":false,"items":items}));
        }
        let original = if buffer.text.contains("cpp import") || buffer.text.contains("c import") {
            self.analyze_at(cancel, Some((&buffer.path, start))).0
        } else {
            Vec::new()
        };
        let mut probe = self.clone();
        let line_end_member = start > 0
            && buffer.text.as_bytes()[start - 1] == b'.'
            && matches!(buffer.text.as_bytes().get(end), None | Some(b'\r' | b'\n'));
        probe.buffers.get_mut(uri).unwrap().text.replace_range(
            start..end,
            if line_end_member {
                "_zeo_editor_completion;"
            } else {
                "_zeo_editor_completion"
            },
        );
        let mut results = if original.iter().any(|(_, analysis)| {
            analysis
                .completions()
                .any(|item| item.label.starts_with(prefix))
        }) {
            original
        } else {
            probe.analyze_at(cancel, Some((&buffer.path, start))).0
        };
        if line_end_member
            && !results.iter().any(|(_, analysis)| {
                analysis
                    .completions()
                    .any(|item| item.label.starts_with(prefix))
            })
        {
            let mut pattern_probe = self.clone();
            pattern_probe
                .buffers
                .get_mut(uri)
                .unwrap()
                .text
                .replace_range(start..end, "_zeo_editor_completion => {}");
            results = pattern_probe
                .analyze_at(cancel, Some((&buffer.path, start)))
                .0;
        }
        let mut items = std::collections::BTreeMap::new();
        for (_, analysis) in results {
            for completion in analysis
                .completions()
                .filter(|item| item.label.starts_with(prefix))
            {
                let kind = match completion.kind {
                    crate::analysis::SymbolKind::Function => 3,
                    crate::analysis::SymbolKind::Field => 5,
                    crate::analysis::SymbolKind::Module => 9,
                    crate::analysis::SymbolKind::Variable | crate::analysis::SymbolKind::Static => {
                        6
                    }
                    _ => 7,
                };
                items.entry(completion.label.clone()).or_insert_with(||json!({"label":completion.label,"detail":completion.detail,"kind":kind,"textEdit":{"range":range,"newText":completion.label}}));
            }
        }
        Ok(json!({"isIncomplete":true,"items":items.into_values().collect::<Vec<_>>()}))
    }

    fn c_import_completion(
        &self,
        buffer: &Buffer,
        start: usize,
        offset: usize,
        end: usize,
        prefix: &str,
        range: &Value,
    ) -> Option<Vec<Value>> {
        let tokens = crate::syntax::lex(&buffer.text).ok()?;
        let (header, selections) = tokens.windows(6).find_map(|head| {
            if head[0].text != "c"
                || head[1].text != "import"
                || head[3].text != "from"
                || head[5].text != "{"
                || !head[4].text.starts_with('"')
                || head[5].end > start
            {
                return None;
            }
            let tail = tokens.iter().skip_while(|token| token.offset < head[5].end);
            let selections = tail
                .take_while(|token| token.text != "}")
                .collect::<Vec<_>>();
            if tokens.iter().any(|token| {
                token.text == "}" && head[5].end <= token.offset && token.offset < offset
            }) {
                return None;
            }
            Some((&head[4], selections))
        })?;
        if buffer.text[buffer.text[..offset].rfind('\n').map_or(0, |at| at + 1)..offset]
            .contains("//")
        {
            return Some(Vec::new());
        }
        let parts = selections
            .split(|token| token.text == ";")
            .collect::<Vec<_>>();
        let mut used = BTreeSet::new();
        let mut selected_values = Vec::new();
        for part in &parts[..parts.len().saturating_sub(1)] {
            match part {
                [modifier, name, ..]
                    if matches!(modifier.text.as_str(), "macro" | "value") && name.text != "as" =>
                {
                    let modifier = modifier.text.as_str();
                    used.insert((name.text.as_str(), modifier));
                    if modifier == "value" {
                        let alias = match part {
                            [_, _, keyword, alias] if keyword.text == "as" => alias,
                            _ => name,
                        };
                        selected_values.push((name.text.as_str(), alias.text.as_str()));
                    }
                }
                [name, ..] => {
                    used.insert((name.text.as_str(), ""));
                }
                [] => {}
            }
        }
        let header_name = String::from_utf8(crate::syntax::decode_string(header).ok()?).ok()?;
        let (manifest_path, _) = self.project(&buffer.path);
        let manifest = crate::config::Manifest::load(&manifest_path).ok();
        let root = manifest_path.parent()?;
        let settings = manifest.as_ref().and_then(|manifest| manifest.c.as_ref());
        let resolved = crate::c_import::resolve_header(
            root,
            &buffer.path,
            &header_name,
            settings.map_or(&[][..], |settings| settings.include_dirs.as_slice()),
        )
        .ok()?;
        let mut args = Vec::new();
        if let Some(settings) = settings {
            args.extend(
                settings
                    .include_dirs
                    .iter()
                    .map(|dir| format!("-I{}", root.join(dir).display())),
            );
            args.extend(
                settings
                    .defines
                    .iter()
                    .map(|(name, value)| format!("-D{name}={value}")),
            );
        }
        let modifier = selections
            .iter()
            .rev()
            .find(|token| token.end <= start)
            .map(|token| token.text.as_str())
            .filter(|modifier| matches!(*modifier, "macro" | "value"));
        let semicolon = if buffer.text[end..].trim_start().starts_with(';') {
            ""
        } else {
            ";"
        };
        let items = crate::c_import::candidates(&resolved, &args, &selected_values).ok()?
            .into_iter()
            .filter(|candidate| candidate.name.starts_with(prefix) && !used.contains(&(candidate.name.as_str(), candidate.modifier)))
            .filter(|candidate| modifier.is_none_or(|modifier| modifier == candidate.modifier))
            .map(|candidate| {
                let prefix = if modifier.is_none() && !candidate.modifier.is_empty() {
                    format!("{} ", candidate.modifier)
                } else {
                    String::new()
                };
                let insertion = format!("{prefix}{}{semicolon}", candidate.name);
                let kind = if candidate.function { 3 } else if candidate.modifier == "value" { 22 } else { 21 };
                json!({"label":candidate.name,"detail":candidate.detail,"kind":kind,"textEdit":{"range":range,"newText":insertion}})
            })
            .collect();
        Some(items)
    }

    pub(super) fn document_uri(&self, path: &Path, analysis: &Analysis) -> Option<String> {
        self.buffers
            .iter()
            .find(|(_, buffer)| {
                analysis
                    .document(&buffer.path)
                    .zip(analysis.document(path))
                    .is_some_and(|(left, right)| std::ptr::eq(left, right))
            })
            .map(|(uri, _)| uri.clone())
            .or_else(|| positions::uri(path))
    }

    pub fn diagnostics(&self, results: &[(String, Analysis)]) -> BTreeMap<String, Value> {
        let mut grouped = BTreeMap::<String, Vec<Value>>::new();
        for uri in self.buffers.keys() {
            grouped.insert(uri.clone(), Vec::new());
        }
        for (owner, analysis) in results {
            for report in &analysis.diagnostics.diagnostics {
                let location = report.primary.as_ref().and_then(|label| {
                    let path = Path::new(&label.path);
                    let document = analysis.document(path)?;
                    Some((
                        self.document_uri(path, analysis)?,
                        positions::range(&document.text, label.byte_start, label.byte_end),
                    ))
                });
                let (uri, range) =
                    location.unwrap_or_else(|| (owner.clone(), positions::range("", 0, 0)));
                let related: Vec<_> = report.related.iter().filter_map(|label| {
                    let path = Path::new(&label.path);
                    let document = analysis.document(path)?;
                    Some(json!({"location":{"uri":self.document_uri(path,analysis)?,"range":positions::range(&document.text,label.byte_start,label.byte_end)},"message":label.label}))
                }).collect();
                let message = if report.notes.is_empty() {
                    report.message.clone()
                } else {
                    format!("{}\n{}", report.message, report.notes.join("\n"))
                };
                let diagnostic = json!({"range":range,"severity":1,"code":report.code,"source":"zeo","message":message,"relatedInformation":related});
                let diagnostics = grouped.entry(uri).or_default();
                if !diagnostics.contains(&diagnostic) {
                    diagnostics.push(diagnostic);
                }
            }
        }
        grouped
            .into_iter()
            .map(|(uri, diagnostics)| {
                let mut params = json!({"uri":uri,"diagnostics":diagnostics});
                if let Some(buffer) = self.buffers.get(&uri) {
                    params["version"] = json!(buffer.version);
                }
                (uri, params)
            })
            .collect()
    }
}
