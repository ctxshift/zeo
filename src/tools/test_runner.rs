use crate::process_output::diagnostic_tail;
use crate::{cache, config, diagnostics, project, run_command, syntax, tools::cli};
use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const EXCERPT_COLUMNS: usize = 240;

struct ReportSource {
    canonical: Option<PathBuf>,
    text: String,
    lines: Vec<usize>,
}

impl ReportSource {
    fn new(path: &Path, text: String) -> std::sync::Arc<Self> {
        let lines = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(offset, _)| offset + 1))
            .collect();
        std::sync::Arc::new(Self {
            canonical: path.canonicalize().ok(),
            text,
            lines,
        })
    }

    fn excerpt(&self, line: usize) -> Option<String> {
        let start = *self.lines.get(line.checked_sub(1)?)?;
        Some(
            self.text[start..]
                .chars()
                .take(EXCERPT_COLUMNS)
                .take_while(|ch| !matches!(ch, '\r' | '\n'))
                .collect(),
        )
    }
}

struct TestCase {
    target: String,
    module: Option<String>,
    label: String,
    test_name: Option<String>,
    location: PathBuf,
    source: std::sync::Arc<ReportSource>,
    line: usize,
    column: usize,
}

struct TestBatch {
    target: String,
    module: Option<String>,
    indices: Vec<usize>,
}

struct RunSpec {
    orig_idx: usize,
    executable: PathBuf,
    component: bool,
    harness_index: Option<usize>,
}

enum TestOutcome {
    Passed,
    Failed {
        reason: String,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
}

struct BuildContext<'a> {
    compiler: &'a Path,
    manifest: &'a Path,
    output_directory: &'a Path,
    profile: &'a str,
    locked: bool,
    package_cache: Option<&'a Path>,
    native_cache: OnceCell<Result<cache::Cache, String>>,
}

impl BuildContext<'_> {
    fn args(&self, executable: &Path, target: &str, module: Option<&str>) -> Vec<OsString> {
        let mut args = vec![
            "build".into(),
            self.manifest.into(),
            "-o".into(),
            executable.into(),
            "--profile".into(),
            self.profile.into(),
        ];
        if let Some(module) = module {
            args.extend(["--test-module".into(), module.into()]);
        }
        if !target.is_empty() {
            args.extend(["--target".into(), target.into()]);
        }
        if self.locked {
            args.push("--locked".into());
        }
        if let Some(cache) = self.package_cache {
            args.extend(["--package-cache".into(), cache.into()]);
        }
        args
    }

    fn build_native_unit(
        &self,
        args: &[OsString],
        selection: Option<&[&str]>,
    ) -> Result<(), diagnostics::Failure> {
        let cache = self
            .native_cache
            .get_or_init(|| {
                cache::Cache::open(
                    &self.output_directory.join(".zeo-cache"),
                    cache::ExplainMode::Off,
                )
            })
            .as_ref()
            .map_err(String::as_str)?;
        cli::build_test(args, cache, selection)
    }
}

fn artifact_extension(component: bool) -> &'static str {
    if component {
        ".wasm"
    } else if cfg!(windows) {
        ".exe"
    } else {
        ""
    }
}

// Drain both pipes while the child runs. Keep the end, where traps and assertion sites appear.
fn bounded_output(command: &mut Command) -> io::Result<Output> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| diagnostic_tail(stdout));
        let stderr = diagnostic_tail(stderr);
        let stdout = reader
            .join()
            .map_err(|_| io::Error::other("test output reader panicked"));
        let status = child.wait()?;
        Ok(Output {
            status,
            stdout: stdout??,
            stderr: stderr?,
        })
    })
}

fn build_single(
    ctx: &BuildContext<'_>,
    case: &TestCase,
    orig_idx: usize,
    component: bool,
    queue: &mut Vec<RunSpec>,
    outcomes: &mut [Option<TestOutcome>],
) -> Result<(), diagnostics::Failure> {
    let executable = ctx.output_directory.join(format!(
        "{}{}",
        project::symbol(&case.label),
        artifact_extension(component)
    ));
    let mut args = ctx.args(&executable, &case.target, case.module.as_deref());
    if let Some(name) = &case.test_name {
        args.extend(["--test-name".into(), name.into()]);
    }
    let failure = if !component && case.test_name.is_some() {
        ctx.build_native_unit(&args, None).err().map(|error| {
            let stderr =
                diagnostic_tail(error.render().as_bytes()).expect("diagnostic bytes are readable");
            (Vec::new(), stderr)
        })
    } else {
        let output = bounded_output(Command::new(ctx.compiler).args(args))
            .map_err(|error| format!("launch test build: {error}"))?;
        (!output.status.success()).then_some((output.stdout, output.stderr))
    };
    if let Some((stdout, stderr)) = failure {
        outcomes[orig_idx] = Some(TestOutcome::Failed {
            reason: "compilation failed".to_owned(),
            stdout,
            stderr,
        });
    } else {
        queue.push(RunSpec {
            orig_idx,
            executable,
            component,
            harness_index: None,
        });
    }
    Ok(())
}

fn build_harness(
    ctx: &BuildContext<'_>,
    batch: &TestBatch,
    names: &[&str],
    selection: Option<&[&str]>,
) -> Option<PathBuf> {
    let mut key = format!(
        "harness\0{}\0{}",
        batch.target,
        batch.module.as_deref().unwrap_or("")
    );
    for name in names {
        key.push('\0');
        key.push_str(name);
    }
    let executable = ctx.output_directory.join(format!(
        "{}{}",
        project::symbol(&key),
        artifact_extension(false)
    ));
    if selection.is_some() && !executable.is_file() {
        return None;
    }
    let mut args = ctx.args(&executable, &batch.target, batch.module.as_deref());
    args.push("--test-harness".into());
    for name in names {
        args.extend(["--test-name".into(), (*name).into()]);
    }
    ctx.build_native_unit(&args, selection)
        .is_ok()
        .then_some(executable)
}

fn classify_failure(case: &TestCase, result: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&result.stderr);
    if stderr.contains("Zeo test assertion failed at ") {
        "assertion failed".to_owned()
    } else if stderr.contains("Zeo test failure at ") || stderr.contains("Zeo test error code: ") {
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
    }
}

pub(crate) fn run(args: &[OsString]) -> Result<(), diagnostics::Failure> {
    let mut manifest = None;
    let mut target = None;
    let mut filter = None;
    let mut list = false;
    let mut jobs: Option<usize> = None;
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
        } else if (args[index] == "--jobs" || args[index] == "-j") && index + 1 < args.len() {
            index += 1;
            let raw = args[index]
                .to_str()
                .ok_or("--jobs expects a positive integer")?;
            let parsed = raw
                .parse::<usize>()
                .ok()
                .filter(|&value| value > 0)
                .ok_or("--jobs expects a positive integer")?;
            jobs = Some(parsed);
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
        let source_root = directory.join(&package.package.source_root);
        let mut units = discover_units(
            &source_root,
            &package.package.name,
            &excluded,
            &package.law_directories(&source_root),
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
    let mut unfiltered_units = BTreeMap::<_, Vec<_>>::new();
    if let Some(filter) = &filter {
        if !list {
            for case in &tests {
                if case.target.is_empty()
                    && let (Some(module), Some(name)) = (&case.module, &case.test_name)
                {
                    unfiltered_units
                        .entry(module.clone())
                        .or_default()
                        .push(name.clone());
                }
            }
        }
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
    let ctx = BuildContext {
        compiler: &compiler,
        manifest: &manifest,
        output_directory: &output_directory,
        profile: &profile,
        locked,
        package_cache: package_cache.as_deref(),
        native_cache: OnceCell::new(),
    };
    let is_component = |case: &TestCase| {
        package
            .targets
            .get(&case.target)
            .is_some_and(|target| target.kind == config::ArtifactKind::Component)
    };
    let mut outcomes: Vec<Option<TestOutcome>> = (0..tests.len()).map(|_| None).collect();
    let mut queue = Vec::with_capacity(tests.len());
    let mut batch_map: BTreeMap<(String, Option<String>), usize> = BTreeMap::new();
    let mut batches: Vec<TestBatch> = Vec::new();
    let mut standalone = Vec::new();
    for (orig_idx, case) in tests.iter().enumerate() {
        let component = is_component(case);
        if !component && case.test_name.is_some() {
            let key = (case.target.clone(), case.module.clone());
            if let Some(&slot) = batch_map.get(&key) {
                batches[slot].indices.push(orig_idx);
            } else {
                let slot = batches.len();
                batch_map.insert(key, slot);
                batches.push(TestBatch {
                    target: case.target.clone(),
                    module: case.module.clone(),
                    indices: vec![orig_idx],
                });
            }
        } else {
            standalone.push((orig_idx, component));
        }
    }
    for (orig_idx, component) in standalone {
        build_single(
            &ctx,
            &tests[orig_idx],
            orig_idx,
            component,
            &mut queue,
            &mut outcomes,
        )?;
    }
    for batch in batches {
        let names: Vec<_> = batch
            .indices
            .iter()
            .map(|&index| tests[index].test_name.as_deref().unwrap())
            .collect();
        // A narrow filter can reuse the full module image after ordinary cache
        // validation. On a miss, compile only the selected declarations.
        if cfg!(all(target_os = "macos", target_arch = "aarch64"))
            && let Some(all_names) = batch
                .module
                .as_ref()
                .and_then(|module| unfiltered_units.get(module))
            && all_names.len() > names.len()
        {
            let all_names: Vec<_> = all_names.iter().map(String::as_str).collect();
            if let Some(executable) = build_harness(&ctx, &batch, &all_names, Some(&names)) {
                for (&orig_idx, name) in batch.indices.iter().zip(&names) {
                    let slot = all_names
                        .iter()
                        .position(|candidate| candidate == name)
                        .unwrap();
                    queue.push(RunSpec {
                        orig_idx,
                        executable: executable.clone(),
                        component: false,
                        harness_index: Some(slot),
                    });
                }
                continue;
            }
        }
        if names.len() > 1
            && let Some(executable) = build_harness(&ctx, &batch, &names, None)
        {
            for (slot, &orig_idx) in batch.indices.iter().enumerate() {
                queue.push(RunSpec {
                    orig_idx,
                    executable: executable.clone(),
                    component: false,
                    harness_index: Some(slot),
                });
            }
        } else {
            for orig_idx in batch.indices {
                build_single(
                    &ctx,
                    &tests[orig_idx],
                    orig_idx,
                    false,
                    &mut queue,
                    &mut outcomes,
                )?;
            }
        }
    }
    drop(ctx);
    if !queue.is_empty() {
        let jobs = jobs.unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map_or(1, std::num::NonZeroUsize::get)
                .min(8)
        });
        let worker_count = jobs.min(queue.len());
        let next = &std::sync::atomic::AtomicUsize::new(0);
        let queue_ref = queue.as_slice();
        let tests_ref = tests.as_slice();
        let grants_ref = &grants;
        let parts = std::thread::scope(|scope| {
            let handles = (0..worker_count)
                .map(|_| {
                    scope.spawn(
                        move || -> Result<Vec<(usize, TestOutcome)>, diagnostics::Failure> {
                            let mut local = Vec::new();
                            loop {
                                let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                let Some(spec) = queue_ref.get(idx) else {
                                    break;
                                };
                                let case = &tests_ref[spec.orig_idx];
                                let mut command = if spec.component {
                                    run_command::component_command(&spec.executable, grants_ref)?
                                } else {
                                    Command::new(&spec.executable)
                                };
                                if let Some(index) = spec.harness_index {
                                    command.env("ZEO_TEST_INDEX", index.to_string());
                                }
                                let result = bounded_output(&mut command).map_err(|error| {
                                    format!("launch test '{}': {error}", case.label)
                                })?;
                                let outcome = if result.status.success() {
                                    TestOutcome::Passed
                                } else {
                                    TestOutcome::Failed {
                                        reason: classify_failure(case, &result),
                                        stdout: result.stdout,
                                        stderr: result.stderr,
                                    }
                                };
                                local.push((spec.orig_idx, outcome));
                            }
                            Ok(local)
                        },
                    )
                })
                .collect::<Vec<_>>();
            let mut results = Vec::with_capacity(worker_count);
            for handle in handles {
                let part = handle
                    .join()
                    .map_err(|_| diagnostics::Failure::from("test runner worker panicked"))??;
                results.push(part);
            }
            Ok::<_, diagnostics::Failure>(results)
        })?;
        for part in parts {
            for (orig_idx, outcome) in part {
                outcomes[orig_idx] = Some(outcome);
            }
        }
    }
    let mut passed = 0;
    let mut failed = 0;
    for (orig_idx, case) in tests.iter().enumerate() {
        match outcomes[orig_idx]
            .as_ref()
            .expect("every test has an outcome")
        {
            TestOutcome::Passed => {
                passed += 1;
                println!("PASS {}", case.label);
            }
            TestOutcome::Failed {
                reason,
                stdout,
                stderr,
            } => {
                failed += 1;
                report_failure(case, reason, stdout, stderr);
            }
        }
    }
    println!("{passed} passed; {failed} failed");
    if failed == 0 {
        Ok(())
    } else {
        Err(format!("{failed} test(s) failed").into())
    }
}

fn report_failure(case: &TestCase, reason: &str, stdout: &[u8], stderr: &[u8]) {
    let stderr = String::from_utf8_lossy(stderr);
    let site = stderr
        .lines()
        .find_map(|line| {
            line.strip_prefix("Zeo test assertion failed at ")
                .or_else(|| line.strip_prefix("Zeo test failure at "))
        })
        .and_then(parse_site)
        .filter(|(path, line, column)| {
            (path == &case.location || case.source.canonical.as_ref() == Some(path))
                && *column > 0
                && *column <= EXCERPT_COLUMNS + 1
                && case
                    .source
                    .excerpt(*line)
                    .is_some_and(|text| *column <= text.chars().count() + 1)
        })
        .unwrap_or_else(|| (case.location.clone(), case.line, case.column));
    println!("FAIL {}: {reason}", case.label);
    println!("  --> {}:{}:{}", site.0.display(), site.1, site.2);
    if let Some(line) = case.source.excerpt(site.1) {
        println!("  | {line}");
        println!(
            "  | {}^",
            " ".repeat(site.2.saturating_sub(1).min(EXCERPT_COLUMNS))
        );
    }
    let stdout = String::from_utf8_lossy(stdout);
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
        .filter(|path| !crate::project::is_law_sidecar(path))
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
        let snapshot = ReportSource::new(&path, source);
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
                diagnostics::Label::new(&path, &snapshot.text, test.offset, None, String::new());
            cases.push(TestCase {
                target: target.into(),
                module: None,
                label: format!("{target}::{}", test.name),
                test_name: Some(test.name),
                location: path.clone(),
                source: snapshot.clone(),
                line: position.line,
                column: position.column,
            });
        }
    }
    if cases.is_empty() || has_main {
        let location = source_location(directory, source_root, module);
        let source = ReportSource::new(
            &location,
            std::fs::read_to_string(&location).unwrap_or_default(),
        );
        let (line, column) = entry_position(&location, &source.text);
        cases.insert(
            0,
            TestCase {
                target: target.into(),
                module: None,
                label: target.into(),
                test_name: None,
                location,
                source,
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
    law_roots: &[PathBuf],
) -> Result<Vec<TestCase>, diagnostics::Failure> {
    let mut pending = vec![source_root.to_path_buf()];
    let mut cases = Vec::new();
    let mut names = BTreeMap::new();
    while let Some(directory) = pending.pop() {
        if crate::project::in_law_directory(&directory, law_roots) {
            continue;
        }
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
        let filenames: std::collections::BTreeSet<_> = entries
            .iter()
            .filter(|entry| {
                let path = entry.path();
                path.extension().is_some_and(|extension| extension == "zeo")
                    && crate::project::is_ordinary_source(&path, false)
                    && path.is_file()
            })
            .map(std::fs::DirEntry::file_name)
            .collect();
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
            if path.extension().is_none_or(|extension| extension != "zeo")
                || crate::project::is_law_sidecar(&path)
                || crate::project::in_law_directory(&path, law_roots)
            {
                continue;
            }
            let stem = path
                .file_stem()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            if let Some(pair) = stem.strip_suffix("_test") {
                let expected = format!("{pair}.zeo");
                if !filenames.contains(std::ffi::OsStr::new(&expected)) {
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
            let snapshot = ReportSource::new(&path, source);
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
                let position = diagnostics::Label::new(
                    &path,
                    &snapshot.text,
                    test.offset,
                    None,
                    String::new(),
                );
                cases.push(TestCase {
                    target: String::new(),
                    module: Some(module_name.clone()),
                    label,
                    test_name: Some(format!("{filename}::{}", test.name)),
                    location: path.clone(),
                    source: snapshot.clone(),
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
                .filter(|path| !crate::project::is_law_sidecar(path))
                .collect();
            files.sort();
            files.into_iter().next()
        })
        .unwrap_or(path)
}

fn entry_position(path: &Path, source: &str) -> (usize, usize) {
    let (unit, _) = syntax::parse_recover(source);
    let Some(entry) = unit
        .functions
        .iter()
        .find(|function| function.name.text == "main")
    else {
        return (1, 1);
    };
    let label = diagnostics::Label::new(path, source, entry.name.offset, None, String::new());
    (label.line, label.column)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpts_use_character_boundaries_and_valid_lines() {
        let tail = "\u{e9}".repeat(EXCERPT_COLUMNS + 1);
        let source = ReportSource::new(Path::new("example.zeo"), format!("first\r\n{tail}"));
        assert_eq!(source.excerpt(1).as_deref(), Some("first"));
        assert_eq!(source.excerpt(2).unwrap().chars().count(), EXCERPT_COLUMNS);
        assert!(source.excerpt(0).is_none());
        assert!(source.excerpt(3).is_none());
    }
}
