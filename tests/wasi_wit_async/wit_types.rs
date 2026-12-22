use crate::common;
use crate::common::wasi::{Trial, installed_tools};
use std::process::Command;

fn record_round_trip(zeo_imports: bool) {
    let Some(composer) = crate::common::wasi::composer() else {
        return;
    };
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:shapes/app@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    let interface =
        "interface math { record pair { x: s32, y: s32 } add: func(value: pair) -> pair; }";
    let package = format!("package demo:shapes@0.1.0; {interface} ");
    let (guest_world, peer_world, guest_source, peer_body, peer_name) = if zeo_imports {
        (
            "world app { import math; export run: func(a: s32, b: s32) -> s32; }",
            "world provider { export math; }",
            "use wit; pub fn run(a: i32, b: i32) -> i32 { const pair = wit.MathPair { x: a, y: b }; const answer = wit.math_add(pair); return answer.x + answer.y; }",
            "#include \"provider.h\"\nvoid exports_demo_shapes_math_add(exports_demo_shapes_math_pair_t *value, exports_demo_shapes_math_pair_t *ret) { ret->x = value->x + 1; ret->y = value->y + 1; }",
            "provider",
        )
    } else {
        (
            "world app { export math; }",
            "world consumer { import math; export run: func(a: s32, b: s32) -> s32; }",
            "use wit; pub fn math_add(value: wit.MathPair) -> wit.MathPair { return wit.MathPair { x: value.x + 1, y: value.y + 1 }; }",
            "#include \"consumer.h\"\nint32_t exports_consumer_run(int32_t a, int32_t b) { demo_shapes_math_pair_t input = { a, b }; demo_shapes_math_pair_t output; demo_shapes_math_add(&input, &output); return output.x + output.y; }",
            "consumer",
        )
    };
    std::fs::write(
        trial.0.join("wit/api.wit"),
        format!("{package}{guest_world}"),
    )
    .unwrap();
    trial.source(guest_source);
    let guest = trial.build("iteration");
    let peer = trial.0.join("peer");
    let wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(wit.join("peer.wit"), format!("{package}{peer_world}")).unwrap();
    let generation = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&wit)
        .arg("--world")
        .arg(format!("demo:shapes/{peer_name}@0.1.0"))
        .arg("--out-dir")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        generation.status.success(),
        "{}",
        String::from_utf8_lossy(&generation.stderr)
    );
    let implementation = peer.join("impl.c");
    std::fs::write(&implementation, peer_body).unwrap();
    let peer_component = peer.join("peer.wasm");
    let compile = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg(&implementation)
        .arg(generated.join(format!("{peer_name}.c")))
        .arg(generated.join(format!("{peer_name}_component_type.o")))
        .arg("-I")
        .arg(&generated)
        .arg("-o")
        .arg(&peer_component)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let composed = trial.0.join("composed.wasm");
    let (root, plug) = if zeo_imports {
        (&guest, &peer_component)
    } else {
        (&peer_component, &guest)
    };
    let composition = Command::new(composer)
        .arg("plug")
        .arg(root)
        .arg("--plug")
        .arg(plug)
        .arg("-o")
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        composition.status.success(),
        "{}",
        String::from_utf8_lossy(&composition.stderr)
    );
    let run = Command::new(&tools.runtime)
        .args(["run", "--invoke", "run(20,21)"])
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8(run.stdout).unwrap().trim(), "43");
}

#[test]
fn zeo_imports_an_independent_c_record_interface() {
    record_round_trip(true);
}

#[test]
fn zeo_exports_a_record_interface_to_an_independent_c_component() {
    record_round_trip(false);
}

#[test]
fn world_type_aliases_round_trip_with_an_independent_c_component() {
    let Some(composer) = crate::common::wasi::composer() else {
        return;
    };
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:alias/app@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    let shapes = "interface shapes { record pair { left: s32, right: s32 } record box { item: pair, extra: s32 } variant choice { no, number(s32), pair(pair) } }";
    std::fs::write(trial.0.join("wit/api.wit"), format!("package demo:alias@0.1.0; {shapes} world app {{ use shapes.{{pair, box, choice}}; export inspect: func(value: pair) -> s32; export total: func(value: box) -> s32; export choose: func(value: choice) -> s32; export echo-choice: func(value: choice) -> choice; export bounce: func(value: option<pair>) -> option<pair>; export outcome: func(value: result<pair, s32>) -> result<pair, s32>; }}")).unwrap();
    trial.source("use wit; pub fn inspect(value: wit.ShapesPair) -> i32 { return value.left + value.right; } pub fn total(value: wit.ShapesBox) -> i32 { return value.item.left + value.item.right + value.extra; } pub fn choose(value: wit.ShapesChoice) -> i32 { match value { wit.ShapesChoice.No => { return 0; } wit.ShapesChoice.Number(number) => { return number; } wit.ShapesChoice.Pair(pair) => { return pair.left + pair.right; } } } pub fn echo_choice(value: wit.ShapesChoice) -> wit.ShapesChoice { return value; } pub fn bounce(value: Option<wit.ShapesPair>) -> Option<wit.ShapesPair> { return value; } pub fn outcome(value: Result<wit.ShapesPair, i32>) -> Result<wit.ShapesPair, i32> { return value; }");
    let guest = trial.build("iteration");

    let peer = trial.0.join("peer");
    let wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(wit.join("peer.wit"), format!("package demo:alias@0.1.0; {shapes} world consumer {{ use shapes.{{pair, box, choice}}; import inspect: func(value: pair) -> s32; import total: func(value: box) -> s32; import choose: func(value: choice) -> s32; import echo-choice: func(value: choice) -> choice; import bounce: func(value: option<pair>) -> option<pair>; import outcome: func(value: result<pair, s32>) -> result<pair, s32>; export run: func() -> s32; export invalid-tag: func() -> s32; }}")).unwrap();
    let generation = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&wit)
        .args(["--world", "consumer", "--out-dir"])
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        generation.status.success(),
        "{}",
        String::from_utf8_lossy(&generation.stderr)
    );
    std::fs::write(peer.join("peer.c"), "#include \"consumer.h\"\n__attribute__((__import_module__(\"$root\"), __import_name__(\"choose\"))) extern int32_t __wasm_import_consumer_choose(int32_t, int32_t, int32_t);\nint32_t exports_consumer_run(void) { consumer_pair_t value = {2, 3}; consumer_pair_t bounced = {0}; consumer_pair_t out = {0}; int32_t error = 0; consumer_result_pair_s32_t good = {0}; good.val.ok = value; consumer_result_pair_s32_t bad = {0}; bad.is_err = true; bad.val.err = 7; consumer_box_t box = { .item = {2, 3}, .extra = 37 }; consumer_choice_t choice = {0}; choice.tag = 1; choice.val.number = 37; consumer_choice_t pair_choice = {0}; pair_choice.tag = 2; pair_choice.val.pair = value; consumer_choice_t echoed = {0}; if (consumer_bounce(NULL, &bounced)) return -1; if (!consumer_bounce(&value, &bounced)) return -2; if (!consumer_outcome(&good, &out, &error)) return -3; if (consumer_outcome(&bad, &out, &error)) return -4; consumer_echo_choice(&pair_choice, &echoed); if (echoed.tag != 2) return -5; return consumer_inspect(&value) + consumer_total(&box) + consumer_choose(&choice) + consumer_choose(&pair_choice) + echoed.val.pair.left + echoed.val.pair.right + bounced.left + bounced.right + out.left + out.right + error; }\nint32_t exports_consumer_invalid_tag(void) { return __wasm_import_consumer_choose(3, 0, 0); }\n").unwrap();
    let component = peer.join("peer.wasm");
    let compile = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg(peer.join("peer.c"))
        .arg(generated.join("consumer.c"))
        .arg(generated.join("consumer_component_type.o"))
        .arg("-I")
        .arg(&generated)
        .arg("-o")
        .arg(&component)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let composed = trial.0.join("composed.wasm");
    let composition = Command::new(composer)
        .arg("plug")
        .arg(&component)
        .arg("--plug")
        .arg(&guest)
        .arg("-o")
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        composition.status.success(),
        "{}",
        String::from_utf8_lossy(&composition.stderr)
    );
    let run = Command::new(&tools.runtime)
        .args(["run", "--invoke", "run()"])
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8(run.stdout).unwrap().trim(), "111");
    let invalid = Command::new(&tools.runtime)
        .args(["run", "--invoke", "invalid-tag()"])
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        !invalid.status.success(),
        "invalid WIT tag was accepted: stdout={} stderr={}",
        String::from_utf8_lossy(&invalid.stdout),
        String::from_utf8_lossy(&invalid.stderr)
    );
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("invalid variant discriminant"));
}

#[test]
fn unsupported_nested_wit_shape_points_to_source() {
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:nested/app@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/api.wit"),
        "package demo:nested@0.1.0; world app { export consume: func(values: list<option<s32>>) -> s32; }",
    )
    .unwrap();
    trial.source("pub fn consume(values: i32) -> i32 { return values; }");
    let check = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!check.status.success());
    let message = String::from_utf8_lossy(&check.stderr);
    assert!(message.contains("api.wit:1:"), "{message}");
    assert!(message.contains("WIT lists currently require"), "{message}");

    std::fs::write(trial.0.join("wit/api.wit"), "package demo:nested@0.1.0; interface shapes { resource file; record inner { file: file } record outer { inner: inner } consume: func(value: outer); } world app { import shapes; }").unwrap();
    let nested_owner = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!nested_owner.status.success());
    let message = String::from_utf8_lossy(&nested_owner.stderr);
    assert!(message.contains("api.wit:1:"), "{message}");
    assert!(message.contains("nested WIT resource records"), "{message}");

    std::fs::write(trial.0.join("wit/api.wit"), "package demo:nested@0.1.0; interface shapes { resource file; record holder { file: borrow<file> } consume: func(value: holder); } world app { import shapes; }").unwrap();
    let borrowed_field = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!borrowed_field.status.success());
    let message = String::from_utf8_lossy(&borrowed_field.stderr);
    assert!(message.contains("api.wit:1:"), "{message}");
    assert!(
        message.contains("borrowed WIT resource fields"),
        "{message}"
    );

    std::fs::write(trial.0.join("wit/api.wit"), "package demo:nested@0.1.0; world app { export consume: async func(value: result<s32, s32>) -> result<s32, s32>; }").unwrap();
    let async_parameter = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!async_parameter.status.success());
    let message = String::from_utf8_lossy(&async_parameter.stderr);
    assert!(message.contains("api.wit:1:"), "{message}");
    assert!(
        message.contains("freestanding scalar signature"),
        "{message}"
    );
}

#[test]
fn record_export_signature_mismatch_points_to_wit_contract() {
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:shapes/app@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(trial.0.join("wit/api.wit"), "package demo:shapes@0.1.0; interface math { record pair { x: s32, y: s32 } add: func(value: pair) -> pair; } world app { export math; }").unwrap();
    trial.source("pub fn math_add(value: i32) -> i32 { return value; }");
    let check = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!check.status.success());
    let message = String::from_utf8_lossy(&check.stderr);
    assert!(message.contains("MathPair"), "{message}");
    assert!(message.contains("WIT contract declared here"), "{message}");
}

fn aggregate_round_trip(zeo_imports: bool, kind: &str) {
    let Some(composer) = crate::common::wasi::composer() else {
        return;
    };
    let Some(tools) = installed_tools() else {
        return;
    };
    let (declaration, signature, import_source, export_source, provider_body, consumer_body) =
        match kind {
            "option" => (
                "",
                "option<s32>",
                "use wit; pub fn run(value: i32) -> i32 { match wit.ops_bounce(Option.None) { Option.None => {} _ => { return -1; } } match wit.ops_bounce(Option.Some(value)) { Option.Some(n) => { return n; } _ => { return -2; } } }",
                "use wit; pub fn ops_bounce(value: Option<i32>) -> Option<i32> { match value { Option.None => { return Option.None; } Option.Some(n) => { return Option.Some(n + 1); } } }",
                "#include \"provider.h\"\nbool exports_demo_sum_ops_bounce(int32_t *value, int32_t *ret) { if (!value) return false; *ret = *value + 1; return true; }",
                "#include \"consumer.h\"\nint32_t exports_consumer_run(int32_t value) { int32_t out = 0; if (demo_sum_ops_bounce(NULL, &out)) return -1; if (!demo_sum_ops_bounce(&value, &out)) return -2; return out; }",
            ),
            "result" => (
                "",
                "result<s32, s32>",
                "use wit; pub fn run(value: i32) -> i32 { match wit.ops_bounce(Result.Err(7)) { Result.Err(n) => { if n != 8 { return -1; } } _ => { return -2; } } match wit.ops_bounce(Result.Ok(value)) { Result.Ok(n) => { return n; } _ => { return -3; } } }",
                "use wit; pub fn ops_bounce(value: Result<i32, i32>) -> Result<i32, i32> { match value { Result.Ok(n) => { return Result.Ok(n + 1); } Result.Err(n) => { return Result.Err(n + 1); } } }",
                "#include \"provider.h\"\nbool exports_demo_sum_ops_bounce(exports_demo_sum_ops_result_s32_s32_t *value, int32_t *ret, int32_t *err) { if (value->is_err) { *err = value->val.err + 1; return false; } *ret = value->val.ok + 1; return true; }",
                "#include \"consumer.h\"\nint32_t exports_consumer_run(int32_t value) { demo_sum_ops_result_s32_s32_t in = {0}; int32_t ok = 0, err = 0; in.is_err = true; in.val.err = 7; if (demo_sum_ops_bounce(&in, &ok, &err) || err != 8) return -1; in.is_err = false; in.val.ok = value; if (!demo_sum_ops_bounce(&in, &ok, &err)) return -2; return ok; }",
            ),
            "variant" => (
                "variant pick { no, number(s32), flag(bool) }",
                "pick",
                "use wit; pub fn run(value: i32) -> i32 { match wit.ops_bounce(wit.OpsPick.No) { wit.OpsPick.No => {} _ => { return -1; } } match wit.ops_bounce(wit.OpsPick.Flag(true)) { wit.OpsPick.Flag(b) => { if !b { return -2; } } _ => { return -3; } } match wit.ops_bounce(wit.OpsPick.Number(value)) { wit.OpsPick.Number(n) => { return n; } _ => { return -4; } } }",
                "use wit; pub fn ops_bounce(value: wit.OpsPick) -> wit.OpsPick { match value { wit.OpsPick.No => { return wit.OpsPick.No; } wit.OpsPick.Flag(b) => { return wit.OpsPick.Flag(b); } wit.OpsPick.Number(n) => { return wit.OpsPick.Number(n + 1); } } }",
                "#include \"provider.h\"\nvoid exports_demo_sum_ops_bounce(exports_demo_sum_ops_pick_t *value, exports_demo_sum_ops_pick_t *ret) { *ret = *value; if (ret->tag == 1) ret->val.number += 1; }",
                "#include \"consumer.h\"\nint32_t exports_consumer_run(int32_t value) { demo_sum_ops_pick_t in = {0}, out = {0}; demo_sum_ops_bounce(&in, &out); if (out.tag != 0) return -1; in.tag = 2; in.val.flag = true; demo_sum_ops_bounce(&in, &out); if (out.tag != 2 || !out.val.flag) return -2; in.tag = 1; in.val.number = value; demo_sum_ops_bounce(&in, &out); return out.tag == 1 ? out.val.number : -3; }",
            ),
            _ => unreachable!(),
        };
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:sum/app@0.1.0"),
    )
    .unwrap();
    let interface = format!(
        "interface ops {{ {declaration} bounce: func(value: {signature}) -> {signature}; }}"
    );
    let package = format!("package demo:sum@0.1.0; {interface}");
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/api.wit"),
        format!(
            "{package} world app {{ {} }}",
            if zeo_imports {
                "import ops; export run: func(value: s32) -> s32;"
            } else {
                "export ops;"
            }
        ),
    )
    .unwrap();
    trial.source(if zeo_imports {
        import_source
    } else {
        export_source
    });
    let guest = trial.build("iteration");
    let peer_name = if zeo_imports { "provider" } else { "consumer" };
    let peer = trial.0.join("peer");
    let wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(
        wit.join("peer.wit"),
        format!(
            "{package} world {peer_name} {{ {} }}",
            if zeo_imports {
                "export ops;"
            } else {
                "import ops; export run: func(value: s32) -> s32;"
            }
        ),
    )
    .unwrap();
    let generation = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&wit)
        .arg("--world")
        .arg(format!("demo:sum/{peer_name}@0.1.0"))
        .arg("--out-dir")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        generation.status.success(),
        "{}",
        String::from_utf8_lossy(&generation.stderr)
    );
    let implementation = peer.join("impl.c");
    std::fs::write(
        &implementation,
        if zeo_imports {
            provider_body
        } else {
            consumer_body
        },
    )
    .unwrap();
    let peer_component = peer.join("peer.wasm");
    let compile = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg(&implementation)
        .arg(generated.join(format!("{peer_name}.c")))
        .arg(generated.join(format!("{peer_name}_component_type.o")))
        .arg("-I")
        .arg(&generated)
        .arg("-o")
        .arg(&peer_component)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let composed = trial.0.join("composed.wasm");
    let (root, plug) = if zeo_imports {
        (&guest, &peer_component)
    } else {
        (&peer_component, &guest)
    };
    let composition = Command::new(composer)
        .arg("plug")
        .arg(root)
        .arg("--plug")
        .arg(plug)
        .arg("-o")
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        composition.status.success(),
        "{}",
        String::from_utf8_lossy(&composition.stderr)
    );
    let run = Command::new(&tools.runtime)
        .args(["run", "--invoke", "run(41)"])
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8(run.stdout).unwrap().trim(), "42");
}

#[test]
fn zeo_imports_options_results_and_variants_from_c() {
    for kind in ["option", "result", "variant"] {
        aggregate_round_trip(true, kind);
    }
}

#[test]
fn zeo_exports_options_results_and_variants_to_c() {
    for kind in ["option", "result", "variant"] {
        aggregate_round_trip(false, kind);
    }
}
