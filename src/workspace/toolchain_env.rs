use std::ffi::OsString;

#[cfg(windows)]
use std::path::{Path, PathBuf};

#[cfg(windows)]
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct MsvcEnvironment {
    schema: u32,
    installation: PathBuf,
    pub(crate) compiler: PathBuf,
    path_entries: Vec<PathBuf>,
    include: String,
    lib: String,
    libpath: String,
}

#[cfg(windows)]
impl MsvcEnvironment {
    pub(crate) fn value(&self, name: &str) -> Option<OsString> {
        match name {
            "PATH" => {
                let mut paths = self.path_entries.clone();
                paths.extend(std::env::split_paths(
                    &std::env::var_os("PATH").unwrap_or_default(),
                ));
                std::env::join_paths(paths).ok()
            }
            "INCLUDE" => Some(self.include.clone().into()),
            "LIB" => Some(self.lib.clone().into()),
            "LIBPATH" => Some(self.libpath.clone().into()),
            _ => None,
        }
    }

    pub(crate) fn apply(&self, command: &mut std::process::Command) {
        for name in ["PATH", "INCLUDE", "LIB", "LIBPATH"] {
            if let Some(value) = self.value(name) {
                command.env(name, value);
            }
        }
    }

    fn valid(&self) -> bool {
        self.schema == 1
            && self.installation.is_dir()
            && self.compiler.is_file()
            && self
                .compiler
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("cl.exe"))
            && self.compiler.parent().is_some_and(|bin| {
                ["c1.dll", "c2.dll", "link.exe", "lib.exe"]
                    .into_iter()
                    .all(|name| bin.join(name).is_file())
            })
            && self.path_entries.iter().all(|path| path.is_dir())
            && [self.include.as_str(), self.lib.as_str()]
                .into_iter()
                .all(|value| {
                    !value.is_empty() && std::env::split_paths(value).all(|path| path.is_dir())
                })
    }
}

#[cfg(windows)]
pub(crate) fn msvc() -> Result<MsvcEnvironment, String> {
    let cache = cache_path()?;
    if let Ok(bytes) = std::fs::read(&cache)
        && let Ok(environment) = serde_json::from_slice::<MsvcEnvironment>(&bytes)
        && environment.valid()
    {
        return Ok(environment);
    }
    let installation = visual_studio_installation()?;
    let launch = installation.join("Common7/Tools/Launch-VsDevShell.ps1");
    if !launch.is_file() {
        return Err(format!(
            "{} is missing; repair Visual Studio C++ Build Tools",
            launch.display()
        ));
    }
    let script = r#"$ErrorActionPreference = 'Stop'; [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); & $env:ZEO_VS_LAUNCH -Arch amd64 -HostArch amd64 -SkipAutomaticLocation | Out-Null; [pscustomobject]@{ path=$env:PATH; include=$env:INCLUDE; lib=$env:LIB; libpath=$env:LIBPATH } | ConvertTo-Json -Compress"#;
    let output = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        .env("ZEO_VS_LAUNCH", &launch)
        .output()
        .map_err(|error| format!("cannot start Visual Studio environment: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cannot initialize Visual Studio C++ Build Tools: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    #[derive(serde::Deserialize)]
    struct Captured {
        path: String,
        include: String,
        lib: String,
        libpath: String,
    }
    let captured: Captured = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("cannot read Visual Studio environment: {error}"))?;
    let original: Vec<_> =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    let discovered: Vec<_> = std::env::split_paths(&OsString::from(&captured.path)).collect();
    let compiler = discovered
        .iter()
        .map(|directory| directory.join("cl.exe"))
        .find(|path| path.is_file())
        .ok_or("Visual Studio environment did not provide cl.exe")?;
    let path_entries = discovered
        .into_iter()
        .filter(|path| !original.iter().any(|old| old == path))
        .collect();
    let environment = MsvcEnvironment {
        schema: 1,
        installation,
        compiler,
        path_entries,
        include: captured.include,
        lib: captured.lib,
        libpath: captured.libpath,
    };
    if !environment.valid() {
        return Err(
            "Visual Studio environment has missing compiler, header, or library paths".into(),
        );
    }
    if let Some(parent) = cache.parent()
        && std::fs::create_dir_all(parent).is_ok()
        && let Ok(bytes) = serde_json::to_vec(&environment)
    {
        let _ = std::fs::write(&cache, bytes);
    }
    Ok(environment)
}

#[cfg(windows)]
fn cache_path() -> Result<PathBuf, String> {
    let root = std::env::var_os("ZEO_TOOLCHAIN_CACHE_DIR")
        .or_else(|| std::env::var_os("LOCALAPPDATA"))
        .ok_or("LOCALAPPDATA is unavailable; set ZEO_TOOLCHAIN_CACHE_DIR")?;
    let root = Path::new(&root);
    Ok(if std::env::var_os("ZEO_TOOLCHAIN_CACHE_DIR").is_some() {
        root.join("msvc-x64.json")
    } else {
        root.join("Zeo/toolchains/msvc-x64.json")
    })
}

#[cfg(windows)]
fn visual_studio_installation() -> Result<PathBuf, String> {
    use std::process::Command;
    let program_files = std::env::var_os("ProgramFiles(x86)")
        .ok_or("ProgramFiles(x86) is unavailable; install Visual Studio C++ Build Tools")?;
    let vswhere =
        PathBuf::from(program_files).join("Microsoft Visual Studio/Installer/vswhere.exe");
    if !vswhere.is_file() {
        return Err("Visual Studio installer discovery is unavailable; install Visual Studio C++ Build Tools with the x64 C++ toolchain".into());
    }
    let output = Command::new(&vswhere)
        .args([
            "-latest",
            "-products",
            "*",
            "-requires",
            "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
            "-property",
            "installationPath",
        ])
        .output()
        .map_err(|error| format!("cannot run {}: {error}", vswhere.display()))?;
    let installation = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !output.status.success() || installation.is_empty() {
        return Err("No installed x64 MSVC toolchain found; install Visual Studio C++ Build Tools with the Desktop development with C++ workload and Windows SDK".into());
    }
    Ok(PathBuf::from(installation))
}

pub(crate) fn run(args: &[OsString]) -> Result<(), String> {
    if args.len() != 1 || args[0] != "powershell" {
        return Err("usage: zeo env powershell".into());
    }
    #[cfg(windows)]
    {
        powershell()
    }
    #[cfg(not(windows))]
    {
        Err("zeo env powershell is available on Windows; configure CC or install cc on this platform".into())
    }
}

#[cfg(windows)]
fn powershell() -> Result<(), String> {
    let launch = visual_studio_installation()?.join("Common7/Tools/Launch-VsDevShell.ps1");
    if !launch.is_file() {
        return Err(format!(
            "{} is missing; repair the Visual Studio C++ Build Tools installation",
            launch.display()
        ));
    }
    let quoted = launch.to_string_lossy().replace('\'', "''");
    println!("& '{quoted}' -Arch amd64 -HostArch amd64 -SkipAutomaticLocation | Out-Null");
    Ok(())
}
