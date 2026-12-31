import assert from "node:assert/strict";
import { join } from "node:path";
import { fixtures, read, reject, succeed, write, type Workspace } from "./support.ts";

const fixture = fixtures("wit_collections");

function wit_empty_byte_sequences_have_non_null_borrowed_views(ws: Workspace) {
    const input = fixture("wit_empty_byte_sequences_have_non_null_borrowed_views");
    const trial = ws.trial("demo:empty/app@0.1.0");
    trial.wit("api.wit", input("api.wit"));
    trial.source(input("main.zeo"));
    const guest = trial.build("iteration");
    for (const call of ["check-text(\"\")", "check-bytes([])"]) {
        ws.invoke(guest, call, "true");
    }
}

function zeo_forwards_strings_and_byte_lists_between_independent_c_components(ws: Workspace) {
    const input = fixture("zeo_forwards_strings_and_byte_lists_between_independent_c_components");
    for (const [kind, fixtureName] of [["string", "string"], ["list<u8>", "bytes"]]) {
        const trial = ws.trial("demo:relay/app@0.1.0");
        const witInterface = `bounce: func(value: ${kind}) -> ${kind};`;
        const witPackage = `package demo:relay@0.1.0; interface echo { ${witInterface} } interface ops { ${witInterface} }`;
        trial.wit("api.wit", `${witPackage} world app { import echo; export ops; }`);
        trial.source(input(`${fixtureName}.zeo`));
        const guest = trial.build("iteration");
        const peers: string[] = [];
        for (const peerName of ["provider", "consumer"]) {
            const peer = join(trial.directory, peerName);
            const wit = join(peer, "wit");
            const generated = join(peer, "generated");
            const consumerWorld = kind === "string"
                ? "import ops; export run: func() -> s32; export run-bad-return: func() -> s32; export run-bad-input: func() -> s32;"
                : "import ops; export run: func() -> s32;";
            const world = peerName === "provider" ? "export echo;" : consumerWorld;
            write(join(wit, "api.wit"), `${witPackage} world ${peerName} { ${world} }`);
            ws.bind(wit, `demo:relay/${peerName}@0.1.0`, generated);
            const body = input(`${fixtureName}-${peerName}.c`);
            const implementation = join(peer, "impl.c");
            write(implementation, body);
            const component = join(peer, "peer.wasm");
            ws.reactor(implementation, generated, peerName, component);
            peers.push(component);
        }
        const withProvider = join(trial.directory, "with-provider.wasm");
        ws.plug(guest, peers[0], withProvider);
        const composed = join(trial.directory, "composed.wasm");
        ws.plug(peers[1], withProvider, composed);
        ws.invoke(composed, "run()", "42");
        if (kind === "string") {
            for (const name of ["run-bad-return()", "run-bad-input()"]) {
                reject(ws.command("runtime", ["run", "--invoke", name, composed]));
            }
        }
    }
}

function zeo_forwards_typed_lists_between_independent_c_components(ws: Workspace) {
    const input = fixture("zeo_forwards_typed_lists_between_independent_c_components");
    for (const record of [false, true]) {
        const trial = ws.trial("demo:arrays/app@0.1.0");
        const declaration = record ? "record point { x: s32, y: s32 } record pair { point: point }" : "";
        const element = record ? "pair" : "s32";
        const witPackage = `package demo:arrays@0.1.0; interface shapes { ${declaration} bounce: func(value: list<${element}>) -> list<${element}>; }`;
        trial.wit("api.wit", `${witPackage} world app { import shapes; export shapes; }`);
        const fixtureName = record ? "record" : "scalar";
        trial.source(input(`${fixtureName}.zeo`));
        const guest = trial.build("iteration");
        const peers: string[] = [];
        for (const peerName of ["provider", "consumer"]) {
            const peer = join(trial.directory, peerName);
            const wit = join(peer, "wit");
            const generated = join(peer, "generated");
            const world = peerName === "provider" ? "export shapes;" : "import shapes; export check: func() -> s32;";
            write(join(wit, "api.wit"), `${witPackage} world ${peerName} { ${world} }`);
            ws.bind(wit, `demo:arrays/${peerName}@0.1.0`, generated);
            const body = input(`${fixtureName}-${peerName}.c`);
            const implementation = join(peer, "impl.c");
            write(implementation, body);
            const component = join(peer, "peer.wasm");
            ws.reactor(implementation, generated, peerName, component);
            peers.push(component);
        }
        const withProvider = join(trial.directory, "with-provider.wasm");
        ws.plug(guest, peers[0], withProvider);
        const composed = join(trial.directory, "composed.wasm");
        ws.plug(peers[1], withProvider, composed);
        ws.invoke(composed, "check()", "42");
    }
}

function zeo_and_c_components_interoperate_wit_scalar_maps(ws: Workspace) {
    const input = fixture("zeo_and_c_components_interoperate_wit_scalar_maps");
    const trial = ws.trial("demo:maps/app@0.3.1");
    const witPackage = "package demo:maps@0.3.1; interface values { bounce: func(value: map<u32,u32>) -> map<u32,u32>; }";
    trial.wit("api.wit", `${witPackage} world app { import values; export values; }`);
    trial.source(input("main.zeo"));
    const guest = trial.build("iteration");
    const peers: string[] = [];
    for (const peerName of ["provider", "consumer"]) {
        const peer = join(trial.directory, peerName);
        const wit = join(peer, "wit");
        const generated = join(peer, "generated");
        const world = peerName === "provider" ? "export values;" : "import values; export check: func() -> s32;";
        write(join(wit, "api.wit"), `${witPackage} world ${peerName} { ${world} }`);
        ws.bind(wit, `demo:maps/${peerName}@0.3.1`, generated);
        const body = input(`${peerName}.c`);
        const implementation = join(peer, "impl.c");
        write(implementation, body);
        const component = join(peer, "peer.wasm");
        ws.reactor(implementation, generated, peerName, component);
        peers.push(component);
    }
    for (const component of [guest, ...peers]) {
        ws.validate(component);
    }
    const withProvider = join(trial.directory, "with-provider.wasm");
    ws.plug(guest, peers[0], withProvider);
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(peers[1], withProvider, composed);
    ws.invoke(composed, "check()", "42", undefined, ["-W", "component-model-map=y"]);
}

function plain_named_wit_interfaces_keep_labels_and_external_ids(ws: Workspace) {
    const input = fixture("plain_named_wit_interfaces_keep_labels_and_external_ids");
    const trial = ws.trial("demo:labels/app@0.3.1");
    const witPackage = "package demo:labels@0.3.1; interface store { get: func(key: u32) -> u32; }";
    const world = "world app { @external-id(\"//One\") import one: store; @external-id(\"//Two\") import two: store; @external-id(\"//Three\") export three: store; export run: func(value: u32) -> u32; }";
    trial.wit("api.wit", `${witPackage} ${world}`);
    trial.source(input("main.zeo"));
    const guest = trial.build("iteration");
    ws.validate(guest);
    const printed = succeed(ws.command("validator", ["print", guest]));
    const wat = printed.stdout;
    for (const marker of [
        "(import \"one\"",
        "(import \"two\"",
        "\"three\" (implements \"demo:labels/store@0.3.1\")",
        "(external-id \"//One\")",
        "(external-id \"//Two\")",
        "(external-id \"//Three\")",
    ]) {
        assert.ok(wat.includes(marker), `missing ${marker} in component output`);
    }
    const peer = join(trial.directory, "peer");
    const peerWit = join(peer, "wit");
    const generated = join(peer, "generated");
    write(join(peerWit, "api.wit"), `${witPackage} ${world}`);
    ws.bind(peerWit, "demo:labels/app@0.3.1", generated);
    const header = read(join(generated, "app.h"));
    assert.ok(header.includes("one_get(uint32_t key)"));
    assert.ok(header.includes("two_get(uint32_t key)"));
    const implementation = join(peer, "impl.c");
    write(implementation, input("peer.c"));
    const component = join(peer, "peer.wasm");
    ws.reactor(implementation, generated, "app", component);
    ws.validate(component);
    const peers: string[] = [];
    for (const name of ["provider", "consumer"]) {
        const peer = join(trial.directory, name);
        const wit = join(peer, "wit");
        const generated = join(peer, "generated");
        const world = name === "provider" ? "world provider { @external-id(\"//One\") export one: store; @external-id(\"//Two\") export two: store; }" : "world consumer { @external-id(\"//Three\") import three: store; import run: func(value: u32) -> u32; export check: func() -> u32; }";
        write(join(wit, "api.wit"), `${witPackage} ${world}`);
        ws.bind(wit, `demo:labels/${name}@0.3.1`, generated);
        const body = input(`${name}.c`);
        write(join(peer, "impl.c"), body);
        const component = join(peer, "peer.wasm");
        ws.reactor(join(peer, "impl.c"), generated, name, component);
        peers.push(component);
    }
    const withProvider = join(trial.directory, "with-provider.wasm");
    ws.plug(guest, peers[0], withProvider);
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(peers[1], withProvider, composed);
    ws.invoke(composed, "check()", "42", undefined, ["-W", "component-model-implements=y"]);
}

export const witCollections = {
    wit_empty_byte_sequences_have_non_null_borrowed_views,
    zeo_forwards_strings_and_byte_lists_between_independent_c_components,
    zeo_forwards_typed_lists_between_independent_c_components,
    zeo_and_c_components_interoperate_wit_scalar_maps,
    plain_named_wit_interfaces_keep_labels_and_external_ids,
};
