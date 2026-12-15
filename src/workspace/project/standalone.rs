use super::source::CBackends;
use super::{Project, Source};
use crate::config::{ArtifactKind, Platform};
use crate::diagnostics::Failure;
use crate::syntax::{self, Boundary, Diagnostic};
use std::collections::BTreeMap;
use std::path::PathBuf;

impl Project {
    pub(crate) fn playground(text: &str) -> Result<Self, Failure> {
        let (unit, errors) = syntax::parse_recover(text);
        let mut source = Source {
            editable: true,
            wit_generated: false,
            cpp_generated: false,
            import_labels: BTreeMap::new(),
            c_backends: CBackends::default(),
            path: PathBuf::from("playground.zeo"),
            line_mapping_path: None,
            logical: "playground.zeo".into(),
            module: String::new(),
            text: text.into(),
            unit,
            imports: BTreeMap::new(),
        };
        let mut failure = Failure::default();
        for error in errors {
            failure.append(source.diagnostic(error));
        }
        if !failure.diagnostics.is_empty() {
            return Err(failure);
        }

        for error in super::source::duplicate_import_aliases(&source.unit) {
            failure.append(source.diagnostic(error));
        }
        if !failure.diagnostics.is_empty() {
            return Err(failure);
        }
        for import in &source.unit.imports {
            let namespace = match import.path.text.as_str() {
                "intrinsic" => Some("intrinsic"),
                path => path
                    .strip_prefix("intrinsic.")
                    .filter(|name| crate::intrinsics::is_namespace(name)),
            };
            let Some(namespace) = namespace else {
                return Err(source.diagnostic(Diagnostic::new(
                    import.path.offset,
                    "the playground accepts only compiler intrinsic imports",
                )));
            };
            source
                .imports
                .insert(import.alias.text.clone(), format!("builtin:{namespace}"));
        }
        if let Some(function) = source
            .unit
            .functions
            .iter()
            .find(|function| function.boundary == Some(Boundary::Import))
        {
            return Err(source.diagnostic(Diagnostic::new(
                function.name.offset,
                "playground programs cannot import host functions",
            )));
        }
        let mut settings = crate::comptime::config::Settings::default();
        settings.apply_platform(Platform::Wasm32Freestanding, false, false)?;
        Ok(Self {
            settings,
            kind: ArtifactKind::SharedLibrary,
            sources: vec![source],
            modules: BTreeMap::from([(String::new(), vec![0])]),
            ..Self::default()
        })
    }
}
