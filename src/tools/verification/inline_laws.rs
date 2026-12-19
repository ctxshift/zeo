use super::contracts::Signature;
use super::laws::InlineSource;
use super::{
    Failure, LawEntry, LawExport, LawMode, Options, Program, Project, Selector, equivalence,
    export, logical_source, span,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

pub(crate) fn export_inline_laws(
    project: &Project,
    program: &Program,
    options: Options<'_>,
    root_package: Option<&str>,
) -> Result<LawExport, Failure> {
    let sources = project.sources.iter().enumerate().filter(|(_, source)| {
        root_package.is_none_or(|package| {
            source
                .module
                .rsplit_once(':')
                .is_some_and(|(owner, _)| owner == package)
        })
    });
    let mut declarations = BTreeMap::new();
    for (file, source) in sources {
        for law in &source.unit.laws {
            let selector = Selector::new(logical_source(source), &law.name.text);
            if let Some((previous_file, previous)) = declarations.insert(selector, (file, law)) {
                let diagnostic = crate::syntax::Diagnostic::new(
                    law.name.offset,
                    format!("duplicate law identity '{}'", law.name.text),
                )
                .related(project.sources[previous_file].label(previous.name.offset, "first law"));
                return Err(source.diagnostic(diagnostic));
            }
        }
    }
    if declarations.is_empty() {
        return Err("no inline law declarations in the selected Zeo sources".into());
    }
    let roots = declarations
        .iter()
        .flat_map(|(selector, (_, law))| {
            law.requires
                .iter()
                .chain([&law.ensures])
                .map(|clause| Selector::new(&selector.source, law.predicate_name(clause)))
        })
        .collect::<Vec<_>>();
    let implementation = export(project, program, &roots, options)?;
    let functions: BTreeMap<_, _> = implementation
        .manifest
        .functions
        .iter()
        .map(|function| (&function.selector, function))
        .collect();
    let mut obligations = String::from(
        "import Model\nimport Zeo.LawInput\n\nset_option autoImplicit false\nopen Zeo\n\n",
    );
    let mut laws = Vec::new();
    let mut ids = BTreeSet::new();
    for (selector, (file, law)) in declarations {
        let identity = format!("{}\0{}", selector.source, selector.declaration);
        let id = crate::fingerprint::bytes(identity.as_bytes());
        if !ids.insert(id.clone()) {
            return Err(super::locate(
                project,
                file,
                law.name.offset,
                "inline law proof identity collision".into(),
            ));
        }
        let namespace = format!("ZeoLaws.law_{id}");
        let proposition = format!("{namespace}.property");
        let witness_proposition = format!("{namespace}.hasInput");
        let predicate =
            |clause| functions[&Selector::new(&selector.source, law.predicate_name(clause))];
        let ensures = predicate(&law.ensures);
        let signature = Signature::new(ensures);
        let args = &signature.arguments;
        let _ = writeln!(
            obligations,
            "abbrev {namespace}.ensures := {}",
            ensures.lean_name
        );
        let post = format!("{namespace}.ensures{args} = .ok true");
        let (property, domain) = if let Some(clause) = &law.requires {
            let requires = predicate(clause);
            let _ = writeln!(
                obligations,
                "abbrev {namespace}.requires := {}",
                requires.lean_name
            );
            let pre = format!("{namespace}.requires{args}");
            (
                format!(
                    "match {pre} with\n  | .ok false => True\n  | .ok true => {post}\n  | .failed _ => False"
                ),
                format!("{pre} = .ok true"),
            )
        } else {
            (post, "True".into())
        };
        let property = signature.quantify("∀", &property);
        let witness = signature.quantify("∃", &domain);
        let _ = writeln!(
            obligations,
            "def {proposition} : Prop :=\n  {property}\n\ndef {witness_proposition} : Prop :=\n  {witness}\n"
        );
        laws.push(LawEntry {
            id: id.clone(),
            selector,
            mode: LawMode::Total,
            proposition,
            witness_proposition,
            theorem: format!("ZeoProofs.law_{id}.property"),
            witness_theorem: format!("ZeoProofs.law_{id}.hasInput"),
            inline: Some(InlineSource {
                name: span(project, file, &law.name),
                requires: law
                    .requires
                    .as_ref()
                    .map(|clause| span(project, file, &clause.keyword)),
                ensures: span(project, file, &law.ensures.keyword),
            }),
            loop_proof: None,
            recursion_proof: None,
        });
    }
    let equivalence = equivalence::generate(program, &implementation.manifest.functions);
    Ok(LawExport {
        implementation,
        obligations,
        equivalence,
        laws,
        contracts: Vec::new(),
    })
}
