use super::*;
use crate::config::{ArtifactKind, Profile};

#[test]
fn compiles_batches_with_unicode_paths_and_reports_errors() {
    let root = std::env::temp_dir().join(format!("zeo batch Ω {}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let _cleanup = crate::Scratch(root.clone());
    let mut main = String::new();
    let mut calls = Vec::new();
    let mut inputs = Vec::new();
    for index in 0..100 {
        let source = root.join(format!("part {index}.c"));
        std::fs::write(&source, format!("int part{index}(void) {{ return 1; }}\n")).unwrap();
        main.push_str(&format!("int part{index}(void);\n"));
        calls.push(format!("part{index}()"));
        inputs.push((source.clone(), source.with_extension("obj")));
    }
    main.push_str(&format!(
        "int main(void) {{ return {} - 58; }}\n",
        calls.join(" + ")
    ));
    let source = root.join("main.c");
    std::fs::write(&source, main).unwrap();
    inputs.push((source.clone(), source.with_extension("obj")));
    for profile in ["debug", "iteration", "shipping"] {
        let toolchain = Toolchain::new(
            &Profile::named(profile).unwrap(),
            false,
            false,
            ArtifactKind::Executable,
        )
        .unwrap();
        toolchain.compile_many(&inputs).unwrap();
        let objects = inputs
            .iter()
            .map(|(_, object)| object.clone())
            .collect::<Vec<_>>();
        let executable = root.join(format!("program{}", std::env::consts::EXE_SUFFIX));
        toolchain
            .link(&objects, &executable, &root.join("program.pdb"))
            .unwrap();
        assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
    }
    std::fs::write(&inputs[0].0, "#error deliberate_batch_failure\n").unwrap();
    let toolchain = Toolchain::new(
        &Profile::named("iteration").unwrap(),
        false,
        false,
        ArtifactKind::Executable,
    )
    .unwrap();
    let error = toolchain.compile_many(&inputs[..2]).unwrap_err();
    assert!(error.contains("deliberate_batch_failure"), "{error}");
}

#[test]
fn links_argument_lists_larger_than_windows_process_limits() {
    let root = std::env::temp_dir().join(format!("zeo response {}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let _cleanup = crate::Scratch(root.clone());
    let inputs = root.join(format!("unicode Ω space {}", "x".repeat(65)));
    std::fs::create_dir(&inputs).unwrap();
    let source = root.join("main.c");
    let empty = root.join("empty.c");
    std::fs::write(&source, "int main(void) { return 42; }\n").unwrap();
    std::fs::write(&empty, "typedef int Empty;\n").unwrap();
    for profile in ["debug", "iteration", "shipping"] {
        let profile = Profile::named(profile).unwrap();
        let toolchain = Toolchain::new(&profile, false, false, ArtifactKind::Executable).unwrap();
        let main = root.join("main.obj");
        let blank = root.join("empty.obj");
        toolchain.compile(&source, &main).unwrap();
        toolchain.compile(&empty, &blank).unwrap();
        let mut objects = vec![main];
        for index in 0..300 {
            let path = inputs.join(format!("empty {index:04}.obj"));
            std::fs::copy(&blank, &path).unwrap();
            objects.push(path);
        }
        assert!(objects.iter().map(|p| p.as_os_str().len()).sum::<usize>() > 32767);
        let executable = root.join(format!("program{}", std::env::consts::EXE_SUFFIX));
        toolchain
            .link(&objects, &executable, &root.join("program.pdb"))
            .unwrap();
        assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
        for kind in [ArtifactKind::StaticLibrary, ArtifactKind::SharedLibrary] {
            let library = root.join(format!("large.{}", kind.extension()));
            let toolchain = Toolchain::new(&profile, false, false, kind).unwrap();
            toolchain
                .link(&objects, &library, &root.join("library.pdb"))
                .unwrap();
            assert!(library.metadata().unwrap().len() > 0);
        }
    }
}
