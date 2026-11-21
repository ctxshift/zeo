use super::{Emitter, Features, c_type, collect_statements};
use crate::diagnostics::Failure;
use crate::project::{Project, SourceProvider};
use std::io;
use std::path::{Path, PathBuf};

pub(super) const UTF8: &str = include_str!("../runtime/utf8.zeo");

struct BundledSource<'a>(&'a str);

impl SourceProvider for BundledSource<'_> {
    fn read(&self, path: &Path) -> io::Result<String> {
        if path == Path::new("utf8.zeo") {
            Ok(self.0.to_owned())
        } else {
            Err(io::ErrorKind::NotFound.into())
        }
    }
    fn files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(Vec::new())
    }
    fn is_dir(&self, _: &Path) -> bool {
        false
    }
}

pub(super) fn utf8(
    source: &str,
    settings: &crate::comptime::config::Settings,
    runtime_checks: bool,
) -> Result<String, Failure> {
    let mut project = Project::load_with(Path::new("utf8.zeo"), &BundledSource(source))?;
    project.settings = settings.clone();
    let program = crate::check::analyze_module(&project, None)?;
    let [function] = program.functions.as_slice() else {
        return Err("expected one bundled UTF-8 validator".into());
    };
    let mut features = Features::default();
    let mut calls = std::collections::BTreeSet::new();
    collect_statements(&function.body, &mut calls, &mut features);
    if features.text || !calls.is_empty() {
        return Err("bundled UTF-8 validator must use lower-level primitives".into());
    }
    let (id, slice) = function.parameters[0];
    let mut emitter = Emitter {
        program: &program,
        output: format!(
            "static inline bool zeo_text_valid(zeo_slice zeo_v{id}) {{\ntypedef zeo_slice {};\n",
            c_type(slice)
        ),
        next: 0,
        mapping: String::new(),
        runtime_checks,
        task_state: None,
        threaded_dispatch: Vec::new(),
        inner_loop_depth: 0,
    };
    emitter.statements(&function.body);
    emitter.line("}");
    Ok(emitter.output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_source_controls_generated_code() {
        let settings = crate::comptime::config::Settings::default();
        let baseline = utf8(UTF8, &settings, true).unwrap();
        let changed = UTF8.replace("first > 127", "first > 126");
        assert_ne!(baseline, utf8(&changed, &settings, true).unwrap());
    }
}
