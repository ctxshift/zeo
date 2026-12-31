import { join } from "node:path";
import { fixtures, write, type Workspace } from "./support.ts";

const fixture = fixtures("futures_streams");

function zeo_reads_a_wit_future_from_an_independent_component(ws: Workspace) {
    const input = fixture("zeo_reads_a_wit_future_from_an_independent_component");
    const trial = ws.trial("demo:futures/hello@0.1.0");
    trial.wit("app.wit", input("app.wit"));
    trial.source(input("main.zeo"));
    const artifact = trial.build("iteration");
    const peer = join(trial.directory, "peer");
    const wit = join(peer, "wit");
    const generated = join(peer, "generated");
    write(join(wit, "app.wit"), input("provider.wit"));
    ws.bind(wit, "provider", generated);
    write(join(peer, "provider.c"), input("provider.c"));
    const peerComponent = join(peer, "provider.wasm");
    ws.reactor(join(peer, "provider.c"), generated, "provider", peerComponent);
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(artifact, peerComponent, composed);
    ws.invoke(composed, "run()", "42");
}

function zeo_reads_partial_wit_byte_stream_from_an_independent_component(ws: Workspace) {
    const input = fixture("zeo_reads_partial_wit_byte_stream_from_an_independent_component");
    const trial = ws.trial("demo:streams/hello@0.1.0");
    trial.wit("app.wit", input("app.wit"));
    trial.source(input("main.zeo"));
    const artifact = trial.build("iteration");
    const peer = join(trial.directory, "peer");
    const wit = join(peer, "wit");
    const generated = join(peer, "generated");
    write(join(wit, "app.wit"), input("provider.wit"));
    ws.bind(wit, "provider", generated);
    write(join(peer, "provider.c"), input("provider.c"));
    const peerComponent = join(peer, "provider.wasm");
    ws.reactor(join(peer, "provider.c"), generated, "provider", peerComponent);
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(artifact, peerComponent, composed);
    ws.invoke(composed, "run()", "42");
}

function zeo_writes_a_wit_byte_stream_to_an_independent_component(ws: Workspace) {
    const input = fixture("zeo_writes_a_wit_byte_stream_to_an_independent_component");
    const trial = ws.trial("demo:streamwrite/hello@0.1.0");
    trial.wit("app.wit", input("app.wit"));
    trial.source(input("main.zeo"));
    const artifact = trial.build("iteration");
    const peer = join(trial.directory, "peer");
    const wit = join(peer, "wit");
    const generated = join(peer, "generated");
    write(join(wit, "app.wit"), input("provider.wit"));
    ws.bind(wit, "provider", generated);
    write(join(peer, "provider.c"), input("provider.c"));
    const peerComponent = join(peer, "provider.wasm");
    ws.reactor(join(peer, "provider.c"), generated, "provider", peerComponent);
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(artifact, peerComponent, composed);
    ws.invoke(composed, "run()", "42");
}

function host_cancels_a_pending_zeo_wit_byte_stream_read(ws: Workspace) {
    const input = fixture("host_cancels_a_pending_zeo_wit_byte_stream_read");
    const trial = ws.trial("demo:streamcancel/hello@0.1.0");
    trial.wit("app.wit", input("app.wit"));
    trial.source(input("main.zeo"));
    const guest = trial.build("iteration");
    const peer = join(trial.directory, "peer");

    const provider = join(peer, "provider");
    const providerWit = join(provider, "wit");
    const providerGenerated = join(provider, "generated");
    write(join(providerWit, "app.wit"), input("provider.wit"));
    ws.bind(providerWit, "provider", providerGenerated);
    write(join(provider, "provider.c"), input("provider.c"));
    const providerComponent = join(provider, "provider.wasm");
    ws.reactor(join(provider, "provider.c"), providerGenerated, "provider", providerComponent);
    const guestWithProvider = join(trial.directory, "guest-with-provider.wasm");
    ws.plug(guest, providerComponent, guestWithProvider);

    const consumer = join(peer, "consumer");
    const consumerWit = join(consumer, "wit");
    const consumerGenerated = join(consumer, "generated");
    write(join(consumerWit, "app.wit"), input("consumer.wit"));
    ws.bind(consumerWit, "consumer", consumerGenerated);
    write(join(consumer, "consumer.c"), input("consumer.c"));
    const consumerComponent = join(consumer, "consumer.wasm");
    ws.reactor(join(consumer, "consumer.c"), consumerGenerated, "consumer", consumerComponent);
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(consumerComponent, guestWithProvider, composed);
    ws.invoke(composed, "check()", "42");
}

export const futuresStreams = {
    zeo_reads_a_wit_future_from_an_independent_component,
    zeo_reads_partial_wit_byte_stream_from_an_independent_component,
    zeo_writes_a_wit_byte_stream_to_an_independent_component,
    host_cancels_a_pending_zeo_wit_byte_stream_read,
};
