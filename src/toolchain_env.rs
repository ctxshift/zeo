use std::ffi::OsString;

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
    use std::path::PathBuf;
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
    let launch = PathBuf::from(installation).join("Common7/Tools/Launch-VsDevShell.ps1");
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
