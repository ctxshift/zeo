"""Compare the native Zeo lexer with the pinned Rust seed's lexer and decoders."""

import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess


ROOT = Path(__file__).resolve().parents[1]
SEED = "b5e698e39a356f5495461ce2b74c758d22140e81"
RUST_LEXER = "src/frontend/syntax/lexer.rs"
CORPUS = (
    "compiler/src",
    "src/codegen/runtime",
    "tests/fixtures",
    "examples/verified-parity",
    "benchmarks/fixtures",
)

# These inputs are bytes so checkout settings cannot change BOMs, CRLF or EOF.
LITERALS = {
    "empty": b"",
    "comments": b"\xef\xbb\xbf // \xce\xbb\r\n/*/ fn /**/ /* nested /* */ end // no LF",
    "keywords": (
        b"fn const var return if else while break continue true false pub private use cpp "
        b"import from as type static mut resource struct enum interface impl for in comptime "
        b"unsafe async where extern yield match defer errdefer move try await ref dyn closure "
        b"fn_ _ x42 'a '_1 'fn c test law requires ensures dispatch repr derive"
    ),
    "operators": (
        b"..= .. ... . <<= << <= < >>= >> >= > -> => == != && || "
        b"+= -= *= /= %= &= |= ^= (){}[];:,=!<>-.+*/%~&|^"
    ),
    "number-boundaries": (
        b"0 0x 0xAF_ff 0Xab 0b1010_0000 0o777 0b2 0o8 0xG 123_ 123abc "
        b"0_1 1_2.3_4e+5_6 1. 1..2 1..=2 1.e2 .2 1e- 1E+ 1e+-2 "
        b"255 256 -128 -129 18446744073709551615 18446744073709551616 "
        b"170141183460469231731687303715884105727 -170141183460469231731687303715884105728 "
        b"340282366920938463463374607431768211455 340282366920938463463374607431768211456 "
        b"3.4028234663852886e38 1.7976931348623157e308 1e309 1e-10000 "
        b"1e+9223372036854775808 1e-9223372036854775809"
    ),
    "long-number": b"9" * 1024 + b"e-" + b"9" * 1024,
    "decoded": (
        rb'''"" b"" b'a' b'\0' b'\xFF' "\0\n\r\t\"\'\\"
b"\0\n\r\t\"\'\\\x00\xFE\xFF"
"\u{0}\u{7f}\u{80}\u{7ff}\u{800}\u{d7ff}\u{e000}\u{ffff}\u{10000}\u{10ffff}"
"\xc3\xa9" ''' + '"é λ 🙂"'.encode()
    ),
    "invalid-escapes": (
        rb'''"\q" "\x" "\x1" "\xQ1" "\xff" "\xc3" "\u" "\u1" "\u{}" "\u{X}"
"\u{12" "\u{1234567}" "\u{d800}" "\u{110000}" b"\u{1}" b'' b'ab' b'\x' next'''
    ),
    "nonascii-byte-literals": 'b"é" b\'λ\' "🙂" b"xé" next'.encode(),
    "unicode-escape-digit": '"\\u{é}" "\\🙂" next'.encode(),
    "escaped-linefeed": b'"before\\\nafter" next',
}

# Each failure discards just the middle segment. Compare both surviving
# segments separately with the Rust scanner, which stops at the first error.
RECOVERY = {
    "unexpected-ascii": (b"before ", b"@", b" after"),
    "unexpected-unicode": ('"é"\r\nbefore '.encode(), "🙂".encode(), b" after"),
    "nul": (b"before ", b"\0", b" after"),
    "vertical-tab": (b"before ", b"\x0b", b" after"),
    "midfile-bom": (b"before ", b"\xef\xbb\xbf", b" after"),
    "stranded-quote": (b"before ", b"'", b" 12 after"),
    "string-newline": (b"before ", b'"open\r', b"\nafter"),
    "byte-string-newline": (b"before ", b'b"open\n', b"after"),
    "byte-character-newline": (b"before ", b"b'o\n", b"after"),
    "escaped-crlf": (b"before ", b'"open\\\r\n', b"after"),
    "truncated-comment": (b"before ", b"/* incomplete", b""),
    "truncated-string": (b"before ", b'"open', b""),
    "truncated-string-escape": (b"before ", b'"open\\', b""),
    "truncated-byte-string": (b"before ", b'b"open', b""),
    "truncated-byte-character": (b"before ", b"b'\\", b""),
    "truncated-prefix": (b"", b"/*", b""),
}


def require(condition, message):
    if not condition:
        raise SystemExit(message)


class Run:
    def __init__(self, output, driver):
        self.output = output
        self.oracle = output / ("lexer-oracle.exe" if os.name == "nt" else "lexer-oracle")
        self.logs = output / "logs"
        self.inputs = output / "inputs"
        empty_path = output / "empty-path"
        for directory in (self.logs, self.inputs, empty_path):
            directory.mkdir()
        standalone = output / "standalone"
        standalone.mkdir()
        self.driver = standalone / driver.name
        shutil.copyfile(driver, self.driver)
        self.driver.chmod(0o755)
        self.driver_env = {"PATH": str(empty_path)}
        if os.name == "nt":
            self.driver_env["SYSTEMROOT"] = os.environ["SYSTEMROOT"]
        self.counts = dict(files=0, tokens=0, lexical_errors=0, literal_errors=0, recovered=0)

    def command(self, label, *argv, env=None, timeout=60):
        result = subprocess.run(argv, cwd=self.inputs, env=env, capture_output=True, timeout=timeout)
        (self.logs / f"{label}.stdout").write_bytes(result.stdout)
        (self.logs / f"{label}.stderr").write_bytes(result.stderr)
        (self.logs / f"{label}.json").write_text(
            json.dumps({"argv": list(map(str, argv)), "cwd": str(self.inputs), "exit": result.returncode}) + "\n",
            encoding="utf-8",
        )
        return result

    def build_oracle(self):
        version = self.command("rustc-version", "rustc", "-vV")
        require(version.returncode == 0, f"could not identify the Rust toolchain; see {self.logs}")
        result = self.command("git-lexer", "git", "-C", ROOT, "show", f"{SEED}:{RUST_LEXER}")
        require(result.returncode == 0, f"could not read pinned Rust lexer; see {self.logs}")
        source = self.output / "rust-lexer.rs"
        source.write_bytes(result.stdout)
        env = {**os.environ, "ZEO_LEXER_REFERENCE": str(source)}
        result = self.command(
            "build-oracle", "rustc", "--edition=2024", ROOT / "benchmarks/lexer_oracle.rs",
            "-o", self.oracle, env=env,
        )
        require(result.returncode == 0, f"could not build the Rust oracle; see {self.logs}")
        return sha256(source.read_bytes()).hexdigest()

    def fixture(self, name, data):
        path = self.inputs / f"{name}.zeo"
        path.write_bytes(data)
        return path

    def reference(self, name, path):
        result = self.command(f"{name}-rust", self.oracle, path)
        require(result.returncode in (0, 1, 2), f"{name}: Rust oracle failed; see {self.logs}")
        errors = []
        for row in result.stderr.decode("utf-8").splitlines():
            start, end, message = row.split("\t", 2)
            errors.append((int(start), int(end), message))
        require(bool(errors) == bool(result.returncode), f"{name}: inconsistent Rust oracle exit status")
        return rows(result.stdout), errors, result.returncode == 2

    def candidate(self, name, path, status, data):
        result = self.command(
            f"{name}-zeo", self.driver, "lex", path, "--diagnostic-format=json", env=self.driver_env,
        )
        require(result.returncode == status, f"{name}: expected driver exit {status}; see {self.logs}")
        errors = []
        # JSON paths may contain Unicode line separators inside a string.
        for row in result.stderr.splitlines():
            diagnostic, = json.loads(row)["diagnostics"]
            span = diagnostic["primary"]
            require(diagnostic["code"] == "E0001" and diagnostic["severity"] == "error",
                    f"{name}: wrong diagnostic category")
            require(Path(span["path"]) == path, f"{name}: lost source identity")
            start, end = span["byte_start"], span["byte_end"]
            require(0 <= start <= end <= len(data), f"{name}: invalid diagnostic byte span")
            require((span["line"], span["column"]) == position(data, start), f"{name}: wrong start position")
            require((span["end_line"], span["end_column"]) == position(data, end), f"{name}: wrong end position")
            errors.append((start, end, diagnostic["message"]))
        return rows(result.stdout), errors

    def compare(self, name, path, recovery=None, single_byte=False):
        data = path.read_bytes()
        tokens, errors, stopped = self.reference(name, path)
        if stopped:
            if single_byte:
                tokens = [("eof", len(data), len(data))]
            else:
                require(recovery is not None, f"{name}: unexpected Rust scanner failure; see {self.logs}")
                before, rejected, after = recovery
                prefix, prefix_errors, _ = self.reference(
                    f"{name}-before", self.fixture(f"{name}-before", before),
                )
                suffix, suffix_errors, _ = self.reference(
                    f"{name}-after", self.fixture(f"{name}-after", after),
                )
                require(not prefix_errors and not suffix_errors, f"{name}: broken recovery witness")
                skipped = len(before) + len(rejected)
                tokens = prefix[:-1] + [
                    (kind, start + skipped, end + skipped, *decoded)
                    for kind, start, end, *decoded in suffix
                ]
                self.counts["recovered"] += 1
        require(recovery is None or stopped, f"{name}: Rust accepted scanner rejection fixture")
        actual, actual_errors = self.candidate(name, path, int(bool(errors)), data)
        self.compare_stream(name, actual, tokens, actual_errors, errors)
        self.counts["files"] += 1
        self.counts["tokens"] += len(tokens)
        self.counts["lexical_errors" if stopped else "literal_errors"] += len(errors)

    def compare_stream(self, name, actual, tokens, actual_errors, errors):
        require(actual_errors == errors, f"{name}: diagnostic mismatch {actual_errors!r} != {errors!r}")
        if actual != tokens:
            for index, (observed, expected) in enumerate(zip(actual, tokens)):
                if observed != expected:
                    raise SystemExit(f"{name}: token {index} differs: {observed!r} != {expected!r}; see {self.logs}")
            raise SystemExit(f"{name}: token counts differ: {len(actual)} != {len(tokens)}; see {self.logs}")

    def multiple_errors(self):
        data = b"b'' @ \"oops\n ok \"\\Q\" # tail"
        name = "multiple-errors"
        tokens = [
            ("byte-character", 0, 3), ("identifier", 13, 15), ("text", 16, 20),
            ("identifier", 23, 27), ("eof", 27, 27),
        ]
        # Rust stops at its first scanner failure. Check the complete sequence
        # independently, including interleaved literal errors.
        errors = [
            (0, 3, "byte character literal must contain exactly one byte"),
            (4, 4, "unexpected character"),
            (11, 11, "newline in string literal"),
            (17, 17, "unknown string escape"),
            (21, 21, "unexpected character"),
        ]
        actual, diagnostics = self.candidate(name, self.fixture(name, data), 1, data)
        self.compare_stream(name, actual, tokens, diagnostics, errors)
        return len(errors)

    def invalid_source(self):
        path = self.fixture("truncated-utf8", b"fn \xf0\x9f")
        result = self.command(
            "truncated-utf8-zeo", self.driver, "lex", path, "--diagnostic-format=json",
            env=self.driver_env,
        )
        require(result.returncode == 1 and not result.stdout, "invalid UTF-8 reached token output")
        diagnostic, = json.loads(result.stderr)["diagnostics"]
        require(
            diagnostic["code"] == "E9000" and diagnostic["primary"] is None
            and diagnostic["message"] == f"{path}: stream did not contain valid UTF-8",
            "truncated UTF-8 did not produce the expected loading error",
        )


def position(data, offset):
    prefix = data[:offset].decode("utf-8")
    return prefix.count("\n") + 1, len(prefix.rsplit("\n", 1)[-1]) + 1


def rows(data):
    fields = [row.split("\t") for row in data.decode("ascii").splitlines()]
    return [(kind, *map(int, values)) for kind, *values in fields]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--driver", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True, help="new directory for receipts and raw output")
    args = parser.parse_args()
    output = args.out.resolve()
    output.mkdir(parents=True, exist_ok=False)
    run = Run(output, args.driver.resolve())
    digest = run.build_oracle()
    run.compare("unicode-path", run.fixture("line\u2028separator", rb'"\q"'))
    for name, data in LITERALS.items():
        run.compare(name, run.fixture(name, data))
    for name, pieces in RECOVERY.items():
        run.compare(name, run.fixture(name, b"".join(pieces)), recovery=pieces)
    for byte in range(128):
        name = f"ascii-{byte:02x}"
        run.compare(name, run.fixture(name, bytes([byte])), single_byte=True)
    result = run.command("git-corpus", "git", "-C", ROOT, "ls-files", "-z", "--cached",
                         "--others", "--exclude-standard", "--", *CORPUS)
    require(result.returncode == 0, f"could not enumerate the shared corpus; see {run.logs}")
    paths = sorted({path for path in result.stdout.decode("utf-8").split("\0") if path.endswith(".zeo")})
    require(all(any(path.startswith(f"{root}/") for path in paths) for root in CORPUS),
            "missing compiler or shared corpus sources")
    for index, path in enumerate(paths):
        name = f"corpus-{index:03d}"
        run.compare(name, run.fixture(name, (ROOT / path).read_bytes()))
    recovery_errors = run.multiple_errors()
    run.invalid_source()
    report = {
        "seed": SEED,
        "rust_lexer_sha256": digest,
        "driver_sha256": sha256(run.driver.read_bytes()).hexdigest(),
        "corpus_sources": paths,
        "errors_in_combined_recovery_witness": recovery_errors,
        "truncated_utf8_rejected": True,
        **run.counts,
    }
    (output / "report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(f"Lexer agreement on {run.counts} across {len(paths)} shared corpus sources. See {output}")


if __name__ == "__main__":
    main()
