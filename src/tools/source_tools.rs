use crate::{check, config, diagnostics, packages, project, wit_bindings};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub(crate) fn run(
    command: &str,
    args: &[OsString],
    json: bool,
) -> Result<(), diagnostics::Failure> {
    let mut source = None;
    let mut target = None;
    let mut locked = false;
    let mut deny_warnings = false;
    let mut single_threaded = false;
    let mut package_cache = None;
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--target" && index + 1 < args.len() {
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
        } else if args[index] == "--diagnostic-format=json"
            || args[index] == "--diagnostic-format=human"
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
            vec![manifest.target(Some(name))?]
        } else {
            manifest.targets.values().collect()
        };
        if targets.is_empty() {
            return Err("manifest has no targets to check; pass a source module instead".into());
        }
        for selected in targets {
            let preparation = wit_bindings::prepare(&mut graph, selected)?;
            let mut project = project::Project::target(&graph, &selected.root_module)?;
            project.kind = selected.kind;
            project.settings.select_target(selected, false, false)?;
            if single_threaded {
                project.settings.single_threaded = true;
                project.settings.atomic32 = false;
            }
            project.settings.wit_identity = preparation.as_ref().map(|p| p.identity.clone());
            if !has_named_tests_without_main(&project) {
                let program = check::check(&project)?;
                if let Some(preparation) = &preparation {
                    preparation.export_adapters(&program, &project)?;
                }
            }
            let mut test_project = project::Project::test_target(&graph, &selected.root_module)?;
            test_project.kind = selected.kind;
            test_project
                .settings
                .select_target(selected, false, false)?;
            if single_threaded {
                test_project.settings.single_threaded = true;
                test_project.settings.atomic32 = false;
            }
            test_project
                .settings
                .wit_identity
                .clone_from(&project.settings.wit_identity);
            check_named_tests(&test_project)?;
            if command == "lint" {
                collect_warnings(&project, &mut seen, &mut warnings);
            }
        }
    } else {
        if locked || target.is_some() {
            return Err("--locked and --target require a TOML manifest".into());
        }
        let mut project = project::Project::load(source)?;
        if single_threaded {
            project.settings.single_threaded = true;
            project.settings.atomic32 = false;
        }
        if !has_named_tests_without_main(&project) {
            check::check(&project)?;
        }
        check_named_tests(&project)?;
        if command == "lint" {
            collect_warnings(&project, &mut seen, &mut warnings);
        }
    }
    if !warnings.diagnostics.is_empty() {
        if deny_warnings {
            return Err(warnings);
        }
        if json {
            eprintln!("{}", serde_json::to_string(&warnings).expect("lint JSON"));
        } else {
            eprintln!("{}", warnings.render());
        }
    }
    Ok(())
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

fn check_named_tests(project: &project::Project) -> Result<(), diagnostics::Failure> {
    let names: Vec<_> = project
        .sources
        .iter()
        .filter(|source| {
            source
                .module
                .split_once(':')
                .map_or("", |(package, _)| package)
                == project
                    .entry
                    .split_once(':')
                    .map_or("", |(package, _)| package)
        })
        .flat_map(|source| {
            let filename = source
                .path
                .file_name()
                .unwrap_or(source.path.as_os_str())
                .to_string_lossy();
            source
                .unit
                .tests
                .iter()
                .map(move |test| format!("{filename}::{}", test.name))
        })
        .collect();
    for name in names {
        let mut selected = project.clone();
        selected.select_test(&name)?;
        selected.kind = config::ArtifactKind::Executable;
        check::check(&selected)?;
    }
    Ok(())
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
