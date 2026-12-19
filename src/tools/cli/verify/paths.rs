use super::{ARTIFACTS, Args, LOCK_NAME, STAGE_NAME, suggest};
use crate::diagnostics::Failure;
use same_file::Handle;
use std::{
    fs,
    io::{self, ErrorKind},
    path::{Component, Path, PathBuf},
};

pub(super) fn require_disjoint_inputs(args: &Args) -> Result<(), Failure> {
    let output = location(&args.output).map_err(|error| {
        format!(
            "cannot resolve verification output {}: {error}",
            args.output.display()
        )
    })?;
    let output_files: Vec<_> = ARTIFACTS
        .iter()
        .copied()
        .chain([LOCK_NAME])
        .filter_map(|name| Handle::from_path(output.join(name)).ok())
        .collect();
    let check = |input: &Path| -> Result<(), Failure> {
        let overlap = overlaps(input, &output).map_err(|error| {
            format!(
                "cannot resolve verification input {}: {error}",
                input.display()
            )
        })?;
        if overlap || Handle::from_path(input).is_ok_and(|handle| output_files.contains(&handle)) {
            return Err(format!(
                "verification input {} aliases verification output {}",
                input.display(),
                args.output.display()
            )
            .into());
        }
        Ok(())
    };

    let source = Path::new(&args.build[1]);
    check(source)?;
    let options = &args.build[4..];
    let package_cache = options
        .windows(2)
        .find(|pair| pair[0] == "--package-cache")
        .map(|pair| Path::new(&pair[1]));
    if source.extension().is_some_and(|ext| ext == "toml") {
        let manifest = location(source).map_err(|error| error.to_string())?;
        check(&manifest.with_file_name("package.lock"))?;
        let default_cache = source.with_file_name(".zeo-packages");
        check(package_cache.unwrap_or(&default_cache))?;
    }
    if let Some(laws) = &args.laws {
        check(laws)?;
    }
    for input in [&args.c_input, &args.backend_input].into_iter().flatten() {
        check(input)?;
    }
    for pair in options.windows(2) {
        if pair[0] == "--comptime-input"
            && let Some((_, path)) = pair[1].to_str().and_then(|value| value.split_once('='))
            && !path.is_empty()
        {
            check(Path::new(path))?;
        }
    }
    if let Some(proofs) = &args.proofs {
        check(proofs)?;
        match fs::read_dir(proofs) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry.map_err(|error| error.to_string())?;
                    let path = entry.path();
                    if path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("lean"))
                        && entry.file_name().to_str().is_some_and(|name| {
                            let name = name.to_ascii_lowercase();
                            name.starts_with("law-") || name.starts_with("contract-")
                        })
                    {
                        check(&path)?;
                    }
                }
            }
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
            Err(error) => return Err(format!("cannot inspect proof directory: {error}").into()),
        }
    }
    Ok(())
}

fn overlaps(input: &Path, output: &Path) -> io::Result<bool> {
    fn within(path: &Path, root: &Path) -> bool {
        if !cfg!(windows) {
            return path.starts_with(root);
        }
        let mut path = path.components();
        root.components().all(|root_component| {
            path.next().is_some_and(|component| {
                let normalize = |component: Component<'_>| {
                    component
                        .as_os_str()
                        .to_string_lossy()
                        .trim_end_matches([' ', '.'])
                        .to_uppercase()
                };
                normalize(component) == normalize(root_component)
            })
        })
    }
    if within(&location(input)?, output) {
        return Ok(true);
    }
    // An input can resolve outside the output through a link inside the stage
    // that would be removed along with an abandoned workspace.
    let stage = output.join(STAGE_NAME);
    let candidates = output.join(suggest::DIRECTORY);
    for ancestor in std::path::absolute(input)?.ancestors() {
        let ancestor = location(ancestor)?;
        if within(&ancestor, &stage) || within(&ancestor, &candidates) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn location(path: &Path) -> io::Result<PathBuf> {
    fn resolve(path: &Path, links: u8) -> io::Result<PathBuf> {
        match path.canonicalize() {
            Ok(resolved) => return Ok(resolved),
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
            Err(error) => return Err(error),
        }
        let parent = path.parent().ok_or_else(|| {
            io::Error::new(
                ErrorKind::NotFound,
                "no existing ancestor for verification path",
            )
        })?;
        if let Ok(target) = fs::read_link(path) {
            if links >= 40 {
                return Err(io::Error::other(
                    "too many symbolic links in verification path",
                ));
            }
            return resolve(&parent.join(target), links + 1);
        }
        let mut resolved = resolve(parent, links)?;
        match path.components().next_back() {
            Some(Component::ParentDir) => {
                resolved.pop();
            }
            Some(Component::Normal(name)) => resolved.push(name),
            _ => {}
        }
        Ok(resolved)
    }
    resolve(&std::path::absolute(path)?, 0)
}
