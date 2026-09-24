use crate::{config, diagnostics, project, syntax};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

struct TestCase {
    target: String,
    module: Option<String>,
    label: String,
    test_name: Option<String>,
    location: PathBuf,
    line: usize,
    column: usize,
}

pub(crate) fn run(args: &[OsString]) -> Result<(), diagnostics::Failure> {
    let mut manifest = None;
    let mut target = None;
    let mut filter = None;
    let mut list = false;
    let mut profile = "debug".to_owned();
    let mut locked = false;
    let mut package_cache = None;
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--target" && index + 1 < args.len() {
            index += 1;
            target = Some(
                args[index]
                    .to_str()
                    .ok_or("test target must be UTF-8")?
                    .to_owned(),
            );
        } else if args[index] == "--filter" && index + 1 < args.len() {
            index += 1;
            filter = Some(
                args[index]
                    .to_str()
                    .ok_or("test filter must be UTF-8")?
                    .to_owned(),
            );
        } else if args[index] == "--list" {
            list = true;
        } else if args[index] == "--profile" && index + 1 < args.len() {
            index += 1;
            profile = args[index]
                .to_str()
                .ok_or("profile must be UTF-8")?
                .to_owned();
        } else if args[index] == "--package-cache" && index + 1 < args.len() {
            index += 1;
            package_cache = Some(PathBuf::from(&args[index]));
        } else if args[index] == "--locked" {
            locked = true;
        } else if manifest.is_none() && !args[index].to_string_lossy().starts_with('-') {
            manifest = Some(PathBuf::from(&args[index]));
        } else {
            return Err(format!(
                "unknown option or extra path: {}",
                args[index].to_string_lossy()
            )
            .into());
        }
        index += 1;
    }
    let manifest = manifest.unwrap_or_else(|| PathBuf::from("package.toml"));
    let manifest = if manifest.is_absolute() {
        manifest
    } else {
        std::env::current_dir()
            .map_err(|error| error.to_string())?
            .join(manifest)
    };
    let package = config::Manifest::load(&manifest)?;
    let _ = package.profile(&profile)?;
    let directory = manifest.parent().unwrap();
    let mut tests = Vec::new();
    for (name, selected) in &package.targets {
        if !name.starts_with("test_") {
            continue;
        }
        if selected.kind != config::ArtifactKind::Executable {
            return Err(format!("test target '{name}' must be executable").into());
        }
        if target.as_ref().is_none_or(|wanted| wanted == name) {
            tests.extend(discover(
                directory,
                &package.package.source_root,
                &selected.root_module,
                name,
            )?);
        }
    }
    if target
        .as_ref()
        .is_none_or(|wanted| package.targets.contains_key(wanted) && !wanted.starts_with("test_"))
    {
        let excluded: Vec<_> = package
            .targets
            .iter()
            .filter(|(name, _)| name.starts_with("test_"))
            .map(|(_, selected)| selected.root_module.replace('.', "/"))
            .collect();
        tests.extend(discover_units(
            &directory.join(&package.package.source_root),
            &package.package.name,
            &excluded,
        )?);
    }
    if tests.is_empty() {
        return Err(if let Some(target) = target {
            format!("no executable test target named '{target}'; expected a target named test_*")
        } else {
            "no tests found; add a named test to an implementation file or an executable test_* target".into()
        }
        .into());
    }
    if let Some(filter) = &filter {
        tests.retain(|case| case.label.contains(filter));
        if tests.is_empty() {
            return Err(format!("no tests matched filter '{filter}'").into());
        }
    }
    if list {
        for case in &tests {
            println!(
                "{} ({}:{}:{})",
                case.label,
                case.location.display(),
                case.line,
                case.column
            );
        }
        return Ok(());
    }
    let output_directory = directory.join("build/tests");
    std::fs::create_dir_all(&output_directory)
        .map_err(|error| format!("{}: {error}", output_directory.display()))?;
    let compiler = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut passed = 0;
    let mut failed = 0;
    for case in tests {
        let extension = if cfg!(windows) { ".exe" } else { "" };
        let executable =
            output_directory.join(format!("{}{}", project::symbol(&case.label), extension));
        let mut build = Command::new(&compiler);
        build.arg("build").arg(&manifest).arg("-o").arg(&executable);
        if let Some(module) = &case.module {
            build.arg("--test-module").arg(module);
        } else {
            build.arg("--target").arg(&case.target);
        }
        build.arg("--profile").arg(&profile);
        if let Some(name) = &case.test_name {
            build.arg("--test-name").arg(name);
        }
        if locked {
            build.arg("--locked");
        }
        if let Some(cache) = &package_cache {
            build.arg("--package-cache").arg(cache);
        }
        let result = build
            .output()
            .map_err(|error| format!("launch test build: {error}"))?;
        if !result.status.success() {
            failed += 1;
            println!(
                "FAIL {} ({}:{}:{}; build failed)",
                case.label,
                case.location.display(),
                case.line,
                case.column
            );
            eprint!(
                "{}{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            continue;
        }
        let result = Command::new(&executable)
            .output()
            .map_err(|error| format!("launch test '{}': {error}", case.label))?;
        if result.status.success() {
            passed += 1;
            println!("PASS {}", case.label);
        } else {
            failed += 1;
            println!(
                "FAIL {} ({}:{}:{}; exit {})",
                case.label,
                case.location.display(),
                case.line,
                case.column,
                result
                    .status
                    .code()
                    .map_or_else(|| "signal".into(), |code| code.to_string())
            );
            eprint!(
                "{}{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
        }
    }
    println!("{passed} passed; {failed} failed");
    if failed == 0 {
        Ok(())
    } else {
        Err(format!("{failed} test(s) failed").into())
    }
}

fn discover(
    directory: &Path,
    source_root: &Path,
    module: &str,
    target: &str,
) -> Result<Vec<TestCase>, diagnostics::Failure> {
    let module_path = directory.join(source_root).join(module.replace('.', "/"));
    let mut paths: Vec<_> = std::fs::read_dir(&module_path)
        .map_err(|error| format!("{}: {error}", module_path.display()))?
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|error| format!("{}: {error}", module_path.display()))?
        .into_iter()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "zeo"))
        .collect();
    paths.sort();
    let mut names = BTreeMap::new();
    let mut cases = Vec::new();
    let mut has_main = false;
    for path in paths {
        let source = std::fs::read_to_string(&path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let (unit, errors) = syntax::parse_recover(&source);
        if let Some(error) = errors.into_iter().next() {
            return Err(diagnostics::Failure::source(error, &path, &source));
        }
        has_main |= unit
            .functions
            .iter()
            .any(|function| function.name.text == "main");
        for test in unit.tests {
            if let Some(previous) = names.insert(test.name.clone(), path.clone()) {
                return Err(format!(
                    "duplicate named test '{}' in {} and {}",
                    test.name,
                    previous.display(),
                    path.display()
                )
                .into());
            }
            let position =
                diagnostics::Label::new(&path, &source, test.offset, None, String::new());
            cases.push(TestCase {
                target: target.into(),
                module: None,
                label: format!("{target}::{}", test.name),
                test_name: Some(test.name),
                location: path.clone(),
                line: position.line,
                column: position.column,
            });
        }
    }
    if cases.is_empty() || has_main {
        let location = source_location(directory, source_root, module);
        let (line, column) = entry_position(&location);
        cases.insert(
            0,
            TestCase {
                target: target.into(),
                module: None,
                label: target.into(),
                test_name: None,
                location,
                line,
                column,
            },
        );
    }
    Ok(cases)
}

fn discover_units(
    source_root: &Path,
    package: &str,
    excluded: &[String],
) -> Result<Vec<TestCase>, diagnostics::Failure> {
    let mut pending = vec![source_root.to_path_buf()];
    let mut cases = Vec::new();
    let mut names = BTreeMap::new();
    while let Some(directory) = pending.pop() {
        let relative = directory.strip_prefix(source_root).unwrap();
        let module = relative.to_string_lossy().replace('\\', "/");
        if excluded
            .iter()
            .any(|root| module == *root || module.starts_with(&format!("{root}/")))
        {
            continue;
        }
        if directory != source_root && directory.join("package.toml").is_file() {
            continue;
        }
        let mut entries = std::fs::read_dir(&directory)
            .map_err(|error| format!("{}: {error}", directory.display()))?
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(|error| format!("{}: {error}", directory.display()))?;
        entries.sort_by_key(|entry| entry.path());
        let filenames: std::collections::BTreeSet<_> =
            entries.iter().map(|entry| entry.file_name()).collect();
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if !name.starts_with('.') && name != "build" && name != "target" {
                    pending.push(path);
                }
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "zeo") {
                continue;
            }
            let stem = path.file_stem().unwrap().to_string_lossy();
            if let Some(pair) = stem.strip_suffix("_test") {
                let expected = format!("{pair}.zeo");
                if pair.ends_with("_test") || !filenames.contains(std::ffi::OsStr::new(&expected)) {
                    return Err(format!(
                        "{}: unit-test sidecar needs paired implementation file {} in the same directory",
                        path.display(),
                        directory.join(expected).display()
                    )
                    .into());
                }
            }
            let source = std::fs::read_to_string(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let (unit, errors) = syntax::parse_recover(&source);
            if let Some(error) = errors.into_iter().next() {
                return Err(diagnostics::Failure::source(error, &path, &source));
            }
            let filename = path.file_name().unwrap().to_string_lossy();
            let module_name = module.replace('/', ".");
            for test in unit.tests {
                let label = if module.is_empty() {
                    format!("{package}::{stem}::{}", test.name)
                } else {
                    format!("{}::{stem}::{}", module.replace('/', "::"), test.name)
                };
                if let Some(previous) = names.insert(label.clone(), path.clone()) {
                    return Err(format!(
                        "duplicate named test '{}' in {} and {}",
                        test.name,
                        previous.display(),
                        path.display()
                    )
                    .into());
                }
                let position =
                    diagnostics::Label::new(&path, &source, test.offset, None, String::new());
                cases.push(TestCase {
                    target: String::new(),
                    module: Some(module_name.clone()),
                    label,
                    test_name: Some(format!("{filename}::{}", test.name)),
                    location: path.clone(),
                    line: position.line,
                    column: position.column,
                });
            }
        }
    }
    cases.sort_by(|left, right| left.label.cmp(&right.label));
    Ok(cases)
}

fn source_location(directory: &Path, source_root: &Path, module: &str) -> PathBuf {
    let path = directory.join(source_root).join(module.replace('.', "/"));
    let main = path.join("main.zeo");
    if main.exists() {
        return main;
    }
    std::fs::read_dir(&path)
        .ok()
        .and_then(|entries| {
            let mut files: Vec<_> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|extension| extension == "zeo"))
                .collect();
            files.sort();
            files.into_iter().next()
        })
        .unwrap_or(path)
}

fn entry_position(path: &Path) -> (usize, usize) {
    let Ok(source) = std::fs::read_to_string(path) else {
        return (1, 1);
    };
    let (unit, _) = syntax::parse_recover(&source);
    let Some(entry) = unit
        .functions
        .iter()
        .find(|function| function.name.text == "main")
    else {
        return (1, 1);
    };
    let label = diagnostics::Label::new(path, &source, entry.name.offset, None, String::new());
    (label.line, label.column)
}
