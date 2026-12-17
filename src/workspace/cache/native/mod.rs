#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
mod apple_tests;
mod link;
mod objects;
mod publish;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod test_image;
#[cfg(all(test, windows))]
mod tests;

use super::{BuildMode, Path, PathBuf, c};
use crate::toolchain::{DependencyClosure, Toolchain, ToolchainContext};

pub(super) type ValidateNativeSources<'a> =
    dyn Fn(&[DependencyClosure], &[DependencyClosure]) -> Result<(), String> + 'a;

pub(super) struct Build<'a> {
    pub(super) root: &'a Path,
    pub(super) units: &'a [c::Unit],
    pub(super) output: &'a Path,
    pub(super) profile: &'a crate::config::Profile,
    pub(super) kind: crate::config::ArtifactKind,
    pub(super) link_inputs: &'a [PathBuf],
    pub(super) toolchain: &'a Toolchain,
    pub(super) mode: BuildMode,
}

#[derive(Clone, Copy)]
pub(super) struct BuildParams<'a> {
    pub(super) toolchain: &'a Toolchain,
    pub(super) context: Option<&'a ToolchainContext>,
    pub(super) scratch: &'a Path,
    pub(super) profile: &'a crate::config::Profile,
    pub(super) profile_input: &'a str,
    pub(super) kind: crate::config::ArtifactKind,
    pub(super) debug_location: &'a str,
    pub(super) mode: BuildMode,
}

pub(super) fn build<R, O>(
    intent: &Build<'_>,
    report: R,
    observe: O,
    regenerate: &dyn Fn(&str) -> Result<String, String>,
    validate_native_sources: &ValidateNativeSources<'_>,
) -> Result<Vec<PathBuf>, String>
where
    R: Fn(&str),
    O: Fn(&str, &[(&str, String)]) -> Result<(), String>,
{
    NativeArtifacts {
        root: intent.root,
        report,
        observe,
        regenerate,
        validate_native_sources,
        mode: intent.mode,
        event: &mut |_| {},
    }
    .build(
        intent.units,
        intent.output,
        intent.profile,
        intent.kind,
        intent.link_inputs,
        intent.toolchain,
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Event {
    ObjectHit,
    ObjectMiss,
    BeforeFinalValidation,
    BeforeCachePublication,
    CachePublished,
    BeforeOutputPublication,
    OutputPublished,
}

struct NativeArtifacts<'a, R, O, F> {
    root: &'a Path,
    report: R,
    observe: O,
    regenerate: &'a dyn Fn(&str) -> Result<String, String>,
    validate_native_sources: &'a ValidateNativeSources<'a>,
    mode: BuildMode,
    event: &'a mut F,
}

impl<R, O, F> NativeArtifacts<'_, R, O, F>
where
    R: Fn(&str),
    O: Fn(&str, &[(&str, String)]) -> Result<(), String>,
    F: FnMut(Event),
{
    fn report(&self, message: impl AsRef<str>) {
        (self.report)(message.as_ref());
    }

    fn observe(&self, item: &str, inputs: &[(&str, String)]) -> Result<(), String> {
        (self.observe)(item, inputs)
    }

    fn build(
        &mut self,
        units: &[c::Unit],
        output: &Path,
        profile: &crate::config::Profile,
        kind: crate::config::ArtifactKind,
        link_inputs: &[PathBuf],
        toolchain: &Toolchain,
    ) -> Result<Vec<PathBuf>, String> {
        let profile_input = serde_json::to_string(profile).map_err(|e| e.to_string())?;
        self.report(format!(
            "profile: {}; optimization={}, debug-info={}, cross-unit={}, lto={}, linker={}, incremental-link={}, runtime-checks={}, float-mode={}",
            profile.name,
            if profile.optimized { "enabled" } else { "none" },
            profile.debug_info,
            if profile.name == "shipping" {
                "allowed"
            } else {
                "explicit"
            },
            toolchain.effective_lto().as_str(),
            toolchain.resolved_linker().kind.as_str(),
            profile.incremental_link,
            if profile.runtime_checks { "on" } else { "off" },
            profile.float_mode.as_str()
        ));
        let debug_location = if profile.debug_info {
            self.root.to_string_lossy().into_owned()
        } else {
            String::new()
        };
        let context = toolchain
            .context()?
            .map(|context| toolchain.generated_source_context(context));
        if self.mode == BuildMode::CachedOnly
            && !context
                .as_ref()
                .is_some_and(|context| toolchain.uses_apple_link_cache(context))
        {
            return Err("cached test harness requires the system Apple toolchain".into());
        }
        if context.is_none() {
            self.report("toolchain: native reuse disabled; toolchain closure is not validated for this driver/environment");
        }
        let scratch = self.root.join(format!("work-{}", std::process::id()));
        std::fs::create_dir(&scratch).map_err(|e| e.to_string())?;
        let scratch = crate::Scratch(scratch);
        let params = BuildParams {
            toolchain,
            context: context.as_ref(),
            scratch: &scratch.0,
            profile,
            profile_input: &profile_input,
            kind,
            debug_location: &debug_location,
            mode: self.mode,
        };
        let mut prepared = self.prepare_objects(units, params)?;
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if self.mode == BuildMode::CachedOnly
            && !toolchain.uses_installed_test_headers(&prepared.reused_compile_closures)
        {
            return Err("cached test harness requires Apple SDK and Clang headers".into());
        }
        let linked = self.link_artifacts(&mut prepared, params, output, link_inputs)?;
        self.publish_artifacts(&prepared, linked, toolchain, context.as_ref(), output)
    }
}

#[cfg(all(test, any(windows, all(target_os = "macos", target_arch = "aarch64"))))]
fn build_with_events<F: FnMut(Event)>(
    cache: &crate::cache::Cache,
    units: &[c::Unit],
    output: &Path,
    profile: &crate::config::Profile,
    kind: crate::config::ArtifactKind,
    link_inputs: &[PathBuf],
    event: &mut F,
) -> Result<(), String> {
    let toolchain = Toolchain::new_cached(
        profile,
        units.iter().any(|unit| unit.floating),
        units.iter().any(|unit| unit.threads),
        kind,
        &cache.root,
    )?
    .with_net(units.iter().any(|unit| unit.net))
    .with_dl(units.iter().any(|unit| unit.dl))
    .with_aggressive_inlining(units.iter().any(|unit| unit.specialization || unit.threads));
    NativeArtifacts {
        root: &cache.root,
        report: |_: &str| {},
        observe: |item: &str, inputs: &[(&str, String)]| cache.observe(item, inputs),
        regenerate: &|_| Err("unexpected C regeneration".into()),
        validate_native_sources: &|_, _| Ok(()),
        mode: BuildMode::Build,
        event,
    }
    .build(units, output, profile, kind, link_inputs, &toolchain)
    .map(|_| ())
}
