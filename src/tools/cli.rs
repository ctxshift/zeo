mod args;
mod driver;

use crate::metrics;

pub(crate) use driver::build_test;

pub(crate) fn main() {
    if std::env::args_os().any(|arg| arg == "--timings") {
        metrics::enable();
    }
    let result = driver::run();
    metrics::finish(if result.is_ok() {
        metrics::Outcome::Success
    } else {
        metrics::Outcome::Failure
    });
    if let Err(failure) = result {
        if json_diagnostics() {
            eprintln!(
                "{}",
                serde_json::to_string(&failure).expect("diagnostic serialization")
            );
        } else {
            eprintln!("{}", failure.render());
        }
        std::process::exit(1);
    }
}

fn json_diagnostics() -> bool {
    std::env::args_os()
        .rev()
        .find(|arg| arg == "--diagnostic-format=json" || arg == "--diagnostic-format=human")
        .is_some_and(|arg| arg == "--diagnostic-format=json")
}
