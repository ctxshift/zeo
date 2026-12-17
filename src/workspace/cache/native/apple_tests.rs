use super::{Event, build_with_events, c};
use crate::cache::{Cache, ExplainMode};
use crate::config::{ArtifactKind, Profile};

#[test]
fn apple_image_hit_rechecks_generated_lookup_topology_before_publication() {
    const TEST_ROOT: &str = "ZEO_TEST_APPLE_FINAL_LOOKUP";
    const INCLUDE: &str = "include (framework directory)";
    let Some(root) = std::env::var_os(TEST_ROOT) else {
        let root =
            std::env::temp_dir().join(format!("zeo-apple-final-lookup-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let root = crate::Scratch(root);
        std::fs::create_dir(root.0.join("include")).unwrap();
        std::fs::create_dir(root.0.join(INCLUDE)).unwrap();
        // Cargo supplies a DYLD search override to test binaries, which
        // deliberately prevents persistent Apple toolchain probing.
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .env_clear()
            .env(TEST_ROOT, &root.0)
            .env("CC", "/usr/bin/clang")
            .env("PATH", "/usr/bin:/bin")
            .env("CPATH", root.0.join(INCLUDE))
            .args([
                "--exact",
                "workspace::cache::native::apple_tests::apple_image_hit_rechecks_generated_lookup_topology_before_publication",
            ]);
        if let Some(developer) = std::env::var_os("DEVELOPER_DIR") {
            command.env("DEVELOPER_DIR", developer);
        }
        let output = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}"
        );
        return;
    };
    let root = std::path::PathBuf::from(root);
    let cache = Cache::open(&root.join("cache"), ExplainMode::Off).unwrap();
    let output = root.join("program");
    let profile = Profile::named("iteration").unwrap();
    let unit = c::Unit {
        threads: false,
        identity: "main.zeo".into(),
        specialization: false,
        code: "#if __has_include(\"zeo_final_lookup.h\")\n\
               int main(void) { return 43; }\n#else\n\
               int main(void) { return 42; }\n#endif\n"
            .into(),
        cached_digest: None,
        floating: false,
        net: false,
        dl: false,
    };
    let build = |event: &mut dyn FnMut(Event)| {
        build_with_events(
            &cache,
            std::slice::from_ref(&unit),
            &output,
            &profile,
            ArtifactKind::Executable,
            &[],
            &mut |value| event(value),
        )
    };
    let run = || std::process::Command::new(&output).status().unwrap().code();
    build(&mut |_| {}).unwrap();
    assert_eq!(run(), Some(42));
    let closure = std::fs::read_dir(cache.root.join("object-closures"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let closure: serde_json::Value =
        serde_json::from_slice(&std::fs::read(closure.path()).unwrap()).unwrap();
    assert!(closure["compile_proof"]["Apple"].is_object(), "{closure}");

    let before = std::fs::read(&output).unwrap();
    let mut events = Vec::new();
    let error = build(&mut |event| {
        events.push(event);
        if event == Event::BeforeFinalValidation {
            std::fs::write(root.join(INCLUDE).join("zeo_final_lookup.h"), "").unwrap();
        }
    })
    .unwrap_err();
    assert!(error.contains("C compiler dependencies changed"), "{error}");
    assert!(events.contains(&Event::ObjectHit), "{events:?}");
    assert!(!events.contains(&Event::OutputPublished), "{events:?}");
    assert_eq!(std::fs::read(&output).unwrap(), before);
    assert_eq!(run(), Some(42));

    build(&mut |_| {}).unwrap();
    assert_eq!(run(), Some(43));
}
