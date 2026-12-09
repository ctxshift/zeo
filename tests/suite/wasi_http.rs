use crate::common;
use common::wasi::{Trial, installed_tools};
use std::process::Command;

#[test]
fn native_wit_adapter_serves_http_with_zeo_export() {
    native_wit_adapter_serves_http("0.3.0");
}

#[test]
fn native_wit_adapter_serves_http_031_with_zeo_export() {
    native_wit_adapter_serves_http("0.3.1");
}

fn native_wit_adapter_serves_http(version: &str) {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = std::fs::read_to_string(trial.0.join("package.toml")).unwrap();
    std::fs::write(
        trial.0.join("package.toml"),
        format!(
            "wasi-sources = ['src/native/http.c']\n{}wit-bindings = 'native'\n",
            manifest.replace(
                "wasi:cli/command@0.3.0",
                &format!("wasi:http/service@{version}")
            )
        ),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("src/native")).unwrap();
    std::fs::write(
        trial.0.join("src/native/http.c"),
        include_str!("../fixtures/http_native_service.c"),
    )
    .unwrap();
    trial.source("export C fn http_probe_status() -> u16 { return 200; } export C fn http_probe_outbound_enabled() -> i32 { return 0; }");
    let artifact = trial.build("iteration");
    let inspected = Command::new(&tools.validator)
        .args(["component", "wit"])
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(inspected.status.success());
    let wit = String::from_utf8_lossy(&inspected.stdout);
    assert!(
        wit.contains(&format!("export wasi:http/handler@{version};")),
        "{wit}"
    );
    assert!(
        wit.contains(&format!("import wasi:http/client@{version};")),
        "{wit}"
    );
    let occupied = TcpListener::bind("127.0.0.1:0").unwrap();
    let denied = common::zeo_bin()
        .current_dir(&trial.0)
        .args([
            "serve",
            "--target",
            "app",
            "--addr",
            &occupied.local_addr().unwrap().to_string(),
        ])
        .output()
        .unwrap();
    drop(occupied);
    assert!(!denied.status.success());
    assert!(
        String::from_utf8_lossy(&denied.stderr)
            .contains("pass --allow-net all to grant outbound HTTP")
    );

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let shutdown_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let shutdown_address = shutdown_listener.local_addr().unwrap();
    drop(listener);
    drop(shutdown_listener);
    let stderr_path = trial.0.join("server-stderr.txt");
    let mut server = common::zeo_bin()
        .current_dir(&trial.0)
        .args([
            "serve",
            "--target",
            "app",
            "--addr",
            &address.to_string(),
            "--shutdown-addr",
            &shutdown_address.to_string(),
            "--allow-net",
            "all",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create(&stderr_path).unwrap())
        .spawn()
        .unwrap();
    let response = (0..300).find_map(|_| {
        let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_millis(100))
        else {
            std::thread::sleep(Duration::from_millis(100));
            return None;
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        Some(bytes)
    });
    let response = response.unwrap_or_else(|| {
        let _ = server.kill();
        let _ = server.wait();
        panic!(
            "Wasmtime did not start HTTP service within 30 seconds: {}",
            std::fs::read_to_string(&stderr_path).unwrap()
        );
    });
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                let mut stream =
                    TcpStream::connect_timeout(&address, Duration::from_secs(2)).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                stream
                    .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                    .unwrap();
                let mut bytes = String::new();
                stream.read_to_string(&mut bytes).unwrap();
                assert!(bytes.starts_with("HTTP/1.1 200"), "{bytes}");
                assert!(bytes.split_once("\r\n\r\n").unwrap().1.contains("ok\n"));
            });
        }
    });
    TcpStream::connect(shutdown_address).unwrap();
    let shutdown_timeout = Duration::from_secs(15);
    let deadline = Instant::now() + shutdown_timeout;
    let status = loop {
        if let Some(status) = server.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = server.kill();
            let _ = server.wait();
            panic!(
                "service did not stop within {shutdown_timeout:?} ({address}, {shutdown_address}): {}",
                std::fs::read_to_string(&stderr_path).unwrap()
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(status.success(), "service did not stop cleanly: {status}");
    let response = String::from_utf8(response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.split_once("\r\n\r\n").unwrap().1.contains("ok\n"));
}
