import { existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { compiler, configureNativeTools, output, root, run, suffix, windows } from "./runtime.ts";
import { main as vendorMain } from "../examples/fetch_vendor.ts";

const examples = join(root, "examples");

export function runFile(file: string, profile: string) {
    if (!["debug", "iteration", "shipping"].includes(profile)) throw Error("Invalid profile");
    configureNativeTools();
    const zeo = compiler();
    mkdirSync(output, {recursive: true});
    const dir = mkdtempSync(join(output, "run-"));
    try {
        const exe = join(dir, "program" + suffix);
        run(zeo, ["build", resolve(file), "-o", exe, "--profile", profile, "--runtime-checks", "on"]);
        const result = spawnSync(exe, [], {stdio: "inherit"});
        if (result.error) throw result.error;
        process.exitCode = result.status ?? 1;
    } finally {
        rmSync(dir, {recursive: true});
    }
}

async function fetchDependencies(zeo: string, path: string) {
    if (await vendorMain([], path)) throw Error("Vendor fetch failed");
    run(zeo, ["fetch", "package.toml"], path);
}

async function verifyPackage(zeo: string, path: string, name: string) {
    const invoke = (...args: string[]) => run(zeo, args, path);
    if (existsSync(join(path, "vendor.json"))) await fetchDependencies(zeo, path);
    if (name === "zeo-lib-from-c") return hostTest(zeo, path);
    if (name === "lz4-inspector") {
        run("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "prepare.ps1"], path);
        const exe = join(output, name + suffix);
        invoke("build", "package.toml", "-o", exe);
        invoke("test", "package.toml");
        run("uv", ["run", "--no-project", "--with", "pywinpty==3.1.2", "python", "smoke.py", exe], path);
        return;
    }
    invoke("run", "package.toml", "--target", "app");
    if (name === "cpp-nlohmann-json") invoke("run", "package.toml", "--target", "direct");
    if (name === "cpp-imgui" && windows) invoke("check", "package.toml", "--target", "gui");
    invoke("test", "package.toml", "--target", "app");
}

export async function verify(filter?: string) {
    configureNativeTools();
    const zeo = compiler();
    mkdirSync(output, {recursive: true});
    let passed = 0;
    const failures: string[] = [];
    for (const entry of readdirSync(examples, {withFileTypes: true})) {
        const name = entry.name;
        if (filter === "--loose" && !entry.isFile()) continue;
        if (filter === "--packages" && !entry.isDirectory()) continue;
        if (name === "build" || name.startsWith(".") || (!entry.isDirectory() && !name.endsWith(".zeo"))) continue;
        if (name === "lz4-inspector" && !windows) {
            console.log("SKIP Windows-only inspector");
            continue;
        }
        const path = join(examples, name);
        try {
            if (entry.isFile()) {
                const program = join(output, name.slice(0, -4) + suffix);
                run(zeo, ["build", path, "-o", program]);
                run(program, [], root, name === "rectangle.zeo" ? 0 : 42);
            } else if (existsSync(join(path, "package.toml"))) {
                await verifyPackage(zeo, path, name);
            } else {
                const files = readdirSync(path).filter(f => f.endsWith(".zeo"));
                if (!files.length) throw Error("No example entry point");
                for (const file of files) run(zeo, ["run", file], path);
            }
            console.log("PASS", name);
            passed++;
        } catch (error) {
            console.error("FAIL", name, String(error));
            failures.push(name);
        }
    }
    console.log(passed, "passed,", failures.length, "failed", failures.join(", "));
    if (!passed || failures.length) process.exitCode = 1;
}

function hostTest(zeo: string, cwd: string, step?: string) {
    const invoke = (...args: string[]) => run(zeo, args, cwd);
    if (!step || step === "check") {
        invoke("fmt", "--check", "src");
        invoke("lint", "--deny-warnings", "--target", "packetlib");
        for (const target of ["packetlib", "packetlib_shared"]) invoke("check", "package.toml", "--target", target);
    }
    if (!step || step === "test") invoke("test");
    if (step === "test" || step === "check") return;
    const archive = windows ? "build/packetlib.lib" : "build/libpacketlib.a";
    const shared = windows ? "build/packetlib_shared.dll" : "build/libpacketlib_shared.so";
    invoke("build", "package.toml", "--target", "packetlib", "-o", archive);
    invoke("build", "package.toml", "--target", "packetlib_shared", "-o", shared);
    for (const name of ["host_c", "host_cpp", "host_c_shared"]) {
        const cpp = name === "host_cpp";
        const dynamic = name === "host_c_shared";
        const standard = cpp ? "c++17" : "c11";
        const source = cpp ? "host/host_main.cpp" : "host/host_main.c";
        const exe = "build/" + name + suffix;
        if (windows) {
            run("cl", ["/nologo", "/std:" + standard, ...(cpp ? ["/EHsc"] : []), "/W4", "/Iinclude",
                "/Fo:build/" + name + ".obj", source, dynamic ? "build/packetlib_shared.lib" : archive, "/Fe:" + exe], cwd);
        } else {
            run(cpp ? "c++" : "cc", ["-std=" + standard, "-Wall", "-Wextra", "-Iinclude", source,
                dynamic ? shared : archive, ...(dynamic ? ["-Wl,-rpath,$ORIGIN"] : []), "-o", exe], cwd);
        }
        if (step !== "build") run(join(cwd, exe), [], cwd);
    }
}

export async function packageCommand(args: string[]) {
    const cwd = process.cwd();
    const [action, step] = args;
    if (dirname(cwd) !== examples || !existsSync(join(cwd, "package.toml")) || lstatSync(cwd).isSymbolicLink()) throw Error("Run from an example package");
    if (action === "clean" && args.length !== 1) throw Error("Unexpected cleanup arguments");
    const vendor = existsSync(join(cwd, "vendor.json"));
    if (action === "fetch" && !vendor) throw Error("No vendor manifest");
    if (action === "fetch") return fetchDependencies(compiler(), cwd);
    if (action === "clean") {
        if (!vendor && cwd !== join(examples, "zeo-lib-from-c")) throw Error("Unknown clean target");
        if (await vendorMain(["--clean"], cwd)) throw Error("Vendor cleanup failed");
        return;
    }
    configureNativeTools();
    const zeo = compiler();
    if (action === "host-test" && (!step || ["check", "test", "run", "build"].includes(step))) return hostTest(zeo, cwd, step);
    if (action === "fmt") return run(zeo, ["fmt", "src"], cwd);
    if (!["check", "test", "run", "build"].includes(action)) throw Error("Unknown package command");
    if (args.length !== 1 && (args.length !== 3 || step !== "--target")) throw Error("Expected --target NAME");
    run(zeo, [action, "package.toml", "--target", args[2] ?? "app"], cwd);
}
