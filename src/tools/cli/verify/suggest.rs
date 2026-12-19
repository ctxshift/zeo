use super::lean::{Checker, SEARCH_HEARTBEATS};
use crate::fingerprint;
use crate::verification::{FunctionEntry, LawEntry, LawExport, LawMode};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeSet, fmt::Write as _, fs, io, path::Path};

pub(super) const DIRECTORY: &str = "candidates";
const MARKER_NAME: &str = "zeo-candidate";
const MARKER_V1: &str = "zeo-candidate-v1 ";
pub(super) const SEARCH_EXHAUSTED: &str = "zeo suggestion search exhausted";
const MAX_PROBES: usize = 32;
const MAX_PARAMETERS: usize = 4;
const MAX_WITNESSES: usize = 32;
const INTEGER_BOUNDS: &str = "IntType.Fits, IntType.lower, IntType.upper, IntType.u, IntType.i";

pub(super) fn snapshot(inputs: &Value) -> Result<String, serde_json::Error> {
    let mut inputs = inputs.clone();
    // Equivalent compiler builds can replay candidates from the same export.
    let fields = inputs.as_object_mut().unwrap();
    fields.remove("zeo_executable_sha256");
    // Optional translation evidence does not change the source proof obligations.
    fields.remove("c_translation_validation");
    fields.remove("backend_preservation");
    // These two live-revalidation digests include absolute paths. The portable
    // export still binds source bytes, logical identities and package manifests.
    if let Some(project) = inputs["project"].as_object_mut() {
        project.remove("resolution_sha256");
        project.remove("source_snapshot_sha256");
    }
    Ok(fingerprint::bytes(&serde_json::to_vec(&inputs)?))
}

pub(super) fn require_current(text: &str, snapshot: &str) -> io::Result<()> {
    let mut candidate = None;
    // A header starts a comment on its own line, possibly after block
    // comments. Never search inside the text of a proof or a prose comment.
    let trivia = |ch: char| ch.is_whitespace() || ch == '\u{feff}';
    let mut depth = 0usize;
    for line in text.lines() {
        let mut rest = line.trim_start_matches(trivia);
        while !rest.is_empty() {
            let line_comment = rest.starts_with("--");
            if line_comment || rest.starts_with("/-") {
                let body = rest[2..].trim_start_matches('!').trim_start_matches(trivia);
                if body.strip_prefix(MARKER_NAME).is_some_and(|suffix| {
                    suffix.is_empty()
                        || suffix.starts_with('-')
                        || suffix.starts_with(char::is_whitespace)
                }) {
                    let digest = body.trim_end().strip_prefix(MARKER_V1);
                    let Some(digest) = digest.filter(|digest| {
                        line_comment
                            && digest.len() == 64
                            && digest
                                .bytes()
                                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    }) else {
                        return Err(io::Error::other("malformed candidate header"));
                    };
                    if candidate.replace(digest).is_some() {
                        return Err(io::Error::other("multiple candidate headers"));
                    }
                }
                if line_comment && depth == 0 {
                    break;
                }
                if !line_comment {
                    depth += 1;
                }
                rest = &rest[2..];
            } else if depth > 0 && rest.starts_with("-/") {
                depth -= 1;
                rest = &rest[2..];
            } else if depth > 0 {
                let Some(next) = [rest.find("/-"), rest.find("-/")]
                    .into_iter()
                    .flatten()
                    .min()
                else {
                    break;
                };
                rest = &rest[next..];
            } else {
                break;
            }
            rest = rest.trim_start_matches(trivia);
        }
    }
    if candidate.is_some_and(|digest| digest != snapshot) {
        return Err(io::Error::other(
            "stale candidate; rerun zeo verify suggest for these inputs",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::require_current;

    #[test]
    fn handwritten_strings_and_comment_words_are_not_headers() {
        for proof in [
            r#"by
  have : "-- zeo-candidate-v1" = "-- zeo-candidate-v1" := rfl
  trivial"#,
            "-- zeo-candidates are unnecessary here\nby trivial",
            "-- explain -- zeo-candidate-v1 here\nby trivial",
            "by\n  let text := \"/- zeo-candidate-v1\"\n  trivial",
        ] {
            require_current(proof, &"a".repeat(64)).unwrap();
        }
    }

    #[test]
    fn candidate_headers_survive_trivia_and_must_be_unambiguous() {
        let current = "a".repeat(64);
        let stale = "b".repeat(64);
        let header = |digest: &str| format!("-- zeo-candidate-v1 {digest}");
        for prefix in [
            "",
            "\n",
            "\u{feff}\n \t",
            "/- note -/ ",
            "-- note\r\n",
            "/-\n",
        ] {
            assert!(
                require_current(
                    &format!("{prefix}{}\nby decide", header(&current)),
                    &current
                )
                .is_ok()
            );
            let result =
                require_current(&format!("{prefix}{}\nby decide", header(&stale)), &current);
            assert!(result.unwrap_err().to_string().contains("stale candidate"));
        }
        for marker in [
            "-- zeo-candidate-v1",
            "--zeo-candidate-v1 missing",
            &format!("-- zeo-candidate-v2 {current}"),
            &format!("/-! zeo-candidate-v1 {current} -/"),
        ] {
            let result = require_current(&format!("{marker}\nby decide"), &current);
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .contains("malformed candidate header")
            );
        }
        for second in [&current, &stale] {
            let result = require_current(
                &format!("{}\nby decide\n{}", header(&current), header(second)),
                &current,
            );
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .contains("multiple candidate headers")
            );
        }
        assert!(
            require_current(
                "\u{feff}\n-- proof uses the premise\nby assumption",
                &current
            )
            .is_ok()
        );
    }
}

pub(super) fn require_unedited(path: &Path, previous: &Value) -> Result<(), String> {
    let solved = previous["suggestions"]["solved"].as_array();
    for entry in fs::read_dir(path).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let expected = solved
            .and_then(|rows| {
                rows.iter().find(|row| {
                    row["filename"]
                        .as_str()
                        .is_some_and(|name| entry.file_name() == name)
                })
            })
            .and_then(|row| row["sha256"].as_str());
        if !entry.file_type().is_ok_and(|kind| kind.is_file())
            || expected.is_none()
            || fingerprint::file(&entry.path()).ok().as_deref() != expected
        {
            return Err(format!(
                "candidate output contains edited or unrecognized files; move them out of {} or choose another output directory",
                path.display()
            ));
        }
    }
    Ok(())
}

#[derive(Serialize)]
pub(super) struct Suggestions {
    snapshot_sha256: String,
    max_probes: usize,
    max_parameters: usize,
    max_witnesses: usize,
    max_heartbeats_per_probe: u32,
    pub(super) solved: Vec<Solved>,
    pub(super) remaining: Vec<Remaining>,
    #[serde(skip)]
    pub(super) error: Option<String>,
}

#[derive(Serialize)]
pub(super) struct Solved {
    theorem: String,
    filename: String,
    sha256: String,
    axioms: BTreeSet<String>,
}

#[derive(Serialize)]
pub(super) struct Remaining {
    theorem: String,
    filename: String,
    reason: &'static str,
}

pub(super) fn search(
    checker: &Checker,
    export: &LawExport,
    snapshot_sha256: String,
    directory: &Path,
) -> Result<Suggestions, String> {
    let artifacts = checker.prepare(export)?;
    fs::create_dir(directory).map_err(|error| format!("candidate workspace: {error}"))?;
    let mut report = Suggestions {
        snapshot_sha256,
        max_probes: MAX_PROBES,
        max_parameters: MAX_PARAMETERS,
        max_witnesses: MAX_WITNESSES,
        max_heartbeats_per_probe: SEARCH_HEARTBEATS,
        solved: Vec::new(),
        remaining: Vec::new(),
        error: None,
    };
    let mut probes = 0;
    for law in export.laws() {
        let function = export
            .implementation
            .manifest
            .function(&law.selector)
            .expect("exported law root");
        for target in law.proof_targets() {
            let theorem = target.theorem.to_owned();
            let filename = target.filename.clone();
            let reason = match recipe(function, law, target.proposition) {
                _ if report.error.is_some() => "search interrupted",
                None => "outside the search subset",
                Some(_) if probes == MAX_PROBES => "search probe limit reached",
                Some(recipe) => {
                    probes += 1;
                    let text = format!("-- {MARKER_V1}{}\n{recipe}", report.snapshot_sha256);
                    match checker.probe(target, &text, &artifacts) {
                        Ok(Some(axioms)) => {
                            fs::write(directory.join(&filename), &text)
                                .map_err(|error| format!("candidate {filename}: {error}"))?;
                            report.solved.push(Solved {
                                theorem,
                                filename,
                                sha256: fingerprint::bytes(text.as_bytes()),
                                axioms,
                            });
                            continue;
                        }
                        Ok(None) => "no proof found",
                        Err(error) => {
                            report.error = Some(error);
                            "checker failed"
                        }
                    }
                }
            };
            report.remaining.push(Remaining {
                theorem,
                filename,
                reason,
            });
        }
    }
    Ok(report)
}

#[derive(Clone, Copy)]
enum Scalar {
    Bool,
    Word,
}

impl Scalar {
    fn parse(zeo: &str) -> Option<Self> {
        match zeo {
            "bool" => Some(Self::Bool),
            "usize" => Some(Self::Word),
            _ => {
                let width = zeo.strip_prefix(['i', 'u'])?.parse::<u8>().ok()?;
                (1..=128).contains(&width).then_some(Self::Word)
            }
        }
    }

    fn examples(self) -> &'static [&'static str] {
        match self {
            Self::Bool => &["false", "true"],
            Self::Word => &["Word.ofInt _ 0", "Word.ofInt _ 1", "Word.ofInt _ (-1)"],
        }
    }
}

fn recipe(function: &FunctionEntry, law: &LawEntry, proposition: &str) -> Option<String> {
    if function.parameters.len() > MAX_PARAMETERS {
        return None;
    }
    let parameters = function
        .parameters
        .iter()
        .map(|param| Scalar::parse(&param.ty.zeo))
        .collect::<Option<Vec<_>>>()?;
    if proposition == law.witness_proposition {
        return Some(witness(law, &parameters));
    }
    if proposition != law.proposition || law.loop_proof.is_some() || law.recursion_proof.is_some() {
        return None;
    }
    Some(property(law, &parameters))
}

fn witness(law: &LawEntry, parameters: &[Scalar]) -> String {
    let pre = format!("ZeoLaws.law_{}.pre", law.id);
    let mut text = String::from("by\n  first\n");
    if parameters.is_empty() {
        let _ = writeln!(text, "  | simp +ground [{pre}] <;> decide\n    done");
    } else {
        let combinations = parameters
            .iter()
            .map(|ty| ty.examples().len())
            .product::<usize>();
        for mut index in 0..combinations.min(MAX_WITNESSES) {
            let values = parameters
                .iter()
                .map(|ty| {
                    let examples = ty.examples();
                    let value = examples[index % examples.len()];
                    index /= examples.len();
                    value
                })
                .collect::<Vec<_>>();
            let value = if values.len() == 1 {
                values[0].to_owned()
            } else {
                format!("({})", values.join(", "))
            };
            let _ = writeln!(
                text,
                "  | refine ⟨{value}, ?_⟩\n    simp +ground [{pre}] <;> decide\n    done"
            );
        }
    }
    let _ = writeln!(text, "  | fail \"{SEARCH_EXHAUSTED}\"");
    text
}

fn property(law: &LawEntry, parameters: &[Scalar]) -> String {
    let namespace = format!("ZeoLaws.law_{}", law.id);
    let mut text = format!("by\n  first\n  | simp only [{namespace}.property, Law.Satisfies]\n");
    let argument = if parameters.len() == 1 {
        "arg0"
    } else {
        "args"
    };
    let hypotheses = match law.mode {
        LawMode::Total => "allowed",
        LawMode::Conditional => "result allowed computed",
    };
    let _ = writeln!(text, "    intro {argument} {hypotheses}");
    let names = (0..parameters.len())
        .map(|index| format!("arg{index}"))
        .collect::<Vec<_>>();
    match &names[..] {
        [] => text.push_str("    cases args\n"),
        [_] => {}
        _ => {
            let _ = writeln!(text, "    rcases args with ⟨{}⟩", names.join(", "));
        }
    }
    let _ = writeln!(text, "    simp only [{namespace}.pre] at allowed");
    for (index, (ty, name)) in parameters.iter().zip(&names).enumerate() {
        match ty {
            Scalar::Bool => {
                let _ = writeln!(text, "    all_goals cases {name}");
            }
            Scalar::Word => {
                let _ = writeln!(
                    text,
                    "    all_goals have bound{index} := Word.toInt_fits {name}"
                );
                let _ = writeln!(
                    text,
                    "    all_goals simp +ground [{INTEGER_BOUNDS}] at bound{index}"
                );
            }
        }
    }
    text.push_str("    all_goals try simp +ground at allowed\n");
    let simplify = format!(
        "simp +ground (disch := (first | assumption | (simp +ground [{INTEGER_BOUNDS}] <;> omega) | skip)) \
          [{namespace}.run, {namespace}.post, zeo_model, Word.binary, Word.neg, \
          Word.finish_of_fits, Word.toInt_ofInt, Word.lt, Word.le, Word.gt, Word.ge]"
    );
    if matches!(law.mode, LawMode::Conditional) {
        // Use computed only when simplification determines the returned value.
        // The final omega step is for the postcondition, with that value substituted.
        let _ = writeln!(
            text,
            "    all_goals ({simplify} at computed <;> subst result)"
        );
    }
    let _ = writeln!(
        text,
        "    all_goals (try {simplify} <;> try (first | assumption | omega))"
    );
    text.push_str("    done\n");
    let _ = writeln!(text, "  | fail \"{SEARCH_EXHAUSTED}\"");
    text
}
