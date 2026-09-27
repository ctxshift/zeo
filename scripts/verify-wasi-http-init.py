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
        assert 'package = "zeo-http", version = "0.2.4"' in manifest
        run(zeo, project, "fmt", "--check")
        run(zeo, project, "fmt", "tests/package.toml", "--check")
        run(zeo, project, "fetch", "package.toml")
        run(zeo, project, "fetch", "tests/package.toml")
        run(zeo, project, "check", "--locked")
        named = run(zeo, project, "test", "tests/package.toml", "--locked")
        assert "1 passed; 0 failed" in named.stdout, named.stdout
        run(zeo, project, "build", "--locked")
        with HTTPServer(("127.0.0.1", 0), Handler) as server:
            thread = Thread(target=server.serve_forever, daemon=True)
            thread.start()
            url = f"http://127.0.0.1:{server.server_port}/"
            try:
                run(zeo, project, "run", "--locked", "--", url, success=False)
                allowed = run(
                    zeo, project, "run", "--locked", "--allow-net", "all", "--", url
                )
                assert "HTTP 200 OK" in allowed.stdout, allowed.stdout
            finally:
                server.shutdown()
                thread.join()
    print("Fresh WASI HTTP command template passed")


if __name__ == "__main__":
    main()
