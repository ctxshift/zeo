use super::{
    positions,
    workspace::{Buffer, Workspace},
};
use crate::analysis::{Analysis, SymbolKind};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const FFI_API: &str = include_str!("../../../assets/std-ffi.zeo");
const MEM_API: &str = include_str!("../../../assets/std-mem.zeo");
const TEXT_API: &str = include_str!("../../../assets/std-text.zeo");
pub(crate) const COMPTIME_ENTRIES: &[(&str, &str)] = &[
    ("pointer_bits", "comptime fn pointer_bits() -> usize"),
    ("is_host", "comptime fn is_host() -> bool"),
    ("is_wasm", "comptime fn is_wasm() -> bool"),
    ("is_wasi", "comptime fn is_wasi() -> bool"),
    ("is_freestanding", "comptime fn is_freestanding() -> bool"),
    ("is_windows", "comptime fn is_windows() -> bool"),
    ("is_unix", "comptime fn is_unix() -> bool"),
    ("is_linux", "comptime fn is_linux() -> bool"),
    ("is_macos", "comptime fn is_macos() -> bool"),
    ("is_x86_64", "comptime fn is_x86_64() -> bool"),
    ("is_aarch64", "comptime fn is_aarch64() -> bool"),
    ("single_threaded", "comptime fn single_threaded() -> bool"),
    ("has_atomics", "comptime fn has_atomics() -> bool"),
    ("eval", "comptime fn eval(value: T) -> T"),
];

fn imported_root(text: &str, alias: &str) -> Option<String> {
    crate::syntax::parse_recover(text)
        .0
        .imports
        .into_iter()
        .find(|import| import.alias.text == alias && !import.path.text.contains('.'))
        .map(|import| import.path.text)
}

fn is_namespace_segment(text: &str) -> bool {
    crate::syntax::is_identifier(text) || crate::intrinsics::is_namespace(text)
}

fn before_cursor(text: &str, start: usize) -> Option<(usize, String)> {
    let tokens = crate::syntax::lex(text.get(..start)?).ok()?;
    qualified_receiver(tokens.split_last()?.1)
}

pub(super) fn qualified_receiver(tokens: &[crate::syntax::Token]) -> Option<(usize, String)> {
    let mut cursor = tokens.len().checked_sub(1)?;
    if tokens[cursor].text != "." {
        return None;
    }
    let mut parts = Vec::new();
    loop {
        cursor = cursor.checked_sub(1)?;
        if !is_namespace_segment(&tokens[cursor].text) {
            return None;
        }
        parts.push(tokens[cursor].text.as_str());
        if cursor == 0 || tokens[cursor - 1].text != "." {
            break;
        }
        cursor -= 1;
    }
    parts.reverse();
    Some((tokens[cursor].offset, parts.join(".")))
}

fn at_cursor(text: &str, offset: usize) -> Option<(usize, String)> {
    let tokens = crate::syntax::lex(text).ok()?;
    let mut index = tokens
        .iter()
        .position(|token| token.offset <= offset && offset < token.end)?;
    if !is_namespace_segment(&tokens[index].text) {
        return None;
    }
    let last = index;
    while index >= 2
        && tokens[index - 1].text == "."
        && is_namespace_segment(&tokens[index - 2].text)
    {
        index -= 2;
    }
    Some((
        tokens[index].offset,
        tokens[index..=last]
            .iter()
            .step_by(2)
            .map(|token| token.text.as_str())
            .collect::<Vec<_>>()
            .join("."),
    ))
}

fn value_root(analysis: &Analysis, buffer: &Buffer, offset: usize) -> bool {
    analysis
        .symbols_at(&buffer.path, offset)
        .iter()
        .any(|symbol| matches!(symbol.kind, SymbolKind::Variable | SymbolKind::Static))
}

pub(crate) fn api_entries(api: &str) -> impl Iterator<Item = (&str, &str, usize)> {
    api.match_indices('\n')
        .map(|(at, _)| at + 1)
        .chain(std::iter::once(0))
        .filter_map(|offset| {
            let line = api.get(offset..)?.lines().next()?.trim_end_matches(';');
            let declaration = line.strip_prefix("unsafe ").unwrap_or(line);
            let name = declaration.strip_prefix("fn ")?.split_once('(')?.0;
            Some((
                name,
                line,
                offset + line.len() - declaration.len() + "fn ".len(),
            ))
        })
}

fn api_file(namespace: &str) -> Option<PathBuf> {
    static FFI_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    static MEM_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    static TEXT_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    let (path, api) = match namespace {
        "ffi" => (&FFI_PATH, FFI_API),
        "mem" => (&MEM_PATH, MEM_API),
        "text" => (&TEXT_PATH, TEXT_API),
        _ => return None,
    };
    path.get_or_init(|| {
        let directory = std::env::temp_dir().join(format!("zeo-lsp-api-{}", std::process::id()));
        std::fs::create_dir_all(&directory).ok()?;
        let path = directory.join(format!("std-{namespace}.zeo"));
        std::fs::write(&path, api).ok()?;
        Some(path)
    })
    .clone()
}

fn module_file(root: &Path, name: &str) -> Option<PathBuf> {
    let directory = root.join(name.replace('.', "/"));
    let stem = name.rsplit('.').next()?;
    let conventional = directory.join(format!("{stem}.zeo"));
    if conventional.is_file() {
        return Some(conventional);
    }
    std::fs::read_dir(directory)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.extension().is_some_and(|extension| extension == "zeo")
                && !path
                    .file_stem()
                    .is_some_and(|stem| stem.to_string_lossy().ends_with("_test"))
        })
}

pub(crate) fn namespace_description(name: &str) -> Option<&'static str> {
    Some(match name {
        "mem" => "memory and storage operations",
        "num" => "numeric operations",
        "arena" => "arena allocation",
        "region" => "region lifetimes",
        "storage" => "storage capabilities",
        "map" => "hash map capabilities",
        "text" => "text operations",
        "atomic" => "atomic operations",
        "cell" => "interior mutability",
        "sync" => "synchronization primitives",
        "env" => "process environment and arguments",
        "io" => "standard input and output streams",
        "fs" => "host filesystem operations",
        "os" => "OS processes, dynamic libraries, and randomness",
        "time" => "monotonic clock and sleeping",
        "net" => "TCP networking",
        "poll" => "I/O readiness polling",
        "cpu" => "CPU worker tasks",
        "thread" => "thread operations",
        "cancel" => "cancellation",
        "task" => "asynchronous tasks",
        "view" => "interface views",
        "ffi" => "foreign function support",
        "ownership" => "resource ownership",
        "closure" => "closure operations",
        "comptime" => "compile-time evaluation",
        "test" => "test assertions",
        _ => return None,
    })
}

struct Namespace {
    name: String,
    package: Option<(PathBuf, PathBuf)>,
}

impl Workspace {
    fn imported_namespace(&self, buffer: &Buffer, alias: &str) -> Option<Namespace> {
        let name = imported_root(&buffer.text, alias)?;
        let builtin = || {
            (name == "intrinsic").then(|| Namespace {
                name: name.clone(),
                package: None,
            })
        };
        let (manifest, options) = self.project(&buffer.path);
        if manifest.extension()? != "toml" {
            return builtin();
        }
        let root = manifest.parent()?;
        let cache = options["packageCache"]
            .as_str()
            .map_or_else(|| root.join(".zeo-packages"), |path| root.join(path));
        let graph = crate::packages::Graph::load(&manifest, &cache, false, false).ok()?;
        let package = &graph.packages[&graph.root];
        let library = if let Some(id) = package.dependencies.get(&name) {
            &graph.packages[id]
        } else if package.manifest.package.namespace.as_deref() == Some(&name) {
            package
        } else {
            return builtin();
        };
        crate::intrinsics::is_library(&library.manifest.package.name).then(|| Namespace {
            name: library.manifest.package.namespace.clone().unwrap_or(name),
            package: Some((
                library.directory.join("package.toml"),
                library
                    .directory
                    .join(&library.manifest.package.source_root),
            )),
        })
    }

    pub(super) fn std_completion(
        &self,
        buffer: &Buffer,
        analysis: Option<&Analysis>,
        start: usize,
        prefix: &str,
        range: &Value,
    ) -> Option<Vec<Value>> {
        let (root, path) = before_cursor(&buffer.text, start)?;
        if analysis.is_some_and(|analysis| value_root(analysis, buffer, root)) {
            return None;
        }
        let (alias, module) = path.split_once('.').unwrap_or((&path, ""));
        let package = self.imported_namespace(buffer, alias)?.package;
        let mut items = BTreeMap::new();
        if module.is_empty() {
            for name in crate::intrinsics::NAMESPACES
                .iter()
                .filter(|name| name.starts_with(prefix))
            {
                let detail = format!(
                    "{alias}.{name}: {}",
                    namespace_description(name).unwrap_or("compiler operations")
                );
                items.insert((*name).to_owned(), json!({"label":name,"detail":detail,"kind":9,"textEdit":{"range":range,"newText":name}}));
            }
            if let Some((_, root)) = &package
                && let Ok(entries) = std::fs::read_dir(root)
            {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with(prefix)
                        && let Some(path) = module_file(root, &name)
                    {
                        let detail = format!(
                            "module {alias}.{name} ({})",
                            path.strip_prefix(root).unwrap_or(&path).display()
                        );
                        items.insert(name.clone(), json!({"label":name,"detail":detail,"kind":9,"textEdit":{"range":range,"newText":name}}));
                    }
                }
            }
        } else {
            if let Some((_, root)) = &package
                && module_file(root, module).is_some()
            {
                return None;
            }
            match module {
                "ffi" | "mem" | "text" => {
                    let api = match module {
                        "ffi" => FFI_API,
                        "mem" => MEM_API,
                        _ => TEXT_API,
                    };
                    for (name, detail, _) in
                        api_entries(api).filter(|(name, _, _)| name.starts_with(prefix))
                    {
                        items.insert(name.to_owned(), json!({"label":name,"detail":detail,"kind":3,"textEdit":{"range":range,"newText":name}}));
                    }
                }
                "comptime" => {
                    for (name, detail) in COMPTIME_ENTRIES
                        .iter()
                        .copied()
                        .filter(|(name, _)| name.starts_with(prefix))
                    {
                        items.insert(name.to_owned(), json!({"label":name,"detail":detail,"kind":3,"textEdit":{"range":range,"newText":name}}));
                    }
                }
                _ => return None,
            }
        }
        Some(items.into_values().collect())
    }

    pub(super) fn std_feature(
        &self,
        buffer: &Buffer,
        analysis: &Analysis,
        method: &str,
        offset: usize,
    ) -> Option<Value> {
        if !matches!(method, "textDocument/hover" | "textDocument/definition") {
            return None;
        }
        let (root, path) = at_cursor(&buffer.text, offset)?;
        if value_root(analysis, buffer, root) {
            return None;
        }
        let (alias, module) = path.split_once('.').unwrap_or((&path, ""));
        let Namespace {
            name: root_name,
            package,
        } = self.imported_namespace(buffer, alias)?;
        let (detail, path, span) = if module.is_empty() {
            let (manifest, _) = package?;
            let text = std::fs::read_to_string(&manifest).ok()?;
            let start = text
                .find(&format!("namespace = \"{root_name}\""))
                .map_or(0, |at| at + "namespace = \"".len());
            (
                format!("package {root_name}"),
                manifest,
                start..start + root_name.len(),
            )
        } else {
            let first = module.split('.').next()?;
            if let Some((_, root)) = &package
                && let Some(path) = module_file(root, first)
            {
                if module != first {
                    return None;
                }
                (format!("module {alias}.{first}"), path, 0..0)
            } else if matches!(first, "ffi" | "mem" | "text") {
                let api = match first {
                    "ffi" => FFI_API,
                    "mem" => MEM_API,
                    _ => TEXT_API,
                };
                let operation = module.split_once('.').map(|(_, operation)| operation);
                let (detail, start, end) = if let Some(operation) = operation {
                    let (name, detail, start) =
                        api_entries(api).find(|(name, _, _)| *name == operation)?;
                    (detail.to_owned(), start, start + name.len())
                } else {
                    (
                        format!("{alias}.{first}: {}", namespace_description(first)?),
                        0,
                        0,
                    )
                };
                (detail, api_file(first)?, start..end)
            } else if (module == "comptime" || module.starts_with("comptime."))
                && method == "textDocument/hover"
            {
                let detail = if let Some(operation) = module.strip_prefix("comptime.") {
                    COMPTIME_ENTRIES
                        .iter()
                        .find(|(name, _)| *name == operation)
                        .map(|(_, detail)| (*detail).to_owned())?
                } else {
                    format!("{alias}.comptime: compile-time evaluation and target queries")
                };
                return Some(json!({"contents":{"kind":"plaintext","value":detail}}));
            } else {
                return None;
            }
        };
        if method == "textDocument/hover" {
            return Some(json!({"contents":{"kind":"plaintext","value":detail}}));
        }
        let text = std::fs::read_to_string(&path).ok()?;
        Some(
            json!({"uri":positions::uri(&path)?,"range":positions::range(&text,span.start,span.end)}),
        )
    }
}
