use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Toolchain {
    compiler: OsString,
    msvc: bool,
    profile: crate::config::Profile,
    floating: bool,
}

impl Toolchain {
    pub fn new(profile: &crate::config::Profile, floating: bool) -> Result<Self, String> {
        let compiler = std::env::var_os("CC")
            .unwrap_or_else(|| if cfg!(windows) { "cl" } else { "cc" }.into());
        if compiler.is_empty() {
            return Err(
                "CC must name a C compiler executable; omit CC to use the platform default".into(),
            );
        }
        let compiler = resolve(&compiler)
            .map(|p| p.into_os_string())
            .unwrap_or(compiler);
        let stem = Path::new(&compiler)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let msvc = matches!(stem.as_str(), "cl" | "clang-cl");
        Ok(Self {
            compiler,
            msvc,
            profile: profile.clone(),
            floating,
        })
    }
    pub fn separate_debug(&self) -> bool {
        self.msvc && self.profile.debug_info
    }
    pub fn fingerprint(&self) -> Result<Option<String>, String> {
        // Reuse is enabled only for the validated native MSVC layout. Unknown
        // drivers/wrappers remain usable but never share native cached artifacts.
        if !cfg!(windows) || !self.msvc || !Path::new(&self.compiler).is_file() {
            return Ok(None);
        }
        for option in ["CL", "_CL_"] {
            if std::env::var_os(option).is_some_and(|value| !value.is_empty()) {
                return Err(format!(
                    "unset {option}; ambient compiler flags are not supported by controlled Chalk builds"
                ));
            }
        }
        let bin = Path::new(&self.compiler).parent().unwrap();
        if !["cl.exe", "c1.dll", "c2.dll", "link.exe"]
            .iter()
            .all(|name| bin.join(name).is_file())
        {
            return Ok(None);
        }
        if Path::new(&self.compiler)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase()
            != "cl.exe"
        {
            return Ok(None);
        }
        let mut roots = vec![bin.to_owned()];
        for variable in ["INCLUDE", "LIB"] {
            let Some(value) = std::env::var_os(variable).filter(|v| !v.is_empty()) else {
                return Ok(None);
            };
            for path in std::env::split_paths(&value) {
                if !path.is_dir() {
                    return Ok(None);
                }
                roots.push(path);
            }
        }
        if let Some(windows) = std::env::var_os("SystemRoot") {
            for dll in [
                "ucrtbase.dll",
                "vcruntime140.dll",
                "vcruntime140_1.dll",
                "msvcp140.dll",
            ] {
                let path = Path::new(&windows).join("System32").join(dll);
                if path.exists() {
                    roots.push(path);
                }
            }
        }
        let snapshot = crate::fingerprint::trees(&roots)?;
        let environment: std::collections::BTreeMap<_, _> = std::env::vars_os()
            .map(|(key, value)| (format!("{key:?}"), format!("{value:?}")))
            .collect();
        let bytes = serde_json::to_vec(&(
            "native-msvc-toolchain-v1",
            &self.compiler.to_string_lossy(),
            snapshot,
            environment,
            self.floating,
        ))
        .map_err(|e| e.to_string())?;
        Ok(Some(crate::fingerprint::bytes(&bytes)))
    }
    pub fn compile(&self, source: &Path, object: &Path) -> Result<(), String> {
        let mut command = Command::new(&self.compiler);
        if self.msvc {
            command
                .args(["/nologo", "/std:c11", "/TC", "/c"])
                .arg(if self.profile.optimized { "/O2" } else { "/Od" })
                .arg(path_option("/Fo", object));
            if self.floating {
                command.arg("/fp:strict");
            }
            if self.profile.debug_info {
                command.arg("/Z7");
            }
            if self.profile.lto {
                command.arg("/GL");
            }
        } else {
            command
                .args(["-std=c11", "-pedantic-errors", "-c"])
                .arg(if self.profile.name == "shipping" {
                    "-O3"
                } else if self.profile.optimized {
                    "-O2"
                } else {
                    "-O0"
                })
                .arg("-o")
                .arg(object);
            if self.floating {
                command.args([
                    "-ffp-contract=off",
                    "-frounding-math",
                    "-fexcess-precision=standard",
                ]);
            }
            if self.profile.debug_info {
                command.arg("-g");
            }
            if self.profile.lto {
                command.arg("-flto");
            }
        }
        command.arg(source);
        command.current_dir(
            object
                .parent()
                .ok_or("object requires an output directory")?,
        );
        self.run(command)
    }
    pub fn link(&self, objects: &[PathBuf], executable: &Path, debug: &Path) -> Result<(), String> {
        let mut command = Command::new(&self.compiler);
        if self.msvc {
            command.arg("/nologo").arg(path_option("/Fe", executable));
        } else {
            command.arg("-o").arg(executable);
        }
        command.args(objects);
        if self.floating && !self.msvc {
            command.arg("-lm");
        }
        if self.msvc {
            command.args(["/link", "/INCREMENTAL:NO"]);
            if self.profile.lto {
                command.arg("/LTCG");
            }
            if self.profile.debug_info {
                command
                    .arg("/DEBUG:FULL")
                    .arg(path_option("/PDB:", &executable.with_extension("pdb")))
                    .arg(path_option("/PDBALTPATH:", debug));
            }
        } else if self.profile.lto {
            command.arg("-flto");
        }
        command.current_dir(
            executable
                .parent()
                .ok_or("executable requires an output directory")?,
        );
        self.run(command)
    }
    fn run(&self, mut command: Command) -> Result<(), String> {
        let result = command.output().map_err(|error| format!("cannot run C compiler '{}': {error}. Set CC to a C11 compiler executable (cl/clang-cl or a GCC/Clang-compatible driver); for MSVC, use a Developer Command Prompt", self.compiler.to_string_lossy()))?;
        if !result.status.success() {
            return Err(format!(
                "C compiler '{}' failed ({}):\n{}{}",
                self.compiler.to_string_lossy(),
                result.status,
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        Ok(())
    }
}

fn resolve(program: &std::ffi::OsStr) -> Option<PathBuf> {
    if Path::new(program).is_file() {
        return std::path::absolute(program).ok();
    }
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|directory| directory.join(program))
        .flat_map(|path| {
            [
                path.clone(),
                path.with_extension(std::env::consts::EXE_EXTENSION),
            ]
        })
        .find(|path| path.is_file())
        .and_then(|path| std::path::absolute(path).ok())
}

fn path_option(option: &str, path: &Path) -> OsString {
    let mut argument = OsString::from(option);
    argument.push(path);
    argument
}
