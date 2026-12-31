import assert from "node:assert/strict";
import { join } from "node:path";
import { fixtures, read, reject, succeed, write, type Workspace } from "./support.ts";

const fixture = fixtures("wit_resources");

function custom_wit_world_is_resolved_before_component_linking(ws: Workspace) {
    const input = fixture("custom_wit_world_is_resolved_before_component_linking");
    const trial = ws.trial("demo:api/hello@0.1.0");
    trial.source(input("main.zeo"));
    const manifest = join(trial.directory, "package.toml");
    trial.wit("api.wit", input("api.wit"));
    succeed(trial.check());
    write(manifest, read(manifest).replace("hello@0.1.0", "hello@0.2.0"));
    const mismatch = reject(trial.check());
    assert.ok(mismatch.stderr.includes("WIT package demo:api@0.2.0 is missing"));
}

function custom_world_can_import_wasi_filesystem_without_zeo_bindings(ws: Workspace) {
    const input = fixture("custom_world_can_import_wasi_filesystem_without_zeo_bindings");
    const trial = ws.trial("demo:filesystem/hello@0.1.0");
    trial.wit("api.wit", input("api.wit"));
    trial.source(input("main.zeo"));
    const artifact = trial.build("iteration");
    ws.invoke(artifact, "run()", "42");
}

function custom_wit_scalar_import_and_export_generate_a_valid_component(ws: Workspace) {
    const input = fixture("custom_wit_scalar_import_and_export_generate_a_valid_component");
    const trial = ws.trial("demo:api/hello@0.1.0");
    trial.wit("api.wit", input("api.wit"));
    trial.source(input("main.zeo"));
    succeed(trial.check());
    const artifact = trial.build("iteration");
    const wit = succeed(ws.command("validator", ["component", "wit", artifact]));
    const actual = wit.stdout;
    assert.ok(actual.includes("import add: func(a: s32, b: s32) -> s32;"), actual);
    assert.ok(actual.includes("export run: func(value: s32) -> s32;"), actual);

    trial.source(input("wrong-signature.zeo"));
    const mismatch = reject(trial.check());
    const diagnostic = mismatch.stderr;
    assert.ok(diagnostic.includes("WIT export `run` expects"), diagnostic);
    assert.ok(diagnostic.includes("WIT contract declared here"), diagnostic);
}

function independent_c_component_exchanges_values_with_zeo(ws: Workspace) {
    const input = fixture("independent_c_component_exchanges_values_with_zeo");
    const trial = ws.trial("demo:api/hello@0.1.0");
    trial.wit("api.wit", input("api.wit"));
    trial.source(input("main.zeo"));
    const guest = trial.build("iteration");

    const provider = join(trial.directory, "provider");
    const wit = join(provider, "wit");
    const generated = join(provider, "generated");
    write(join(wit, "provider.wit"), input("provider.wit"));
    ws.bind(wit, "demo:provider/provider@0.1.0", generated);
    const body = join(provider, "provider.c");
    write(body, input("peer.c"));
    const providerComponent = join(provider, "provider.wasm");
    ws.reactor(body, generated, "provider", providerComponent, { include: false });
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(guest, providerComponent, composed);
    ws.invoke(composed, "run(41)", "42");
}

function imported_wit_resource_preserves_ownership_and_borrows(ws: Workspace) {
    const input = fixture("imported_wit_resource_preserves_ownership_and_borrows");
    const trial = ws.trial("demo:resourceprobe/app@0.1.0");
    const witInterface = "interface handles {\n        resource file { constructor(id: u32); read: func() -> u32; }\n        record holder { file: file, marker: u32 }\n        variant choice { file(file), empty }\n        take: func(file: file) -> u32;\n        open: func(id: u32) -> result<file, u32>;\n        inspect: func(value: result<file, u32>) -> u32;\n        hold: func(value: holder) -> u32;\n        choose: func(value: choice) -> choice;\n        drops: func() -> u32;\n    }";
    const witPackage = `package demo:resourceprobe@0.1.0; ${witInterface}`;
    trial.wit("app.wit", `${witPackage} world app { import handles; export run: func() -> u32; }`);
    trial.source(input("main.zeo"));
    const guest = trial.build("iteration");
    const peer = join(trial.directory, "provider");
    const peerWit = join(peer, "wit");
    const generated = join(peer, "generated");
    write(join(peerWit, "provider.wit"), `${witPackage} world provider { export handles; }`);
    ws.bind(peerWit, "provider", generated);
    write(join(peer, "provider.c"), input("provider.c"));
    const provider = join(peer, "provider.wasm");
    ws.reactor(join(peer, "provider.c"), generated, "provider", provider);
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(guest, provider, composed);
    ws.invoke(composed, "run()", "701");

    trial.source(input("forged-handle.zeo"));
    const forge = reject(trial.check());
    assert.ok(forge.stderr.includes("field is not visible"), forge.output);
    trial.source(input("escaped-borrow.zeo"));
    const escape = reject(trial.check());
    assert.ok(escape.stderr.includes("access conflicts with a live borrow"), escape.output);
    trial.source(input("copied-resource.zeo"));
    const copied = reject(trial.check());
    assert.ok(copied.stderr.includes("resource"), copied.output);
    trial.source(input("copied-variant.zeo"));
    const copiedVariant = reject(trial.check());
    assert.ok(copiedVariant.stderr.includes("resource"), copiedVariant.output);
}

function imported_wit_resource_releases_after_async_cancellation(ws: Workspace) {
    const input = fixture("imported_wit_resource_releases_after_async_cancellation");
    const trial = ws.trial("demo:resourcecancel/app@0.1.0");
    const witPackage = "package demo:resourcecancel@0.1.0; interface handles { resource file { constructor(id: u32); } drops: func() -> u32; }";
    trial.wit("api.wit", `${witPackage} world app { import handles; export run: async func() -> u32; export drops: func() -> u32; }`);
    trial.source(input("main.zeo"));
    const guest = trial.build("iteration");
    const provider = join(trial.directory, "provider");
    const providerWit = join(provider, "wit");
    const providerGenerated = join(provider, "generated");
    write(join(providerWit, "api.wit"), `${witPackage} world provider { export handles; }`);
    ws.bind(providerWit, "provider", providerGenerated);
    write(join(provider, "provider.c"), input("provider.c"));
    const providerComponent = join(provider, "provider.wasm");
    ws.reactor(join(provider, "provider.c"), providerGenerated, "provider", providerComponent);
    const consumer = join(trial.directory, "consumer");
    const consumerWit = join(consumer, "wit");
    const consumerGenerated = join(consumer, "generated");
    write(join(consumerWit, "api.wit"), `${witPackage} world consumer { import run: async func() -> u32; import drops: func() -> u32; export check: async func() -> u32; }`);
    ws.bind(consumerWit, "consumer", consumerGenerated);
    write(join(consumer, "consumer.c"), input("consumer.c"));
    const consumerComponent = join(consumer, "consumer.wasm");
    ws.reactor(join(consumer, "consumer.c"), consumerGenerated, "consumer", consumerComponent);
    const withProvider = join(trial.directory, "with-provider.wasm");
    ws.plug(guest, providerComponent, withProvider);
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(consumerComponent, withProvider, composed);
    ws.invoke(composed, "check()", "42");
}

function exports_owned_wit_resource_and_borrowed_method(ws: Workspace) {
    const input = fixture("exports_owned_wit_resource_and_borrowed_method");
    const trial = ws.trial("demo:resourceexport/app@0.1.0", "src/native/counter.c");
    write(join(trial.directory, "src/native/counter.c"), input("counter.c"));
    trial.wit("app.wit", input("app.wit"));
    trial.source(input("main.zeo"));
    const artifact = trial.build("iteration");
    succeed(ws.command("validator", ["component", "wit", artifact]));
    const peer = join(trial.directory, "consumer");
    const peerWit = join(peer, "wit");
    const generated = join(peer, "generated");
    write(join(peerWit, "app.wit"), input("consumer.wit"));
    ws.bind(peerWit, "consumer", generated);
    write(join(peer, "consumer.c"), input("consumer.c"));
    const peerComponent = join(peer, "consumer.wasm");
    ws.reactor(join(peer, "consumer.c"), generated, "consumer", peerComponent);
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(peerComponent, artifact, composed);
    ws.invoke(composed, "run()", "1015");

    trial.source(input("missing-destructor.zeo"));
    const missingDestructor = reject(ws.command("zeo", ["build", "package.toml", "--target", "app"], trial.directory));
    assert.ok(missingDestructor.stderr.includes("requires public fn handles_file_destructor"), missingDestructor.output);
    trial.source(input("missing-record.zeo"));
    const missingRecord = reject(ws.command("zeo", ["build", "package.toml", "--target", "app"], trial.directory));
    assert.ok(missingRecord.stderr.includes("requires root-module `pub struct HandlesHolder`"), missingRecord.output);
    trial.source(input("missing-variant.zeo"));
    const missingVariant = reject(ws.command("zeo", ["build", "package.toml", "--target", "app"], trial.directory));
    assert.ok(missingVariant.stderr.includes("requires root-module `pub enum HandlesChoice`"), missingVariant.output);
}

export const witResources = {
    custom_wit_world_is_resolved_before_component_linking,
    custom_world_can_import_wasi_filesystem_without_zeo_bindings,
    custom_wit_scalar_import_and_export_generate_a_valid_component,
    independent_c_component_exchanges_values_with_zeo,
    imported_wit_resource_preserves_ownership_and_borrows,
    imported_wit_resource_releases_after_async_cancellation,
    exports_owned_wit_resource_and_borrowed_method,
};
