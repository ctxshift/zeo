use super::spec::{COMMAND_SPECS, CommandSpec, append_command_summaries, command_help};
use crate::{diagnostics::Failure, editor_surface};
use serde::Serialize;
use std::io::{self, Write as _};
use std::{ffi::OsString, fmt::Write as _};

/// Limit the overview and each focused card to 4 KiB for a bounded agent or terminal read.
/// The topic index and library references can grow with the available material.
const CARD_MAX_BYTES: usize = 4096;

/// Identifies the JSON report layout so consumers can detect a compatibility change.
const SCHEMA_VERSION: u8 = 1;

#[derive(Serialize)]
struct Topic {
    name: &'static str,
    title: &'static str,
    summary: &'static str,
    #[serde(skip)]
    intro: &'static str,
}

const TOPICS: &[Topic] = &[
    Topic {
        name: "overview",
        title: "Zeo overview",
        summary: "Core language rules, a minimal package, and command summaries.",
        intro: r#"Zeo is a systems programming language with linear ownership, checked arithmetic,
and explicit control over memory and errors. There is no garbage collector or
exception mechanism.

Transfer an owned resource with `move`. Schedule cleanup with `defer` and
failure-only cleanup with `errdefer`. Borrow with `&` or `&mut`. Use `Result`
for fallible operations, `Option` for absence, and `try` to propagate errors.
Use explicit numeric conversions and test the conversion outcome where needed.

package.toml

```toml
manifest-version = 1

[package]
name = "guide-example"
version = "0.1.0"
source-root = "src"

[targets.app]
kind = "executable"
root-module = "app"
```

src/app/main.zeo

```zeo
fn twice(value: i32) -> i32 {
    return value * 2;
}

fn main() -> i32 {
    return 0;
}

test "twice doubles an integer" {
    if twice(21) != 42 {
        return Result.Err(1);
    }
    return Result.Ok;
}
```

Run `zeo check` to typecheck and `zeo test` to build and run the named test.
This package has no dependencies. Running the test requires a native C compiler.
Use `zeo guide list` for the topic index, `zeo guide core` for language and Core
references, and `zeo guide std` for hosted Standard Library modules.

Commands:
"#,
    },
    Topic {
        name: "list",
        title: "Guide topics",
        summary: "The ordered index of offline guide topics.",
        intro: "Open a topic with `zeo guide TOPIC`.\n\n",
    },
    Topic {
        name: "core",
        title: "Language and Core",
        summary: "Compiler vocabulary, intrinsics, and zeo-core modules.",
        intro: "Add zeo-core as a package dependency and import the modules you use.\n\n\
                Modules: core.mem, core.text, core.bytes, core.vector, core.string_builder,\n\
                core.fmt, core.decimal, core.json_writer.\n\n\
                Use core.mem for slice operations such as subslice.\n\n",
    },
    Topic {
        name: "std",
        title: "Standard Library",
        summary: "Hosted zeo-std modules and the offline dependency workflow.",
        intro: r#"zeo-std provides platform services. Import the modules you use:
std.console, std.file, std.fs, std.io, std.env, std.os, std.net, std.sync,
std.time, and std.process. Check each module's target support.

Declare a pinned published dependency in package.toml, for example:

```toml
[dependencies]
std = { registry = "zeo", package = "zeo-std", version = "0.2.11" }
```

`zeo fetch` installs missing published packages with the Rust compiler and
refreshes package.lock. For an offline build, prepare a cache with the required
sources ahead of time and use `--package-cache DIR` to select it. The self-hosted
`zeo fetch` uses installed sources. `zeo lock package.toml` resolves installed
packages offline. Commit package.lock and use `zeo check --locked` or
`zeo build --locked` to require the recorded dependency graph.
"#,
    },
    Topic {
        name: "ownership",
        title: "Ownership and borrowing",
        summary: "Transfer resources, borrow them, and schedule cleanup.",
        intro: "A resource has one owner. Use `move value` to transfer ownership and make\n\
                the source binding unavailable. Borrow with `&value` for shared access or\n\
                `&mut value` for exclusive access. Keep borrows within the owner's lifetime.\n\n\
                Use `defer` to release a resource at scope exit. Use `errdefer` when the\n\
                resource must be released on failure and transferred to the caller on\n\
                success. Cleanups run in reverse registration order.\n",
    },
    Topic {
        name: "errors",
        title: "Errors and optional values",
        summary: "Represent failure and absence with Result and Option.",
        intro: "Return `Result<T, E>` when an operation can fail. Match `Result.Ok` and\n\
                `Result.Err` to handle both outcomes, or use `try` to propagate a compatible\n\
                error to the caller. Use `Option<T>` with `Option.Some` and `Option.None` when\n\
                absence is an expected outcome.\n\n\
                Arithmetic is checked by default. Use explicit conversions and choose how\n\
                to handle out-of-range values. Use typed errors at API boundaries.\n",
    },
    Topic {
        name: "memory",
        title: "Memory and text",
        summary: "Choose allocators and manage buffers, slices, and UTF-8.",
        intro: "Use core.mem to allocate storage and release it when its owner goes out of\n\
                scope. Fixed allocators use supplied storage. Heap allocators support owned\n\
                allocations whose size can be determined at runtime. Handle allocation errors.\n\n\
                Slices borrow storage and carry a length. Use core.bytes for byte operations,\n\
                core.text to validate UTF-8, and core.string_builder to assemble text.\n\
                See `zeo guide core` for intrinsic reference signatures.\n",
    },
    Topic {
        name: "packages",
        title: "Packages and targets",
        summary: "Define package manifests, entry modules, and dependencies.",
        intro: "A package.toml declares its package metadata, source-root, dependencies, and\n\
                targets. Each target sets a kind and root-module. For example, module app\n\
                can live in src/app/main.zeo when source-root is src.\n\n\
                Run `zeo check` for all targets, or pass `--target NAME` for one. Use\n\
                `zeo guide overview` for a complete small package and `zeo guide std` for\n\
                dependency pinning and cache setup.\n",
    },
    Topic {
        name: "testing",
        title: "Named tests",
        summary: "Discover, filter, and run tests declared in Zeo source.",
        intro: "Declare a named `test \"name\" { ... }` in a target's source. A test can return\n\
                `Result.Err(code)` on failure and use `try` for fallible assertions. A test\n\
                that completes successfully passes. See `zeo guide overview` for a runnable\n\
                example.\n\n\
                Run `zeo test --list` to see available tests and `zeo test --filter TEXT` to\n\
                select matching names. Mark executable integration targets with\n\
                `integration-test = true` in package.toml.\n",
    },
    Topic {
        name: "ffi",
        title: "Foreign interfaces",
        summary: "Work with C ABI functions, layouts, and callbacks.",
        intro: "Declare C ABI functions with `extern C fn` and publish entry points with\n\
                `export C fn`. Use `repr(C)` for records shared across the ABI boundary.\n\
                Verify ownership, pointer validity, alignment, and lifetimes at this boundary\n\
                and keep unsafe operations in a small wrapper.\n\n\
                Use intrinsic.ffi for C callbacks. See `zeo guide core` for callback signatures.\n\
                Use `zeo emit-c` to inspect generated C.\n",
    },
    Topic {
        name: "wasm",
        title: "WebAssembly and WASI",
        summary: "Choose a Wasm target and prepare the component toolchain.",
        intro: "Choose a named package target for a WASI component or a freestanding Wasm\n\
                library. Use comptime target queries when code depends on target capabilities.\n\n\
                Run `zeo setup wasm` to prepare the WASI tools and `zeo doctor wasm` to verify\n\
                the installation offline. Use `zeo component inspect` to see a component's\n\
                world, imports, and exports. Grant host access explicitly for `zeo run`\n\
                and `zeo serve`.\n",
    },
    Topic {
        name: "verification",
        title: "Contracts and proofs",
        summary: "Export verification obligations and check Lean proofs.",
        intro: "Use `zeo verify export` to emit a checked model and proof obligations for\n\
                supported contracts or laws. Export works without Lean. Use `zeo verify check`\n\
                with the pinned Lean toolchain and a proof directory to check the obligations.\n\n\
                `zeo verify suggest` searches for candidate law proof terms.\n\
                See `zeo verify --help` for the accepted inputs and options.\n",
    },
    Topic {
        name: "cli",
        title: "Command reference",
        summary: "Command names, usage summaries, and per-command help.",
        intro: "Use `zeo COMMAND --help` for detailed usage and options.\n\nCommands:\n",
    },
];

#[derive(Clone, Copy)]
enum Format {
    Human,
    Json,
}

struct Options<'a> {
    topic: &'a str,
    format: Format,
    help: bool,
}

impl<'a> Options<'a> {
    fn parse(args: &'a [OsString]) -> Result<Self, Failure> {
        let mut topic = None;
        let mut format = None;
        let mut help = false;
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let arg = arg.to_str().ok_or("guide arguments must be UTF-8")?;
            if matches!(arg, "--help" | "-h") {
                help = true;
                continue;
            }
            let value = if arg == "--format" {
                Some(
                    args.next()
                        .and_then(|value| value.to_str())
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
                    _ => return Err("expected guide format human or json".into()),
                });
            } else if arg.starts_with('-') {
                return Err(format!("unknown guide option '{arg}'").into());
            } else if topic.replace(arg).is_some() {
                return Err("expected at most one guide topic".into());
            }
        }
        Ok(Self {
            topic: topic.unwrap_or("overview"),
            format: format.unwrap_or(Format::Human),
            help,
        })
    }
}

#[derive(Serialize)]
struct Report<'a> {
    schema_version: u8,
    version: &'static str,
    language_surface: String,
    topic: &'static str,
    title: &'static str,
    summary: &'static str,
    bytes: usize,
    body: &'a str,
    topics: &'static [Topic],
    commands: &'static [CommandSpec],
}

pub(super) fn run(args: &[OsString]) -> Result<(), Failure> {
    let options = Options::parse(args)?;
    let mut stdout = io::stdout().lock();
    if options.help {
        return output_result(
            writeln!(stdout, "{}", command_help("guide")).and_then(|()| stdout.flush()),
        );
    }
    let topic = TOPICS
        .iter()
        .find(|topic| topic.name == options.topic)
        .ok_or_else(|| {
            format!(
                "unknown guide topic '{}'; run 'zeo guide list'",
                options.topic
            )
        })?;
    let commands = matches!(topic.name, "overview" | "cli");
    let body = render_body(topic);
    if !matches!(topic.name, "list" | "core" | "std") && body.len() > CARD_MAX_BYTES {
        return Err("guide topic exceeds its byte limit".into());
    }
    let written = match options.format {
        Format::Human => stdout.write_all(body.as_bytes()),
        Format::Json => {
            let report = Report {
                schema_version: SCHEMA_VERSION,
                version: env!("CARGO_PKG_VERSION"),
                language_surface: editor_surface::language_surface_id(),
                topic: topic.name,
                title: topic.title,
                summary: topic.summary,
                bytes: body.len(),
                body: &body,
                topics: if topic.name == "list" { TOPICS } else { &[] },
                commands: if commands { COMMAND_SPECS } else { &[] },
            };
            serde_json::to_writer(&mut stdout, &report)
                .map_err(io::Error::from)
                .and_then(|()| stdout.write_all(b"\n"))
        }
    };
    output_result(written.and_then(|()| stdout.flush()))
}

fn output_result(result: io::Result<()>) -> Result<(), Failure> {
    match result {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(format!("could not write guide output: {error}").into()),
    }
}

fn render_body(topic: &Topic) -> String {
    let mut output = format!("{}\n\n{}", topic.title, topic.intro);
    match topic.name {
        "overview" | "cli" => append_command_summaries(&mut output),
        "list" => {
            for topic in TOPICS {
                writeln!(
                    output,
                    "  {} - {}. {}",
                    topic.name, topic.title, topic.summary
                )
                .expect("writing to a String");
            }
        }
        "core" => append_core_vocabulary(&mut output),
        _ => {}
    }
    output
}

fn append_core_vocabulary(output: &mut String) {
    writeln!(
        output,
        "Reserved keywords: {}\n",
        editor_surface::reserved_keywords().join(", ")
    )
    .expect("writing to a String");
    writeln!(
        output,
        "Built-in types: {}\n",
        editor_surface::builtin_type_names().join(", ")
    )
    .expect("writing to a String");
    output.push_str("comptime properties and evaluation:\n");
    for (_, signature) in editor_surface::comptime_entries() {
        writeln!(output, "  {signature}").expect("writing to a String");
    }
    for (name, reference) in [
        ("std-mem.zeo", include_str!("../../../assets/std-mem.zeo")),
        ("std-text.zeo", include_str!("../../../assets/std-text.zeo")),
        ("std-ffi.zeo", include_str!("../../../assets/std-ffi.zeo")),
    ] {
        writeln!(output, "\n{name}").expect("writing to a String");
        for line in reference.lines() {
            writeln!(output, "{line}").expect("writing to a String");
        }
    }
}
