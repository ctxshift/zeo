use super::spec::command_help;
use crate::diagnostics::{
    Failure,
    catalog::{self, DiagnosticDoc},
};
use serde::Serialize;
use std::ffi::OsString;
use std::io::{self, Write};

/// The self-hosted process adapter reads at most this many UTF-8 bytes per argument.
const ARGUMENT_CAPACITY: usize = 4096;

/// Identifies the layout of the catalog and explanation JSON reports.
const SCHEMA_VERSION: u8 = 1;

/// Exit status for a help request combined with an unsupported option.
const USAGE_ERROR: i32 = 2;

#[derive(Clone, Copy)]
enum Format {
    Human,
    Json,
}

enum Selection<'a> {
    Help,
    List,
    Code(&'a str),
}

fn read_arg(arg: &OsString) -> Result<&str, Failure> {
    arg.to_str()
        .filter(|arg| arg.len() <= ARGUMENT_CAPACITY)
        .ok_or_else(|| "could not read argument as UTF-8 within the argument size limit".into())
}

fn is_help(arg: &str) -> bool {
    matches!(arg, "--help" | "-h")
}

fn is_diagnostic_format(arg: &str) -> bool {
    arg == "--diagnostic-format" || arg.starts_with("--diagnostic-format=")
}

fn parse<'a>(args: &[&'a str]) -> Result<(Selection<'a>, Format), Failure> {
    let mut code = None;
    let mut list = false;
    let mut format = None;
    let mut help = false;
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        let value = if arg == "--format" {
            Some(
                args.next()
                    .filter(|value| !value.starts_with('-'))
                    .ok_or("--format requires a value")?,
            )
        } else {
            arg.strip_prefix("--format=")
        };
        if let Some(value) = value {
            if format.is_some() {
                return Err("--format may only be specified once".into());
            }
            format = Some(match value {
                "human" => Format::Human,
                "json" => Format::Json,
                _ => return Err("expected explain format human or json".into()),
            });
        } else if is_help(arg) {
            help = true;
        } else if arg == "--list" {
            if list {
                return Err("--list may only be specified once".into());
            }
            list = true;
        } else if arg.starts_with('-') {
            return Err(format!("unknown explain option '{arg}'").into());
        } else if code.replace(arg).is_some() {
            return Err("expected at most one diagnostic code".into());
        }
    }
    let selection = match (list, code) {
        (true, Some(_)) => return Err("expected a diagnostic code or --list".into()),
        _ if help => Selection::Help,
        (true, None) => Selection::List,
        (false, Some(code)) => Selection::Code(code),
        (false, None) => return Err("expected a diagnostic code or --list".into()),
    };
    Ok((selection, format.unwrap_or(Format::Human)))
}

pub(super) fn run(args: &[OsString]) -> Result<(), Failure> {
    let args: Vec<&str> = args.iter().map(read_arg).collect::<Result<_, _>>()?;
    if args.iter().copied().any(is_help) && args.iter().copied().any(is_diagnostic_format) {
        eprintln!("error: --diagnostic-format is not supported by explain");
        std::process::exit(USAGE_ERROR);
    }
    let (selection, format) = parse(&args)?;
    let mut stdout = io::stdout().lock();
    let result = match selection {
        Selection::Help => writeln!(stdout, "{}", command_help("explain")),
        Selection::List => write_list(&mut stdout, format),
        Selection::Code(input) => {
            let entry = catalog::lookup(input).ok_or_else(|| {
                format!("unknown diagnostic code '{input}'; run 'zeo explain --list'")
            })?;
            write_entry(&mut stdout, format, entry)
        }
    };
    match result.and_then(|()| stdout.flush()) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(format!("could not write explain output: {error}").into()),
    }
}

#[derive(Serialize)]
struct IndexEntry {
    code: &'static str,
    severity: &'static str,
    category: &'static str,
    title: &'static str,
    summary: &'static str,
}

#[derive(Serialize)]
struct Index {
    schema_version: u8,
    codes: Vec<IndexEntry>,
}

#[derive(Serialize)]
struct Explanation {
    schema_version: u8,
    #[serde(flatten)]
    entry: &'static DiagnosticDoc,
}

fn write_json(out: &mut impl Write, report: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *out, report).map_err(io::Error::from)?;
    out.write_all(b"\n")
}

fn write_list(out: &mut impl Write, format: Format) -> io::Result<()> {
    match format {
        Format::Human => {
            for entry in catalog::all() {
                writeln!(out, "{} - {}. {}", entry.code, entry.title, entry.summary)?;
            }
            Ok(())
        }
        Format::Json => write_json(
            out,
            &Index {
                schema_version: SCHEMA_VERSION,
                codes: catalog::all()
                    .iter()
                    .map(|entry| IndexEntry {
                        code: entry.code,
                        severity: entry.severity,
                        category: entry.category,
                        title: entry.title,
                        summary: entry.summary,
                    })
                    .collect(),
            },
        ),
    }
}

fn write_entry(
    out: &mut impl Write,
    format: Format,
    entry: &'static DiagnosticDoc,
) -> io::Result<()> {
    match format {
        Format::Human => {
            writeln!(
                out,
                "{} - {} ({}, {})",
                entry.code, entry.title, entry.severity, entry.category
            )?;
            writeln!(out, "\n{}", entry.summary)?;
            for (heading, items) in [
                ("Common causes", entry.common_causes),
                ("Safe fixes", entry.safe_fixes),
            ] {
                writeln!(out, "\n{heading}:")?;
                for item in items {
                    writeln!(out, "  - {item}")?;
                }
            }
            writeln!(
                out,
                "\nBefore:\n{}\n\nAfter:\n{}",
                entry.example_bad, entry.example_good
            )
        }
        Format::Json => write_json(
            out,
            &Explanation {
                schema_version: SCHEMA_VERSION,
                entry,
            },
        ),
    }
}
