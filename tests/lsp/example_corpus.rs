use super::Client;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const COLD_DIAGNOSTICS: Duration = Duration::from_secs(45);
const WARM_DIAGNOSTICS: Duration = Duration::from_secs(8);

fn diagnostics(client: &Client, uri: &str, version: i32, timeout: Duration, path: &Path) {
    let deadline = Instant::now() + timeout;
    loop {
        let message = client
            .messages
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|error| {
                panic!(
                    "{}: no diagnostics within {timeout:?}: {error}",
                    path.display()
                )
            });
        if message["method"] == "textDocument/publishDiagnostics"
            && message["params"]["uri"] == uri
            && message["params"]["version"] == version
        {
            assert_eq!(
                message["params"]["diagnostics"],
                json!([]),
                "{}",
                path.display()
            );
            return;
        }
    }
}

fn files(directory: &Path) -> Vec<PathBuf> {
    let mut paths = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    paths.sort();
    paths
}

fn is_zeo(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "zeo")
}

fn zeo_sources(directory: &Path, sources: &mut Vec<PathBuf>) {
    for path in files(directory) {
        if path.is_dir()
            && !["vendor", "build", "target", ".zeo-packages"]
                .iter()
                .any(|name| path.ends_with(name))
        {
            zeo_sources(&path, sources);
        } else if path.is_file() && is_zeo(&path) {
            sources.push(path);
        }
    }
}

fn check_document(client: &mut Client, path: &Path, tokens: bool) {
    let uri: String = url::Url::from_file_path(path).unwrap().into();
    let text = std::fs::read_to_string(path).unwrap();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{
            "uri":uri,"languageId":"zeo","version":1,"text":text
        }}),
    );
    diagnostics(
        client,
        &uri,
        1,
        if tokens {
            WARM_DIAGNOSTICS
        } else {
            COLD_DIAGNOSTICS
        },
        path,
    );
    if tokens {
        let result = client.request(
            "textDocument/semanticTokens/full",
            json!({"textDocument":{"uri":uri}}),
        );
        assert!(
            result["result"]["data"]
                .as_array()
                .is_some_and(|tokens| !tokens.is_empty()),
            "{}: {result}",
            path.display()
        );
    }
    if !tokens {
        client.notify(
            "textDocument/didChange",
            json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":text}]}),
        );
        diagnostics(client, &uri, 2, WARM_DIAGNOSTICS, path);
    }
    client.notify("textDocument/didClose", json!({"textDocument":{"uri":uri}}));
}

#[test]
fn loose_examples_have_clean_diagnostics_and_semantic_tokens() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut client = Client::new();
    let mut count = 0;
    for path in files(&examples).into_iter().filter(|path| is_zeo(path)) {
        check_document(&mut client, &path, true);
        count += 1;
    }
    assert!(count > 0);
    println!("Checked {count} loose examples");
    client.shutdown();
}

#[test]
fn package_examples_have_clean_diagnostics() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut packages = 0;
    let mut documents = 0;
    for package in files(&examples)
        .into_iter()
        .filter(|path| path.join("package.toml").is_file())
    {
        if package.join("vendor.json").is_file() && !package.join("src/vendor").is_dir() {
            if std::env::var_os("ZEO_TEST_REPORT_SKIPS").is_some() {
                eprintln!("zeo test skipped coverage: example vendor sources");
            }
            println!(
                "Skipping {} because vendor sources are unavailable",
                package.display()
            );
            continue;
        }
        let uri = url::Url::from_directory_path(&package).unwrap();
        let mut client = Client::initialize(json!({"rootUri":uri.as_str(),"capabilities":{}}));
        let mut sources = Vec::new();
        zeo_sources(&package, &mut sources);
        let manifest: toml::Value =
            toml::from_str(&std::fs::read_to_string(package.join("package.toml")).unwrap())
                .unwrap();
        if let Some(targets) = manifest.get("law-targets").and_then(toml::Value::as_table) {
            // Normal LSP sessions resolve production modules. Verification
            // opens the separately selected law target roots through its CLI.
            let source_root = package.join(manifest["package"]["source-root"].as_str().unwrap());
            for target in targets.values() {
                let directory =
                    source_root.join(target["root-module"].as_str().unwrap().replace('.', "/"));
                sources.retain(|path| !path.starts_with(&directory));
            }
        }
        assert!(!sources.is_empty(), "{}", package.display());
        for path in sources {
            check_document(&mut client, &path, false);
            documents += 1;
        }
        client.shutdown();
        packages += 1;
    }
    assert!(packages > 0);
    println!("Checked {documents} sources in {packages} example packages");
}
