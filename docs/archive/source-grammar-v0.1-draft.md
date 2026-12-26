# Proposed source grammar for 0.1

## Status

This is the concrete source proposal authorized by Q78. Accepted spellings from Q56/Q74 are retained. Additional keywords, intrinsic names, and library names below are proposed for review. This is a language-design grammar, not a generated or tested parser, formal soundness proof, or promise that every library already exists. [The specification](language-spec-draft.md) controls semantics.

## Lexical conventions

Propose UTF-8 source files, case-sensitive ASCII identifiers initially, `//` line comments, and non-nesting `/* ... */` comments. Unicode is supported in string contents. A BOM may occur only at the start. Whitespace separates tokens but carries no block meaning. Statements use semicolons; blocks use braces. Trailing commas are accepted in comma-separated lists.

Integers use decimal, `0x`, `0o`, or `0b` spelling with underscores between digits. Floating literals use decimal fractions and/or decimal exponents; hexadecimal floating spelling is deferred. A leading minus is a unary operator, not part of a literal token. Context checks the complete signed constant so `-128` can initialize `i8` without first materializing positive `128` as `i8`. Untyped numeric literals have exact comptime values until a runtime type is selected. Under accepted Q80, a contextually typed floating literal explicitly constructs its value by rounding once with nearest/ties-even; out-of-range finite literal initialization is rejected. Lossy conversions of already-typed values remain explicit. Exact conversion of a literal checks its original exact value, not a contextually rounded intermediate.

`"text"` denotes an immutable UTF-8 view of static storage, with no allocation. `b"bytes"` denotes a byte view; byte strings support `\xNN`. Text strings additionally support `\u{...}` Unicode scalar escapes. Both support escaped quote/backslash, newline, carriage return, tab, and zero. Raw/multiline/interpolated string sugar is deferred. There is no implicit C terminator in either view. Lifetime names such as `'a` are distinct tokens; character-literal sugar is deferred.

Keywords appearing in the productions below are reserved. Built-in type names include `bool`, `void`, `never`, `type`, `i1` through `i128`, `u1` through `u128`, `isize`, `usize`, `f32`, and `f64`. `Result`, `Option`, and container names are library declarations. `true` and `false` are boolean literals. Context-dependent inference must yield one type; no arbitrary overload search resolves an ambiguous literal or call.

## Declaration grammar

Notation: `?` means optional, `*` means repeated, `|` means alternatives, and quoted text is a terminal. `list(X)` means a possibly empty comma-separated list with an optional trailing comma. `nonempty(X)` requires at least one element. Lexical names and literals follow the conventions above.

```ebnf
unit          = (import | cpp-import | declaration)* ;
import        = "use" path ("as" name)? ";" ;
cpp-import    = "cpp" "import" name "from" string "{" cpp-selection+ "}" ;
cpp-selection = qualified-cpp-name ("as" name)? ";" ;
qualified-cpp-name = cpp-identifier ("::" cpp-identifier)* cpp-template-args? ;
cpp-template-args = "<" nonempty(qualified-cpp-name) ">" ;
path          = name ("." name)* ;
visibility    = "pub" | "private" ;
attribute     = "@" name ("(" list(expression) ")")? ;
declaration   = attribute* visibility? (function | record | enumeration |
                interface | implementation | alias | constant | static_decl | foreign_block) ;
alias         = "type" name generic_params? "=" type_expr ";" ;
constant      = "const" name (":" type_expr)? "=" expression ";" ;
static_decl   = "static" "mut"? name ":" type_expr "=" expression ";" ;
record        = "resource"? "struct" name generic_params? where_clause?
                "{" list(field) "}" ;
field         = visibility? name ":" type_expr ;
enumeration   = "enum" name generic_params? where_clause?
                "{" list(variant) "}" ;
variant       = name ("(" nonempty(type_expr) ")" | "{" list(field) "}")? ;
function      = "comptime"? "unsafe"? "async"? "fn" name generic_params?
                "(" list(parameter) ")" "->" type_expr where_clause?
                (block | ";") ;
parameter     = name ":" type_expr ;
generic_params = "<" nonempty(generic_param) ">" ;
generic_param = lifetime | name (":" bounds)? |
                "comptime" name ":" type_expr ;
bounds        = type_expr ("+" type_expr)* ;
where_clause  = "where" nonempty(constraint) ;
constraint    = type_expr ":" bounds | lifetime ":" lifetime |
                type_expr "=" type_expr ;
interface     = "interface" name generic_params? where_clause?
                "{" interface_member* "}" ;
interface_member = "type" name (":" bounds)? ("=" type_expr)? ";" |
                "const" name ":" type_expr ("=" expression)? ";" |
                "static"? function ;
implementation = "impl" generic_params? type_expr ("for" type_expr)?
                 where_clause? "{" implementation_member* "}" ;
implementation_member = alias | constant | attribute* visibility? function ;
foreign_block = "extern" string "{" (foreign_function | foreign_global)* "}" ;
foreign_function = "unsafe"? "fn" name "(" list(parameter) ")"
                   "->" type_expr ";" ;
foreign_global = "var" name ":" type_expr ";" ;
```

`resource` explicitly designates cleanup obligations; aggregates also inherit field obligations. It is not a destructor declaration. A module may hide an owner's representation while exposing safe release functions. Primitive release/ownership assertions needed to implement those functions belong to audited unsafe code.

An inherent `impl Type` holds named methods. `impl Interface for Type` supplies an explicit interface implementation under package coherence. A receiver is an ordinary named parameter, conventionally `self: &Self`, `self: &mut Self`, or `self: Self`. `static` in an interface means **excluded from the dynamic view**, including generic or concrete-Self-dependent methods; it does not declare storage. Implementations repeat the compatible signature, not the `static` marker.

All dynamically callable methods take an erased shared or mutable receiver in this initial proposal. Consuming erased receivers need an explicit owned wrapper API. Bare native `async fn` interface methods are static-only; a dynamically callable ordinary method can return a specified erased task handle backed by explicit storage. Associated constants do not enter the vtable automatically. A default method can use them because its implementation is specialized for the concrete receiver.

Bodies omitted with `;` are allowed only in interface requirements, foreign declarations, and documentation API contracts, not as unresolved executable definitions. Proposed attributes include `@repr("C")`, `@packed`, `@align(N)`, `@inline`, and `@export("C", "symbol")`. Unknown attributes are errors. `@inline` explicitly permits observing a body across compilation units; it does not force an optimizer to inline. Other attribute semantics need explicit specification before use.

## Type grammar

```ebnf
type_expr     = named_type | reference | raw_pointer | slice | array |
                tuple_type | function_type | dynamic_type ;
named_type    = path generic_args? ;
generic_args  = "<" nonempty(type_arg) ">" ;
type_arg      = lifetime | type_expr | "comptime" expression |
                name "=" type_expr ;
reference     = "&" lifetime? "mut"? type_expr ;
raw_pointer   = "*" ("const" | "mut") type_expr ;
slice         = "[" type_expr "]" ;
array         = "[" type_expr ";" expression "]" ;
tuple_type    = "(" type_expr "," list(type_expr) ")" ;
function_type = "unsafe"? "fn" "(" list(type_expr) ")" "->" type_expr ;
dynamic_type  = "dyn" named_type ;
```

Array lengths are comptime nonnegative integers. Type arguments for value parameters carry a `comptime` prefix, for example `Ring<u8, comptime 256>`. Associated-type binding uses `dyn Reader<Error = IoError>`. Nested `>>` closes nested type arguments in type context.

Slices and dynamic interface types have no standalone by-value representation; use references or an explicit owning wrapper. Reference lifetimes can be omitted where inferable. Sized ordinary type parameters are the default in this proposal. Function-pointer types have fixed code-pointer representation and no hidden closure environment. Capturing closures have anonymous concrete value types; erasure requires an explicit interface adapter.

`'a: 'b` means that `'a` outlives `'b`. Returned borrows must be justified by signature relationships. A shared reborrow can shorten a lifetime, and an exclusive reborrow prevents conflicting use of its parent while live. No lifetime erasure at the FFI boundary makes a raw pointer safe automatically.

## Statements and expressions

```ebnf
block         = "{" statement* "}" ;
statement     = local | return_stmt | "yield" expression ";" | if_stmt | while_stmt | for_stmt |
                match_stmt | defer_stmt | "break" ";" | "continue" ";" |
                block | expression ";" ;
local         = ("const" | "var") name (":" type_expr)? ("=" expression)? ";" ;
return_stmt   = "return" expression? ";" ;
if_stmt       = "if" expression block ("else" (block | if_stmt))? ;
while_stmt    = "while" expression block ;
for_stmt      = "for" name "in" expression block ;
match_stmt    = "match" expression "{" match_arm* "}" ;
match_arm     = pattern ("if" expression)? "=>" block ","? ;
defer_stmt    = ("defer" | "errdefer") (block | expression ";") ;
expression    = assignment ;
assignment    = binary ("=" assignment)? ;
binary        = prefix (binary_operator prefix)* ;
prefix        = ("!" | "~" | "-" | "&" "mut"? | "*" |
                 "move" | "try" | "await") prefix | postfix ;
postfix       = primary ("(" list(expression) ")" |
                "." name | "[" expression "]" |
                "[" expression? ".." expression? "]" |
                "::<" nonempty(type_arg) ">")* ;
primary       = literal | "(" ")" | name | "(" expression ")" | tuple_value |
                array_value | record_value | closure | "unsafe" block |
                "comptime" block ;
tuple_value   = "(" expression "," list(expression) ")" ;
array_value   = "[" list(expression) "]" | "[" expression ";" expression "]" ;
record_value  = "new" named_type "{" list(name ":" expression) "}" ;
closure       = "async"? "[" list(capture) "]" "|" list(parameter_or_name)
                "|" block ;
capture       = "move" name | "&" "mut"? name ;
parameter_or_name = name (":" type_expr)? ;
pattern       = "_" | name | "move" name | "ref" "mut"? name | literal |
                path ("(" list(pattern) ")" | "{" list(name ":" pattern) "}")? |
                "(" pattern "," list(pattern) ")" ;
```

The `binary` production is resolved using this precedence table, from tightest to loosest. Binary operators are left-associative except comparisons, which do not chain. Assignment is right-associative. Prefix operators bind inside binary expressions and outside postfix expressions. `new` makes record literals unambiguous next to control-flow blocks.

| Precedence | Operators |
| --- | --- |
| Multiplicative | `* / %` |
| Additive | `+ -` |
| Shift | `<< >>` |
| Bitwise AND / XOR / OR | `&`, then `^`, then `\|` |
| Comparison | `== != < <= > >=` |
| Logical AND / OR | `&&`, then `\|\|` |
| Assignment | `=` |

Logical operators short-circuit and require booleans. Assignment produces `void`. Compound assignment and implicit conversion operators are omitted initially. An expression statement producing an owning value must consume or transfer it; merely omitting a binding does not satisfy cleanup.

`const` means a non-reassignable binding, not necessarily comptime execution. `var` permits reassignment. Locals without initializers require an explicit type and definite initialization before use. A module-level `const` initializer is comptime. The proposed `static` declaration spells Q79's accepted separate storage facility: its initializer must execute at comptime, and it has no startup constructor or shutdown destructor. Safe shared access must satisfy the type's sharing contract; shared mutation uses explicit synchronization/interior mutability. `static mut` requires unsafe access and still imposes aliasing/concurrency obligations. Initial-language statics cannot silently acquire resource-release obligations; owned application state remains explicitly initialized and shut down by the entry point.

Normal function blocks use explicit `return`; reaching their end yields `void` only. `()` is the value of type `void`. `unsafe { ... }` and `comptime { ... }` expressions use `yield` to produce a block value; `return` continues to target the enclosing function. `yield` is valid only within a value-producing block. Deferred blocks cannot use control flow to escape to an enclosing context; nested functions keep their own control flow. Defers run in reverse registration order along structured exits; errdefer runs only on error return, including typed cancellation, not panic.

`move` consumes an existing non-copy place. Fresh temporaries transfer directly. Fields can move separately when the remaining field obligations are tracked. Assignment cannot overwrite a live owner. An unconditional deferred use reserves the required owner through cleanup; deferred `move` occurs when cleanup executes. An error-only deferred use must be valid on every subsequent error path.

`match move value` consumes the subject; every owning payload must be bound/consumed on the selected arm. `_` cannot discard an owner. `match &value` and `match &mut value` borrow, with `ref`/`ref mut` payload bindings. Plain names bind immutable copies of copyable payloads; they do not implicitly consume owners. The initial executable variant slice supports these copy bindings, unit/positional/named variant patterns, and `_` fallbacks; consuming and borrowing patterns follow with ownership and lifetime checking. Guard-false paths do not consume payloads; an owning move occurs only after its guard succeeds. Guarded cases do not count toward exhaustiveness. `for` consumes its iterable only when explicitly passed with `move`; the initial standard iterators over references yield borrows.

## Comptime and primitive operations

Ordinary functions can execute at comptime when all executed operations are eligible. `comptime` parameters specialize on values; generic type parameters name types. `comptime { ... }` requires evaluation there rather than relying on optimizer constant folding. Target layouts and widths follow the selected target, not the compiler host.

`comptime fn` explicitly marks a generator whose concrete reflected/generated operations are checked per relevant instantiation. An ordinary constrained generic cannot gain undeclared capabilities by invoking reflection on its unknown type. Generator functions cannot be `unsafe` or `async` in this initial controlled evaluator. Comptime can construct types and functions; execution must still terminate within configured resource limits.

Propose compiler-provided `meta` operations for visible fields/declarations, type construction, and typed function construction. Like existing intrinsic families, they must live under an explicitly imported `core` or `std` namespace. These consume/produce structured semantic values, not source text or runtime reflection objects. A type constructor such as `core.meta.record(fields)` returns a type. A function builder produces checked typed operations with definition-site lookup; splicing arbitrary text is not supported. Their exhaustive API is a compiler-library design follow-up, and no undocumented builder operation is implied by examples.

Named primitive families make exceptional behavior explicit under an imported package namespace, such as `std.num.checked_add`, `std.num.wrapping_add`, `std.num.saturating_add`, `std.num.exact`, `std.num.assert_exact`, `std.num.truncate`, `std.num.round`, and `std.num.fma` after `use std;`. Core uses `use core;` and `core.num.*`. A bare `num.*` is a compile error. `std.num.round` takes an explicit rounding mode. `std.num.to_bits(value)` returns the exact `u32` bits of an `f32` or `u64` bits of an `f64`; `std.num.from_bits(f32, bits)` and `std.num.from_bits(f64, bits)` are their exact inverses. They preserve signed zero, infinities, and NaN payloads without numeric conversion. Packed fields use value reads/writes; obtaining an aligned reference requires proof of alignment. Raw pointer dereference, uninitialized-storage assertions, foreign calls without safe contracts, and source-local unchecked arithmetic require specific unsafe operations. Separately, an explicit unchecked build may omit implicit dynamic guards throughout the source dependency graph under [ADR-0035](../adrs/0035-explicit-unchecked-builds.md); it does not relax compile-time restrictions on raw pointer or foreign operations.

## Deliberate limits of this draft

This grammar describes the proposed core, not every future convenience. It does not introduce classes, inheritance, exceptions, runtime reflection, macros, hidden allocators, arbitrary higher-kinded types, or unrestricted overload resolution. Foreign variadics, inline assembly syntax, thread-local definitions, and interrupt attributes need platform-specific contracts before being exposed. They remain explicit follow-up work; C wrappers provide an initial route where appropriate. The worked examples and conformance cases are the next review surface for semantic gaps.
