
#include <float.h>
#if defined(__wasm__) && !defined(__wasi__)
#define ZEO_WASI_FLOAT 1

static inline uint64_t zeo_fma_round(const uint64_t *sum, int top, int shift) {
    int word = shift / 64;
    int offset = shift % 64;
    uint64_t rounded = sum[word] >> offset;
    if (offset != 0 && word < top) {
        rounded |= sum[word + 1] << (64 - offset);
    }

    int guard_word = (shift - 1) / 64;
    uint64_t guard = UINT64_C(1) << ((shift - 1) % 64);
    if ((sum[guard_word] & guard) != 0) {
        uint64_t sticky = sum[guard_word] & (guard - 1);
        for (int i = 0; i < guard_word && sticky == 0; ++i) {
            sticky = sum[i];
        }
        rounded += sticky != 0 || (rounded & 1) != 0;
    }
    return rounded;
}

static inline uint64_t zeo_fma_bits(uint64_t x, uint64_t y, uint64_t z,
                                    int fraction_bits, int bias,
                                    uint64_t *sum, int words) {
    uint64_t hidden_bit = UINT64_C(1) << fraction_bits;
    uint64_t fraction_mask = hidden_bit - 1;
    uint64_t infinity = (uint64_t)(2 * bias + 1) << fraction_bits;
    uint64_t sign = infinity + hidden_bit;
    uint64_t quiet_nan = infinity | (hidden_bit >> 1);
    uint64_t product_sign = (x ^ y) & sign;
    uint64_t addend_sign = z & sign;
    uint64_t a = x & (sign - 1);
    uint64_t b = y & (sign - 1);
    uint64_t c = z & (sign - 1);

    if (a > infinity || b > infinity || c > infinity) return quiet_nan;
    if (a == infinity || b == infinity) {
        if (a == 0 || b == 0 || (c == infinity && product_sign != addend_sign)) {
            return quiet_nan;
        }
        return infinity | product_sign;
    }
    if (c == infinity) return z;
    if (a == 0 || b == 0) return c == 0 ? product_sign & addend_sign : z;

    // Scale both terms in units of the square of the least subnormal.
    // An encoded exponent of 0 or 1 gives the same scale for the significand.
    int ea = (int)(a >> fraction_bits);
    int eb = (int)(b >> fraction_bits);
    int ec = (int)(c >> fraction_bits);
    a = (a & fraction_mask) | (ea == 0 ? 0 : hidden_bit);
    b = (b & fraction_mask) | (eb == 0 ? 0 : hidden_bit);
    c = (c & fraction_mask) | (ec == 0 ? 0 : hidden_bit);
    int subnormal_shift = bias + fraction_bits - 1;
    int product_shift = (ea == 0 ? 0 : ea - 1) + (eb == 0 ? 0 : eb - 1);
    int addend_shift = subnormal_shift + (ec == 0 ? 0 : ec - 1);

    // Multiply 53-bit significands using 32-bit halves to avoid compiler-rt calls.
    uint64_t low = (a & UINT32_MAX) * (b & UINT32_MAX);
    uint64_t middle = (a >> 32) * (b & UINT32_MAX) + (low >> 32);
    uint64_t cross = (a & UINT32_MAX) * (b >> 32) + (middle & UINT32_MAX);
    uint64_t high = (a >> 32) * (b >> 32) + (middle >> 32) + (cross >> 32);
    low = (cross << 32) | (low & UINT32_MAX);

    int p = product_shift % 64;
    int q = addend_shift % 64;
    uint64_t product[] = {
        low << p,
        (high << p) | (p == 0 ? 0 : low >> (64 - p)),
        p == 0 ? 0 : high >> (64 - p),
    };
    uint64_t addend[] = { c << q, q == 0 ? 0 : c >> (64 - q) };

    // Accumulate using the product's sign as the positive direction.
    // Add the two's complement of the addend when the signs differ.
    uint64_t invert = product_sign == addend_sign ? 0 : UINT64_MAX;
    uint64_t carry = invert & 1;
    for (int i = 0; i < words; ++i) {
        unsigned pi = (unsigned)(i - product_shift / 64);
        unsigned qi = (unsigned)(i - addend_shift / 64);
        uint64_t lhs = pi < 3 ? product[pi] : 0;
        uint64_t rhs = (qi < 2 ? addend[qi] : 0) ^ invert;
        uint64_t pair = lhs + rhs;
        sum[i] = pair + carry;
        carry = (pair < lhs) || (sum[i] < pair);
    }

    if ((sum[words - 1] >> 63) != 0) {
        product_sign ^= sign;
        carry = 1;
        for (int i = 0; i < words; ++i) {
            sum[i] = ~sum[i] + carry;
            carry = sum[i] < carry;
        }
    }
    int top = words - 1;
    while (top >= 0 && sum[top] == 0) --top;
    if (top < 0) return 0;

    int highest = top * 64 + 63 - __builtin_clzll(sum[top]);
    int shift = highest - fraction_bits;
    if (shift < subnormal_shift) shift = subnormal_shift;
    uint64_t significand = zeo_fma_round(sum, top, shift);
    // Adding the leading bit here carries into the exponent for normal
    // results, including when rounding crosses a binade or overflows.
    uint64_t bits = ((uint64_t)(shift - subnormal_shift) << fraction_bits) + significand;
    return product_sign | (bits >= infinity ? infinity : bits);
}

// Leave room for a carry and a sign bit above the product range: [-298, 255]
// for binary32 and [-2148, 2047] for binary64 (exponents of the extreme bits).
static inline float zeo_freestanding_fmaf(float x, float y, float z) {
    uint32_t a, b, c;
    uint64_t sum[9];
    __builtin_memcpy(&a, &x, sizeof(a));
    __builtin_memcpy(&b, &y, sizeof(b));
    __builtin_memcpy(&c, &z, sizeof(c));
    uint32_t bits = (uint32_t)zeo_fma_bits(a, b, c, 23, 127, sum, 9);
    float result;
    __builtin_memcpy(&result, &bits, sizeof(result));
    return result;
}

static inline double zeo_freestanding_fma(double x, double y, double z) {
    uint64_t a, b, c;
    uint64_t sum[66];
    __builtin_memcpy(&a, &x, sizeof(a));
    __builtin_memcpy(&b, &y, sizeof(b));
    __builtin_memcpy(&c, &z, sizeof(c));
    uint64_t bits = zeo_fma_bits(a, b, c, 52, 1023, sum, 66);
    double result;
    __builtin_memcpy(&result, &bits, sizeof(result));
    return result;
}

#define fmaf zeo_freestanding_fmaf
#define fma zeo_freestanding_fma
#elif defined(__wasm32__) && defined(__wasi__)
#include <string.h>
#include <math.h>
#define ZEO_WASI_FLOAT 1
#elif defined(__x86_64__) || defined(_M_X64) || (defined(_M_ARM64) && !defined(_M_ARM64EC)) || \
      (defined(__aarch64__) && ((defined(__linux__) && (defined(__GNUC__) || defined(__clang__))) || \
                              (defined(__ENVIRONMENT_MAC_OS_X_VERSION_MIN_REQUIRED__) && defined(__clang__))))
#include <string.h>
#include <math.h>
#define ZEO_WASI_FLOAT 0
#if (defined(__x86_64__) || defined(_M_X64)) && !defined(ZEO_FLOAT_FAST) && !defined(ZEO_HAS_FLOAT_ENV)
#include <fenv.h>
#include <xmmintrin.h>
#endif
#else
#error "strict floating-point support requires a validated target (x86-64, Arm64 Linux/macOS/Windows, or wasm)"
#endif
#if !defined(ZEO_FLOAT_FAST)
#if defined(__FAST_MATH__) || defined(_M_FP_FAST) || defined(_M_FP_CONTRACT) || (defined(__FINITE_MATH_ONLY__) && __FINITE_MATH_ONLY__ > 0)
#error "strict floating-point support requires fast-math, finite-math-only, and implicit contraction to be disabled"
#endif
_Static_assert(FLT_RADIX == 2 && FLT_MANT_DIG == 24 && DBL_MANT_DIG == 53 &&
               FLT_MAX_EXP == 128 && DBL_MAX_EXP == 1024 &&
               FLT_MIN_EXP == -125 && DBL_MIN_EXP == -1021 &&
               FLT_HAS_SUBNORM == 1 && DBL_HAS_SUBNORM == 1 && FLT_EVAL_METHOD == 0 &&
               sizeof(float) == 4 && sizeof(double) == 8,
               "strict floating-point support requires IEEE binary32/binary64 and gradual underflow");
#ifdef _MSC_VER
#pragma float_control(precise, on, push)
#pragma fenv_access(on)
#pragma fp_contract(off)
#endif
#else
_Static_assert(FLT_RADIX == 2 && FLT_MANT_DIG == 24 && DBL_MANT_DIG == 53 &&
               FLT_MAX_EXP == 128 && DBL_MAX_EXP == 1024 &&
               FLT_MIN_EXP == -125 && DBL_MIN_EXP == -1021 &&
               sizeof(float) == 4 && sizeof(double) == 8,
               "floating-point support requires IEEE binary32/binary64 layout");
#endif

#define ZEO_FLOAT_COMMON(BITS, TYPE, UINT, SIGN, EXPONENT, FRACTION, FMA) \
typedef struct { UINT bits; int error; } zeo_f##BITS##_number; \
static inline UINT zeo_f##BITS##_bits(TYPE value) { UINT bits; memcpy(&bits, &value, sizeof(bits)); return bits; } \
static inline TYPE zeo_f##BITS##_literal(UINT bits) { TYPE value; memcpy(&value, &bits, sizeof(value)); return value; } \
static inline bool zeo_f##BITS##_classify(unsigned op, TYPE value) { \
    UINT bits; memcpy(&bits, &value, sizeof(bits)); \
    if (op == 0) return (bits & EXPONENT) == EXPONENT && (bits & FRACTION) != 0; \
    if (op == 1) return (bits & EXPONENT) == EXPONENT && (bits & FRACTION) == 0; \
    return (bits & SIGN) != 0; \
} \
static inline TYPE zeo_f##BITS##_fma(TYPE a, TYPE b, TYPE c) { \
    TYPE x = a, y = b, z = c, result = FMA(x, y, z); return result; \
}
ZEO_FLOAT_COMMON(32, float, uint32_t, UINT32_C(2147483648), UINT32_C(2139095040), UINT32_C(8388607), fmaf)
ZEO_FLOAT_COMMON(64, double, uint64_t, UINT64_C(9223372036854775808), UINT64_C(9218868437227405312), UINT64_C(4503599627370495), fma)
#undef ZEO_FLOAT_COMMON

#if !defined(ZEO_FLOAT_FAST)
#define ZEO_FLOAT_STRICT(BITS, TYPE, UINT, SIGN) \
static inline TYPE zeo_f##BITS##_neg(TYPE value) { UINT bits; memcpy(&bits, &value, sizeof(bits)); return zeo_f##BITS##_literal(bits ^ SIGN); } \
static inline TYPE zeo_f##BITS##_binary(unsigned op, TYPE a, TYPE b) { \
    TYPE x = a, y = b, result; \
    switch (op) { case 0: result = x + y; break; case 1: result = x - y; break; \
                  case 2: result = x * y; break; default: result = x / y; break; } \
    return result; \
} \
static inline bool zeo_f##BITS##_compare(unsigned op, TYPE a, TYPE b) { \
    TYPE x = a, y = b; \
    switch (op) { case 0: return x == y; case 1: return x != y; case 2: return x < y; \
                  case 3: return x <= y; case 4: return x > y; default: return x >= y; } \
}
ZEO_FLOAT_STRICT(32, float, uint32_t, UINT32_C(2147483648))
ZEO_FLOAT_STRICT(64, double, uint64_t, UINT64_C(9223372036854775808))
#undef ZEO_FLOAT_STRICT
#ifdef _MSC_VER
#pragma float_control(pop)
#endif
#endif
