import { lstatSync, realpathSync } from "node:fs";
import { basename, dirname, extname, join, resolve } from "node:path";
import { parse } from "smol-toml";
import { archive, extractTar, inventory, memberData, readTar } from "./archive.ts";
import * as io from "./bootstrap-host-io.ts";
import {
    assertNewDirectory, bytes, checked, command, copy, digest, direct, entry, Evidence, EXE, isFile,
    jobs, json, match, mkdir, normalized, parents, require, ROOT, same, saveSorted, sha, sortedJson, toml,
    which, WINDOWS, within, write, type Env, type Inventory, type Lock, type LockedPackage, type PackageManifest,
} from "./common.ts";

export { archive, inventory, match };
export const MANIFEST = "snapshot.json";
export const INDEX = join(ROOT, "docs/bootstrap-snapshot-v1.json");
export const V1_SOURCE_PATHS = ["compiler", "src/codegen/runtime"];
const EMIT_FLAGS = [...io.FLAGS, "--target", "zeo-dev", "--locked"];
const OFFLINE_REGISTRY = "bootstrap";
// These exact support blobs are part of the indexed v1 archive format.
const V1_SUPPORT_REVISION = "29d3fa4fefe2073e132f15b7f3e917afb90e83f3";
const MACHINE_PATH = /(?<![a-z0-9_])(?:[a-z]:[/\\]+|\/(?:home|users|tmp|private\/tmp|mnt\/[a-z]|__w|workspace|workspaces)\/)[^/\\\s"']+/i;
const NATIVE_BINARY_EXTENSIONS = new Set([".a", ".lib", ".o", ".obj", ".so", ".dylib", ".dll", ".exe", ".pdb"]);
const OCTAL_STRING = /(?:\\[0-3][0-7]{2}){2,}/g;
const UTF8 = new TextDecoder("utf-8", { fatal: true });
export const HOSTS: Record<string, [string, string, string]> = {
    "windows-x64": ["Windows", "_M_X64", "x64 MSVC, Windows SDK and native linker"],
    "windows-arm64": ["Windows", "_M_ARM64", "Arm64 MSVC, Windows SDK and native linker"],
    "linux-x64": ["Linux", "__x86_64__", "x64 GCC or Clang, GNU libc and system linker"],
    "linux-arm64": ["Linux", "__aarch64__", "Arm64 GCC or Clang, GNU libc and system linker"],
    "macos-arm64": ["Darwin", "__aarch64__", "Arm64 Apple Clang, macOS SDK and system linker"],
};

interface IndexHost {
    rust_host: string;
    host_io_manifest_sha256: string;
    manifest_sha256: string;
    archive_sha256: string;
}

export interface SnapshotIndex {
    format: number;
    source_revision: string;
    emitted_source_revision: string;
    rust_seed: Record<string, string>;
    host_io_run: string;
    hosts: Record<string, IndexHost>;
}

export interface SnapshotPackage {
    version: string;
    registry: string;
    path: string;
    published_content_hash: string;
    published_manifest_sha256: string;
    published_id: string;
    id?: string;
    projection?: { removed_manifest_tables: string[]; excluded_payload: Inventory };
    content_hash: string;
    notices: string[];
}

export interface SnapshotRecord {
    format: number;
    host: string;
    source_revision: string;
    payload: Inventory;
    dependencies: {
        packages: Record<string, SnapshotPackage>;
        libuv: { archive: string; commit: string; sha256: string; notice_digests: Inventory };
    };
    build: { c_units: string[] };
}

function normalizedText(root: string) {
    return Object.fromEntries(Object.entries(inventory(root)).map(([name, value]) =>
        [name, value === "directory" ? value : sha(normalized(bytes(join(root, name))))]));
}

export function auditSources(root: string, entries: Inventory) {
    for (const [name, value] of Object.entries(entries).sort()) {
        if (value === "directory") continue;
        if (name === io.UV_ARCHIVE) {
            require(value === io.UV_SHA256, "Unexpected libuv source archive");
            continue;
        }
        require(!NATIVE_BINARY_EXTENSIONS.has(extname(name).toLowerCase()), "Native binary in snapshot: " + name);
        const data = bytes(join(root, name));
        require(!data.subarray(0, 8).equals(Buffer.from("!<arch>\n"))
            && !data.subarray(0, 8).equals(Buffer.from("!<thin>\n")) && !data.includes(0), "Binary input in snapshot: " + name);
        let source: string;
        try {
            source = UTF8.decode(data);
        } catch {
            throw Error("Non-text input in snapshot: " + name);
        }
        require(!MACHINE_PATH.test(source) && ![...source.matchAll(OCTAL_STRING)].some(([literal]) =>
            MACHINE_PATH.test(literal.split("\\").slice(1).map(code => String.fromCharCode(parseInt(code, 8))).join(""))),
        "Machine-specific path in snapshot: " + name);
    }
}

export function verified(root: string, checksum: string) {
    const actual = inventory(root);
    require(Object.hasOwn(actual, MANIFEST), "Missing required input: " + MANIFEST);
    require(actual[MANIFEST] === checksum.toLowerCase(), "Altered required input: " + MANIFEST);
    const record = json<SnapshotRecord>(join(root, MANIFEST));
    require(record.format === 1, "Unsupported snapshot manifest version");
    delete actual[MANIFEST];
    match(actual, record.payload);
    auditSources(root, { ...actual, [MANIFEST]: checksum.toLowerCase() });
    return record;
}

function identity(schema: string, value: unknown) {
    return sha(JSON.stringify({ schema, value }));
}

export function contentHash(payload: Inventory) {
    return "sha256:" + sha(`{"schema":"zeo-package-integrity-v1","value":${sortedJson(payload)}}`);
}

export function publishedPackage(original: string, expected: Pick<LockedPackage, "name" | "content-hash">) {
    const manifest = join(original, "package.toml");
    const data = toml<PackageManifest>(manifest);
    require(data.package["source-root"] === "src", "Unexpected source root: " + expected.name);
    const payload: Inventory = { "package.toml": digest(manifest) };
    for (const tree of ["src", "wit"]) {
        const directory = join(original, tree);
        if (tree === "src" || lstatSync(directory, { throwIfNoEntry: false })) {
            payload[tree] = "directory";
            for (const [path, value] of Object.entries(inventory(directory))) payload[`${tree}/${path}`] = value;
        }
    }
    require(contentHash(payload) === expected["content-hash"], "Locked package integrity mismatch: " + expected.name);
    return { data, payload };
}

export function projectStd(manifest: Buffer, data: PackageManifest, payload: Inventory) {
    const assets = data["native-assets"];
    require(same(Object.keys(assets).sort(), Object.keys(HOSTS).sort()), "Unexpected published Std asset hosts");
    const declared = Object.keys(HOSTS).map(host => `src/native/assets/${host}/libuv${host.startsWith("windows-") ? ".lib" : ".a"}`);
    for (const [host, entry] of Object.entries(assets)) {
        require(same(Object.keys(entry), ["link-inputs"]) && entry["link-inputs"].length === 1
            && declared.includes(entry["link-inputs"][0]) && basename(dirname(entry["link-inputs"][0])) === host,
        "Unexpected published Std link inputs: " + host);
    }
    const removed = Object.fromEntries(Object.entries(payload).filter(([name]) =>
        name === "src/native/assets" || name.startsWith("src/native/assets/") || name === "src/native/assets.sha256"));
    require(same(Object.keys(removed).filter(name => removed[name] !== "directory").sort(),
        [...declared, "src/native/assets.sha256"].sort()), "Unexpected files in published Std assets");
    const projected = manifest.toString("utf8").replace(/^\[native-assets\.[^\r\n]+\]\r?\n.*?(?=^\[|(?![\s\S]))/gms, "");
    const { "native-assets": excluded, ...expected } = data;
    require(same(parse(projected), expected), "Std projection changed other package metadata");
    return { projected, removed };
}

export function copyPayload(original: string, target: string, payload: Inventory) {
    for (const name of Object.keys(payload).sort()) {
        const destination = join(target, name);
        if (payload[name] === "directory") parents(destination);
        else {
            parents(dirname(destination));
            copy(join(original, name), destination);
        }
    }
}

export function replaceOnce(payload: string, old: string, replacement: string) {
    require(payload.split(old).length === 2, "Expected one occurrence of " + old);
    return payload.replace(old, () => replacement);
}

function packageInputs(compiler: string, cache: string, target: string) {
    const lockPath = join(compiler, "package.lock");
    const lockBytes = bytes(lockPath).toString("utf8");
    const lock = toml<Lock>(lockPath);
    const packages = Object.fromEntries(lock.packages.filter(entry => entry.source === "registry:zeo")
        .map(entry => [entry.name, entry]));
    const names = Object.keys(packages).sort();
    require(same(Object.fromEntries(names.map(name => [name, packages[name].version])), io.PACKAGES),
        "Unexpected registry closure in compiler lock");
    require(lock.packages.length === names.length + 1 && lock.packages.some(p =>
        p.id === lock.root && p.source === "path" && p.path === "."), "Unexpected editable package closure in compiler lock");
    // Authenticate both complete published payloads before constructing the projection.
    const verified = names.map(name => {
        const original = join(cache, "zeo", name, packages[name].version);
        return { name, original, ...publishedPackage(original, packages[name]) };
    });
    const records: Record<string, SnapshotPackage> = {};
    const upstream = join(target, "upstream");
    mkdir(upstream);
    const compilerManifest = join(compiler, "package.toml");
    for (const path of [compilerManifest, lockPath]) copy(path, join(upstream, basename(path)));
    for (const { name, original, data, payload } of verified) {
        const pkg = packages[name];
        const registry = name === "zeo-std" ? OFFLINE_REGISTRY : "zeo";
        const path = `packages/${registry}/${name}/${pkg.version}`;
        const destination = join(target, path);
        const published_manifest_sha256 = payload["package.toml"];
        let projection: SnapshotPackage["projection"];
        if (name === "zeo-std") {
            const { projected, removed } = projectStd(bytes(join(original, "package.toml")), data, payload);
            for (const key of [...Object.keys(removed), "package.toml"]) delete payload[key];
            copyPayload(original, destination, payload);
            write(join(destination, "package.toml"), projected);
            payload["package.toml"] = digest(join(destination, "package.toml"));
            projection = {
                removed_manifest_tables: Object.keys(HOSTS).map(host => "native-assets." + host).sort(),
                excluded_payload: removed,
            };
        } else {
            copyPayload(original, destination, payload);
        }
        match(inventory(destination), payload);
        records[name] = {
            version: pkg.version, registry, path, published_content_hash: pkg["content-hash"],
            published_manifest_sha256, published_id: pkg.id, ...(projection && { projection }),
            content_hash: contentHash(payload), notices: Object.keys(payload).sort().filter(path => basename(path).includes("LICENSE")),
        };
    }
    const std = records["zeo-std"];
    const stdSource = { kind: "registry", registry: OFFLINE_REGISTRY, version: std.version };
    const stdId = identity("zeo-package-logical-v1", { name: "zeo-std", source: stdSource });
    std.id = `zeo-std@${std.version}:${stdId}`;
    require(lockBytes.split(std.published_id).length === 3, "Unexpected Std lock references");
    const derived = replaceOnce(lockBytes.replaceAll(std.published_id, std.id),
        `source = "registry:zeo"\ncontent-hash = "${std.published_content_hash}"`,
        `source = "registry:${OFFLINE_REGISTRY}"\ncontent-hash = "${std.content_hash}"`);
    write(lockPath, derived);
    write(compilerManifest, replaceOnce(bytes(compilerManifest).toString("utf8"), 'std = { registry = "zeo",',
        `std = { registry = "${OFFLINE_REGISTRY}",`));
    return records;
}

export function stageSource(bundle: string, expected: string, qualification: SnapshotIndex) {
    const manifest = join(bundle, "inputs.json");
    require(digest(manifest) === expected.toLowerCase(), "Altered host I/O manifest");
    const data = json<io.HostInputs>(manifest);
    require(data.format === 2 && Object.hasOwn(HOSTS, data.host), "Unsupported host I/O bundle");
    require(expected.toLowerCase() === qualification.hosts[data.host].host_io_manifest_sha256
        && data.revision === qualification.emitted_source_revision, "Unqualified host I/O manifest");
    require(same(data.flags, io.FLAGS), "Unexpected host I/O emission flags");
    require(data.generator.uplift === io.UPLIFT, "Unexpected host I/O generator revision");
    require(data.stdlib.revision === io.STDLIB && same(data.stdlib.packages, io.PACKAGES), "Unexpected host I/O package versions");
    require(data.libuv.sha256 === io.UV_SHA256, "Unexpected host I/O libuv digest");
    match(io.inventory(join(bundle, "source")), data.source);
    io.verifyUv(join(bundle, io.UV_ARCHIVE));
    return data;
}

function libuvNotices(archivePath: string) {
    const members = readTar(bytes(archivePath));
    return Object.fromEntries(["LICENSE", "LICENSE-extra", "LICENSE-docs"].map(name =>
        [name, sha(memberData(members, `libuv-${io.UV_COMMIT}/${name}`))]));
}

export function emittedFiles(directory: string) {
    const files = inventory(directory);
    const names = Object.keys(files).sort();
    const units = names.filter(name => /^zeo_unit_[0-9]+\.c$/.test(name));
    require(units.length && same(names, [...units, "zeo_entry.c", "zeo_program.h"].sort()), "Unexpected emitted C file set");
    for (const name of names) {
        require(!/^\s*#\s*(?:line\s+)?\d+\s+"(?:\/|\\|[A-Za-z]:)/m.test(bytes(join(directory, name)).toString("latin1")),
            "Absolute source location in " + name);
    }
    return files;
}

export function octal(text: string) {
    return Array.from(Buffer.from(text), byte => "\\" + byte.toString(8).padStart(3, "0")).join("");
}

export function projectEmission(original: string, target: string, std: Pick<SnapshotPackage, "id" | "published_id">) {
    const published = emittedFiles(original);
    const old = octal(std.published_id + "/");
    const replacement = octal(std.id + "/");
    const diagnostic = new RegExp('^([ \\t]*zdev_(?:bound|number_check|require)\\([^\\r\\n]*, ")'
        + old.replaceAll("\\", "\\\\") + '((?:\\\\[0-3][0-7]{2})+", [0-9]+\\);\\r?$)', "gm");
    const replacements: Record<string, number> = {};
    mkdir(target);
    for (const name of Object.keys(published).sort()) {
        const raw = bytes(join(original, name)).toString("latin1");
        let count = 0;
        const updated = raw.replace(diagnostic, (_, prefix, suffix) => {
            count++;
            return prefix + replacement + suffix;
        });
        require(!updated.includes(old) && !updated.includes(std.published_id),
            "Unexpected published Std identity reference: " + name);
        if (count) replacements[name] = count;
        write(join(target, name), Buffer.from(updated, "latin1"));
    }
    return { published_files: published, std_diagnostic_locations_updated: replacements };
}

export function nativeShims(stage: string, root: string, name: string, pkg: string, entries: Inventory) {
    const prefix = `${name}/src/native/`;
    for (const path of Object.keys(entries).sort()) {
        if (!path.startsWith(prefix)) continue;
        const relative = "src/native/" + path.slice(prefix.length);
        require(digest(join(root, pkg, relative)) === entries[path], "Host I/O shim differs from locked package: " + path);
        const destination = join(root, "native", name, relative);
        parents(dirname(destination));
        copy(join(stage, path), destination);
    }
}

function nativeSources(stage: string, root: string, packages: Record<string, SnapshotPackage>, host: string, entries: Inventory) {
    const inputs: string[] = [];
    const scopes = [["compiler", "source/compiler"], ...Object.entries(packages).map(([name, data]) => [name, data.path])];
    for (const [name, pkg] of scopes) {
        const manifest = join(root, pkg, "package.toml");
        const published = name === "compiler" ? digest(join(root, "upstream/package.toml")) : packages[name].published_manifest_sha256;
        match({ "package.toml": published }, { "package.toml": entries[`${name}/package.toml`] });
        if (name !== "compiler") nativeShims(stage, root, name, pkg, entries);
        const prefix = name === "compiler" ? pkg : `native/${name}`;
        inputs.push(...io.sources(toml<PackageManifest>(manifest), host, name).map(source => `${prefix}/${source}`));
    }
    require(inputs.every(path => isFile(join(root, path))), "Missing native translation unit");
    return inputs;
}

interface PackOptions { bundle: string; bundleSha256: string; packageCache: string; revision: string; regenerateWith?: string }

export function pack(args: PackOptions, out: string) {
    const bundle = realpathSync(args.bundle);
    const qualification = json<SnapshotIndex>(INDEX);
    const data = stageSource(bundle, args.bundleSha256, qualification);
    const host = data.host;
    const source = join(bundle, "source");
    const evidence = new Evidence(join(out, "evidence"));
    const git = { cwd: ROOT };
    const revision = evidence.run("revision", ["git", "rev-parse", "--verify", "--end-of-options", `${args.revision}^{commit}`],
        git).stdout.toString().trim();
    require(/^[0-9a-f]{40}$/.test(data.revision), "Invalid host I/O source revision");
    evidence.run("compare-source-revisions", ["git", "diff", "--exit-code", data.revision, revision, "--", ...V1_SOURCE_PATHS], git);
    const root = join(out, "snapshot");
    mkdir(root);
    const sourceTar = join(out, "source.tar");
    evidence.run("archive-source", ["git", "-c", "core.autocrlf=false", "archive", "--output=" + sourceTar, revision,
        ...V1_SOURCE_PATHS], git);
    extractTar(bytes(sourceTar), join(root, "source"));
    const compiler = join(root, "source/compiler");
    require(digest(join(compiler, "package.lock")) === digest(join(source, "compiler/package.lock")), "Unexpected compiler lock");
    match(normalizedText(join(root, "source/src/codegen/runtime")), normalizedText(join(source, "runtime")));
    const packages = packageInputs(compiler, args.packageCache, root);
    const native = nativeSources(source, root, packages, host, data.source);
    const projection = projectEmission(join(source, "compiler-c"), join(root, "c"), packages["zeo-std"]);
    const cFiles = emittedFiles(join(root, "c"));
    if (args.regenerateWith) {
        const generator = realpathSync(args.regenerateWith);
        require(io.host() === host && digest(generator) === data.generator.sha256, "Regeneration requires the declared native generator");
        const generated = join(out, "regenerated-c");
        mkdir(generated);
        emit(evidence, generator, root, generated, WINDOWS ? { SystemRoot: process.env.SystemRoot } : {});
        match(emittedFiles(generated), cFiles);
    }
    copy(join(bundle, io.UV_ARCHIVE), join(root, io.UV_ARCHIVE));
    mkdir(join(root, "scripts"));
    const support = [
        ["scripts/bootstrap-snapshot.py", "scripts/bootstrap-snapshot.py"],
        ...io.FROZEN_REPLAY.map(path => [path, path]),
        ["scripts/bootstrap-snapshot.cmake", "CMakeLists.txt"],
        ["scripts/bootstrap-snapshot.md", "README.md"],
    ];
    for (const [name, destination] of support) {
        const frozen = checked(["git", "--no-replace-objects", "show", `${V1_SUPPORT_REVISION}:${name}`], git);
        write(join(root, destination), normalized(frozen));
    }
    const units = Object.keys(cFiles).filter(path => path.endsWith(".c")).sort();
    const [system, arch, toolchain] = HOSTS[host];
    write(join(root, "snapshot-inputs.cmake"), `set(ZEO_HOST "${host}")\nset(ZEO_SYSTEM "${system}")\n`
        + `set(ZEO_ARCH_TEST "defined(${arch})")\nset(ZEO_UNITS ${units.join(" ")})\nset(ZEO_NATIVE_SOURCES ${native.join(" ")})\n`);
    const record = {
        format: 1, host, source_revision: revision,
        generator: { ...data.generator, ...qualification.rust_seed, host_io_run: qualification.host_io_run,
            rust_host: qualification.hosts[host].rust_host, emitted_source_revision: data.revision,
            host_io_manifest_sha256: args.bundleSha256.toLowerCase(), emit_flags: EMIT_FLAGS,
            uplift_build_flags: [...EMIT_FLAGS, "--linker", "system"] },
        emission_projection: projection,
        dependencies: { stdlib_revision: io.STDLIB, packages, published_compiler_lock: "upstream/package.lock",
            published_compiler_lock_sha256: digest(join(root, "upstream/package.lock")),
            offline_compiler_lock: "source/compiler/package.lock", offline_compiler_lock_sha256: digest(join(compiler, "package.lock")),
            libuv: { ...data.libuv, archive: io.UV_ARCHIVE, target: "uv_a", notice_digests: libuvNotices(join(root, io.UV_ARCHIVE)) } },
        build: { standard: "C17", type: "Release", toolchain, utilities: ["Python >= 3.12", "CMake >= 3.20", "Ninja"],
            strict_c_flags: system === "Windows" ? ["/utf-8", "/fp:strict"] : ["-ffp-contract=off", "-frounding-math", "-fexcess-precision=standard"],
            path_mapping: "relative to compiler package or package cache root", c_units: units, native_units: native,
            environment: "native toolchain and SDK allowlist, LC_ALL=C on Unix, private temporary directory" },
        payload: inventory(root),
    };
    const manifest = join(root, MANIFEST);
    saveSorted(manifest, record);
    auditSources(root, { ...record.payload, [MANIFEST]: digest(manifest) });
    const artifact = join(out, `zeo-bootstrap-v1-${host}-${revision.slice(0, 12)}.tar`);
    archive(root, artifact);
    for (const [name, path] of [["manifest", manifest], ["archive", artifact]]) {
        const checksum = digest(path);
        write(join(out, name + ".sha256"), checksum + "\n");
        console.log(`${basename(path)} SHA-256 ${checksum}`);
    }
}

export function emit(evidence: Evidence, compiler: string, root: string, generated: string, env: Env) {
    evidence.run("emit-c", [compiler, "emit-c", io.COMPILER, generated, ...EMIT_FLAGS, "--package-cache", join(root, "packages")],
        { cwd: join(root, "source"), env, timeout: 900 });
}

export function build(args: { snapshot: string; manifestSha256: string; stage0?: string; jobs: number }, out: string,
    ambient: Env = process.env) {
    const root = resolve(args.snapshot);
    const record = verified(root, args.manifestSha256);
    require(record.host === io.host(), "Expected snapshot host " + io.host());
    const evidence = new Evidence(join(out, "evidence"));
    const cc = io.tool(WINDOWS ? "cl.exe" : ambient.CC ?? "cc", ambient.PATH);
    const cmake = io.tool("cmake", ambient.PATH);
    const ninja = io.tool("ninja", ambient.PATH);
    const env = io.offlineEnvironment(cc, out, ambient);
    require(!which("lean", env.PATH), "Fallback tool on offline PATH: lean");
    evidence.record("environment", env);
    evidence.record("inputs", { manifest_sha256: args.manifestSha256, host: record.host, source_revision: record.source_revision });
    const options = { cwd: out, env };
    evidence.run("cmake", [cmake, "--version"], options);
    evidence.run("ninja", [ninja, "--version"], options);
    evidence.run("cc", [cc, WINDOWS ? "/Bv" : "-v"], { ...options, codes: WINDOWS ? [0, 2] : [0] });
    let generated = join(root, "c");
    if (args.stage0) {
        const stage0 = realpathSync(args.stage0);
        evidence.record("stage0", { path: stage0, sha256: digest(stage0) });
        generated = join(out, "generated-c");
        mkdir(generated);
        emit(evidence, stage0, root, generated, env);
        const files = emittedFiles(generated);
        require(same(Object.keys(files).sort(), [...record.build.c_units, "zeo_program.h"].sort()), "Stage 1 emitted a different unit set");
        evidence.record("generated", files);
    }
    extractTar(bytes(join(root, io.UV_ARCHIVE)), out);
    const uv = join(out, "libuv-" + io.UV_COMMIT);
    const obj = join(out, "build");
    evidence.run("configure", [cmake, "-S", root, "-B", obj, "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release",
        "-DCMAKE_MAKE_PROGRAM=" + ninja, "-DCMAKE_C_COMPILER=" + cc, "-DZEO_UV_SOURCE=" + uv,
        "-DZEO_GENERATED_DIR=" + generated], options);
    evidence.run("build", [cmake, "--build", obj, "--parallel", String(args.jobs), "--verbose"], { ...options, timeout: 1200 });
    const binary = join(obj, "bin/zeo-dev" + EXE);
    require(evidence.run("help", [binary, "--help"], options).stdout.includes("Zeo compiler development driver"), "Unexpected compiler help");
    evidence.run("check", [binary, "check", io.COMPILER, "--target", "zeo-dev", "--locked",
        "--package-cache", join(root, "packages")], { cwd: join(root, "source"), env, timeout: 900 });
    verified(root, args.manifestSha256);
    evidence.record("result", { compiler_sha256: digest(binary), stage: args.stage0 ? 1 : 0 });
    console.log(binary);
}

export const main = entry("bootstrap-snapshot", `pack --bundle DIR --bundle-sha256 SHA --package-cache DIR --revision REV --out DIR [--regenerate-with FILE]
       bootstrap-snapshot verify --snapshot DIR --manifest-sha256 SHA
       bootstrap-snapshot build --snapshot DIR --manifest-sha256 SHA --out DIR [--stage0 FILE] [--jobs N]`, ([mode, ...args]) => {
    if (mode === "pack") {
        const options = command(args, ["bundle", "bundle-sha256", "package-cache", "revision", "out"], ["regenerate-with"]);
        const out = resolve(options.out);
        assertNewDirectory(out);
        pack({ bundle: options.bundle, bundleSha256: options["bundle-sha256"], packageCache: options["package-cache"],
            revision: options.revision, regenerateWith: options["regenerate-with"] as string | undefined }, out);
    } else if (mode === "verify") {
        const options = command(args, ["snapshot", "manifest-sha256"]);
        verified(options.snapshot, options["manifest-sha256"]);
        console.log("Verified snapshot payload");
    } else {
        require(mode === "build", "Expected pack, verify or build");
        const options = command(args, ["snapshot", "manifest-sha256", "out"], ["jobs", "stage0"]);
        const out = resolve(options.out);
        require(!within(realpathSync(options.snapshot), out), "Use an output directory outside the snapshot");
        const count = jobs(options.jobs, 4);
        assertNewDirectory(out);
        build({ snapshot: options.snapshot, manifestSha256: options["manifest-sha256"],
            stage0: options.stage0 as string | undefined, jobs: count }, out);
    }
});
direct(import.meta, main);
