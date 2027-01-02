use crate::{config::Manifest, packages};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_UNPACKED_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;
const DEFAULT_GITHUB_REPO: &str = "ctxshift/zeo-stdlib";

pub fn run(
    manifest: &Path,
    cache: &Path,
    registry_url: Option<&str>,
    github_repo: Option<&str>,
) -> Result<(), String> {
    let github_repo = github_repo.unwrap_or(DEFAULT_GITHUB_REPO);
    validate_github_repo(github_repo)?;
    let lock_path = manifest
        .canonicalize()
        .map_err(|e| e.to_string())?
        .parent()
        .unwrap()
        .join("package.lock");
    let lock = packages::Lock::read(&lock_path)?;
    let mut seen = BTreeSet::new();
    fetch_dependencies(
        manifest,
        cache,
        registry_url,
        github_repo,
        lock.as_ref(),
        &mut seen,
    )?;
    packages::Graph::load(manifest, cache, true, lock.is_some())?;
    Ok(())
}

fn fetch_dependencies(
    manifest_path: &Path,
    cache: &Path,
    registry_url: Option<&str>,
    github_repo: &str,
    lock: Option<&packages::Lock>,
    seen: &mut BTreeSet<PathBuf>,
) -> Result<(), String> {
    let manifest_path = manifest_path.canonicalize().map_err(|e| e.to_string())?;
    if !seen.insert(manifest_path.clone()) {
        return Ok(());
    }
    let manifest = Manifest::load(&manifest_path)?;
    let directory = manifest_path.parent().unwrap_or(Path::new("."));
    for dependency in manifest.dependencies.values() {
        let child = if let Some(path) = &dependency.path {
            directory.join(path).join("package.toml")
        } else {
            let registry = dependency.registry.as_deref().unwrap();
            let name = dependency.package.as_deref().unwrap();
            let version = dependency.version.as_deref().unwrap();
            let destination = cache.join(registry).join(name).join(version);
            let expected = lock
                .map(|lock| lock.registry_hash(registry, name, version))
                .transpose()?
                .flatten();
            if destination.exists() {
                let cached = Manifest::load(&destination.join("package.toml"))?;
                packages::validate_published(&cached, name, version)?;
                if let Some(hash) = expected {
                    packages::verify_payload(&destination, &cached, hash)?;
                }
            } else {
                let url = archive_url(registry, name, version, registry_url, github_repo)?;
                let archive = match download(&url) {
                    Err(ureq::Error::StatusCode(404))
                        if registry == "zeo" && registry_url.is_none() =>
                    {
                        download_private(github_repo, name, version)?
                    }
                    Err(error) => return Err(format!("fetch {url}: {error}")),
                    Ok(archive) => archive,
                };
                install(&archive, &destination, name, version, expected)?;
            }
            destination.join("package.toml")
        };
        fetch_dependencies(&child, cache, registry_url, github_repo, lock, seen)?;
    }
    Ok(())
}

fn archive_url(
    registry: &str,
    name: &str,
    version: &str,
    override_url: Option<&str>,
    github_repo: &str,
) -> Result<String, String> {
    if let Some(base) = override_url {
        let base = url::Url::parse(base).map_err(|e| format!("invalid registry URL: {e}"))?;
        if !matches!(base.scheme(), "https" | "http") {
            return Err("registry URL must use HTTP or HTTPS".into());
        }
        return Ok(format!(
            "{}/{registry}/{name}/{version}.tar.gz",
            base.as_str().trim_end_matches('/')
        ));
    }
    if registry != "zeo" {
        return Err(format!(
            "registry '{registry}' needs --registry-url for source archive fetch"
        ));
    }
    Ok(format!(
        "https://github.com/{github_repo}/releases/download/{name}-v{version}/{name}-{version}.tar.gz"
    ))
}

fn validate_github_repo(repo: &str) -> Result<(), String> {
    let mut parts = repo.split('/');
    if parts.clone().count() != 2
        || parts.any(|part| {
            part.is_empty()
                || !part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        })
    {
        return Err("GitHub repo must be OWNER/REPO".into());
    }
    Ok(())
}

fn download(url: &str) -> Result<Vec<u8>, ureq::Error> {
    let response = ureq::get(url).call()?;
    let mut bytes = Vec::new();
    response
        .into_body()
        .as_reader()
        .take(MAX_ARCHIVE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(ureq::Error::Io)?;
    if bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err(ureq::Error::Io(std::io::Error::other(
            "archive exceeds 64 MiB",
        )));
    }
    Ok(bytes)
}

fn download_private(repo: &str, name: &str, version: &str) -> Result<Vec<u8>, String> {
    let filename = format!("{name}-{version}.tar.gz");
    let mut child = std::process::Command::new("gh")
        .args([
            "release",
            "download",
            &format!("{name}-v{version}"),
            "-R",
            repo,
            "-p",
            &filename,
            "-O",
            "-",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| {
            format!("private release needs GitHub CLI: {e}; install gh and run gh auth login")
        })?;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .expect("piped stdout")
        .take(MAX_ARCHIVE_BYTES + 1)
        .read_to_end(&mut bytes);
    if read.is_err() || bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    read.map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err("private release archive exceeds 64 MiB".into());
    }
    if !status.success() {
        return Err(format!(
            "private release download failed for {repo}/{name} {version}: {status}"
        ));
    }
    Ok(bytes)
}

fn install(
    archive: &[u8],
    destination: &Path,
    name: &str,
    version: &str,
    expected: Option<&str>,
) -> Result<(), String> {
    let parent = destination
        .parent()
        .ok_or_else(|| format!("{}: missing parent directory", destination.display()))?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let staging = parent.join(format!(
        ".fetch-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir(&staging).map_err(|e| e.to_string())?;
    let cleanup = crate::Scratch(staging.clone());
    let gzip = flate2::read::GzDecoder::new(archive);
    let mut tar = tar::Archive::new(gzip);
    let mut total = 0u64;
    let mut names = BTreeSet::new();
    for (index, entry) in tar.entries().map_err(|e| e.to_string())?.enumerate() {
        if index >= MAX_ENTRIES {
            return Err("package archive has too many entries".into());
        }
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path().map_err(|e| e.to_string())?.into_owned();
        if path.as_os_str().is_empty()
            || path
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
            || !names.insert(path.clone())
        {
            return Err(format!(
                "unsafe or repeated package archive path: {}",
                path.display()
            ));
        }
        let target = staging.join(&path);
        if entry.header().entry_type().is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        } else if entry.header().entry_type().is_file() {
            total = total
                .checked_add(entry.size())
                .ok_or("package archive exceeds unpacked size limit")?;
            if total > MAX_UNPACKED_BYTES {
                return Err("package archive exceeds unpacked size limit".into());
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
                .map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut file).map_err(|e| e.to_string())?;
            file.flush().map_err(|e| e.to_string())?;
        } else {
            return Err(format!(
                "unsupported package archive entry: {}",
                path.display()
            ));
        }
    }
    // Tar stops at its first zero block. Read through the gzip trailer so the
    // decoder verifies CRC and size before publishing any files.
    let mut decoder = tar.into_inner();
    let mut padding = [0; 8192];
    let mut remaining = 16 * 1024 * 1024;
    loop {
        let n = decoder.read(&mut padding).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        if n > remaining || padding[..n].iter().any(|&byte| byte != 0) {
            return Err("invalid package archive padding".into());
        }
        remaining -= n;
    }
    let manifest = Manifest::load(&staging.join("package.toml"))?;
    packages::validate_published(&manifest, name, version)?;
    for path in &names {
        if path != Path::new("package.toml")
            && !path.starts_with(&manifest.package.source_root)
            && !manifest.package.source_root.starts_with(path)
            && !path.starts_with("wit")
            && !Path::new("wit").starts_with(path)
        {
            return Err(format!(
                "package archive contains a file outside source-root or wit/: {}",
                path.display()
            ));
        }
    }
    let source = staging.join(&manifest.package.source_root);
    if !source.is_dir() {
        return Err("package archive has no source-root directory".into());
    }
    if let Some(hash) = expected {
        packages::verify_payload(&staging, &manifest, hash)?;
    }
    if let Err(error) = std::fs::rename(&staging, destination) {
        if !destination.is_dir() {
            return Err(error.to_string());
        }
        // A concurrent fetch can publish the same package while this one is staged.
        let winner = Manifest::load(&destination.join("package.toml"))?;
        packages::validate_published(&winner, name, version)?;
        packages::verify_payload(
            destination,
            &winner,
            &packages::payload_hash(&staging, &manifest)?,
        )?;
    }
    drop(cleanup);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn archive(name: &str, version: &str, dependencies: &str) -> Vec<u8> {
        let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let mut builder = tar::Builder::new(gzip);
        let manifest = format!(
            "manifest-version = 1\n[package]\nname = '{name}'\nversion = '{version}'\nsource-root = 'src'\n{dependencies}"
        );
        for (path, bytes) in [
            ("package.toml", manifest.as_bytes()),
            ("src/lib.zeo", b"pub fn answer() -> i32 { 42 }".as_slice()),
            (
                "wit/world.wit",
                b"package fixture:package@0.1.0; world api {}".as_slice(),
            ),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, path, bytes).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn fetches_transitive_packages_refreshes_lock_and_verifies_locked_bytes() {
        let directory = std::env::temp_dir().join(format!(
            "zeo-fetch-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&directory).unwrap();
        let cleanup = crate::Scratch(directory.clone());
        let root = directory.join("package.toml");
        std::fs::write(
            &root,
            "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[dependencies]\ncore = { registry = 'zeo', package = 'core', version = '0.1.0' }\n",
        )
        .unwrap();
        std::fs::create_dir(directory.join("src")).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for request_index in 0..5 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 1024];
                let size = stream.read(&mut request).unwrap();
                let request = String::from_utf8_lossy(&request[..size]);
                let body = if request_index == 2 {
                    archive("core", "0.1.0", "# different release contents")
                } else if request.contains("/zeo/core/0.1.0.tar.gz") {
                    archive(
                        "core",
                        "0.1.0",
                        "[dependencies]\ndata = { registry = 'zeo', package = 'data', version = '0.1.0' }\n",
                    )
                } else {
                    assert!(request.contains("/zeo/data/0.1.0.tar.gz"));
                    archive("data", "0.1.0", "")
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        let cache = directory.join("cache");
        run(
            &root,
            &cache,
            Some(&format!("http://127.0.0.1:{port}")),
            None,
        )
        .unwrap();
        let fresh_cache = directory.join("fresh-cache");
        let url = format!("http://127.0.0.1:{port}");
        let failure = run(&root, &fresh_cache, Some(&url), None).unwrap_err();
        assert!(failure.contains("integrity verification"), "{failure}");
        assert!(!fresh_cache.join("zeo/core/0.1.0").exists());
        run(&root, &fresh_cache, Some(&url), None).unwrap();
        server.join().unwrap();
        assert!(directory.join("package.lock").exists());
        assert!(cache.join("zeo/data/0.1.0/src/lib.zeo").exists());
        assert!(cache.join("zeo/data/0.1.0/wit/world.wit").exists());
        assert!(packages::Graph::load(&root, &cache, false, true).is_ok());
        let first_lock = std::fs::read(directory.join("package.lock")).unwrap();
        std::fs::create_dir_all(directory.join("extra/src")).unwrap();
        std::fs::write(directory.join("extra/package.toml"), "manifest-version = 1\n[package]\nname = 'extra'\nversion = '0.1.0'\nsource-root = 'src'\n").unwrap();
        std::fs::write(
            directory.join("extra/src/lib.zeo"),
            "pub fn value() -> i32 { return 1; }",
        )
        .unwrap();
        std::fs::write(&root, "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[dependencies]\ncore = { registry = 'zeo', package = 'core', version = '0.1.0' }\nextra = { path = 'extra' }\n").unwrap();
        run(&root, &cache, None, None).unwrap();
        let refreshed_lock = std::fs::read(directory.join("package.lock")).unwrap();
        assert_ne!(first_lock, refreshed_lock);
        assert!(packages::Graph::load(&root, &cache, false, true).is_ok());
        std::fs::write(cache.join("zeo/data/0.1.0/src/lib.zeo"), "changed").unwrap();
        assert!(packages::Graph::load(&root, &cache, false, true).is_err());
        assert!(run(&root, &cache, None, None).is_err());
        assert_eq!(
            refreshed_lock,
            std::fs::read(directory.join("package.lock")).unwrap()
        );
        std::fs::write(
            cache.join("zeo/data/0.1.0/src/lib.zeo"),
            "pub fn answer() -> i32 { 42 }",
        )
        .unwrap();
        std::fs::write(cache.join("zeo/data/0.1.0/wit/world.wit"), "changed").unwrap();
        assert!(packages::Graph::load(&root, &cache, false, true).is_err());
        assert!(run(&root, &cache, None, None).is_err());
        drop(cleanup);
    }

    #[test]
    fn rejects_bad_archive_without_installing_it() {
        let directory = std::env::temp_dir().join(format!(
            "zeo-fetch-reject-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let destination = directory.join("zeo/core/0.1.0");
        let cleanup = crate::Scratch(directory);
        let wrong = archive("wrong", "0.1.0", "");
        assert!(install(&wrong, &destination, "core", "0.1.0", None).is_err());
        assert!(!destination.exists());
        let editable = archive(
            "core",
            "0.1.0",
            "[dependencies]\nlocal = { path = 'local' }",
        );
        assert!(
            install(&editable, &destination, "core", "0.1.0", None)
                .unwrap_err()
                .contains("editable paths")
        );
        assert!(!destination.exists());
        install(
            &archive("core", "0.1.0", ""),
            &destination,
            "core",
            "0.1.0",
            None,
        )
        .unwrap();
        install(
            &archive("core", "0.1.0", ""),
            &destination,
            "core",
            "0.1.0",
            None,
        )
        .unwrap();
        drop(cleanup);
    }
}
