//! Relink direct Zeo code against content-verified, per-translation-unit Wasm objects.
use super::{optimization_flag, run, source_language};
use crate::{Scratch, cache, config, cpp_import, fingerprint, packages, wasm_toolchain};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const FLAGS: &[&str] = &[
    "--no-default-config",
    "--target=wasm32-unknown-unknown",
    "-ffreestanding",
    "-fno-fast-math",
    "-ffp-contract=off",
];
const SCHEMA: &str = "wasm-native-object-v1";

#[derive(Serialize, Deserialize)]
struct ObjectRecord {
    key: String,
    dependencies: BTreeMap<PathBuf, String>,
    object_digest: String,
}

fn cached_object(directory: &Path, key: &str, source: &Path) -> Option<Vec<u8>> {
    let bytes = fs::read(directory.join(format!("{key}.json"))).ok()?;
    let (schema, digest, payload) = cache::decode_envelope(&bytes)?;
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
    compiler: &'a wasm_toolchain::Tool,
    compiler_verified: bool,
    profile: &'a config::Profile,
    cache: &'a cache::Cache,
    directory: PathBuf,
}

impl Compilation<'_> {
    fn object(&mut self, source: &packages::NativeSource, output: &Path) -> Result<(), String> {
        let optimization = optimization_flag(self.profile)?;
        let language = source_language(&source.path);
        let key = fingerprint::bytes(
            &serde_json::to_vec(&(
                SCHEMA,
                self.compiler,
                FLAGS,
                language,
                optimization,
                self.profile.debug_info,
                &source.path,
                &source.path_set_hash,
                std::env::current_dir().map_err(|e| e.to_string())?,
            ))
            .map_err(|e| e.to_string())?,
        );
        if let Some(object) = cached_object(&self.directory, &key, &source.path) {
            self.cache.report(format!(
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
                return Err(
                    "Clang differs from the recorded installation; run `zeo setup wasm`".into(),
                );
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
                .args(FLAGS)
                .args(language)
                .arg(optimization)
                .args(self.profile.debug_info.then_some("-g"))
                .args(["-MT", "zeo", "-MF"])
                .arg(&depfile)
                .arg(&source.path);
            clang
        };
        run(command().arg("-M"), "freestanding C/C++ dependency scan")?;
        let dependencies = dependency_hashes(&depfile)?;
        if !dependencies.contains_key(&source.path) {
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
        cache::publish_cached(&self.directory.join(format!("{object_digest}.o")), &object)?;
        let record = ObjectRecord {
            key: key.clone(),
            dependencies,
            object_digest,
        };
        let payload = serde_json::to_vec(&record).map_err(|e| e.to_string())?;
        cache::publish_cached(
            &self.directory.join(format!("{key}.json")),
            &cache::encode_envelope(SCHEMA, &payload),
        )?;
        self.cache.report(format!(
            "object {}: compiled; Wasm object cache miss",
            source.path.display()
        ));
        Ok(())
    }
}

fn dependency_hashes(depfile: &Path) -> Result<BTreeMap<PathBuf, String>, String> {
    let paths = cpp_import::parse_depfile(&fs::read(depfile).map_err(|e| e.to_string())?)?;
    paths
        .into_iter()
        .map(|path| {
            let path = crate::project::lexical_key(&path).map_err(|e| e.to_string())?;
            let digest = fingerprint::file(&path)?;
            Ok((path, digest))
        })
        .collect()
}

pub(crate) fn build_direct_mixed(
    object: &[u8],
    native: &[packages::NativeSource],
    output: &Path,
    profile: &config::Profile,
    cache: &cache::Cache,
) -> Result<(), String> {
    let compiler = wasm_toolchain::direct_compiler()?;
    let linker = compiler
        .path
        .with_file_name(format!("wasm-ld{}", std::env::consts::EXE_SUFFIX));
    let mut compile = Compilation {
        compiler: &compiler,
        compiler_verified: false,
        profile,
        cache,
        directory: cache.root.join("wasm-native-objects"),
    };
    fs::create_dir_all(&compile.directory).map_err(|e| e.to_string())?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let directory = cache
        .root
        .join(format!("direct-wasm-{}-{nonce}", std::process::id()));
    fs::create_dir(&directory).map_err(|e| e.to_string())?;
    let work = Scratch(directory);
    let zeo = work.0.join("zeo.o");
    fs::write(&zeo, object).map_err(|e| e.to_string())?;
    let mut link = Command::new(linker);
    link.args(["--no-entry", "--export-memory", "--fatal-warnings"])
        .arg(zeo);
    for (i, source) in native.iter().enumerate() {
        let native_object = work.0.join(format!("native-{i}.o"));
        compile.object(source, &native_object)?;
        link.arg(native_object);
    }
    let staged = work.0.join("module.wasm");
    run(link.arg("-o").arg(&staged), "direct module link")?;
    let bytes = fs::read(staged).map_err(|e| e.to_string())?;
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    cache::publish(output, &bytes)?;
    cache.report("link: linked; direct Zeo object and Wasm native objects");
    Ok(())
}
