use super::*;
use std::collections::BTreeSet;
use std::fs::{self, File, FileTimes};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Tree(PathBuf);

impl Tree {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "zeo-fingerprint-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn fingerprint(&self) -> String {
        trees(std::slice::from_ref(&self.0)).unwrap()
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn detects_same_size_edits_with_restored_timestamps() {
    let tree = Tree::new();
    let path = tree.0.join("compiler.lib");
    fs::write(&path, b"original").unwrap();
    let modified = path.metadata().unwrap().modified().unwrap();
    let before = tree.fingerprint();
    fs::write(&path, b"modified").unwrap();
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(FileTimes::new().set_modified(modified))
        .unwrap();
    assert_eq!(modified, path.metadata().unwrap().modified().unwrap());
    assert_ne!(before, tree.fingerprint());
    fs::write(&path, b"original").unwrap();
    assert_eq!(before, tree.fingerprint());
}

#[test]
fn detects_membership_names_types_and_missing_roots() {
    let tree = Tree::new();
    let empty = tree.fingerprint();
    let first = tree.0.join("first");
    let second = tree.0.join("second");
    fs::write(&first, []).unwrap();
    let file = tree.fingerprint();
    assert_ne!(empty, file);
    fs::rename(&first, &second).unwrap();
    assert_ne!(file, tree.fingerprint());
    fs::remove_file(&second).unwrap();
    fs::create_dir(&first).unwrap();
    assert_ne!(file, tree.fingerprint());
    fs::remove_dir(&first).unwrap();
    assert_eq!(empty, tree.fingerprint());
    assert!(trees(&[first]).is_err());
}

#[test]
fn preserves_the_serial_digest_for_nested_overlapping_roots() {
    let tree = Tree::new();
    let nested = tree.0.join("nested");
    fs::create_dir(&nested).unwrap();
    let mut paths = BTreeSet::from([tree.0.clone(), nested.clone()]);
    for index in 0..96 {
        let path = nested.join(format!("part-{index:03}.h"));
        fs::write(&path, vec![index; 70_000 + usize::from(index)]).unwrap();
        paths.insert(path);
    }
    let mut digest = Sha256::new();
    for path in paths {
        for name in [path.clone(), path.canonicalize().unwrap()] {
            let name = name.to_string_lossy();
            digest.update((name.len() as u64).to_le_bytes());
            digest.update(name.as_bytes());
        }
        if path.is_file() {
            digest.update(b"file");
            digest.update(bytes(&fs::read(path).unwrap()).as_bytes());
        } else {
            digest.update(b"directory");
        }
    }
    let expected = hex(&digest.finalize());
    assert_eq!(expected, tree.fingerprint());
    assert_eq!(expected, trees(&[tree.0.clone(), nested]).unwrap());
}

#[cfg(unix)]
#[test]
fn follows_aliases_detects_retargets_and_stops_cycles() {
    use std::os::unix::fs::symlink;
    let tree = Tree::new();
    let first = tree.0.join("first");
    let second = tree.0.join("second");
    fs::write(&first, b"same bytes").unwrap();
    fs::write(&second, b"same bytes").unwrap();
    let link = tree.0.join("alias");
    symlink(&first, &link).unwrap();
    symlink(&tree.0, tree.0.join("cycle")).unwrap();
    let before = tree.fingerprint();
    fs::remove_file(&link).unwrap();
    symlink(&second, &link).unwrap();
    assert_ne!(before, tree.fingerprint());
    fs::remove_file(second).unwrap();
    assert!(trees(std::slice::from_ref(&tree.0)).is_err());
}

#[cfg(windows)]
#[test]
fn follows_junctions_detects_retargets_and_stops_cycles() {
    fn junction(target: &Path, link: &Path) {
        let output = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let tree = Tree::new();
    let first = tree.0.join("first");
    let second = tree.0.join("second");
    for directory in [&first, &second] {
        fs::create_dir(directory).unwrap();
        fs::write(directory.join("header.h"), b"same bytes").unwrap();
    }
    let link = tree.0.join("alias");
    junction(&first, &link);
    junction(&tree.0, &tree.0.join("cycle"));
    let before = tree.fingerprint();
    fs::remove_dir(&link).unwrap();
    junction(&second, &link);
    assert_ne!(before, tree.fingerprint());
    fs::remove_file(second.join("header.h")).unwrap();
    fs::remove_dir(second).unwrap();
    assert!(trees(std::slice::from_ref(&tree.0)).is_err());
}
