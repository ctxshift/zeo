#![allow(dead_code, unused_imports)]

// This binary is copied into the archived seed workspace. The syntax modules
// and diagnostics below come from that archive.
#[path = "../diagnostics.rs"]
mod diagnostics;
#[path = "../frontend/syntax/mod.rs"]
mod syntax;

mod check {
    // Syntax can store a resolved type after checking. The parser never
    // constructs that variant, so the syntax-only oracle needs no checker.
    pub type Type = ();
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::path::PathBuf::from(std::env::args_os().nth(1).ok_or("missing source path")?);
    let input = std::fs::read_to_string(&path)?;
    let (unit, problems) = syntax::parse_recover(&input);
    let errors: Vec<_> = problems
        .into_iter()
        .map(|problem| {
            let (start, end) = problem.oracle_span();
            (start, end, problem.message)
        })
        .collect();
    let declarations = syntax::ORACLE_DECLARATIONS.take();
    serde_json::to_writer(
        std::io::stdout().lock(),
        &serde_json::json!({"unit": unit, "errors": errors, "declarations": declarations}),
    )?;
    Ok(())
}
