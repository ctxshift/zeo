//! Explicit, pinned installation of the tools used by WASI component targets.
//! Compilation only reads this receipt; it never downloads a tool implicitly.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const SDK_VERSION: &str = "34.0";
const RUNTIME_VERSION: &str = "49.0.1";
const VALIDATOR_VERSION: &str = "1.259.0";
const BINDGEN_VERSION: &str = "0.62.0";

#[derive(Clone, Copy)]
struct Asset {
    name: &'static str,
    url: &'static str,
    sha256: &'static str,
    bytes: u64,
    executable: &'static str,
}

const WINDOWS_X64_ASSETS: &[Asset; 4] = &[
    Asset {
        name: "wasi-sdk-34.0",
        url: "https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-34/wasi-sdk-34.0-x86_64-windows.tar.gz",
        sha256: "cccb5c323a9b34f0349a9b09e8804a0a7632c68c3310f4b5f437ed57d7e71d8f",
        bytes: 619_003_408,
        executable: "clang.exe",
    },
    Asset {
        name: "wasmtime-49.0.1",
        url: "https://github.com/bytecodealliance/wasmtime/releases/download/v49.0.1/wasmtime-v49.0.1-x86_64-windows.zip",
        sha256: "db0dd3dd77696fa189b08e256a50ddbe46d10a4d1e6c862d8d268ad0abc8c2c1",
        bytes: 13_327_962,
        executable: "wasmtime.exe",
    },
    Asset {
        name: "wasm-tools-1.259.0",
        url: "https://github.com/bytecodealliance/wasm-tools/releases/download/v1.259.0/wasm-tools-1.259.0-x86_64-windows.zip",
        sha256: "3c669d3706a5db7611a11afc422124df53a2c67294575e21f28c9b3deb95fa08",
        bytes: 4_625_989,
        executable: "wasm-tools.exe",
    },
    Asset {
        name: "wit-bindgen-0.62.0",
        url: "https://github.com/bytecodealliance/wit-bindgen/releases/download/v0.62.0/wit-bindgen-0.62.0-x86_64-windows.zip",
        sha256: "9c9ffe30e8043cf162df53c5d98818e157f9f985d8248a0c2596812b50f0f183",
        bytes: 4_701_204,
        executable: "wit-bindgen.exe",
    },
];

const WINDOWS_ARM64_ASSETS: &[Asset; 4] = &[
    Asset {
        name: "wasi-sdk-34.0",
        url: "https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-34/wasi-sdk-34.0-arm64-windows.tar.gz",
        sha256: "45e1c71f3e965621e7b98ebe1d37b0e4b1f77f3e8072113ffb4534e67b1a4b7c",
        bytes: 620_307_231,
        executable: "clang.exe",
    },
    Asset {
        name: "wasmtime-49.0.1",
        url: "https://github.com/bytecodealliance/wasmtime/releases/download/v49.0.1/wasmtime-v49.0.1-aarch64-windows.zip",
        sha256: "98c4b6efc086198df195564573904ef0b0bcd435ab15a5469094c953b4b981bc",
        bytes: 12_189_774,
        executable: "wasmtime.exe",
    },
    Asset {
        name: "wasm-tools-1.259.0",
        url: "https://github.com/bytecodealliance/wasm-tools/releases/download/v1.259.0/wasm-tools-1.259.0-aarch64-windows.zip",
        sha256: "32f90b70a645a239171bc9e2f84e6605b5a83723e042c2da477cc83d17263502",
        bytes: 4_304_680,
        executable: "wasm-tools.exe",
    },
    Asset {
        name: "wit-bindgen-0.62.0",
        url: "https://github.com/bytecodealliance/wit-bindgen/releases/download/v0.62.0/wit-bindgen-0.62.0-aarch64-windows.zip",
        sha256: "c9cccf5ecbf51f0e7dd12d38654c9dbe8aef433711d3c52ffdbb82c22e8a1209",
        bytes: 4_389_045,
        executable: "wit-bindgen.exe",
    },
];

const LINUX_X64_ASSETS: &[Asset; 4] = &[
    Asset {
        name: "wasi-sdk-34.0",
        url: "https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-34/wasi-sdk-34.0-x86_64-linux.tar.gz",
        sha256: "b761e3a0721dbae9c09a0059e5fdb2bf917d1b4a8a7b430fb3b5aafb0984b2c4",
        bytes: 192_383_077,
        executable: "clang",
    },
    Asset {
        name: "wasmtime-49.0.1",
        url: "https://github.com/bytecodealliance/wasmtime/releases/download/v49.0.1/wasmtime-v49.0.1-x86_64-linux.tar.xz",
        sha256: "c71f7e0d30a92e418f0d17db7c6d8f6664c1ad764340a1278678f4209deab534",
        bytes: 11_615_796,
        executable: "wasmtime",
    },
    Asset {
        name: "wasm-tools-1.259.0",
        url: "https://github.com/bytecodealliance/wasm-tools/releases/download/v1.259.0/wasm-tools-1.259.0-x86_64-linux.tar.gz",
        sha256: "3e9b374b4c7715b771b69bf0d65a337990ed4546ec5e97e01c0ff587dfc52160",
        bytes: 5_853_150,
        executable: "wasm-tools",
    },
    Asset {
        name: "wit-bindgen-0.62.0",
        url: "https://github.com/bytecodealliance/wit-bindgen/releases/download/v0.62.0/wit-bindgen-0.62.0-x86_64-linux.tar.gz",
        sha256: "3e81cc6523729f7532b4aa7968648a04abf0c711b7d1677150e9121f4e6458fe",
        bytes: 6_007_229,
        executable: "wit-bindgen",
    },
];

const LINUX_ARM64_ASSETS: &[Asset; 4] = &[
    Asset {
        name: "wasi-sdk-34.0",
        url: "https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-34/wasi-sdk-34.0-arm64-linux.tar.gz",
        sha256: "f7e243dff54d60bcc576e94d6166b69f410f2500ae4a9ceef34315be10e77971",
        bytes: 192_255_247,
        executable: "clang",
    },
    Asset {
        name: "wasmtime-49.0.1",
        url: "https://github.com/bytecodealliance/wasmtime/releases/download/v49.0.1/wasmtime-v49.0.1-aarch64-linux.tar.xz",
        sha256: "7607529c40fed69c0f5d2a6fafa8c560b9e3c18ded31d8f1b13098afe49b7480",
        bytes: 10_974_932,
        executable: "wasmtime",
    },
    Asset {
        name: "wasm-tools-1.259.0",
        url: "https://github.com/bytecodealliance/wasm-tools/releases/download/v1.259.0/wasm-tools-1.259.0-aarch64-linux.tar.gz",
        sha256: "9e1644f3841f2b783dd8af82de054667388e46689806fba4909ed45f3182800f",
        bytes: 5_948_610,
        executable: "wasm-tools",
    },
    Asset {
        name: "wit-bindgen-0.62.0",
        url: "https://github.com/bytecodealliance/wit-bindgen/releases/download/v0.62.0/wit-bindgen-0.62.0-aarch64-linux.tar.gz",
        sha256: "16829d8e4b81ef381c7007ad94d2b14c365360d0024cdfb5a34e5fbd4d8f1d89",
        bytes: 6_060_434,
        executable: "wit-bindgen",
    },
];

const MACOS_ARM64_ASSETS: &[Asset; 4] = &[
    Asset {
        name: "wasi-sdk-34.0",
        url: "https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-34/wasi-sdk-34.0-arm64-macos.tar.gz",
        sha256: "9c59398106b417f8f14913380fdf0097a8cc0ff4af9eb3ce0065a859e88d49e9",
        bytes: 180_322_002,
        executable: "clang",
    },
    Asset {
        name: "wasmtime-49.0.1",
        url: "https://github.com/bytecodealliance/wasmtime/releases/download/v49.0.1/wasmtime-v49.0.1-aarch64-macos.tar.xz",
        sha256: "93dde14d4efb20046e5af75517ac6a7f2246f6c2370fecff8f68839d4a9028f7",
        bytes: 9_566_152,
        executable: "wasmtime",
    },
    Asset {
        name: "wasm-tools-1.259.0",
        url: "https://github.com/bytecodealliance/wasm-tools/releases/download/v1.259.0/wasm-tools-1.259.0-aarch64-macos.tar.gz",
        sha256: "b662d939220b2c49ea9f1d81a19776e47d72bb5ba580f08107c7dc865e1f8c66",
        bytes: 5_121_483,
        executable: "wasm-tools",
    },
    Asset {
        name: "wit-bindgen-0.62.0",
        url: "https://github.com/bytecodealliance/wit-bindgen/releases/download/v0.62.0/wit-bindgen-0.62.0-aarch64-macos.tar.gz",
        sha256: "68a8898f8d139d24bd129c5206007dfb7636898edf7659348760d8159ecea9d6",
        bytes: 5_251_430,
        executable: "wit-bindgen",
    },
];

pub(crate) use zeo_build::Compiler as Tool;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct FileIdentity {
    path: PathBuf,
    sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Selection {
    schema: u32,
    platform: String,
    pub(crate) sdk: Tool,
    pub(crate) linker: Tool,
    pub(crate) runtime: Tool,
    pub(crate) validator: Tool,
    pub(crate) bindgen: Tool,
    pub(crate) sysroot: PathBuf,
    sysroot_files: Vec<FileIdentity>,
    source: String,
}

impl Selection {
    pub(crate) fn command_031_startup(&self, destination: &Path) -> Result<(), String> {
        let source = self.sysroot.join("lib/wasm32-wasip3/crt1-command.o");
        let mut bytes = fs::read(&source).map_err(|error| error.to_string())?;
        // SDK 34 encodes both the command export and its component type metadata here.
        // Exact input/output hashes keep this local version-only patch tied to that SDK.
        let (original, patched) = if cfg!(windows) {
            (
                "8a19f6bf568481e2d7a91caa3b80da7d912a36649db870176f12881f1dd5f420",
                "bec7be94f51e1a72cb3932ccb708c5eaeb4b2a1f9a1bf0043b3dacefed5e4011",
            )
        } else {
            (
                "c04481eba27a3401d63e9d1bdbaeb00c08860ae01899688e148e6ce993501454",
                "e9ed6a43ad9653368c61afce18ebf3904cf785cc37cbe073a16283a4e0f904a4",
            )
        };
        if crate::fingerprint::bytes(&bytes) != original {
            return Err(
                "WASI SDK command startup differs from the tested 0.3.1 patch input".into(),
            );
        }
        for index in 0..=bytes.len() - 5 {
            if &bytes[index..index + 5] == b"0.3.0" {
                bytes[index + 4] = b'1';
            }
        }
        if crate::fingerprint::bytes(&bytes) != patched {
            return Err(
                "WASI SDK 0.3.1 command startup patch did not match its pinned output".into(),
            );
        }
        fs::write(destination, bytes).map_err(|error| error.to_string())
    }
}

impl Selection {
    pub(crate) fn build_identity(&self) -> Result<String, String> {
        let inputs = (
            &self.sdk,
            &self.linker,
            &self.bindgen,
            &self.validator,
            &self.sysroot,
            &self.sysroot_files,
        );
        Ok(crate::fingerprint::bytes(
            &serde_json::to_vec(&inputs).map_err(|e| e.to_string())?,
        ))
    }
}

struct Host {
    platform: &'static str,
    assets: &'static [Asset; 4],
}

fn host_for(arch: &str, os: &str) -> Result<Host, String> {
    let (platform, assets) = match (arch, os) {
        ("aarch64", "windows") => ("aarch64-windows", WINDOWS_ARM64_ASSETS),
        ("x86_64", "windows") => ("x86_64-windows", WINDOWS_X64_ASSETS),
        ("x86_64", "linux") => ("x86_64-linux", LINUX_X64_ASSETS),
        ("aarch64", "linux") => ("aarch64-linux", LINUX_ARM64_ASSETS),
        ("aarch64", "macos") => ("aarch64-macos", MACOS_ARM64_ASSETS),
        _ => {
            return Err(
                "WASI setup supports Windows and Linux x64 and arm64, and macOS arm64".into(),
            );
        }
    };
    Ok(Host { platform, assets })
}

fn host() -> Result<Host, String> {
    host_for(std::env::consts::ARCH, std::env::consts::OS)
}

fn root() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("ZEO_WASM_TOOLCHAIN_DIR") {
        return Ok(PathBuf::from(path));
    }
    #[cfg(windows)]
    {
        let base = std::env::var_os("LOCALAPPDATA")
            .ok_or("LOCALAPPDATA is unavailable; set ZEO_WASM_TOOLCHAIN_DIR")?;
        Ok(PathBuf::from(base).join("Zeo/toolchains/wasm32-wasip3"))
    }
    #[cfg(not(windows))]
    {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
            .ok_or("HOME is unavailable; set ZEO_WASM_TOOLCHAIN_DIR")?;
        Ok(base.join("zeo/toolchains/wasm32-wasip3"))
    }
}

fn digest(path: &Path) -> Result<String, String> {
    crate::fingerprint::file(path)
}

fn download(asset: Asset, destination: &Path) -> Result<(), String> {
    let response = ureq::get(asset.url)
        .call()
        .map_err(|e| format!("cannot download {}: {e}", asset.url))?;
    let mut input = response.into_body().into_reader();
    let mut output = File::create(destination).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut count = 0u64;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let size = input.read(&mut buffer).map_err(|e| e.to_string())?;
        if size == 0 {
            break;
        }
        count += size as u64;
        if count > asset.bytes {
            return Err(format!("{} exceeds its pinned size", asset.name));
        }
        output
            .write_all(&buffer[..size])
            .map_err(|e| e.to_string())?;
        hash.update(&buffer[..size]);
    }
    output.sync_all().map_err(|e| e.to_string())?;
    let actual = crate::fingerprint::hex(&hash.finalize());
    if count != asset.bytes || actual != asset.sha256 {
        return Err(format!(
            "{} failed integrity check (expected {} bytes, sha256 {})",
            asset.name, asset.bytes, asset.sha256
        ));
    }
    Ok(())
}

fn find_file(directory: &Path, name: &str) -> Result<PathBuf, String> {
    let mut directories = vec![directory.to_path_buf()];
    while let Some(current) = directories.pop() {
        for item in fs::read_dir(&current).map_err(|e| e.to_string())? {
            let item = item.map_err(|e| e.to_string())?;
            let path = item.path();
            if path.is_file() && path.file_name().is_some_and(|file| file == name) {
                return Ok(path);
            }
            if path.is_dir() {
                directories.push(path);
            }
        }
    }
    Err(format!("{} is missing from {}", name, directory.display()))
}

fn version(path: &Path) -> Result<String, String> {
    let output = Command::new(path)
        .arg("--version")
        .output()
        .map_err(|e| format!("cannot run {}: {e}", path.display()))?;
    if !output.status.success() {
        return Err(format!("{} --version failed", path.display()));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .trim()
        .lines()
        .next()
        .unwrap_or("")
        .to_owned())
}

fn tool(path: &Path, archive_sha256: Option<String>) -> Result<Tool, String> {
    let path = path.canonicalize().map_err(|e| e.to_string())?;
    Ok(Tool {
        sha256: digest(&path)?,
        version: version(&path)?,
        path,
        archive_sha256,
    })
}

fn sdk_files(sysroot: &Path) -> Result<Vec<FileIdentity>, String> {
    [
        "lib/wasm32-wasip3/crt1-command.o",
        "lib/wasm32-wasip3/libc.a",
    ]
    .into_iter()
    .map(|name| {
        let path = sysroot
            .join(name)
            .canonicalize()
            .map_err(|e| e.to_string())?;
        Ok(FileIdentity {
            sha256: digest(&path)?,
            path,
        })
    })
    .collect()
}

fn sdk_linker(clang: &Path, archive_sha256: Option<String>) -> Result<Tool, String> {
    let path = clang
        .parent()
        .ok_or("SDK Clang has no parent directory")?
        .join(format!("wasm-component-ld{}", std::env::consts::EXE_SUFFIX));
    tool(&path, archive_sha256)
}

fn sdk_sysroot(clang: &Path) -> Result<PathBuf, String> {
    let sdk = clang
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| format!("{} is not inside a WASI SDK bin directory", clang.display()))?;
    let release = fs::read_to_string(sdk.join("VERSION"))
        .map_err(|_| format!("{} has no WASI SDK VERSION file", sdk.display()))?;
    if release.lines().next() != Some(SDK_VERSION) {
        return Err(format!(
            "{} is not the tested WASI SDK {SDK_VERSION}",
            sdk.display()
        ));
    }
    let sysroot = sdk.join("share/wasi-sysroot");
    if !sysroot.join("lib/wasm32-wasip3/crt1-command.o").is_file()
        || !sdk
            .join(format!(
                "bin/wasm-component-ld{}",
                std::env::consts::EXE_SUFFIX
            ))
            .is_file()
    {
        return Err(format!(
            "{} has no WASI Preview 3 sysroot and component linker",
            sdk.display()
        ));
    }
    // Clang must select Preview 3 explicitly; a default Preview 1 target is invalid.
    let output = Command::new(clang)
        .args(["--target=wasm32-wasip3", "-print-target-triple"])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success()
        || String::from_utf8_lossy(&output.stdout).trim() != "wasm32-unknown-wasip3"
    {
        return Err(format!("{} does not select wasm32-wasip3", clang.display()));
    }
    sysroot.canonicalize().map_err(|e| e.to_string())
}

fn validate_tool(name: &str, item: &Tool) -> Result<(), String> {
    if !item.path.is_file()
        || digest(&item.path)? != item.sha256
        || version(&item.path)? != item.version
    {
        return Err(format!(
            "{name} differs from the recorded installation at {}; run `zeo setup wasm`",
            item.path.display()
        ));
    }
    Ok(())
}

fn validate_freestanding(selection: &Selection) -> Result<(), String> {
    if selection.schema != 3 || selection.platform != host()?.platform {
        return Err(
            "WASI toolchain receipt has a different schema or host platform; run `zeo setup wasm`"
                .into(),
        );
    }
    validate_tool("SDK", &selection.sdk)?;
    validate_tool("wasm-tools", &selection.validator)?;
    if !selection.validator.version.contains(VALIDATOR_VERSION) {
        return Err("WASI runtime or validator version differs from the tested releases".into());
    }
    Ok(())
}

fn validate(selection: &Selection) -> Result<(), String> {
    let host = host()?;
    if selection.schema != 3 || selection.platform != host.platform {
        return Err(
            "WASI toolchain receipt has a different schema or host platform; run `zeo setup wasm`"
                .into(),
        );
    }
    for (name, item) in [
        ("SDK", &selection.sdk),
        ("component linker", &selection.linker),
        ("Wasmtime", &selection.runtime),
        ("wasm-tools", &selection.validator),
        ("wit-bindgen", &selection.bindgen),
    ] {
        validate_tool(name, item)?;
    }
    if sdk_sysroot(&selection.sdk.path)? != selection.sysroot {
        return Err("WASI SDK sysroot has changed; run `zeo setup wasm`".into());
    }
    if selection.sysroot_files.len() != 2
        || selection.sysroot_files.iter().any(|file| {
            !file.path.starts_with(&selection.sysroot)
                || digest(&file.path).ok().as_deref() != Some(&file.sha256)
        })
    {
        return Err("WASI Preview 3 sysroot files differ from the recorded installation; run `zeo setup wasm`".into());
    }
    if !selection.runtime.version.contains(RUNTIME_VERSION)
        || !selection.validator.version.contains(VALIDATOR_VERSION)
        || !selection.bindgen.version.contains(BINDGEN_VERSION)
    {
        return Err("WASI runtime or validator version differs from the tested releases".into());
    }
    if selection.source == "managed" {
        let &[sdk, runtime, validator, bindgen] = host.assets;
        for (name, item, asset) in [
            ("SDK", &selection.sdk, sdk),
            ("component linker", &selection.linker, sdk),
            ("Wasmtime", &selection.runtime, runtime),
            ("wasm-tools", &selection.validator, validator),
            ("wit-bindgen", &selection.bindgen, bindgen),
        ] {
            if item.archive_sha256.as_deref() != Some(asset.sha256) {
                return Err(format!(
                    "managed {name} archive identity differs from the pinned release"
                ));
            }
        }
    }
    Ok(())
}

fn read_selection() -> Result<Selection, String> {
    let path = root()?.join("selection.json");
    let bytes = fs::read(&path).map_err(|_| {
        format!(
            "WASI toolchain is missing; run `zeo setup wasm` (receipt: {})",
            path.display()
        )
    })?;
    serde_json::from_slice(&bytes)
        .map_err(|e| format!("invalid WASI toolchain receipt: {e}; run `zeo setup wasm`"))
}

pub(crate) fn selected() -> Result<Selection, String> {
    let selection = read_selection()?;
    validate(&selection)?;
    Ok(selection)
}

// A mixed build can use previously compiled objects with only the receipt and
// the core linker installed. Verify the compiler against its receipt on use.
pub(crate) fn direct_compiler() -> Result<Tool, String> {
    let selection = read_selection()?;
    if selection.schema != 3 || selection.platform != host()?.platform {
        return Err(
            "WASI toolchain receipt has a different schema or host platform; run `zeo setup wasm`"
                .into(),
        );
    }
    Ok(selection.sdk)
}

pub(crate) fn selected_freestanding() -> Result<Selection, String> {
    let selection = read_selection()?;
    validate_freestanding(&selection)?;
    Ok(selection)
}

fn write_selection(selection: &Selection) -> Result<(), String> {
    let directory = root()?;
    fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let temporary = directory.join(format!("selection-{}.json", std::process::id()));
    fs::write(
        &temporary,
        serde_json::to_vec_pretty(selection).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    fs::rename(&temporary, directory.join("selection.json")).map_err(|e| e.to_string())
}

fn managed_setup(host: &Host) -> Result<Selection, String> {
    let directory = root()?;
    if directory.join("selection.json").is_file() {
        match selected() {
            Ok(selection) => return Ok(selection),
            Err(reason) => eprintln!("Existing WASI installation needs repair: {reason}"),
        }
    }
    fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let installation = directory.join(format!("installation-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&installation).map_err(|e| e.to_string())?;
    let staging = crate::Scratch(installation.clone());
    let mut tools = Vec::new();
    for &asset in host.assets {
        let install = installation.join(asset.name);
        let executable = {
            let archive = installation.join(format!("{}.download", asset.name));
            #[expect(
                clippy::cast_precision_loss,
                reason = "displaying download size in MiB"
            )]
            let mib = asset.bytes as f64 / 1_048_576.0;
            println!("Downloading {} ({mib:.1} MiB)...", asset.name);
            download(asset, &archive)?;
            fs::create_dir_all(&install).map_err(|e| e.to_string())?;
            let status = Command::new("tar")
                .arg("-xf")
                .arg(&archive)
                .arg("-C")
                .arg(&install)
                .status()
                .map_err(|e| format!("cannot extract {} (install tar): {e}", asset.name))?;
            if !status.success() {
                return Err(format!("cannot extract {}", asset.name));
            }
            let path = find_file(&install, asset.executable)?;
            let _ = fs::remove_file(&archive);
            path
        };
        tools.push(tool(&executable, Some(asset.sha256.to_owned()))?);
    }
    let sdk = tools.remove(0);
    let sysroot = sdk_sysroot(&sdk.path)?;
    let linker = sdk_linker(&sdk.path, sdk.archive_sha256.clone())?;
    let sysroot_files = sdk_files(&sysroot)?;
    let selection = Selection {
        schema: 3,
        platform: host.platform.into(),
        sdk,
        linker,
        runtime: tools.remove(0),
        validator: tools.remove(0),
        bindgen: tools.remove(0),
        sysroot,
        sysroot_files,
        source: "managed".into(),
    };
    validate(&selection)?;
    write_selection(&selection)?;
    staging.persist();
    Ok(selection)
}

fn system_setup(host: &Host, args: &[OsString]) -> Result<Selection, String> {
    let mut sdk = None;
    let mut runtime = None;
    let mut validator = None;
    let mut bindgen = None;
    let mut index = 0;
    while index < args.len() {
        let value = args.get(index + 1).ok_or(
            "system override needs --sdk-dir DIR --runtime FILE --validator FILE --bindgen FILE",
        )?;
        match args[index].to_str() {
            Some("--sdk-dir") => sdk = Some(PathBuf::from(value)),
            Some("--runtime") => runtime = Some(PathBuf::from(value)),
            Some("--validator") => validator = Some(PathBuf::from(value)),
            Some("--bindgen") => bindgen = Some(PathBuf::from(value)),
            _ => {
                return Err(
                    "usage: zeo setup wasm [--sdk-dir DIR --runtime FILE --validator FILE --bindgen FILE]".into(),
                );
            }
        }
        index += 2;
    }
    let sdk = sdk.ok_or("system override needs --sdk-dir DIR")?;
    let executable = find_file(&sdk, host.assets[0].executable)?;
    let sdk = tool(&executable, None)?;
    let runtime = tool(
        &runtime.ok_or("system override needs --runtime FILE")?,
        None,
    )?;
    let validator = tool(
        &validator.ok_or("system override needs --validator FILE")?,
        None,
    )?;
    let bindgen = tool(
        &bindgen.ok_or("system override needs --bindgen FILE")?,
        None,
    )?;
    if !runtime.version.starts_with("wasmtime ")
        || !validator.version.starts_with("wasm-tools ")
        || !bindgen.version.starts_with("wit-bindgen-cli ")
    {
        return Err(
            "system override must use Wasmtime, wasm-tools, and wit-bindgen executables".into(),
        );
    }
    let sysroot = sdk_sysroot(&sdk.path)?;
    let linker = sdk_linker(&sdk.path, None)?;
    let sysroot_files = sdk_files(&sysroot)?;
    let selection = Selection {
        schema: 3,
        platform: host.platform.into(),
        sdk,
        linker,
        runtime,
        validator,
        bindgen,
        sysroot,
        sysroot_files,
        source: "system override".into(),
    };
    validate(&selection)?;
    write_selection(&selection)?;
    Ok(selection)
}

pub(crate) fn run(command: &str, args: &[OsString]) -> Result<(), String> {
    if args.first().is_none_or(|arg| arg != "wasm") {
        return Err(format!("usage: zeo {command} wasm"));
    }
    let host = host()?;
    let selection = match command {
        "setup" => {
            if args.len() == 1 {
                managed_setup(&host)?
            } else {
                system_setup(&host, &args[1..])?
            }
        }
        "doctor" if args.len() == 1 => selected()?,
        _ => return Err(format!("usage: zeo {command} wasm")),
    };
    println!(
        "WASI component tools ({}, {}):",
        selection.platform, selection.source
    );
    for (name, tool) in [
        ("SDK", &selection.sdk),
        ("linker", &selection.linker),
        ("runtime", &selection.runtime),
        ("validator", &selection.validator),
        ("bindings", &selection.bindgen),
    ] {
        println!("  {name}: {} [{}]", tool.version, tool.path.display());
    }
    println!("  sysroot: {}", selection.sysroot.display());
    println!("  receipt: {}", root()?.join("selection.json").display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::host_for;

    #[test]
    fn arm64_hosts_select_preview_3_assets() {
        let cases = [
            (
                "linux",
                "aarch64-linux",
                [
                    ("wasi-sdk-34.0-arm64-linux.tar.gz", "clang"),
                    ("wasmtime-v49.0.1-aarch64-linux.tar.xz", "wasmtime"),
                    ("wasm-tools-1.259.0-aarch64-linux.tar.gz", "wasm-tools"),
                    ("wit-bindgen-0.62.0-aarch64-linux.tar.gz", "wit-bindgen"),
                ],
            ),
            (
                "windows",
                "aarch64-windows",
                [
                    ("wasi-sdk-34.0-arm64-windows.tar.gz", "clang.exe"),
                    ("wasmtime-v49.0.1-aarch64-windows.zip", "wasmtime.exe"),
                    ("wasm-tools-1.259.0-aarch64-windows.zip", "wasm-tools.exe"),
                    ("wit-bindgen-0.62.0-aarch64-windows.zip", "wit-bindgen.exe"),
                ],
            ),
        ];
        for (os, platform, filenames) in cases {
            let host = host_for("aarch64", os).unwrap();
            assert_eq!(host.platform, platform);
            for (asset, (archive, executable)) in host.assets.iter().zip(filenames) {
                assert_eq!(asset.url.rsplit('/').next(), Some(archive));
                assert_eq!(asset.executable, executable);
            }
        }
    }

    #[test]
    fn unsupported_hosts_fail_with_supported_platforms() {
        for (arch, os) in [("x86_64", "macos"), ("riscv64", "linux")] {
            let Err(message) = host_for(arch, os) else {
                panic!("unexpected support for {arch}-{os}");
            };
            assert!(
                message.contains("Windows and Linux x64 and arm64"),
                "{message}"
            );
        }
    }
}
