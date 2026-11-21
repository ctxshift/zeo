"""Measure caller-owned task layouts with the selected native C compiler."""
import argparse
import report_paths
import os
from pathlib import Path
import re

import run


def measure(compiler, fixture, output, timeout=300):
    output.mkdir(parents=True, exist_ok=False)
    emitted = output / "c"
    command = [str(compiler), "emit-c", str(fixture), "-o", str(emitted)]
    report = {"emit": run.command(command, timeout), "probes": []}
    report["emit"]["command"] = command
    if report["emit"]["exit"] != 0:
        report["failure"] = "C emission failed"
        return report
    native = os.environ.get("CC", "cl" if os.name == "nt" else "cc")
    for index, source in enumerate(sorted(emitted.glob("*.c"))):
        code = source.read_text(encoding="utf-8")
        slots = re.findall(r"typedef struct \{ \w+_frame live; zeo_worker worker; \} (\w+);", code)
        if not slots:
            continue
        frames = re.findall(r"\} (\w+_frame);", code)
        local_slots = re.findall(r"typedef union \{ unsigned char vacant; \w+_frame live; \} (\w+);", code)
        types = sorted(set([*slots, *local_slots, *frames, "zeo_worker"]))
        probe = output / f"probe{index}.c"
        executable = output / f"probe{index}.exe"
        # The backend emits all layouts before this declaration-section marker.
        # Compile those exact declarations; application bodies need not be linked.
        declarations, separator, _ = code.partition("#define ZEO_EXPORT\n")
        if not separator or any(name not in declarations for name in types):
            raise ValueError("generated C declaration boundary changed")
        body = declarations + '\n#include <stdio.h>\nint main(void) {\n'
        body += "".join(f'printf("{name} %zu\\n", sizeof({name}));\n' for name in types)
        probe.write_text(body + "return 0; }\n", encoding="utf-8")
        if Path(native).stem.lower() in {"cl", "clang-cl"}:
            args = [native, "/nologo", "/std:c11", "/O2", "/Gy", "/Gw", str(probe),
                    f"/Fo{output / f'probe{index}.obj'}", f"/Fe{executable}", "/link", "/OPT:REF"]
        else:
            args = [native, "-std=c11", "-O2", "-ffunction-sections", "-fdata-sections", "-pthread",
                    str(probe), "-Wl,--gc-sections", "-o", str(executable)]
        record = {"source_unit": source.name, "source_sha256": run.digest(source),
                  "probe_sha256": run.digest(probe),
                  "command": args, "build": run.command(args, timeout), "cpu_slots": slots,
                  "local_slots": local_slots}
        report["probes"].append(record)
        if record["build"]["exit"] != 0:
            report["failure"] = "native layout probe failed"
            continue
        record["run"] = run.command([str(executable)], timeout)
        if record["run"]["exit"] != 0:
            report["failure"] = "layout probe execution failed"
            continue
        record["bytes"] = {name: int(size) for name, size in
                           (line.split() for line in record["run"]["stdout"].splitlines())}
    if not report["probes"]:
        report["failure"] = "no caller-owned CPU storage found"
    return report


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--compiler", type=Path, required=True)
    cli.add_argument("--fixture", type=Path, required=True)
    cli.add_argument("--output", type=Path, required=True)
    args = cli.parse_args()
    report = measure(args.compiler.resolve(), args.fixture.resolve(), args.output.resolve())
    (args.output / "report.json").write_text(report_paths.dumps(report), encoding="utf-8")
    raise SystemExit(int("failure" in report))
