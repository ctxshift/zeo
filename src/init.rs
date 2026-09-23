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
    let source = directory.join("src/app");
    let math = source.join("math");
    fs::create_dir_all(&math).map_err(|error| format!("{}: {error}", math.display()))?;
    fs::create_dir_all(directory.join("build")).map_err(|error| error.to_string())?;

    write_new(
        &directory.join("package.toml"),
        &format!(
            "manifest-version = 1\n\n[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nsource-root = \"src\"\n\n[targets.app]\nkind = \"executable\"\nroot-module = \"app\"\n"
        ),
    )?;
    write_new(
        &source.join("main.zeo"),
        "use app.math as math;\n\nfn main() -> i32 {\n    if math.answer() == 42 {\n        return 0;\n    }\n    return 1;\n}\n",
    )?;
    write_new(
        &math.join("answer.zeo"),
        "pub fn answer() -> i32 {\n    return 42;\n}\n",
    )?;
    write_new(
        &directory.join(".gitignore"),
        "/build/\n/.zeo-cache/\n/.zeo-packages/\n",
    )?;
    write_new(
        &directory.join("README.md"),
        &format!(
            "# {name}\n\nThis Zeo package has one executable target. Imports in a manifest build start at `src`, so `app.math` names `src/app/math`.\n\nWith `zeo` and a C11 toolchain available in your shell:\n\n```sh\nzeo build package.toml -o build/app --target app --profile iteration\n./build/app\nzeo build package.toml -o build/app-shipping --target app --profile shipping\n```\n\nOn Windows, use `build/app.exe` and `build/app-shipping.exe` for the output paths. Both programs exit 0 on success. The build cache lives in `build/.zeo-cache`. Runtime checks remain enabled in shipping unless explicitly changed.\n"
        ),
    )?;
    println!("Created Zeo package {}", directory.display());
    Ok(())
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
