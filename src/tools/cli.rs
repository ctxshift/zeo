mod args;
mod driver;
mod explain;
mod guide;
mod spec;
mod verify;

use crate::{
    diagnostics::{Failure, Format},
    metrics,
    source_tools::query,
};
use std::ffi::OsString;

pub(crate) use driver::build_test;

pub(crate) fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let command = args.first().and_then(|arg| arg.to_str());
    let format = diagnostic_format(&args);
    if command == Some("verify") && verify::has_formatted_help(&args[1..]) {
        verify::usage_error(
            "--diagnostic-format is not supported with help",
            format.as_ref().copied().unwrap_or_default(),
        );
    }
    let format = format.unwrap_or_else(|failure| {
        Format::Human.write_stderr(&failure);
        std::process::exit(1);
    });
    if !matches!(command, Some("guide" | "explain" | "map" | "show"))
        && args.iter().any(|arg| arg == "--timings")
    {
        metrics::enable();
    }
    let result = match command {
        Some("verify") => verify::run(&args[1..], format),
        Some("guide") => guide::run(&args[1..]),
        Some("explain") => explain::run(&args[1..]),
        Some(command @ ("map" | "show")) => {
            query::run(command, &args[1..], format, || spec::command_help(command))
        }
        _ => driver::run(args, format),
    };
    metrics::finish(if result.is_ok() {
        metrics::Outcome::Success
    } else {
        metrics::Outcome::Failure
    });
    if let Err(failure) = result {
        format.write_stderr(&failure);
        std::process::exit(1);
    }
}

fn diagnostic_format(args: &[OsString]) -> Result<Format, Failure> {
    if let Some(command @ ("check" | "lint" | "build" | "emit-c" | "verify" | "map" | "show")) =
        args.first().and_then(|arg| arg.to_str())
    {
        let mut explicit = None;
        let mut options = args[1..].iter().peekable();
        while let Some(option) = options.next() {
            let Some(option) = option.to_str() else {
                continue;
            };
            if option_takes_value(command, option) {
                let consume = if command == "verify" {
                    options
                        .peek()
                        .and_then(|arg| arg.to_str())
                        .is_some_and(|next| !next.starts_with('-'))
                } else {
                    true
                };
                if consume {
                    options.next();
                }
                continue;
            }
            let value = if option == "--diagnostic-format"
                && matches!(command, "verify" | "map" | "show")
            {
                options
                    .next()
                    .and_then(|arg| arg.to_str())
                    .ok_or("--diagnostic-format requires a value")?
            } else if let Some(value) = option.strip_prefix("--diagnostic-format=") {
                value
            } else {
                continue;
            };
            explicit = Some(match value {
                "human" => Format::Human,
                "compact" => Format::Compact,
                "json" => Format::Json,
                _ => return Err("expected diagnostic format human, compact, or json".into()),
            });
        }
        if let Some(format) = explicit {
            return Ok(format);
        }
    }
    match std::env::var("ZEO_OUTPUT") {
        Err(std::env::VarError::NotPresent) => Ok(Format::Human),
        Ok(value) if value.is_empty() || value.eq_ignore_ascii_case("human") => Ok(Format::Human),
        Ok(value) if value.eq_ignore_ascii_case("compact") => Ok(Format::Compact),
        Ok(value) if value.eq_ignore_ascii_case("json") => Ok(Format::Json),
        _ => Err("expected ZEO_OUTPUT to be human, compact, or json".into()),
    }
}

fn option_takes_value(command: &str, flag: &str) -> bool {
    match command {
        "check" | "lint" => matches!(
            flag,
            "--native-target"
                | "--target-pointer-bits"
                | "--target-atomics"
                | "--platform"
                | "--target"
                | "--package-cache"
        ),
        "verify" => verify::option_takes_value(flag),
        "map" | "show" => query::option_takes_value(command, flag),
        _ => flag == "-o" || args::build_option_takes_value(flag),
    }
}
