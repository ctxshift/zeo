use serde::Serialize;
use std::fmt::Write as _;
use std::path::Path;
use unicode_width::UnicodeWidthChar;

pub mod catalog;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Format {
    #[default]
    Human,
    Compact,
    Json,
}

impl Format {
    pub(crate) fn write_stderr(self, failure: &Failure) {
        match self {
            Self::Human => eprintln!("{}", failure.render()),
            Self::Compact => eprintln!("{}", failure.render_compact()),
            Self::Json => eprintln!(
                "{}",
                serde_json::to_string(failure).expect("diagnostic serialization")
            ),
        }
    }
}

pub const LIMIT: usize = 20;

#[derive(Debug)]
pub struct Diagnostic {
    pub offset: usize,
    pub message: String,
    details: Box<Details>,
}

#[derive(Debug, Default)]
struct Details {
    code: Option<&'static str>,
    end: Option<usize>,
    related: Vec<Label>,
    local: Vec<(usize, String)>,
    notes: Vec<String>,
    suggestions: Vec<Edit>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Label {
    pub path: String,
    pub byte_start: usize,
    pub byte_end: usize,
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    pub end_column: usize,
    pub label: String,
    pub snippet: Vec<Snippet>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Snippet {
    pub line: usize,
    pub text: String,
    pub highlight_start: usize,
    pub highlight_width: usize,
}

#[derive(Debug, Serialize)]
pub struct Edit {
    pub path: String,
    pub byte_start: usize,
    pub byte_end: usize,
    pub replacement: String,
    pub applicability: &'static str,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub code: &'static str,
    severity: &'static str,
    pub message: String,
    pub primary: Option<Label>,
    pub related: Vec<Label>,
    pub notes: Vec<String>,
    pub suggestions: Vec<Edit>,
}

#[derive(Debug, Default, Serialize)]
pub struct Failure {
    pub diagnostics: Vec<Report>,
}

impl Diagnostic {
    pub fn default_code(mut self, code: &'static str) -> Self {
        self.details.code.get_or_insert(code);
        self
    }
    pub fn new(offset: usize, message: impl Into<String>) -> Self {
        Self {
            offset,
            message: message.into(),
            details: Box::default(),
        }
    }
    pub fn code(mut self, code: &'static str) -> Self {
        self.details.code = Some(code);
        self
    }
    pub fn end(mut self, end: usize) -> Self {
        self.details.end = Some(end);
        self
    }
    pub fn related(mut self, label: Label) -> Self {
        self.details.related.push(label);
        self
    }
    pub fn local(mut self, offset: usize, label: impl Into<String>) -> Self {
        self.details.local.push((offset, label.into()));
        self
    }
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.details.notes.push(note.into());
        self
    }
    pub fn insertion(mut self, offset: usize, replacement: &str, message: &str) -> Self {
        self.details.suggestions.push(Edit {
            path: String::new(),
            byte_start: offset,
            byte_end: offset,
            replacement: replacement.into(),
            applicability: "machine-applicable",
            message: message.into(),
        });
        self
    }
    pub fn suggestion(
        mut self,
        start: usize,
        end: usize,
        replacement: &str,
        message: &str,
    ) -> Self {
        self.details.suggestions.push(Edit {
            path: String::new(),
            byte_start: start,
            byte_end: end,
            replacement: replacement.into(),
            applicability: "maybe-incorrect",
            message: message.into(),
        });
        self
    }
    pub fn locate(self, path: &Path, source: &str) -> Report {
        let mut details = *self.details;
        for (offset, label) in details.local {
            details
                .related
                .push(Label::new(path, source, offset, None, label));
        }
        for edit in &mut details.suggestions {
            edit.path = path.to_string_lossy().into_owned();
        }
        Report {
            code: details.code.unwrap_or("E0001"),
            severity: "error",
            primary: Some(Label::new(
                path,
                source,
                self.offset,
                details.end,
                String::new(),
            )),
            message: self.message,
            related: details.related,
            notes: details.notes,
            suggestions: details.suggestions,
        }
    }
    // Configuration parsing also uses the common source renderer.
    pub fn render(self, path: &Path, source: &str) -> String {
        self.locate(path, source).render()
    }
}

impl Label {
    pub fn new(path: &Path, source: &str, start: usize, end: Option<usize>, label: String) -> Self {
        let start = boundary(source, start.min(source.len()));
        let end = boundary(
            source,
            end.unwrap_or_else(|| infer_end(source, start))
                .clamp(start, source.len()),
        );
        let (line, column) = position(source, start);
        let (end_line, end_column) = position(source, end);
        let mut snippet = Vec::new();
        let mut base = 0;
        for (index, raw) in source.split('\n').enumerate() {
            let number = index + 1;
            if number >= line && number <= end_line && (number == line || base < end) {
                let raw = raw.trim_end_matches('\r');
                let from = start.saturating_sub(base).min(raw.len());
                let to = end.saturating_sub(base).min(raw.len());
                let prefix = display(&raw[..from]);
                let through = display(&raw[..to]);
                snippet.push(Snippet {
                    line: number,
                    text: display(raw).0,
                    highlight_start: prefix.1,
                    highlight_width: through.1.saturating_sub(prefix.1).max(1),
                });
            }
            base += raw.len() + 1;
        }
        // Bound output for a long unterminated comment without losing its range.
        if snippet.len() > 4
            && let Some(last) = snippet.pop()
        {
            snippet.truncate(3);
            snippet.push(last);
        }
        Self {
            path: path.to_string_lossy().into_owned(),
            byte_start: start,
            byte_end: end,
            line,
            column,
            end_line,
            end_column,
            label,
            snippet,
        }
    }
    fn render(&self) -> String {
        let mut text = String::new();
        for snippet in &self.snippet {
            let _ = writeln!(
                text,
                "{:>4} | {}\n     | {}{}",
                snippet.line,
                snippet.text,
                " ".repeat(snippet.highlight_start),
                "^".repeat(snippet.highlight_width)
            );
        }
        text
    }
}

impl Report {
    /// Render a single line with the primary location, code, and message.
    pub fn render_compact(&self) -> String {
        let mut text = String::new();
        if let Some(primary) = &self.primary {
            let path = compact_text(&primary.path);
            let _ = write!(text, "{path}:{}:{}: ", primary.line, primary.column);
        }
        let message = compact_text(&self.message);
        let _ = write!(text, "{}[{}]: {message}", self.severity, self.code);
        text
    }

    pub fn warning(
        path: &Path,
        source: &str,
        start: usize,
        end: usize,
        code: &'static str,
        message: &str,
    ) -> Self {
        Self {
            code,
            severity: "warning",
            message: message.into(),
            primary: Some(Label::new(path, source, start, Some(end), String::new())),
            related: vec![],
            notes: vec![],
            suggestions: vec![],
        }
    }

    pub fn render(&self) -> String {
        let mut text = if let Some(primary) = &self.primary {
            format!(
                "{}:{}:{}: {}: {} [{}]\n{}",
                primary.path,
                primary.line,
                primary.column,
                self.severity,
                self.message,
                self.code,
                primary.render()
            )
        } else {
            format!("{}: {} [{}]\n", self.severity, self.message, self.code)
        };
        for related in &self.related {
            let _ = write!(
                text,
                "note: {}:{}:{}: {}\n{}",
                related.path,
                related.line,
                related.column,
                related.label,
                related.render()
            );
        }
        for note in &self.notes {
            let _ = writeln!(text, "note: {note}");
        }
        for edit in &self.suggestions {
            let _ = writeln!(text, "help ({}): {}", edit.applicability, edit.message);
        }
        text.trim_end().into()
    }
}

impl Failure {
    #[must_use]
    pub fn source(diagnostic: Diagnostic, path: &Path, source: &str) -> Self {
        Self {
            diagnostics: vec![diagnostic.locate(path, source)],
        }
    }
    pub fn append(&mut self, mut other: Self) {
        let remaining = LIMIT.saturating_sub(self.diagnostics.len());
        other.diagnostics.truncate(remaining);
        self.diagnostics.extend(other.diagnostics);
        if self.diagnostics.len() == LIMIT {
            let note = format!(
                "Stopped after {LIMIT} errors; fix these before checking the remaining declarations."
            );
            if let Some(last) = self.diagnostics.last_mut()
                && !last.notes.contains(&note)
            {
                last.notes.push(note);
            }
        }
    }
    pub fn render(&self) -> String {
        self.diagnostics
            .iter()
            .map(Report::render)
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// Render one line per diagnostic, without related locations or snippets.
    pub fn render_compact(&self) -> String {
        self.diagnostics
            .iter()
            .map(Report::render_compact)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn compact_text(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains(['\r', '\n', '\x1b']) {
        return text
            .replace("\r\n", " ")
            .replace(['\r', '\n', '\x1b'], " ")
            .into();
    }
    text.into()
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self {
            diagnostics: vec![Report {
                code: "E9000",
                severity: "error",
                message,
                primary: None,
                related: vec![],
                notes: vec![],
                suggestions: vec![],
            }],
        }
    }
}
impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

fn boundary(source: &str, mut offset: usize) -> usize {
    while !source.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}
fn position(source: &str, offset: usize) -> (usize, usize) {
    let before = &source[..offset];
    (
        before.bytes().filter(|b| *b == b'\n').count() + 1,
        before
            .rsplit('\n')
            .next()
            .map_or(0, |line| line.chars().count())
            + 1,
    )
}
fn infer_end(source: &str, start: usize) -> usize {
    let tail = &source[start..];
    let Some(first) = tail.chars().next() else {
        return start;
    };
    if first.is_ascii_alphanumeric()
        || first == '_'
        || (first == '-' && tail.as_bytes().get(1).is_some_and(u8::is_ascii_digit))
    {
        start
            + tail
                .char_indices()
                .take_while(|(i, c)| {
                    c.is_ascii_alphanumeric() || *c == '_' || *c == '.' || (*i == 0 && *c == '-')
                })
                .map(|(_, c)| c.len_utf8())
                .sum::<usize>()
    } else {
        start + first.len_utf8()
    }
}
fn display(raw: &str) -> (String, usize) {
    let mut text = String::new();
    let mut width = 0;
    for c in raw.chars() {
        if c == '\t' {
            let count = 4 - width % 4;
            text.push_str(&" ".repeat(count));
            width += count;
        } else if c.is_control() {
            let escaped = c.escape_default().to_string();
            width += escaped.len();
            text.push_str(&escaped);
        } else {
            width += c.width().unwrap_or(0);
            text.push(c);
        }
    }
    (text, width)
}
