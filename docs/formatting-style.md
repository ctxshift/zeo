# Zeo default formatting style

This document defines the default layout applied by `zeo fmt` to Zeo source.
Project-level overrides may be added later; the default should remain stable.

## Indentation and lines

- Indent with four spaces per level. Do not use tabs or align continuation lines
  beneath an earlier argument.
- Aim for 100 columns. Break a line at a syntactic boundary when doing so makes
  it clearer. The limit is not an error: do not split a string literal, identifier,
  or comment solely to meet it.
- Remove trailing whitespace and end nonempty files with a newline. Preserve a
  file's existing LF or CRLF convention.
- Put one blank line between top-level declarations and between import groups
  and subsequent declarations. Inside a block, use at most one blank line to
  separate logical steps. Empty lines contain no whitespace.

## Delimiters and lists

- Keep a call, parameter list, tuple, or literal list on one line when it fits
  comfortably and its contents are simple.
- When a comma-separated list wraps, break immediately after the opening
  delimiter, put one item on each line at one additional indentation level, and
  put the closing delimiter on its own line. Add a trailing comma where Zeo's
  grammar permits one. Do not align items under the first item.
- Keep indexing and fixed-size array types such as `buffer[index]` and
  `[u8; 256]` inline; they are not comma-separated lists.
- Keep small record *values* on one line. A multiline record value follows the
  same one-field-per-line layout as a wrapped list. Record *declarations* put
  each field on its own line.

```zeo
extern C fn zstd_service_request_header(
    handle: RawPointer,
    name: RawPointer,
    name_length: usize,
    target: RawPointer,
    capacity: usize,
) -> NativeRead;

var result = new NativeRead { count: 0, code: -1, eof: 0 };

repr(C) struct NativeRead {
    pub count: usize,
    pub code: i32,
    pub eof: i32,
}
```

## Blocks

- Put the opening `{` on the declaration or control-flow line, the closing `}`
  on its own line, and `} else {` on one line.
- Put statements in function, `if`, loop, and `unsafe` blocks on separate lines.
- A `match` arm containing one short statement may stay on one line. Expand an
  arm with multiple statements or a long statement.

```zeo
match result {
    Result.Ok(value) => { return value; }
    Result.Err(error) => {
        core.storage.end(move storage);
        return Result.Err(error);
    }
}
```

Formatting must preserve Zeo's tokens apart from safe trailing commas, comments,
and program behavior. Where the grammar does not accept a trailing comma, the
formatter must not insert one. Formatter changes must be checked for idempotence
and on representative compiler and standard-library source.
