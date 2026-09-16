use super::*;
use crate::config::{ArtifactKind, Profile};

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
