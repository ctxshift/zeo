use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub(crate) fn run(args: &[OsString]) -> Result<(), String> {
    const USAGE: &str = "usage: zeo init [DIRECTORY] [--template wasi-command|wasi-http-command]";
    if args.first().is_some_and(|arg| arg == "--help") {
        return Err(USAGE.into());
    }
    let mut directory_arg = None;
    let mut template = None;
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--template" {
            index += 1;
            if template.is_some() {
                return Err(USAGE.into());
            }
            template = match args.get(index) {
                Some(arg) if arg == "wasi-command" => Some("wasi-command"),
                Some(arg) if arg == "wasi-http-command" => Some("wasi-http-command"),
                _ => return Err(USAGE.into()),
            };
        } else if directory_arg.replace(&args[index]).is_some() {
            return Err(USAGE.into());
        }
        index += 1;
    }
    let directory = directory_arg.map_or_else(|| PathBuf::from("."), PathBuf::from);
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
    if template == Some("wasi-command") {
        write_wasi_command(&directory, &name)?;
        println!("Created Zeo package {}", directory.display());
        return Ok(());
    }
    if template == Some("wasi-http-command") {
        write_wasi_http_command(&directory, &name)?;
        println!("Created Zeo package {}", directory.display());
        return Ok(());
    }
    let native_std_version = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "0.2.7"
    } else {
        "0.2.6"
    };
    let std_version = compatible_std_version(native_std_version).ok_or(format!(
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
        "use app.math as math;\nuse std;\n\nfn main() -> i32 {\n    if math.answer() != 42 {\n        return 1;\n    }\n    match std.console.println(\"Hello from Zeo!\") {\n        Result.Ok => { return 0; }\n        Result.Err(error) => { return 2; }\n    }\n}\n",
    )?;
    write_new(
        &math.join("answer.zeo"),
        "pub fn answer() -> i32 {\n    return 42;\n}\n",
    )?;
    write_new(
        &tests.join("main.zeo"),
        "use app.math as math;\nuse std;\n\ntest \"answer is 42\" {\n    try std.testing.expect(math.answer() == 42);\n}\n",
    )?;
    write_new(
        &directory.join(".gitignore"),
        "/build/\n/.zeo-cache/\n/.zeo-packages/\n",
    )?;
    let (fetch, explicit_fetch) = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        (
            "# For a staged zeo-std 0.2.7, set REGISTRY_URL to the mirror serving it.\n# After publication, use zeo fetch.\nzeo fetch --registry-url \"$REGISTRY_URL\"",
            "zeo fetch package.toml --registry-url \"$REGISTRY_URL\"",
        )
    } else {
        ("zeo fetch", "zeo fetch package.toml")
    };
    write_new(
        &directory.join("README.md"),
        &format!(
            "# {name}\n\nThis Zeo package has an app, one named test target, and a pinned standard library preview. Imports in a manifest build start at `src`, so `app.math` names `src/app/math`. Test targets begin with `test_`; their named test declarations run through `zeo test`.\n\nWith `zeo` installed:\n\n```sh\n{fetch}\nzeo check package.toml --target app --locked\nzeo build --locked --explain\n./build/app\nzeo test --profile iteration --locked\nzeo build -o build/app-shipping --profile shipping --locked\n```\n\nThe explicit form `{explicit_fetch}` also works. Commit `package.lock` so subsequent builds use the exact source content. Add `zeo-http` explicitly if the application needs HTTP; plain console applications only fetch `zeo-std` and `zeo-core`. On Windows, Zeo discovers and caches the installed x64 MSVC setup automatically in an ordinary PowerShell shell; use `build/app.exe` and `build/app-shipping.exe` for the output paths. Generated C, objects, link records, and reusable images live in `build/.zeo-cache`; `--cache-dir DIR` moves that persistent cache without moving the executable. `zeo emit-c package.toml -o build/emitted-c` writes a separate C output directory. Test executables and cache are in `build/tests`. `--explain` summarizes reuse and shows artifact paths and detailed reasons. Runtime checks remain enabled in shipping unless explicitly changed.\n"
        ),
    )?;
    println!("Created Zeo package {}", directory.display());
    Ok(())
}

fn write_wasi_command(directory: &Path, name: &str) -> Result<(), String> {
    let std_version = compatible_std_version("0.2.4").ok_or(format!(
        "no published std preview supports Zeo {}; update the compiler",
        env!("CARGO_PKG_VERSION")
    ))?;
    let source = directory.join("src/app");
    fs::create_dir_all(&source).map_err(|error| format!("{}: {error}", source.display()))?;
    write_new(
        &directory.join("package.toml"),
        &format!(
            "manifest-version = 1\n\n[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nsource-root = \"src\"\n\n[dependencies]\nstd = {{ registry = \"zeo\", package = \"zeo-std\", version = \"{std_version}\" }}\n\n[targets.app]\nkind = \"component\"\nroot-module = \"app\"\nworld = \"wasi:cli/command@0.3.1\"\n"
        ),
    )?;
    write_new(
        &source.join("main.zeo"),
        "use std;\n\nfn main() -> i32 {\n    match std.console.println(\"Hello from Zeo WASI!\") {\n        Result.Ok => { return 0; }\n        Result.Err(_) => { return 1; }\n    }\n}\n\ntest \"command smoke\" {\n    try std.testing.expect(true);\n}\n",
    )?;
    write_new(
        &directory.join(".gitignore"),
        "/build/\n/.zeo-cache/\n/.zeo-packages/\n",
    )?;
    write_new(
        &directory.join("README.md"),
        &format!(
            "# {name}\n\nThis component targets `wasi:cli/command@0.3.1` and pins the Zeo std {std_version} preview. Install Zeo and run:\n\n```sh\nzeo setup wasm\nzeo fetch\nzeo run --locked\nzeo test --locked\nzeo build --profile shipping --locked\nzeo component inspect\n```\n\nThe explicit form `zeo fetch package.toml` also works. The component is written to `build/app.wasm`. Commit `package.lock` to keep package content fixed. The host grants no directories, environment values, or network access by default; add `--allow-dir PATH`, `--allow-env NAME=VALUE`, or `--allow-net all` to `zeo run` or `zeo test` when the program needs them. The first-party packages live in a private GitHub repository during preview; `gh auth login` needs read access to `ctxshift/zeo-stdlib`, or pass `--github-repo OWNER/REPO` to `zeo fetch` for a mirror.\n"
        ),
    )?;
    Ok(())
}

fn write_wasi_http_command(directory: &Path, name: &str) -> Result<(), String> {
    let source = directory.join("src/app");
    let tests = directory.join("tests/src/app");
    fs::create_dir_all(&source).map_err(|error| format!("{}: {error}", source.display()))?;
    fs::create_dir_all(&tests).map_err(|error| format!("{}: {error}", tests.display()))?;
    write_new(
        &directory.join("package.toml"),
        &format!(
            "manifest-version = 1\n\n[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nsource-root = \"src\"\n\n[dependencies]\nstd = {{ registry = \"zeo\", package = \"zeo-std\", version = \"0.2.4\" }}\nhttp = {{ registry = \"zeo\", package = \"zeo-http\", version = \"0.2.5\" }}\n\n[targets.app]\nkind = \"component\"\nroot-module = \"app\"\nworld = \"zeo:http/command@0.3.1\"\nwit-bindings = \"native\"\n"
        ),
    )?;
    write_new(
        &directory.join("tests/package.toml"),
        &format!(
            "manifest-version = 1\n\n[package]\nname = \"{name}-tests\"\nversion = \"0.1.0\"\nsource-root = \"src\"\n\n[dependencies]\nstd = {{ registry = \"zeo\", package = \"zeo-std\", version = \"0.2.4\" }}\n\n[targets.app]\nkind = \"component\"\nroot-module = \"app\"\nworld = \"wasi:cli/command@0.3.1\"\n"
        ),
    )?;
    write_new(
        &source.join("main.zeo"),
        r#"use std;
use http.client as client;

fn fetch(url: Text) -> i32 {
    match client.get(client.open(), url, 5000) {
        Result.Err(_) => { return 1; }
        Result.Ok(opened) => {
            var response = move opened;
            const status = response.status;
            var storage: [u8; 4096] = [0; 4096];
            var allocator = std.mem.fixed(&mut storage);
            defer std.mem.end(move allocator);
            var buffer = std.mem.allocate_or_panic(&mut allocator, 4096, 0);
            defer std.mem.release(move buffer);
            var failed = false;
            while true {
                match client.read_some(&mut response, &mut buffer) {
                    Result.Err(_) => {
                        failed = true;
                        break;
                    }
                    Result.Ok(count) => {
                        if count == 0 {
                            break;
                        }
                    }
                }
            }
            match client.close(move response) {
                Result.Err(_) => { return 3; }
                Result.Ok => {
                }
            }
            if failed {
                return 2;
            }
            if status != 200 {
                return 4;
            }
            _ = std.console.println("HTTP 200 OK");
            return 0;
        }
    }
}

export C fn http_command_main() -> i32 {
    var storage: [u8; 2048] = [0; 2048];
    var allocator = std.mem.fixed(&mut storage);
    defer std.mem.end(move allocator);
    var buffer = std.mem.allocate_or_panic(&mut allocator, 2048, 0);
    defer std.mem.release(move buffer);
    match std.process.argument_count() {
        Result.Err(_) => { return 5; }
        Result.Ok(count) => {
            if count != 2 {
                _ = std.console.eprintln("usage: app URL");
                return 6;
            }
        }
    }
    match std.process.argument(1, &mut buffer) {
        Result.Err(_) => { return 7; }
        Result.Ok(value) => {
            match value {
                Option.None => { return 8; }
                Option.Some(url) => { return fetch(url); }
            }
        }
    }
}
"#,
    )?;
    write_new(
        &tests.join("main.zeo"),
        "use std;\n\ntest \"std text is available in the guest\" {\n    try std.testing.expect(std.text.len(\"ready\") == 5);\n}\n",
    )?;
    write_new(
        &directory.join(".gitignore"),
        "/build/\n/.zeo-cache/\n/.zeo-packages/\n/tests/build/\n/tests/.zeo-cache/\n/tests/.zeo-packages/\n",
    )?;
    write_new(
        &directory.join("README.md"),
        &format!(
            "# {name}\n\nThis Zeo-only HTTP command uses the private std 0.2.4 and HTTP 0.2.5 previews and the WASI 0.3.1 HTTP client world. Install Zeo, then run:\n\n```sh\nzeo setup wasm\nzeo fetch\nzeo fetch tests/package.toml\nzeo check --locked\nzeo test --locked\nzeo build --locked\n```\n\nThe explicit form `zeo fetch package.toml` also works. Start a local server in another shell with `python -m http.server 8000`, then run `zeo run --locked --allow-net all -- http://127.0.0.1:8000/`. The command accepts one URL, streams the response to completion, closes it, and succeeds for HTTP 200. Network access is denied unless granted. The generated project contains no C adapter; `zeo-http` owns the WASI command callback. The named guest smoke test has its own manifest because the HTTP world and CLI test world require different native sources. Commit both `package.lock` files for reproducible builds. During the private preview, `gh auth login` needs read access to `ctxshift/zeo-stdlib`.\n"
        ),
    )?;
    Ok(())
}

fn compatible_std_version(version: &'static str) -> Option<&'static str> {
    let compiler = crate::config::version_numbers(env!("CARGO_PKG_VERSION"))?;
    (compiler >= crate::config::version_numbers("0.2.0")?).then_some(version)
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
