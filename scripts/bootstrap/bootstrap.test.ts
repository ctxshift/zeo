import { strict as assert } from "node:assert";
import { chmodSync, readdirSync, unlinkSync, utimesSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { archive, extractTar, inventory } from "./archive.ts";
import { bytes, digest, mkdir, parents, save, withTemp, write } from "./common.ts";
import * as snapshot from "./bootstrap-snapshot.ts";
import * as qualify from "./qualify-bootstrap-snapshot.ts";
import * as corpus from "./corpus.ts";
import { SOURCE } from "./package-self-hosted-release.ts";
import { extractZipVerified, extractTarGzVerified, lspFrame, main as release } from "./release_archive.ts";

function fixture<T>(run: (root: string, temp: string, unit: string, checksum: string) => T) {
    return withTemp("zeo-bootstrap-test-", temp => {
        const root = join(temp, "snapshot");
        parents(join(root, "c"));
        const unit = join(root, "c/zeo_entry.c");
        write(unit, "int main(void) { return 0; }\n");
        const manifest = join(root, snapshot.MANIFEST);
        save(manifest, { format: 1, payload: inventory(root) });
        return run(root, temp, unit, digest(manifest));
    });
}

test("current source scopes leave frozen snapshot scope intact", () => {
    assert.deepEqual(snapshot.V1_SOURCE_PATHS, ["compiler", "src/codegen/runtime"]);
    assert.ok(SOURCE.includes("runtime"));
    assert.ok(!SOURCE.some(path => path === "src" || path.startsWith("src/")));
    for (const file of ["lean-toolchain", "Zeo.lean", "Zeo"]) assert.ok(SOURCE.includes("verification/lean/" + file));
});

test("snapshot inventory rejects missing, altered and added inputs", () => fixture((root, _, unit, checksum) => {
    snapshot.verified(root, checksum);
    const data = bytes(unit);
    unlinkSync(unit);
    assert.throws(() => snapshot.verified(root, checksum), /Missing required input: c\/zeo_entry.c/);
    write(unit, Buffer.concat([data, Buffer.from("\n")]));
    assert.throws(() => snapshot.verified(root, checksum), /Altered required input: c\/zeo_entry.c/);
    write(unit, data);
    write(join(root, "c/undeclared.h"), "");
    assert.throws(() => snapshot.verified(root, checksum), /Unexpected input: c\/undeclared.h/);
    write(join(root, snapshot.MANIFEST), "{}");
    assert.throws(() => snapshot.verified(root, checksum), /Altered required input: snapshot.json/);
}));

test("snapshot source audit rejects manifested binaries and machine paths", () => fixture(root => {
    for (const [name, content, message] of [
        ["input.lib", "text", /Native binary/],
        ["input.c", "!<arch>\n", /Binary input/],
        ["input.c", 'const char *path = "C:/Users/bob/src/main.zeo";', /Machine-specific path/],
        ["input.c", `const char *path = "${snapshot.octal("/home/bob/main.zeo")}";`, /Machine-specific path/],
    ] as const) {
        const path = join(root, name);
        write(path, content);
        assert.throws(() => snapshot.auditSources(root, inventory(root)), message);
        unlinkSync(path);
    }
}));

test("snapshot requires a qualified host manifest", () => withTemp("zeo-unqualified-", bundle => {
    const manifest = join(bundle, "inputs.json");
    save(manifest, { format: 2, host: "windows-x64", revision: "0".repeat(40) });
    const qualification = qualify.readIndex();
    assert.throws(() => snapshot.stageSource(bundle, digest(manifest), qualification), /Unqualified host I\/O manifest/);
}));

test("native shim projection copies only qualified translation units", () => fixture((root, temp) => {
    const stage = join(temp, "staged");
    const path = "zeo-std/src/native/file.c";
    parents(join(stage, "zeo-std/src/native/undeclared"));
    write(join(stage, path), "int file;\n");
    const pkg = "packages/zeo-std";
    parents(join(root, pkg, "src/native"));
    write(join(root, pkg, "src/native/file.c"), bytes(join(stage, path)));
    snapshot.nativeShims(stage, root, "zeo-std", pkg, { [path]: digest(join(stage, path)) });
    assert.deepEqual({ ...inventory(join(root, "native/zeo-std/src/native")) }, { "file.c": digest(join(stage, path)) });
}));

test("emission projection relocates only Std diagnostic locations", () => fixture((root, temp) => {
    const original = join(root, "c");
    write(join(original, "zeo_program.h"), "");
    const unit = join(original, "zeo_unit_0.c");
    const std = { published_id: "zeo-std@old", id: "zeo-std@derived" };
    const old = snapshot.octal("zeo-std@old/src/file.zeo");
    const replacement = snapshot.octal("zeo-std@derived/src/file.zeo");
    const source = `zdev_require(ok, "bounds", "${old}", 1);\n`;
    write(unit, source);
    const projected = join(temp, "projected");
    assert.deepEqual(snapshot.projectEmission(original, projected, std).std_diagnostic_locations_updated, { "zeo_unit_0.c": 1 });
    assert.equal(bytes(join(projected, "zeo_unit_0.c")).toString(), source.replace(old, replacement));
    write(unit, `const char *id = "${old}";\n`);
    assert.throws(() => snapshot.projectEmission(original, join(temp, "invalid"), std), /Unexpected published Std identity reference/);
}));

test("published assets are authenticated before Std projection", () => withTemp("zeo-std-package-", original => {
    const prefix = '[package]\nname = "zeo-std"\nsource-root = "src"\n';
    const assets = Object.keys(snapshot.HOSTS).map(host =>
        `src/native/assets/${host}/libuv${host.startsWith("windows-") ? ".lib" : ".a"}`);
    const manifest = prefix + Object.keys(snapshot.HOSTS).map((host, i) =>
        `\n[native-assets.${host}]\nlink-inputs = ["${assets[i]}"]\n`).join("");
    for (const [i, path] of assets.entries()) {
        parents(join(original, "src/native/assets", Object.keys(snapshot.HOSTS)[i]));
        write(join(original, path), "!<arch>\n");
    }
    write(join(original, "src/native/assets.sha256"), "published checksums");
    write(join(original, "src/native/file.c"), "int file;\n");
    write(join(original, "package.toml"), manifest);
    const lock = { name: "zeo-std", "content-hash": snapshot.contentHash(inventory(original)) };
    const { data, payload } = snapshot.publishedPackage(original, lock);
    const { projected, removed } = snapshot.projectStd(Buffer.from(manifest), data, payload);
    assert.equal(projected.trimEnd(), prefix.trimEnd());
    assert.deepEqual(Object.keys(removed).filter(name => removed[name] !== "directory").sort(),
        [...assets, "src/native/assets.sha256"].sort());
    assert.equal(bytes(join(original, "package.toml")).toString(), manifest);
    write(join(original, assets[0]), "tampered original asset");
    assert.throws(() => snapshot.publishedPackage(original, lock), /Locked package integrity mismatch/);
}));

test("canonical USTAR output verifies after extraction", () => fixture((root, temp, unit, checksum) => {
    const first = join(temp, "first.tar");
    const second = join(temp, "second.tar");
    archive(root, first);
    utimesSync(unit, 12345, 12345);
    if (process.platform !== "win32") chmodSync(unit, 0o755);
    archive(root, second);
    assert.deepEqual(bytes(first), bytes(second));
    const out = join(temp, "other root");
    const members = extractTar(bytes(first), out);
    assert.deepEqual([...members.keys()], ["c", "c/zeo_entry.c", "snapshot.json"]);
    assert.equal(members.get("c")?.mode, 0o755);
    assert.equal(members.get("c/zeo_entry.c")?.mode, 0o644);
    snapshot.verified(out, checksum);
}));

test("full release qualification requires matching successful corpus oracles", () => {
    assert.throws(() => qualify.requireParity(["valid-tests"], false), /Full corpus failed/);
    qualify.requireParity(["valid-tests"], true);
    qualify.requireParity([], false);
    assert.equal(qualify.abnormalExit("missing_module-check", 3221225477), true);
    assert.equal(qualify.abnormalExit("missing_module-check", 1), false);
    assert.equal(qualify.abnormalExit("trap-debug-run", 101), false);
});

test("tool receipts detect a changed launcher shim target", () => withTemp("zeo-tool-test-", root => {
    const launcher = join(root, "tool.exe");
    const target = join(root, "target.exe");
    write(launcher, "launcher");
    write(target, "original");
    write(join(root, "tool.shim"), `path = "${target}"\n`);
    const original = qualify.toolIdentity(launcher);
    write(target, "replacement");
    assert.notDeepEqual(original, qualify.toolIdentity(launcher));
}));

test("offline path rejects fallback command shims", () => withTemp("zeo-tool-test-", root => {
    const windows = process.platform === "win32";
    const fallback = join(root, windows ? "zeo.cmd" : "zeo");
    write(fallback, "", { mode: 0o755 });
    assert.throws(() => qualify.checkToolPath(root), /Fallback tool.*zeo/);
}));

test("fixture inventory pins all required corpus paths", () => withTemp("zeo-fixtures-", root => {
    const inputs = corpus.prepareFixtures(join(root, "fixtures"));
    qualify.checkFixturePaths(inputs);
    delete inputs.probe["reject/missing_module.zeo"];
    assert.throws(() => qualify.checkFixturePaths(inputs), /missing_module/);
}));

test("archive digest is authenticated before extraction", () => fixture((root, temp) => {
    const source = join(temp, "source.tar");
    const out = join(temp, "out");
    archive(root, source);
    assert.throws(() => qualify.unpackVerified(source, "0".repeat(64), out), /Archive SHA-256 mismatch/);
    assert.ok(!readdirSync(temp).includes("out"));
    qualify.unpackVerified(source, digest(source), out);
    assert.deepEqual(inventory(out), inventory(root));
}));

test("development driver adapter preserves the expected options and their order", () => {
    assert.deepEqual(qualify.developmentArgs(["emit-c", "package.toml", "-o", "out/unit.c", "--target", "probe", "--locked",
        "--package-cache", "../packages", "--float-mode", "strict", "--runtime-checks", "on",
        "--diagnostic-format=json", "--cache-dir", "../cache/probe"], "out", "runtime"), [
        "emit-c", "package.toml", "out", "--runtime-checks", "on", "--float-mode", "strict",
        "--target", "probe", "--locked", "--package-cache", "../packages", "--diagnostic-format=json",
    ]);
    assert.deepEqual(qualify.developmentArgs(["build", "bad.zeo", "-o", "out/app", "--diagnostic-format=json", "--cache-dir", "cache"],
        "out", "runtime"), ["build", "bad.zeo", "-o", "out/app", "--runtime-root", "runtime", "--no-cache", "--diagnostic-format=json"]);
});

test("emission metadata maps roots and preserves emission flags", () => withTemp("zeo-metadata-", temp => {
    function record(name: string, profile: string) {
        const root = join(temp, name, "snapshot");
        const output = join(temp, name, "output");
        parents(join(output, "evidence"));
        save(join(output, "evidence/emit-c.json"), {
            command: [join(root, "producer"), "emit-c", "compiler/package.toml", join(output, "generated-c"),
                "--profile", profile, "--locked", "--package-cache", join(root, "packages")],
            cwd: join(root, "source"), exit: 0,
        });
        return qualify.emissionMetadata(output, root, "manifest-digest");
    }
    const first = record("first", "iteration");
    assert.deepEqual(first, record("second", "iteration"));
    assert.notDeepEqual(first, record("third", "shipping"));
    assert.ok(!JSON.stringify(first).includes(temp));
}));

test("artifact mismatch controls reject changes and restore their copy", () => withTemp("zeo-mismatch-", out => {
    const source = join(out, "stage");
    parents(join(source, "generated-c"));
    write(join(source, "generated-c/zeo_program.h"), "header\n");
    write(join(source, "emission.json"), "{}\n");
    const reference = inventory(source);
    const added = { ...reference, "generated-c/extra.c": "extra" };
    const { "generated-c/zeo_program.h": _, ...missing } = reference;
    assert.throws(() => qualify.compareArtifacts(reference, added), /extra.c/);
    assert.throws(() => qualify.compareArtifacts(reference, missing), /zeo_program.h/);
    assert.deepEqual(Object.keys(qualify.mismatchControls(source, reference, out)).sort(), ["emission.json", "generated-c/zeo_program.h"]);
    assert.deepEqual(inventory(source), reference);
    assert.deepEqual(inventory(join(out, "mismatch-control")), reference);
}));

test("binary release archives round trip on both formats and preserve their expected layout", async () => {
    // Package verification is exercised on the native release binaries separately.
    await withAsyncTemp(async temp => {
        const bin = join(temp, "bin");
        mkdir(bin);
        for (const name of ["zeo", "zeo-lsp", "zeo.exe", "zeo-lsp.exe"]) write(join(bin, name), name);
        for (const [ext, extract] of [["zip", extractZipVerified], ["tar.gz", extractTarGzVerified]] as const) {
            const out = join(temp, "extract-" + ext);
            const path = join(temp, "release." + ext);
            assert.equal(await release(["package", "--bin-dir", bin, "--output", path]), 0);
            const [compiler, lsp] = extract(path, out);
            assert.equal(bytes(compiler).toString(), ext === "zip" ? "zeo.exe" : "zeo");
            assert.equal(bytes(lsp).toString(), ext === "zip" ? "zeo-lsp.exe" : "zeo-lsp");
        }
    });
    const payload = { message: "\u00e9" };
    const encoded = JSON.stringify(payload);
    assert.ok(lspFrame(payload).equals(Buffer.from(`Content-Length: ${Buffer.byteLength(encoded)}\r\n\r\n${encoded}`)));
});

async function withAsyncTemp(action: (temp: string) => Promise<void>) {
    const { mkdtempSync, rmSync } = await import("node:fs");
    const { tmpdir } = await import("node:os");
    const dir = mkdtempSync(join(tmpdir(), "zeo-release-test-"));
    try {
        await action(dir);
    } finally {
        rmSync(dir, { recursive: true, force: true });
    }
}
