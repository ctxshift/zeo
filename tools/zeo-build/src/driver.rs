use crate::{LinkOptions, artifact, fingerprint, lexical_key, parse_depfile, source_language};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Compiler {
    pub path: PathBuf,
    pub sha256: String,
    pub version: String,
    pub archive_sha256: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub enum Optimization {
    None,
    Basic,
    Speed,
    Size,
}

impl Optimization {
    pub fn flag(self) -> &'static str {
        match self {
            Self::None => "-O0",
            Self::Basic => "-O1",
            Self::Speed => "-O3",
            Self::Size => "-Oz",
        }
    }
}

pub struct WasmBuild<'a> {
    pub compiler: &'a Compiler,
    pub linker: &'a Path,
    pub cache_dir: &'a Path,
    pub optimization: Optimization,
    pub debug_info: bool,
    /// Optional Binaryen optimization of the linked module before publication.
    pub optimizer: Option<WasmOptimizer<'a>>,
}

pub struct WasmOptimizer<'a> {
    pub executable: &'a Path,
    pub optimization: Optimization,
}

pub struct NativeSource {
    pub path: PathBuf,
    /// Fingerprint of project-local include candidates. Adding a header can
    /// change include resolution without changing previously selected headers.
    pub path_set_hash: String,
}

struct Scratch(PathBuf);

impl Scratch {
    fn create(cache_dir: &Path) -> Result<Self, String> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = cache_dir.join(format!("direct-wasm-{}-{serial}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.to_string()),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(command: &mut Command, label: &str) -> Result<(), String> {
    let output = command
        .output()
        .map_err(|e| format!("cannot start {label}: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "{label} failed (exit {}):\n{}{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub enum WasmTarget {
    Wasm32,
    Wasm64,
}

impl WasmTarget {
    fn flags(self) -> [&'static str; 5] {
        [
            "--no-default-config",
            match self {
                Self::Wasm32 => "--target=wasm32-unknown-unknown",
                Self::Wasm64 => "--target=wasm64-unknown-unknown",
            },
            "-ffreestanding",
            "-fno-fast-math",
            "-ffp-contract=off",
        ]
    }
}
const SCHEMA: &str = "wasm-native-object-v1";

#[derive(Serialize, Deserialize)]
struct ObjectRecord {
    key: String,
    dependencies: BTreeMap<PathBuf, String>,
    object_digest: String,
}

fn cached_object(directory: &Path, key: &str, source: &Path) -> Option<Vec<u8>> {
    let bytes = fs::read(directory.join(format!("{key}.json"))).ok()?;
    let (schema, digest, payload) = artifact::decode_envelope(&bytes)?;
    if schema != SCHEMA || fingerprint::bytes(payload) != digest {
        return None;
    }
    let record: ObjectRecord = serde_json::from_slice(payload).ok()?;
    if record.key != key
        || !record.dependencies.contains_key(source)
        || record.object_digest.len() != 64
        || !record.object_digest.bytes().all(|b| b.is_ascii_hexdigit())
        || record
            .dependencies
            .iter()
            .any(|(path, expected)| fingerprint::file(path).as_ref().ok() != Some(expected))
    {
        return None;
    }
    let object = fs::read(directory.join(format!("{}.o", record.object_digest))).ok()?;
    (fingerprint::bytes(&object) == record.object_digest).then_some(object)
}

struct Compilation<'a> {
    compiler: &'a Compiler,
    compiler_verified: bool,
    target: WasmTarget,
    optimization: Optimization,
    debug_info: bool,
    report: &'a mut dyn FnMut(String),
    directory: PathBuf,
}

impl Compilation<'_> {
    fn object(&mut self, source: &NativeSource, output: &Path) -> Result<(), String> {
        let optimization = self.optimization.flag();
        let flags = self.target.flags();
        let path = lexical_key(&source.path).map_err(|e| e.to_string())?;
        let language = source_language(&path);
        let key = fingerprint::bytes(
            &serde_json::to_vec(&(
                SCHEMA,
                self.compiler,
                flags,
                language,
                optimization,
                self.debug_info,
                &path,
                &source.path_set_hash,
                std::env::current_dir().map_err(|e| e.to_string())?,
            ))
            .map_err(|e| e.to_string())?,
        );
        if let Some(object) = cached_object(&self.directory, &key, &path) {
            (self.report)(format!(
                "object {}: reused; Wasm native inputs match",
                source.path.display()
            ));
            return fs::write(output, object).map_err(|e| e.to_string());
        }
        if !self.compiler_verified {
            if !self.compiler.path.is_file() {
                return Err(format!(
                    "Wasm object cache miss for {}; Clang is unavailable at {}",
                    source.path.display(),
                    self.compiler.path.display()
                ));
            }
            if fingerprint::file(&self.compiler.path)? != self.compiler.sha256 {
                return Err("Clang differs from the recorded installation".into());
            }
            self.compiler_verified = true;
        }
        let depfile = output.with_extension("d");
        let command = || {
            let mut clang = Command::new(&self.compiler.path);
            // Clang environment variables can override arguments, search paths and target.
            clang.env_clear();
            for name in ["SystemRoot", "TEMP", "TMP", "TMPDIR"] {
                if let Some(value) = std::env::var_os(name) {
                    clang.env(name, value);
                }
            }
            clang
                .env("SOURCE_DATE_EPOCH", "0")
                .args(flags)
                .args(language)
                .arg(optimization)
                .args(self.debug_info.then_some("-g"))
                .args(["-MT", "zeo", "-MF"])
                .arg(&depfile)
                .arg(&path);
            clang
        };
        run(command().arg("-M"), "freestanding C/C++ dependency scan")?;
        let dependencies = dependency_hashes(&depfile)?;
        if !dependencies.contains_key(&path) {
            return Err("Clang dependency output omitted its translation unit".into());
        }
        run(
            command().args(["-MD", "-c", "-o"]).arg(output),
            "freestanding C/C++ compilation",
        )?;
        if dependencies != dependency_hashes(&depfile)? {
            return Err(format!(
                "inputs changed while compiling {}; rerun the build",
                source.path.display()
            ));
        }
        let object = fs::read(output).map_err(|e| e.to_string())?;
        let object_digest = fingerprint::bytes(&object);
        artifact::publish_cached(&self.directory.join(format!("{object_digest}.o")), &object)?;
        let record = ObjectRecord {
            key: key.clone(),
            dependencies,
            object_digest,
        };
        let payload = serde_json::to_vec(&record).map_err(|e| e.to_string())?;
        artifact::publish_cached(
            &self.directory.join(format!("{key}.json")),
            &artifact::encode_envelope(SCHEMA, &payload),
        )?;
        (self.report)(format!(
            "object {}: compiled; Wasm object cache miss",
            source.path.display()
        ));
        Ok(())
    }
}

fn dependency_hashes(depfile: &Path) -> Result<BTreeMap<PathBuf, String>, String> {
    let paths = parse_depfile(&fs::read(depfile).map_err(|e| e.to_string())?)?;
    paths
        .into_iter()
        .map(|path| {
            let path = lexical_key(&path).map_err(|e| e.to_string())?;
            let digest = fingerprint::file(&path)?;
            Ok((path, digest))
        })
        .collect()
}

/// Build a freestanding wasm32 module. A cache hit reuses verified objects even
/// when Clang is unavailable. The linker is required on every invocation.
/// Callers must reserve the output path independently from all build inputs.
pub fn build_wasm(
    build: &WasmBuild<'_>,
    object: &[u8],
    native: &[NativeSource],
    output: &Path,
    report: impl FnMut(String),
) -> Result<(), String> {
    build_wasm_with_options(
        build,
        object,
        native,
        output,
        &LinkOptions::default(),
        report,
    )
}

pub fn build_wasm_with_options(
    build: &WasmBuild<'_>,
    object: &[u8],
    native: &[NativeSource],
    output: &Path,
    options: &LinkOptions,
    report: impl FnMut(String),
) -> Result<(), String> {
    build_wasm_for_target(
        build,
        object,
        native,
        output,
        options,
        WasmTarget::Wasm32,
        report,
    )
}

pub fn build_wasm_for_target(
    build: &WasmBuild<'_>,
    object: &[u8],
    native: &[NativeSource],
    output: &Path,
    options: &LinkOptions,
    target: WasmTarget,
    mut report: impl FnMut(String),
) -> Result<(), String> {
    let mut compile = Compilation {
        compiler: build.compiler,
        compiler_verified: false,
        target,
        optimization: build.optimization,
        debug_info: build.debug_info,
        report: &mut report,
        directory: build.cache_dir.join("wasm-native-objects"),
    };
    fs::create_dir_all(&compile.directory).map_err(|e| e.to_string())?;
    let work = Scratch::create(build.cache_dir)?;
    let frontend = work.0.join("frontend.o");
    fs::write(&frontend, object).map_err(|e| e.to_string())?;
    let mut link = Command::new(build.linker);
    link.args(["--no-entry", "--export-memory", "--fatal-warnings"])
        .arg(frontend);
    if matches!(target, WasmTarget::Wasm64) {
        link.arg("-mwasm64");
    }
    if let Some(bytes) = options.stack_first_bytes {
        link.args(["--stack-first", "-z"])
            .arg(format!("stack-size={bytes}"));
    }
    if !options.host_imports.is_empty() {
        if options
            .host_imports
            .iter()
            .any(|s| s.is_empty() || s.contains(['\r', '\n', '\0']))
        {
            return Err("invalid host import symbol".into());
        }
        let imports = work.0.join("host-imports.txt");
        fs::write(&imports, options.host_imports.join("\n")).map_err(|e| e.to_string())?;
        let mut flag = std::ffi::OsString::from("--allow-undefined-file=");
        flag.push(imports);
        link.arg(flag);
    }
    for (i, source) in native.iter().enumerate() {
        let native_object = work.0.join(format!("native-{i}.o"));
        compile.object(source, &native_object)?;
        link.arg(native_object);
    }
    let staged = work.0.join("module.wasm");
    run(link.arg("-o").arg(&staged), "direct module link")?;
    let staged = if let Some(optimizer) = &build.optimizer {
        let optimized = work.0.join("optimized.wasm");
        run(
            Command::new(optimizer.executable)
                .arg(optimizer.optimization.flag())
                .args(build.debug_info.then_some("-g"))
                .arg(&staged)
                .arg("-o")
                .arg(&optimized),
            "wasm-opt postlink",
        )?;
        report(format!(
            "optimized: wasm-opt {}",
            optimizer.optimization.flag()
        ));
        optimized
    } else {
        staged
    };
    let bytes = fs::read(staged).map_err(|e| e.to_string())?;
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    artifact::publish(output, &bytes)?;
    report("link: linked; frontend object and Wasm native objects".into());
    Ok(())
}
