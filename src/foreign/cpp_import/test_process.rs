macro_rules! isolate_clang_test {
    ($name:ident) => {
        #[cfg(windows)]
        isolate_clang_test!(all_hosts, $name);
    };
    (all_hosts, $name:ident) => {
        let _: fn() = $name;
        if crate::cpp_import::test_process::run_in_child(concat!(
            module_path!(),
            "::",
            stringify!($name)
        )) {
            return;
        }
    };
}

pub(super) fn run_in_child(qualified_name: &str) -> bool {
    use std::ffi::OsStr;
    use std::process::Command;

    const CHILD_TEST: &str = "ZEO_CLANG_CHILD_TEST";
    let (_, name) = qualified_name.split_once("::").unwrap();
    if std::env::var_os(CHILD_TEST).as_deref() == Some(OsStr::new(name)) {
        return false;
    }

    // Keep the native loader and inspection cache local to this test. An exact filter preserves
    // the parent harness's selection while the test keeps its own worker threads.
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env(CHILD_TEST, name)
        .output()
        .unwrap_or_else(|error| panic!("cannot launch isolated test {name}: {error}"));
    assert!(
        output.status.success(),
        "isolated test {name} exited with {}\n{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    print!("{}", String::from_utf8_lossy(&output.stdout));
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    true
}
