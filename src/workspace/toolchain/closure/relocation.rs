use super::{CompileProof, DependencyClosure, PathIdentity, ToolchainContext, exec, proof_source};
use crate::config::COptions;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct NativeSourceRoot(PathIdentity);

impl NativeSourceRoot {
    pub(crate) fn new(path: &Path, base: &ToolchainContext) -> Option<Self> {
        let root = exec::identity(path).ok()?;
        if base.include_roots.iter().any(|include| {
            overlaps(&root.path, &include.path) || overlaps(&root.target, &include.target)
        }) || base.apple_sdk_settings.as_ref().is_some_and(|settings| {
            overlaps(&root.path, &settings.path) || overlaps(&root.target, &settings.target)
        }) {
            return None;
        }
        Some(Self(root))
    }

    pub(crate) fn relative<'a>(&self, path: &'a Path) -> Option<&'a Path> {
        path.strip_prefix(&self.0.path)
            .ok()
            .filter(|p| is_relative(p))
    }

    pub(crate) fn relative_options(&self, options: &COptions) -> Option<COptions> {
        if !options.defines.is_empty() {
            return None;
        }
        let include_dirs = options
            .include_dirs
            .iter()
            .map(|dir| Some(self.relative(dir)?.to_path_buf()))
            .collect::<Option<_>>()?;
        Some(COptions {
            include_dirs,
            defines: options.defines.clone(),
            standard: options.standard.clone(),
        })
    }
}

impl DependencyClosure {
    pub(crate) fn matches_source(&self, path: &Path, digest: &str) -> bool {
        self.compile_proof.as_ref().is_some_and(|proof| {
            let source = proof_source(proof);
            source.path == path && source.digest == digest
        })
    }

    pub(crate) fn portable_source(
        &self,
        root: &NativeSourceRoot,
        base: &ToolchainContext,
        context: &ToolchainContext,
        installed_apple_header: &impl Fn(&Path, &Path) -> bool,
    ) -> Option<Self> {
        if self.recipe != context.compile_recipe {
            return None;
        }
        // Header names must resolve on either filesystem, including when the
        // original lookup folded case. The manifest names the source directly.
        if self.files.iter().any(|header| {
            relative_to(&root.0, &header.target)
                .is_some_and(|(suffix, _)| !is_unambiguous_include_path(suffix))
        }) {
            return None;
        }
        let mut portable = self.clone();
        let apple = matches!(self.compile_proof, Some(CompileProof::Apple { .. }));
        let mut scans = Vec::new();
        for file in self
            .files
            .iter()
            .chain(self.compile_proof.iter().map(proof_source))
        {
            let local = relative_to(&root.0, &file.target);
            let bytes = std::fs::read(&file.path).ok()?;
            if crate::fingerprint::bytes(&bytes) != file.digest {
                return None;
            }
            if base.is_apple_sdk_settings(file, &bytes) {
                continue;
            }
            // Darwin's installed headers require the Apple lexer for SDK
            // macros and declarations. Other headers can use extensions
            // such as inline assembly to read files omitted from a depfile.
            let apple_system_header =
                apple && local.is_none() && installed_apple_header(&file.path, &file.target);
            if !apple_system_header && !super::include_scan::supports_relocation(&bytes) {
                return None;
            }
            if apple {
                scans.push(super::include_scan::analyze_dependency_bytes(&bytes, true));
            }
        }
        if let Some(CompileProof::Apple {
            source, topology, ..
        }) = portable.compile_proof.as_mut()
        {
            if super::include_scan::apple_closure_has_path_sensitive_uses(
                &scans.iter().collect::<Vec<_>>(),
                &topology.macro_operand_proofs,
            ) {
                return None;
            }
            topology.make_portable(&context.include_roots, source, &root.0)?;
        }
        portable.relocate_source(root, root, base, context)
    }

    pub(crate) fn relocate_source(
        &self,
        from: &NativeSourceRoot,
        to: &NativeSourceRoot,
        base: &ToolchainContext,
        context: &ToolchainContext,
    ) -> Option<Self> {
        if self.schema != super::CLOSURE_SCHEMA {
            return None;
        }
        let from = &from.0;
        let to = &to.0;
        let relocate = |path: &Path| {
            if let Some((suffix, canonical)) = relative_to(from, path) {
                let root = if canonical { &to.target } else { &to.path };
                return Some(root.join(suffix));
            }
            // Only the original toolchain's include paths can stay absolute.
            // Package-specific include roots travel with the translation unit.
            base.include_roots
                .iter()
                .any(|root| relative_to(root, path).is_some())
                .then(|| path.to_path_buf())
                .or_else(|| {
                    base.apple_sdk_settings.as_ref().and_then(|settings| {
                        (path == settings.path || path == settings.target)
                            .then(|| path.to_path_buf())
                    })
                })
        };
        let relocate_pair = |path: &mut PathBuf, target: &mut PathBuf| {
            // A symlink or junction can change how quoted includes resolve.
            // Keep package-local witnesses portable only for direct paths.
            if relative_to(from, path).map(|(path, _)| path)
                != relative_to(from, target).map(|(path, _)| path)
            {
                return None;
            }
            *path = relocate(path)?;
            *target = relocate(target)?;
            Some(())
        };

        let mut relocated = self.clone();
        let (source, dir) = match relocated.compile_proof.as_mut()? {
            CompileProof::Static { source, source_dir }
            | CompileProof::Depfile { source, source_dir } => (source, source_dir),
            CompileProof::Apple {
                source,
                source_dir,
                topology,
            } => {
                topology.relocate(from, to, relocate)?;
                (source, source_dir)
            }
            CompileProof::Preprocessor(_) => return None,
        };
        relative_to(from, &source.path)?;
        relocate_pair(&mut source.path, &mut source.target)?;
        relocate_pair(&mut dir.path, &mut dir.target)?;
        for file in &mut relocated.files {
            relocate_pair(&mut file.path, &mut file.target)?;
        }
        for search in &mut relocated.searches {
            for root in &mut search.roots {
                relocate_pair(&mut root.path, &mut root.target)?;
            }
            relocate_pair(&mut search.selected.path, &mut search.selected.target)?;
        }
        for path in relocated.absent.iter_mut().chain(&mut relocated.present) {
            *path = relocate(path)?;
        }
        relocated.files.sort_by(|a, b| a.path.cmp(&b.path));
        relocated.recipe.clone_from(&context.compile_recipe);
        Some(relocated)
    }
}

pub(super) fn relative_to<'a>(root: &PathIdentity, path: &'a Path) -> Option<(&'a Path, bool)> {
    if let Some(suffix) = strip_root(path, &root.path) {
        is_relative(suffix).then_some((suffix, false))
    } else {
        let suffix = strip_root(path, &root.target)?;
        is_relative(suffix).then_some((suffix, true))
    }
}

#[cfg(not(windows))]
fn strip_root<'a>(path: &'a Path, root: &Path) -> Option<&'a Path> {
    path.strip_prefix(root).ok()
}

#[cfg(windows)]
fn strip_root<'a>(path: &'a Path, root: &Path) -> Option<&'a Path> {
    // /sourceDependencies lowercases its reported header paths. Fold only
    // the prefix; the compiler's path and target must agree below it.
    let mut components = path.components();
    for prefix in root.components() {
        if !components
            .next()?
            .as_os_str()
            .as_encoded_bytes()
            .eq_ignore_ascii_case(prefix.as_os_str().as_encoded_bytes())
        {
            return None;
        }
    }
    Some(components.as_path())
}

pub(super) fn is_unambiguous_include_path(path: &Path) -> bool {
    is_relative(path)
        && path
            .as_os_str()
            .as_encoded_bytes()
            .iter()
            .all(|byte| byte.is_ascii() && !byte.is_ascii_uppercase())
}

fn is_relative(path: &Path) -> bool {
    path.components()
        .all(|part| matches!(part, Component::Normal(_)))
}

fn overlaps(first: &Path, second: &Path) -> bool {
    strip_root(first, second).is_some() || strip_root(second, first).is_some()
}
