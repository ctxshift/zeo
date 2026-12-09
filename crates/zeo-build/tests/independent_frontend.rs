//! An independent, single-expression frontend. Its sole expression is
//! `checksum "literal"`; it has no Zeo parser, semantic model or manifest.
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use wasm_encoder::{
    CodeSection, ConstExpr, CustomSection, DataSection, DataSymbolDefinition, Encode, EntityType,
    Function, FunctionSection, ImportSection, Instruction, MemoryType, Module, SymbolTable,
    TypeSection, ValType,
};
use zeo_build::{Compiler, NativeSource, Optimization, WasmBuild, WasmOptimizer, build_wasm};

fn frontend(source: &str) -> Vec<u8> {
    let literal = source
        .strip_prefix("checksum \"")
        .unwrap()
        .strip_suffix('"')
        .unwrap();
    let size = u32::try_from(literal.len()).unwrap();
    let mut types = TypeSection::new();
    types.ty().function([ValType::I32; 2], [ValType::I32]);
    types.ty().function([], [ValType::I32]);
    let mut imports = ImportSection::new();
    imports.import("env", "checksum", EntityType::Function(0));
    imports.import(
        "env",
        "__linear_memory",
        MemoryType {
            minimum: 1,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        },
    );
    let mut functions = FunctionSection::new();
    functions.function(1);
    let mut body = Function::new([]);
    // wasm-ld patches the padded five-byte LEB operands at these offsets.
    const PLACEHOLDER: [u8; 5] = [0x80, 0x80, 0x80, 0x80, 0];
    body.raw([0x41]); // i32.const &literal
    let address = body.byte_len();
    body.raw(PLACEHOLDER);
    body.instruction(&Instruction::I32Const(i32::try_from(size).unwrap()));
    body.raw([0x10]); // call checksum
    let callee = body.byte_len();
    body.raw(PLACEHOLDER).instruction(&Instruction::End);
    let mut code = CodeSection::new();
    code.function(&body);
    let mut data = DataSection::new();
    data.active(0, &ConstExpr::i32_const(0), literal.bytes());

    let mut symbols = SymbolTable::new();
    symbols.function(SymbolTable::WASM_SYM_UNDEFINED, 0, None);
    symbols.function(SymbolTable::WASM_SYM_EXPORTED, 1, Some("result"));
    symbols.data(
        SymbolTable::WASM_SYM_BINDING_LOCAL,
        "literal",
        Some(DataSymbolDefinition {
            index: 0,
            offset: 0,
            size,
        }),
    );
    let mut linking = vec![2]; // linking metadata version
    symbols.encode(&mut linking);
    let mut segments = vec![1]; // one segment, alignment 1, no flags
    ".rodata.literal".encode(&mut segments);
    segments.extend([0, 0]);
    linking.push(5); // WASM_SEGMENT_INFO
    segments.encode(&mut linking);

    // Code is section ordinal 3. Skip function count and body length prefix.
    let prefix = 1 + code.byte_len() - body.byte_len();
    let mut reloc = vec![3, 2, 4]; // two entries; first R_WASM_MEMORY_ADDR_SLEB
    (prefix + address).encode(&mut reloc);
    reloc.extend([2, 0]); // data symbol index, addend
    reloc.push(0); // R_WASM_FUNCTION_INDEX_LEB
    (prefix + callee).encode(&mut reloc);
    reloc.push(0); // imported function symbol index
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&code)
        .section(&data);
    module.section(&CustomSection {
        name: "linking".into(),
        data: linking.into(),
    });
    module.section(&CustomSection {
        name: "reloc.CODE".into(),
        data: reloc.into(),
    });
    module.finish()
}

fn result(output: &Path) -> i32 {
    let engine = wasmi::Engine::default();
    let bytes = fs::read(output).unwrap();
    let module = wasmi::Module::new(&engine, &bytes[..]).unwrap();
    assert_eq!(module.imports().count(), 0);
    let mut store = wasmi::Store::new(&engine, ());
    let instance = wasmi::Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    instance
        .get_typed_func::<(), i32>(&store, "result")
        .unwrap()
        .call(&mut store, ())
        .unwrap()
}

#[test]
#[ignore = "set WASM_CLANG to a WASI SDK clang with sibling wasm-ld"]
fn link_independent_frontend_and_cache_foreign_inputs() {
    let clang = PathBuf::from(std::env::var_os("WASM_CLANG").expect("set WASM_CLANG"));
    let bin = clang.parent().unwrap();
    let linker = bin.join(format!("wasm-ld{}", std::env::consts::EXE_SUFFIX));
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("wasm sdk test-{}-{nonce}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let alias = root.join("toolchain");
    // Detach the SDK path without mutating an executable that the host can
    // still have mapped after Clang exits.
    let attach = || {
        let sdk = bin.parent().unwrap();
        #[cfg(windows)]
        {
            let output = std::process::Command::new("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(&alias)
                .arg(zeo_build::lexical_key(sdk).unwrap())
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(sdk, &alias).unwrap();
    };
    let detach = || {
        #[cfg(windows)]
        fs::remove_dir(&alias).unwrap();
        #[cfg(unix)]
        fs::remove_file(&alias).unwrap();
    };
    attach();
    let executable = alias.join("bin").join(clang.file_name().unwrap());
    let compiler = Compiler {
        sha256: zeo_build::fingerprint::file(&executable).unwrap(),
        path: executable.clone(),
        version: String::from("fixture"),
        archive_sha256: None,
    };
    let path = root.join("sum.cpp");
    let header = root.join("seed.h");
    fs::write(
        &path,
        r#"#include "seed.h"
extern "C" int checksum(const unsigned char *p, int len) {
    int sum = SEED;
    while (len--) sum += *p++;
    return sum;
}
"#,
    )
    .unwrap();
    fs::write(&header, "#define SEED 1\n").unwrap();
    let source = NativeSource {
        path,
        path_set_hash: String::from("sum.cpp;seed.h"),
    };
    let cache_dir = root.join("cache");
    let output = root.join("app.wasm");
    let options = WasmBuild {
        compiler: &compiler,
        linker: &linker,
        cache_dir: &cache_dir,
        optimization: Optimization::Size,
        debug_info: false,
        optimizer: None,
    };
    let build = |program| {
        build_wasm(
            &options,
            &frontend(program),
            std::slice::from_ref(&source),
            &output,
            |_| {},
        )
    };
    build("checksum \"ab\"").unwrap();
    assert_eq!(result(&output), 196);
    detach();
    build("checksum \"abc\"").unwrap();
    assert_eq!(result(&output), 295);
    fs::write(&header, "#define SEED 10\n").unwrap();
    assert!(build("checksum \"abc\"").is_err());
    assert_eq!(result(&output), 295);
    attach();
    build("checksum \"abc\"").unwrap();
    assert_eq!(result(&output), 304);
    detach();
    if let Some(path) = std::env::var_os("WASM_OPT") {
        let options = WasmBuild {
            optimizer: Some(WasmOptimizer {
                executable: Path::new(&path),
                optimization: Optimization::Speed,
            }),
            ..options
        };
        build_wasm(
            &options,
            &frontend("checksum \"abc\""),
            std::slice::from_ref(&source),
            &output,
            |_| {},
        )
        .unwrap();
        assert_eq!(result(&output), 304);
        let missing_tool = root.join("missing-optimizer");
        let failing = WasmBuild {
            optimizer: Some(WasmOptimizer {
                executable: &missing_tool,
                optimization: Optimization::Size,
            }),
            ..options
        };
        let previous_output = fs::read(&output).unwrap();
        assert!(
            build_wasm(
                &failing,
                &frontend("checksum \"z\""),
                &[source],
                &output,
                |_| {}
            )
            .is_err()
        );
        assert_eq!(fs::read(output).unwrap(), previous_output);
    }
    fs::remove_dir_all(root).unwrap();
}
