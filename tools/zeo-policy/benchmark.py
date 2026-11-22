# /// script
# requires-python = ">=3.11"
# dependencies = ["wasmtime==51.0.0"]
# ///
"""Collect paired plain/policy samples for the policy-io guest."""

import argparse
import hashlib
import json
import platform
import statistics
import tempfile
from importlib.metadata import version
from pathlib import Path
from time import perf_counter_ns

import zeo_policy as policy
import wasmtime as wt


def instantiate_plain(engine, module, assets):
    store = policy.configure_store(engine, assets)
    linker = wt.Linker(engine)
    linker.define_wasi()
    return store, linker.instantiate(store, module)


def sample(mode, guest, manifest, assets):
    times = {}

    def timed(key, fn, *args):
        begin = perf_counter_ns()
        result = fn(*args)
        times[key] = (perf_counter_ns() - begin) / 1000
        return result

    if mode == "policy":
        request = timed("manifest_us", policy.read_request, manifest)
    engine, module = timed("compile_us", policy.compile_module, guest)
    if mode == "policy":
        timed("imports_us", policy.check_imports, module)
        timed("launch_check_us", policy.check_launch, request, module, assets, "small")
    instantiate = policy.instantiate if mode == "policy" else instantiate_plain
    store, instance = timed("instantiate_us", instantiate, engine, module, assets)
    times["startup_us"] = sum(times.values())
    exports = instance.exports(store)
    for entry, expected in (("small", 128 * 64), ("large", 8 << 20)):
        call = exports[entry]
        if call(store) != expected:
            raise RuntimeError(f"{entry}: warmup byte count mismatch")
        begin = perf_counter_ns()
        count = call(store)
        elapsed = perf_counter_ns() - begin
        if count != expected:
            raise RuntimeError(f"{entry}: expected {expected} bytes, got {count}")
        if entry == "small":
            times["small_us_per_file"] = elapsed / 1000 / 128
        else:
            times["bulk_MiB_s"] = 8e9 / elapsed
    return times


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("guest", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--pairs", type=int, default=40)
    args = parser.parse_args()
    if args.pairs < 2 or args.pairs % 2:
        parser.error("--pairs must be a positive even count")
    samples = []
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        assets = root / "assets"
        assets.mkdir()
        for i in range(128):
            (assets / f"s{i:03}").write_bytes(b"x" * 64)
        (assets / "bulk").write_bytes(b"x" * (8 << 20))
        manifest = root / "policy.toml"
        manifest.write_text('assets = "required"')
        for pair in range(-2, args.pairs):
            modes = ("plain", "policy") if pair % 2 == 0 else ("policy", "plain")
            row = {mode: sample(mode, args.guest, manifest, assets) for mode in modes}
            if pair >= 0:
                samples.append(row)
    report = dict(host=platform.system(), kernel=platform.release(), python=platform.python_version(),
                  wasmtime=version("wasmtime"), bytes=args.guest.stat().st_size,
                  sha256=hashlib.sha256(args.guest.read_bytes()).hexdigest(), samples=samples)
    with args.output.open("x") as output:
        json.dump(report, output, indent=2)
    for mode in ("plain", "policy"):
        print(mode, {k: round(statistics.median(row[mode][k] for row in samples), 2)
                     for k in samples[0][mode]})


if __name__ == "__main__":
    main()
