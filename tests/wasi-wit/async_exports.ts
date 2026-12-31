import assert from "node:assert/strict";
import { join } from "node:path";
import { fixtures, reject, write, type Workspace } from "./support.ts";

const fixture = fixtures("async_exports");

function wasi_host_drives_async_export_callback(ws: Workspace) {
    const input = fixture("wasi_host_drives_async_export_callback");
    const trial = ws.trial();
    const wit = join(trial.directory, "wit");
    const generated = join(trial.directory, "generated");
    write(join(wit, "app.wit"), input("app.wit"));
    ws.bind(wit, "app", generated);
    write(join(trial.directory, "async.c"), input("async.c"));
    const artifact = join(trial.directory, "async.wasm");
    ws.reactor(join(trial.directory, "async.c"), generated, "app", artifact, { options: ["-std=c17"], cwd: trial.directory });
    ws.validate(artifact);
    ws.invoke(artifact, "run()", "42");
}

function zeo_async_scalar_export_uses_host_callback(ws: Workspace) {
    const input = fixture("zeo_async_scalar_export_uses_host_callback");
    const trial = ws.trial("demo:asynctest/hello@0.1.0");
    trial.wit("app.wit", input("app.wit"));
    trial.source(input("main.zeo"));
    const artifact = trial.build("iteration");
    ws.invoke(artifact, "run(40)", "42");

    {
        const peer = join(trial.directory, "peer");
        const peerWit = join(peer, "wit");
        const generated = join(peer, "generated");
        write(join(peerWit, "app.wit"), input("consumer.wit"));
        ws.bind(peerWit, "consumer", generated);
        write(join(peer, "consumer.c"), input("consumer.c"));
        const peerComponent = join(peer, "consumer.wasm");
        ws.reactor(join(peer, "consumer.c"), generated, "consumer", peerComponent);
        const composed = join(trial.directory, "composed.wasm");
        ws.plug(peerComponent, artifact, composed);
        ws.invoke(composed, "check()", "42");
    }

    trial.source(input("sync-export.zeo"));
    const mismatch = reject(ws.command("zeo", ["build", "--profile", "iteration"], trial.directory));
    const diagnostic = mismatch.stderr;
    assert.ok(diagnostic.includes("expects a public async fn run"), diagnostic);
    assert.ok(diagnostic.includes("WIT contract declared here"), diagnostic);
}

function zeo_async_named_interface_export_uses_host_callback(ws: Workspace) {
    const input = fixture("zeo_async_named_interface_export_uses_host_callback");
    const trial = ws.trial("demo:service/hello@0.1.0");
    trial.wit("app.wit", input("app.wit"));
    trial.source(input("main.zeo"));
    const guest = trial.build("iteration");
    const peer = join(trial.directory, "peer");
    const wit = join(peer, "wit");
    const generated = join(peer, "generated");
    write(join(wit, "app.wit"), input("consumer.wit"));
    ws.bind(wit, "consumer", generated);
    write(join(peer, "consumer.c"), input("consumer.c"));
    const peerComponent = join(peer, "consumer.wasm");
    ws.reactor(join(peer, "consumer.c"), generated, "consumer", peerComponent);
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(peerComponent, guest, composed);
    ws.invoke(composed, "check()", "42");
}

function zeo_async_named_interface_export_returns_result_values(ws: Workspace) {
    const input = fixture("zeo_async_named_interface_export_returns_result_values");
    const trial = ws.trial("demo:asyncresult/hello@0.1.0");
    trial.wit("app.wit", input("app.wit"));
    trial.source(input("main.zeo"));
    const guest = trial.build("iteration");
    const peer = join(trial.directory, "peer");
    const wit = join(peer, "wit");
    const generated = join(peer, "generated");
    write(join(wit, "app.wit"), input("consumer.wit"));
    ws.bind(wit, "consumer", generated);
    write(join(peer, "consumer.c"), input("consumer.c"));
    const peerComponent = join(peer, "consumer.wasm");
    ws.reactor(join(peer, "consumer.c"), generated, "consumer", peerComponent);
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(peerComponent, guest, composed);
    ws.invoke(composed, "check()", "42");
}

function async_wit_export_releases_owned_resource_after_success_and_cancellation(ws: Workspace) {
    const input = fixture("async_wit_export_releases_owned_resource_after_success_and_cancellation");
    const trial = ws.trial("demo:resourceasync/hello@0.1.0", "src/native/counter.c");
    write(join(trial.directory, "src/native/counter.c"), input("counter.c"));
    trial.wit("app.wit", input("app.wit"));
    trial.source(input("main.zeo"));
    const guest = trial.build("iteration");
    const peer = join(trial.directory, "peer");
    const wit = join(peer, "wit");
    const generated = join(peer, "generated");
    write(join(wit, "app.wit"), input("consumer.wit"));
    ws.bind(wit, "consumer", generated);
    write(join(peer, "consumer.c"), input("consumer.c"));
    const peerComponent = join(peer, "consumer.wasm");
    ws.reactor(join(peer, "consumer.c"), generated, "consumer", peerComponent);
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(peerComponent, guest, composed);
    ws.invoke(composed, "check()", "42");
}

function async_wit_export_returns_owned_resource_and_error(ws: Workspace) {
    const input = fixture("async_wit_export_returns_owned_resource_and_error");
    const trial = ws.trial("demo:asyncopen/hello@0.1.0", "src/native/counter.c");
    write(join(trial.directory, "src/native/counter.c"), input("counter.c"));
    trial.wit("app.wit", input("app.wit"));
    trial.source(input("main.zeo"));
    const guest = trial.build("iteration");
    const peer = join(trial.directory, "peer");
    const wit = join(peer, "wit");
    const generated = join(peer, "generated");
    write(join(wit, "app.wit"), input("consumer.wit"));
    ws.bind(wit, "consumer", generated);
    write(join(peer, "consumer.c"), input("consumer.c"));
    const peerComponent = join(peer, "consumer.wasm");
    ws.reactor(join(peer, "consumer.c"), generated, "consumer", peerComponent);
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(peerComponent, guest, composed);
    ws.invoke(composed, "check()", "42");
}

function zeo_async_export_waits_for_registered_native_subtask(ws: Workspace) {
    const input = fixture("zeo_async_export_waits_for_registered_native_subtask");
    const trial = ws.trial("demo:wait/hello@0.1.0", "src/native/wait.c");
    write(join(trial.directory, "src/native/wait.c"), input("wait.c"));
    trial.wit("app.wit", input("app.wit"));
    trial.source(input("main.zeo"));
    const artifact = trial.build("iteration");
    ws.invoke(artifact, "run()", "42");
    ws.invoke(artifact, "cancel()", "42");
}

export const asyncExports = {
    wasi_host_drives_async_export_callback,
    zeo_async_scalar_export_uses_host_callback,
    zeo_async_named_interface_export_uses_host_callback,
    zeo_async_named_interface_export_returns_result_values,
    async_wit_export_releases_owned_resource_after_success_and_cancellation,
    async_wit_export_returns_owned_resource_and_error,
    zeo_async_export_waits_for_registered_native_subtask,
};
