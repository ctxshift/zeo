//! Live declaration queries backed by source-only checking and observed call targets.

use super::graph::{Declaration, Destination, Inspection, Locations, Module, Span, Symbol, Target};
use super::run_checked;
use crate::{diagnostics, project::Source, syntax};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::io::{self, Write};

/// Wire version shared by the map and show reports.
const SCHEMA_VERSION: u8 = 1;

/// Declaration kinds accepted by the public map filter.
const KINDS: &[&str] = &[
    "function",
    "method",
    "record",
    "enum",
    "interface",
    "schema",
    "constant",
    "static",
    "test",
    "associated_type",
    "associated_constant",
];

/// Largest number of positional arguments accepted by either query.
const MAX_POSITIONALS: usize = 2;

#[derive(Clone, Copy)]
enum Format {
    Human,
    Json,
}

#[derive(Default)]
pub(super) struct Map<'a> {
    public_only: bool,
    kinds: BTreeSet<&'a str>,
    signatures: bool,
}

#[derive(Default)]
pub(super) struct Show {
    body: bool,
    callers: bool,
    callees: bool,
}

/// Selects which declaration metadata to render.
pub(super) enum Request<'a> {
    Map(Map<'a>),
    Show { symbol: &'a str, options: Show },
}

enum Selection<'a> {
    Help,
    Query {
        request: Request<'a>,
        format: Format,
        check_args: Vec<OsString>,
    },
}

/// Identifies flags whose following argument belongs to the query rather than the diagnostic scan.
pub(crate) fn option_takes_value(command: &str, flag: &str) -> bool {
    matches!(
        flag,
        "--format" | "--target" | "--native-target" | "--platform" | "--package-cache"
    ) || (command == "map" && flag == "--kind")
        || (command == "show" && flag == "--symbol")
}

fn parse<'a>(command: &str, args: &'a [OsString]) -> Result<Selection<'a>, diagnostics::Failure> {
    let mut map = Map::default();
    let mut show = Show::default();
    let mut symbol = None;
    let mut format = None;
    let mut help = false;
    let mut has_diagnostics = false;
    let mut positionals = Vec::with_capacity(MAX_POSITIONALS);
    let mut check_args = Vec::new();
    let mut args = args
        .iter()
        .map(|arg| arg.to_str().ok_or("could not read argument as UTF-8"));
    while let Some(arg) = args.next().transpose()? {
        let value = if option_takes_value(command, arg) || arg == "--diagnostic-format" {
            Some(
                args.next()
                    .transpose()?
                    .filter(|value| !value.is_empty())
                    .ok_or("missing option value")?,
            )
        } else {
            None
        };
        if let Some(value) = value
            .filter(|_| arg == "--format")
            .or_else(|| arg.strip_prefix("--format="))
        {
            if format.is_some() {
                return Err("--format may only be specified once".into());
            }
            format = Some(match value {
                "human" => Format::Human,
                "json" => Format::Json,
                _ => return Err("expected query format human or json".into()),
            });
            continue;
        }
        match (arg, value) {
            ("--help" | "-h", None) => help = true,
            ("--diagnostic-format", Some(_)) => has_diagnostics = true,
            (arg, None) if arg.starts_with("--diagnostic-format=") => has_diagnostics = true,
            ("--kind", Some(value)) => {
                for kind in value.split(',') {
                    if !KINDS.contains(&kind) {
                        return Err(format!("unknown declaration kind '{kind}'").into());
                    }
                    map.kinds.insert(kind);
                }
            }
            ("--symbol", Some(value)) => {
                if symbol.replace(value).is_some() {
                    return Err("--symbol may only be specified once".into());
                }
            }
            ("--target" | "--native-target" | "--platform" | "--package-cache", Some(value)) => {
                check_args.extend([arg.into(), value.into()]);
            }
            ("--locked" | "--single-threaded", None) => check_args.push(arg.into()),
            ("--pub", None) if command == "map" => map.public_only = true,
            ("--sig", None) if command == "map" => map.signatures = true,
            ("--body", None) if command == "show" => show.body = true,
            ("--callers", None) if command == "show" => show.callers = true,
            ("--callees", None) if command == "show" => show.callees = true,
            (option, _) if option.starts_with('-') => {
                return Err(format!("unknown {command} option '{option}'").into());
            }
            (positional, _) => {
                if positionals.len() == MAX_POSITIONALS {
                    return Err("too many positional arguments".into());
                }
                positionals.push(positional);
            }
        }
    }
    if help {
        return if has_diagnostics {
            Err("--diagnostic-format is not supported with help".into())
        } else {
            Ok(Selection::Help)
        };
    }
    let (source, request) = if command == "map" {
        let source = match positionals.as_slice() {
            [] => None,
            [source] => Some(*source),
            _ => return Err("too many positional arguments".into()),
        };
        (source, Request::Map(map))
    } else {
        let (source, symbol) = match (positionals.as_slice(), symbol) {
            ([], Some(symbol)) => (None, symbol),
            ([symbol], None) => (None, *symbol),
            ([source], Some(symbol)) => (Some(*source), symbol),
            ([source, symbol], None) => (Some(*source), *symbol),
            ([], None) => return Err("expected a symbol; run 'zeo show --help' for usage".into()),
            _ => return Err("too many positional arguments".into()),
        };
        (
            source,
            Request::Show {
                symbol,
                options: show,
            },
        )
    };
    if let Some(source) = source {
        check_args.push(source.into());
    }
    Ok(Selection::Query {
        request,
        format: format.unwrap_or(Format::Human),
        check_args,
    })
}

/// Runs a live query or prints its command help using fallible stdout.
pub(crate) fn run(
    command: &str,
    args: &[OsString],
    diagnostic_format: diagnostics::Format,
    help: impl FnOnce() -> String,
) -> Result<(), diagnostics::Failure> {
    let mut stdout = io::stdout().lock();
    let result = match parse(command, args)? {
        Selection::Help => writeln!(stdout, "{}", help()),
        Selection::Query {
            request,
            format,
            check_args,
        } => {
            let graph = run_checked("check", &check_args, diagnostic_format, Some(&request))?
                .ok_or("checked query did not produce a graph")?;
            match &request {
                Request::Map(options) => write_map(&graph, options, format, &mut stdout),
                Request::Show { symbol, options } => {
                    write_show(&graph, symbol, options, format, &mut stdout)?
                }
            }
        }
    };
    match result.and_then(|()| stdout.flush()) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(format!("could not write code query: {error}").into()),
    }
}

/// Query-only declaration data. The checked graph wire format omits these fields.
pub(super) struct Details {
    qualified_name: String,
    visibility: &'static str,
    decl_span: Span,
    signature: String,
    body: Option<String>,
}

impl Details {
    pub(super) fn new(
        request: &Request<'_>,
        source: &Source,
        location: &Locations,
        decl: &Declaration<'_>,
    ) -> Option<Self> {
        let range = source.unit.declaration_ranges.get(&decl.token.offset)?;
        let declaration = source.text.get(range.clone())?;
        let qualified_name = match decl.owner {
            Some(owner) => format!("{}.{}", signature_text(owner, Header::Whole), decl.name),
            None => decl.name.to_owned(),
        };
        let visibility = match decl.visibility {
            syntax::Visibility::Public => "pub",
            syntax::Visibility::Private | syntax::Visibility::Module => "private",
        };
        let body = match request {
            Request::Show { symbol, options }
                if options.body
                    && matches_name(
                        symbol,
                        module_path(&source.module),
                        decl.name,
                        &qualified_name,
                    ) =>
            {
                Some(declaration.to_owned())
            }
            Request::Map(_) | Request::Show { .. } => None,
        };
        Some(Self {
            qualified_name,
            visibility,
            decl_span: location.span(range.start, range.end),
            signature: signature_text(declaration, Header::Declaration),
            body,
        })
    }
}

#[derive(Clone, Copy)]
enum Header {
    Declaration,
    Whole,
}

fn signature_text(source: &str, header: Header) -> String {
    let Ok(tokens) = syntax::lex(source) else {
        return source.trim().to_owned();
    };
    let stop_at_delimiter = match header {
        Header::Declaration => true,
        Header::Whole => false,
    };
    let mut result = String::new();
    let mut end = 0;
    let mut depth = 0;
    for token in tokens {
        if stop_at_delimiter {
            match token.text.as_str() {
                "(" | "[" => depth += 1,
                ")" | "]" => depth -= 1,
                "{" | "=" | ";" if depth == 0 => {
                    append_gap(&mut result, &source[end..token.offset]);
                    break;
                }
                _ => {}
            }
        }
        append_gap(&mut result, &source[end..token.offset]);
        result.push_str(&source[token.offset..token.end]);
        end = token.end;
    }
    result.truncate(result.trim_end_matches(' ').len());
    result
}

fn append_gap(output: &mut String, gap: &str) {
    // The lexer leaves only trivia between tokens. Copy literal tokens verbatim.
    let mut space = false;
    for ch in gap.chars() {
        if ch.is_ascii_whitespace() {
            space = true;
        } else {
            if space && !output.is_empty() {
                output.push(' ');
            }
            space = false;
            output.push(ch);
        }
    }
    if space && !output.is_empty() {
        output.push(' ');
    }
}

fn module_path(id: &str) -> &str {
    id.rsplit_once(':').map_or(id, |(_, path)| path)
}

fn qualified_match(query: &str, module: &str, qualified: &str) -> bool {
    !module.is_empty()
        && query
            .strip_prefix(module)
            .and_then(|rest| rest.strip_prefix('.'))
            == Some(qualified)
}

fn matches_name(query: &str, module: &str, name: &str, qualified: &str) -> bool {
    query == name || query == qualified || qualified_match(query, module, qualified)
}

#[derive(Serialize)]
struct MapSymbol<'a> {
    #[serde(flatten)]
    symbol: &'a Symbol,
    qualified_name: &'a str,
    visibility: &'a str,
    signature: &'a str,
}

impl<'a> MapSymbol<'a> {
    fn new(symbol: &'a Symbol, details: &'a Details) -> Self {
        Self {
            symbol,
            qualified_name: &details.qualified_name,
            visibility: details.visibility,
            signature: &details.signature,
        }
    }
}

fn ordered_symbols(target: &Target) -> Vec<(&Symbol, &Details)> {
    let mut symbols: Vec<_> = target
        .symbols
        .iter()
        .filter_map(|symbol| Some((symbol, symbol.details.as_ref()?)))
        .collect();
    symbols.sort_by(|(a, a_details), (b, b_details)| {
        (
            module_path(&a.module),
            &a.module,
            &a.span,
            &a_details.qualified_name,
        )
            .cmp(&(
                module_path(&b.module),
                &b.module,
                &b.span,
                &b_details.qualified_name,
            ))
    });
    symbols
}

fn write_map(
    graph: &Inspection<'_>,
    options: &Map<'_>,
    format: Format,
    output: &mut impl Write,
) -> io::Result<()> {
    #[derive(Serialize)]
    struct MapTarget<'a> {
        name: Option<&'a str>,
        entry: &'a str,
        modules: Vec<&'a Module>,
        symbols: Vec<MapSymbol<'a>>,
    }

    #[derive(Serialize)]
    struct Report<'a> {
        schema_version: u8,
        targets: Vec<MapTarget<'a>>,
    }

    let mut targets = Vec::new();
    for target in &graph.targets {
        let symbols = ordered_symbols(target)
            .into_iter()
            .filter(|(symbol, details)| {
                (!options.public_only || details.visibility == "pub")
                    && (options.kinds.is_empty() || options.kinds.contains(symbol.kind))
            })
            .map(|(symbol, details)| MapSymbol::new(symbol, details))
            .collect();
        let mut modules: Vec<_> = target
            .modules
            .iter()
            .filter(|module| !module.files.is_empty())
            .collect();
        modules.sort_by_key(|module| (&module.path, &module.id));
        targets.push(MapTarget {
            name: target.name.as_deref(),
            entry: &target.entry,
            modules,
            symbols,
        });
    }
    match format {
        Format::Json => write_json(
            output,
            &Report {
                schema_version: SCHEMA_VERSION,
                targets,
            },
        ),
        Format::Human => {
            for target in targets {
                let mut symbols = target.symbols.into_iter().peekable();
                for module in target.modules {
                    let files = module
                        .files
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", ");
                    writeln!(output, "module {} ({files})", module.path)?;
                    while symbols
                        .peek()
                        .is_some_and(|row| row.symbol.module == module.id)
                    {
                        if let Some(row) = symbols.next() {
                            write!(
                                output,
                                "  {}:{}  {} {} {}",
                                row.symbol.span.file,
                                row.symbol.span.line,
                                row.visibility,
                                row.symbol.kind,
                                row.qualified_name
                            )?;
                            if options.signatures {
                                write!(output, "  | {}", row.signature)?;
                            }
                            writeln!(output)?;
                        }
                    }
                }
            }
            Ok(())
        }
    }
}

#[derive(Serialize)]
struct Caller<'a> {
    module: &'a str,
    caller: &'a str,
    callee: &'a str,
    span: &'a Span,
}

#[derive(Serialize)]
struct Callee<'a> {
    #[serde(flatten)]
    destination: &'a Destination,
    call_span: &'a Span,
}

#[derive(Serialize)]
struct Match<'a> {
    target: Option<&'a str>,
    #[serde(flatten)]
    declaration: MapSymbol<'a>,
    decl_span: &'a Span,
    body: Option<&'a str>,
    callers: Vec<Caller<'a>>,
    callees: Vec<Callee<'a>>,
}

fn write_show(
    graph: &Inspection<'_>,
    symbol: &str,
    options: &Show,
    format: Format,
    output: &mut impl Write,
) -> Result<io::Result<()>, diagnostics::Failure> {
    #[derive(Serialize)]
    struct Report<'a> {
        schema_version: u8,
        query: &'a str,
        matches: Vec<Match<'a>>,
    }

    let mut matches = Vec::new();
    for target in &graph.targets {
        let names: HashMap<_, _> = target
            .symbols
            .iter()
            .filter_map(|symbol| {
                Some((
                    (&symbol.module, &symbol.span),
                    symbol.details.as_ref()?.qualified_name.as_str(),
                ))
            })
            .collect();
        for (row, details) in ordered_symbols(target) {
            if !matches_name(
                symbol,
                module_path(&row.module),
                &row.name,
                &details.qualified_name,
            ) {
                continue;
            }
            let mut callers = Vec::new();
            let mut callees = Vec::new();
            if options.callers || options.callees {
                for call in &target.calls {
                    let destinations = call.target.iter().chain(&call.candidates);
                    if options.callers
                        && destinations.clone().any(|destination| {
                            destination.module == row.module
                                && destination.span.as_ref() == Some(&row.span)
                        })
                        && let Some(caller) = names.get(&(&call.module, &call.caller))
                    {
                        callers.push(Caller {
                            module: &call.module,
                            caller,
                            callee: &call.callee,
                            span: &call.span,
                        });
                    }
                    if options.callees && call.module == row.module && call.caller == row.span {
                        callees.extend(destinations.map(|destination| Callee {
                            destination,
                            call_span: &call.span,
                        }));
                    }
                }
            }
            matches.push(Match {
                target: target.name.as_deref(),
                declaration: MapSymbol::new(row, details),
                decl_span: &details.decl_span,
                body: details.body.as_deref(),
                callers,
                callees,
            });
        }
    }
    if matches.is_empty() {
        return Err(
            format!("symbol '{symbol}' not found; run 'zeo map' to list declarations").into(),
        );
    }
    Ok(match format {
        Format::Json => write_json(
            output,
            &Report {
                schema_version: SCHEMA_VERSION,
                query: symbol,
                matches,
            },
        ),
        Format::Human => write_matches(output, options, &matches),
    })
}

fn write_matches(output: &mut impl Write, options: &Show, matches: &[Match<'_>]) -> io::Result<()> {
    for row in matches {
        let declaration = &row.declaration;
        let symbol = declaration.symbol;
        writeln!(
            output,
            "{} {} {}",
            declaration.visibility, symbol.kind, declaration.qualified_name
        )?;
        writeln!(output, "module: {}", module_path(&symbol.module))?;
        writeln!(
            output,
            "location: {}:{}-{}",
            row.decl_span.file, row.decl_span.line, row.decl_span.end_line
        )?;
        writeln!(output, "signature: {}", declaration.signature)?;
        if let Some((boundary, link_name)) = symbol.boundary.zip(symbol.link_name.as_deref()) {
            writeln!(output, "boundary: {boundary} ({link_name})")?;
        }
        if let Some(body) = row.body {
            writeln!(output, "body:\n{body}")?;
        }
        if options.callers {
            writeln!(output, "callers:")?;
            for call in &row.callers {
                writeln!(
                    output,
                    "  {}:{}  {}",
                    call.span.file, call.span.line, call.caller
                )?;
            }
        }
        if options.callees {
            writeln!(output, "callees:")?;
            for call in &row.callees {
                let module = module_path(&call.destination.module);
                let separator = if module.is_empty() { "" } else { "." };
                writeln!(
                    output,
                    "  {}:{}  {module}{separator}{}",
                    call.call_span.file, call.call_span.line, call.destination.name
                )?;
            }
        }
    }
    Ok(())
}

fn write_json(output: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *output, value)?;
    writeln!(output)
}
