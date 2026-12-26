# Zeo Source Grammar

This reference describes concrete Zeo syntax. The lexer and parser live in
[self-hosted Zeo](../../compiler/src/parser/) and the
[Rust reference](../../src/frontend/syntax/). The [language tour](../guides/language-tour.md)
introduces the constructs and their checking rules.

## Lexical conventions

Source files are UTF-8, with an optional leading BOM (`U+FEFF`). Whitespace separates tokens and carries no indentation or block meaning. Line comments use `//` to end of line; block comments use non-nesting `/* ... */`.

- **Identifiers**: `[A-Za-z_][A-Za-z0-9_]*`, case-sensitive, excluding reserved keywords.
- **Reserved keywords**: `fn`, `const`, `var`, `return`, `if`, `else`, `while`, `break`, `continue`, `true`, `false`, `pub`, `private`, `use`, `cpp`, `import`, `from`, `as`, `type`, `static`, `mut`, `resource`, `struct`, `enum`, `interface`, `impl`, `for`, `in`, `comptime`, `unsafe`, `async`, `where`, `extern`, `yield`, `match`, `defer`, `errdefer`, `move`, `try`, `await`, `ref`, `dyn`, `closure`.
  - `yield` is a reserved keyword not currently active in statements.
  - `law`, `requires`, and `ensures` are contextual keywords in law declarations. The clause keywords also appear in function contracts.
  - `c`, `export`, `repr`, `local`, `portable`, `inline`, `test`, `own`, `macro`, `C`, `packed`, `align`, `dispatch` (before `match`), and `tail` (before `return`) are contextual keywords recognized in their declaration, statement, or expression positions.
  - `comptime`, `test`, and `closure` are permitted as segment names after `.` in qualified paths and field accesses (for example, `std.comptime.eval` or `std.closure.call`).
- **Lifetimes**: `'name` (`'` followed by `[A-Za-z_][A-Za-z0-9_]*`). Also used as loop labels (`'label: while ...`, `'label: for ...`, `break 'label;`, `continue 'label;`).
- **Numeric literals**:
  - Integer literals: decimal digits or `0x`, `0o`, `0b` prefixed digits, with `_` separators.
  - Floating-point literals: decimal digits with `.digits` and/or `e`/`E` exponent (with optional `+`/`-`).
  - A unary `-` immediately preceding a numeric literal in expression or type-argument position folds into that literal token so boundary values such as `-128` for `i8` are checked at full precision.
- **String and byte literals**:
  - `"..."`: UTF-8 `Text` literal. Supports escapes `\0`, `\n`, `\r`, `\t`, `\"`, `\'`, `\\`, `\xNN`, and `\u{...}` (1 to 6 hex digits). Unescaped newlines are rejected.
  - `b"..."`: `Slice` byte literal. Supports ASCII bytes and the byte escapes above (except `\u{...}`).
  - `b'...'`: `u8` byte character literal using the same byte escapes, decoding to exactly one byte.
- **Multi-character operators**: `->`, `=>`, `..`, `==`, `!=`, `<=`, `>=`, `&&`, `||`, `<<`, `>>`, `+=`, `-=`, `*=`, `/=`, `%=`, `&=`, `|=`, `^=`, `<<=`, `>>=` (and `::` in `::<`).

## Notation

`?` denotes optional, `*` denotes zero or more, `+` denotes one or more, `|` denotes alternatives, and quoted text is a terminal token. `list(X)` denotes zero or more comma-separated `X` items with an optional trailing comma (`)` / `]` / `}` terminates the list). `generic_params`, `generic_args`, `::<...>`, and `closure[...]` lists require commas between items without a trailing comma; nested closing `>>` tokens in generic parameter and argument lists are automatically split into two `>` closers.

## Declaration grammar

```ebnf
unit            = top_item* ;
top_item        = import_decl | c_import | cpp_import | test_decl | law_decl |
                  visibility? (const_decl | static_decl | schema_decl |
                  comptime_struct | comptime_fn | foreign_decl |
                  struct_decl | enum_decl | interface_decl | impl_decl |
                  fn_decl) ;

import_decl     = "use" path ("as" name)? ";" ;
law_decl        = "law" name "(" list(parameter) ")"
                  ("requires" "(" expression ")")?
                  "ensures" "(" expression ")" ";" ;
c_import        = "c" "import" name "from" string "{" c_selection+ "}" ;
c_selection     = "macro"? name ("as" name)? ";" ;
cpp_import      = "cpp" "import" name "from" string
                  (";" | "{" cpp_import_item+ "}") ;
cpp_import_item = cpp_selection | "catch" cpp_name "as" name ";"
                  | "capture" "what" ";" ;
cpp_selection   = ("macro" | "value") cpp_name ("as" name)? ";"
                  | cpp_name cpp_signature? ("as" name)? ";"
                  | cpp_name ("as" name)? "{" cpp_member+ "}" ;
cpp_member      = cpp_member_name cpp_signature? ("as" name)? ";"
                  | cpp_member_template cpp_signature "as" name ";" ;
cpp_signature   = "(" cpp_type_list? ")" "const"? ;
cpp_type_list   = cpp_type ("," cpp_type)* ;
cpp_member_name = name | "operator" cpp_operator ;
cpp_operator    = name | "()" | "[]" | "+" | "-" | "*" | "/" | "%" | "^"
                  | "&" | "|" | "~" | "!" | "=" | "<" | ">" | "+=" | "-="
                  | "*=" | "/=" | "%=" | "^=" | "&=" | "|=" | "<<" | ">>"
                  | "<<=" | ">>=" | "==" | "!=" | "<=" | ">=" | "<=>"
                  | "&&" | "||" | "++" | "--" | "," | "->" | "->*" ;
test_decl       = "test" string block ;

visibility      = "pub" | "private" ;
path            = name ("." (name | "comptime" | "test" | "closure"))* ;

const_decl      = "const" name ":" type_expr "=" expression ";" ;
static_decl     = "static" "mut"? name ":" type_expr "=" expression ";" ;
schema_decl     = "schema" name "=" expression ";" ;
comptime_struct = "comptime" "struct" name "=" expression ";" ;
comptime_fn     = "comptime" "fn" name generic_params? "(" list(parameter) ")"
                  "->" type_expr where_clause? "=" expression ";" ;
foreign_decl    = ("extern" | "export") "C" "fn" name "(" list(parameter) ")"
                  "->" type_expr where_clause? (";" | block) ;

repr_attr       = "repr" "(" ("transparent" |
                  "C" ("," ("packed" | "align" "(" integer ")"))?) ")" ;
derive_attr     = "derive" "(" derive_opt ("," derive_opt)* ","? ")" ;
derive_opt      = "Eq" | "Ord" ;
decl_modifiers  = (repr_attr | derive_attr)* ;
struct_decl     = decl_modifiers "local"? "resource"? "struct" name generic_params?
                  ("{" list(field) "}" | "(" list(tuple_field) ")" ";") ;
field           = visibility? name ":" type_expr ;
tuple_field     = visibility? type_expr ;

enum_decl       = derive_attr? "enum" name generic_params? "{" list(variant) "}" ;
variant         = name ("(" list(type_expr) ")" | "{" list(field) "}")? ;

interface_decl  = "interface" name "{" interface_member* "}" ;
interface_member = "type" name ("=" type_expr)? ";" |
                   "const" name ":" type_expr ("=" expression)? ";" |
                   fn_signature (";" | block) ;

impl_decl       = "impl" generic_params? (path "for")? type_expr
                  "{" impl_member* "}" ;
impl_member     = "type" name "=" type_expr ";" |
                  "const" name ":" type_expr "=" expression ";" |
                  fn_decl ;

fn_decl         = "inline"? "portable"? "async"? fn_signature block ;
fn_signature    = "fn" name generic_params? "(" list(parameter) ")"
                  "->" type_expr where_clause? ;
parameter       = name ":" type_expr ;

generic_params  = "<" generic_param ("," generic_param)* ">" ;
generic_param   = lifetime |
                  "comptime" name ":" type_expr |
                  name (":" path ("+" path)*)? ;
where_clause    = "where" lifetime ":" lifetime ("," lifetime ":" lifetime)* ;
```

Notes on declarations:

- An inline `law` has a file-local name and typed parameters. `zeo verify` resolves its predicates as Boolean expressions in the declaring file. See [inline verification](../guides/source-verification.md#check-inline-laws) for the checked semantics and proof workflow.
- `extern C fn ...;` requires a semicolon without a body; `export C fn ... { ... }` requires a body block. Neither allows generic parameters or `inline`.
- `repr(C, align(N))` requires `N` to be a decimal power of two up to `8192`. `packed` and `align(N)` cannot be combined. `repr(transparent)` requires a struct with exactly one field and cannot be combined with `C` options.
- `derive(Eq, Ord)` applies only to non-resource `struct` and `enum` declarations (`repr` and `derive` may appear in either order before `struct`).
- `local` applies only to `struct` or `resource struct` declarations.
- `portable` applies only to `async fn` declarations. `async` is rejected on interface requirements and `impl` methods.
- `inline` requests explicit cross-unit C inlining for `iteration` builds (`inline` requires a body block and cannot combine with `async`, `extern C`, or `export C`).
- Generic parameters (`<...>`), including interface bounds (`T: Bound1 + Bound2`), `comptime` value parameters (`comptime N: usize`), and lifetime parameters (`'a`), are supported symmetrically on `fn`, `struct`, `enum`, and `impl` declarations.
- `impl` supports both interface implementations (`impl ... Interface for Type`) and inherent blocks (`impl ... Type`, with optional visibility modifiers on individual inherent methods).

Inside a C++ selection block, `value` is a modifier when the next token starts a C++ name. It cannot be combined with `macro` or a member block. Selections named `value`, such as `value;`, `value as item;`, and `value { size; }`, keep their ordinary meaning. Inside a class member block, `value` is an ordinary member name.

The top-level items `catch Type as Variant;` and `capture what;` configure
[C++ exception translation](cpp-interop.md#mapping-exceptions-and-capturing-messages)
for the import. A block containing only these items infers the selected C++
declarations from uses of the alias, just like a semicolon import.

`cpp_type` is a C++ parameter type spelling. It accepts qualified and
templated names, type qualifiers, pointers, references, and abstract
declarators. C++ validates the type spelling and Zeo checks whether the adjusted
parameter type has a supported ABI. A sole `void` is equivalent to an empty
list. A trailing `const` is valid only on instance methods. The parentheses in
the operator name `operator()` come before any signature, as in
`operator()() const as invoke;`.
A `cpp_member_template` is an unqualified member name followed by explicit C++
template arguments in angle brackets, as in `get<std::int64_t>() const as get_i64;`.
The argument spelling follows the same rules as for templates in `cpp_name`.

## Type grammar

```ebnf
type_expr       = array_type | tuple_type | reference_type | applied_type |
                  integer_token | lifetime ;
array_type      = "[" type_expr ";" length_token "]" ;
length_token    = path | numeric_literal ;
tuple_type      = "(" type_expr "," list(type_expr) ")" ;
reference_type  = "&" lifetime? "mut"? type_expr ;
applied_type    = path ("<" type_arg ("," type_arg)* ">")? ;
type_arg        = "comptime"? ("true" | "false" | type_expr) ;
```

Notes on types:

- Primitive types are `bool`, `void`, `i1`–`i128`, `u1`–`u128`, `isize`, `usize`, `f32`, and `f64`.
- Integer tokens (including negative `-digits` tokens) and `lifetime` tokens are valid in `type_expr` so `comptime` value arguments (such as `Fixed<i32, comptime 8>` or `Fixed<i32, 8>`) and lifetimes (such as `Closure<'a, add, 1>` or `RefBox<'a, T>`) parse uniformly inside `<...>`.
- Slices (`Slice`, `SliceMut`), UTF-8 text (`Text`), raw pointers (`RawPointer`), closures (`Closure<...>`), and dynamic interface views (`View<...>`, `ViewMut<...>`, `OwnedView<...>`) are written as named/applied types rather than separate `*const T`, `[T]`, or `dyn Interface` type syntax.
- `Option`, `Result`, `Slice`, `SliceMut`, and `Text` support borrow-bearing payloads and fields inside `struct`, `enum`, and tuple containers.

## Statements and expressions

```ebnf
block           = "{" statement* expression? "}" ;
statement       = "unsafe" block |
                  ("defer" | "errdefer") (block | expression ";") |
                  ("const" | "var") name (":" type_expr)? ("=" expression)? ";" |
                  "tail" "return" expression ";" |
                  "return" expression? ";" |
                  if_stmt |
                  (lifetime ":")? "while" expression block |
                  (lifetime ":")? "for" name "in" expression ".." expression block |
                  "dispatch"? "match" expression "{" match_arm* "}" |
                  "break" lifetime? ";" |
                  "continue" lifetime? ";" |
                  block |
                  expression ";" ;

if_stmt         = "comptime"? "if" expression block ("else" (block | if_stmt))? ;
if_expr         = "comptime"? "if" expression block "else" (block | if_expr) ;
match_expr      = "match" expression "{" match_arm* "}" ;
match_arm       = path pattern_args? ("if" expression)? "=>" (block | expression) ","? ;
pattern_args    = "(" list(name) ")" | "{" list(name (":" name)?) "}" ;

expression      = assignment ;
assignment      = binary (assign_op assignment)? ;
assign_op       = "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>=" ;
binary          = prefix (binary_op prefix)* ;
prefix          = closure_expr | dyn_expr |
                  ("try" | "move" | "await" | "&" "mut"? | "*" | "!" | "-" | "~") prefix |
                  postfix ;
closure_expr    = "closure" "[" (capture ("," capture)*)? "]" path ;
capture         = ("&" "mut"? | "move") expression ;
dyn_expr        = "dyn" "own"? path "(" expression ")" ;

postfix         = primary ( "." (name | integer | "comptime" | "test" | "closure") |
                            "::<" specialize_arg ("," specialize_arg)* ">" |
                            "{" list(field_init) "}" |
                            "[" expression "]" |
                            "(" list(expression) ")" )* ;
field_init      = name (":" expression)? ;
specialize_arg  = "comptime" prefix | "true" | "false" | type_expr ;

primary         = if_expr |
                  match_expr |
                  "[" list(expression) "]" |
                  "[" expression ";" length_token "]" |
                  "(" ")" |
                  "(" expression ")" |
                  "(" expression "," list(expression) ")" |
                  literal |
                  name |
                  "comptime" ;
```

### Operator precedence

From tightest to loosest:

| Precedence | Operators | Associativity |
| --- | --- | --- |
| Postfix | `.` `::<...>` `[]` `()` | Left |
| Prefix | `try` `move` `await` `&` `&mut` `*` `!` `-` `~` | Right |
| Multiplicative | `*` `/` `%` | Left |
| Additive | `+` `-` | Left |
| Shift | `<<` `>>` | Left |
| Bitwise AND | `&` | Left |
| Bitwise XOR | `^` | Left |
| Bitwise OR | `\|` | Left |
| Comparison | `==` `!=` `<` `<=` `>` `>=` | Non-chaining |
| Logical AND | `&&` | Left (short-circuiting) |
| Logical OR | `\|\|` | Left (short-circuiting) |
| Assignment | `=` `+=` `-=` `*=` `/=` `%=` `&=` `\|=` `^=` `<<=` `>>=` | Right |

Notes on statements and expressions:

- Comparisons cannot be chained (`a < b < c` is a syntax error); use parentheses or `&&`.
- Compound assignments (`+=`, `-=`, `*=`, `/=`, `%=`, `&=`, `|=`, `^=`, `<<=`, `>>=`) mutate assignable places using the same checked integer/float rules as the corresponding binary operator.
- `if`/`else` and `match` may appear in expression position, producing the value of each branch's tail expression (or diverging via `return`, `break`, or `continue`). `comptime if` evaluates its condition at compile time and only checks/lowers the taken branch. `match` arms accept either a block `=> { ... }` or a single-expression shorthand `=> expr,`.
- `for i in start..end` binds immutable `i` over the half-open integer range `[start, end)`. Both `while` and `for` loops accept an optional `'label:` prefix targeted by `break 'label;` and `continue 'label;`.
- `dispatch match` lowers spans up to 1024 (4096 when dense) to jump tables and, as the trailing statement of a `while` loop with a small threadable preamble, emits direct-threaded per-arm computed-goto dispatch on GCC/Clang with a jump-table `switch` on MSVC. `tail return call(...)` requests tail-call lowering on direct and callback calls.
- `try` unwraps `Result<T, E>` (returning `Result.Err` on error) or `Option<T>` (returning `Option.None` on `Option.None`) inside a function returning a matching `Result` or `Option` type.
- `closure[...]` requires every capture expression to start with `&` (including `&mut`) or `move`.
- `std.closure.call(...)` and `std.comptime.eval(...)` parse through qualified path lookup (`closure.` and `comptime` are accepted in name/postfix positions).
- Local `var` bindings of `&T`, `&mut T`, `Slice`, `SliceMut`, and `Text` support reassignment across branches and loops under borrow-origin tracking.
- When a place of type `&'a mut T` is passed as a call argument to a parameter expecting `&'b mut T`, the compiler implicitly reborrows it as `&mut *arg`.
- Compiler primitives require an explicit import. A standalone file can use `use intrinsic;` and call `intrinsic.mem.len(slice)`. Projects can also access primitives through their declared standard-library packages, for example `use core;` and `core.num.wrapping_add(a, b)`.
