use super::objects::{integrity_path, load_closure, verified_digest};
use super::publish::install_cached;
use super::*;
use crate::cache::Cache;
use crate::config::{ArtifactKind, Profile};
use crate::fingerprint;
use std::fs::OpenOptions;

#[test]
fn installs_cache_files_atomically_and_preserves_locked_destinations() {
    use std::os::windows::fs::OpenOptionsExt;

    let root = std::env::temp_dir().join(format!(
        "zeo cache install {} {:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir(&root).unwrap();
    let _cleanup = crate::Scratch(root.clone());
    let candidate = root.join("candidate.obj");
    let destination = root.join("cached.obj");
    let first = b"first object";
    let second = b"second object";
    let first_digest = fingerprint::bytes(first);
    let second_digest = fingerprint::bytes(second);

    std::fs::write(&candidate, first).unwrap();
    install_cached(&candidate, &destination, &first_digest).unwrap();
    assert!(!candidate.exists());
    assert_eq!(verified_digest(&destination), Some(first_digest.clone()));

    std::fs::write(&candidate, first).unwrap();
    install_cached(&candidate, &destination, &first_digest).unwrap();
    assert_eq!(std::fs::read(&destination).unwrap(), first);

    std::fs::write(&destination, b"corrupt").unwrap();
    std::fs::write(&candidate, second).unwrap();
    install_cached(&candidate, &destination, &second_digest).unwrap();
    assert_eq!(verified_digest(&destination), Some(second_digest.clone()));

    std::fs::remove_file(integrity_path(&destination)).unwrap();
    std::fs::write(&candidate, first).unwrap();
    install_cached(&candidate, &destination, &first_digest).unwrap();
    assert_eq!(verified_digest(&destination), Some(first_digest.clone()));

    std::fs::write(&candidate, second).unwrap();
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&destination)
        .unwrap();
    assert!(install_cached(&candidate, &destination, &second_digest).is_err());
    drop(lock);
    assert_eq!(std::fs::read(&destination).unwrap(), first);
    assert_eq!(verified_digest(&destination), Some(first_digest));
    assert_eq!(std::fs::read(&candidate).unwrap(), second);

    std::fs::remove_file(integrity_path(&destination)).unwrap();
    std::fs::create_dir(integrity_path(&destination)).unwrap();
    assert!(install_cached(&candidate, &destination, &second_digest).is_err());
    assert!(verified_digest(&destination).is_none());
    std::fs::remove_dir(integrity_path(&destination)).unwrap();
    std::fs::write(&candidate, first).unwrap();
    install_cached(&candidate, &destination, &fingerprint::bytes(first)).unwrap();
    assert_eq!(
        verified_digest(&destination),
        Some(fingerprint::bytes(first))
    );
}

#[test]
fn owns_native_reuse_validation_and_publication_outcomes() {
    let root = std::env::temp_dir().join(format!(
        "zeo native artifacts {} {:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir(&root).unwrap();
    let _cleanup = crate::Scratch(root.clone());
    let cache = Cache::open(&root.join("cache"), crate::cache::ExplainMode::Off).unwrap();
    let header = cache.root.join("generated/value.h");
    std::fs::write(&header, "#define VALUE 42\n").unwrap();
    let unit = c::Unit {
        threads: false,
        identity: "/main.zeo".into(),
        specialization: false,
        code: "#include \"value.h\"\nint main(void) { return VALUE; }\n".into(),
        cached_digest: None,
        floating: false,
        net: false,
        dl: false,
    };
    let units = [unit];
    let profile = Profile::named("iteration").unwrap();
    let output = root.join("program.exe");

    let mut cold = Vec::new();
    build_with_events(
        &cache,
        &units,
        &output,
        &profile,
        ArtifactKind::Executable,
        &[],
        &mut |event| cold.push(event),
    )
    .unwrap();
    assert!(cold.contains(&Event::ObjectMiss), "{cold:?}");
    assert!(cold.contains(&Event::CachePublished), "{cold:?}");
    assert!(cold.contains(&Event::OutputPublished), "{cold:?}");
    assert!(
        std::fs::read_dir(cache.root.join("links"))
            .unwrap()
            .any(|entry| entry
                .unwrap()
                .path()
                .extension()
                .is_some_and(|extension| extension == "exe")),
        "validated executable is cached"
    );

    let mut warm = Vec::new();
    build_with_events(
        &cache,
        &units,
        &output,
        &profile,
        ArtifactKind::Executable,
        &[],
        &mut |event| warm.push(event),
    )
    .unwrap();
    assert!(warm.contains(&Event::ObjectHit), "{warm:?}");
    assert!(!warm.contains(&Event::ObjectMiss), "{warm:?}");

    let closure = std::fs::read_dir(cache.root.join("object-closures"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::write(&closure, b"{invalid").unwrap();
    let mut invalid = Vec::new();
    build_with_events(
        &cache,
        &units,
        &output,
        &profile,
        ArtifactKind::Executable,
        &[],
        &mut |event| invalid.push(event),
    )
    .unwrap();
    assert!(invalid.contains(&Event::ObjectMiss), "{invalid:?}");
    assert!(load_closure(&closure).is_some());

    for entry in std::fs::read_dir(cache.root.join("objects")).unwrap() {
        let path = entry.unwrap().path();
        std::fs::remove_file(path).unwrap();
    }
    let mut mutation = Vec::new();
    let error = build_with_events(
        &cache,
        &units,
        &output,
        &profile,
        ArtifactKind::Executable,
        &[],
        &mut |event| {
            mutation.push(event);
            if event == Event::BeforeFinalValidation {
                std::fs::write(&header, "#define VALUE 41\n").unwrap();
            }
        },
    )
    .unwrap_err();
    assert!(
        error.contains("dependencies changed during the build"),
        "{error}"
    );
    assert!(!mutation.contains(&Event::CachePublished), "{mutation:?}");

    let blocked_output = root.join("blocked.exe");
    std::fs::create_dir(&blocked_output).unwrap();
    let mut publication = Vec::new();
    let error = build_with_events(
        &cache,
        &units,
        &blocked_output,
        &profile,
        ArtifactKind::Executable,
        &[],
        &mut |event| publication.push(event),
    )
    .unwrap_err();
    assert!(
        publication.contains(&Event::CachePublished),
        "{publication:?}"
    );
    assert!(
        publication.contains(&Event::BeforeOutputPublication),
        "{publication:?}"
    );
    assert!(
        !publication.contains(&Event::OutputPublished),
        "{publication:?}"
    );
    assert!(!error.is_empty());
}

#[test]
fn does_not_copy_foreign_link_inputs_into_scratch() {
    let root = std::env::temp_dir().join(format!(
        "zeo foreign no copy {} {:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir(&root).unwrap();
    let _cleanup = crate::Scratch(root.clone());
    let cache = Cache::open(&root.join("cache"), crate::cache::ExplainMode::Off).unwrap();
    let profile = Profile::named("iteration").unwrap();
    let ext_c = root.join("ext.c");
    let ext_obj = root.join("ext.obj");
    std::fs::write(&ext_c, "int ext_value(void) { return 42; }\n").unwrap();
    Toolchain::new(&profile, false, false, ArtifactKind::Executable)
        .unwrap()
        .compile_native_many(&[(ext_c, ext_obj.clone())], None)
        .unwrap();
    let unit = c::Unit {
        threads: false,
        identity: "/main.zeo".into(),
        specialization: false,
        code: "int ext_value(void);\nint main(void) { return ext_value(); }\n".into(),
        cached_digest: None,
        floating: false,
        net: false,
        dl: false,
    };
    let units = [unit];
    let output = root.join("program.exe");
    let link_inputs = [ext_obj];
    let mut saw_validation = false;
    build_with_events(
        &cache,
        &units,
        &output,
        &profile,
        ArtifactKind::Executable,
        &link_inputs,
        &mut |event| {
            if event == Event::BeforeFinalValidation {
                saw_validation = true;
                for entry in std::fs::read_dir(&cache.root).unwrap() {
                    let path = entry.unwrap().path();
                    if path
                        .file_name()
                        .is_some_and(|name| name.to_string_lossy().starts_with("work-"))
                    {
                        let has_foreign = std::fs::read_dir(&path).unwrap().any(|child| {
                            child
                                .unwrap()
                                .file_name()
                                .to_string_lossy()
                                .starts_with("foreign-")
                        });
                        assert!(
                            !has_foreign,
                            "unexpected foreign scratch copy in {}",
                            path.display()
                        );
                    }
                }
            }
        },
    )
    .unwrap();
    assert!(saw_validation);
    assert_eq!(
        std::process::Command::new(&output).status().unwrap().code(),
        Some(42)
    );
}

#[test]
fn rejects_torn_shared_header_between_reused_and_compiled_units() {
    let root = std::env::temp_dir().join(format!(
        "zeo torn header {} {:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir(&root).unwrap();
    let _cleanup = crate::Scratch(root.clone());
    let cache = Cache::open(&root.join("cache"), crate::cache::ExplainMode::Off).unwrap();
    let header = cache.root.join("generated/shared.h");
    std::fs::write(&header, "#define SHARED 1\n").unwrap();
    let make_units = |u2_code: String| {
        [
            c::Unit {
                threads: false,
                identity: "/u1.zeo".into(),
                specialization: false,
                code: "#include \"shared.h\"\nint u1_val(void) { return SHARED * 10; }\n".into(),
                cached_digest: None,
                floating: false,
                net: false,
                dl: false,
            },
            c::Unit {
                threads: false,
                identity: "/u2.zeo".into(),
                specialization: false,
                code: u2_code,
                cached_digest: None,
                floating: false,
                net: false,
                dl: false,
            },
        ]
    };
    let profile = Profile::named("iteration").unwrap();
    let output = root.join("program.exe");

    let cold_units = make_units(
        "#include \"shared.h\"\nint u1_val(void);\nint main(void) { return u1_val() + SHARED; }\n"
            .into(),
    );
    build_with_events(
        &cache,
        &cold_units,
        &output,
        &profile,
        ArtifactKind::Executable,
        &[],
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(
        std::process::Command::new(&output).status().unwrap().code(),
        Some(11)
    );

    let warm_units = make_units(
        "#include \"shared.h\"\nint u1_val(void);\n/* edited */\nint main(void) { return u1_val() + SHARED; }\n"
            .into(),
    );
    let mut events = Vec::new();
    let err = build_with_events(
        &cache,
        &warm_units,
        &output,
        &profile,
        ArtifactKind::Executable,
        &[],
        &mut |event| {
            events.push(event);
            if event == Event::ObjectHit {
                std::fs::write(&header, "#define SHARED 2\n").unwrap();
            }
        },
    )
    .unwrap_err();
    assert!(
        err.contains("dependencies changed during the build"),
        "{err}"
    );
    assert!(events.contains(&Event::ObjectHit), "{events:?}");
    assert!(events.contains(&Event::ObjectMiss), "{events:?}");
    assert!(!events.contains(&Event::CachePublished), "{events:?}");
    assert!(!events.contains(&Event::OutputPublished), "{events:?}");
    assert_eq!(
        std::process::Command::new(&output).status().unwrap().code(),
        Some(11)
    );

    build_with_events(
        &cache,
        &warm_units,
        &output,
        &profile,
        ArtifactKind::Executable,
        &[],
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(
        std::process::Command::new(&output).status().unwrap().code(),
        Some(22)
    );
}

struct IncrementalSlotFixture {
    _cleanup: crate::Scratch,
    cache: Cache,
    profile: Profile,
    output: PathBuf,
    slot_pdb: PathBuf,
    exe_v1: Vec<u8>,
    pdb_v1: Vec<u8>,
    sha_v1: Vec<u8>,
}

fn setup_incremental_slot_fixture(name: &str) -> IncrementalSlotFixture {
    let root = std::env::temp_dir().join(format!(
        "zeo {name} {} {:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir(&root).unwrap();
    let cleanup = crate::Scratch(root.clone());
    let cache = Cache::open(&root.join("cache"), crate::cache::ExplainMode::Off).unwrap();
    let mut profile = Profile::named("iteration").unwrap();
    profile.incremental_link = true;
    profile.linker = crate::config::LinkerPreference::System;
    let toolchain = Toolchain::new(&profile, false, false, ArtifactKind::Executable).unwrap();
    assert!(toolchain.uses_incremental_slot());

    let output = root.join("program.exe");
    let u1 = c::Unit {
        threads: false,
        identity: "/main.zeo".into(),
        specialization: false,
        code: "int main(void) { return 10; }\n".into(),
        cached_digest: None,
        floating: false,
        net: false,
        dl: false,
    };
    build_with_events(
        &cache,
        &[u1],
        &output,
        &profile,
        ArtifactKind::Executable,
        &[],
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(
        std::process::Command::new(&output).status().unwrap().code(),
        Some(10)
    );

    let slot_pdb = std::fs::read_dir(cache.root.join("links"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("slot-"))
                && path.extension().is_some_and(|ext| ext == "pdb")
        })
        .expect("slot PDB created on disk");
    let exe_v1 = std::fs::read(&output).unwrap();
    let pdb_v1 = std::fs::read(&slot_pdb).unwrap();
    let sha_v1 = std::fs::read(integrity_path(&slot_pdb)).unwrap();
    IncrementalSlotFixture {
        _cleanup: cleanup,
        cache,
        profile,
        output,
        slot_pdb,
        exe_v1,
        pdb_v1,
        sha_v1,
    }
}

fn assert_incremental_rebuild_locked(fixture: &IncrementalSlotFixture, locked_path: &Path) {
    use std::os::windows::fs::OpenOptionsExt;

    // Hold FILE_SHARE_READ so snapshots succeed while replacement fails on Windows.
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(locked_path)
        .unwrap();
    let u2 = c::Unit {
        threads: false,
        identity: "/main.zeo".into(),
        specialization: false,
        code: "int extra_fn(void) { return 20; }\nint main(void) { return extra_fn(); }\n".into(),
        cached_digest: None,
        floating: false,
        net: false,
        dl: false,
    };
    assert!(
        build_with_events(
            &fixture.cache,
            &[u2],
            &fixture.output,
            &fixture.profile,
            ArtifactKind::Executable,
            &[],
            &mut |_| {},
        )
        .is_err()
    );
    drop(lock);

    assert_eq!(std::fs::read(&fixture.output).unwrap(), fixture.exe_v1);
    assert_eq!(
        std::process::Command::new(&fixture.output)
            .status()
            .unwrap()
            .code(),
        Some(10)
    );
    assert_eq!(std::fs::read(&fixture.slot_pdb).unwrap(), fixture.pdb_v1);
    assert_eq!(
        std::fs::read(integrity_path(&fixture.slot_pdb)).unwrap(),
        fixture.sha_v1
    );
}

#[test]
fn preserves_slot_pdb_when_incremental_output_is_locked() {
    let fixture = setup_incremental_slot_fixture("slot pdb output lock");
    assert_incremental_rebuild_locked(&fixture, &fixture.output);
}

#[test]
fn rolls_back_incremental_output_when_slot_pdb_is_locked() {
    let fixture = setup_incremental_slot_fixture("slot pdb lock rollback");
    assert_incremental_rebuild_locked(&fixture, &fixture.slot_pdb);
}
