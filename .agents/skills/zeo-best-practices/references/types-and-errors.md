# Types, Enums, Magic Numbers, and Errors in Zeo

Detailed before/after patterns for `Z-ENUM-OVER-INT`, `Z-NAMED-CONST`,
`Z-NO-BOOL-PARAM`, `Z-OPTION-RESULT-OVER-SENTINEL`, `Z-STRUCT-OVER-OUTPARAMS`, and
`Z-EXACT-OVER-TRUNCATE`.

## 1. Replace magic IDs and lookup switches with an `enum` + `impl`

Brittle C-style dispatch splits a closed domain across unrelated numeric constants and
helper functions (`alg_id == 1`, `crypto_alg_want(alg_id)`), so every call site can pass
invalid integers and adding a variant means hunting down `if/else` chains.

**Before (brittle magic IDs + scattered conditionals):**

```zeo
fn crypto_alg_want(alg_id: i32) -> usize {
    if alg_id == 1 { return 20; }
    if alg_id == 2 { return 32; }
    if alg_id == 3 { return 64; }
    if alg_id == 4 { return 16; }
    return 0;
}
```

**After (type-safe `enum` + exhaustive `match` + single boundary decoder):**

```zeo
enum HashAlgorithm {
    Sha1,
    Sha256,
    Sha512,
    Md5,
}

impl HashAlgorithm {
    /// Decodes a wire/provider integer code once at the external boundary.
    pub fn from_code(code: i32) -> Option<HashAlgorithm> {
        if code == 1 { return Option.Some(HashAlgorithm.Sha1); }
        if code == 2 { return Option.Some(HashAlgorithm.Sha256); }
        if code == 3 { return Option.Some(HashAlgorithm.Sha512); }
        if code == 4 { return Option.Some(HashAlgorithm.Md5); }
        return Option.None();
    }

    pub fn digest_len(self: Self) -> usize {
        return match self {
            HashAlgorithm.Sha1 => 20,
            HashAlgorithm.Sha256 => 32,
            HashAlgorithm.Sha512 => 64,
            HashAlgorithm.Md5 => 16,
        };
    }

    pub fn bcrypt_name(self: Self) -> Text<'static> {
        return match self {
            HashAlgorithm.Sha1 => "SHA1",
            HashAlgorithm.Sha256 => "SHA256",
            HashAlgorithm.Sha512 => "SHA512",
            HashAlgorithm.Md5 => "MD5",
        };
    }
}
```

Now invalid IDs fail once in `from_code`, digest sizes and OS names stay paired in one
`impl`, and adding `Sha3_256` causes a compile error at every `match` until updated.

## 2. Name protocol, OS, and capacity constants

Module-level `const` bindings are evaluated at compile time and emit no static storage:

```zeo
// Win32 BCryptOpenAlgorithmProvider flag selecting HMAC instead of plain hashing.
const BCRYPT_ALG_HANDLE_HMAC_FLAG: u32 = 0x0000_0008;

// Maximum path length accepted for runtime NIF library loading.
const MAX_NIF_PATH_LEN: usize = 511;

// PRNG seed / multiplier per SplitMix/xorshift64* specification.
const XORSHIFT64_STAR_MULTIPLIER: u64 = 0x2545_F491_4F6C_DD1D;
```

## 3. Replace opaque `bool` flags and sentinel ints

**Before:**

```zeo
pub fn net_poll(fd: i32, want_write: bool, timeout_ms: i32) -> bool { ... }
pub fn net_recv_buf(fd: i32, buf: &mut [u8; 4096], max_len: usize) -> i32 { ... }
// Returns >0 bytes, 0 EOF, -2 would-block, -1 error!
```

**After:**

```zeo
enum PollInterest {
    Read,
    Write,
}

enum RecvError {
    WouldBlock,
    Closed,
    Failed,
}

fn net_poll_interest(interest: PollInterest) -> i32 {
    return match interest {
        PollInterest.Read => 0,
        PollInterest.Write => 1,
    };
}
```

Return `Option<usize>` or `Result<usize, RecvError>` internally instead of `-1`/`-2`
sentinels so callers cannot accidentally treat an error code as a byte count.

## 4. Use `std.num.exact` instead of manual range checks + `truncate`

**Before:**

```zeo
if dlen > 4294967295 {
    return false;
}
const count = std.num.truncate(u32, dlen);
```

**After:**

```zeo
const count = match std.num.exact(u32, dlen) {
    Option.Some(v) => v,
    Option.None => return false,
};
// Or inside Result<T, MyError>-returning functions where Err suits failure, or
// Option<T>-returning helpers with: `const count = try std.num.exact(u32, dlen);`
```

Notice `try` also unwraps `Option<T>` directly inside `Option<U>`-returning functions!
Keep `std.num.truncate` strictly for intentional bit extraction (`word >> 56`) or low
bits masking, never as an implicit substitute for bounds validation.

## 5. Return structs instead of multiple `&mut` out-parameters

**Before:**

```zeo
fn inspect(a: i32, out_len: &mut usize, out_arity: &mut u32) -> bool
```

**After:**

```zeo
struct NifSignature {
    pub mod_len: usize,
    pub fn_len: usize,
    pub arity: u32,
}

fn inspect(a: i32) -> Option<NifSignature>
```

Caller-supplied `&mut [u8; N]` or `SliceMut` remains the right choice when the caller
provides reusable output buffer storage to avoid allocation.

## 6. Wrap distinct scalar IDs and handles in newtype tuple structs

Prefer nominal tuple structs (`pub repr(transparent) derive(Eq, Ord) struct Port(private u16);`,
`pub resource struct Fd(private i32);`) over passing interchangeable raw `u16`/`i32` IDs:

```zeo
pub repr(transparent) derive(Eq, Ord) struct Port(private u16);

impl Port {
    pub fn new(raw: u16) -> Option<Port> {
        if raw == 0 {
            return Option.None;
        }
        return Option.Some(Port(raw));
    }

    pub fn raw(self: Self) -> u16 {
        return self.0;
    }
}
```

- Single-field non-resource structs (like `Port`, `NamedKey`, or nested wrappers around
  integers, `bool`, or `Text`) are accepted directly as `HashMap<K, V>` keys.
- Use `derive(Eq, Ord)` (or `derive(Eq)`) on value structs/enums for `==`/`!=`/`<`..`>=`,
  or write manual `impl Eq for Type { fn eq(left: &Self, right: &Self) -> bool { ... } }`
  / `impl Ord for Type { fn cmp(left: &Self, right: &Self) -> Order { ... } }` (`Order.Less`,
  `Order.Equal`, `Order.Greater`) — especially for custom equivalence (like `Rational`) or
  borrowing comparisons on `resource struct` handles without moving them.
- Use bare `Type { x, y }` (or `Type::<T> { ... }` / `Tuple::<T>(...)`) for construction,
  and keep non-`pub` fields (`private` or module-default) so outside callers must go
  through validated constructors.
