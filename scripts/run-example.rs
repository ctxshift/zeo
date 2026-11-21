use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

fn run_in(directory: &Path, source: &Path) -> io::Result<ExitStatus> {
    // Cargo places this helper in <profile>/examples beside the compiler's directory.
    let helper = env::current_exe()?;
    let profile_dir = helper.parent().and_then(Path::parent).ok_or_else(|| {
        io::Error::other("could not locate the compiler beside the Cargo example")
    })?;
    let compiler = profile_dir.join(format!("zeo{}", env::consts::EXE_SUFFIX));
    let program = directory.join(format!("program{}", env::consts::EXE_SUFFIX));
    let build = Command::new(compiler)
        .arg("build")
        .arg(source)
        .arg("-o")
        .arg(&program)
        .arg("--profile")
        .arg(env::var_os("usage_profile").unwrap_or_else(|| "debug".into()))
        .args(["--runtime-checks", "on"])
        .status()?;
    if build.success() {
        Command::new(program).status()
    } else {
        Ok(build)
    }
}

fn main() -> io::Result<()> {
    let source = PathBuf::from(
        env::var_os("usage_file").ok_or_else(|| io::Error::other("expected a Zeo source file"))?,
    );
    if !source.is_file() {
        return Err(io::Error::other(format!(
            "expected a Zeo source file: {}",
            source.display()
        )));
    }
    let directory = create_run_directory()?;
    let status = run_in(&directory, &source);
    fs::remove_dir_all(directory)?;
    let status = status?;
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        std::process::exit(
            status
                .code()
                .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)),
        );
    }
    #[cfg(not(unix))]
    std::process::exit(status.code().unwrap_or(1));
}

fn create_run_directory() -> io::Result<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("build/example");
    fs::create_dir_all(&root)?;
    let mut attempt = 0;
    loop {
        let directory = root.join(format!("{}-{attempt}", std::process::id()));
        match fs::create_dir(&directory) {
            Ok(()) => return Ok(directory),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => attempt += 1,
            Err(error) => return Err(error),
        }
    }
}
