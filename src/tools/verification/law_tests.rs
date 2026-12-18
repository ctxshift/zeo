use super::*;
use std::fs;

const DEMO: &str = include_str!("../../../verification/lean/tests/law-inputs/demo.toml");
const SOURCE: &str = include_str!("../../../verification/lean/tests/law-inputs/input.zeo");
const DEMO_FILES: &str = "verification/lean/tests/law-inputs";
const FIXTURES: &str = "target/lean-law-tests";

fn generate(text: &str, laws: &str) -> Result<LawExport, Failure> {
    let laws = Laws::parse(laws)?;
    let (project, program) = source(text);
    export_laws(&project, &program, &laws, OPTIONS)
}

#[test]
fn validates_law_toml_and_portable_names() {
    for (law, expected) in [
        (
            DEMO.replace("schema = 1", "schema = 2"),
            "unsupported law schema",
        ),
        ("schema = 1\nlaw = []".into(), "at least one"),
        (format!("unexpected = true\n{DEMO}"), "unknown field"),
        (
            DEMO.replace("[[law]]", "[[law]]\nextra = true"),
            "unknown field",
        ),
        (
            DEMO.replace("name = \"x\"", "name = \"x\", extra = 1"),
            "unknown field",
        ),
        (DEMO.replace("\"total\"", "\"partial\""), "unknown variant"),
        (
            DEMO.replace("id = \"bump\"", "id = \"Bump\""),
            "invalid law ID",
        ),
        (
            DEMO.replace("id = \"bump\"", "id = \"bump.witness\""),
            "invalid law ID",
        ),
        (
            DEMO.replace("input.zeo", "../input.zeo"),
            "logical source path",
        ),
        (
            DEMO.replace("input.zeo", "C:/input.zeo"),
            "logical source path",
        ),
        (
            DEMO.replace("input.zeo", "/input.zeo"),
            "logical source path",
        ),
        (
            DEMO.replace("input.zeo", "C:input.zeo"),
            "logical source path",
        ),
        (
            DEMO.replace("name = \"x\"", "name = \"x)\""),
            "argument name",
        ),
        (
            DEMO.replace("name = \"x\"", "name = \"result\""),
            "reserved argument name",
        ),
        (
            DEMO.replace("name = \"right\"", "name = \"left\""),
            "duplicate argument",
        ),
        (
            DEMO.replace("id = \"choice\"", "id = \"bump\""),
            "duplicate law ID",
        ),
        (DEMO.replace("toInt x < 127", "  "), "contain a Lean term"),
    ] {
        let error = Laws::parse(&law).unwrap_err().render();
        assert!(error.contains(expected), "expected {expected:?} in {error}");
    }
}

#[test]
fn resolves_law_roots_and_complete_signatures_without_lean() {
    for (law, expected) in [
        (
            DEMO.replace("function = \"bump\"", "function = \"absent\""),
            "absent",
        ),
        (
            DEMO.replace("{ name = \"x\", type = \"i8\" }", ""),
            "has 1 parameters",
        ),
        (
            DEMO.replace("type = \"i8\"", "type = \"u8\""),
            "parameter 1 (x)",
        ),
        (
            DEMO.replace("result = \"i8\"", "result = \"u8\""),
            "signature result",
        ),
        (
            DEMO.replace("input.zeo#Choice", "unknown.zeo#Choice"),
            "checked type \"input.zeo#Choice\"",
        ),
    ] {
        let error = generate(SOURCE, &law).err().unwrap().render();
        assert!(error.contains(expected), "expected {expected:?} in {error}");
    }
    let export = generate(SOURCE, DEMO).unwrap();
    let model = &export.implementation.model;
    let obligations = &export.obligations;
    assert_eq!(export.implementation.manifest.state, "exported");
    assert_eq!(export.laws().len(), 4);
    assert!(!model.contains("ZeoProofs"));
    assert!(!obligations.contains("ZeoProofs"));
    for law in export.laws() {
        let root = export
            .implementation
            .manifest
            .function(&law.selector)
            .unwrap();
        assert!(obligations.contains(&format!("_root_.{}", root.lean_name)));
        assert!(obligations.contains(&law.proposition));
        assert!(obligations.contains(&law.witness_proposition));
    }
}

#[test]
fn resolves_canonical_package_sources_and_types() {
    let (workspace, _scratch) = directory();
    let cache = workspace.join("packages");
    let package_header = |name: &str| {
        format!(
            "manifest-version = 1\n[package]\nname = '{name}'\nversion = '1.0.0'\nsource-root = 'src'\n"
        )
    };
    let root = workspace.join("demo");
    let editable = workspace.join("local");
    let published = cache.join("testing/codec/1.0.0");
    fs::create_dir_all(root.join("src/app")).unwrap();
    fs::write(
        root.join("package.toml"),
        format!(
            "{}[targets.app]\nkind = 'executable'\nroot-module = 'app'\n\
             [dependencies]\nlocal = {{ path = '../local' }}\n\
             remote = {{ registry = 'testing', package = 'codec', version = '1.0.0' }}\n",
            package_header("demo")
        ),
    )
    .unwrap();
    fs::write(
        root.join("src/app/input.zeo"),
        "use local; use remote;\n\
         fn select(left: local.Value, right: remote.Value) -> local.Value { return local.keep(left); }\n\
         fn main() -> i32 { return 0; }",
    )
    .unwrap();
    for (directory, name) in [(&editable, "local"), (&published, "codec")] {
        fs::create_dir_all(directory.join("src")).unwrap();
        fs::write(directory.join("package.toml"), package_header(name)).unwrap();
        fs::write(
            directory.join("src/input.zeo"),
            "pub struct Value { pub number: i8 } pub fn keep(value: Value) -> Value { return value; }",
        )
        .unwrap();
    }
    let manifest = root.join("package.toml");
    crate::packages::Graph::load(&manifest, &cache, true, false).unwrap();
    let graph = crate::packages::Graph::load(&manifest, &cache, false, true).unwrap();
    let project = Project::load_input(
        crate::project::Input::Target(&graph, "app"),
        crate::comptime::config::Settings::default(),
        None,
        None,
    )
    .unwrap_or_else(|error| panic!("{}", error.render()));
    let program = check::check(&project).unwrap_or_else(|error| panic!("{}", error.render()));
    let root = format!(
        "{}:app/input.zeo",
        crate::identity::editable_package("demo", ".")
    );
    let local = format!(
        "{}:/input.zeo",
        crate::identity::editable_package("local", "../local")
    );
    let remote = format!(
        "{}:/input.zeo",
        crate::identity::published_package("codec", "testing", "1.0.0")
    );
    let toml = format!(
        "schema = 1\n\n[[law]]\nid = 'select'\nsource = '{root}'\nfunction = 'select'\n\
         parameters = [{{ name = 'left', type = '{local}#Value' }}, {{ name = 'right', type = '{remote}#Value' }}]\n\
         result = '{local}#Value'\nmode = 'total'\nrequires = 'True'\nensures = 'result = left'\n\n\
         [[law]]\nid = 'keep_local'\nsource = '{local}'\nfunction = 'keep'\n\
         parameters = [{{ name = 'value', type = '{local}#Value' }}]\n\
         result = '{local}#Value'\nmode = 'total'\nrequires = 'True'\nensures = 'result = value'\n\n\
         [[law]]\nid = 'keep_remote'\nsource = '{remote}'\nfunction = 'keep'\n\
         parameters = [{{ name = 'value', type = '{remote}#Value' }}]\n\
         result = '{remote}#Value'\nmode = 'total'\nrequires = 'True'\nensures = 'result = value'\n",
    );
    let run = |text| export_laws(&project, &program, &Laws::parse(text)?, OPTIONS);
    let export = run(&toml).unwrap_or_else(|error| panic!("{}", error.render()));
    let manifest = &export.implementation.manifest;
    assert!(manifest.roots.contains(&Selector::new(&root, "select")));
    assert!(manifest.roots.contains(&Selector::new(&local, "keep")));
    assert!(manifest.roots.contains(&Selector::new(&remote, "keep")));
    let error = run(&toml.replace(&root, "app/input.zeo"))
        .err()
        .unwrap()
        .render();
    assert!(
        error.contains("no Zeo declaration matches app/input.zeo#select"),
        "{error}"
    );
    let traversal = toml.replace(&root, &root.replace("app/", "../"));
    assert!(
        Laws::parse(&traversal)
            .unwrap_err()
            .render()
            .contains("logical source path")
    );
}

fn export_choice(project: &Project, program: &Program, logical: &str) -> Result<(), Failure> {
    let demo = DEMO.split("\n[[law]]").nth(2).unwrap().trim_end();
    let laws = Laws::parse(&format!("schema = 1\n[[law]]{demo}").replace("input.zeo", logical))?;
    let export = export_laws(project, program, &laws, OPTIONS)?;
    let selector = Selector::new(logical, "choose");
    let manifest = &export.implementation.manifest;
    assert_eq!(manifest.roots, std::slice::from_ref(&selector));
    let function = manifest.function(&selector).unwrap();
    let choice = format!("{logical}#Choice");
    assert_eq!(function.parameters[1].ty.zeo, choice);
    assert_eq!(function.parameters[2].ty.zeo, choice);
    assert_eq!(function.result.zeo, choice);
    Ok(())
}

#[test]
fn resolves_hash_in_standalone_source_and_type() {
    let (directory, _scratch) = directory();
    let input = directory.join("in#put.zeo");
    fs::write(
        &input,
        format!("{SOURCE}\nfn main() -> i32 {{ return 0; }}\n"),
    )
    .unwrap();
    let (project, program) = checked(&input);
    export_choice(&project, &program, "in#put.zeo")
        .unwrap_or_else(|error| panic!("{}", error.render()));
}

#[test]
fn resolves_package_and_type_identities_with_punctuation() {
    let mut errors = Vec::new();
    for (name, filename) in [
        ("acme/demo", "input.zeo"),
        ("demo", "in#put.zeo"),
        ("acme:demo", "input.zeo"),
        ("a:demo", "input.zeo"),
        ("acme#demo", "input.zeo"),
        ("@demo", "input.zeo"),
        ("acme/demo", "in#put.zeo"),
    ] {
        let (directory, _scratch) = directory();
        let manifest = directory.join("package.toml");
        let module = directory.join("src/app");
        fs::create_dir_all(&module).unwrap();
        fs::write(
            &manifest,
            format!(
                "manifest-version = 1\n[package]\nname = '{name}'\nversion = '1.0.0'\nsource-root = 'src'\n\
                 [targets.app]\nkind = 'executable'\nroot-module = 'app'\n"
            ),
        )
        .unwrap();
        fs::write(
            module.join(filename),
            format!("{SOURCE}\nfn main() -> i32 {{ return 0; }}\n"),
        )
        .unwrap();
        let graph =
            crate::packages::Graph::load(&manifest, &directory.join("packages"), false, false)
                .unwrap();
        let project = Project::load_input(
            crate::project::Input::Target(&graph, "app"),
            crate::comptime::config::Settings::default(),
            None,
            None,
        )
        .unwrap_or_else(|error| panic!("{}", error.render()));
        let program = check::check(&project).unwrap_or_else(|error| panic!("{}", error.render()));
        let logical = format!("{}:app/{filename}", graph.root);
        if let Err(error) = export_choice(&project, &program, &logical) {
            errors.push(format!("{logical}: {}", error.render()));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn rejects_malformed_scoped_package_selectors() {
    let package = crate::identity::editable_package("acme/demo", ".");
    for logical in [
        format!("/{package}:app/input.zeo"),
        format!("C:/{package}:app/input.zeo"),
        format!("{package}:../input.zeo"),
        format!("{package}:app/nested/input.zeo"),
        format!("{}:app/input.zeo", package.replace("acme/", "acme/../")),
        format!("acme/demo@editable:{}:app/input.zeo", "g".repeat(64)),
    ] {
        let error = Laws::parse(&DEMO.replace("input.zeo", &logical))
            .unwrap_err()
            .render();
        assert!(error.contains("logical source path"), "{logical}: {error}");
    }
}

#[test]
fn supplies_each_proof_and_witness_by_portable_filename() {
    let demo = DEMO.split("\n[[law]]").nth(1).unwrap().trim_end();
    let law = format!("schema = 1\n[[law]]{demo}").replace("id = \"bump\"", "id = \"con\"");
    let export = generate(SOURCE, &law).unwrap();
    let (dir, _scratch) = directory();
    let missing = |name| {
        let error = export.proofs(&dir).err().unwrap().render();
        assert!(error.contains(name), "{error}");
    };
    missing("law-con.lean");
    fs::write(dir.join("law-con.lean"), "by\n  exact witness\n").unwrap();
    missing("law-con.witness.lean");
    fs::write(dir.join("law-con.witness.lean"), "  \n").unwrap();
    missing("empty proof law-con.witness.lean");
    fs::write(dir.join("law-con.witness.lean"), "trivial").unwrap();
    let proofs = export.proofs(&dir).unwrap();
    assert_eq!(proofs.inputs[0].text, "by\n  exact witness\n");
    assert!(
        proofs
            .lean
            .contains("theorem ZeoProofs.law_con.property : _root_.ZeoLaws.law_con.property")
    );
}

#[test]
#[ignore = "writes generated law modules for the opt-in pinned Lean checks"]
fn generate_law_models() {
    let changed = SOURCE.replace("x + 1", "x + 2");
    assert_ne!(
        changed, SOURCE,
        "the changed case must mutate the implementation"
    );
    for (case, source, laws) in [
        ("true", SOURCE.into(), DEMO.into()),
        (
            "false",
            SOURCE.into(),
            DEMO.replace("result = toInt x + 1", "result = toInt x + 2"),
        ),
        ("changed", changed, DEMO.into()),
        (
            "vacuous",
            SOURCE.into(),
            DEMO.replace("requires = \"True\"", "requires = \"False\""),
        ),
        (
            "total-failure",
            SOURCE.into(),
            DEMO.replace("mode = \"conditional\"", "mode = \"total\""),
        ),
        (
            "ill-typed",
            SOURCE.into(),
            DEMO.replace("requires = \"True\"", "requires = \"()\""),
        ),
        (
            "capture",
            SOURCE.into(),
            DEMO.replace("requires = \"True\"", "requires = \"args = ()\""),
        ),
        (
            "clause-trailing",
            SOURCE.into(),
            DEMO.replace(
                "requires = \"True\"",
                "requires = '''True\naxiom extra : False'''",
            ),
        ),
        ("proof-trailing", SOURCE.into(), DEMO.into()),
    ] {
        let export = generate(&source, &laws).unwrap();
        let (proof_dir, _scratch) = directory();
        for law in export.laws() {
            for extension in ["lean", "witness.lean"] {
                let file = format!("law-{}.{extension}", law.id);
                let mut text = fs::read_to_string(Path::new(DEMO_FILES).join(&file)).unwrap();
                if law.id == "done" {
                    if case == "vacuous" && extension == "lean" {
                        text = "by intro _ allowed; cases allowed".into();
                    }
                    if case == "proof-trailing" && extension == "lean" {
                        text.push_str("\naxiom extra : False\n");
                    }
                }
                fs::write(proof_dir.join(file), text).unwrap();
            }
        }
        let proofs = export.proofs(&proof_dir).unwrap();
        let path = Path::new(FIXTURES).join(case);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("Model.lean"), export.implementation.model).unwrap();
        fs::write(path.join("Obligations.lean"), export.obligations).unwrap();
        fs::write(path.join("Proofs.lean"), proofs.lean).unwrap();
    }
}
