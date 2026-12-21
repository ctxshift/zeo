use crate::{check, packages, project};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

thread_local! {
    static SPECIALIZATIONS: RefCell<BTreeMap<String, Value>> = RefCell::default();
    static OWNERSHIP: RefCell<BTreeMap<(usize, usize), &'static str>> = RefCell::default();
    static MOVES: RefCell<BTreeMap<(usize, usize), usize>> = RefCell::default();
    static DECLARATIONS: RefCell<BTreeMap<usize, (usize, usize)>> = RefCell::default();
}

pub(crate) fn record_move(file: usize, start: usize, end: usize) {
    MOVES.with_borrow_mut(|entries| {
        if let Some(previous) = entries.insert((file, start), end) {
            assert_eq!(previous, end);
        }
    });
}

pub(crate) fn record_declaration(name: usize, start: usize, end: usize) {
    DECLARATIONS.with_borrow_mut(|entries| {
        entries.insert(name, (start, end));
    });
}

pub(crate) fn record_ownership(file: usize, offset: usize, operation: &'static str) {
    OWNERSHIP.with_borrow_mut(|entries| {
        entries.insert((file, offset), operation);
    });
}

pub(crate) fn record_specialization(
    module: &str,
    symbol: &str,
    name: &str,
    offset: usize,
    arguments: Vec<Value>,
) {
    let key = project::symbol(&format!("{module}\0{symbol}"));
    SPECIALIZATIONS.with_borrow_mut(|entries| {
        entries.insert(
            key,
            serde_json::json!({"name": name, "offset": offset, "arguments": arguments}),
        );
    });
}

pub fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let input = args.next().ok_or("expected a source or package path")?;
    let input = Path::new(&input);
    let target = args.next();
    if args.next().is_some() {
        return Err("unexpected argument".into());
    }
    let graph;
    let project = if let Some(target) = target {
        graph = packages::Graph::load(input, &input.with_file_name(".zeo-packages"), false, true)?;
        let manifest = &graph.packages[&graph.root].manifest;
        let target = manifest.target(Some(target.to_str().ok_or("target is not UTF-8")?))?;
        let mut project = project::Project::load_input(
            project::Input::Target(&graph, &target.root_module),
            Default::default(),
            None,
            None,
        )
        .map_err(|failure| failure.render())?;
        project.kind = target.kind;
        project
    } else {
        project::Project::load_input(
            project::Input::Source(input),
            Default::default(),
            None,
            None,
        )
        .map_err(|failure| failure.render())?
    };
    let program = check::check(&project).map_err(|failure| failure.render())?;
    let specializations = SPECIALIZATIONS.take();
    let ownership: Vec<_> = OWNERSHIP
        .take()
        .into_iter()
        .map(|((file, offset), operation)| (file, offset, operation))
        .collect();
    let moves: Vec<_> = MOVES
        .take()
        .into_iter()
        .map(|((file, start), end)| (file, start, end))
        .collect();
    let sources: Vec<_> = project
        .sources
        .iter()
        .map(|source| {
            // Observe each original source in isolation. Generic expansion and
            // generated declarations retain name locations but not full extents.
            DECLARATIONS.take();
            let (_, errors) = crate::syntax::parse_recover(&source.text);
            assert!(errors.is_empty(), "checked source failed to reparse");
            serde_json::json!({
                "logical": source.logical.trim_start_matches('/'),
                "extents": DECLARATIONS.take(),
                "names": source.unit.functions.iter()
                    .chain(source.unit.implementations.iter().flat_map(|item| &item.methods))
                    .map(|function| (&function.name.text, function.name.offset))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    serde_json::to_writer(
        std::io::stdout().lock(),
        &serde_json::json!({
            "sources": sources,
            "pointer_bits": project.settings.pointer_bits,
            "program": program,
            "specializations": specializations,
            "ownership": ownership,
            "moves": moves,
        }),
    )?;
    Ok(())
}
