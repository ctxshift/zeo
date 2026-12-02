//! Compile a single, in-memory Zeo program to import-free core WebAssembly.

use crate::check::{self, Type};
use crate::codegen::direct_wasm;
use crate::project::Project;
use crate::syntax::{Boundary, Diagnostic};

/// Maximum UTF-8 source size accepted by the playground compiler.
pub const SOURCE_LIMIT: usize = 16 * 1024;

/// Compile a standalone `export C fn run() -> i32` with runtime checks.
///
/// # Errors
///
/// Returns rendered Zeo diagnostics for invalid source or unsupported code.
pub fn compile(source: &str) -> Result<Vec<u8>, String> {
    if source.len() > SOURCE_LIMIT {
        return Err(format!("Source exceeds the {SOURCE_LIMIT}-byte limit."));
    }

    let project = Project::playground(source).map_err(|failure| failure.render())?;
    let program = check::check(&project).map_err(|failure| failure.render())?;
    let entry = program
        .functions
        .iter()
        .find(|function| function.boundary == Some(Boundary::Export) && function.symbol == "run");
    if !entry.is_some_and(|entry| {
        entry.parameters.is_empty() && entry.result == Type::I32 && entry.task.is_none()
    }) {
        return Err(project.sources[0]
            .diagnostic(Diagnostic::new(
                entry.map_or(0, |entry| entry.offset),
                "the playground requires 'export C fn run() -> i32'",
            ))
            .render());
    }
    direct_wasm::emit_playground(&program)
}
