mod args;
mod driver;

use crate::metrics;

pub(crate) fn main() {
    metrics::start(std::env::args_os().any(|arg| arg == "--timings"));
    let result = driver::run();
    metrics::finish(result.is_ok());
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
