use super::resolve_linker;
use crate::config::{ArtifactKind, LinkerPreference, Profile};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::fs::{self, Metadata};
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use zeo_build::native::{
    DriverKind, DriverProbe, LinkerKind, ResolvedLinker, parse_clang_dry_run_args,
    probe_depfile_driver,
};

const SCHEMA: &str = "apple-clang-probe-v9";
const DEVELOPER_SELECTION: &str = "/var/db/xcode_select_link";
const SYSTEM_VERSION: &str = "/System/Library/CoreServices/SystemVersion.plist";
const XCRUN: &str = "/usr/bin/xcrun";
const ENVIRONMENT: &[&str] = &[
    "CC",
    "PATH",
    "SDKROOT",
    "DEVELOPER_DIR",
    "CPATH",
    "C_INCLUDE_PATH",
    "LIBRARY_PATH",
    "MACOSX_DEPLOYMENT_TARGET",
    "IPHONEOS_DEPLOYMENT_TARGET",
    "TVOS_DEPLOYMENT_TARGET",
    "WATCHOS_DEPLOYMENT_TARGET",
    "XROS_DEPLOYMENT_TARGET",
    "SOURCE_DATE_EPOCH",
    "HOME",
    "CFFIXED_USER_HOME",
    "TMPDIR",
    "TMP",
    "TEMP",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
];

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    device: u64,
    inode: u64,
    mode: u32,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Stamp {
    fn of(metadata: &Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            mode: metadata.mode(),
            size: metadata.size(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum WatchKind {
    ToolInput,
    SearchDirectory,
}

impl WatchKind {
    fn stamp(self, metadata: &Metadata) -> Stamp {
        let mut stamp = Stamp::of(metadata);
        if self == Self::SearchDirectory && metadata.is_dir() {
            // Compile and link closures validate inputs and unsuccessful searches.
            // Discovery only depends on which directories the tools can search.
            stamp.size = 0;
            stamp.modified = (0, 0);
            stamp.changed = (0, 0);
        }
        stamp
    }
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
struct WatchedPath {
    path: PathBuf,
    kind: WatchKind,
    entry: Option<Stamp>,
    target: Option<(PathBuf, Stamp)>,
}

impl WatchedPath {
    fn read(path: &Path, kind: WatchKind) -> std::io::Result<Self> {
        let entry = optional_metadata(fs::symlink_metadata(path))?
            .as_ref()
            .map(|metadata| kind.stamp(metadata));
        let target = optional_metadata(fs::metadata(path))?
            .map(|metadata| Ok::<_, std::io::Error>((path.canonicalize()?, kind.stamp(&metadata))))
            .transpose()?;
        Ok(Self {
            path: path.to_path_buf(),
            kind,
            entry,
            target,
        })
    }

    fn valid(&self) -> bool {
        crate::metrics::count("native_toolchain_watch_paths", 1);
        Self::read(&self.path, self.kind).is_ok_and(|current| current == *self)
    }
}

fn optional_metadata(value: std::io::Result<Metadata>) -> std::io::Result<Option<Metadata>> {
    match value {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

pub(super) fn path_missing(path: &Path) -> bool {
    optional_metadata(fs::metadata(path)).is_ok_and(|metadata| metadata.is_none())
}

#[derive(Serialize, Deserialize)]
pub(super) struct AppleProbe {
    pub(super) driver: DriverProbe,
    key: String,
    artifact_scope: String,
    shim_compiler: Option<PathBuf>,
    ld: PathBuf,
    sdk: PathBuf,
    runtime: PathBuf,
    link_search: Vec<String>,
    watched: Vec<WatchedPath>,
    // Kept for a single build. A header still needs a content hash on the next invocation.
    #[serde(skip)]
    digests: Mutex<HashMap<PathBuf, (Stamp, String)>>,
}

pub(super) struct InstalledHeaders {
    sdk_include: (PathBuf, PathBuf),
    clang_include: (PathBuf, PathBuf),
    sdk_settings: (PathBuf, PathBuf),
}

impl InstalledHeaders {
    pub(super) fn contains(&self, path: &Path, target: &Path) -> bool {
        [&self.sdk_include, &self.clang_include]
            .into_iter()
            .any(|(root, canonical)| path.starts_with(root) && target.starts_with(canonical))
            || (path == self.sdk_settings.0 && target == self.sdk_settings.1)
    }
}

#[derive(Serialize, Deserialize)]
struct ProbeRecord {
    fingerprint: String,
    probe: AppleProbe,
}

impl AppleProbe {
    #[cfg(test)]
    pub(super) fn with_test_link_paths(sdk: PathBuf, runtime: PathBuf) -> Self {
        Self {
            driver: DriverProbe {
                kind: DriverKind::Clang,
                compiler: PathBuf::new(),
                extra_components: Vec::new(),
                version: String::new(),
                include_roots: Vec::new(),
                ignored_include_roots: Vec::new(),
                implicit_darwin_frameworks: false,
                unsupported_include_roots: false,
            },
            key: String::new(),
            artifact_scope: String::new(),
            shim_compiler: None,
            ld: PathBuf::new(),
            sdk,
            runtime,
            link_search: Vec::new(),
            watched: Vec::new(),
            digests: Mutex::default(),
        }
    }

    pub(super) fn load(
        root: &Path,
        compiler: &Path,
        kind: ArtifactKind,
        profile: &Profile,
    ) -> Option<Self> {
        let _phase = crate::metrics::phase("toolchain_identity");
        if kind == ArtifactKind::StaticLibrary
            || !matches!(
                profile.linker,
                LinkerPreference::Auto | LinkerPreference::System
            )
            || std::env::vars_os().any(|(key, value)| {
                !value.is_empty()
                    && key.to_str().is_some_and(|key| {
                        ["CCC_", "CLANG_", "DYLD_", "LD_", "RC_", "XCODE_", "XCRUN_"]
                            .iter()
                            .any(|prefix| key.starts_with(prefix))
                            || matches!(
                                key,
                                "CLANGCFG" | "TOOLCHAINS" | "COMPILER_PATH" | "GCC_EXEC_PREFIX"
                            )
                    })
            })
        {
            return None;
        }
        let environment = ENVIRONMENT
            .iter()
            .map(|name| {
                std::env::var_os(name)
                    .map(std::ffi::OsString::into_string)
                    .transpose()
            })
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        let developer = developer_directory()?;
        let bins = developer_bins(&developer);
        let real_compiler = compiler.canonicalize().ok()?;
        if !matches!(compiler.to_str()?, "/usr/bin/cc" | "/usr/bin/clang")
            && !bins
                .iter()
                .any(|bin| bin.join("clang").canonicalize().as_ref().ok() == Some(&real_compiler))
        {
            return None;
        }
        let cwd_dependent = ENVIRONMENT.iter().zip(&environment).any(|(name, value)| {
            matches!(
                *name,
                "SDKROOT" | "CFFIXED_USER_HOME" | "TMPDIR" | "TMP" | "TEMP"
            ) && value
                .as_deref()
                .is_some_and(|value| !value.is_empty() && !Path::new(value).is_absolute())
        });
        let configuration = crate::fingerprint::bytes(
            &serde_json::to_vec(&(
                SCHEMA,
                compiler,
                &developer,
                profile.linker,
                profile.lto,
                environment,
            ))
            .ok()?,
        );
        // A probe is observed in one directory. Compare its resolved toolchain
        // state across directories only after probing (or validating) each one.
        // Compile and link commands set their own directories and absolute paths.
        let key = crate::fingerprint::bytes(
            &serde_json::to_vec(&(&configuration, std::env::current_dir().ok()?)).ok()?,
        );
        let artifact_scope = if cwd_dependent {
            key.clone()
        } else {
            configuration
        };
        let record_path = root.join("native-probes").join(format!("{key}.json"));
        if let Some(record) = fs::read(&record_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<ProbeRecord>(&bytes).ok())
            && record.probe.key == key
            && record.probe.artifact_scope == artifact_scope
            && record.probe.fingerprint().as_ref() == Some(&record.fingerprint)
            && record.probe.valid()
        {
            crate::metrics::count("native_toolchain_probe_hits", 1);
            return Some(record.probe);
        }

        crate::metrics::count("native_toolchain_probes", 1);
        let probe = Self::discover(
            compiler,
            kind,
            profile,
            key,
            artifact_scope,
            &developer,
            &bins,
        )?;
        let record = ProbeRecord {
            fingerprint: probe.fingerprint()?,
            probe,
        };
        if let Ok(bytes) = serde_json::to_vec(&record) {
            let _ = crate::cache::publish_cached(&record_path, &bytes);
        }
        Some(record.probe)
    }

    fn discover(
        compiler: &Path,
        kind: ArtifactKind,
        profile: &Profile,
        key: String,
        artifact_scope: String,
        developer: &Path,
        bins: &[PathBuf],
    ) -> Option<Self> {
        let started = SystemTime::now();
        let mut paths = BTreeSet::from([
            compiler.to_path_buf(),
            PathBuf::from(DEVELOPER_SELECTION),
            PathBuf::from(SYSTEM_VERSION),
            PathBuf::from(XCRUN),
            developer.join("SDKs"),
            developer.join("Platforms/MacOSX.platform/Developer/SDKs"),
            PathBuf::from("/etc/clang"),
        ]);
        let mut search_paths = BTreeSet::new();
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            if !home.is_absolute() {
                return None;
            }
            paths.insert(home.join(".config/clang"));
        }
        paths.extend(compiler.parent().map(Path::to_path_buf));
        let path = std::env::var_os("PATH")?;
        let search_dirs = std::env::split_paths(&path).collect::<Vec<_>>();
        if search_dirs.iter().any(|path| !path.is_absolute()) {
            return None;
        }
        for bin in bins {
            paths.insert(bin.clone());
            paths.extend(["cc", "clang", "ld", "ld-classic"].map(|name| bin.join(name)));
            let lib = bin.parent()?.join("lib");
            paths.extend(
                [
                    "libLTO.dylib",
                    "libtapi.dylib",
                    "libcodedirectory.dylib",
                    "libswiftDemangle.dylib",
                ]
                .map(|name| lib.join(name)),
            );
        }
        for bin in compiler
            .parent()
            .into_iter()
            .chain(bins.iter().map(PathBuf::as_path))
            .chain(search_dirs.iter().map(PathBuf::as_path))
        {
            paths.extend(
                [
                    "ld64.lld",
                    "ld.lld",
                    "lld",
                    "ld64.mold",
                    "ld.mold",
                    "mold",
                    "ld",
                ]
                .map(|name| bin.join(name)),
            );
        }
        for name in ["CPATH", "C_INCLUDE_PATH", "LIBRARY_PATH"] {
            if let Some(value) = std::env::var_os(name).filter(|value| !value.is_empty()) {
                for dir in std::env::split_paths(&value) {
                    if !dir.is_absolute() {
                        return None;
                    }
                    search_paths.insert(dir);
                }
            }
        }
        let before = watch(&paths, &search_paths)?;
        let shim_compiler = resolve_shim_compiler(compiler);
        paths.extend(shim_compiler.iter().cloned());
        let driver = probe_depfile_driver(compiler, false, &[]).ok()??;
        if driver.kind != DriverKind::Clang
            || !driver.version.starts_with("Apple clang version ")
            || driver
                .version
                .lines()
                .any(|line| line.starts_with("Configuration file:"))
            || driver.include_roots.is_empty()
            || resolve_linker(compiler, false, Some(driver.kind), kind, profile, &[])
                .ok()?
                .kind
                != LinkerKind::System
        {
            return None;
        }
        let dry_run = Command::new(compiler)
            .args(["-###", "-x", "c", "/dev/null", "-o", "/dev/null"])
            .output()
            .ok()?;
        if !dry_run.status.success() {
            return None;
        }
        let stderr = std::str::from_utf8(&dry_run.stderr).ok()?;
        if stderr
            .lines()
            .any(|line| line.starts_with("Configuration file:"))
        {
            return None;
        }
        let args = parse_clang_dry_run_args(stderr.lines().last()?)?;
        let ld = PathBuf::from(args.first()?);
        if !bins.iter().any(|bin| ld == bin.join("ld")) || !ld.is_file() {
            return None;
        }
        let sdk = PathBuf::from(option(&args, "-syslibroot")?);
        let runtime = PathBuf::from(
            args.iter()
                .find(|arg| arg.ends_with("/libclang_rt.osx.a"))?,
        );
        if !sdk.is_absolute() || !sdk.is_dir() || !runtime.is_absolute() || !runtime.is_file() {
            return None;
        }
        search_paths.extend(
            driver
                .include_roots
                .iter()
                .chain(driver.ignored_include_roots.iter().map(|root| &root.path))
                .cloned(),
        );
        paths.extend(["SDKSettings.json", "SDKSettings.plist"].map(|name| sdk.join(name)));
        paths.insert(sdk.clone());
        paths.insert(runtime.clone());
        for directory in [
            "/usr/lib",
            "/usr/local/lib",
            "/Library/Frameworks",
            "/System/Library/Frameworks",
        ] {
            paths.insert(PathBuf::from(directory));
            paths.insert(sdk.join(directory.trim_start_matches('/')));
        }
        let mut link_search = Vec::new();
        for arg in &args {
            let (path, watched) = if let Some(path) = arg.strip_prefix("-L") {
                (path, &mut search_paths)
            } else if let Some(path) = arg.strip_prefix("-F") {
                (path, &mut paths)
            } else {
                continue;
            };
            let dir = Path::new(path);
            if !dir.is_absolute() {
                return None;
            }
            link_search.push(arg.clone());
            watched.insert(dir.to_path_buf());
            watched.insert(sdk.join(path.trim_start_matches('/')));
        }
        if let Some(path) = option(&args, "-lto_library") {
            paths.insert(PathBuf::from(path));
        }
        if !paths
            .iter()
            .chain(&search_paths)
            .all(|path| path.is_absolute() && stable_since(path, started, false))
            || !before.iter().all(WatchedPath::valid)
        {
            return None;
        }
        Some(Self {
            driver,
            key,
            artifact_scope,
            shim_compiler,
            ld,
            sdk,
            runtime,
            link_search,
            watched: watch(&paths, &search_paths)?,
            digests: Mutex::default(),
        })
    }

    pub(super) fn linker(&self) -> ResolvedLinker {
        ResolvedLinker {
            executable: Some(self.ld.clone()),
            ..ResolvedLinker::default()
        }
    }

    fn fingerprint(&self) -> Option<String> {
        Some(crate::fingerprint::bytes(&serde_json::to_vec(self).ok()?))
    }

    pub(super) fn artifact_fingerprint(&self) -> Option<String> {
        let data = serde_json::to_vec(&(
            &self.artifact_scope,
            &self.driver,
            &self.shim_compiler,
            &self.ld,
            &self.sdk,
            &self.runtime,
            &self.link_search,
            &self.watched,
        ))
        .ok()?;
        Some(crate::fingerprint::bytes(&data))
    }

    pub(super) fn valid(&self) -> bool {
        self.watched.iter().all(WatchedPath::valid)
    }

    pub(super) fn sdk_settings(&self) -> PathBuf {
        self.sdk.join("SDKSettings.json")
    }

    pub(super) fn installed_test_headers(&self) -> Option<InstalledHeaders> {
        // This is a narrower trust boundary than the native object cache: a
        // valid custom toolchain closure can still change the test dispatcher.
        if ["CPATH", "C_INCLUDE_PATH", "SDKROOT", "LIBRARY_PATH"]
            .iter()
            .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
        {
            return None;
        }
        self.installed_headers_at(Path::new("/"), &developer_directory()?, true)
    }

    pub(super) fn installed_headers(&self) -> Option<InstalledHeaders> {
        self.installed_headers_at(Path::new("/"), &developer_directory()?, false)
    }

    fn installed_headers_at(
        &self,
        root: &Path,
        developer: &Path,
        test_harness: bool,
    ) -> Option<InstalledHeaders> {
        let developer = developer.canonicalize().ok()?;
        let clt = root.join("Library/Developer/CommandLineTools");
        let applications = root.join("Applications");
        let (sdks, clang) = if developer == clt {
            (developer.join("SDKs"), developer.join("usr/lib/clang"))
        } else {
            let app = developer.strip_prefix(&applications).ok()?;
            let app = Path::new(app.iter().next()?);
            if app.extension()? != "app"
                || developer != applications.join(app).join("Contents/Developer")
            {
                return None;
            }
            (
                developer.join("Platforms/MacOSX.platform/Developer/SDKs"),
                developer.join("Toolchains/XcodeDefault.xctoolchain/usr/lib/clang"),
            )
        };
        // Xcode can automatically select the CLT SDK. This does not change
        // which installation must supply the selected compiler resources.
        let clt_sdks = clt.join("SDKs");
        let stock_sdk_root = |path: &Path| path == sdks || (test_harness && path == clt_sdks);
        let sdk = self.sdk.canonicalize().ok()?;
        let resource = self.runtime.ancestors().nth(3)?;
        let canonical_resource = resource.canonicalize().ok()?;
        if !stock_sdk_root(sdk.parent()?)
            || !sdk.file_name()?.to_str()?.starts_with("MacOSX")
            || sdk.extension()? != "sdk"
            || canonical_resource.parent()? != clang
        {
            return None;
        }
        if test_harness
            && (!stock_sdk_root(self.sdk.parent()?)
                || resource.parent()? != clang
                || self.runtime.canonicalize().ok()?
                    != canonical_resource.join("lib/darwin/libclang_rt.osx.a")
                || !self.uses_installed_tools(root, &developer))
        {
            return None;
        }
        let sdk_path = self.sdk.join("usr/include");
        let sdk_include = sdk_path.canonicalize().ok()?;
        let clang_path = resource.join("include");
        let clang_include = clang_path.canonicalize().ok()?;
        let settings_path = self.sdk_settings();
        let sdk_settings = settings_path.canonicalize().ok()?;
        if sdk_include != sdk.join("usr/include")
            || clang_include != canonical_resource.join("include")
            || sdk_settings != sdk.join("SDKSettings.json")
        {
            return None;
        }
        Some(InstalledHeaders {
            sdk_include: (sdk_path, sdk_include),
            clang_include: (clang_path, clang_include),
            sdk_settings: (settings_path, sdk_settings),
        })
    }

    fn uses_installed_tools(&self, root: &Path, developer: &Path) -> bool {
        let bins = developer_bins(developer);
        let in_bin = |path: &Path, name: &str| {
            bins.iter().any(|bin| path == bin.join(name))
                && path.canonicalize().is_ok_and(|target| {
                    target.is_file()
                        && target
                            .parent()
                            .is_some_and(|parent| bins.iter().any(|bin| parent == bin))
                })
        };
        let compiler = &self.driver.compiler;
        let installed_compiler = if ["usr/bin/cc", "usr/bin/clang"]
            .iter()
            .any(|name| *compiler == root.join(name))
        {
            compiler.canonicalize().as_ref().ok() == Some(compiler)
                && self
                    .shim_compiler
                    .as_ref()
                    .is_some_and(|selected| in_bin(selected, "clang") || in_bin(selected, "cc"))
        } else {
            in_bin(compiler, "clang")
        };
        installed_compiler && in_bin(&self.ld, "ld")
    }

    pub(super) fn supports_static_lookups(&self) -> bool {
        !self.driver.unsupported_include_roots
    }

    pub(super) fn covers_link_inputs<'a>(
        &self,
        inputs: impl IntoIterator<Item = &'a Path>,
    ) -> bool {
        let mut system = false;
        let mut runtime = false;
        for path in inputs {
            system |= path.starts_with(&self.sdk) && path.ends_with("usr/lib/libSystem.tbd");
            runtime |= path == self.runtime;
        }
        system && runtime
    }

    pub(super) fn digest(&self, target: &Path) -> Option<String> {
        let metadata = fs::metadata(target).ok()?;
        if !metadata.is_file() {
            return None;
        }
        let stamp = Stamp::of(&metadata);
        if let Some((previous, digest)) = self.digests.lock().ok()?.get(target)
            && *previous == stamp
        {
            return Some(digest.clone());
        }
        let (digest, bytes) = crate::fingerprint::file_with_bytes(target).ok()?;
        if Stamp::of(&fs::metadata(target).ok()?) != stamp {
            return None;
        }
        crate::metrics::count("fingerprint_files", 1);
        crate::metrics::count("fingerprint_bytes", bytes);
        self.digests
            .lock()
            .ok()?
            .insert(target.to_owned(), (stamp, digest.clone()));
        Some(digest)
    }
}

fn watch(paths: &BTreeSet<PathBuf>, search_paths: &BTreeSet<PathBuf>) -> Option<Vec<WatchedPath>> {
    paths
        .iter()
        .map(|path| (path, WatchKind::ToolInput))
        .chain(
            search_paths
                .difference(paths)
                .map(|path| (path, WatchKind::SearchDirectory)),
        )
        .map(|(path, kind)| WatchedPath::read(path, kind).ok())
        .collect()
}

fn developer_bins(developer: &Path) -> [PathBuf; 2] {
    [
        developer.join("usr/bin"),
        developer.join("Toolchains/XcodeDefault.xctoolchain/usr/bin"),
    ]
}

fn resolve_shim_compiler(compiler: &Path) -> Option<PathBuf> {
    if !matches!(compiler.to_str()?, "/usr/bin/cc" | "/usr/bin/clang") {
        return None;
    }
    // The system launcher's path does not identify the tool xcrun selected.
    let output = Command::new(XCRUN)
        .arg("--find")
        .arg(compiler.file_name()?)
        .output()
        .ok()?;
    let selected = PathBuf::from(
        std::str::from_utf8(&output.stdout)
            .ok()?
            .trim_end_matches('\n'),
    );
    (output.status.success() && selected.is_absolute()).then_some(selected)
}

fn developer_directory() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("DEVELOPER_DIR").filter(|value| !value.is_empty()) {
        let path = PathBuf::from(value);
        if !path.is_absolute() {
            return None;
        }
        return if path.extension().is_some_and(|ext| ext == "app") {
            Some(path.join("Contents/Developer"))
        } else {
            Some(path)
        };
    }
    if let Ok(path) = Path::new(DEVELOPER_SELECTION).canonicalize() {
        return Some(path);
    }
    // With no explicit selection, Xcode can choose the installed default.
    let output = Command::new("/usr/bin/xcode-select")
        .arg("-p")
        .output()
        .ok()?;
    let path = PathBuf::from(std::str::from_utf8(&output.stdout).ok()?.trim());
    (output.status.success() && path.is_absolute()).then_some(path)
}

fn option<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].as_str())
}

// An input named only after linking must have existed with its current bytes
// and resolution before the linker could have read it. For a missing path,
// check its existing ancestors as well, since an entry may have been removed.
pub(super) fn stable_since(path: &Path, started: SystemTime, ancestors: bool) -> bool {
    let Ok(since_epoch) = started.duration_since(UNIX_EPOCH) else {
        return false;
    };
    let Ok(seconds) = i64::try_from(since_epoch.as_secs()) else {
        return false;
    };
    let time = (seconds, i64::from(since_epoch.subsec_nanos()));
    let old = |metadata: &Metadata| (metadata.ctime(), metadata.ctime_nsec()) < time;
    let check = |path: &Path| {
        [fs::symlink_metadata(path), fs::metadata(path)]
            .into_iter()
            .all(|value| optional_metadata(value).is_ok_and(|meta| meta.as_ref().is_none_or(old)))
    };
    check(path) && (!ancestors || path.ancestors().skip(1).all(check))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn cached_harness_headers_follow_stock_apple_layouts() {
        let scratch = crate::Scratch(
            std::env::temp_dir().join(format!("zeo-apple-layouts-{}", std::process::id())),
        );
        fs::create_dir(&scratch.0).unwrap();
        let root = scratch.0.canonicalize().unwrap();
        let clt = root.join("Library/Developer/CommandLineTools");
        let xcode = root.join("Applications/Xcode.app/Contents/Developer");
        let xcode_tools = xcode.join("Toolchains/XcodeDefault.xctoolchain");
        let clt_sdks = clt.join("SDKs");
        let make_file = |path: &Path| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, []).unwrap();
        };
        let make_sdk = |sdks: &Path| {
            let sdk = sdks.join("MacOSX27.3.sdk");
            make_file(&sdk.join("usr/include/stdlib.h"));
            make_file(&sdk.join("SDKSettings.json"));
            let alias = sdks.join("MacOSX.sdk");
            symlink(sdk.file_name().unwrap(), &alias).unwrap();
            (alias, sdk)
        };
        let (clt_sdk, canonical_sdk) = make_sdk(&clt_sdks);
        let (xcode_sdk, _) = make_sdk(&xcode.join("Platforms/MacOSX.platform/Developer/SDKs"));
        let make_probe = |tools: &Path, sdk: &Path| {
            let clang = tools.join("usr/bin/clang");
            let ld = tools.join("usr/bin/ld");
            let resource = tools.join("usr/lib/clang/21");
            let runtime = resource.join("lib/darwin/libclang_rt.osx.a");
            for path in [&clang, &ld, &resource.join("include/stddef.h"), &runtime] {
                make_file(path);
            }
            let mut probe = AppleProbe::with_test_link_paths(sdk.to_owned(), runtime);
            probe.driver.compiler = clang;
            probe.ld = ld;
            probe
        };
        let clt_probe = make_probe(&clt, &clt_sdk);
        let mut xcode_probe = make_probe(&xcode_tools, &xcode_sdk);
        assert!(clt_probe.installed_headers_at(&root, &clt, true).is_some());
        assert!(
            xcode_probe
                .installed_headers_at(&root, &xcode, true)
                .is_some()
        );

        xcode_probe.sdk = clt_sdk.clone();
        let installed = |probe: &AppleProbe| probe.installed_headers_at(&root, &xcode, true);
        let headers = installed(&xcode_probe).unwrap();
        assert!(headers.contains(
            &clt_sdk.join("usr/include/stdlib.h"),
            &canonical_sdk.join("usr/include/stdlib.h"),
        ));
        assert!(!headers.contains(
            &clt_sdk.join("usr/include/stdlib.h"),
            &root.join("custom/stdlib.h"),
        ));
        assert!(
            xcode_probe
                .installed_headers_at(&root, &clt, true)
                .is_none()
        );
        assert!(
            clt_probe
                .installed_headers_at(&root, &xcode, true)
                .is_none()
        );

        let (custom_sdk, _) = make_sdk(&clt.with_file_name("CommandLineTools-custom").join("SDKs"));
        let escaped_sdk = clt_sdks.join("MacOSX-custom.sdk");
        symlink(&custom_sdk, &escaped_sdk).unwrap();
        for sdk in [custom_sdk, escaped_sdk, clt_sdks.join("missing.sdk")] {
            xcode_probe.sdk = sdk;
            assert!(installed(&xcode_probe).is_none());
        }
        xcode_probe.sdk = clt_sdk;

        for path in [
            canonical_sdk.join("usr/include"),
            canonical_sdk.join("SDKSettings.json"),
            xcode_probe.runtime.clone(),
            xcode_probe.ld.clone(),
            xcode_probe.driver.compiler.clone(),
        ] {
            let custom = root.join("custom").join(path.file_name().unwrap());
            fs::create_dir_all(custom.parent().unwrap()).unwrap();
            fs::rename(&path, &custom).unwrap();
            symlink(&custom, &path).unwrap();
            assert!(
                installed(&xcode_probe).is_none(),
                "accepted {}",
                path.display()
            );
            fs::remove_file(&path).unwrap();
            fs::rename(custom, path).unwrap();
        }

        let developer_alias = root.join("selected-developer");
        symlink(&xcode, &developer_alias).unwrap();
        assert!(
            xcode_probe
                .installed_headers_at(&root, &developer_alias, true)
                .is_some()
        );

        let nested = root.join("Applications/Tools/Xcode.app/Contents/Developer");
        let nested_probe = make_probe(
            &nested.join("Toolchains/XcodeDefault.xctoolchain"),
            &xcode_probe.sdk,
        );
        assert!(
            nested_probe
                .installed_headers_at(&root, &nested, true)
                .is_none()
        );

        // The stock launcher must use the observed compiler, even when
        // another Clang exists in one of the developer's other bin dirs.
        make_file(&xcode.join("usr/bin/clang"));
        let clang = xcode_tools.join("usr/bin/clang");
        let cc = xcode_tools.join("usr/bin/cc");
        symlink("clang", &cc).unwrap();
        for (name, selected) in [("cc", cc), ("clang", clang.clone())] {
            xcode_probe.driver.compiler = root.join("usr/bin").join(name);
            make_file(&xcode_probe.driver.compiler);
            xcode_probe.shim_compiler = None;
            assert!(installed(&xcode_probe).is_none());
            xcode_probe.shim_compiler = Some(selected);
            assert!(installed(&xcode_probe).is_some());

            let external = root.join("custom/shim-clang");
            fs::rename(&clang, &external).unwrap();
            assert!(installed(&xcode_probe).is_none());
            symlink(&external, &clang).unwrap();
            assert!(installed(&xcode_probe).is_none());
            fs::remove_file(&clang).unwrap();
            fs::rename(external, &clang).unwrap();
        }
    }
}
