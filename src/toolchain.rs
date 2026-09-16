use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

mod response;
#[cfg(test)]
mod tests;

pub struct Toolchain {
    kind: crate::config::ArtifactKind,
    compiler: OsString,
    msvc: bool,
    profile: crate::config::Profile,
    floating: bool,
    threads: bool,
}

impl Toolchain {
    pub fn new(
        profile: &crate::config::Profile,
        floating: bool,
        threads: bool,
        kind: crate::config::ArtifactKind,
    ) -> Result<Self, String> {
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
            kind,
            compiler,
            msvc,
            profile: profile.clone(),
            floating,
            threads,
        })
    }
    pub fn separate_debug(&self) -> bool {
        self.msvc
            && self.profile.debug_info
            && self.kind != crate::config::ArtifactKind::StaticLibrary
    }
    pub fn import_library(&self) -> bool {
        self.msvc && self.kind == crate::config::ArtifactKind::SharedLibrary
    }
    pub fn fingerprint(&self) -> Result<Option<String>, String> {
        let _phase = crate::metrics::phase("toolchain_identity");
        // Reuse is enabled only for the validated native MSVC layout. Unknown
        // drivers/wrappers remain usable but never share native cached artifacts.
        if !cfg!(windows) || !self.msvc || !Path::new(&self.compiler).is_file() {
            return Ok(None);
        }
        for option in ["CL", "_CL_"] {
            if std::env::var_os(option).is_some_and(|value| !value.is_empty()) {
                return Err(format!(
                    "unset {option}; ambient compiler flags are not supported by controlled Zeo builds"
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
            self.threads,
        ))
        .map_err(|e| e.to_string())?;
        Ok(Some(crate::fingerprint::bytes(&bytes)))
    }
    pub fn compile(&self, source: &Path, object: &Path) -> Result<(), String> {
        let _phase = crate::metrics::phase("native_compile");
        crate::metrics::count("compiled_objects", 1);
        let mut command = self.compile_command(object);
        command.arg(source);
        command.current_dir(
            object
                .parent()
                .ok_or("object requires an output directory")?,
        );
        self.run(response::prepare(
            command,
            &object.with_extension("rsp"),
            self.msvc,
        )?)
    }

    pub fn compile_many(&self, inputs: &[(PathBuf, PathBuf)]) -> Result<(), String> {
        let Some((_, first)) = inputs.first() else {
            return Ok(());
        };
        let directory = first
            .parent()
            .ok_or("object requires an output directory")?;
        let cl = Path::new(&self.compiler)
            .file_stem()
            .is_some_and(|name| name.eq_ignore_ascii_case("cl"));
        let mut outputs = std::collections::HashSet::new();
        let batch = cl
            && inputs.len() > 1
            && inputs.iter().all(|(source, object)| {
                object.parent() == Some(directory)
                    && source.file_stem() == object.file_stem()
                    && object.extension().is_some_and(|ext| ext == "obj")
                    && outputs.insert(object)
            });
        if !batch {
            for (source, object) in inputs {
                self.compile(source, object)?;
            }
            return Ok(());
        }
        let _phase = crate::metrics::phase("native_compile");
        crate::metrics::count("compiled_objects", inputs.len() as u64);
        let mut output = directory.as_os_str().to_owned();
        output.push(std::path::MAIN_SEPARATOR_STR);
        let mut command = self.compile_command(Path::new(&output));
        let jobs = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(8);
        command
            .arg(format!("/MP{jobs}"))
            .args(inputs.iter().map(|(source, _)| source));
        command.current_dir(directory);
        self.run(response::prepare(
            command,
            &directory.join("compile.rsp"),
            true,
        )?)
    }

    fn compile_command(&self, object: &Path) -> Command {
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
            if self.kind == crate::config::ArtifactKind::SharedLibrary {
                command.args(["-fPIC", "-fvisibility=hidden"]);
            }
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
        if self.threads && !self.msvc {
            command.arg("-pthread");
        }
        command
    }
    pub fn link(&self, objects: &[PathBuf], executable: &Path, debug: &Path) -> Result<(), String> {
        let _phase = crate::metrics::phase("native_link");
        crate::metrics::count("links", 1);
        if self.kind == crate::config::ArtifactKind::StaticLibrary {
            let mut command = if self.msvc {
                Command::new(Path::new(&self.compiler).with_file_name("lib.exe"))
            } else {
                Command::new(std::env::var_os("AR").unwrap_or_else(|| "ar".into()))
            };
            if self.msvc {
                command.arg("/NOLOGO").arg(path_option("/OUT:", executable));
            } else {
                command.arg("rcs").arg(executable);
            }
            command.args(objects);
            return self.run(response::prepare(
                command,
                &executable.with_extension("rsp"),
                self.msvc,
            )?);
        }
        let mut command = Command::new(&self.compiler);
        if self.msvc {
            command.arg("/nologo").arg(path_option("/Fe", executable));
        } else {
            command.arg("-o").arg(executable);
        }
        command.args(objects);
        if self.threads && !self.msvc {
            command.arg("-pthread");
        }
        if self.kind == crate::config::ArtifactKind::SharedLibrary && !self.msvc {
            command.arg("-shared").arg("-Wl,-z,defs");
        }
        if self.floating && !self.msvc {
            command.arg("-lm");
        }
        if self.msvc {
            command.args(["/link", "/INCREMENTAL:NO"]);
            if self.kind == crate::config::ArtifactKind::SharedLibrary {
                command
                    .arg("/DLL")
                    .arg(path_option("/IMPLIB:", &executable.with_extension("lib")));
            }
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
        self.run(response::prepare(
            command,
            &executable.with_extension("rsp"),
            self.msvc,
        )?)
    }
    fn run(&self, mut command: Command) -> Result<(), String> {
        let program = command.get_program().to_string_lossy().into_owned();
        let role = if command.get_program() == self.compiler {
            "C compiler"
        } else {
            "native archive tool"
        };
        let result = command.output().map_err(|error| format!("cannot run {role} '{program}': {error}. Set CC to a C11 compiler executable (cl/clang-cl or a GCC/Clang-compatible driver); for MSVC, use a Developer Command Prompt"))?;
        if !result.status.success() {
            return Err(format!(
                "{role} '{program}' failed ({}):\n{}{}",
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
