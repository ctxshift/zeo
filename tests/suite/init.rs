use crate::common;
use common::Workspace;
#[test]
fn initializes_standalone_project_with_compatible_std() {
    let trial = Workspace::new("zeo-init-test");
    let package = trial.0.join("Fresh Project");
    let init = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["init", "Fresh Project"])
        .output()
        .unwrap();
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let formatted = common::zeo_bin()
        .current_dir(&package)
        .args(["fmt", "--check"])
        .output()
        .unwrap();
    assert!(
        formatted.status.success(),
        "{}{}",
        String::from_utf8_lossy(&formatted.stdout),
        String::from_utf8_lossy(&formatted.stderr)
    );

    let manifest = std::fs::read_to_string(package.join("package.toml")).unwrap();
    assert!(manifest.contains("name = \"fresh-project\""));
    let version = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "0.2.7"
    } else {
        "0.2.6"
    };
    assert!(manifest.contains(&format!(
        "std = {{ registry = \"zeo\", package = \"zeo-std\", version = \"{version}\" }}"
    )));
    assert!(
        std::fs::read_to_string(package.join("src/app/main.zeo"))
            .unwrap()
            .contains("use std;")
    );
    assert!(
        std::fs::read_to_string(package.join(".gitignore"))
            .unwrap()
            .contains("/build/")
    );

    let readme = std::fs::read_to_string(package.join("README.md")).unwrap();
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        assert!(readme.contains("zeo fetch --registry-url \"$REGISTRY_URL\"\n"));
        assert!(readme.contains("`zeo fetch package.toml --registry-url \"$REGISTRY_URL\"`"));
    } else {
        assert!(readme.contains("zeo fetch\n"));
        assert!(readme.contains("`zeo fetch package.toml`"));
    }
    assert!(readme.contains("zeo check package.toml --target app --locked"));
}

#[test]
fn fetch_uses_the_current_manifest_and_accepts_an_explicit_path() {
    let trial = Workspace::new("zeo-init-test");
    let missing = common::zeo_bin()
        .current_dir(&trial.0)
        .arg("fetch")
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("no package.toml"));

    let nested = trial.0.join("nested");
    std::fs::create_dir(&nested).unwrap();
    std::fs::create_dir(nested.join("src")).unwrap();
    std::fs::write(
        nested.join("package.toml"),
        "manifest-version = 1\n[package]\nname = 'fetch-test'\nversion = '0.1.0'\nsource-root = 'src'\n",
    )
    .unwrap();
    let default = common::zeo_bin()
        .current_dir(&nested)
        .args(["fetch", "--package-cache", "cache"])
        .output()
        .unwrap();
    assert!(
        default.status.success(),
        "{}",
        String::from_utf8_lossy(&default.stderr)
    );
    assert!(nested.join("package.lock").is_file());

    let explicit = common::zeo_bin()
        .current_dir(&trial.0)
        .arg("fetch")
        .arg(nested.join("package.toml"))
        .output()
        .unwrap();
    assert!(
        explicit.status.success(),
        "{}",
        String::from_utf8_lossy(&explicit.stderr)
    );
}

#[test]
fn does_not_overwrite_an_existing_project() {
    let trial = Workspace::new("zeo-init-test");
    let package = trial.0.join("existing");
    std::fs::create_dir(&package).unwrap();
    let manifest = package.join("package.toml");
    std::fs::write(&manifest, "keep this file").unwrap();
    let init = common::zeo_bin()
        .arg("init")
        .arg(&package)
        .output()
        .unwrap();
    assert!(!init.status.success());
    assert!(String::from_utf8_lossy(&init.stderr).contains("not empty"));
    assert_eq!(std::fs::read_to_string(manifest).unwrap(), "keep this file");
}

#[test]
fn initializes_wasi_command_with_pinned_std_and_named_test() {
    let trial = Workspace::new("zeo-init-test");
    let project = trial.0.join("wasi-command");
    let init = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["init", "wasi-command", "--template", "wasi-command"])
        .output()
        .unwrap();
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let manifest = std::fs::read_to_string(project.join("package.toml")).unwrap();
    assert!(manifest.contains("kind = \"component\""));
    assert!(manifest.contains("world = \"wasi:cli/command@0.3.1\""));
    assert!(manifest.contains("package = \"zeo-std\", version = \"0.2.4\""));
    let app = std::fs::read_to_string(project.join("src/app/main.zeo")).unwrap();
    assert!(app.contains("std.console.println"));
    assert!(app.contains("test \"command smoke\""));
    assert!(!project.join("src/app/math").exists());
    let readme = std::fs::read_to_string(project.join("README.md")).unwrap();
    assert!(readme.contains("Zeo std 0.2.4 preview"));
    assert!(readme.contains("zeo setup wasm"));
    assert!(readme.contains("--allow-dir PATH"));
}

#[test]
fn initializes_wasi_http_command_without_c_adapter() {
    let trial = Workspace::new("zeo-init-test");
    let project = trial.0.join("http-command");
    let init = common::zeo_bin()
        .args([
            "init",
            project.to_str().unwrap(),
            "--template",
            "wasi-http-command",
        ])
        .output()
        .unwrap();
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let manifest = std::fs::read_to_string(project.join("package.toml")).unwrap();
    assert!(manifest.contains("package = \"zeo-http\", version = \"0.2.5\""));
    assert!(manifest.contains("world = \"zeo:http/command@0.3.1\""));
    let test_manifest = std::fs::read_to_string(project.join("tests/package.toml")).unwrap();
    assert!(test_manifest.contains("world = \"wasi:cli/command@0.3.1\""));
    let app = std::fs::read_to_string(project.join("src/app/main.zeo")).unwrap();
    assert!(app.contains("export C fn http_command_main"));
    assert!(app.contains("client.read_some"));
    assert!(!project.join("src/native").exists());
    assert!(project.join("tests/src/app/main.zeo").exists());
    let listed = common::zeo_bin()
        .current_dir(&project)
        .args(["test", "--list", "--locked"])
        .output()
        .unwrap();
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    assert!(String::from_utf8_lossy(&listed.stdout).contains("std text is available in the guest"));
}
