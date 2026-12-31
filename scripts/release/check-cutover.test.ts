import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { readTar } from "./archives.ts";
import { checkArchive } from "./check-cutover.ts";
import { CutoverFixture, IDENTITY, LEANS, OBSERVATIONS } from "./cutover-fixture.ts";
import { LINUX_AUDIT_EVENTS } from "./cutover-offline.ts";
import { lines, readFields, readJson, shaBytes, type Host } from "./evidence.ts";
import { document, fields, packTar, scratch, write } from "./test-fixtures.ts";

function assertHold(fixture: CutoverFixture, host: Host, check: string) {
    const report = fixture.report();
    assert.equal(report.status, "hold");
    assert.equal(report.hosts[host][check].passed, false, `${host}/${check}`);
}

test("holds cutover when a reauthenticated receipt omits the bridge identity", t => {
    const fixture = new CutoverFixture(scratch(t));
    const path = join(fixture.root, "linux-x64/offline/receipt.txt");
    const receipt = readFields(path);
    delete receipt.bridge_sha256;
    fixture.hosts["linux-x64"]!.installer_receipt_sha256 = fields(path, receipt);
    fixture.index();
    assertHold(fixture, "linux-x64", "offline");
});

test("qualifies complete cutover evidence across all five hosts", t => {
    const fixture = new CutoverFixture(scratch(t));
    assert.equal(fixture.report(fixture.parity()).status, "evidence-complete");
});

test("requires independent parity evidence", t => {
    const fixture = new CutoverFixture(scratch(t));
    assert.equal(fixture.report().parity.passed, false);
});

test("binds parity to both the approved index and the compiler identities", t => {
    const fixture = new CutoverFixture(scratch(t));
    const parity = fixture.parity();
    const receipt = join(fixture.root, "linux-x64/offline/receipt.txt");
    fixture.hosts["linux-x64"]!.installer_receipt_sha256 = fields(receipt, { ...readFields(receipt), stage2_sha256: "d".repeat(64) });
    const review = join(fixture.root, "parity/review.json");
    const rebound = document(review, { ...readJson(review), index_sha256: fixture.index() });
    assert.equal(fixture.report(parity).parity.passed, false);
    assert.equal(fixture.report(rebound).parity.passed, false);
});

test("rejects empty parity records and unresolved differences", t => {
    const fixture = new CutoverFixture(scratch(t));
    fixture.parity();
    const path = join(fixture.root, "parity/review.json");
    const review = readJson(path);
    review.checks.positive.sha256 = write(join(fixture.root, "parity/positive.json"), "{}");
    assert.equal(fixture.report(document(path, review)).parity.passed, false);
    review.unresolved_differences = ["diagnostic mismatch"];
    assert.equal(fixture.report(document(path, review)).parity.passed, false);
});

function parityCommandFailure(fixture: CutoverFixture, category: string, name: string, historical = false) {
    const host = "linux-x64";
    if (historical) fixture.hosts[host]!.parity_rust_revision = "b5e698e39a356f5495461ce2b74c758d22140e81";
    fixture.parity();
    const parity = join(fixture.root, "parity");
    const reviewPath = join(parity, "review.json");
    const review = readJson(reviewPath);
    const path = join(parity, category + ".json");
    const data = readJson(path);
    const pair = data.hosts[host][name];
    if (!historical) pair.expected_exit = 1;
    for (const lane of historical ? ["rust"] : ["candidate", "rust"]) {
        const record = join(parity, category, host, name, lane + ".json");
        const stderr = historical ? JSON.stringify({ diagnostics: [{ code: "E0001", severity: "error",
            message: "generic specialization limit exceeded (256)",
            primary: { path: "compiler/example.zeo", byte_start: 1, byte_end: 5 } }] }) : "compilation failed";
        pair[lane + "_record_sha256"] = document(record, { ...readJson(record), exit: 1, stdout: "", stderr, image_sha256: null });
    }
    review.checks[category].sha256 = document(path, data);
    return fixture.report(document(reviewPath, review)).parity;
}

test("matching build failures cannot satisfy parity", t => {
    const fixture = new CutoverFixture(scratch(t));
    for (const [category, name] of [["positive", "compile"], ["self-build-performance", "clean"]]) {
        const result = parityCommandFailure(fixture, category, name);
        assert.ok(!result.passed, category);
        assert.match(result.reason, /required exit/);
    }
});

test("the historical Rust seed limit records a hold", t => {
    const fixture = new CutoverFixture(scratch(t));
    const result = parityCommandFailure(fixture, "self-build-performance", "warm", true);
    assert.ok(!result.passed);
    assert.match(result.reason, /historical Rust seed hit its known specialization limit/);
});

test("requires evidence for every host", t => {
    const fixture = new CutoverFixture(scratch(t));
    delete fixture.hosts["linux-x64"];
    assertHold(fixture, "linux-x64", "offline");
});

test("holds on missing or corrupt receipts and archives", t => {
    const fixture = new CutoverFixture(scratch(t));
    for (const relative of ["offline/stage3-c.sha256", "offline/receipt.txt", "source.tar"]) {
        const path = join(fixture.root, "linux-arm64", relative);
        const original = readFileSync(path);
        write(path, "bad");
        assertHold(fixture, "linux-arm64", "offline");
        write(path, original);
    }
});

test("requires platform controls and the host-specific Lean pin", t => {
    const fixture = new CutoverFixture(scratch(t));
    for (const [host, name, code] of [
        ["linux-x64", "lean-version", "1"], ["linux-x64", "executable", "1"],
        ["linux-x64", "missing-host-asset", "0"], ["linux-x64", "test-image", "1"],
        ["linux-x64", "compile-failure", "0"], ["linux-arm64", "archive-reuse", "1"],
        ["windows-arm64", "nested-image", "0"],
        ["windows-arm64", "mixed-forbid-1", "0"], ["windows-arm64", "run-image", "126"],
        ["windows-x64", "mixed-console-2", "126"],
    ] as const) {
        const path = join(fixture.root, host, "offline", name + ".exit");
        const original = readFileSync(path);
        write(path, code);
        assert.throws(() => fixture.offline(host), new RegExp(name));
        write(path, original);
    }
    const host = "linux-x64";
    const path = join(fixture.root, host, "offline/result.txt");
    fixture.hosts[host]!.offline_result_sha256 = fields(path, { ...readFields(path), lean_sha256: LEANS["linux-arm64"].sha256 });
    assertHold(fixture, host, "offline");
});

test("requires the frozen snapshot pin even after refreshing the archive digest", t => {
    const fixture = new CutoverFixture(scratch(t));
    const host = "linux-x64";
    const path = join(fixture.root, host, "source.tar");
    const files = Object.fromEntries(readTar(path).map(entry => [entry.name, entry.content]));
    files["snapshot.tar"] = Buffer.from("unexpected snapshot");
    const forged = shaBytes(files["snapshot.tar"]);
    const metadata = JSON.parse(files["distribution.json"].toString());
    metadata.stage0_sha256 = metadata.payload["snapshot.tar"] = forged;
    files["distribution.json"] = Buffer.from(JSON.stringify(metadata));
    const digest = packTar(path, files);
    const receipt = readFields(join(fixture.root, host, "offline/receipt.txt"));
    receipt.stage0_archive_sha256 = forged;
    assert.throws(() => checkArchive(dirname(path), digest, receipt, LEANS[host].sha256, fixture.root), /frozen Stage 0 archive/);
});

test("requires native tools and distinct Windows endpoint roles", t => {
    const fixture = new CutoverFixture(scratch(t));
    fixture.hosts["linux-x64"]!.native_tools_sha256 = write(join(fixture.root, "linux-x64/offline/native-tools.sha256"), "");
    assertHold(fixture, "linux-x64", "offline");
    const host = "windows-arm64";
    const directory = join(fixture.root, host, "host-evidence");
    const controls = join(directory, "network-controls.jsonl");
    const rows = lines(readFileSync(controls, "utf8")).map(line => JSON.parse(line));
    for (const row of rows) for (const endpoint of row.endpoints) endpoint.address = "127.0.0.1";
    const digest = write(controls, rows.map(row => JSON.stringify(row)).join("\n"));
    const result = join(directory, "result.txt");
    fixture.hosts[host]!.host_result_sha256 = fields(result, { ...readFields(result), network_controls_sha256: digest });
    assertHold(fixture, host, "offline");
});

test("compiler bindings reject tool and family substitution", t => {
    const fixture = new CutoverFixture(scratch(t));
    const host = "linux-x64";
    const path = join(fixture.root, host, "offline/install.stdout");
    const original = readFileSync(path, "utf8");
    const setting = "-DCMAKE_C_COMPILER:FILEPATH=/usr/bin/gcc";
    write(path, original.replace(setting, "-DCMAKE_C_COMPILER:FILEPATH=/usr/bin/cc"));
    assert.doesNotThrow(() => fixture.offline(host));
    for (const impostor of ["/usr/bin/ninja", "/usr/bin/clang", "/usr/bin/gcc-11", "/elsewhere/gcc"]) {
        write(path, original.replaceAll(setting, "-DCMAKE_C_COMPILER:FILEPATH=" + impostor));
        assert.throws(() => fixture.offline(host), /configured C compiler does not match/, impostor);
    }
    write(path, original.replace("The C compiler identification is GNU 11.4.0\n", "The C compiler identification is GNU 12.0.0\n"));
    assert.throws(() => fixture.offline(host), /resolved native toolchain must agree/);
});

test("fixed-point CC binds to the detected compiler family", t => {
    const fixture = new CutoverFixture(scratch(t));
    const host = "linux-x64";
    for (const name of ["cc", "gcc", "/usr/bin/gcc", "/usr/bin/cc", "clang", "/usr/bin/clang", "ninja", "/elsewhere/gcc"]) {
        fixture.changeJson(host, "fixed-point.json", "fixed_point_sha256", record => { record.host_environment.native.CC = name; });
        if (["cc", "gcc", "/usr/bin/gcc", "/usr/bin/cc"].includes(name)) assert.doesNotThrow(() => fixture.fixed(host), name);
        else assert.throws(() => fixture.fixed(host), /fixed-point CC differs/, name);
    }
});

test("only a bare CC name selects a family without an inventoried alias", t => {
    const fixture = new CutoverFixture(scratch(t));
    const host = "linux-x64";
    const tools = join(fixture.root, host, "offline/native-tools.sha256");
    const entries = lines(readFileSync(tools, "utf8")).filter(line => !line.endsWith("  /usr/bin/cc"));
    fixture.hosts[host]!.native_tools_sha256 = write(tools, entries.join("\n") + "\n");
    fixture.changeJson(host, "fixed-point.json", "fixed_point_sha256", record => { record.host_environment.native.CC = "cc"; });
    assert.doesNotThrow(() => fixture.fixed(host));
    fixture.changeJson(host, "fixed-point.json", "fixed_point_sha256", record => { record.host_environment.native.CC = "/usr/bin/cc"; });
    assert.throws(() => fixture.fixed(host), /fixed-point CC differs/);
});

test("replay rejects executed compiler paths outside the inventory", t => {
    const fixture = new CutoverFixture(scratch(t));
    const host = "linux-x64";
    const path = join(fixture.root, host, "offline/replay.exec.txt");
    const original = readFileSync(path, "utf8");
    for (const executable of ["/usr/bin/gcc-11", "/scratch/replay/native-bin/cc"]) {
        write(path, original + executable + "\n");
        assert.throws(() => fixture.offline(host), /outside recorded tools/, executable);
    }
});

test("replay requires compiler and Ninja execution witnesses on Linux and Windows", t => {
    const fixture = new CutoverFixture(scratch(t));
    for (const [host, name] of [["linux-x64", "replay.exec.txt"], ["windows-arm64", "replay.stderr"]] as const) {
        const path = join(fixture.root, host, "offline", name);
        const [cmake, compiler, ninja] = lines(readFileSync(path, "utf8"));
        for (const [truncated, missing] of [[[cmake], "C compiler"], [[cmake, ninja], "C compiler"], [[cmake, compiler], "Ninja"]] as const) {
            write(path, truncated.join("\n") + "\n");
            assert.throws(() => fixture.offline(host), new RegExp("replay did not execute .*" + missing), host);
        }
    }
});

test("Linux trace positively selects all required execution events", t => {
    const fixture = new CutoverFixture(scratch(t));
    const host = "linux-x64";
    const path = join(fixture.root, host, "offline/replay.command.txt");
    const original = readFileSync(path, "utf8");
    const events = [...LINUX_AUDIT_EVENTS].sort();
    const positive = events.join(",");
    for (const selection of [events.filter(name => name !== "execve").join(","),
        events.filter(name => name !== "execveat").join(","), "!read," + positive]) {
        write(path, original.replace("trace=" + positive, "trace=" + selection));
        assert.throws(() => fixture.offline(host), /Linux audit trace must positively select/, selection);
    }
});

test("audit witnesses cannot be swapped between commands", t => {
    const fixture = new CutoverFixture(scratch(t));
    for (const [host, dest, source] of [
        ["linux-x64", "indirect.exec.txt", "direct.exec.txt"], ["linux-x64", "run-image.exec.txt", "test-image.exec.txt"],
        ["windows-arm64", "nested-image.stderr", "direct.stderr"], ["windows-arm64", "replay.stderr", "run-image.stderr"],
    ] as const) {
        const offline = join(fixture.root, host, "offline");
        const receipt = join(offline, dest);
        const original = readFileSync(receipt);
        write(receipt, readFileSync(join(offline, source)));
        assert.throws(() => fixture.offline(host), Error, `${host}/${dest}`);
        write(receipt, original);
    }
});

test("requires logged commands and language witnesses", t => {
    const fixture = new CutoverFixture(scratch(t));
    const host = "linux-x64";
    for (const [name, payload] of [["replay.command.txt", ""], ["graph.stdout", ""], ["lsp.stdout", '{"name":"overlay"}'],
        ["install.stdout", "-- /other/cmake;-B;stage0;-DCMAKE_C_COMPILER:FILEPATH=/other/gcc"]]) {
        const path = join(fixture.root, host, "offline", name);
        const original = readFileSync(path);
        write(path, payload);
        assertHold(fixture, host, "offline");
        write(path, original);
    }
});

test("requires the bootstrap bridge to use the inventoried native tools", t => {
    const fixture = new CutoverFixture(scratch(t));
    const host = "linux-x64";
    const log = join(fixture.root, host, "offline", "install.stdout");
    const original = readFileSync(log, "utf8");
    const bridge = original.match(/^-- .*;-B;stage-bridge;.*\n.*\n.*\n/m)?.[0];
    assert.ok(bridge);
    for (const replacement of ["", bridge.repeat(2), bridge.replace(/FILEPATH=[^;]+/, "FILEPATH=/other/gcc")]) {
        write(log, original.replace(bridge, replacement));
        assertHold(fixture, host, "offline");
    }
});

test("rejects native tools from the other Windows architecture", t => {
    const fixture = new CutoverFixture(scratch(t));
    const host = "windows-arm64";
    const copied = readFileSync(join(fixture.root, "windows-x64/offline/native-tools.sha256"));
    fixture.hosts[host]!.native_tools_sha256 = write(join(fixture.root, host, "offline/native-tools.sha256"), copied);
    assertHold(fixture, host, "offline");
    assertHold(fixture, host, "fixed_point");
});

test("fixed-point validation rejects semantic corruption after reauthentication", t => {
    const fixture = new CutoverFixture(scratch(t));
    const host = "linux-x64";
    const path = join(fixture.root, host, "fixed-point.json");
    const original = readFileSync(path);
    const corruptions: Record<string, (record: any) => unknown> = {
        revision: d => { d.declared.revision = "1".repeat(40); },
        native: d => { delete d.host_environment.native; },
        fixtures: d => { d.fixtures.valid.fake = { bytes: 0, sha256: IDENTITY }; },
        error: d => { d.stages.stage1.error = "failed command"; },
        observations: d => { d.stages.stage1.observation_names = Array(OBSERVATIONS.length).fill("fake"); },
        generated: d => { d.stages.stage1.files = { "fake.c": { bytes: 42, sha256: IDENTITY } }; },
        inventory: d => { d.stages.stage1.c_inventory_sha256.fake = IDENTITY; },
        metadata: d => { d.stages.stage1.metadata_sha256 = IDENTITY; },
        packages: d => { d.packages.fake = { bytes: 42, sha256: IDENTITY }; },
        comparison: d => { d.raw_corpus.mismatches["valid-check"] = ["stderr"]; },
        emissionControl: d => { d.corruption_controls["c-unit"].mismatches = []; },
        proofControl: d => { d.proof_controls["verify-laws"]["manifest-producer"].error = "generic failure"; },
    };
    for (const [name, mutate] of Object.entries(corruptions)) {
        fixture.changeJson(host, "fixed-point.json", "fixed_point_sha256", mutate);
        assert.throws(() => fixture.fixed(host), Error, name);
        fixture.hosts[host]!.fixed_point_sha256 = write(path, original);
    }
});

test("rejects failed rollback and fabricated command evidence", t => {
    const fixture = new CutoverFixture(scratch(t));
    const host = "macos-arm64";
    const path = join(fixture.root, host, "rollback/result.json");
    const original = readFileSync(path, "utf8");
    fixture.changeJson(host, "rollback/result.json", "rollback_sha256", report => { report.passed = false; });
    assertHold(fixture, host, "rollback");
    for (const [index, label, ext, data] of [
        [1, "check", "json", '{"argv":["unrelated"],"exit":0}'], [1, "version", "stdout", "wrong version"],
        [1, "lsp", "stdout", ""], [1, "image", "json", '{"argv":["unrelated"],"exit":0}'],
        [0, "version", "stdout", "usage: zeo-dev source"], [2, "version", "stdout", "zeo 0.0.0"],
    ] as const) {
        const result = JSON.parse(original);
        const stage = result.stages[index];
        const evidence = join(fixture.root, host, "rollback", stage.step, label + "." + ext);
        const old = readFileSync(evidence);
        stage.commands_sha256[label][ext] = write(evidence, data);
        fixture.hosts[host]!.rollback_sha256 = document(path, result);
        assertHold(fixture, host, "rollback");
        write(evidence, old);
    }
});

test("requires the retained rollback source and image", t => {
    const fixture = new CutoverFixture(scratch(t));
    const host = "macos-arm64";
    for (const name of ["app.zeo", "example"]) {
        const path = join(fixture.root, host, "rollback/candidate", name);
        const original = readFileSync(path);
        write(path, "tampered");
        assertHold(fixture, host, "rollback");
        write(path, original);
    }
});
