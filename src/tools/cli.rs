mod args;
mod driver;
mod guide;
mod spec;
mod verify;

use crate::metrics;

pub(crate) use driver::build_test;

pub(crate) fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let is_guide = args.first().is_some_and(|arg| arg == "guide");
    if !is_guide && args.iter().any(|arg| arg == "--timings") {
        metrics::enable();
    }
    let result = if args.first().is_some_and(|arg| arg == "verify") {
        verify::run(&args[1..])
    } else {
        driver::run(args)
    };
    metrics::finish(if result.is_ok() {
        metrics::Outcome::Success
    } else {
        metrics::Outcome::Failure
    });
    if let Err(failure) = result {
        if !is_guide && json_diagnostics() {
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
