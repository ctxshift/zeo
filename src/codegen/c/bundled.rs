use super::{Emitter, Features, c_type, collect_statements};
use crate::diagnostics::Failure;
use crate::project::{Project, SourceProvider};
use std::io;
use std::path::{Path, PathBuf};

pub(super) struct Helper {
    path: &'static str,
    pub source: &'static str,
    symbol: &'static str,
    parameters: &'static [&'static str],
}
pub(super) const UTF8: Helper = Helper {
    path: "utf8.zeo",
    source: include_str!("../../../runtime/utf8.zeo"),
    symbol: "zeo_text_valid",
    parameters: &["zeo_slice"],
};
pub(super) const DECIMAL: Helper = Helper {
    path: "decimal.zeo",
    source: include_str!("../../../runtime/decimal.zeo"),
    symbol: "zeo_decimal_magnitude",
    parameters: &["zeo_slice", "uintptr_t", "uint64_t", "uint64_t *"],
};

pub(super) const CAPACITY: Helper = Helper {
    path: "capacity.zeo",
    source: include_str!("../../../runtime/capacity.zeo"),
    symbol: "zeo_capacity_fits",
    parameters: &["uintptr_t", "uintptr_t", "uintptr_t"],
};

struct BundledSource<'a>(&'a Helper);

impl SourceProvider for BundledSource<'_> {
    fn read(&self, path: &Path) -> io::Result<String> {
        if path == Path::new(self.0.path) {
            Ok(self.0.source.to_owned())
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

impl Helper {
    pub(super) fn emit(
        &self,
        settings: &crate::comptime::config::Settings,
        runtime_checks: bool,
    ) -> Result<String, Failure> {
        let mut project = Project::load_with(Path::new(self.path), &BundledSource(self))?;
        project.settings = settings.clone();
        let program = crate::check::analyze_module(&project, None)?;
        let [function] = program.functions.as_slice() else {
            return Err("expected one entry point per bundled module".into());
        };
        let mut features = Features::default();
        let mut calls = std::collections::BTreeSet::new();
        collect_statements(&function.body, &mut calls, &mut features);
        if features.text || !calls.is_empty() {
            return Err("bundled helper must use lower-level primitives".into());
        }
        if function.parameters.len() != self.parameters.len() {
            return Err("bundled helper signature mismatch".into());
        }
        let mut signature = Vec::new();
        let mut aliases = std::collections::BTreeSet::new();
        for ((id, ty), abi) in function.parameters.iter().zip(self.parameters) {
            signature.push(format!("{abi} zeo_v{id}"));
            if matches!(ty, super::Type::Aggregate(_)) {
                aliases.insert(format!("typedef {abi} {};\n", c_type(*ty)));
            }
        }
        let mut emitter = Emitter {
            program: &program,
            current_function: None,
            output: format!(
                "static inline {} {}({}) {{\n{}",
                c_type(function.result),
                self.symbol,
                signature.join(", "),
                aliases.into_iter().collect::<String>()
            ),
            next: 0,
            mapping: String::new(),
            source_mapping: None,
            report_panic_source: false,
            runtime_checks,
            float_mode: crate::config::FloatMode::Strict,
            strict_float_boundaries: false,
            program_uses_heap_text: false,
            inlined_callees: std::collections::BTreeSet::new(),
            task_state: None,
            threaded_dispatch: Vec::new(),
            inner_loop_depth: 0,
        };
        emitter.function_body(function);
        emitter.line("}");
        Ok(emitter.output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_source_controls_generated_code() {
        let settings = crate::comptime::config::Settings::default();
        let baseline = UTF8.emit(&settings, true).unwrap();
        let changed = Helper {
            source: "use intrinsic; pub fn valid(input: Slice) -> bool { return false; }",
            ..UTF8
        };
        assert_ne!(baseline, changed.emit(&settings, true).unwrap());
    }
}
