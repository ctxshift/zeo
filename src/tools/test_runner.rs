use crate::{config, diagnostics, project, run_command, syntax};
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
    let mut grants = run_command::Grants::default();
    let mut has_grants = false;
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
            args[index]
                .to_str()
                .ok_or("profile must be UTF-8")?
                .clone_into(&mut profile);
        } else if args[index] == "--package-cache" && index + 1 < args.len() {
            index += 1;
            package_cache = Some(PathBuf::from(&args[index]));
        } else if args[index] == "--locked" {
            locked = true;
        } else if args[index] == "--allow-dir" && index + 1 < args.len() {
            index += 1;
            grants.directory(&args[index])?;
            has_grants = true;
        } else if args[index] == "--allow-env" && index + 1 < args.len() {
            index += 1;
            grants.environment(&args[index])?;
            has_grants = true;
        } else if args[index] == "--allow-net" && index + 1 < args.len() {
            index += 1;
            if args[index] != "all" {
                return Err("the pinned Wasmtime CLI supports only --allow-net all".into());
            }
            grants.network = true;
            has_grants = true;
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
    let explicit_manifest = manifest.is_some();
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
    let directory = manifest.parent().unwrap_or(Path::new("."));
    let mut tests = Vec::new();
    for (name, selected) in &package.targets {
        if !selected.is_integration_test(name) {
            continue;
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
    if target.as_ref().is_none_or(|wanted| {
        package
            .targets
            .get(wanted)
            .is_some_and(|selected| !selected.is_integration_test(wanted))
    }) {
        let excluded: Vec<_> = package
            .targets
            .iter()
            .filter(|(name, selected)| selected.is_integration_test(name))
            .map(|(_, selected)| selected.root_module.replace('.', "/"))
            .collect();
        let ordinary: Vec<_> = package
            .targets
            .iter()
            .filter(|(name, selected)| !selected.is_integration_test(name))
            .collect();
        let unit_target = target.as_deref().or_else(|| {
            if ordinary.len() == 1 {
                Some(ordinary[0].0.as_str())
            } else {
                None
            }
        });
        if unit_target.is_none()
            && ordinary
                .iter()
                .any(|(_, selected)| selected.kind == config::ArtifactKind::Component)
        {
            return Err(
                "select a manifest target with --target NAME to run WASI unit tests".into(),
            );
        }
        let mut units = discover_units(
            &directory.join(&package.package.source_root),
            &package.package.name,
            &excluded,
        )?;
        if let Some(name) = unit_target
            .filter(|name| package.targets[*name].kind == config::ArtifactKind::Component)
        {
            for case in &mut units {
                name.clone_into(&mut case.target);
            }
        }
        tests.extend(units);
    }
    if tests.is_empty() {
        let sibling = directory.join("tests/package.toml");
        if !explicit_manifest && target.is_none() && sibling.is_file() {
            let mut nested = Vec::with_capacity(args.len() + 1);
            nested.push(sibling.into_os_string());
            nested.extend_from_slice(args);
            return run(&nested);
        }
        return Err(if let Some(target) = target {
            format!("no test target named '{target}'; declare integration-test = true or use a test_* target")
        } else {
            "no tests found; add a named test to an implementation file or declare an integration test target".into()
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
    if has_grants
        && tests.iter().any(|case| {
            package
                .targets
                .get(&case.target)
                .is_none_or(|target| target.kind != config::ArtifactKind::Component)
        })
    {
        return Err("--allow-dir, --allow-env, and --allow-net require WASI component tests; select a component target with --target NAME".into());
    }
    for case in &tests {
        if let Some(target) = package.targets.get(&case.target)
            && target.kind == config::ArtifactKind::Component
            && target
                .world
                .as_deref()
                .and_then(config::command_world_version)
                .is_none()
        {
            return Err(format!(
                "test '{}' requires a runnable wasi:cli/command@0.3.0 or @0.3.1 world",
                case.label
            )
            .into());
        }
    }
    let output_directory = directory.join("build/tests");
    std::fs::create_dir_all(&output_directory)
        .map_err(|error| format!("{}: {error}", output_directory.display()))?;
    let compiler = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut passed = 0;
    let mut failed = 0;
    for case in tests {
        let component = package
            .targets
            .get(&case.target)
            .is_some_and(|target| target.kind == config::ArtifactKind::Component);
        let extension = if component {
            ".wasm"
        } else if cfg!(windows) {
            ".exe"
        } else {
            ""
        };
        let executable =
            output_directory.join(format!("{}{}", project::symbol(&case.label), extension));
        let mut build = Command::new(&compiler);
        build.arg("build").arg(&manifest).arg("-o").arg(&executable);
        if let Some(module) = &case.module {
            build.arg("--test-module").arg(module);
            if !case.target.is_empty() {
                build.arg("--target").arg(&case.target);
            }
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
            report_failure(&case, "compilation failed", &result);
            continue;
        }
        let mut command = if component {
            run_command::component_command(&executable, &grants)?
        } else {
            Command::new(&executable)
        };
        let result = command
            .output()
            .map_err(|error| format!("launch test '{}': {error}", case.label))?;
        if result.status.success() {
            passed += 1;
            println!("PASS {}", case.label);
        } else {
            failed += 1;
            let stderr = String::from_utf8_lossy(&result.stderr);
            let reason = if stderr.contains("Zeo test assertion failed at ") {
                "assertion failed".to_owned()
            } else if stderr.contains("Zeo test failure at ")
                || stderr.contains("Zeo test error code: ")
            {
                "propagated Result error".to_owned()
            } else {
                format!(
                    "{} {}",
                    if case.test_name.is_some() {
                        "runtime trap; exit"
                    } else {
                        "runtime exited"
                    },
                    result
                        .status
                        .code()
                        .map_or_else(|| "without an exit code".into(), |code| code.to_string())
                )
            };
            report_failure(&case, &reason, &result);
        }
    }
    println!("{passed} passed; {failed} failed");
    if failed == 0 {
        Ok(())
    } else {
        Err(format!("{failed} test(s) failed").into())
    }
}

fn report_failure(case: &TestCase, reason: &str, output: &std::process::Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let site = stderr
        .lines()
        .find_map(|line| {
            line.strip_prefix("Zeo test assertion failed at ")
                .or_else(|| line.strip_prefix("Zeo test failure at "))
        })
        .and_then(parse_site)
        .unwrap_or_else(|| (case.location.clone(), case.line, case.column));
    println!("FAIL {}: {reason}", case.label);
    println!("  --> {}:{}:{}", site.0.display(), site.1, site.2);
    if let Ok(source) = std::fs::read_to_string(&site.0)
        && let Some(line) = source.lines().nth(site.1.saturating_sub(1))
    {
        println!("  | {line}");
        println!("  | {}^", " ".repeat(site.2.saturating_sub(1)));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    for (name, content) in [("stdout", stdout.as_ref()), ("stderr", stderr.as_ref())] {
        if !content.is_empty() {
            println!("  {name}:");
            for line in content.lines() {
                println!("    {line}");
            }
        }
    }
}

fn parse_site(text: &str) -> Option<(PathBuf, usize, usize)> {
    let (path_and_line, column) = text.rsplit_once(':')?;
    let (path, line) = path_and_line.rsplit_once(':')?;
    Some((
        PathBuf::from(path),
        line.parse().ok()?,
        column.parse().ok()?,
    ))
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
        let relative = directory.strip_prefix(source_root).unwrap_or(&directory);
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
        entries.sort_by_key(std::fs::DirEntry::path);
        let filenames: std::collections::BTreeSet<_> =
            entries.iter().map(std::fs::DirEntry::file_name).collect();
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
            let stem = path
                .file_stem()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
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
            let filename = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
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
