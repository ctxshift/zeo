//! Standalone adapter built against the unmodified, pinned Rust lexer.
use std::fmt::Write as _;

#[derive(Debug)]
struct Diagnostic {
    offset: usize,
    end: usize,
    message: String,
}

impl Diagnostic {
    fn new(offset: usize, message: &str) -> Self {
        Self {
            offset,
            end: offset,
            message: message.into(),
        }
    }

    fn end(mut self, end: usize) -> Self {
        self.end = end;
        self
    }

    fn note(self, _: &str) -> Self {
        self
    }
}

type Result<T> = std::result::Result<T, Diagnostic>;

struct Token {
    text: String,
    offset: usize,
    end: usize,
}

mod lexer {
    include!(env!("ZEO_LEXER_REFERENCE"));
}

fn kind(text: &str) -> &'static str {
    match text.as_bytes().first() {
        None => "eof",
        Some(b'"') => "text",
        Some(b'b') if text.starts_with("b\"") => "byte-string",
        Some(b'b') if text.starts_with("b'") => "byte-character",
        Some(b'\'') => "lifetime",
        Some(b'0'..=b'9') => "number",
        _ if lexer::RESERVED_KEYWORDS.contains(&text) => "keyword",
        _ if lexer::is_identifier(text) => "identifier",
        _ => "symbol",
    }
}

fn report(error: &Diagnostic) {
    eprintln!("{}\t{}\t{}", error.offset, error.end, error.message);
}

fn main() -> std::process::ExitCode {
    let file = std::env::args_os().nth(1).expect("source path");
    let source = std::fs::read_to_string(file).expect("UTF-8 source");
    let tokens = match lexer::lex(&source) {
        Ok(tokens) => tokens,
        Err(error) => {
            report(&error);
            return std::process::ExitCode::from(2);
        }
    };
    let mut rejected = false;
    for token in tokens {
        assert_eq!(token.text, source[token.offset..token.end]);
        let kind = kind(&token.text);
        let mut row = format!("{kind}\t{}\t{}", token.offset, token.end);
        let decoded = match kind {
            "text" | "byte-string" => lexer::decode_string(&token),
            "byte-character" => lexer::decode_byte_character(&token).map(|byte| vec![byte]),
            _ => Ok(Vec::new()),
        };
        match decoded {
            Ok(bytes) => {
                for byte in bytes {
                    write!(row, "\t{byte}").unwrap();
                }
            }
            Err(error) => {
                report(&error);
                rejected = true;
            }
        }
        println!("{row}");
    }
    std::process::ExitCode::from(u8::from(rejected))
}
