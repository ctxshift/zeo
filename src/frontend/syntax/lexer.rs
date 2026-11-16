use super::{Diagnostic, Result, Token};

pub(crate) fn lex(source: &str) -> Result<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut offset = if source.starts_with('\u{feff}') { 3 } else { 0 };
    while offset < source.len() {
        let rest = &source[offset..];
        let byte = rest.as_bytes()[0];
        if byte.is_ascii_whitespace() {
            offset += 1;
            continue;
        }
        if rest.starts_with("//") {
            offset += rest.find('\n').unwrap_or(rest.len());
            continue;
        }
        if rest.starts_with("/*") {
            offset += rest.find("*/").ok_or_else(|| {
                Diagnostic::new(offset, "unterminated comment")
                    .end(source.len())
                    .note("Close this comment with */.")
            })? + 2;
            continue;
        }
        let length = if byte == b'"' || rest.starts_with("b\"") || rest.starts_with("b'") {
            let quote = usize::from(byte == b'b');
            let character = rest.starts_with("b'");
            let delimiter = if character { b'\'' } else { b'"' };
            let bytes = rest.as_bytes();
            let mut end = quote + 1;
            let mut closed = false;
            while end < bytes.len() {
                if bytes[end] == b'\\' {
                    end += 1;
                    if end < bytes.len() {
                        end += 1;
                    }
                } else if bytes[end] == delimiter {
                    end += 1;
                    closed = true;
                    break;
                } else if matches!(bytes[end], b'\n' | b'\r') {
                    return Err(Diagnostic::new(
                        offset + end,
                        if character {
                            "newline in byte character literal"
                        } else {
                            "newline in string literal"
                        },
                    ));
                } else {
                    end += 1;
                }
            }
            if !closed {
                return Err(Diagnostic::new(
                    offset,
                    if character {
                        "unterminated byte character literal"
                    } else {
                        "unterminated string literal"
                    },
                )
                .end(source.len()));
            }
            end
        } else if byte.is_ascii_digit()
            && !["0x", "0o", "0b"]
                .iter()
                .any(|prefix| rest.starts_with(prefix))
        {
            let bytes = rest.as_bytes();
            let mut end = 0;
            while bytes
                .get(end)
                .is_some_and(|b| b.is_ascii_digit() || *b == b'_')
            {
                end += 1;
            }
            if bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit) {
                end += 1;
                while bytes
                    .get(end)
                    .is_some_and(|b| b.is_ascii_digit() || *b == b'_')
                {
                    end += 1;
                }
            }
            if bytes.get(end).is_some_and(|b| matches!(b, b'e' | b'E')) {
                end += 1;
                if bytes.get(end).is_some_and(|b| matches!(b, b'+' | b'-')) {
                    end += 1;
                }
            }
            while bytes
                .get(end)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
            {
                end += 1;
            }
            end
        } else if byte == b'\''
            && rest
                .as_bytes()
                .get(1)
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        {
            1 + rest[1..]
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count()
        } else if byte.is_ascii_alphanumeric() || byte == b'_' {
            rest.bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count()
        } else if ["..=", "<<=", ">>="].iter().any(|op| rest.starts_with(op)) {
            3
        } else if [
            "->", "=>", "==", "!=", "<=", ">=", "&&", "||", "<<", ">>", "..", "+=", "-=", "*=",
            "/=", "%=", "&=", "|=", "^=",
        ]
        .iter()
        .any(|op| rest.starts_with(op))
        {
            2
        } else if "(){}[];:,=!<>-.+*/%~&|^".contains(char::from(byte)) {
            1
        } else {
            return Err(Diagnostic::new(offset, "unexpected character"));
        };
        tokens.push(Token {
            text: rest[..length].into(),
            offset,
            end: offset + length,
        });
        offset += length;
    }
    tokens.push(Token {
        text: String::new(),
        offset: source.len(),
        end: source.len(),
    });
    Ok(tokens)
}

pub(crate) fn decode_string(token: &Token) -> Result<Vec<u8>> {
    let raw = token.text.as_bytes();
    let bytes_literal = raw.first() == Some(&b'b');
    let start = if bytes_literal { 2 } else { 1 };
    let mut decoded = Vec::with_capacity(raw.len().saturating_sub(start + 1));
    let mut index = start;
    while index + 1 < raw.len() {
        if raw[index] != b'\\' {
            if bytes_literal && !raw[index].is_ascii() {
                return Err(Diagnostic::new(
                    token.offset + index,
                    if raw.get(1) == Some(&b'\'') {
                        "byte character requires ASCII or escapes"
                    } else {
                        "byte string requires ASCII or escapes"
                    },
                ));
            }
            decoded.push(raw[index]);
            index += 1;
            continue;
        }
        let escape = index;
        index += 1;
        let Some(&kind) = raw.get(index) else {
            return Err(Diagnostic::new(
                token.offset + escape,
                "incomplete string escape",
            ));
        };
        index += 1;
        match kind {
            b'0' => decoded.push(0),
            b'n' => decoded.push(b'\n'),
            b'r' => decoded.push(b'\r'),
            b't' => decoded.push(b'\t'),
            b'"' => decoded.push(b'"'),
            b'\'' => decoded.push(b'\''),
            b'\\' => decoded.push(b'\\'),
            b'x' => {
                let digits = raw.get(index..index + 2).ok_or_else(|| {
                    Diagnostic::new(token.offset + escape, "byte escape requires two hex digits")
                })?;
                let hex = |byte: u8| -> Option<u8> {
                    match byte {
                        b'0'..=b'9' => Some(byte - b'0'),
                        b'a'..=b'f' => Some(byte - b'a' + 10),
                        b'A'..=b'F' => Some(byte - b'A' + 10),
                        _ => None,
                    }
                };
                let (Some(high), Some(low)) = (hex(digits[0]), hex(digits[1])) else {
                    return Err(Diagnostic::new(
                        token.offset + escape,
                        "invalid hex byte escape",
                    ));
                };
                decoded.push(high * 16 + low);
                index += 2;
            }
            b'u' if !bytes_literal => {
                if raw.get(index) != Some(&b'{') {
                    return Err(Diagnostic::new(
                        token.offset + escape,
                        "Unicode escape requires braces",
                    ));
                }
                index += 1;
                let digits_start = index;
                let mut scalar = 0u32;
                while let Some(&byte) = raw.get(index) {
                    if byte == b'}' {
                        break;
                    }
                    let digit = match byte {
                        b'0'..=b'9' => u32::from(byte - b'0'),
                        b'a'..=b'f' => u32::from(byte - b'a' + 10),
                        b'A'..=b'F' => u32::from(byte - b'A' + 10),
                        _ => {
                            return Err(Diagnostic::new(
                                token.offset + index,
                                "invalid Unicode escape digit",
                            ));
                        }
                    };
                    scalar = scalar
                        .checked_mul(16)
                        .and_then(|value| value.checked_add(digit))
                        .ok_or_else(|| {
                            Diagnostic::new(token.offset + escape, "Unicode escape is too large")
                        })?;
                    index += 1;
                    if index - digits_start > 6 {
                        return Err(Diagnostic::new(
                            token.offset + escape,
                            "Unicode escape has more than six digits",
                        ));
                    }
                }
                if index == digits_start || raw.get(index) != Some(&b'}') {
                    return Err(Diagnostic::new(
                        token.offset + escape,
                        "incomplete Unicode escape",
                    ));
                }
                index += 1;
                let ch = char::from_u32(scalar).ok_or_else(|| {
                    Diagnostic::new(token.offset + escape, "invalid Unicode scalar value")
                })?;
                let mut encoded = [0u8; 4];
                decoded.extend_from_slice(ch.encode_utf8(&mut encoded).as_bytes());
            }
            _ => {
                return Err(Diagnostic::new(
                    token.offset + escape,
                    "unknown string escape",
                ));
            }
        }
    }
    if !bytes_literal && std::str::from_utf8(&decoded).is_err() {
        return Err(Diagnostic::new(
            token.offset,
            "text literal is not valid UTF-8",
        ));
    }
    Ok(decoded)
}

pub(crate) fn decode_byte_character(token: &Token) -> Result<u8> {
    let bytes = decode_string(token)?;
    if bytes.len() != 1 {
        return Err(Diagnostic::new(
            token.offset,
            "byte character literal must contain exactly one byte",
        )
        .end(token.end));
    }
    Ok(bytes[0])
}

pub(crate) fn is_identifier(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && !reserved(text)
}

pub(super) fn reserved(text: &str) -> bool {
    matches!(
        text,
        "fn" | "const"
            | "var"
            | "return"
            | "if"
            | "else"
            | "while"
            | "break"
            | "continue"
            | "true"
            | "false"
            | "pub"
            | "private"
            | "use"
            | "cpp"
            | "import"
            | "from"
            | "as"
            | "type"
            | "static"
            | "mut"
            | "resource"
            | "struct"
            | "enum"
            | "interface"
            | "impl"
            | "for"
            | "in"
            | "comptime"
            | "unsafe"
            | "async"
            | "where"
            | "extern"
            | "yield"
            | "match"
            | "defer"
            | "errdefer"
            | "move"
            | "try"
            | "await"
            | "new"
            | "ref"
            | "dyn"
            | "closure"
    )
}
