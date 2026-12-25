use crate::{check, comptime, config, diagnostics, packages, project, wit_bindings};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

mod graph;
pub(super) mod query;

pub(crate) fn run(
    command: &str,
    args: &[OsString],
    format: diagnostics::Format,
) -> Result<(), diagnostics::Failure> {
    if let Some(inspection) = run_checked(command, args, format, None)? {
        inspection.write(std::io::stdout().lock())?;
    }
    Ok(())
}

fn run_checked<'a>(
    command: &str,
    args: &[OsString],
    format: diagnostics::Format,
    query: Option<&'a query::Request<'a>>,
) -> Result<Option<graph::Inspection<'a>>, diagnostics::Failure> {
    let mut source = None;
    let mut target = None;
    let mut locked = false;
    let mut deny_warnings = false;
    let mut emit_graph = false;
    let mut single_threaded = false;
    let mut package_cache = None;
    let mut platform = None;
    let mut explicit_pointer_bits = false;
    let mut explicit_atomics = false;
    let mut settings = comptime::config::Settings::default();
    let mut index = 0;
    while index < args.len() {
        if let Some(flag @ ("--native-target" | "--target-pointer-bits" | "--target-atomics")) =
            args[index].to_str()
            && index + 1 < args.len()
        {
            settings.option(flag, &args[index + 1])?;
            explicit_pointer_bits |= flag == "--target-pointer-bits";
            explicit_atomics |= flag == "--target-atomics";
            index += 1;
        } else if args[index] == "--platform" && index + 1 < args.len() {
            index += 1;
            platform = Some(config::Platform::parse(
                args[index].to_str().ok_or("platform must be UTF-8")?,
            )?);
        } else if args[index] == "--target" && index + 1 < args.len() {
            index += 1;
            target = Some(
                args[index]
                    .to_str()
                    .ok_or("target name must be UTF-8")?
                    .to_owned(),
            );
        } else if args[index] == "--package-cache" && index + 1 < args.len() {
            index += 1;
            package_cache = Some(PathBuf::from(&args[index]));
        } else if args[index] == "--locked" {
            locked = true;
        } else if args[index] == "--single-threaded" {
            single_threaded = true;
        } else if args[index] == "--deny-warnings" && command == "lint" {
            deny_warnings = true;
        } else if args[index] == "--emit-graph=json" && command == "check" {
            emit_graph = true;
        } else if args[index] == "--diagnostic-format=json"
            || args[index] == "--diagnostic-format=human"
            || args[index] == "--diagnostic-format=compact"
        {
        } else if source.is_none() && !args[index].to_string_lossy().starts_with('-') {
            source = Some(PathBuf::from(&args[index]));
        } else {
            return Err(format!(
                "unknown or incomplete option: {}",
                args[index].to_string_lossy()
            )
            .into());
        }
        index += 1;
    }
    if single_threaded {
        if explicit_atomics && settings.atomic32 {
            return Err("--single-threaded cannot be combined with --target-atomics 32".into());
        }
        settings.single_threaded = true;
        settings.atomic32 = false;
    }
    let source = source.unwrap_or_else(|| PathBuf::from("package.toml"));
    let package_cache = package_cache.unwrap_or_else(|| {
        source
            .parent()
            .unwrap_or(Path::new("."))
            .join(".zeo-packages")
    });
    let source = source.as_path();
    let mut warnings = diagnostics::Failure::default();
    let mut seen = BTreeSet::new();
    let mut inspection = (emit_graph || query.is_some())
        .then(|| graph::Inspection::new(source, query))
        .transpose()?;
    if source
        .extension()
        .is_some_and(|extension| extension == "toml")
    {
        let manifest = config::Manifest::load(source)?;
        if !manifest.build_steps.is_empty() {
            return Err("source-only checking of host build steps is not supported yet".into());
        }
        let mut graph = packages::Graph::load(source, &package_cache, false, locked)?;
        let targets: Vec<_> = if let Some(name) = target.as_deref() {
            vec![(name, manifest.target(Some(name))?)]
        } else {
            manifest
                .targets
                .iter()
                .map(|(name, target)| (name.as_str(), target))
                .collect()
        };
        if targets.is_empty() {
            return Err("manifest has no targets to check; pass a source module instead".into());
        }
        for (name, selected) in targets {
            if platform.is_some_and(|platform| platform != selected.effective_platform()) {
                return Err("--platform conflicts with the selected manifest target".into());
            }
            let mut selected_settings = settings.clone();
            selected_settings.select_target(selected, explicit_pointer_bits, explicit_atomics)?;
            let preparation = wit_bindings::prepare(&mut graph, selected)?;
            selected_settings.wit_identity = preparation.as_ref().map(|p| p.identity.clone());
            let mut project = project::Project::load_input(
                project::Input::Target(&graph, &selected.root_module),
                selected_settings,
                None,
                None,
            )?;
            project.kind = selected.kind;
            if inspection.is_some() {
                graph::observe(&mut project);
            }
            if !selected.is_integration_test(name) || !has_named_tests_without_main(&project) {
                let program = check::check(&project)?;
                if let Some(preparation) = &preparation {
                    preparation.export_adapters(&program, &project)?;
                }
            }
            let mut tests = None;
            if !selected.effective_platform().is_freestanding_wasm() {
                let mut test_project = project::Project::load_input(
                    project::Input::TestModule(&graph, &selected.root_module),
                    project.settings.clone(),
                    None,
                    None,
                )?;
                test_project.kind = selected.kind;
                if inspection.is_some() {
                    graph::observe(&mut test_project);
                }
                if check_named_tests(&test_project)? {
                    tests = Some(test_project);
                }
            }
            if let Some(inspection) = &mut inspection {
                inspection.add(Some(name), tests.as_ref().unwrap_or(&project))?;
            }
            if command == "lint" {
                collect_warnings(&project, &mut seen, &mut warnings);
            }
        }
    } else {
        if locked || target.is_some() {
            return Err("--locked and --target require a TOML manifest".into());
        }
        let selected_platform = platform.unwrap_or_default();
        if selected_platform == config::Platform::Wasm32Wasip3 {
            return Err("WASI components require a manifest target with a pinned WIT world".into());
        }
        settings.apply_platform(selected_platform, explicit_pointer_bits, explicit_atomics)?;
        let mut project =
            project::Project::load_input(project::Input::Source(source), settings, None, None)?;
        if inspection.is_some() {
            graph::observe(&mut project);
        }
        if !has_named_tests_without_main(&project) {
            check::check(&project)?;
        }
        check_named_tests(&project)?;
        if let Some(inspection) = &mut inspection {
            inspection.add(None, &project)?;
        }
        if command == "lint" {
            collect_warnings(&project, &mut seen, &mut warnings);
        }
    }
    if !warnings.diagnostics.is_empty() {
        if deny_warnings {
            return Err(warnings);
        }
        format.write_stderr(&warnings);
    }
    Ok(inspection)
}

fn has_named_tests_without_main(project: &project::Project) -> bool {
    let mut sources = project
        .sources
        .iter()
        .filter(|source| source.module == project.entry);
    let has_tests = sources.clone().any(|source| !source.unit.tests.is_empty());
    let has_main = sources.any(|source| {
        source
            .unit
            .functions
            .iter()
            .any(|function| function.name.text == "main")
    });
    has_tests && !has_main
}

fn check_named_tests(project: &project::Project) -> Result<bool, diagnostics::Failure> {
    if project.settings.platform.is_freestanding_wasm() {
        return Ok(false);
    }
    let mut selected = project.clone();
    if selected.attach_all_tests() == 0 {
        return Ok(false);
    }
    check::analyze_module(&selected, None).map(|_| true)
}

fn collect_warnings(
    project: &project::Project,
    seen: &mut BTreeSet<PathBuf>,
    warnings: &mut diagnostics::Failure,
) {
    for source in &project.sources {
        if !seen.insert(source.path.clone()) {
            continue;
        }
        let mut base = 0;
        for line in source.text.split_inclusive('\n') {
            let content = line.trim_end_matches(['\r', '\n']);
            let trimmed = content.trim_end_matches([' ', '\t']);
            if trimmed.len() != content.len() {
                warnings.diagnostics.push(diagnostics::Report::warning(
                    &source.path,
                    &source.text,
                    base + trimmed.len(),
                    base + content.len(),
                    "W0001",
                    "trailing whitespace",
                ));
            }
            let indent = content
                .bytes()
                .take_while(|byte| *byte == b' ' || *byte == b'\t')
                .count();
            if let Some(tab) = content[..indent].find('\t') {
                warnings.diagnostics.push(diagnostics::Report::warning(
                    &source.path,
                    &source.text,
                    base + tab,
                    base + tab + 1,
                    "W0002",
                    "tab in indentation; use spaces",
                ));
            }
            base += line.len();
        }
    }
}
