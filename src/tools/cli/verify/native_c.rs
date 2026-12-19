use super::{SourceRequest, read_text};
use crate::{
    c, check, config,
    diagnostics::Failure,
    project,
    verification::{FunctionEntry, native_c},
};
use std::path::{Path, PathBuf};

pub(super) struct Validation {
    pub(super) source: String,
    pub(super) evidence: native_c::Evidence,
    supplied_path: Option<PathBuf>,
}

impl Validation {
    pub(super) fn run(
        request: &SourceRequest<'_>,
        project: &project::Project,
        program: &check::Program,
        profile: &config::Profile,
        entries: &[FunctionEntry],
        input: Option<&Path>,
    ) -> Result<Self, Failure> {
        if request.manifest.is_some()
            || !request.path.is_file()
            || project.sources.len() != 1
            || project.settings.native_target.is_some()
            || !matches!(std::env::consts::ARCH, "x86_64" | "aarch64")
            || !matches!(std::env::consts::OS, "windows" | "linux" | "macos")
        {
            return Err("C validation requires a standalone single-unit source on a supported default native target".into());
        }
        let mut units = c::emit(program, project, profile, false, None)?;
        let [unit] = units.as_mut_slice() else {
            return Err("C validation requires exactly one emitted C unit".into());
        };
        let generated = std::mem::take(&mut unit.code);
        let (supplied_path, source, evidence) = if let Some(input) = input {
            let (path, source) = read_text(input).map_err(|error| {
                format!(
                    "cannot read C validation input {}: {error}",
                    input.display()
                )
            })?;
            let evidence = native_c::validate(program, entries, &source)?;
            if source != generated {
                return Err(
                    "stale C validation artifact: bytes differ from current emit-c output".into(),
                );
            }
            (Some(path), source, evidence)
        } else {
            let evidence = native_c::validate(program, entries, &generated)?;
            (None, generated, evidence)
        };
        Ok(Self {
            source,
            evidence,
            supplied_path,
        })
    }

    pub(super) fn revalidate(&self, input: Option<&Path>) -> Result<(), Failure> {
        if let Some(input) = input
            && !matches!(read_text(input), Ok((path, source))
                if Some(&path) == self.supplied_path.as_ref() && source == self.source)
        {
            return Err("C validation input changed during verification; retry".into());
        }
        Ok(())
    }
}
