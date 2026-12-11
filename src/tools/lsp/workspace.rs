use super::positions;
use crate::analysis::{Analysis, Completion, Overlays, Session, Settings, Snapshot};
use lsp_server::Notification;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const COMPLETION_NAME: &str = "_zeo_editor_completion";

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

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
struct ProjectIdentity {
    input: PathBuf,
    options: String,
    selection: Option<ManifestSelection>,
}

struct CapturedProject {
    identity: ProjectIdentity,
    owner: String,
    snapshot: Snapshot,
    input_error: Option<String>,
}

#[derive(Clone)]
pub(super) struct ProjectAnalysis {
    identity: ProjectIdentity,
    pub(super) owner: String,
    pub(super) analysis: Arc<Analysis>,
}

impl ProjectAnalysis {
    pub(super) fn retain_checked(current: &[Self], previous: &[Self]) -> Vec<Self> {
        current
            .iter()
            .filter_map(|project| {
                if project.analysis.is_complete() {
                    project.analysis.completion_inputs()?;
                    return Some(project.clone());
                }
                let checked = previous
                    .iter()
                    .find(|checked| checked.identity == project.identity)?;
                Some(Self {
                    identity: project.identity.clone(),
                    owner: project.owner.clone(),
                    analysis: checked.analysis.clone(),
                })
            })
            .collect()
    }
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

    pub fn analyze(&self, cancel: &Arc<AtomicBool>) -> (Vec<ProjectAnalysis>, BTreeSet<PathBuf>) {
        self.analyze_at(cancel, None)
    }
    fn analyze_at(
        &self,
        cancel: &Arc<AtomicBool>,
        completion: Option<(&Path, usize)>,
    ) -> (Vec<ProjectAnalysis>, BTreeSet<PathBuf>) {
        let (captures, input_directories) = self.capture(cancel);
        let results = captures
            .into_iter()
            .map(|capture| {
                let mut analysis = if let Some((path, offset)) = completion {
                    capture.snapshot.complete(path, offset)
                } else {
                    capture.snapshot.analyze()
                };
                if let Some(error) = capture.input_error {
                    analysis.diagnostics = error.into();
                }
                ProjectAnalysis {
                    identity: capture.identity,
                    owner: capture.owner,
                    analysis: Arc::new(analysis),
                }
            })
            .collect();
        (results, input_directories)
    }

    fn capture(&self, cancel: &Arc<AtomicBool>) -> (Vec<CapturedProject>, BTreeSet<PathBuf>) {
        let mut input_directories = BTreeSet::new();
        let mut overlays = Overlays::default();
        for buffer in self.buffers.values() {
            let _ = overlays.set(&buffer.path, buffer.version, &buffer.text);
        }
        let mut projects = BTreeSet::new();
        let mut captures: Vec<CapturedProject> = Vec::new();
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
                && contexts.iter().zip(&captures).any(
                    |((previous_loose, previous_root, previous_options), capture)| {
                        *previous_loose
                            && previous_root == &root
                            && previous_options == &options
                            && capture.snapshot.contains_document(&buffer.path)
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
            let identity = ProjectIdentity {
                input: input.clone(),
                options: options.to_string(),
                selection: selection.clone(),
            };
            if !projects.insert(identity.clone()) {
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
            captures.push(CapturedProject {
                identity,
                owner: uri.clone(),
                snapshot: session.capture(&input, &overlays),
                input_error,
            });
        }
        (captures, input_directories)
    }

    pub fn completion(
        &self,
        params: &Value,
        cancel: &Arc<AtomicBool>,
        analyses: &[ProjectAnalysis],
        checked_analyses: &[ProjectAnalysis],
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
        let Some(tokens) = completion_prefix(&buffer.text, start) else {
            return Ok(json!({"isIncomplete":false,"items":[]}));
        };
        if let Some(items) = self.c_import_completion(buffer, start, offset, end, prefix, &range) {
            return Ok(json!({"isIncomplete":false,"items":items}));
        }
        let unfinished_arm = super::std_namespace::qualified_receiver(&tokens)
            .zip(unfinished_arm_end(&buffer.text, end));
        if let Some((analysis, items)) = self
            .reuse_pattern_completion(uri, cancel, analyses, |analysis| {
                analysis.pattern_completion(&buffer.path, &buffer.text, start..end)
            })
            .or_else(|| {
                let ((receiver_start, receiver), arm_end) = unfinished_arm.as_ref()?;
                self.reuse_pattern_completion(uri, cancel, checked_analyses, |analysis| {
                    analysis.new_arm_completion(
                        &buffer.path,
                        &buffer.text,
                        *receiver_start..*arm_end,
                        receiver,
                    )
                })
            })
        {
            if let Some(items) = self.std_completion(buffer, Some(analysis), start, prefix, &range)
            {
                return Ok(json!({"isIncomplete":false,"items":items}));
            }
            let items = items
                .iter()
                .filter(|item| item.label.starts_with(prefix))
                .map(|item| completion_item(item, &range))
                .collect::<Vec<_>>();
            return Ok(json!({"isIncomplete":true,"items":items}));
        }
        let original = if buffer.text.contains("cpp import") || buffer.text.contains("c import") {
            self.analyze_at(cancel, Some((&buffer.path, start))).0
        } else {
            Vec::new()
        };
        let probe = |replacement: &str, recovery: bool| {
            let mut probe = self.clone();
            let text = &mut probe
                .buffers
                .get_mut(uri)
                .expect("completion buffer is open")
                .text;
            text.replace_range(start..end, replacement);
            if recovery && !crate::syntax::parse_recover(text).1.is_empty() {
                return Vec::new();
            }
            probe.analyze_at(cancel, Some((&buffer.path, start))).0
        };
        let mut results = if has_completion(&original, prefix) {
            original
        } else {
            probe(COMPLETION_NAME, false)
        };
        let after_member = buffer.text[end..].trim_start_matches([' ', '\t']);
        if !has_completion(&results, prefix)
            && tokens.last().is_some_and(|token| token.text == ".")
            && (after_member.is_empty() || after_member.starts_with(['\r', '\n']))
        {
            let repaired = probe(&format!("{COMPLETION_NAME};"), true);
            if !repaired.is_empty() {
                results = repaired;
            }
        }
        let active = results
            .iter()
            .find(|project| project.owner == uri)
            .or_else(|| {
                results
                    .iter()
                    .find(|project| project.analysis.document(&buffer.path).is_some())
            })
            .map(|project| project.analysis.as_ref());
        if let Some(items) = self.std_completion(buffer, active, start, prefix, &range) {
            return Ok(json!({"isIncomplete":false,"items":items}));
        }
        if unfinished_arm.is_some() && !has_completion(&results, prefix) {
            results = probe(&format!("{COMPLETION_NAME} => {{}}"), true);
        }
        let mut items = std::collections::BTreeMap::new();
        for ProjectAnalysis { analysis, .. } in results {
            for completion in analysis
                .completions()
                .filter(|item| item.label.starts_with(prefix))
            {
                items
                    .entry(completion.label.clone())
                    .or_insert_with(|| completion_item(completion, &range));
            }
        }
        Ok(json!({"isIncomplete":true,"items":items.into_values().collect::<Vec<_>>()}))
    }

    fn reuse_pattern_completion<'a>(
        &self,
        uri: &str,
        cancel: &Arc<AtomicBool>,
        analyses: &'a [ProjectAnalysis],
        locate: impl FnOnce(&'a Analysis) -> Option<(&'a str, &'a [Completion])>,
    ) -> Option<(&'a Analysis, &'a [Completion])> {
        let buffer = self.buffers.get(uri)?;
        let mut relevant = analyses
            .iter()
            .filter(|project| project.analysis.document(&buffer.path).is_some());
        let project = relevant.next()?;
        let analysis = &project.analysis;
        if relevant.next().is_some() {
            return None;
        }
        let inputs = analysis.completion_inputs()?;
        let (checked_text, items) = locate(analysis)?;
        // Capture the current inputs with the verified pattern edit undone.
        // This revalidates imports and disk files without repeating semantic checking.
        let mut probe = self.clone();
        checked_text.clone_into(&mut probe.buffers.get_mut(uri)?.text);
        let (captures, _) = probe.capture(cancel);
        let mut relevant = captures
            .iter()
            .filter(|capture| capture.snapshot.contains_document(&buffer.path));
        let capture = relevant.next()?;
        if relevant.next().is_some()
            || capture.identity != project.identity
            || capture.input_error.is_some()
        {
            return None;
        }
        (capture.snapshot.completion_inputs()?.as_str() == inputs).then_some((analysis, items))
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
        let settings = manifest
            .as_ref()
            .and_then(|manifest| manifest.c_options(root));
        let resolved = crate::c_import::resolve_header(
            root,
            &buffer.path,
            &header_name,
            settings
                .as_ref()
                .map_or(&[][..], |settings| settings.include_dirs.as_slice()),
        )
        .ok()?;
        let args = settings.map_or_else(Vec::new, |c| c.import_args());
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

    pub fn diagnostics(&self, results: &[ProjectAnalysis]) -> BTreeMap<String, Value> {
        let mut grouped = BTreeMap::<String, Vec<Value>>::new();
        for uri in self.buffers.keys() {
            grouped.insert(uri.clone(), Vec::new());
        }
        for ProjectAnalysis {
            owner, analysis, ..
        } in results
        {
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

fn completion_prefix(text: &str, start: usize) -> Option<Vec<crate::syntax::Token>> {
    // Lex an inserted identifier so comment trivia and literal contents cannot
    // masquerade as a member or a place to insert one.
    let mut tokens = crate::syntax::lex(&format!("{}{COMPLETION_NAME}", &text[..start])).ok()?;
    tokens.pop()?;
    let marker = tokens.pop()?;
    (marker.offset == start && marker.text == COMPLETION_NAME).then_some(tokens)
}

fn unfinished_arm_end(text: &str, member_end: usize) -> Option<usize> {
    let mut tail = &text[member_end..];
    let mut arm_end = member_end;
    let mut comma = false;
    loop {
        tail = tail.trim_start_matches([' ', '\t']);
        if let Some(comment) = tail.strip_prefix("/*") {
            tail = comment.split_once("*/")?.1;
        } else if tail.starts_with("//") {
            return Some(text.len() - tail.len() + tail.find('\n').unwrap_or(tail.len()));
        } else if !comma && let Some(rest) = tail.strip_prefix(',') {
            tail = rest;
            comma = true;
        } else {
            return (comma || tail.is_empty() || tail.starts_with(['\r', '\n', '}']))
                .then_some(arm_end);
        }
        arm_end = text.len() - tail.len();
    }
}

fn has_completion(projects: &[ProjectAnalysis], prefix: &str) -> bool {
    projects.iter().any(|project| {
        project
            .analysis
            .completions()
            .any(|item| item.label.starts_with(prefix))
    })
}

fn completion_item(completion: &Completion, range: &Value) -> Value {
    let kind = match completion.kind {
        crate::analysis::SymbolKind::Function => 3,
        crate::analysis::SymbolKind::Field => 5,
        crate::analysis::SymbolKind::Module => 9,
        crate::analysis::SymbolKind::Variable | crate::analysis::SymbolKind::Static => 6,
        _ => 7,
    };
    json!({"label":completion.label,"detail":completion.detail,"kind":kind,"textEdit":{"range":range,"newText":completion.label}})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_completion_history_tracks_each_live_project() {
        let mut workspace = Workspace::default();
        let cancel = Arc::new(AtomicBool::new(false));
        let healthy = "untitled:healthy.zeo";
        let broken = "untitled:broken.zeo";
        for (uri, text) in [
            (
                healthy,
                "enum Value { Empty, Symbol } fn main() -> i32 { return match Value.Empty { _ => 0 }; }",
            ),
            (broken, "fn main() -> i32 { return false; }"),
        ] {
            assert!(workspace.update(&Notification::new(
                "textDocument/didOpen".into(),
                json!({"textDocument":{"uri":uri,"version":1,"text":text}}),
            )));
        }
        let (current, _) = workspace.analyze(&cancel);
        assert_eq!(current.len(), 2);
        let checked = ProjectAnalysis::retain_checked(&current, &[]);
        assert_eq!(checked.len(), 1);
        assert_eq!(checked[0].owner, healthy);

        assert!(workspace.update(&Notification::new(
            "textDocument/didChange".into(),
            json!({"textDocument":{"uri":healthy,"version":2},"contentChanges":[{"text":"enum Value { Empty, Symbol } fn main() -> i32 { return match Value.Empty { Value.Sy }; }"}]}),
        )));
        let (current, _) = workspace.analyze(&cancel);
        let retained = ProjectAnalysis::retain_checked(&current, &checked);
        assert_eq!(retained.len(), 1);
        assert!(Arc::ptr_eq(&retained[0].analysis, &checked[0].analysis));

        let mut closed = workspace.clone();
        assert!(closed.update(&Notification::new(
            "textDocument/didClose".into(),
            json!({"textDocument":{"uri":healthy}}),
        )));
        let (current, _) = closed.analyze(&cancel);
        assert!(ProjectAnalysis::retain_checked(&current, &retained).is_empty());

        assert!(workspace.update(&Notification::new(
            "workspace/didChangeConfiguration".into(),
            json!({"settings":{"zeo":{"pointerBits":32}}}),
        )));
        let (current, _) = workspace.analyze(&cancel);
        assert!(ProjectAnalysis::retain_checked(&current, &retained).is_empty());
    }
}
