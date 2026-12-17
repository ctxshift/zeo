use crate::check::{Expression, ExpressionKind as E, Function, Program, Statement as S, Type};

mod bundled;
mod cancellation;
mod cpu;
mod dynamic;
mod expr;
mod host_os;
mod interior;
mod map;
mod memory;
mod net;
mod region_owners;
mod statics;
mod stmt;
mod sync;
mod tasks;
mod text;
mod types;
mod units;
mod vector;

use units::{Features, collect_statements};
pub use units::{Unit, emit};
pub(crate) use units::{
    emit_type_definitions, equivalent_test_selection, freestanding_import_files,
};

use types::{c_type, signature};

const GENERATED_LINE: &str = "#line 1 \"<zeo-generated>\"\n";

struct Emitter<'a> {
    program: &'a Program,
    current_function: Option<&'a Function>,
    output: String,
    next: usize,
    mapping: String,
    source_mapping: Option<&'a units::SourceMapping>,
    report_panic_source: bool,
    runtime_checks: bool,
    float_mode: crate::config::FloatMode,
    strict_float_boundaries: bool,
    program_uses_heap_text: bool,
    inlined_callees: std::collections::BTreeSet<usize>,
    task_state: Option<tasks::State>,
    threaded_dispatch: Vec<stmt::ThreadedDispatch>,
    inner_loop_depth: usize,
}
