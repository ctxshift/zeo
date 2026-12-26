import { globSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { cli, command, digest, msvcStyle, nativeCompiler, newDirectory, runCli } from "../shared/harness.ts";
import type { CommandResult } from "../shared/harness.ts";
import { dumps } from "../shared/report_paths.ts";

type Probe = {
    source_unit: string;
    source_sha256: string;
    probe_sha256: string;
    command: string[];
    build: CommandResult;
    cpu_slots: string[];
    local_slots: string[];
    run?: CommandResult;
    bytes?: Record<string, number>;
};

export async function measure(compiler: string, fixture: string, output: string, timeout = 300) {
    newDirectory(output);
    const emitted = join(output, "c");
    const args = [compiler, "emit-c", fixture, "-o", emitted];
    const probes: Probe[] = [];
    const report: { emit: CommandResult; probes: Probe[]; failure?: string } = {
        emit: { ...await command(args, timeout), command: args }, probes,
    };
    if (report.emit.exit !== 0) {
        report.failure = "C emission failed";
        return report;
    }
    const native = nativeCompiler();
    for (const [index, name] of globSync("*.c", { cwd: emitted }).sort().entries()) {
        const source = join(emitted, name), code = readFileSync(source, "utf8").replaceAll("\r\n", "\n");
        const slots = [...code.matchAll(/typedef struct \{ \w+_frame live; zeo_worker worker; \} (\w+);/g)].map(match => match[1]);
        if (!slots.length) continue;
        const frames = [...code.matchAll(/\} (\w+_frame);/g)].map(match => match[1]);
        const localSlots = [...code.matchAll(/typedef union \{ unsigned char vacant; \w+_frame live; \} (\w+);/g)].map(match => match[1]);
        const types = [...new Set([...slots, ...localSlots, ...frames, "zeo_worker"])].sort();
        const probe = join(output, `probe${index}.c`), executable = join(output, `probe${index}.exe`);
        // Compile the emitted declarations ahead of the export marker without the application bodies.
        const marker = code.indexOf("#define ZEO_EXPORT\n");
        const declarations = code.slice(0, marker);
        if (marker === -1 || types.some(type => !declarations.includes(type))) {
            throw new Error("generated C declaration boundary changed");
        }
        const checks = types.map(type => `printf("${type} %zu\\n", sizeof(${type}));\n`).join("");
        writeFileSync(probe, declarations + "\n#include <stdio.h>\nint main(void) {\n" + checks + "return 0; }\n");
        const nativeArgs = msvcStyle(native)
            ? [native, "/nologo", "/std:c11", "/O2", "/Gy", "/Gw", probe,
                `/Fo${join(output, `probe${index}.obj`)}`, `/Fe${executable}`, "/link", "/OPT:REF"]
            : [native, "-std=c11", "-O2", "-ffunction-sections", "-fdata-sections", "-pthread",
                probe, "-Wl,--gc-sections", "-o", executable];
        const record: Probe = {
            source_unit: name, source_sha256: digest(source), probe_sha256: digest(probe),
            command: nativeArgs, build: await command(nativeArgs, timeout), cpu_slots: slots, local_slots: localSlots,
        };
        probes.push(record);
        if (record.build.exit !== 0) {
            report.failure = "native layout probe failed";
            continue;
        }
        record.run = await command([executable], timeout);
        if (record.run.exit !== 0) {
            report.failure = "layout probe execution failed";
            continue;
        }
        record.bytes = Object.fromEntries(record.run.stdout.trim().split(/\r?\n/).map(line => {
            const match = line.trim().match(/^(\w+)\s+(\d+)$/);
            if (!match) throw new Error(`invalid layout probe output: ${line}`);
            return [match[1], Number(match[2])];
        }));
    }
    if (!probes.length) report.failure = "no caller-owned CPU storage found";
    return report;
}

await runCli(import.meta.main, async () => {
    const args = cli("src/runtime/storage.ts --compiler PATH --fixture PATH --output PATH", {
        compiler: { type: "string" }, fixture: { type: "string" }, output: { type: "string" },
    });
    if (!args) return 0;
    const output = resolve(args.required("output"));
    const report = await measure(resolve(args.required("compiler")), resolve(args.required("fixture")), output);
    writeFileSync(join(output, "report.json"), dumps(report));
    return Number(Boolean(report.failure));
});
