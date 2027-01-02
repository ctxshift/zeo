use super::select::{
    ClassMember, ClassSelection, class, constant, direct_member, function, function_prefix,
    function_signature, has_keyword, has_usable_method, location, lookup_children, min_arity,
    parameter_types, public, record_key, scalar_constant_value, select, select_overload,
    split_top_level, template_id, unavailable, value_type,
};
use super::{
    CachedDeclarations, Class, Constant, Declaration, Field, Function, Location, MemberRequest,
    Overload, SelectionRequest, ValueType, selection_display,
};
use clang::{
    Clang, Entity, EntityKind, EvaluationResult, Index, RefQualifier, Type, TypeKind, Unsaved,
};
use serde::{Deserialize, Serialize};
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

static CLANG_LOCK: Mutex<()> = Mutex::new(());
const MEMORY_CACHE_CAPACITY: usize = 64;
static IMPORT_CACHE_LOCK: Mutex<()> = Mutex::new(());
static MEMORY_CACHE: Mutex<MemoryCache> = Mutex::new(MemoryCache {
    generation: 0,
    entries: VecDeque::new(),
});

struct MemoryCache {
    generation: u64,
    entries: VecDeque<(String, MemoryInspection)>,
}

type SearchDirectories = BTreeMap<PathBuf, Option<DirectoryListing>>;

#[derive(PartialEq, Eq)]
struct DirectoryListing {
    resolved: PathBuf,
    entries: Vec<(OsString, EntryKind)>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum EntryKind {
    File,
    Directory,
    Link(Option<(PathBuf, bool)>),
    Other,
}

struct MemoryInspection {
    cached: CachedInspection,
    directories: SearchDirectories,
}

pub(crate) fn clear_memory_cache() {
    let mut cache = MEMORY_CACHE.lock().expect("C++ memory cache lock poisoned");
    cache.generation += 1;
    cache.entries.clear();
}

fn search_directories<'a>(
    header: &'a Path,
    dependencies: impl Iterator<Item = &'a PathBuf>,
    arguments: &'a [String],
) -> std::io::Result<SearchDirectories> {
    let mut paths: BTreeSet<_> = std::iter::once(header)
        .chain(dependencies.map(PathBuf::as_path))
        .filter_map(Path::parent)
        .collect();
    let mut args = arguments.iter();
    while let Some(argument) = args.next() {
        if let Some(path) = argument.strip_prefix("-I") {
            let path = if path.is_empty() {
                args.next().map(String::as_str)
            } else {
                Some(path)
            };
            if let Some(path) = path {
                paths.insert(Path::new(path));
            }
        }
    }
    let mut pending: Vec<_> = paths
        .into_iter()
        .map(|path| {
            if path.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                path.to_owned()
            }
        })
        .collect();
    let mut directories = BTreeMap::new();
    let mut traversed = BTreeSet::new();
    let mut entries_seen = 0;
    while let Some(path) = pending.pop() {
        if directories.contains_key(&path) {
            continue;
        }
        // An incomplete walk cannot prove that a previously missing include stayed missing.
        if directories.len() == MAX_SEARCH_DIRECTORIES {
            return Err(std::io::Error::other(
                "C++ include directory scan exceeds its limit",
            ));
        }
        let entries = match std::fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                directories.insert(path, None);
                continue;
            }
            Err(error) => return Err(error),
        };
        let resolved = path.canonicalize()?;
        let descend = traversed.insert(resolved.clone());
        let mut listing = Vec::new();
        let mut children = Vec::new();
        for entry in entries {
            entries_seen += 1;
            if entries_seen > MAX_SEARCH_ENTRIES {
                return Err(std::io::Error::other(
                    "C++ include directory entries exceed the scan limit",
                ));
            }
            let entry = entry?;
            let kind = entry.file_type()?;
            let is_link = kind.is_symlink();
            #[cfg(windows)]
            let is_link = is_link || {
                use std::os::windows::fs::MetadataExt as _;
                const REPARSE_POINT: u32 = 0x0400;
                entry.metadata()?.file_attributes() & REPARSE_POINT != 0
            };
            let kind = if is_link {
                let target = match entry.path().canonicalize() {
                    Ok(path) => {
                        let is_directory = path.metadata()?.is_dir();
                        Some((path, is_directory))
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                        ) =>
                    {
                        None
                    }
                    Err(error) => return Err(error),
                };
                EntryKind::Link(target)
            } else if kind.is_dir() {
                EntryKind::Directory
            } else if kind.is_file() {
                EntryKind::File
            } else {
                EntryKind::Other
            };
            if descend
                && matches!(
                    kind,
                    EntryKind::Directory | EntryKind::Link(Some((_, true)))
                )
            {
                children.push(entry.path());
            }
            listing.push((entry.file_name(), kind));
        }
        listing.sort_unstable();
        children.sort_unstable();
        pending.extend(children);
        directories.insert(
            path,
            Some(DirectoryListing {
                resolved,
                entries: listing,
            }),
        );
    }
    Ok(directories)
}

const MAX_SEARCH_DIRECTORIES: usize = 4_096;
const MAX_SEARCH_ENTRIES: usize = 131_072;

static CLANG_LOAD_FAILURE: OnceLock<String> = OnceLock::new();
pub(super) const INSPECTION_SCHEMA: u32 = 21;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CachedInspection {
    pub(super) schema: u32,
    pub(super) digest: String,
    pub(super) payload: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct InspectionPayload {
    pub(super) dependencies: BTreeMap<PathBuf, String>,
    pub(super) importer: PathBuf,
    pub(super) importer_digest: String,
    pub(super) declarations: Vec<Declaration>,
    #[serde(default)]
    pub(super) names: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) exception_origins: BTreeMap<String, Location>,
}

struct Inspection {
    declarations: Vec<Declaration>,
    names: Vec<String>,
    dependencies: BTreeSet<PathBuf>,
    importer: PathBuf,
    exception_origins: BTreeMap<String, Location>,
}

#[derive(Clone, Copy, Serialize)]
pub(crate) enum Requests<'a> {
    Explicit(&'a [SelectionRequest]),
    Inferred(&'a [Usage]),
}

/// A Zeo name referenced through a C++ import alias.
#[derive(Serialize)]
pub struct Usage {
    pub name: String,
    pub member: Option<String>,
    pub called: bool,
}

/// Inspects selected, fully qualified declarations in a C++ header.
/// The caller owns include paths, macros and target arguments passed to Clang.
pub fn inspect(
    header: &Path,
    selections: &[SelectionRequest],
    arguments: &[String],
) -> Result<Vec<Declaration>, String> {
    inspect_dependencies(header, Requests::Explicit(selections), &[], arguments)
        .map(|inspection| inspection.declarations)
}

pub fn inspect_cached(
    header: &Path,
    selections: &[SelectionRequest],
    arguments: &[String],
    cache_root: &Path,
) -> Result<CachedDeclarations, String> {
    inspect_import(
        header,
        Requests::Explicit(selections),
        &[],
        arguments,
        Some(cache_root),
    )
}

pub fn inspect_inferred(
    header: &Path,
    usages: &[Usage],
    arguments: &[String],
) -> Result<CachedDeclarations, String> {
    inspect_import(header, Requests::Inferred(usages), &[], arguments, None)
}

pub fn inspect_inferred_cached(
    header: &Path,
    usages: &[Usage],
    arguments: &[String],
    cache_root: &Path,
) -> Result<CachedDeclarations, String> {
    inspect_import(
        header,
        Requests::Inferred(usages),
        &[],
        arguments,
        Some(cache_root),
    )
}

pub(crate) fn inspect_import(
    header: &Path,
    requests: Requests<'_>,
    exception_types: &[&str],
    arguments: &[String],
    cache_root: Option<&Path>,
) -> Result<CachedDeclarations, String> {
    #[cfg(target_os = "macos")]
    let sdk_arguments;
    #[cfg(target_os = "macos")]
    let arguments = if arguments.iter().any(|arg| {
        arg.starts_with("-isysroot")
            || arg.starts_with("--sysroot")
            || arg.starts_with("--target")
            || arg == "-target"
    }) {
        arguments
    } else if let Some(sdk) = macos_sdk() {
        sdk_arguments = arguments
            .iter()
            .cloned()
            .chain(["-isysroot".into(), sdk])
            .collect::<Vec<_>>();
        &sdk_arguments
    } else {
        arguments
    };
    let _guard = IMPORT_CACHE_LOCK
        .lock()
        .map_err(|error| error.to_string())?;
    let inputs = (
        header,
        &requests,
        arguments,
        std::env::var_os("LIBCLANG_PATH").map(|path| path.to_string_lossy().into_owned()),
    );
    let key = if exception_types.is_empty() {
        serde_json::to_vec(&inputs)
    } else {
        serde_json::to_vec(&(inputs, exception_types))
    }
    .map_err(|error| error.to_string())?;
    let key = crate::fingerprint::bytes(&key);
    let path = cache_root.map(|root| root.join(format!("{key}.json")));
    let (generation, memory_entry) = {
        let mut memory = MEMORY_CACHE.lock().map_err(|error| error.to_string())?;
        let entry = if path.is_none() {
            memory
                .entries
                .iter()
                .position(|(cached_key, _)| *cached_key == key)
                .and_then(|index| memory.entries.remove(index))
                .map(|(_, entry)| entry)
        } else {
            None
        };
        (memory.generation, entry)
    };
    let disk_entry = path.as_ref().and_then(|path| {
        let bytes = std::fs::read(path).ok()?;
        serde_json::from_slice::<CachedInspection>(&bytes).ok()
    });
    let validated = disk_entry
        .as_ref()
        .or_else(|| memory_entry.as_ref().map(|entry| &entry.cached))
        .and_then(|cached| {
            let payload = validated_payload(cached, exception_types)?;
            if let Some(entry) = &memory_entry
                && !search_directories(header, payload.dependencies.keys(), arguments)
                    .is_ok_and(|directories| directories == entry.directories)
            {
                return None;
            }
            Some((cached.digest.clone(), payload))
        });
    if let Some((identity, payload)) = validated {
        if let Some(entry) = memory_entry {
            remember_inspection(generation, key, entry)?;
        }
        crate::metrics::count("cpp_import_cache_hits", 1);
        return Ok(CachedDeclarations {
            declarations: payload.declarations,
            names: payload.names,
            identity,
            exception_origins: payload.exception_origins,
        });
    }
    crate::metrics::count("cpp_import_cache_misses", 1);
    let Inspection {
        declarations,
        names,
        dependencies,
        importer,
        exception_origins,
    } = inspect_dependencies(header, requests, exception_types, arguments)?;
    let directories = path
        .is_none()
        .then(|| search_directories(header, dependencies.iter(), arguments).ok())
        .flatten();
    let dependencies = dependencies
        .into_iter()
        .map(|path| crate::fingerprint::file(&path).map(|digest| (path, digest)))
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let payload = serde_json::to_string(&InspectionPayload {
        dependencies,
        importer_digest: crate::fingerprint::file(&importer)?,
        importer,
        declarations: declarations.clone(),
        names: names.clone(),
        exception_origins: exception_origins.clone(),
    })
    .map_err(|error| error.to_string())?;
    let saved = CachedInspection {
        schema: INSPECTION_SCHEMA,
        digest: crate::fingerprint::bytes(payload.as_bytes()),
        payload,
    };
    let identity = saved.digest.clone();
    if let Some(path) = &path {
        crate::cache::publish(
            path,
            &serde_json::to_vec(&saved).map_err(|error| error.to_string())?,
        )?;
    } else if let Some(directories) = directories {
        remember_inspection(
            generation,
            key,
            MemoryInspection {
                cached: saved,
                directories,
            },
        )?;
    }
    Ok(CachedDeclarations {
        declarations,
        names,
        identity,
        exception_origins,
    })
}

#[cfg(target_os = "macos")]
fn macos_sdk() -> Option<String> {
    static DEFAULT_SDK: OnceLock<Option<String>> = OnceLock::new();
    std::env::var("SDKROOT")
        .ok()
        .filter(|path| Path::new(path).join("usr/include").is_dir())
        .or_else(|| {
            DEFAULT_SDK
                .get_or_init(|| {
                    let output = std::process::Command::new("xcrun")
                        .args(["--sdk", "macosx", "--show-sdk-path"])
                        .output()
                        .ok()?;
                    let path = String::from_utf8(output.stdout).ok()?;
                    let path = path.trim();
                    (output.status.success() && Path::new(path).join("usr/include").is_dir())
                        .then(|| path.to_owned())
                })
                .clone()
        })
}

fn remember_inspection(
    generation: u64,
    key: String,
    entry: MemoryInspection,
) -> Result<(), String> {
    let mut memory = MEMORY_CACHE.lock().map_err(|error| error.to_string())?;
    // A watched change can clear the cache while Clang is still inspecting.
    if memory.generation == generation {
        if memory.entries.len() == MEMORY_CACHE_CAPACITY {
            memory.entries.pop_back();
        }
        memory.entries.push_front((key, entry));
    }
    Ok(())
}

fn validated_payload(
    cached: &CachedInspection,
    exception_types: &[&str],
) -> Option<InspectionPayload> {
    if cached.schema != INSPECTION_SCHEMA
        || crate::fingerprint::bytes(cached.payload.as_bytes()) != cached.digest
    {
        return None;
    }
    let payload = serde_json::from_str::<InspectionPayload>(&cached.payload).ok()?;
    (exception_types
        .iter()
        .all(|ty| payload.exception_origins.contains_key(*ty))
        && crate::fingerprint::file(&payload.importer).ok().as_deref()
            == Some(&payload.importer_digest)
        && payload
            .dependencies
            .iter()
            .all(|(path, digest)| crate::fingerprint::file(path).ok().as_deref() == Some(digest)))
    .then_some(payload)
}

fn inspect_dependencies(
    header: &Path,
    requests: Requests<'_>,
    exception_types: &[&str],
    arguments: &[String],
) -> Result<Inspection, String> {
    let _guard = CLANG_LOCK.lock().map_err(|error| error.to_string())?;
    if let Some(error) = CLANG_LOAD_FAILURE.get() {
        return Err(error.clone());
    }
    let clang = Clang::new().map_err(|error| {
        let setting = std::env::var_os("LIBCLANG_PATH").map(|value| {
            let path = Path::new(&value);
            format!(
                " LIBCLANG_PATH='{}' {}. Unset it to use libclang discovery, or set it to an installed libclang file or its directory.",
                path.display(),
                if path.exists() { "could not be loaded" } else { "does not exist" }
            )
        });
        let message = format!(
            "C++ import requires libclang: {error}.{setting} Install LLVM/Clang or set LIBCLANG_PATH to its library directory",
            setting = setting.as_deref().unwrap_or("")
        );
        let _ = CLANG_LOAD_FAILURE.set(message.clone());
        message
    })?;
    let importer = clang_sys::get_library()
        .ok_or("libclang has no loaded library")?
        .path()
        .to_owned();
    let index = Index::new(&clang, false, false);
    let mut parser = index.parser(header);
    let mut args = vec![
        "-x".to_owned(),
        "c++-header".to_owned(),
        "-std=c++17".to_owned(),
    ];
    args.extend_from_slice(arguments);
    let unit = parser
        .arguments(&args)
        .detailed_preprocessing_record(true)
        .parse()
        .map_err(|error| format!("cannot parse C++ header '{}': {error}", header.display()))?;
    let errors = unit
        .get_diagnostics()
        .into_iter()
        .filter(|diagnostic| {
            matches!(
                diagnostic.get_severity(),
                clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
            )
        })
        .map(|diagnostic| {
            let location = diagnostic.get_location().get_file_location();
            format!(
                "{}:{}:{}: {}",
                location
                    .file
                    .map_or_else(|| header.to_owned(), |file| file.get_path())
                    .display(),
                location.line,
                location.column,
                diagnostic.get_text()
            )
        })
        .collect::<Vec<_>>();
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    let mut dependencies = BTreeSet::from([header.to_owned()]);
    collect_inclusions(unit.get_entity(), &mut dependencies);
    let probe = ClassProbe {
        index: &index,
        args: &args,
        header,
        preamble: OnceCell::new(),
        signature_types: RefCell::default(),
    };
    let exception_origins = probe.validate_exception_types(exception_types, &mut dependencies)?;
    let inferred = matches!(requests, Requests::Inferred(_));
    let inferred_selections;
    let (selections, short_calls) = match requests {
        Requests::Explicit(selections) => (selections, BTreeMap::new()),
        Requests::Inferred(usages) => {
            let (selections, short_calls) = infer_selections(unit.get_entity(), usages, &probe)?;
            inferred_selections = selections;
            (inferred_selections.as_slice(), short_calls)
        }
    };
    let names = selections
        .iter()
        .map(|request| {
            if request.macro_constant {
                format!("macro {}", request.name)
            } else if request.value_struct {
                request.alias.as_ref().map_or_else(
                    || format!("value {}", request.name),
                    |alias| format!("value {} as {alias}", request.name),
                )
            } else {
                selection_display(
                    &request.name,
                    request.signature.as_ref(),
                    request.alias.as_deref(),
                )
            }
        })
        .collect::<Vec<_>>();
    let mut declarations = selections
        .iter()
        .zip(&names)
        .map(|(request, display)| {
            let selection = request.name.as_str();
            let resolve = || {
                if request.value_struct {
                    // Resolve all aliases before inspecting any nested fields.
                    return Ok(Declaration::ValueStruct(probe.value_record(selection)?));
                }
                if request.macro_constant {
                    return macro_constant(unit.get_entity(), &index, &args, header, selection)
                        .map(Declaration::Constant);
                }
                let class_selection = || match &request.members {
                    Some(members) if inferred => ClassSelection::Inferred {
                        required: members,
                        short_calls: short_calls.get(selection).map_or(&[], Vec::as_slice),
                    },
                    Some(members) => ClassSelection::Explicit(members),
                    None => ClassSelection::Bare,
                };
                let mut matched_class = false;
                let explicit = request
                    .signature
                    .as_ref()
                    .map(|signature| (&probe, signature));
                let found = select(unit.get_entity(), selection, explicit, |entity| {
                    matched_class = true;
                    if instantiated_class_template(entity).is_some() {
                        return probe.specialization(selection, class_selection());
                    }
                    class(
                        &probe,
                        entity,
                        entity,
                        selection,
                        class_selection(),
                        direct_member,
                        |candidates, qualified, signature| {
                            select_overload(
                                &probe,
                                candidates,
                                qualified,
                                Some(selection),
                                signature,
                            )
                        },
                    )
                });
                if let Some((_, signature)) = explicit {
                    if found.is_ok() || !selection.contains('<') {
                        return found;
                    }
                    return probe
                        .callable_template_overload(selection, None, signature, &[])
                        .map(|function| Declaration::Functions(vec![function]));
                }
                if matched_class {
                    return found;
                }
                if primary_class_template(unit.get_entity(), selection)?.is_some() {
                    return probe
                        .specialization(selection, class_selection())
                        .map(Declaration::Class);
                }
                // A nested type can exist only in an instantiated parent. Let
                // Clang resolve the name as a type when cursor lookup misses it.
                if found.is_err()
                    && split_top_level(selection, "::")?.len() > 1
                    && let Ok(class) = probe.probed_class(selection, class_selection())
                {
                    return class.map(Declaration::Class);
                }
                if request.members.is_some() {
                    return Err(format!(
                        "C++ selection '{selection}' does not name a supported class"
                    ));
                }
                if found.is_ok() || !selection.contains('<') {
                    return found;
                }
                let Some(file_name) = header.file_name().and_then(|name| name.to_str()) else {
                    return found;
                };
                if file_name.contains('"') {
                    return found;
                }
                let probe = header.with_extension("zeo-cpp-probe.cpp");
                let contents =
                    format!("#include \"{file_name}\"\nauto zeo_cpp_probe = &{selection};\n");
                let unsaved = [Unsaved::new(&probe, contents)];
                let mut parser = index.parser(&probe);
                if let Ok(instantiated) = parser.arguments(&args).unsaved(&unsaved).parse()
                    && !instantiated.get_diagnostics().iter().any(|diagnostic| {
                        matches!(
                            diagnostic.get_severity(),
                            clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
                        )
                    })
                    && let Some(reference) = probe_reference(instantiated.get_entity())
                {
                    return function(reference, selection)
                        .map(|function| Declaration::Functions(vec![function]));
                }
                found
            };
            resolve().map_err(|error| format!("selection '{display}': {error}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let constants = selections
        .iter()
        .zip(&declarations)
        .zip(&names)
        .filter_map(|((request, declaration), display)| {
            (matches!(declaration, Declaration::Constant(_)) && !request.macro_constant)
                .then_some((request.name.as_str(), display.as_str()))
        })
        .collect::<Vec<_>>();
    probe.validate_constants(&constants)?;
    let mut selected = BTreeMap::new();
    for ((request, display), declaration) in selections.iter().zip(&names).zip(&declarations) {
        if let Declaration::Functions(functions) = declaration {
            for function in functions {
                let explicit = request.signature.is_some();
                if let Some(previous_explicit) =
                    selected.insert(function.selection_identity(), explicit)
                    && (explicit || previous_explicit)
                {
                    return Err(format!(
                        "selection '{display}': duplicate C++ overload selection"
                    ));
                }
            }
        }
    }
    super::value_abi::resolve(&probe, selections, &names, &mut declarations)?;
    Ok(Inspection {
        declarations,
        names,
        dependencies,
        importer,
        exception_origins,
    })
}

type InferredSelections = (Vec<SelectionRequest>, BTreeMap<String, Vec<MemberRequest>>);

fn collect_inclusions(root: Entity<'_>, dependencies: &mut BTreeSet<PathBuf>) {
    let mut pending = vec![root];
    while let Some(entity) = pending.pop() {
        if entity.get_kind() == EntityKind::InclusionDirective
            && let Some(file) = entity.get_file()
        {
            dependencies.insert(file.get_path());
        }
        pending.extend(entity.get_children());
    }
}

fn infer_selections(
    root: Entity<'_>,
    usages: &[Usage],
    probe: &ClassProbe<'_, '_>,
) -> Result<InferredSelections, String> {
    let mut selections = BTreeMap::new();
    let mut classes = BTreeMap::new();
    let mut unresolved = BTreeSet::new();
    for usage in usages {
        let mut parts = std::iter::once((usage.name.as_str(), usage.member.as_deref())).chain(
            usage
                .name
                .rmatch_indices('_')
                .map(|(index, _)| (&usage.name[..index], Some(&usage.name[index + 1..]))),
        );
        let mut resolved = false;
        for (name, member) in &mut parts {
            let Some((qualified, entity)) = infer_selection(root, name, member.is_some())? else {
                continue;
            };
            if matches!(
                entity.get_kind(),
                EntityKind::ClassDecl | EntityKind::StructDecl
            ) {
                let (class, members) = classes
                    .entry(qualified)
                    .or_insert_with(|| (entity, BTreeSet::new()));
                if !class.is_definition() && entity.is_definition() {
                    *class = entity;
                }
                let member = member.or_else(|| usage.called.then_some("new"));
                if let Some(member) = member.filter(|member| *member != "release") {
                    let children = class.get_children();
                    let member = member
                        .strip_prefix("set_")
                        .filter(|field| {
                            !has_usable_method(&children, member)
                                && children.iter().any(|child| {
                                    child.get_name().as_deref() == Some(*field)
                                        && scalar_field(*child, field)
                                            .is_some_and(|field| !field.readonly)
                                })
                        })
                        .unwrap_or(member);
                    members.insert(member);
                }
            } else {
                if usage.called {
                    unresolved.insert(usage.name.as_str());
                }
                selections.insert(
                    qualified.clone(),
                    SelectionRequest::from(qualified.as_str()),
                );
            }
            resolved = true;
            break;
        }
        if !resolved {
            if macro_constant(root, probe.index, probe.args, probe.header, &usage.name).is_ok() {
                selections.insert(
                    format!("macro {}", usage.name),
                    SelectionRequest {
                        name: usage.name.clone(),
                        alias: None,
                        macro_constant: true,
                        value_struct: false,
                        signature: None,
                        members: None,
                    },
                );
            } else if usage.called {
                unresolved.insert(usage.name.as_str());
            }
        }
    }
    let to_member = |name: &str| MemberRequest {
        name: name.to_owned(),
        alias: None,
        signature: None,
    };
    let mut short_calls = BTreeMap::new();
    for (name, (entity, members)) in classes {
        // The semantic checker resolves short calls by receiver type. A failure
        // on another class with a method of the same name must not block it.
        let children = entity.get_children();
        let candidates = children
            .iter()
            .copied()
            .filter_map(|member| {
                let name = member.get_name()?;
                if members.contains(name.as_str()) {
                    return None;
                }
                let called = unresolved.contains(name.as_str());
                if matches!(
                    member.get_kind(),
                    EntityKind::Method | EntityKind::FunctionTemplate
                ) {
                    return (called && !member.is_static_method()).then_some(name);
                }
                let setter = format!("set_{name}");
                let writes =
                    unresolved.contains(setter.as_str()) && !has_usable_method(&children, &setter);
                if !called && !writes {
                    return None;
                }
                let field = scalar_field(member, &name)?;
                (called || !field.readonly).then_some(name)
            })
            .collect::<BTreeSet<_>>();
        if members.is_empty()
            && candidates.is_empty()
            && super::value_abi::is_value_record(probe, &name)
        {
            selections.insert(
                name.clone(),
                SelectionRequest {
                    name,
                    alias: None,
                    macro_constant: false,
                    value_struct: true,
                    signature: None,
                    members: None,
                },
            );
            continue;
        }
        short_calls.insert(
            name.clone(),
            candidates.iter().map(|name| to_member(name)).collect(),
        );
        selections.insert(
            name.clone(),
            SelectionRequest {
                name,
                alias: None,
                macro_constant: false,
                value_struct: false,
                signature: None,
                members: Some(members.into_iter().map(to_member).collect()),
            },
        );
    }
    Ok((selections.into_values().collect(), short_calls))
}

fn scalar_field(entity: Entity<'_>, name: &str) -> Option<Field> {
    if entity.get_kind() == EntityKind::FieldDecl {
        return super::select::field(entity, name).ok();
    }
    None
}

fn infer_selection<'tu>(
    root: Entity<'tu>,
    name: &str,
    classes_only: bool,
) -> Result<Option<(String, Entity<'tu>)>, String> {
    let mut pending = vec![(root, String::new())];
    let mut names = BTreeMap::new();
    while let Some((parent, prefix)) = pending.pop() {
        for child in parent.get_children() {
            let Some(child_name) = child.get_name() else {
                continue;
            };
            if child.get_kind() == EntityKind::Namespace {
                pending.push((child, format!("{prefix}{child_name}::")));
            } else if child_name == name
                && (matches!(
                    child.get_kind(),
                    EntityKind::ClassDecl | EntityKind::StructDecl
                ) || !classes_only
                    && matches!(
                        child.get_kind(),
                        EntityKind::FunctionDecl
                            | EntityKind::VarDecl
                            | EntityKind::EnumConstantDecl
                    ))
            {
                let entry = names.entry(format!("{prefix}{name}")).or_insert(child);
                if child.is_definition() {
                    *entry = child;
                }
            }
        }
    }
    if names.len() > 1 {
        return Err(format!(
            "C++ name '{name}' is ambiguous; use an explicit selection block"
        ));
    }
    Ok(names.into_iter().next())
}

fn probe_reference(root: Entity<'_>) -> Option<Entity<'_>> {
    let mut pending = root
        .get_children()
        .into_iter()
        .find(|entity| entity.get_name().as_deref() == Some("zeo_cpp_probe"))?
        .get_children();
    while let Some(entity) = pending.pop() {
        if entity.get_kind() == EntityKind::DeclRefExpr
            && let Some(reference) = entity.get_reference()
            && reference.get_kind() == EntityKind::FunctionDecl
        {
            return Some(reference);
        }
        pending.extend(entity.get_children());
    }
    None
}

fn validate_constant(
    index: &Index<'_>,
    args: &[String],
    header: &Path,
    selection: &str,
) -> Result<(), String> {
    let file_name = header
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("C++ header name must be UTF-8")?;
    if file_name.contains('"') {
        return Err("C++ header name contains a quote".into());
    }
    let probe = header.with_extension("zeo-cpp-constant-probe.cpp");
    let contents =
        format!("#include \"{file_name}\"\nconstexpr auto zeo_cpp_probe = {selection};\n");
    let unsaved = [Unsaved::new(&probe, contents)];
    let unit = index
        .parser(&probe)
        .arguments(args)
        .unsaved(&unsaved)
        .parse()
        .map_err(|error| error.to_string())?;
    if let Some(error) = unit.get_diagnostics().into_iter().find(|diagnostic| {
        matches!(
            diagnostic.get_severity(),
            clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
        )
    }) {
        return Err(format!(
            "C++ constant '{selection}' is not a usable compile-time value: {}",
            error.get_text()
        ));
    }
    Ok(())
}

fn macro_constant(
    root: Entity<'_>,
    index: &Index<'_>,
    args: &[String],
    header: &Path,
    name: &str,
) -> Result<Constant, String> {
    if name.is_empty()
        || !name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        || !name
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
    {
        return Err(format!("C++ macro '{name}' must be a single identifier"));
    }
    let definition = root
        .get_children()
        .into_iter()
        .filter(|entity| {
            entity.get_kind() == EntityKind::MacroDefinition
                && entity.get_name().as_deref() == Some(name)
        })
        .next_back()
        .ok_or_else(|| format!("C++ macro '{name}' was not found"))?;
    if definition.is_function_like_macro() {
        return Err(format!(
            "C++ macro '{name}' is function-like; select an object-like constant"
        ));
    }
    if context_dependent_macro(root, definition, &mut BTreeSet::new()) {
        return Err(format!(
            "C++ macro '{name}' depends on the expansion context"
        ));
    }
    let file_name = header
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("C++ header name must be UTF-8")?;
    if file_name.contains('"') {
        return Err("C++ header name contains a quote".into());
    }
    let probe = header.with_extension("zeo-cpp-macro-probe.cpp");
    let contents = format!(
        "#include \"{file_name}\"\nconstexpr auto zeo_cpp_probe = {name};\nconstexpr auto zeo_cpp_probe_size = sizeof({name});\n"
    );
    let unsaved = [Unsaved::new(&probe, contents)];
    let unit = index
        .parser(&probe)
        .arguments(args)
        .unsaved(&unsaved)
        .parse()
        .map_err(|error| error.to_string())?;
    if let Some(error) = unit.get_diagnostics().into_iter().find(|diagnostic| {
        matches!(
            diagnostic.get_severity(),
            clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
        )
    }) {
        return Err(format!(
            "C++ macro '{name}' is not a supported compile-time value: {}",
            error.get_text()
        ));
    }
    let probe = unit
        .get_entity()
        .get_children()
        .into_iter()
        .find(|entity| entity.get_name().as_deref() == Some("zeo_cpp_probe"))
        .ok_or_else(|| format!("C++ macro '{name}' could not be evaluated"))?;
    let evaluated = probe
        .evaluate()
        .or_else(|| {
            probe
                .get_children()
                .into_iter()
                .find_map(|child| child.evaluate())
        })
        .ok_or_else(|| format!("C++ macro '{name}' could not be evaluated"))?;
    let (ty, value) = match evaluated {
        EvaluationResult::String(text) => {
            std::str::from_utf8(text.as_bytes())
                .map_err(|_| format!("C++ macro '{name}' string is not UTF-8"))?;
            let size = unit
                .get_entity()
                .get_children()
                .into_iter()
                .find(|entity| entity.get_name().as_deref() == Some("zeo_cpp_probe_size"))
                .and_then(|entity| entity.evaluate())
                .ok_or_else(|| format!("C++ macro '{name}' string size could not be evaluated"))?;
            let size = match size {
                EvaluationResult::SignedInteger(value) => u64::try_from(value)
                    .map_err(|_| format!("C++ macro '{name}' string size is unsupported"))?,
                EvaluationResult::UnsignedInteger(value) => value,
                _ => return Err(format!("C++ macro '{name}' string size is unsupported")),
            };
            if size != text.as_bytes().len() as u64 + 1 {
                return Err(format!(
                    "C++ macro '{name}' string contains an embedded NUL or is not a UTF-8 literal"
                ));
            }
            let mut literal = String::from("\"");
            for byte in text.as_bytes() {
                match byte {
                    b' '..=b'~' if *byte != b'\\' && *byte != b'"' => {
                        literal.push(char::from(*byte));
                    }
                    _ => {
                        let _ = write!(literal, "\\x{byte:02X}");
                    }
                }
            }
            literal.push('"');
            (ValueType::Text, literal)
        }
        evaluated => {
            let ty = value_type(
                probe
                    .get_type()
                    .ok_or_else(|| format!("C++ macro '{name}' has no type"))?,
                probe,
            )?;
            let value = scalar_constant_value(evaluated, &ty, name)?;
            (ty, value)
        }
    };
    Ok(Constant {
        ty,
        value,
        location: location(definition)?,
    })
}

fn context_dependent_macro(
    root: Entity<'_>,
    definition: Entity<'_>,
    seen: &mut BTreeSet<String>,
) -> bool {
    let Some(range) = definition.get_range() else {
        return true;
    };
    for token in range.tokenize() {
        let spelling = token.get_spelling();
        if matches!(
            spelling.as_str(),
            "__LINE__"
                | "__FILE__"
                | "__COUNTER__"
                | "__DATE__"
                | "__TIME__"
                | "__TIMESTAMP__"
                | "__BASE_FILE__"
                | "__INCLUDE_LEVEL__"
                | "##"
        ) {
            return true;
        }
        if seen.insert(spelling.clone())
            && let Some(nested) = root
                .get_children()
                .into_iter()
                .filter(|entity| {
                    entity.get_kind() == EntityKind::MacroDefinition
                        && entity.get_name().as_deref() == Some(spelling.as_str())
                })
                .next_back()
            && nested != definition
            && context_dependent_macro(root, nested, seen)
        {
            return true;
        }
    }
    false
}

fn primary_class_template<'tu>(
    root: Entity<'tu>,
    selection: &str,
) -> Result<Option<Entity<'tu>>, String> {
    let segments = split_top_level(selection, "::")?;
    let Some((last, namespaces)) = segments.split_last() else {
        return Ok(None);
    };
    let (name, args) = template_id(last)?;
    if args.is_none() {
        return Ok(None);
    }
    let mut parents = vec![root];
    for namespace in namespaces {
        parents = parents
            .into_iter()
            .flat_map(lookup_children)
            .filter(|child| {
                child.get_kind() == EntityKind::Namespace
                    && child.get_name().as_deref() == Some(*namespace)
            })
            .collect();
    }
    Ok(parents.into_iter().flat_map(lookup_children).find(|child| {
        child.get_kind() == EntityKind::ClassTemplate && child.get_name().as_deref() == Some(name)
    }))
}

fn instantiated_class_template(entity: Entity<'_>) -> Option<Entity<'_>> {
    let template = entity.get_template()?;
    if !matches!(
        template.get_kind(),
        EntityKind::ClassTemplate | EntityKind::ClassTemplatePartialSpecialization
    ) {
        return None;
    }
    let definition = template.get_definition().unwrap_or(template);
    // Instantiations can have no visible children and share the template's source location.
    // A concrete specialization has its own definition, even when it is empty.
    (!entity.is_definition()
        || entity.get_location() == template.get_location()
        || entity.get_location() == definition.get_location())
    .then_some(definition)
}

fn implicit_class(
    probe: &ClassProbe<'_, '_>,
    selection: &str,
    concrete: &str,
    template: Entity<'_>,
    record: Entity<'_>,
    members: ClassSelection<'_>,
) -> Result<Class, String> {
    let children = template.get_children();
    let mut methods = match members {
        ClassSelection::Explicit(requests) => {
            probe.unambiguous_methods(selection, &children, requests)
        }
        ClassSelection::Bare | ClassSelection::Inferred { .. } => BTreeMap::new(),
    };
    let arguments = |member: Entity<'_>| {
        let probe_types = specialization_probe_types(selection, concrete, template, &children)?;
        let types = member
            .get_arguments()
            .unwrap_or_default()
            .into_iter()
            .map(|arg| {
                let name = arg
                    .get_type()
                    .ok_or("unknown C++ parameter type")?
                    .get_display_name();
                Ok(replace_template_identifiers(
                    &name,
                    &probe_types.replacements,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let mut aliases = String::new();
        let mut declarations = Vec::new();
        for (i, ty) in types.iter().enumerate() {
            let name = format!("zeo_cpp_param{i}");
            let _ = writeln!(aliases, "using {name} = {ty};");
            declarations.push(format!("{} arg{i}", probe_types.qualified(&name)));
        }
        let arguments = (0..types.len())
            .map(|i| format!("arg{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        Ok::<_, String>((probe_types.with_scoped(&aliases), declarations, arguments))
    };
    class(
        probe,
        template,
        record,
        selection,
        members,
        |member, qualified| {
            let name = member.get_name().unwrap_or_default();
            match member.get_kind() {
                EntityKind::Constructor => {
                    let (prelude, parameters, arguments) = arguments(member)?;
                    let body = format!(
                        "{prelude}auto zeo_cpp_probe({}) {{ return new {selection}({arguments}); }}",
                        parameters.join(", ")
                    );
                    probe.reference(qualified, &body, EntityKind::Constructor)
                }
                EntityKind::Method | EntityKind::ConversionFunction => {
                    if let Some(function) = methods.remove(&name) {
                        return Ok(ClassMember::Function(function));
                    }
                    let overloaded = children
                        .iter()
                        .filter(|child| child.get_name().as_deref() == Some(name.as_str()))
                        .take(2)
                        .count()
                        > 1;
                    let body = if overloaded {
                        // The address of an overload set also sees inaccessible overloads.
                        let (prelude, mut parameters, arguments) = arguments(member)?;
                        let call = if member.is_static_method() {
                            format!("{selection}::{name}")
                        } else {
                            let qualifier = if member.is_const_method() {
                                "const "
                            } else {
                                ""
                            };
                            parameters.insert(0, format!("{qualifier}{selection}* self"));
                            format!("self->{name}")
                        };
                        format!(
                            "{prelude}auto zeo_cpp_probe({}) {{ return {call}({arguments}); }}",
                            parameters.join(", ")
                        )
                    } else {
                        format!("auto zeo_cpp_probe = &{selection}::{name};")
                    };
                    probe.reference(qualified, &body, member.get_kind())
                }
                EntityKind::FieldDecl if member.get_bit_field_width().is_none() => {
                    let body = format!(
                        "inline auto zeo_cpp_field_addr({selection}* self) {{ return __builtin_addressof(self->{name}); }}\nusing zeo_cpp_probe = decltype(static_cast<{selection}*>(nullptr)->{name});"
                    );
                    probe.with_entity(qualified, &body, |entity| {
                        let ty = entity
                            .get_type()
                            .ok_or("unknown C++ field type")?
                            .get_canonical_type();
                        Ok(ClassMember::Field(Field {
                            class: selection.to_owned(),
                            name,
                            ty: member
                                .get_type()
                                .and_then(|ty| super::select::pointer_sized_type(ty, member))
                                .map_or_else(|| value_type(ty, entity), Ok)?,
                            readonly: ty.is_const_qualified(),
                            location: location(member)?,
                        }))
                    })
                }
                EntityKind::VarDecl if has_keyword(member, "constexpr") => {
                    let body = format!("constexpr auto zeo_cpp_probe = {selection}::{name};");
                    probe.with_entity(qualified, &body, |entity| {
                        let mut result = constant(entity, qualified)?;
                        result.location = location(member)?;
                        Ok(ClassMember::Constant(result))
                    })
                }
                _ => direct_member(member, qualified),
            }
        },
        |candidates, qualified, signature| {
            probe.template_member_overload(
                selection, concrete, template, &children, candidates, qualified, signature,
            )
        },
    )
}

struct SpecializationProbeTypes {
    prelude: String,
    replacements: BTreeMap<String, String>,
    namespace: String,
}

impl SpecializationProbeTypes {
    fn with_scoped(&self, declarations: &str) -> String {
        if self.namespace.is_empty() {
            format!("{}{declarations}\n", self.prelude)
        } else {
            format!(
                "{}namespace {} {{\n{declarations}\n}}\n",
                self.prelude, self.namespace
            )
        }
    }

    fn qualified(&self, name: &str) -> String {
        if self.namespace.is_empty() {
            format!("::{name}")
        } else {
            format!("::{}::{name}", self.namespace)
        }
    }
}

fn specialization_probe_types(
    selection: &str,
    concrete: &str,
    template: Entity<'_>,
    children: &[Entity<'_>],
) -> Result<SpecializationProbeTypes, String> {
    let segments = split_top_level(concrete, "::")?;
    let (concrete_name, namespaces) = segments.split_last().ok_or("missing C++ class name")?;
    let parameters = children
        .iter()
        .filter(|child| {
            matches!(
                child.get_kind(),
                EntityKind::TemplateTypeParameter
                    | EntityKind::NonTypeTemplateParameter
                    | EntityKind::TemplateTemplateParameter
            )
        })
        .collect::<Vec<_>>();
    let partial = template.get_kind() == EntityKind::ClassTemplatePartialSpecialization;
    let namespace_scope = template.get_semantic_parent().is_some_and(|parent| {
        matches!(
            parent.get_kind(),
            EntityKind::TranslationUnit | EntityKind::Namespace
        )
    });
    let deduce_values = parameters
        .iter()
        .any(|parameter| parameter.get_kind() == EntityKind::NonTypeTemplateParameter)
        && namespace_scope
        && parameters.iter().all(|parameter| {
            parameter.get_kind() != EntityKind::TemplateTemplateParameter
                && !has_keyword(**parameter, "...")
        });
    let mut replacements = BTreeMap::new();
    let namespace = if namespace_scope {
        namespaces.join("::")
    } else {
        String::new()
    };
    let mut prelude = format!("using zeo_cpp_selected_class = {selection};\n");
    if partial || deduce_values {
        // Deduce arguments in C++ so value replacements preserve their types, including enum
        // values, defaults and the exact type of an argument to an `auto` parameter.
        if !namespace.is_empty() {
            let _ = writeln!(prelude, "namespace {namespace} {{");
        }
        prelude.push_str("template<class> struct zeo_cpp_template_args;\n");
        let mut declarations = Vec::new();
        let mut primary_args = Vec::new();
        let mut aliases = String::new();
        for (index, parameter) in parameters.into_iter().enumerate() {
            let kind = parameter.get_kind();
            let argument = if partial {
                let declaration = parameter
                    .get_range()
                    .ok_or("missing C++ template parameter")?
                    .tokenize()
                    .iter()
                    .map(clang::token::Token::get_spelling)
                    .collect::<Vec<_>>()
                    .join(" ");
                declarations.push(declaration);
                parameter.get_name()
            } else {
                let argument = format!("zeo_arg{index}");
                let declaration = if kind == EntityKind::TemplateTypeParameter {
                    "class"
                } else {
                    "auto"
                };
                declarations.push(format!("{declaration} {argument}"));
                primary_args.push(argument.clone());
                Some(argument)
            };
            if let Some(name) = parameter.get_name() {
                let argument = argument.expect("named template parameter");
                let alias = format!("arg{index}");
                let qualification = if namespace.is_empty() {
                    "::".to_owned()
                } else {
                    format!("::{namespace}::")
                };
                let concrete_parameter = format!(
                    "{qualification}zeo_cpp_template_args<::zeo_cpp_selected_class>::{alias}"
                );
                let replacement = match kind {
                    EntityKind::TemplateTypeParameter => {
                        let _ = writeln!(aliases, "using {alias} = {argument};");
                        format!("typename {concrete_parameter}")
                    }
                    EntityKind::NonTypeTemplateParameter => {
                        let _ = writeln!(aliases, "static constexpr auto {alias} = {argument};");
                        concrete_parameter
                    }
                    _ => continue,
                };
                replacements.insert(name, replacement);
            }
        }
        let pattern = if partial {
            template
                .get_display_name()
                .ok_or("missing C++ specialization pattern")?
        } else {
            let name = template.get_name().ok_or("missing C++ template name")?;
            format!("{name}<{}>", primary_args.join(", "))
        };
        let _ = writeln!(
            prelude,
            "template<{}> struct zeo_cpp_template_args<{pattern}> {{\n{aliases}}};",
            declarations.join(", ")
        );
        if !namespace.is_empty() {
            prelude.push_str("}\n");
        }
    } else {
        let (_, template_arguments) = template_id(concrete_name)?;
        let template_arguments = template_arguments.ok_or("missing C++ template arguments")?;
        for (index, (parameter, argument)) in
            parameters.into_iter().zip(template_arguments).enumerate()
        {
            if let Some(name) = parameter.get_name() {
                if parameter.get_kind() == EntityKind::TemplateTypeParameter {
                    // Apply qualifiers to the complete type. For T = X*, const T&
                    // is X* const&, not const X*&.
                    let alias = format!("zeo_cpp_template_arg{index}");
                    let _ = writeln!(prelude, "using {alias} = {argument};");
                    replacements.insert(name, format!("::{alias}"));
                } else {
                    replacements.insert(name, argument.to_owned());
                }
            }
        }
    }
    for child in children {
        if matches!(
            child.get_kind(),
            EntityKind::TypedefDecl | EntityKind::TypeAliasDecl
        ) && let Some(name) = child.get_name()
        {
            replacements.insert(
                name.clone(),
                format!("typename ::zeo_cpp_selected_class::{name}"),
            );
        }
    }
    Ok(SpecializationProbeTypes {
        prelude,
        replacements,
        namespace,
    })
}

fn replace_template_identifiers(name: &str, replacements: &BTreeMap<String, String>) -> String {
    let separator = |ch: char| !ch.is_alphanumeric() && ch != '_';
    let mut output = String::new();
    for part in name.split_inclusive(separator) {
        let token = part.trim_end_matches(separator);
        let replacement = if output.ends_with("::") {
            token
        } else {
            replacements.get(token).map_or(token, String::as_str)
        };
        output.push_str(replacement);
        output.push_str(&part[token.len()..]);
    }
    output
}

pub(super) struct ClassProbe<'a, 'clang> {
    index: &'a Index<'clang>,
    args: &'a [String],
    header: &'a Path,
    preamble: OnceCell<Option<(crate::Scratch, Vec<String>)>>,
    signature_types: RefCell<BTreeMap<Vec<String>, Vec<String>>>,
}

impl ClassProbe<'_, '_> {
    fn validate_exception_types(
        &self,
        types: &[&str],
        dependencies: &mut BTreeSet<PathBuf>,
    ) -> Result<BTreeMap<String, Location>, String> {
        if types.is_empty() {
            return Ok(BTreeMap::new());
        }
        let file_name = self
            .header
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("C++ header name must be UTF-8")?;
        if file_name.contains('"') {
            return Err("C++ header name contains a quote".into());
        }
        let mut contents = format!(
            "#include <exception>\n#include <new>\n#include <type_traits>\n#include \"{file_name}\"\n"
        );
        let first_mapping_line = contents.lines().count() + 1;
        for (index, ty) in types.iter().enumerate() {
            let alias = format!("zeo_cpp_exception_{index}");
            let _ = write!(
                contents,
                "using {alias} = ::std::remove_cv_t<::{ty}>; static_assert(std::is_convertible_v<{alias}*, ::std::exception*> && !std::is_same_v<{alias}, ::std::exception>, \"expected a publicly and unambiguously derived std::exception class\"); static_assert(!std::is_convertible_v<{alias}*, ::std::bad_alloc*>, \"already caught by AllocationFailure\");"
            );
            for earlier in 0..index {
                let _ = write!(
                    contents,
                    " static_assert(!std::is_convertible_v<{alias}*, zeo_cpp_exception_{earlier}*>, \"already caught by an earlier mapping\");"
                );
            }
            contents.push('\n');
        }
        let probe = self.header.with_extension("zeo-cpp-exception-probe.cpp");
        let unsaved = [Unsaved::new(&probe, contents)];
        let unit = self
            .index
            .parser(&probe)
            .arguments(self.args)
            .unsaved(&unsaved)
            .detailed_preprocessing_record(true)
            .parse()
            .map_err(|error| format!("cannot check C++ exception mappings: {error}"))?;
        if let Some(error) = unit.get_diagnostics().into_iter().find(|diagnostic| {
            matches!(
                diagnostic.get_severity(),
                clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
            )
        }) {
            let location = error.get_location().get_file_location();
            let ty = location
                .file
                .filter(|file| file.get_path() == probe)
                .and_then(|_| (location.line as usize).checked_sub(first_mapping_line))
                .and_then(|index| types.get(index));
            let text = error.get_text();
            return Err(ty.map_or_else(
                || format!("cannot check C++ exception mappings: {text}"),
                |ty| format!("exception mapping '{ty}': {text}"),
            ));
        }
        collect_inclusions(unit.get_entity(), dependencies);
        let aliases: BTreeMap<_, _> = unit
            .get_entity()
            .get_children()
            .into_iter()
            .filter_map(|entity| {
                let index = entity
                    .get_name()?
                    .strip_prefix("zeo_cpp_exception_")?
                    .parse::<usize>()
                    .ok()?;
                let declaration = entity
                    .get_typedef_underlying_type()?
                    .get_canonical_type()
                    .get_declaration()?;
                let origin = declaration.get_definition().unwrap_or(declaration);
                Some((index, origin))
            })
            .collect();
        types
            .iter()
            .enumerate()
            .map(|(index, ty)| {
                let origin = aliases.get(&index).ok_or_else(|| {
                    format!("exception mapping '{ty}': C++ declaration has no type origin")
                })?;
                Ok((
                    (*ty).to_owned(),
                    location(*origin)
                        .map_err(|error| format!("exception mapping '{ty}': {error}"))?,
                ))
            })
            .collect()
    }
}

impl ClassProbe<'_, '_> {
    fn validate_constants(&self, names: &[(&str, &str)]) -> Result<(), String> {
        if names.is_empty() {
            return Ok(());
        }
        if names.len() > 1 {
            let mut body = String::new();
            for (index, (name, _)) in names.iter().enumerate() {
                let _ = writeln!(body, "constexpr auto zeo_cpp_constant_{index} = {name};");
            }
            body.push_str("constexpr bool zeo_cpp_probe = true;");
            if self
                .with_entity("constant selections", &body, |_| Ok(()))
                .is_ok()
            {
                return Ok(());
            }
        }
        for (name, display) in names {
            validate_constant(self.index, self.args, self.header, name)
                .map_err(|error| format!("selection '{display}': {error}"))?;
        }
        Ok(())
    }

    pub(super) fn signature_types(
        &self,
        signature: &crate::syntax::CppSignature,
    ) -> Result<Vec<String>, String> {
        if signature.params.is_empty() {
            return Ok(Vec::new());
        }
        if let Some(types) = self.signature_types.borrow().get(&signature.params) {
            return Ok(types.clone());
        }
        let body = format!(
            "using zeo_cpp_probe = void({});",
            signature.params.join(", ")
        );
        let types: Vec<_> = self
            .with_entity("signature", &body, |entity| {
                let ty = entity
                    .get_typedef_underlying_type()
                    .ok_or("missing signature type")?;
                Ok(parameter_types(ty)
                    .iter()
                    .map(clang::Type::get_display_name)
                    .collect())
            })
            .map_err(|error| format!("invalid C++ signature '{signature}': {error}"))?;
        self.signature_types
            .borrow_mut()
            .insert(signature.params.clone(), types.clone());
        Ok(types)
    }

    pub(super) fn overload_call(
        &self,
        function: &Function,
        class: Option<&str>,
        constructor: bool,
    ) -> Result<(), String> {
        let overload = function.overload.as_ref().expect("selected overload");
        let parameters = &overload.canonical_params[..function.parameters.len()];
        let declarations = parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| {
                format!(
                    "using zeo_cpp_param{index} = {ty}; zeo_cpp_param{index} zeo_cpp_arg{index}();"
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let arguments = (0..parameters.len())
            .map(|index| format!("zeo_cpp_arg{index}()"))
            .collect::<Vec<_>>()
            .join(", ");
        let receiver = class
            .filter(|_| !constructor && !function.static_method)
            .map_or_else(String::new, |class| {
                let qualifier = if function.const_method { "const " } else { "" };
                format!("{qualifier}{class}* zcpp_self")
            });
        let expression = super::render_cxx::overload_call(
            function,
            &function.name,
            class,
            constructor,
            &arguments,
        );
        let body = format!(
            "{declarations}\ninline void zeo_cpp_probe({receiver}) {{ (void)({expression}); }}"
        );
        self.with_entity(&function.name, &body, |entity| {
            let mut pending = entity.get_children();
            while let Some(child) = pending.pop() {
                if child
                    .get_reference()
                    .and_then(|entity| entity.get_usr())
                    .is_some_and(|usr| usr.0 == overload.declaration)
                {
                    return Ok(());
                }
                pending.extend(child.get_children());
            }
            Err(format!(
                "C++ call '{}' resolves to a different overload",
                function.name
            ))
        })
    }

    pub(super) fn callable_template_overload(
        &self,
        selection: &str,
        class: Option<&str>,
        signature: &crate::syntax::CppSignature,
        candidates: &[Entity<'_>],
    ) -> Result<Function, String> {
        let params = self.signature_types(signature)?;
        let arity = params.len();
        let kind = if class.is_some() {
            EntityKind::Method
        } else {
            EntityKind::FunctionDecl
        };
        let no_match = || format!("no C++ overload matches '{selection}{signature}'");
        let read = |entity: Entity<'_>, const_method| {
            let reference = find_call_reference(entity, &[kind]).ok_or_else(no_match)?;
            if const_method && !reference.is_const_method() {
                return Err(no_match());
            }
            let ty = reference.get_type().ok_or_else(no_match)?;
            let types = parameter_types(ty);
            let canonical = types.iter().map(Type::get_display_name).collect::<Vec<_>>();
            if !canonical.starts_with(&params) {
                return Err(no_match());
            }
            let declaration = reference
                .get_usr()
                .ok_or("C++ overload has no declaration identity")?
                .0;
            // The probe has checked access and deletion. Specialized cursor token ranges
            // may span macros and unrelated declarations.
            let mut function = function_signature(reference, selection, Some(&types[..arity]))?;
            function.may_throw |= arity < canonical.len();
            function.overload = Some(Overload {
                declaration,
                canonical_params: canonical,
                return_type: reference.get_result_type().map_or_else(
                    || "void".into(),
                    |ty| ty.get_canonical_type().get_display_name(),
                ),
                lvalue_ref: ty.get_ref_qualifier() == Some(RefQualifier::LValue),
            });
            Ok(function)
        };
        let qualified = format!("::{}", selection.trim_start_matches("::"));
        let exact = |is_const| {
            // Deduce only the return type. A typed pointer excludes different parameter
            // lists, including longer overloads callable with trailing defaults.
            let params = signature.params.join(", ");
            let mut body = String::new();
            if let Some(class) = class {
                let cv = if is_const { " const" } else { "" };
                for reference in ["", " &"] {
                    let _ = writeln!(
                        body,
                        "template<class R> auto zeo_cpp_exact(R ({class}::*p)({params}){cv}{reference}) {{ return p; }}"
                    );
                }
            }
            if !is_const {
                let _ = writeln!(
                    body,
                    "template<class R> auto zeo_cpp_exact(R (*p)({params})) {{ return p; }}"
                );
            }
            let probe = |result: &str| {
                let body =
                    format!("{body}auto zeo_cpp_probe = zeo_cpp_exact{result}(&{qualified});");
                self.with_entity(selection, &body, |entity| Ok(read(entity, is_const)))
                    .ok()
            };
            if let Some(function) = probe("") {
                return Some(function);
            }
            // If the specialization still has template arguments to deduce, C++ needs a
            // complete target pointer type. Try the concrete result types from the header.
            let results = candidates
                .iter()
                .filter_map(Entity::get_result_type)
                .map(|ty| ty.get_canonical_type())
                .filter(|ty| !matches!(ty.get_kind(), TypeKind::Dependent | TypeKind::Unexposed))
                .map(|ty| ty.get_display_name())
                .collect::<BTreeSet<_>>();
            let mut matches = results
                .iter()
                .filter_map(|result| probe(&format!("<{result}>")));
            let function = matches.next()?;
            if matches.next().is_some() {
                return Some(Err(format!(
                    "C++ call '{selection}{signature}' is ambiguous"
                )));
            }
            Some(function)
        };
        if let Some(function) = exact(signature.const_method) {
            let function = function?;
            self.overload_call(&function, class, false)?;
            return Ok(function);
        }
        let declarations = params
            .iter()
            .enumerate()
            .map(|(index, ty)| {
                format!(
                    "using zeo_cpp_param{index} = {ty}; zeo_cpp_param{index} zeo_cpp_arg{index}();"
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let arguments = (0..arity)
            .map(|index| format!("zeo_cpp_arg{index}()"))
            .collect::<Vec<_>>()
            .join(", ");
        let (receiver, target) = match class {
            Some(class) => {
                let qualifier = if signature.const_method { "const " } else { "" };
                let member = selection
                    .strip_prefix(class)
                    .and_then(|name| name.strip_prefix("::"))
                    .ok_or("missing C++ member template name")?;
                (
                    format!("{qualifier}{class}* zcpp_self"),
                    format!("zcpp_self->{member}"),
                )
            }
            None => (String::new(), qualified.clone()),
        };
        let body = format!(
            "{declarations}\ninline void zeo_cpp_probe({receiver}) {{ (void)({target}({arguments})); }}"
        );
        let fallback = self.with_entity(selection, &body, |entity| {
            read(entity, signature.const_method)
        });
        let function = if class.is_some()
            && !signature.const_method
            && !fallback
                .as_ref()
                .is_ok_and(|function| !function.const_method)
        {
            exact(true).unwrap_or(fallback)?
        } else {
            fallback?
        };
        self.overload_call(&function, class, false)?;
        Ok(function)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "keeps specialization probing helper unified"
    )]
    fn template_member_overload(
        &self,
        selection: &str,
        concrete: &str,
        template: Entity<'_>,
        children: &[Entity<'_>],
        candidates: &[Entity<'_>],
        qualified: &str,
        signature: &crate::syntax::CppSignature,
    ) -> Result<Function, String> {
        let probe_types = specialization_probe_types(selection, concrete, template, children)?;
        let arity = self.signature_types(signature)?.len();
        let mut seen = BTreeSet::new();
        let mut matches = candidates
            .iter()
            .copied()
            .filter(|entity| {
                matches!(
                    entity.get_kind(),
                    EntityKind::Constructor | EntityKind::Method | EntityKind::ConversionFunction
                ) && entity.get_usr().is_none_or(|usr| seen.insert(usr))
                    && (!signature.const_method
                        || (entity.is_const_method() && !entity.is_static_method()))
                    && entity.get_type().and_then(|ty| ty.get_ref_qualifier())
                        != Some(RefQualifier::RValue)
            })
            .filter_map(|entity| {
                let raw_params = entity
                    .get_arguments()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|arg| {
                        let name = arg.get_type()?.get_display_name();
                        Some(replace_template_identifiers(&name, &probe_types.replacements))
                    })
                    .collect::<Option<Vec<_>>>()?;
                let prelude = probe_types.with_scoped(&format!(
                    "using zeo_cpp_candidate = void({});",
                    raw_params.join(", ")
                ));
                let probe_body = format!(
                    "{prelude}template<class Requested, class Candidate> struct zeo_cpp_signatures;\nusing zeo_cpp_probe = zeo_cpp_signatures<void({}), {}>;",
                    signature.params.join(", "),
                    probe_types.qualified("zeo_cpp_candidate"),
                );
                let canonical = self
                    .with_entity(qualified, &probe_body, |probe_entity| {
                        let signatures = probe_entity
                            .get_typedef_underlying_type()
                            .and_then(|ty| ty.get_template_argument_types())
                            .ok_or("missing parameter types")?;
                        let [Some(requested), Some(candidate)] = signatures.as_slice() else {
                            return Err("missing parameter types".into());
                        };
                        let types = parameter_types(*candidate);
                        // The same specialization can be spelled with or without default arguments.
                        if !types.starts_with(&parameter_types(*requested)) {
                            return Ok(None);
                        }
                        Ok(Some(types
                            .iter()
                            .map(Type::get_display_name)
                            .collect::<Vec<_>>()))
                    })
                    .ok()??;
                (arity == canonical.len() || arity >= min_arity(entity, candidates, canonical.len()))
                    .then_some((entity, canonical))
            })
            .collect::<Vec<_>>();
        if !signature.const_method && matches.iter().any(|(entity, _)| !entity.is_const_method()) {
            matches.retain(|(entity, _)| !entity.is_const_method());
        }
        if matches.iter().any(|(entity, _)| !entity.is_variadic()) {
            matches.retain(|(entity, _)| !entity.is_variadic());
        }
        if matches
            .iter()
            .any(|(_, canonical)| canonical.len() == arity)
        {
            matches.retain(|(_, canonical)| canonical.len() == arity);
        }
        let (entity, canonical) = match matches.as_slice() {
            [] => return Err(format!("no C++ overload matches '{qualified}{signature}'")),
            [matched] => (*matched).clone(),
            _ => return Err(format!("C++ call '{qualified}{signature}' is ambiguous")),
        };
        if !public(entity) {
            return Err(format!(
                "C++ overload '{qualified}{signature}' must be public"
            ));
        }
        if entity.is_variadic() {
            return Err(format!(
                "C++ variadic function '{qualified}' is unsupported"
            ));
        }
        if unavailable(entity) {
            return Err(format!(
                "C++ function '{qualified}' is deleted or unavailable"
            ));
        }
        let is_ctor = entity.get_kind() == EntityKind::Constructor;
        let lvalue_ref =
            entity.get_type().and_then(|ty| ty.get_ref_qualifier()) == Some(RefQualifier::LValue);
        let return_type = if is_ctor || arity < canonical.len() {
            "void".into()
        } else {
            let raw_ret = entity
                .get_result_type()
                .map_or_else(|| "void".into(), |ty| ty.get_display_name());
            let sub_ret = replace_template_identifiers(&raw_ret, &probe_types.replacements);
            let prelude = probe_types.with_scoped(&format!("using zeo_cpp_result = {sub_ret};"));
            self.with_entity(
                qualified,
                &format!(
                    "{prelude}using zeo_cpp_probe = {};",
                    probe_types.qualified("zeo_cpp_result")
                ),
                |probe_entity| {
                    Ok(probe_entity.get_typedef_underlying_type().map_or_else(
                        || "void".into(),
                        |ty| ty.get_canonical_type().get_display_name(),
                    ))
                },
            )?
        };
        let header_loc = location(entity)?;
        let provisional = Function {
            name: qualified.to_owned(),
            zeo_alias: None,
            result: ValueType::Void,
            parameters: vec![ValueType::Void; arity],
            parameter_names: Vec::new(),
            static_method: entity.is_static_method(),
            const_method: entity.is_const_method(),
            may_throw: false,
            overload: Some(Overload {
                declaration: String::new(),
                canonical_params: canonical.clone(),
                return_type,
                lvalue_ref,
            }),
            usr: None,
            location: header_loc.clone(),
        };
        let declarations = canonical[..arity]
            .iter()
            .enumerate()
            .map(|(index, ty)| {
                format!(
                    "using zeo_cpp_param{index} = {ty}; zeo_cpp_param{index} zeo_cpp_arg{index}();"
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let arguments = (0..arity)
            .map(|index| format!("zeo_cpp_arg{index}()"))
            .collect::<Vec<_>>()
            .join(", ");
        let receiver = if !is_ctor && !provisional.static_method {
            let qualifier = if provisional.const_method {
                "const "
            } else {
                ""
            };
            format!("{qualifier}{selection}* zcpp_self")
        } else {
            String::new()
        };
        let expression = super::render_cxx::overload_call(
            &provisional,
            qualified,
            Some(selection),
            is_ctor,
            &arguments,
        );
        let probe_body = format!(
            "{declarations}\ninline void zeo_cpp_probe({receiver}) {{ (void)({expression}); }}"
        );
        let expected_kind = if is_ctor {
            &[EntityKind::Constructor][..]
        } else {
            &[EntityKind::Method, EntityKind::ConversionFunction][..]
        };
        let function = self.with_entity(qualified, &probe_body, |probe_entity| {
            let reference = find_call_reference(probe_entity, expected_kind).ok_or_else(|| {
                format!("C++ call '{qualified}' could not resolve template overload")
            })?;
            let inst_types = parameter_types(
                reference
                    .get_type()
                    .ok_or_else(|| format!("C++ overload '{qualified}{signature}' has no type"))?,
            );
            let inst_canonical = inst_types
                .iter()
                .map(Type::get_display_name)
                .collect::<Vec<_>>();
            let inst_lvalue_ref = reference.get_type().and_then(|ty| ty.get_ref_qualifier())
                == Some(RefQualifier::LValue);
            let declaration = reference
                .get_usr()
                .ok_or("C++ overload has no declaration identity")?
                .0;
            let mut function = function_prefix(reference, qualified, Some(&inst_types[..arity]))?;
            function.location = header_loc;
            function.overload = Some(Overload {
                declaration,
                canonical_params: inst_canonical.clone(),
                return_type: reference.get_result_type().map_or_else(
                    || "void".into(),
                    |ty| ty.get_canonical_type().get_display_name(),
                ),
                lvalue_ref: inst_lvalue_ref,
            });
            function.may_throw |= arity < inst_canonical.len();
            Ok(function)
        })?;
        self.overload_call(&function, Some(selection), is_ctor)?;
        Ok(function)
    }

    fn specialization(&self, name: &str, members: ClassSelection<'_>) -> Result<Class, String> {
        self.probed_class(name, members)?
    }

    fn probed_class(
        &self,
        name: &str,
        members: ClassSelection<'_>,
    ) -> Result<Result<Class, String>, String> {
        let body =
            format!("using zeo_cpp_probe = {name};\nstatic_assert(sizeof(zeo_cpp_probe) > 0);");
        self.with_entity(name, &body, |entity| {
            let ty = entity
                .get_type()
                .ok_or("unknown C++ specialization type")?
                .get_canonical_type();
            let declaration = ty
                .get_declaration()
                .ok_or("missing C++ specialization declaration")?;
            if !matches!(
                declaration.get_kind(),
                EntityKind::ClassDecl | EntityKind::StructDecl
            ) {
                return Err("C++ type is not a class".into());
            }
            if let Some(template) = instantiated_class_template(declaration) {
                return Ok(implicit_class(
                    self,
                    name,
                    &ty.get_display_name(),
                    template,
                    declaration,
                    members,
                )
                .map(|mut class| {
                    class.type_key = record_key(ty);
                    class
                }));
            }
            Ok(class(
                self,
                declaration,
                declaration,
                name,
                members,
                direct_member,
                |candidates, qualified, signature| {
                    select_overload(self, candidates, qualified, Some(name), signature)
                },
            ))
        })
    }

    pub(super) fn default_constructor(&self, name: &str) -> Result<(), String> {
        let body = format!("inline void zeo_cpp_probe() {{ (void)new {name}(); }}");
        self.with_entity(name, &body, |_| Ok(())).map_err(|error| {
            format!("C++ class member '{name}::new' is deleted or unavailable: {error}")
        })
    }

    pub(super) fn destructor(&self, name: &str) -> Result<(), String> {
        let body = format!(
            "#include <type_traits>\nstatic_assert(std::is_nothrow_destructible_v<{name}>);\ninline void zeo_cpp_probe({name}* p) {{ delete p; }}"
        );
        self.with_entity(name, &body, |_| Ok(())).map_err(|error| {
            format!("C++ class member '{name}::~' must be public, available and non-throwing for an owned class: {error}")
        })
    }

    pub(super) fn default_call(
        &self,
        class: &str,
        name: &str,
        const_method: bool,
    ) -> Result<(), String> {
        let qualifier = if const_method { "const " } else { "" };
        let body = format!(
            "inline auto zeo_cpp_probe({qualifier}{class}* self) {{ return self->{name}(); }}"
        );
        self.with_entity(name, &body, |_| Ok(()))
    }

    fn unambiguous_methods(
        &self,
        class: &str,
        children: &[Entity<'_>],
        requests: &[MemberRequest],
    ) -> BTreeMap<String, Function> {
        let methods: Vec<_> = requests
            .iter()
            .filter_map(|request| {
                if request.signature.is_some() || !crate::syntax::is_identifier(&request.name) {
                    return None;
                }
                let mut candidates = children
                    .iter()
                    .filter(|child| child.get_name().as_deref() == Some(&request.name));
                let kind = candidates.next()?.get_kind();
                (candidates.next().is_none() && kind == EntityKind::Method)
                    .then_some((request.name.as_str(), kind))
            })
            .collect();
        if methods.len() < 2 {
            return BTreeMap::new();
        }
        let mut body = String::from("namespace zeo_cpp_probe {\n");
        for (index, (method, _)) in methods.iter().enumerate() {
            let _ = writeln!(body, "auto member_{index} = &::{class}::{method};");
        }
        body.push('}');
        // Fall back to individual probes if any address is unavailable so that
        // member selection still reports the precise declaration that failed.
        self.with_entity(class, &body, |namespace| {
            Ok(namespace
                .get_children()
                .into_iter()
                .filter_map(|entity| {
                    let index = entity
                        .get_name()?
                        .strip_prefix("member_")?
                        .parse::<usize>()
                        .ok()?;
                    let &(name, kind) = methods.get(index)?;
                    let qualified = format!("{class}::{name}");
                    referenced_member(entity, &qualified, kind)
                        .ok()
                        .map(|function| (name.to_owned(), function))
                })
                .collect())
        })
        .unwrap_or_default()
    }

    fn reference(&self, name: &str, body: &str, kind: EntityKind) -> Result<ClassMember, String> {
        self.with_entity(name, body, |entity| {
            referenced_member(entity, name, kind).map(ClassMember::Function)
        })
    }

    fn probe_preamble(&self, probe: &Path, include: &str) -> Option<(crate::Scratch, Vec<String>)> {
        if self.header.metadata().ok()?.len() < 256 * 1024 {
            return None;
        }
        // Keep the include at the same depth and location as a normal probe.
        // A new inspection (including after an edit) always starts from source.
        let unit = self
            .index
            .parser(probe)
            .arguments(self.args)
            .unsaved(&[Unsaved::new(probe, include)])
            .parse()
            .ok()?;
        let directory = std::env::temp_dir().join(format!("zeo-cpp-probe-{}", std::process::id()));
        std::fs::create_dir(&directory).ok()?;
        let scratch = crate::Scratch(directory);
        let path = scratch.0.join("prefix.pch");
        let mut args = self.args.to_vec();
        args.extend(["-include-pch".into(), path.to_str()?.to_owned()]);
        unit.save(&path).ok()?;
        Some((scratch, args))
    }

    pub(super) fn with_entity<T>(
        &self,
        name: &str,
        body: &str,
        read: impl FnOnce(Entity<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let file_name = self
            .header
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("C++ header name must be UTF-8")?;
        if file_name.contains('"') {
            return Err("C++ header name contains a quote".into());
        }
        let probe = self.header.with_extension("zeo-cpp-class-probe.cpp");
        let include = format!("#include \"{file_name}\"\n");
        let parse = |args: &[String], prefix: &str| {
            self.index
                .parser(&probe)
                .arguments(args)
                .unsaved(&[Unsaved::new(&probe, format!("{prefix}{body}\n"))])
                .parse()
        };
        let cached = self
            .preamble
            .get_or_init(|| self.probe_preamble(&probe, &include));
        let unit = match cached {
            Some((_, args)) => parse(args, "\n").or_else(|_| parse(self.args, &include)),
            None => parse(self.args, &include),
        }
        .map_err(|error| error.to_string())?;
        if let Some(error) = unit.get_diagnostics().into_iter().find(|diagnostic| {
            matches!(
                diagnostic.get_severity(),
                clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
            )
        }) {
            return Err(format!("unsupported or ambiguous: {}", error.get_text()));
        }
        let entity = unit
            .get_entity()
            .get_children()
            .into_iter()
            .find(|entity| entity.get_name().as_deref() == Some("zeo_cpp_probe"))
            .ok_or_else(|| format!("C++ class member '{name}' probe failed"))?;
        read(entity)
    }
}

fn referenced_member(entity: Entity<'_>, name: &str, kind: EntityKind) -> Result<Function, String> {
    let mut pending = entity.get_children();
    while let Some(child) = pending.pop() {
        if let Some(reference) = child.get_reference()
            && reference.get_kind() == kind
        {
            return function(reference, name);
        }
        pending.extend(child.get_children());
    }
    Err(format!("C++ class member '{name}' could not be resolved"))
}

fn find_call_reference<'tu>(root: Entity<'tu>, kinds: &[EntityKind]) -> Option<Entity<'tu>> {
    let probe_path = root.get_location()?.get_file_location().file?.get_path();
    let mut pending = root.get_children();
    while let Some(child) = pending.pop() {
        if let Some(reference) = child.get_reference()
            && kinds.contains(&reference.get_kind())
            && reference
                .get_location()
                .and_then(|location| location.get_file_location().file)
                .is_some_and(|file| file.get_path() != probe_path)
        {
            return Some(reference);
        }
        pending.extend(child.get_children());
    }
    None
}

#[cfg(test)]
mod cache_tests {
    use super::{Requests, SelectionRequest, inspect_import};
    use crate::metrics::{Outcome, enable, finish, observed_count};

    #[test]
    fn class_probes_share_only_the_current_header() {
        isolate_clang_test!(all_hosts, class_probes_share_only_the_current_header);
        let Ok(clang) = clang::Clang::new() else {
            return;
        };
        let index = clang::Index::new(&clang, false, false);
        let directory = std::env::temp_dir().join(format!("zeo-probe-test-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let scratch = crate::Scratch(directory);
        let header = scratch.0.join("api.hpp");
        let args = ["-x".into(), "c++-header".into(), "-std=c++17".into()];
        for (present, missing) in [("left", "right"), ("right", "left")] {
            std::fs::write(
                &header,
                format!("int {present};\n//{}", "x".repeat(256 * 1024)),
            )
            .unwrap();
            let probe = super::ClassProbe {
                index: &index,
                args: &args,
                header: &header,
                preamble: std::cell::OnceCell::new(),
                signature_types: std::cell::RefCell::default(),
            };
            let check = |name: &str| {
                probe.with_entity(name, &format!("int zeo_cpp_probe = {name};"), |_| Ok(()))
            };
            check(present).unwrap();
            assert!(check(missing).unwrap_err().contains(missing));
            check(present).unwrap();
        }
    }

    #[test]
    fn editor_inspection_reuses_results_and_revalidates_dependencies() {
        // LSP configuration tests clear the process-wide inspection cache.
        isolate_clang_test!(
            all_hosts,
            editor_inspection_reuses_results_and_revalidates_dependencies
        );
        let directory =
            std::env::temp_dir().join(format!("zeo-cpp-memory-cache-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let scratch = crate::Scratch(directory);
        let header = scratch.0.join("api.hpp");
        let included = scratch.0.join("detail.hpp");
        std::fs::write(&header, "#include \"detail.hpp\"\n").unwrap();
        std::fs::write(&included, "int answer(int value) noexcept;\n").unwrap();
        let selections = [SelectionRequest {
            name: "answer".into(),
            alias: None,
            macro_constant: false,
            value_struct: false,
            signature: None,
            members: None,
        }];
        let inspect = || inspect_import(&header, Requests::Explicit(&selections), &[], &[], None);
        enable();
        let first = match inspect() {
            Ok(first) => first,
            Err(error) if error.contains("requires libclang") => {
                finish(Outcome::Failure);
                return;
            }
            Err(error) => panic!("{error}"),
        };
        let second = inspect().unwrap();
        assert_eq!(first.identity, second.identity);
        assert_eq!(observed_count("cpp_import_cache_hits"), 1);
        assert_eq!(observed_count("cpp_import_cache_misses"), 1);
        std::fs::write(&included, "double answer(double value) noexcept;\n").unwrap();
        let third = inspect().unwrap();
        assert_ne!(second.identity, third.identity);
        assert_eq!(observed_count("cpp_import_cache_misses"), 2);
        assert_eq!(std::fs::read_dir(&scratch.0).unwrap().count(), 2);
        finish(Outcome::Success);
    }

    #[test]
    fn editor_inspection_rebuilds_legacy_cached_exception_origins() {
        isolate_clang_test!(editor_inspection_rebuilds_legacy_cached_exception_origins);
        let directory =
            std::env::temp_dir().join(format!("zeo-cpp-exception-cache-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let scratch = crate::Scratch(directory);
        let header = scratch.0.join("api.hpp");
        let cache = scratch.0.join("cache");
        std::fs::create_dir(&cache).unwrap();
        std::fs::write(
            &header,
            "#include <stdexcept>\nstruct Error : std::runtime_error {};\nint answer() noexcept;\n",
        )
        .unwrap();
        let selections = [SelectionRequest {
            name: "answer".into(),
            alias: None,
            macro_constant: false,
            value_struct: false,
            signature: None,
            members: None,
        }];
        let inspect = || {
            inspect_import(
                &header,
                Requests::Explicit(&selections),
                &["Error"],
                &[],
                Some(&cache),
            )
        };
        let first = match inspect() {
            Ok(first) => first,
            Err(error) if error.contains("requires libclang") => return,
            Err(error) => panic!("{error}"),
        };
        assert_eq!(first.exception_origins["Error"].line, 2);
        let file = std::fs::read_dir(&cache)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let mut legacy: super::CachedInspection =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(legacy.schema, 21);
        legacy.schema = 20;
        std::fs::write(&file, serde_json::to_vec(&legacy).unwrap()).unwrap();

        enable();
        let upgraded = inspect().unwrap();
        assert_eq!(upgraded.identity, first.identity);
        assert_eq!(observed_count("cpp_import_cache_misses"), 1);
        legacy = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(legacy.schema, 21);

        let mut payload: super::InspectionPayload = serde_json::from_str(&legacy.payload).unwrap();
        payload.exception_origins.clear();
        legacy.payload = serde_json::to_string(&payload).unwrap();
        legacy.digest = crate::fingerprint::bytes(legacy.payload.as_bytes());
        std::fs::write(&file, serde_json::to_vec(&legacy).unwrap()).unwrap();

        let rebuilt = inspect().unwrap();
        assert_eq!(rebuilt.exception_origins["Error"].line, 2);
        assert_eq!(observed_count("cpp_import_cache_misses"), 2);
        let reused = inspect().unwrap();
        assert_eq!(reused.identity, rebuilt.identity);
        assert_eq!(observed_count("cpp_import_cache_hits"), 1);
        finish(Outcome::Success);
    }
}
