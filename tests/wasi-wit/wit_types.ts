import assert from "node:assert/strict";
import { join } from "node:path";
import { fixtures, reject, write, type Workspace } from "./support.ts";

const fixture = fixtures("wit_types");

function recordRoundTrip(ws: Workspace, zeoImports: boolean) {
    const input = fixture("record_round_trip");
    const trial = ws.trial("demo:shapes/app@0.1.0");
    const witInterface =
        "interface math { record pair { x: s32, y: s32 } add: func(value: pair) -> pair; }";
    const witPackage = `package demo:shapes@0.1.0; ${witInterface} `;
    const peerName = zeoImports ? "provider" : "consumer";
    const guestWorld = zeoImports
        ? "world app { import math; export run: func(a: s32, b: s32) -> s32; }"
        : "world app { export math; }";
    const peerWorld = zeoImports
        ? "world provider { export math; }"
        : "world consumer { import math; export run: func(a: s32, b: s32) -> s32; }";
    trial.wit("api.wit", `${witPackage}${guestWorld}`);
    trial.source(input(`${peerName}.zeo`));
    const guest = trial.build("iteration");
    const peer = join(trial.directory, "peer");
    const wit = join(peer, "wit");
    const generated = join(peer, "generated");
    write(join(wit, "peer.wit"), `${witPackage}${peerWorld}`);
    ws.bind(wit, `demo:shapes/${peerName}@0.1.0`, generated);
    const implementation = join(peer, "impl.c");
    write(implementation, input(`${peerName}.c`));
    const peerComponent = join(peer, "peer.wasm");
    ws.reactor(implementation, generated, peerName, peerComponent);
    const composed = join(trial.directory, "composed.wasm");
    const [root, plug] = zeoImports ? [guest, peerComponent] : [peerComponent, guest];
    ws.plug(root, plug, composed);
    ws.invoke(composed, "run(20,21)", "43");
}

function zeo_imports_an_independent_c_record_interface(ws: Workspace) {
    recordRoundTrip(ws, true);
}

function zeo_exports_a_record_interface_to_an_independent_c_component(ws: Workspace) {
    recordRoundTrip(ws, false);
}

function world_type_aliases_round_trip_with_an_independent_c_component(ws: Workspace) {
    const input = fixture("world_type_aliases_round_trip_with_an_independent_c_component");
    const trial = ws.trial("demo:alias/app@0.1.0");
    const shapes = "interface shapes { record pair { left: s32, right: s32 } record box { item: pair, extra: s32 } variant choice { no, number(s32), pair(pair) } }";
    trial.wit("api.wit", `package demo:alias@0.1.0; ${shapes} world app { use shapes.{pair, box, choice}; export inspect: func(value: pair) -> s32; export total: func(value: box) -> s32; export choose: func(value: choice) -> s32; export echo-choice: func(value: choice) -> choice; export bounce: func(value: option<pair>) -> option<pair>; export outcome: func(value: result<pair, s32>) -> result<pair, s32>; }`);
    trial.source(input("main.zeo"));
    const guest = trial.build("iteration");

    const peer = join(trial.directory, "peer");
    const wit = join(peer, "wit");
    const generated = join(peer, "generated");
    write(join(wit, "peer.wit"), `package demo:alias@0.1.0; ${shapes} world consumer { use shapes.{pair, box, choice}; import inspect: func(value: pair) -> s32; import total: func(value: box) -> s32; import choose: func(value: choice) -> s32; import echo-choice: func(value: choice) -> choice; import bounce: func(value: option<pair>) -> option<pair>; import outcome: func(value: result<pair, s32>) -> result<pair, s32>; export run: func() -> s32; export invalid-tag: func() -> s32; }`);
    ws.bind(wit, "consumer", generated);
    write(join(peer, "peer.c"), input("peer.c"));
    const component = join(peer, "peer.wasm");
    ws.reactor(join(peer, "peer.c"), generated, "consumer", component);
    const composed = join(trial.directory, "composed.wasm");
    ws.plug(component, guest, composed);
    ws.invoke(composed, "run()", "111");
    const invalid = reject(ws.command("runtime", ["run", "--invoke", "invalid-tag()", composed]));
    assert.ok(invalid.stderr.includes("invalid variant discriminant"));
}

function unsupported_nested_wit_shape_points_to_source(ws: Workspace) {
    const input = fixture("unsupported_nested_wit_shape_points_to_source");
    const trial = ws.trial("demo:nested/app@0.1.0");
    trial.source(input("main.zeo"));
    for (const [file, expected] of [
        ["list-of-options.wit", "WIT lists currently require"],
        ["nested-owner.wit", "nested WIT resource records"],
        ["borrowed-field.wit", "borrowed WIT resource fields"],
        ["async-result-parameter.wit", "freestanding scalar signature"],
    ]) {
        trial.wit("api.wit", input(file));
        const diagnostic = reject(trial.check()).stderr;
        assert.ok(diagnostic.includes("api.wit:1:"), diagnostic);
        assert.ok(diagnostic.includes(expected), diagnostic);
    }
}

function record_export_signature_mismatch_points_to_wit_contract(ws: Workspace) {
    const input = fixture("record_export_signature_mismatch_points_to_wit_contract");
    const trial = ws.trial("demo:shapes/app@0.1.0");
    trial.wit("api.wit", input("api.wit"));
    trial.source(input("main.zeo"));
    const check = reject(trial.check());
    const message = check.stderr;
    assert.ok(message.includes("MathPair"), message);
    assert.ok(message.includes("WIT contract declared here"), message);
}

function aggregateRoundTrip(ws: Workspace, zeoImports: boolean, kind: "option" | "result" | "variant") {
    const input = fixture("aggregate_round_trip");
    const [declaration, signature] = {
        option: ["", "option<s32>"],
        result: ["", "result<s32, s32>"],
        variant: ["variant pick { no, number(s32), flag(bool) }", "pick"],
    }[kind];
    const trial = ws.trial("demo:sum/app@0.1.0");
    const witInterface = `interface ops { ${declaration} bounce: func(value: ${signature}) -> ${signature}; }`;
    const witPackage = `package demo:sum@0.1.0; ${witInterface}`;
    trial.wit("api.wit", `${witPackage} world app { ${zeoImports ? "import ops; export run: func(value: s32) -> s32;" : "export ops;"} }`);
    trial.source(input(`${kind}-${zeoImports ? "import" : "export"}.zeo`));
    const guest = trial.build("iteration");
    const peerName = zeoImports ? "provider" : "consumer";
    const peer = join(trial.directory, "peer");
    const wit = join(peer, "wit");
    const generated = join(peer, "generated");
    write(join(wit, "peer.wit"), `${witPackage} world ${peerName} { ${zeoImports ? "export ops;" : "import ops; export run: func(value: s32) -> s32;"} }`);
    ws.bind(wit, `demo:sum/${peerName}@0.1.0`, generated);
    const implementation = join(peer, "impl.c");
    write(implementation, input(`${kind}-${peerName}.c`));
    const peerComponent = join(peer, "peer.wasm");
    ws.reactor(implementation, generated, peerName, peerComponent);
    const composed = join(trial.directory, "composed.wasm");
    const [root, plug] = zeoImports ? [guest, peerComponent] : [peerComponent, guest];
    ws.plug(root, plug, composed);
    ws.invoke(composed, "run(41)", "42");
}

function zeo_imports_options_results_and_variants_from_c(ws: Workspace) {
    for (const kind of ["option", "result", "variant"]) {
        aggregateRoundTrip(ws, true, kind);
    }
}

function zeo_exports_options_results_and_variants_to_c(ws: Workspace) {
    for (const kind of ["option", "result", "variant"]) {
        aggregateRoundTrip(ws, false, kind);
    }
}

export const witTypes = {
    zeo_imports_an_independent_c_record_interface,
    zeo_exports_a_record_interface_to_an_independent_c_component,
    world_type_aliases_round_trip_with_an_independent_c_component,
    unsupported_nested_wit_shape_points_to_source,
    record_export_signature_mismatch_points_to_wit_contract,
    zeo_imports_options_results_and_variants_from_c,
    zeo_exports_options_results_and_variants_to_c,
};
