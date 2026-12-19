use super::laws::ProofTarget;
use super::{
    Failure, FunctionEntry, LawExport, Options, Program, Project, Selector, Span, emit,
    equivalence, locate, logical_source, render_export, resolve_export,
};
use crate::check::{ContractExpression as C, ContractKind, Type, references_function};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

#[derive(Serialize)]
pub(crate) struct Obligation {
    kind: Kind,
    selector: Selector,
    span: Span,
    #[serde(skip_serializing_if = "Option::is_none")]
    callee: Option<Selector>,
    proposition: String,
    theorem: String,
    proof: String,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    RequiresWitness,
    SuccessWitness,
    Postcondition,
    TotalCorrectness,
    CallerPrecondition,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::RequiresWitness => "requires must admit an input",
            Self::SuccessWitness => "ensures must admit a successful execution",
            Self::Postcondition => "ensures on successful returns",
            Self::TotalCorrectness => "successful execution satisfying ensures",
            Self::CallerPrecondition => "caller precondition",
        }
    }
}

impl Obligation {
    pub(crate) fn target(&self) -> ProofTarget<'_> {
        ProofTarget {
            filename: self.proof.clone(),
            theorem: &self.theorem,
            proposition: &self.proposition,
        }
    }

    fn description(&self) -> String {
        let mut description = format!(
            "unresolved {} for '{}'",
            self.kind.label(),
            self.selector.declaration
        );
        if let Some(callee) = &self.callee {
            let _ = write!(
                description,
                " calling '{}#{}'",
                callee.source, callee.declaration
            );
        }
        description
    }

    pub(crate) fn proof_input_failure(&self, project: Option<&Project>, message: &str) -> Failure {
        self.located_failure(project, format!("{}: {message}", self.description()))
    }

    pub(crate) fn diagnostic(&self, project: &Project) -> Failure {
        self.located_failure(Some(project), self.description())
    }

    fn located_failure(&self, project: Option<&Project>, message: String) -> Failure {
        if let Some(project) = project
            && let Some(file) = project
                .sources
                .iter()
                .position(|source| logical_source(source) == self.span.source)
        {
            return locate(project, file, self.span.byte_start, message);
        }
        message.into()
    }
}

pub(crate) fn export_contracts(
    project: &Project,
    program: &Program,
    options: Options<'_>,
    total: bool,
) -> Result<LawExport, Failure> {
    let annotated: BTreeSet<_> = program
        .functions
        .iter()
        .enumerate()
        .filter_map(|(index, function)| (!function.contracts.is_empty()).then_some(index))
        .collect();
    if annotated.is_empty() {
        return Err("no native requires or ensures clauses in the checked program".into());
    }
    let requires = annotated
        .iter()
        .copied()
        .filter(|&index| {
            program.functions[index]
                .contracts
                .iter()
                .any(|clause| clause.kind == ContractKind::Requires)
        })
        .collect::<BTreeSet<_>>();
    let mut callers = BTreeSet::new();
    let mut roots = Vec::new();
    let declarations = project
        .sources
        .iter()
        .enumerate()
        .flat_map(|(file, source)| {
            source
                .unit
                .functions
                .iter()
                .map(move |decl| ((file, decl.name.offset), &decl.name.text))
        })
        .collect::<BTreeMap<_, _>>();
    for (index, function) in program.functions.iter().enumerate() {
        let caller = !requires.is_empty() && references_function(program, function, &requires);
        if caller {
            callers.insert(index);
        }
        if annotated.contains(&index) || caller {
            let source = &project.sources[function.file];
            let name = declarations.get(&(function.file, function.offset)).ok_or_else(|| {
                locate(project, function.file, function.offset, "cannot verify native contracts for a caller without a plain source declaration".into())
            })?;
            roots.push(Selector::new(logical_source(source), name.as_str()));
        }
    }
    let (roots, closure) = resolve_export(project, program, &roots, options, false)?;
    for &index in &closure.functions {
        let function = &program.functions[index];
        if emit::split_loop(crate::check::Statement::reachable_prefix(&function.body)).is_some() {
            return Err(locate(
                project,
                function.file,
                function.offset,
                "native contract verification requires loop-free checked bodies".into(),
            ));
        }
    }
    let (mut model, loops) = emit::model(&closure)?;
    model.insert_str(0, "import Zeo.ContractObservation\n");
    let functions = closure.function_entries();
    let by_index: BTreeMap<_, _> = functions
        .iter()
        .map(|entry| (entry.checked_index, entry))
        .collect();
    let mut builder = Builder {
        obligations:
            "import Model\nimport Zeo.LawInput\n\nset_option autoImplicit false\nopen Zeo\n\n"
                .into(),
        entries: Vec::new(),
    };
    for function in &functions {
        let index = function.checked_index;
        let checked = &program.functions[index];
        let signature = Signature::new(function);
        let requires = checked
            .contracts
            .iter()
            .find(|clause| clause.kind == ContractKind::Requires);
        let ensures = checked
            .contracts
            .iter()
            .find(|clause| clause.kind == ContractKind::Ensures);
        let name = &function.lean_name;
        let pre = requires.map_or_else(|| "True".into(), |clause| render(&clause.predicate));
        let assumes = format!("{name}.pre{}", signature.arguments);
        let clause_offset = |clause: &crate::check::Contract| checked.offset + clause.offset;
        if annotated.contains(&index) || callers.contains(&index) {
            let _ = writeln!(
                model,
                "abbrev {name}.pre{} : Prop := {pre}\n",
                signature.binders
            );
        }
        if let Some(clause) = requires {
            let witness = signature.quantify("∃", &assumes);
            builder.add(
                function,
                clause_offset(clause),
                "requires",
                Kind::RequiresWitness,
                &witness,
                None,
            );
        }
        if let Some(clause) = ensures {
            let post = render(&clause.predicate);
            let _ = writeln!(
                model,
                "abbrev {name}.post{} (result : {}) : Prop := {post}\n",
                signature.binders, function.result.lean
            );
        }
        if (total && annotated.contains(&index)) || ensures.is_some() {
            let ok = ensures.map_or_else(
                || "True".into(),
                |_| format!("{name}.post{} result", signature.arguments),
            );
            let failed = if total { "False" } else { "True" };
            let body = format!(
                "{assumes} →\n  match {name}{} with\n  | .ok {} => {ok}\n  | .failed _ => {failed}",
                signature.arguments,
                if ensures.is_some() { "result" } else { "_" }
            );
            let theorem = signature.quantify("∀", &body);
            let offset = ensures.or(requires).map_or(checked.offset, clause_offset);
            let kind = if total {
                Kind::TotalCorrectness
            } else {
                Kind::Postcondition
            };
            builder.add(function, offset, "ensures", kind, &theorem, None);
            if !total {
                let body = format!(
                    "{assumes} ∧ ∃ value, {name}{} = .ok value",
                    signature.arguments
                );
                let witness = signature.quantify("∃", &body);
                builder.add(
                    function,
                    offset,
                    "success",
                    Kind::SuccessWitness,
                    &witness,
                    None,
                );
            }
        }
        if callers.contains(&index) {
            for (ordinal, (site, probe, source)) in
                emit::probes(&closure, index)?.into_iter().enumerate()
            {
                model.push_str(&source);
                let body = format!("{assumes} → {probe}{} ≠ .unmet", signature.arguments);
                let theorem = signature.quantify("∀", &body);
                builder.add(
                    function,
                    site.offset,
                    &format!("call{ordinal}"),
                    Kind::CallerPrecondition,
                    &theorem,
                    Some(by_index[&site.callee].selector.clone()),
                );
            }
        }
    }
    let implementation = render_export(&closure, roots, options, model, loops);
    let equivalence = equivalence::generate(program, &implementation.manifest.functions);
    Ok(LawExport {
        implementation,
        obligations: builder.obligations,
        equivalence,
        laws: Vec::new(),
        contracts: builder.entries,
    })
}

pub(super) struct Signature {
    binders: String,
    pub(super) arguments: String,
}

impl Signature {
    pub(super) fn new(function: &FunctionEntry) -> Self {
        let mut binders = String::new();
        let mut arguments = String::new();
        for (index, parameter) in function.parameters.iter().enumerate() {
            let _ = write!(binders, " (arg{index} : {})", parameter.ty.lean);
            let _ = write!(arguments, " arg{index}");
        }
        Self { binders, arguments }
    }

    pub(super) fn quantify(&self, quantifier: &str, body: &str) -> String {
        if self.binders.is_empty() {
            body.into()
        } else {
            format!("{quantifier}{}, {body}", self.binders)
        }
    }
}

struct Builder {
    obligations: String,
    entries: Vec<Obligation>,
}

impl Builder {
    fn add(
        &mut self,
        function: &FunctionEntry,
        offset: usize,
        suffix: &str,
        kind: Kind,
        statement: &str,
        callee: Option<Selector>,
    ) {
        let identity = function
            .lean_name
            .strip_prefix("ZeoGenerated.fn_")
            .expect("generated function name");
        let proposition = format!("ZeoContracts.c_{identity}.{suffix}");
        let theorem = format!("ZeoContractProofs.c_{identity}.{suffix}");
        let proof = format!("contract-{identity}{suffix}.lean");
        let _ = writeln!(
            self.obligations,
            "def {proposition} : Prop :=\n  {statement}\n"
        );
        self.entries.push(Obligation {
            kind,
            selector: function.selector.clone(),
            span: Span {
                source: function.span.source.clone(),
                byte_start: offset,
                byte_end: offset,
            },
            callee,
            proposition,
            theorem,
            proof,
        });
    }
}

fn render(expr: &C) -> String {
    let value = |name: String, ty| match ty {
        Type::Bool => format!("({name} = true)"),
        Type::Integer(_) => format!("(Zeo.toInt {name})"),
        _ => unreachable!("checked contract value"),
    };
    match expr {
        C::Argument(index, ty) => value(format!("arg{index}"), *ty),
        C::Result(ty) => value("result".into(), *ty),
        C::Integer(text) => format!("({text} : Int)"),
        C::Boolean(value) => if *value { "True" } else { "False" }.into(),
        C::Unary(op, child) => {
            let op = if op == "!" { "¬ " } else { "-" };
            format!("({op}{})", render(child))
        }
        C::Binary(op, left, right) => {
            let left = render(left);
            let right = render(right);
            let op = match op.as_str() {
                "==" => "=",
                "!=" => "≠",
                "<=" => "≤",
                ">=" => "≥",
                "&&" => "∧",
                "||" => "∨",
                "iff" | "not_iff" => "↔",
                op => op,
            };
            if matches!(expr, C::Binary(op, ..) if op == "not_iff") {
                format!("(¬ ({left} {op} {right}))")
            } else {
                format!("({left} {op} {right})")
            }
        }
    }
}
