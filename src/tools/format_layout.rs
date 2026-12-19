use crate::syntax::Token;

const WIDTH: usize = 100;

#[derive(Clone, Copy, PartialEq, Eq)]
enum GroupKind {
    Block,
    MatchArm,
    RecordDecl,
    EnumDecl,
    RecordValue,
    List,
    Other,
}

#[derive(Clone, Copy)]
struct Group {
    kind: GroupKind,
    multiline: bool,
    trailing_comma: bool,
}

pub(crate) fn format_source(source: &str, tokens: &[Token]) -> String {
    if source.is_empty() {
        return String::new();
    }
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let count = tokens.len().saturating_sub(1);
    if count == 0 {
        return clean_lines(source, newline);
    }

    let mut parent = vec![None; count];
    let mut closing = vec![None; count];
    let mut opening = vec![None; count];
    let mut stack: Vec<usize> = Vec::new();
    for (index, token) in tokens[..count].iter().enumerate() {
        if matches!(token.text.as_str(), ")" | "]" | "}") {
            let Some(open) = stack.pop() else {
                return clean_lines(source, newline);
            };
            if !matches!(
                (tokens[open].text.as_str(), token.text.as_str()),
                ("(", ")") | ("[", "]") | ("{", "}")
            ) {
                return clean_lines(source, newline);
            }
            closing[open] = Some(index);
            opening[index] = Some(open);
        }
        parent[index] = stack.last().copied();
        if matches!(token.text.as_str(), "(" | "[" | "{") {
            stack.push(index);
        }
    }
    if !stack.is_empty() {
        return clean_lines(source, newline);
    }

    let mut cpp_signatures = vec![false; count];
    for (index, token) in tokens[..count].iter().enumerate() {
        cpp_signatures[index] = parent[index].is_some_and(|open| {
            cpp_signatures[open] || token.text == "(" && is_cpp_import_group(tokens, &parent, open)
        }) || opening[index].is_some_and(|open| cpp_signatures[open]);
    }
    let mut groups = vec![None; count];
    for (open, end) in closing.iter().enumerate() {
        let Some(close) = end else { continue };
        let kind = if cpp_signatures[open] {
            GroupKind::Other
        } else {
            classify(tokens, &parent, open)
        };
        let inner = &source[tokens[open].end..tokens[*close].offset];
        let contains_comment = gaps_contain_comment(source, tokens, open, *close);
        let commas = (open + 1..*close)
            .filter(|&index| parent[index] == Some(open) && tokens[index].text == ",")
            .count();
        let semicolons = (open + 1..*close)
            .filter(|&index| parent[index] == Some(open) && tokens[index].text == ";")
            .count();
        let occupied = source[..tokens[open].offset]
            .rsplit('\n')
            .next()
            .unwrap_or("")
            .trim_start()
            .len();
        let flat_length = inner.split_whitespace().map(str::len).sum::<usize>()
            + inner.split_whitespace().count().saturating_sub(1)
            + 2;
        let signature_tail = if tokens[open].text == "("
            && tokens
                .get(*close + 1)
                .is_some_and(|token| token.text == "->")
        {
            let tail = source[tokens[*close].end..]
                .split(['{', ';'])
                .next()
                .unwrap_or("");
            tail.split_whitespace().map(str::len).sum::<usize>()
                + tail.split_whitespace().count().saturating_sub(1)
        } else {
            0
        };
        let long = occupied + flat_length + signature_tail > WIDTH;
        let already_wrapped = tokens[*close - 1].text == "," && inner.contains('\n');
        let multiline = match kind {
            GroupKind::Block | GroupKind::RecordDecl => open + 1 < *close,
            GroupKind::MatchArm => {
                semicolons != 1
                    || flat_length + 32 > WIDTH
                    || contains_comment
                    || inner.contains('{')
            }
            GroupKind::EnumDecl => commas >= 2 || long || contains_comment,
            GroupKind::RecordValue => long || contains_comment || already_wrapped,
            GroupKind::List => {
                let signature = tokens[open].text == "("
                    && tokens
                        .get(*close + 1)
                        .is_some_and(|token| token.text == "->");
                (commas > 0 && (flat_length > 80 || (signature && long) || already_wrapped))
                    || (contains_comment && inner.contains('\n'))
            }
            GroupKind::Other => false,
        };
        let trailing_comma = multiline
            && !contains_comment
            && matches!(
                kind,
                GroupKind::RecordDecl
                    | GroupKind::EnumDecl
                    | GroupKind::RecordValue
                    | GroupKind::List
            )
            && open + 1 < *close
            && tokens[*close - 1].text != ","
            && (kind != GroupKind::List || commas > 0);
        groups[open] = Some(Group {
            kind,
            multiline,
            trailing_comma,
        });
    }

    let mut depth = vec![0; count];
    let mut level = 0usize;
    for index in 0..count {
        if let Some(open) = opening[index]
            && groups[open].is_some_and(|group| group.multiline)
        {
            level = level.saturating_sub(1);
        }
        depth[index] = level;
        if groups[index].is_some_and(|group| group.multiline) {
            level += 1;
        }
    }

    let mut output = String::with_capacity(source.len() + count * 2);
    output.push_str(&source[..tokens[0].offset]);
    output.push_str(&tokens[0].text);
    for index in 1..count {
        let previous = index - 1;
        if let Some(open) = opening[index]
            && groups[open].is_some_and(|group| group.trailing_comma)
        {
            output.push(',');
        }
        let gap = &source[tokens[previous].end..tokens[index].offset];
        let break_kind = break_before(tokens, &parent, &opening, &groups, previous, index);
        let cpp_value_sign = previous > 0
            && matches!(tokens[previous].text.as_str(), "+" | "-")
            && matches!(tokens[previous - 1].text.as_str(), "<" | ",")
            && tokens[index]
                .text
                .starts_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '_')
            && (cpp_signatures[previous]
                || parent[previous].is_some_and(|open| is_cpp_import_group(tokens, &parent, open)));
        if gap.contains("//") || gap.contains("/*") {
            if let Some(last_newline) = gap.rfind('\n') {
                output.push_str(&gap[..=last_newline]);
                output.push_str(&" ".repeat(depth[index] * 4));
            } else {
                output.push_str(gap);
            }
        } else if let Some(blank) = break_kind {
            if !output.ends_with('\n') {
                output.push_str(newline);
            }
            if blank || gap.bytes().filter(|byte| *byte == b'\n').count() > 1 {
                output.push_str(newline);
            }
            output.push_str(&" ".repeat(depth[index] * 4));
        } else if !cpp_value_sign
            && if cpp_signatures[index] || cpp_signatures[previous] {
                cpp_signature_space(&tokens[previous].text, &tokens[index].text)
            } else {
                inline_space(tokens, &groups, previous, index, gap)
            }
        {
            output.push(' ');
        }
        output.push_str(&tokens[index].text);
    }
    output.push_str(&source[tokens[count - 1].end..]);
    clean_lines(&output, newline)
}

fn cpp_signature_space(before: &str, current: &str) -> bool {
    match (before, current) {
        (">", ">" | ">>") | ("&", "&") => true,
        (_, "(" | ")" | "[" | "]" | "," | ";" | ":" | "<" | ">" | ">>" | "*" | "&" | "&&")
        | ("(" | "[" | ":" | "<", _) => false,
        _ => true,
    }
}

fn classify(tokens: &[Token], parent: &[Option<usize>], open: usize) -> GroupKind {
    match tokens[open].text.as_str() {
        "(" | "[" => return GroupKind::List,
        "{" => {}
        _ => return GroupKind::Other,
    }
    if open > 0 && tokens[open - 1].text == "=>" {
        return GroupKind::MatchArm;
    }
    if is_cpp_import_group(tokens, parent, open) {
        return GroupKind::Block;
    }
    if open == 0
        || matches!(
            tokens[open - 1].text.as_str(),
            ";" | "{" | "}" | "(" | "[" | ","
        )
    {
        return GroupKind::Block;
    }
    let mut index = open;
    let mut angle_depth = 0usize;
    while index > 0 {
        index -= 1;
        if Some(index) == parent[open] {
            break;
        }
        if parent[index] != parent[open] {
            continue;
        }
        match tokens[index].text.as_str() {
            ">" => angle_depth += 1,
            ">>" => angle_depth += 2,
            "<" => angle_depth = angle_depth.saturating_sub(1),
            "struct" => return GroupKind::RecordDecl,
            "enum" => return GroupKind::EnumDecl,
            "fn" | "if" | "else" | "while" | "for" | "match" | "unsafe" | "defer" | "errdefer"
            | "impl" | "interface" | "test" | "import" => return GroupKind::Block,
            ";" | "{" | "}" | "=>" => break,
            "," if angle_depth == 0 => break,
            _ => {}
        }
    }
    let previous = tokens[open - 1].text.as_str();
    if matches!(previous, ">" | ">>")
        || previous
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
    {
        GroupKind::RecordValue
    } else {
        GroupKind::Block
    }
}

fn is_cpp_import_group(tokens: &[Token], parent: &[Option<usize>], open: usize) -> bool {
    if tokens[open].text != "{" {
        return false;
    }
    let import = parent[open].unwrap_or(open);
    // Comments live in the gaps between tokens. Match the import header grammar.
    matches!(
        &tokens[..import],
        [.., cpp, import, _, from, header]
            if cpp.text == "cpp" && import.text == "import"
                && from.text == "from" && header.text.starts_with('"')
    )
}

fn gaps_contain_comment(source: &str, tokens: &[Token], open: usize, close: usize) -> bool {
    (open..close).any(|index| {
        let gap = &source[tokens[index].end..tokens[index + 1].offset];
        gap.contains("//") || gap.contains("/*")
    })
}

fn break_before(
    tokens: &[Token],
    parent: &[Option<usize>],
    opening: &[Option<usize>],
    groups: &[Option<Group>],
    previous: usize,
    index: usize,
) -> Option<bool> {
    let before = tokens[previous].text.as_str();
    let current = tokens[index].text.as_str();
    if before == "}" && current == "else" {
        return None;
    }
    if before == "{" && groups[previous].is_some_and(|group| group.multiline) {
        return Some(false);
    }
    if matches!(before, "(" | "[") && groups[previous].is_some_and(|group| group.multiline) {
        return Some(false);
    }
    if let Some(open) = opening[index]
        && groups[open].is_some_and(|group| group.multiline)
    {
        return Some(false);
    }
    if before == ","
        && (previous == 0 || tokens[previous - 1].text != "operator")
        && let Some(open) = parent[previous]
        && !is_cpp_import_group(tokens, parent, open)
        && groups[open].is_some_and(|group| group.multiline)
    {
        return Some(false);
    }
    if before == ";" {
        if let Some(open) = parent[previous] {
            if groups[open].is_some_and(|group| {
                group.multiline && matches!(group.kind, GroupKind::Block | GroupKind::MatchArm)
            }) {
                return Some(false);
            }
        } else {
            return Some(current != "use");
        }
    }
    let closing_record_value = opening[previous]
        .and_then(|open| groups[open])
        .is_some_and(|group| group.kind == GroupKind::RecordValue);
    if before == "}" && !closing_record_value && !matches!(current, ";" | "," | ")" | "]" | ".") {
        if parent[previous].is_none() && parent[index].is_none() {
            return Some(true);
        }
        if parent[previous] == parent[index] {
            return Some(false);
        }
    }
    None
}

fn inline_space(
    tokens: &[Token],
    groups: &[Option<Group>],
    previous: usize,
    index: usize,
    gap: &str,
) -> bool {
    let before = tokens[previous].text.as_str();
    let current = tokens[index].text.as_str();
    if matches!(current, "," | ";" | ":" | "." | ")" | "]") || matches!(before, "(" | "[" | ".") {
        return false;
    }
    if before == "{" && current == "}" {
        return false;
    }
    if before == ")" && matches!(current, "requires" | "ensures") {
        return true;
    }
    if current == "(" {
        return matches!(
            before,
            "if" | "while"
                | "match"
                | "return"
                | "mut"
                | "try"
                | "move"
                | "await"
                | "="
                | "->"
                | ":"
        ) || (!before
            .chars()
            .last()
            .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            && !matches!(before, ")" | "]" | ">")
            && !gap.is_empty());
    }
    if current == "[" && !matches!(before, ":" | "=" | "return") {
        return false;
    }
    if before == "{" || current == "}" {
        return true;
    }
    if before == ":" && previous > 0 && tokens[previous - 1].text == ":" {
        return false;
    }
    if current == "{" || before == "," || before == ":" || before == ";" {
        return true;
    }
    if before == "}" && current == "else" {
        return true;
    }
    if before == "(" && groups[previous].is_some_and(|group| group.multiline) {
        return false;
    }
    !gap.is_empty()
}

fn clean_lines(source: &str, newline: &str) -> String {
    let mut output = String::with_capacity(source.len() + 1);
    for line in source.split_inclusive('\n') {
        let (body, ending) = if let Some(body) = line.strip_suffix("\r\n") {
            (body, "\r\n")
        } else if let Some(body) = line.strip_suffix('\n') {
            (body, "\n")
        } else {
            (line, "")
        };
        let indent = body
            .bytes()
            .take_while(|byte| *byte == b' ' || *byte == b'\t')
            .count();
        let content = body[indent..].trim_end_matches([' ', '\t']);
        if !content.is_empty() {
            for byte in body[..indent].bytes() {
                if byte == b'\t' {
                    output.push_str("    ");
                } else {
                    output.push(' ');
                }
            }
            output.push_str(content);
        }
        output.push_str(ending);
    }
    if !output.ends_with('\n') {
        output.push_str(newline);
    }
    output
}

pub(crate) fn tokens_preserved(before: &[Token], after: &[Token]) -> bool {
    let mut old = 0;
    let mut new = 0;
    while old < before.len() && new < after.len() {
        if before[old].text == after[new].text {
            old += 1;
            new += 1;
        } else if after[new].text == ","
            && after
                .get(new + 1)
                .is_some_and(|token| matches!(token.text.as_str(), ")" | "]" | "}"))
            && before[old].text == after[new + 1].text
        {
            new += 1;
        } else {
            return false;
        }
    }
    old == before.len() && new == after.len()
}
