use crate::common::wasi::{Trial, installed_tools};
use std::process::Command;

#[test]
fn wit_empty_byte_sequences_have_non_null_borrowed_views() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:empty/app@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/api.wit"),
        "package demo:empty@0.1.0;
         world app {
             export check-text: func(value: string) -> bool;
             export check-bytes: func(value: list<u8>) -> bool;
         }",
    )
    .unwrap();
    trial.source(
        r"
use intrinsic;
pub fn check_text(value: Text) -> bool {
    return check_bytes(intrinsic.text.bytes(value));
}
pub fn check_bytes(value: Slice) -> bool {
    unsafe {
        return intrinsic.mem.len(value) == 0 && !intrinsic.mem.raw_is_null(intrinsic.mem.raw_slice(value));
    }
}
",
    );
    let guest = trial.build("iteration");
    for call in [r#"check-text("")"#, "check-bytes([])"] {
        let run = Command::new(&tools.runtime)
            .args(["run", "--invoke", call])
            .arg(&guest)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{call}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            String::from_utf8(run.stdout).unwrap().trim(),
            "true",
            "{call}"
        );
    }
}

#[test]
fn zeo_forwards_strings_and_byte_lists_between_independent_c_components() {
    let Some(composer) = crate::common::wasi::composer() else {
        return;
    };
    let Some(tools) = installed_tools() else {
        return;
    };
    for kind in ["string", "list<u8>"] {
        let trial = Trial::new();
        let manifest = trial.0.join("package.toml");
        let text = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(
            &manifest,
            text.replace("wasi:cli/command@0.3.0", "demo:relay/app@0.1.0"),
        )
        .unwrap();
        let interface = format!("bounce: func(value: {kind}) -> {kind};");
        let package = format!(
            "package demo:relay@0.1.0; interface echo {{ {interface} }} interface ops {{ {interface} }}"
        );
        std::fs::create_dir_all(trial.0.join("wit")).unwrap();
        std::fs::write(
            trial.0.join("wit/api.wit"),
            format!("{package} world app {{ import echo; export ops; }}"),
        )
        .unwrap();
        trial.source(if kind == "string" {
            "use wit; pub fn ops_bounce(value: Text) -> OwnedString<'static> { return wit.echo_bounce(value); }"
        } else {
            "use wit; pub fn ops_bounce<'a>(value: Slice<'a>) -> Buffer<'static> { return wit.echo_bounce(value); }"
        });
        let guest = trial.build("iteration");
        let mut peers = Vec::new();
        for peer_name in ["provider", "consumer"] {
            let peer = trial.0.join(peer_name);
            let wit = peer.join("wit");
            let generated = peer.join("generated");
            std::fs::create_dir_all(&wit).unwrap();
            std::fs::create_dir_all(&generated).unwrap();
            let world = if peer_name == "provider" {
                "export echo;"
            } else if kind == "string" {
                "import ops; export run: func() -> s32; export run-bad-return: func() -> s32; export run-bad-input: func() -> s32;"
            } else {
                "import ops; export run: func() -> s32;"
            };
            std::fs::write(
                wit.join("api.wit"),
                format!("{package} world {peer_name} {{ {world} }}"),
            )
            .unwrap();
            let generation = Command::new(&tools.bindgen)
                .arg("c")
                .arg(&wit)
                .arg("--world")
                .arg(format!("demo:relay/{peer_name}@0.1.0"))
                .arg("--out-dir")
                .arg(&generated)
                .output()
                .unwrap();
            assert!(
                generation.status.success(),
                "{}",
                String::from_utf8_lossy(&generation.stderr)
            );
            let body = match (peer_name, kind) {
                ("provider", "string") => {
                    "#include \"provider.h\"\n#include <string.h>\nvoid exports_demo_relay_echo_bounce(provider_string_t *value, provider_string_t *ret) { if (value->len == 3 && memcmp(value->ptr, \"bad\", 3) == 0) { provider_string_dup_n(ret, \"\\xff\", 1); return; } provider_string_dup_n(ret, (const char*)value->ptr, value->len); }"
                }
                ("provider", _) => {
                    "#include \"provider.h\"\n#include <stdlib.h>\n#include <string.h>\nvoid exports_demo_relay_echo_bounce(provider_list_u8_t *value, provider_list_u8_t *ret) { ret->len=value->len; ret->ptr=value->len ? malloc(value->len) : NULL; if(value->len) memcpy(ret->ptr,value->ptr,value->len); }"
                }
                ("consumer", "string") => {
                    "#include \"consumer.h\"\n#include <string.h>\nint32_t exports_consumer_run(void) { consumer_string_t in={0}, out={0}; consumer_string_set(&in, \"\"); demo_relay_ops_bounce(&in,&out); if(out.len) return -1; consumer_string_set(&in, \"A\\xc3\\xa9\"); demo_relay_ops_bounce(&in,&out); int ok=out.len==3 && memcmp(out.ptr,\"A\\xc3\\xa9\",3)==0; consumer_string_free(&out); return ok ? 42 : -2; }\nint32_t exports_consumer_run_bad_return(void) { consumer_string_t in={0}, out={0}; consumer_string_set(&in, \"bad\"); demo_relay_ops_bounce(&in,&out); return 0; }\nint32_t exports_consumer_run_bad_input(void) { consumer_string_t in={(uint8_t*)\"\\xff\",1}, out={0}; demo_relay_ops_bounce(&in,&out); return 0; }"
                }
                ("consumer", _) => {
                    "#include \"consumer.h\"\n#include <string.h>\nint32_t exports_consumer_run(void) { consumer_list_u8_t in={0}, out={0}; demo_relay_ops_bounce(&in,&out); if(out.len) return -1; uint8_t bytes[3]={0,127,255}; in.ptr=bytes; in.len=3; demo_relay_ops_bounce(&in,&out); int ok=out.len==3 && memcmp(out.ptr,bytes,3)==0; consumer_list_u8_free(&out); return ok ? 42 : -2; }"
                }
                _ => unreachable!(),
            };
            let implementation = peer.join("impl.c");
            std::fs::write(&implementation, body).unwrap();
            let component = peer.join("peer.wasm");
            let compile = Command::new(&tools.sdk)
                .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
                .arg(&implementation)
                .arg(generated.join(format!("{peer_name}.c")))
                .arg(generated.join(format!("{peer_name}_component_type.o")))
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
            peers.push(component);
        }
        let with_provider = trial.0.join("with-provider.wasm");
        let plug = Command::new(&composer)
            .arg("plug")
            .arg(&guest)
            .arg("--plug")
            .arg(&peers[0])
            .arg("-o")
            .arg(&with_provider)
            .output()
            .unwrap();
        assert!(
            plug.status.success(),
            "{}",
            String::from_utf8_lossy(&plug.stderr)
        );
        let composed = trial.0.join("composed.wasm");
        let plug = Command::new(&composer)
            .arg("plug")
            .arg(&peers[1])
            .arg("--plug")
            .arg(&with_provider)
            .arg("-o")
            .arg(&composed)
            .output()
            .unwrap();
        assert!(
            plug.status.success(),
            "{}",
            String::from_utf8_lossy(&plug.stderr)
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
        assert_eq!(String::from_utf8(run.stdout).unwrap().trim(), "42");
        if kind == "string" {
            for name in ["run-bad-return()", "run-bad-input()"] {
                let run = Command::new(&tools.runtime)
                    .args(["run", "--invoke", name])
                    .arg(&composed)
                    .output()
                    .unwrap();
                assert!(
                    !run.status.success(),
                    "{name} unexpectedly accepted malformed UTF-8"
                );
            }
        }
    }
}

#[test]
fn zeo_forwards_typed_lists_between_independent_c_components() {
    let Some(composer) = crate::common::wasi::composer() else {
        return;
    };
    let Some(tools) = installed_tools() else {
        return;
    };
    for record in [false, true] {
        let trial = Trial::new();
        let manifest = trial.0.join("package.toml");
        let text = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(
            &manifest,
            text.replace("wasi:cli/command@0.3.0", "demo:arrays/app@0.1.0"),
        )
        .unwrap();
        let declaration = if record {
            "record point { x: s32, y: s32 } record pair { point: point }"
        } else {
            ""
        };
        let element = if record { "pair" } else { "s32" };
        let package = format!(
            "package demo:arrays@0.1.0; interface shapes {{ {declaration} bounce: func(value: list<{element}>) -> list<{element}>; }}"
        );
        std::fs::create_dir_all(trial.0.join("wit")).unwrap();
        std::fs::write(
            trial.0.join("wit/api.wit"),
            format!("{package} world app {{ import shapes; export shapes; }}"),
        )
        .unwrap();
        trial.source(if record {
            "use wit; pub fn shapes_bounce(value: VectorStorage<wit.ShapesPair>) -> VectorStorage<wit.ShapesPair> { return wit.shapes_bounce(move value); }"
        } else {
            "use wit; pub fn shapes_bounce(value: VectorStorage<i32>) -> VectorStorage<i32> { return wit.shapes_bounce(move value); }"
        });
        let guest = trial.build("iteration");
        let mut peers = Vec::new();
        for peer_name in ["provider", "consumer"] {
            let peer = trial.0.join(peer_name);
            let wit = peer.join("wit");
            let generated = peer.join("generated");
            std::fs::create_dir_all(&wit).unwrap();
            std::fs::create_dir_all(&generated).unwrap();
            let world = if peer_name == "provider" {
                "export shapes;"
            } else {
                "import shapes; export check: func() -> s32;"
            };
            std::fs::write(
                wit.join("api.wit"),
                format!("{package} world {peer_name} {{ {world} }}"),
            )
            .unwrap();
            let generation = Command::new(&tools.bindgen)
                .arg("c")
                .arg(&wit)
                .arg("--world")
                .arg(format!("demo:arrays/{peer_name}@0.1.0"))
                .arg("--out-dir")
                .arg(&generated)
                .output()
                .unwrap();
            assert!(
                generation.status.success(),
                "{}",
                String::from_utf8_lossy(&generation.stderr)
            );
            let body = match (peer_name, record) {
                ("provider", false) => {
                    "#include \"provider.h\"\n#include <stdlib.h>\nvoid exports_demo_arrays_shapes_bounce(provider_list_s32_t *value, provider_list_s32_t *ret) { ret->len=value->len; ret->ptr=value->len?malloc(value->len*sizeof(*ret->ptr)):NULL; for(size_t i=0;i<value->len;i++) ret->ptr[i]=value->ptr[i]+1; }"
                }
                ("provider", true) => {
                    "#include \"provider.h\"\n#include <stdlib.h>\nvoid exports_demo_arrays_shapes_bounce(exports_demo_arrays_shapes_list_pair_t *value, exports_demo_arrays_shapes_list_pair_t *ret) { ret->len=value->len; ret->ptr=value->len?malloc(value->len*sizeof(*ret->ptr)):NULL; for(size_t i=0;i<value->len;i++){ret->ptr[i]=value->ptr[i];ret->ptr[i].point.x++;ret->ptr[i].point.y++;} }"
                }
                ("consumer", false) => {
                    "#include \"consumer.h\"\nint32_t exports_consumer_check(void) { consumer_list_s32_t in={0}, out={0}; demo_arrays_shapes_bounce(&in,&out); if(out.len) return -1; int32_t data[2]={20,21}; in.ptr=data; in.len=2; demo_arrays_shapes_bounce(&in,&out); int ok=out.len==2 && out.ptr[0]==21 && out.ptr[1]==22; consumer_list_s32_free(&out); return ok?42:-2; }"
                }
                ("consumer", true) => {
                    "#include \"consumer.h\"\nint32_t exports_consumer_check(void) { demo_arrays_shapes_list_pair_t in={0}, out={0}; demo_arrays_shapes_bounce(&in,&out); if(out.len) return -1; demo_arrays_shapes_pair_t pair[1]={{{20,21}}}; in.ptr=pair; in.len=1; demo_arrays_shapes_bounce(&in,&out); int ok=out.len==1 && out.ptr[0].point.x==21 && out.ptr[0].point.y==22; demo_arrays_shapes_list_pair_free(&out); return ok?42:-2; }"
                }
                _ => unreachable!(),
            };
            let implementation = peer.join("impl.c");
            std::fs::write(&implementation, body).unwrap();
            let component = peer.join("peer.wasm");
            let compile = Command::new(&tools.sdk)
                .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
                .arg(&implementation)
                .arg(generated.join(format!("{peer_name}.c")))
                .arg(generated.join(format!("{peer_name}_component_type.o")))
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
            peers.push(component);
        }
        let with_provider = trial.0.join("with-provider.wasm");
        let plug = Command::new(&composer)
            .arg("plug")
            .arg(&guest)
            .arg("--plug")
            .arg(&peers[0])
            .arg("-o")
            .arg(&with_provider)
            .output()
            .unwrap();
        assert!(
            plug.status.success(),
            "{}",
            String::from_utf8_lossy(&plug.stderr)
        );
        let composed = trial.0.join("composed.wasm");
        let plug = Command::new(&composer)
            .arg("plug")
            .arg(&peers[1])
            .arg("--plug")
            .arg(&with_provider)
            .arg("-o")
            .arg(&composed)
            .output()
            .unwrap();
        assert!(
            plug.status.success(),
            "{}",
            String::from_utf8_lossy(&plug.stderr)
        );
        let run = Command::new(&tools.runtime)
            .args(["run", "--invoke", "check()"])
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
}

#[test]
fn zeo_and_c_components_interoperate_wit_scalar_maps() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:maps/app@0.3.1"),
    )
    .unwrap();
    let package = "package demo:maps@0.3.1; interface values { bounce: func(value: map<u32,u32>) -> map<u32,u32>; }";
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(
        trial.0.join("wit/api.wit"),
        format!("{package} world app {{ import values; export values; }}"),
    )
    .unwrap();
    trial.source("use wit; pub fn values_bounce(value: VectorStorage<wit.WitMapU32U32Entry>) -> VectorStorage<wit.WitMapU32U32Entry> { return wit.values_bounce(move value); }");
    let guest = trial.build("iteration");
    let mut peers = Vec::new();
    for peer_name in ["provider", "consumer"] {
        let peer = trial.0.join(peer_name);
        let wit = peer.join("wit");
        let generated = peer.join("generated");
        std::fs::create_dir_all(&wit).unwrap();
        std::fs::create_dir_all(&generated).unwrap();
        let world = if peer_name == "provider" {
            "export values;"
        } else {
            "import values; export check: func() -> s32;"
        };
        std::fs::write(
            wit.join("api.wit"),
            format!("{package} world {peer_name} {{ {world} }}"),
        )
        .unwrap();
        let generation = Command::new(&tools.bindgen)
            .arg("c")
            .arg(&wit)
            .arg("--world")
            .arg(format!("demo:maps/{peer_name}@0.3.1"))
            .arg("--out-dir")
            .arg(&generated)
            .output()
            .unwrap();
        assert!(
            generation.status.success(),
            "{}",
            String::from_utf8_lossy(&generation.stderr)
        );
        let body = if peer_name == "provider" {
            "#include \"provider.h\"\n#include <stdlib.h>\nvoid exports_demo_maps_values_bounce(provider_map_u32_u32_t *value, provider_map_u32_u32_t *ret) { ret->len=value->len; ret->ptr=value->len?malloc(value->len*sizeof(*ret->ptr)):NULL; for(size_t i=0;i<value->len;i++){ ret->ptr[i]=value->ptr[i]; ret->ptr[i].value++; } }"
        } else {
            "#include \"consumer.h\"\nint32_t exports_consumer_check(void) { consumer_map_u32_u32_t in={0}, out={0}; demo_maps_values_bounce(&in,&out); if(out.len) return -1; consumer_map_u32_u32_entry_t entries[2]={{3,20},{7,21}}; in.ptr=entries; in.len=2; demo_maps_values_bounce(&in,&out); int ok=out.len==2 && out.ptr[0].key==3 && out.ptr[0].value==21 && out.ptr[1].key==7 && out.ptr[1].value==22; consumer_map_u32_u32_free(&out); return ok?42:-2; }"
        };
        let implementation = peer.join("impl.c");
        std::fs::write(&implementation, body).unwrap();
        let component = peer.join("peer.wasm");
        let compile = Command::new(&tools.sdk)
            .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
            .arg(&implementation)
            .arg(generated.join(format!("{peer_name}.c")))
            .arg(generated.join(format!("{peer_name}_component_type.o")))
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
        peers.push(component);
    }
    for component in std::iter::once(&guest).chain(peers.iter()) {
        let validation = Command::new(&tools.validator)
            .arg("validate")
            .arg(component)
            .output()
            .unwrap();
        assert!(
            validation.status.success(),
            "{}",
            String::from_utf8_lossy(&validation.stderr)
        );
    }
    let Some(composer) = crate::common::wasi::composer() else {
        return;
    };
    let with_provider = trial.0.join("with-provider.wasm");
    let plug = Command::new(&composer)
        .arg("plug")
        .arg(&guest)
        .arg("--plug")
        .arg(&peers[0])
        .arg("-o")
        .arg(&with_provider)
        .output()
        .unwrap();
    assert!(
        plug.status.success(),
        "{}",
        String::from_utf8_lossy(&plug.stderr)
    );
    let composed = trial.0.join("composed.wasm");
    let plug = Command::new(&composer)
        .arg("plug")
        .arg(&peers[1])
        .arg("--plug")
        .arg(&with_provider)
        .arg("-o")
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        plug.status.success(),
        "{}",
        String::from_utf8_lossy(&plug.stderr)
    );
    let run = Command::new(&tools.runtime)
        .args(["run", "-W", "component-model-map=y", "--invoke", "check()"])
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
fn plain_named_wit_interfaces_keep_labels_and_external_ids() {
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
        text.replace("wasi:cli/command@0.3.0", "demo:labels/app@0.3.1"),
    )
    .unwrap();
    let package = "package demo:labels@0.3.1; interface store { get: func(key: u32) -> u32; }";
    let world = "world app { @external-id(\"//One\") import one: store; @external-id(\"//Two\") import two: store; @external-id(\"//Three\") export three: store; export run: func(value: u32) -> u32; }";
    std::fs::create_dir_all(trial.0.join("wit")).unwrap();
    std::fs::write(trial.0.join("wit/api.wit"), format!("{package} {world}")).unwrap();
    trial.source("use wit; pub fn three_get(value: u32) -> u32 { return value + 3; } pub fn run(value: u32) -> u32 { return wit.one_get(value) + wit.two_get(value); }");
    let guest = trial.build("iteration");
    let validation = Command::new(&tools.validator)
        .arg("validate")
        .arg(&guest)
        .output()
        .unwrap();
    assert!(
        validation.status.success(),
        "{}",
        String::from_utf8_lossy(&validation.stderr)
    );
    let printed = Command::new(&tools.validator)
        .arg("print")
        .arg(&guest)
        .output()
        .unwrap();
    assert!(
        printed.status.success(),
        "{}",
        String::from_utf8_lossy(&printed.stderr)
    );
    let wat = String::from_utf8(printed.stdout).unwrap();
    for marker in [
        "(import \"one\"",
        "(import \"two\"",
        "\"three\" (implements \"demo:labels/store@0.3.1\")",
        "(external-id \"//One\")",
        "(external-id \"//Two\")",
        "(external-id \"//Three\")",
    ] {
        assert!(wat.contains(marker), "missing {marker} in component output");
    }
    let peer = trial.0.join("peer");
    let peer_wit = peer.join("wit");
    let generated = peer.join("generated");
    std::fs::create_dir_all(&peer_wit).unwrap();
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(peer_wit.join("api.wit"), format!("{package} {world}")).unwrap();
    let generation = Command::new(&tools.bindgen)
        .arg("c")
        .arg(&peer_wit)
        .arg("--world")
        .arg("demo:labels/app@0.3.1")
        .arg("--out-dir")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        generation.status.success(),
        "{}",
        String::from_utf8_lossy(&generation.stderr)
    );
    let header = std::fs::read_to_string(generated.join("app.h")).unwrap();
    assert!(header.contains("one_get(uint32_t key)"));
    assert!(header.contains("two_get(uint32_t key)"));
    let implementation = peer.join("impl.c");
    std::fs::write(&implementation, "#include \"app.h\"\nuint32_t exports_app_run(uint32_t value) { return one_get(value) + two_get(value); }\nuint32_t three_get(uint32_t key) { return key + 3; }").unwrap();
    let component = peer.join("peer.wasm");
    let compile = Command::new(&tools.sdk)
        .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
        .arg(&implementation)
        .arg(generated.join("app.c"))
        .arg(generated.join("app_component_type.o"))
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
    let validation = Command::new(&tools.validator)
        .arg("validate")
        .arg(&component)
        .output()
        .unwrap();
    assert!(
        validation.status.success(),
        "{}",
        String::from_utf8_lossy(&validation.stderr)
    );
    let mut peers = Vec::new();
    for name in ["provider", "consumer"] {
        let peer = trial.0.join(name);
        let wit = peer.join("wit");
        let generated = peer.join("generated");
        std::fs::create_dir_all(&wit).unwrap();
        std::fs::create_dir_all(&generated).unwrap();
        let world = if name == "provider" {
            "world provider { @external-id(\"//One\") export one: store; @external-id(\"//Two\") export two: store; }"
        } else {
            "world consumer { @external-id(\"//Three\") import three: store; import run: func(value: u32) -> u32; export check: func() -> u32; }"
        };
        std::fs::write(wit.join("api.wit"), format!("{package} {world}")).unwrap();
        let binding = Command::new(&tools.bindgen)
            .arg("c")
            .arg(&wit)
            .arg("--world")
            .arg(format!("demo:labels/{name}@0.3.1"))
            .arg("--out-dir")
            .arg(&generated)
            .output()
            .unwrap();
        assert!(
            binding.status.success(),
            "{}",
            String::from_utf8_lossy(&binding.stderr)
        );
        let body = if name == "provider" {
            "#include \"provider.h\"\nuint32_t one_get(uint32_t key) { return key + 1; }\nuint32_t two_get(uint32_t key) { return key + 2; }"
        } else {
            "#include \"consumer.h\"\nuint32_t exports_consumer_check(void) { return three_get(39) == 42 && consumer_run(20) == 43 ? 42 : 0; }"
        };
        std::fs::write(peer.join("impl.c"), body).unwrap();
        let component = peer.join("peer.wasm");
        let compiled = Command::new(&tools.sdk)
            .args(["--target=wasm32-wasip3", "-mexec-model=reactor"])
            .arg("-I")
            .arg(&generated)
            .arg(peer.join("impl.c"))
            .arg(generated.join(format!("{name}.c")))
            .arg(generated.join(format!("{name}_component_type.o")))
            .arg("-o")
            .arg(&component)
            .output()
            .unwrap();
        assert!(
            compiled.status.success(),
            "{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        peers.push(component);
    }
    let with_provider = trial.0.join("with-provider.wasm");
    let plugged = Command::new(&composer)
        .arg("plug")
        .arg(&guest)
        .arg("--plug")
        .arg(&peers[0])
        .arg("-o")
        .arg(&with_provider)
        .output()
        .unwrap();
    assert!(
        plugged.status.success(),
        "{}",
        String::from_utf8_lossy(&plugged.stderr)
    );
    let composed = trial.0.join("composed.wasm");
    let plugged = Command::new(&composer)
        .arg("plug")
        .arg(&peers[1])
        .arg("--plug")
        .arg(&with_provider)
        .arg("-o")
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        plugged.status.success(),
        "{}",
        String::from_utf8_lossy(&plugged.stderr)
    );
    let run = Command::new(&tools.runtime)
        .args([
            "run",
            "-W",
            "component-model-implements=y",
            "--invoke",
            "check()",
        ])
        .arg(&composed)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");
}
