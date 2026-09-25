use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub(crate) fn run(args: &[OsString]) -> Result<(), String> {
    if args.len() > 1 || args.first().is_some_and(|arg| arg == "--help") {
        return Err("usage: zeo init [DIRECTORY]".into());
    }
    let directory = args
        .first()
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    let name = directory
        .file_name()
        .filter(|name| !name.is_empty() && *name != ".")
        .map(OsString::from)
        .or_else(|| {
            std::env::current_dir()
                .ok()
                .and_then(|path| path.file_name().map(OsString::from))
        })
        .ok_or("cannot derive a package name from the directory")?;
    let name = package_name(&name.to_string_lossy());
    if name.is_empty() {
        return Err("directory name must contain an ASCII letter or digit".into());
    }
    if directory.exists()
        && fs::read_dir(&directory)
            .map_err(|error| error.to_string())?
            .next()
            .is_some()
    {
        return Err(format!(
            "{} is not empty; choose an empty directory",
            directory.display()
        ));
    }
    let std_version = default_std_version().ok_or(format!(
        "no published std preview supports Zeo {}; update the compiler",
        env!("CARGO_PKG_VERSION")
    ))?;
    let source = directory.join("src/app");
    let math = source.join("math");
    let tests = directory.join("src/tests/smoke");
    fs::create_dir_all(&math).map_err(|error| format!("{}: {error}", math.display()))?;
    fs::create_dir_all(&tests).map_err(|error| format!("{}: {error}", tests.display()))?;
    fs::create_dir_all(directory.join("build")).map_err(|error| error.to_string())?;

    write_new(
        &directory.join("package.toml"),
        &format!(
            "manifest-version = 1\n\n[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nsource-root = \"src\"\n\n[dependencies]\nstd = {{ registry = \"zeo\", package = \"zeo-std\", version = \"{std_version}\" }}\n\n[targets.app]\nkind = \"executable\"\nroot-module = \"app\"\n\n[targets.test_smoke]\nkind = \"executable\"\nroot-module = \"tests.smoke\"\n"
        ),
    )?;
    write_new(
        &source.join("main.zeo"),
        "use app.math as math;\nuse std.console;\n\nfn main() -> i32 {\n    if math.answer() != 42 { return 1; }\n    match console.println(\"Hello from Zeo!\") {\n        Result.Ok => { return 0; }\n        Result.Err(error) => { return 2; }\n    }\n}\n",
    )?;
    write_new(
        &math.join("answer.zeo"),
        "pub fn answer() -> i32 {\n    return 42;\n}\n",
    )?;
    write_new(
        &tests.join("main.zeo"),
        "use app.math as math;\n\nfn main() -> i32 {\n    if math.answer() == 42 {\n        return 0;\n    }\n    return 1;\n}\n",
    )?;
    write_new(
        &directory.join(".gitignore"),
        "/build/\n/.zeo-cache/\n/.zeo-packages/\n",
    )?;
    write_new(
        &directory.join("README.md"),
        &format!(
            "# {name}\n\nThis Zeo package has an app, one test target, and a pinned standard library preview. Imports in a manifest build start at `src`, so `app.math` names `src/app/math`. Test targets begin with `test_`; each has a `main` that returns 0 for success.\n\nWith `zeo` and a C11 toolchain available in your shell:\n\n```sh\nzeo fetch package.toml\nzeo build package.toml -o build/app --target app --profile iteration --locked --explain\n./build/app\nzeo test package.toml --profile iteration --locked\nzeo build package.toml -o build/app-shipping --target app --profile shipping --locked\n```\n\nCommit `package.lock` so subsequent builds use the exact source content. Add `zeo-http` explicitly if the application needs HTTP; plain console applications only fetch `zeo-std` and `zeo-core`. On Windows, Zeo discovers and caches the installed x64 MSVC setup automatically in an ordinary PowerShell shell; use `build/app.exe` and `build/app-shipping.exe` for the output paths. Generated C, objects, link records, and reusable images live in `build/.zeo-cache`; `--cache-dir DIR` moves that persistent cache without moving the executable. `zeo emit-c package.toml -o build/emitted-c` writes a separate C output directory. Test executables and cache are in `build/tests`. `--explain` summarizes reuse and shows artifact paths and detailed reasons. Runtime checks remain enabled in shipping unless explicitly changed.\n"
        ),
    )?;
    println!("Created Zeo package {}", directory.display());
    Ok(())
}

fn default_std_version() -> Option<&'static str> {
    // New previews are added here with their minimum compiler version.
    const PREVIEWS: &[(&str, &str)] = &[("0.1.0", "0.2.0")];
    let compiler = crate::config::version_numbers(env!("CARGO_PKG_VERSION"))?;
    PREVIEWS.iter().rev().find_map(|(version, minimum)| {
        (crate::config::version_numbers(minimum)? <= compiler).then_some(*version)
    })
}

fn package_name(name: &str) -> String {
    let mut result = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            result.push(ch.to_ascii_lowercase());
        } else if (ch == '-' || ch == '_' || ch.is_ascii_whitespace())
            && !result.ends_with('-')
            && !result.is_empty()
        {
            result.push('-');
        }
    }
    result.trim_end_matches('-').to_owned()
}

fn write_new(path: &Path, contents: &str) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    file.write_all(contents.as_bytes())
        .map_err(|error| format!("{}: {error}", path.display()))
}
