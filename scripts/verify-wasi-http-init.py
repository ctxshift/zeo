"""Check a fresh HTTP command template against private releases and a local server."""

import argparse
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import subprocess
import tempfile
from threading import Thread


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Length", "6")
        self.end_headers()
        self.wfile.write(b"zeo-ok")

    def log_message(self, _format, *_args):
        pass


def run(zeo, project, *args, success=True):
    result = subprocess.run(
        [zeo, *args], cwd=project, text=True, capture_output=True, timeout=90
    )
    if (result.returncode == 0) != success:
        raise AssertionError(
            f"zeo {' '.join(args)} exited {result.returncode}\n"
            f"stdout:\n{result.stdout}\nstderr:\n{result.stderr}"
        )
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--zeo", required=True)
    args = parser.parse_args()
    zeo = str(Path(args.zeo).resolve())
    with tempfile.TemporaryDirectory(prefix="zeo-http-init-") as directory:
        project = Path(directory) / "http-command"
        run(zeo, directory, "init", str(project), "--template", "wasi-http-command")
        manifest = (project / "package.toml").read_text()
        assert 'package = "zeo-http", version = "0.2.5"' in manifest
        run(zeo, project, "fmt", "--check")
        run(zeo, project, "fmt", "tests/package.toml", "--check")
        run(zeo, project, "fetch", "package.toml")
        run(zeo, project, "fetch", "tests/package.toml")
        run(zeo, project, "check", "--locked")
        named = run(zeo, project, "test", "--locked")
        assert "1 passed; 0 failed" in named.stdout, named.stdout
        explicit = run(zeo, project, "test", "tests/package.toml", "--locked")
        assert "1 passed; 0 failed" in explicit.stdout, explicit.stdout
        run(zeo, project, "build", "--locked")
        with HTTPServer(("127.0.0.1", 0), Handler) as server:
            thread = Thread(target=server.serve_forever, daemon=True)
            thread.start()
            url = f"http://127.0.0.1:{server.server_port}/"
            try:
                denied = run(zeo, project, "run", "--locked", "--", url, success=False)
                assert "pass --allow-net all to grant outbound HTTP" in denied.stderr, denied.stderr
                assert "matching implementation was not found" not in denied.stderr, denied.stderr
                allowed = run(
                    zeo, project, "run", "--locked", "--allow-net", "all", "--", url
                )
                assert "HTTP 200 OK" in allowed.stdout, allowed.stdout
                missing_url = run(
                    zeo, project, "run", "--locked", "--allow-net", "all", "--", success=False
                )
                assert missing_url.returncode == 6, missing_url.stderr
                assert "usage: app URL" in missing_url.stderr, missing_url.stderr
                assert "backtrace" not in missing_url.stderr, missing_url.stderr
            finally:
                server.shutdown()
                thread.join()
    print("Fresh WASI HTTP command template passed")


if __name__ == "__main__":
    main()
