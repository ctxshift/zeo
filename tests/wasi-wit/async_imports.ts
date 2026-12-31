import { join } from "node:path";
import { fixtures, write, type Workspace } from "./support.ts";

const fixture = fixtures("async_imports");

function concurrent_async_exports_cancel_independently(ws: Workspace) {
    const input = fixture("concurrent_async_exports_cancel_independently");
    const trial = ws.trial("demo:asynctest/hello@0.1.0", "src/native/counter.c");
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
    ws.invoke(composed, "check()", "42", 5_000);
}

function zeo_async_named_interface_import_resumes_from_independent_component(ws: Workspace) {
    const input = fixture("zeo_async_named_interface_import_resumes_from_independent_component");
    const trial = ws.trial("demo:asyncimport/hello@0.1.0");
    const witPackage = "package demo:asyncimport@0.1.0; interface math { resource token { constructor(id: u32); read: func() -> u32; } add: async func(value: u32) -> u32; compute: async func(value: u32) -> result<u32, u32>; move-token: async func(token: token) -> token; enable: async func(); drops: func() -> u32; }";
    trial.wit("app.wit", `${witPackage} world hello { import math; export run: async func(value: u32) -> u32; export cancel-run: async func(mode: u32) -> u32; export drops: func() -> u32; }`);
    trial.source(input("main.zeo"));
    const artifact = trial.build("iteration");
    const peer = join(trial.directory, "peer");
    const generated = join(peer, "generated");
    write(join(peer, "wit/app.wit"), `${witPackage} world provider { export math; }`);
    ws.bind(join(peer, "wit"), "provider", generated);
    write(join(peer, "provider.c"), input("provider.c"));
    const peerComponent = join(peer, "provider.wasm");
    ws.reactor(join(peer, "provider.c"), generated, "provider", peerComponent);
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(artifact, peerComponent, composed);
    ws.invoke(composed, "run(40)", "42");
    const consumer = join(trial.directory, "consumer");
    const consumerGenerated = join(consumer, "generated");
    write(join(consumer, "wit/app.wit"), input("app.wit"));
    ws.bind(join(consumer, "wit"), "consumer", consumerGenerated);
    write(join(consumer, "consumer.c"), input("consumer.c"));
    const consumerComponent = join(consumer, "consumer.wasm");
    ws.reactor(join(consumer, "consumer.c"), consumerGenerated, "consumer", consumerComponent);
    const withConsumer = join(trial.directory, "with-consumer.wasm");
    ws.plug(consumerComponent, artifact, withConsumer);
    const completed = join(trial.directory, "completed.wasm");
    ws.plug(withConsumer, peerComponent, completed);
    ws.invoke(completed, "check()", "42", 5_000);
}

function zeo_async_import_resumes_from_independent_component_waitable(ws: Workspace) {
    const input = fixture("zeo_async_import_resumes_from_independent_component_waitable");
    const trial = ws.trial("demo:asyncimport/hello@0.1.0", "src/native/counter.c");
    write(join(trial.directory, "src/native/counter.c"), input("counter.c"));
    trial.wit("app.wit", input("app.wit"));
    trial.source(input("main.zeo"));
    const artifact = trial.build("iteration");

    const peer = join(trial.directory, "peer");
    const peerWit = join(peer, "wit");
    const generated = join(peer, "generated");
    write(join(peerWit, "app.wit"), input("provider.wit"));
    ws.bind(peerWit, "provider", generated);
    write(join(peer, "provider.c"), input("provider.c"));
    const peerComponent = join(peer, "provider.wasm");
    ws.reactor(join(peer, "provider.c"), generated, "provider", peerComponent);
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(artifact, peerComponent, composed);
    ws.invoke(composed, "run(40)", "42");

    const consumer = join(trial.directory, "consumer");
    const consumerWit = join(consumer, "wit");
    const consumerGenerated = join(consumer, "generated");
    write(join(consumerWit, "app.wit"), input("consumer.wit"));
    ws.bind(consumerWit, "consumer", consumerGenerated);
    write(join(consumer, "consumer.c"), input("consumer.c"));
    const consumerComponent = join(consumer, "consumer.wasm");
    ws.reactor(join(consumer, "consumer.c"), consumerGenerated, "consumer", consumerComponent);
    const withConsumer = join(trial.directory, "with-consumer.wasm");
    ws.plug(consumerComponent, artifact, withConsumer);
    const completed = join(trial.directory, "completed.wasm");
    ws.plug(withConsumer, peerComponent, completed);
    ws.invoke(completed, "check()", "42", 5_000);
}

export const asyncImports = {
    concurrent_async_exports_cancel_independently,
    zeo_async_named_interface_import_resumes_from_independent_component,
    zeo_async_import_resumes_from_independent_component_waitable,
};
