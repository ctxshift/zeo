mod common;

#[test]
fn fs_dir_stat_random_bytes_and_udp_work_end_to_end() {
    let tmp = common::next_temp_dir("zeo-os-primitives");
    let data_dir = tmp.join("beam_dir");
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::write(data_dir.join("alpha.beam"), b"FOR1\x00\x00\x00\x04BEAM").unwrap();
    std::fs::write(data_dir.join("beta.txt"), b"hello").unwrap();

    let src = tmp.join("main.zeo");
    let exe = tmp.join(if cfg!(windows) { "app.exe" } else { "app" });

    let dir_str = data_dir.to_str().unwrap().replace('\\', "/");
    let file_str = data_dir
        .join("alpha.beam")
        .to_str()
        .unwrap()
        .replace('\\', "/");

    let code = format!(
        r#"use std;

fn main() -> i32 {{
    if !std.fs.is_dir("{dir_str}") {{ return 1; }}
    if std.fs.is_file("{dir_str}") {{ return 2; }}
    if !std.fs.is_file("{file_str}") {{ return 3; }}
    if std.fs.is_dir("{file_str}") {{ return 4; }}

    match std.fs.stat_size("{file_str}") {{
        Result.Ok(sz) => {{
            if sz != 12 {{ return 5; }}
        }}
        Result.Err(_) => return 6,
    }}

    var storage: [u8; 512] = [0; 512];
    var alloc = std.mem.fixed(&mut storage);
    defer std.mem.end(move alloc);

    {{
        var listing_buf = std.mem.allocate_or_panic(&mut alloc, 256, 0);
        defer std.mem.release(move listing_buf);
        const listing_len: usize = match std.fs.read_dir("{dir_str}", std.mem.slice_mut(&mut listing_buf)) {{
            Result.Ok(n) => n,
            Result.Err(_) => return 7,
        }};
        if listing_len < 19 {{ return 8; }}
        const listing = std.mem.slice(&listing_buf);
        var found_alpha: bool = false;
        var i: usize = 0;
        while i + 10 <= listing_len {{
            if listing[i] == 97 && listing[i + 1] == 108 && listing[i + 2] == 112 && listing[i + 3] == 104 && listing[i + 4] == 97 && listing[i + 5] == 46 && listing[i + 6] == 98 && listing[i + 7] == 101 && listing[i + 8] == 97 && listing[i + 9] == 109 {{
                found_alpha = true;
            }}
            i += 1;
        }}
        if !found_alpha {{ return 9; }}
    }}

    {{
        var r = std.mem.allocate_or_panic(&mut alloc, 64, 0);
        defer std.mem.release(move r);
        match std.os.random_bytes(std.mem.slice_mut(&mut r)) {{
            Result.Ok => {{}}
            Result.Err(_) => return 10,
        }}
        const s = std.mem.slice(&r);
        var same: bool = true;
        for j in 0..32 {{
            if s[j] != s[j + 32] {{
                same = false;
            }}
        }}
        if same {{ return 12; }}
    }}

    var srv = match std.net.udp_bind("127.0.0.1", 0) {{
        Result.Ok(s) => move s,
        Result.Err(_) => return 13,
    }};
    const port: u16 = std.net.udp_port(&srv);
    if port == 0 || std.net.udp_fd(&srv) == 0 {{
        std.net.close_udp(move srv);
        return 14;
    }}
    match std.net.set_nonblocking(&srv, false) {{
        Result.Ok => {{}}
        Result.Err(_) => {{
            std.net.close_udp(move srv);
            return 15;
        }}
    }}

    var cli = match std.net.udp_bind("127.0.0.1", 0) {{
        Result.Ok(s) => move s,
        Result.Err(_) => {{
            std.net.close_udp(move srv);
            return 16;
        }}
    }};
    {{
        var msg_buf = std.mem.allocate_or_panic(&mut alloc, 4, 0);
        defer std.mem.release(move msg_buf);
        {{
            const m = std.mem.slice_mut(&mut msg_buf);
            m[0] = 112;
            m[1] = 105;
            m[2] = 110;
            m[3] = 103;
        }}
        match std.net.udp_send_to(&mut cli, "127.0.0.1", port, std.mem.slice(&msg_buf)) {{
            Result.Ok(sent) => {{
                if sent != 4 {{
                    std.net.close_udp(move cli);
                    std.net.close_udp(move srv);
                    return 17;
                }}
            }}
            Result.Err(_) => {{
                std.net.close_udp(move cli);
                std.net.close_udp(move srv);
                return 18;
            }}
        }}
    }}

    var recv_buf = std.mem.allocate_or_panic(&mut alloc, 16, 0);
    defer std.mem.release(move recv_buf);
    match std.net.udp_recv(&mut srv, std.mem.slice_mut(&mut recv_buf)) {{
        Result.Ok(got) => {{
            const rb = std.mem.slice(&recv_buf);
            if got != 4 || rb[0] != 112 || rb[1] != 105 || rb[2] != 110 || rb[3] != 103 {{
                std.net.close_udp(move cli);
                std.net.close_udp(move srv);
                return 19;
            }}
        }}
        Result.Err(_) => {{
            std.net.close_udp(move cli);
            std.net.close_udp(move srv);
            return 20;
        }}
    }}

    std.net.close_udp(move cli);
    std.net.close_udp(move srv);
    return 0;
}}
"#
    );
    std::fs::write(&src, code).unwrap();

    let built = common::zeo_bin()
        .args(["build", src.to_str().unwrap(), "-o", exe.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "zeo build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );

    let run = std::process::Command::new(&exe).output().unwrap();
    assert!(
        run.status.success(),
        "app exited with {:?}\nstdout: {}\nstderr: {}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
