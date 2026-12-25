//! Offline reference for the codes emitted by the compiler and its tools.

use serde::Serialize;

/// A diagnostic explanation and safe ways to address it.
#[derive(Debug, Serialize)]
pub struct DiagnosticDoc {
    /// Canonical spelling used in diagnostics.
    pub code: &'static str,
    /// Severity printed with the code.
    pub severity: &'static str,
    /// Area of the compiler or tool that reports the diagnostic.
    pub category: &'static str,
    /// Short label used in the catalog index.
    pub title: &'static str,
    /// Meaning shared by diagnostics with this code.
    pub summary: &'static str,
    /// Situations that commonly produce the diagnostic.
    pub common_causes: &'static [&'static str],
    /// Changes that preserve Zeo's safety checks and ownership rules.
    pub safe_fixes: &'static [&'static str],
    /// Source or command illustrating the problem.
    pub example_bad: &'static str,
    /// Source or command illustrating a safe response.
    pub example_good: &'static str,
}

/// Returns the explanation for a code, ignoring ASCII letter case.
pub fn lookup(code: &str) -> Option<&'static DiagnosticDoc> {
    all()
        .iter()
        .find(|entry| entry.code.eq_ignore_ascii_case(code))
}

/// Returns the catalog in canonical code order.
pub fn all() -> &'static [DiagnosticDoc] {
    CATALOG
}

/// Canonical order keeps the Rust and self-hosted indexes deterministic.
const CATALOG: &[DiagnosticDoc] = &[
    DiagnosticDoc {
        code: "E0001",
        severity: "error",
        category: "syntax",
        title: "Invalid source syntax",
        summary: "The parser could not read the source in this context.",
        common_causes: &[
            "A delimiter or semicolon is missing.",
            "A declaration or token is in the wrong position.",
        ],
        safe_fixes: &[
            "Check the marked token and the preceding expression for an unclosed delimiter.",
            "Restore the required punctuation and run zeo check again.",
        ],
        example_bad: "fn main() -> i32 { return 0 }",
        example_good: "fn main() -> i32 { return 0; }",
    },
    DiagnosticDoc {
        code: "E0201",
        severity: "error",
        category: "name resolution",
        title: "Unknown name",
        summary: "The referenced binding or function could not be found.",
        common_causes: &[
            "A name is misspelled.",
            "The declaration is outside the current scope.",
        ],
        safe_fixes: &[
            "Use the declared spelling and check where the binding is in scope.",
            "Import its module and qualify the name when it belongs to another module.",
        ],
        example_bad: "fn main() -> i32 { return coutn; }",
        example_good: "fn main() -> i32 { const count = 0; return count; }",
    },
    DiagnosticDoc {
        code: "E0202",
        severity: "error",
        category: "name resolution",
        title: "Duplicate declaration",
        summary: "More than one declaration claims the same name in a scope.",
        common_causes: &[
            "Two declarations reuse a name in the same scope.",
            "Imports use the same alias or introduce conflicting names.",
        ],
        safe_fixes: &[
            "Rename one declaration and update its references.",
            "Use distinct import aliases when names would collide.",
        ],
        example_bad: "fn count() -> i32 { return 0; }\nfn count() -> i32 { return 1; }",
        example_good: "fn count() -> i32 { return 0; }\nfn next_count() -> i32 { return 1; }",
    },
    DiagnosticDoc {
        code: "E0203",
        severity: "error",
        category: "visibility",
        title: "Inaccessible declaration",
        summary: "A declaration exists but is private to its module.",
        common_causes: &[
            "Code in another module calls a private function.",
            "An imported name refers to an implementation detail.",
        ],
        safe_fixes: &[
            "Use an existing public API for the operation.",
            "Mark the declaration pub if it is intended to be part of the module's public API.",
        ],
        example_bad: "// In module counters, called from another module:\nfn count() -> i32 { return 0; }",
        example_good: "// In module counters, exposed as a public API:\npub fn count() -> i32 { return 0; }",
    },
    DiagnosticDoc {
        code: "E0204",
        severity: "error",
        category: "modules",
        title: "Module or dependency cannot be resolved",
        summary: "The requested module, dependency, or intrinsic family is unavailable.",
        common_causes: &[
            "The import path differs from the module's declared path.",
            "A required package is missing from the manifest or package cache.",
        ],
        safe_fixes: &[
            "Check the module path and the dependency alias in package.toml.",
            "Declare the intended dependency and make its pinned sources available with zeo fetch or a prepared package cache.",
        ],
        example_bad: "// The package declares a dependency under the alias std.\nuse stdd.console;",
        example_good: "use std.console;",
    },
    DiagnosticDoc {
        code: "E0205",
        severity: "error",
        category: "interop",
        title: "Invalid foreign import",
        summary: "The compiler could not import or represent a foreign declaration in Zeo.",
        common_causes: &[
            "A header is missing from the configured include paths.",
            "A macro, declaration, or ABI is unsupported for the selected target.",
        ],
        safe_fixes: &[
            "Check the header and its configured include paths and target.",
            "Expose a supported C ABI function through a small, typed wrapper if the original declaration cannot be imported.",
        ],
        example_bad: "zeo check src/app.zeo  # imports a header absent from the host",
        example_good: "zeo check package.toml  # declares the header's include path",
    },
    DiagnosticDoc {
        code: "E0301",
        severity: "error",
        category: "types",
        title: "Type mismatch",
        summary: "The expression's type does not match the expected type.",
        common_causes: &[
            "A return value or argument has a different type from its declaration.",
            "Two expressions that must agree have different types.",
        ],
        safe_fixes: &[
            "Make the expression and declaration agree on a type appropriate to the value.",
            "Use an explicit checked conversion and handle out-of-range values when converting numbers.",
        ],
        example_bad: "fn main() -> i32 { return true; }",
        example_good: "fn main() -> i32 { return 0; }",
    },
    DiagnosticDoc {
        code: "E0302",
        severity: "error",
        category: "checking",
        title: "Invalid operation or ownership",
        summary: "The checker rejected an operation, an ownership or borrowing pattern, or a compile-time constraint.",
        common_causes: &[
            "Code assigns to an immutable binding or uses a resource after moving it.",
            "An operation or match is invalid for the types involved.",
        ],
        safe_fixes: &[
            "Use var for bindings that need reassignment and keep borrows within their owners' lifetimes.",
            "Use move to transfer owned resources and defer or errdefer for paths that retain ownership.",
        ],
        example_bad: "fn main() -> i32 { const count = 0; count = 1; return count; }",
        example_good: "fn main() -> i32 { var count = 0; count = 1; return count; }",
    },
    DiagnosticDoc {
        code: "E9000",
        severity: "error",
        category: "compiler",
        title: "Command or compilation failed",
        summary: "The command failed because of an input, configuration, or backend error.",
        common_causes: &[
            "A path or option is invalid for the command.",
            "The selected target or backend cannot compile this input.",
        ],
        safe_fixes: &[
            "Read the accompanying message and check the command's help for accepted options.",
            "Use an existing input and select a supported target and backend.",
        ],
        example_bad: "zeo check src/app/main.zeo --diagnostic-format=xml",
        example_good: "zeo check src/app/main.zeo --diagnostic-format=json",
    },
    DiagnosticDoc {
        code: "EDEV",
        severity: "error",
        category: "compiler",
        title: "Compiler limitation",
        summary: "The compiler encountered an unsupported operation or an internal invariant failure.",
        common_causes: &[
            "The selected compiler or backend does not implement a feature used by the source.",
            "A legal program encountered an unexpected compiler state.",
        ],
        safe_fixes: &[
            "If supported, express the operation using an implemented language feature with the same checks and ownership.",
            "Reduce unexpected compiler failures to a small example and report it with zeo --build-info.",
        ],
        example_bad: "zeo check src/app/main.zeo  # compiler reports an unsupported construct",
        example_good: "zeo check repro.zeo  # reproduce the failure in an isolated source file",
    },
    DiagnosticDoc {
        code: "ETOOL",
        severity: "error",
        category: "source tools",
        title: "Source tool failed",
        summary: "A self-hosted source tool could not read or update the specified file or directory.",
        common_causes: &[
            "The supplied source path does not exist or is not readable.",
            "The formatter cannot update a file that is locked or read-only.",
        ],
        safe_fixes: &[
            "Use the path of an existing source file or directory.",
            "Use zeo fmt --check to inspect formatting when the source file cannot be updated.",
        ],
        example_bad: "zeo fmt missing.zeo  # using the self-hosted compiler",
        example_good: "zeo fmt --check src/app/main.zeo",
    },
    DiagnosticDoc {
        code: "W0001",
        severity: "warning",
        category: "style",
        title: "Trailing whitespace",
        summary: "A source line ends in unnecessary spaces or tabs.",
        common_causes: &[
            "Typing or pasting leaves spaces after the final token.",
            "An otherwise empty line contains whitespace.",
        ],
        safe_fixes: &[
            "Remove whitespace at the end of the marked line.",
            "Run zeo fmt on the file and use zeo lint to check the result.",
        ],
        example_bad: "fn main() -> i32 { return 0; }  \n",
        example_good: "fn main() -> i32 { return 0; }\n",
    },
    DiagnosticDoc {
        code: "W0002",
        severity: "warning",
        category: "style",
        title: "Tab indentation",
        summary: "The indentation of a source line contains a tab.",
        common_causes: &[
            "An editor inserts tabs when indenting.",
            "Pasted code mixes tabs and spaces.",
        ],
        safe_fixes: &[
            "Replace indentation tabs with spaces.",
            "Run zeo fmt and configure your editor to insert spaces when indenting.",
        ],
        example_bad: "fn main() -> i32 {\n\treturn 0;\n}",
        example_good: "fn main() -> i32 {\n    return 0;\n}",
    },
];
