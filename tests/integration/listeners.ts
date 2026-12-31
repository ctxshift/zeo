import assert from "node:assert/strict";
import { closeSync, copyFileSync, mkdirSync, openSync, unlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, succeed, type Context } from "./support.ts";

export function runListener(context: Context, executable: string, role: "tcp" | "udp") {
    if (process.platform !== "win32") return context.run(executable);

    // Windows Firewall identifies applications by path. Hold the lock through exit.
    const directory = join(process.env.LOCALAPPDATA ?? tmpdir(), "Zeo", "integration-listeners");
    mkdirSync(directory, { recursive: true });
    const application = join(directory, `${role}.exe`);
    const lock = `${application}.lock`;
    const file = openSync(lock, "wx");
    try {
        copyFileSync(executable, application);
        return context.run(application);
    } finally {
        closeSync(file);
        unlinkSync(lock);
    }
}

export function runTcpProgram(context: Context, source: string): void {
    const workspace = context.workspace();
    succeed(workspace.programCommand(source, true));
    const result = runListener(context, workspace.executable(), "tcp");
    assert.equal(result.status, 42, describe(result));
}
