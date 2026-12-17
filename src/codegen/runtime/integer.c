#ifndef ZEO_NATIVE_BASE
#define ZEO_NATIVE_BASE
#if !(defined(__wasm__) && !defined(__wasi__))
#include <stdio.h>
#include <stdlib.h>
#endif

#if defined(__GNUC__) || defined(__clang__)
#define ZEO_MAYBE_UNUSED __attribute__((unused))
#else
#define ZEO_MAYBE_UNUSED
#endif

#if defined(_MSC_VER) && !defined(__clang__)
#define ZEO_ALWAYS_INLINE static __forceinline
#elif defined(__GNUC__) || defined(__clang__)
#define ZEO_ALWAYS_INLINE static inline __attribute__((always_inline, unused))
#else
#define ZEO_ALWAYS_INLINE static inline
#endif

typedef struct { uint64_t bits; int error; } zeo_number;

ZEO_MAYBE_UNUSED static void zeo_runtime_panic(const char *message, const char *file, int line) {
#if defined(__wasm__) && !defined(__wasi__)
    (void)message;
    (void)file;
    (void)line;
    __builtin_trap();
#else
#if defined(ZEO_REPORT_PANIC_LOCATION) && !defined(__wasm__)
    if (file != NULL) {
        fprintf(stderr, "%s  at %s:%d\n", message, file, line);
    } else {
        fputs(message, stderr);
    }
#else
    (void)file;
    (void)line;
    fputs(message, stderr);
#endif
    fflush(stderr);
    _Exit(101);
#endif
}

ZEO_ALWAYS_INLINE uint64_t zeo_mask(unsigned width) {
    return width == 64 ? UINT64_MAX : (UINT64_C(1) << width) - UINT64_C(1);
}

ZEO_ALWAYS_INLINE int64_t zeo_decode_signed(uint64_t a, unsigned width) {
    uint64_t mask = zeo_mask(width);
    uint64_t maximum = (UINT64_C(1) << (width - 1)) - 1;
    if (a <= maximum) return (int64_t)a;
    return -INT64_C(1) - (int64_t)(mask - a);
}

#if defined(__wasm64__) && !defined(__wasi__)
__attribute__((weak))
__int128 __multi3(__int128 a, __int128 b) {
    uint64_t a_lo = (uint64_t)a;
    uint64_t a_hi = (uint64_t)((unsigned __int128)a >> 64);
    uint64_t b_lo = (uint64_t)b;
    uint64_t b_hi = (uint64_t)((unsigned __int128)b >> 64);
    uint64_t a0 = a_lo & 0xFFFFFFFFULL, a1 = a_lo >> 32;
    uint64_t b0 = b_lo & 0xFFFFFFFFULL, b1 = b_lo >> 32;
    uint64_t p00 = a0 * b0, p01 = a0 * b1, p10 = a1 * b0, p11 = a1 * b1;
    uint64_t mid = (p00 >> 32) + (p01 & 0xFFFFFFFFULL) + (p10 & 0xFFFFFFFFULL);
    uint64_t lo = (p00 & 0xFFFFFFFFULL) | (mid << 32);
    uint64_t hi = p11 + (p01 >> 32) + (p10 >> 32) + (mid >> 32) + a_lo * b_hi + a_hi * b_lo;
    return (__int128)(((unsigned __int128)hi << 64) | lo);
}
#endif

/* Errors: 1 overflow, 2 division by zero, 3 invalid shift count. */
#endif

ZEO_ALWAYS_INLINE zeo_number ZEO_CALCULATE(unsigned op, uint64_t a, uint64_t b,
                                    unsigned width, bool is_signed) {
    uint64_t mask = zeo_mask(width);
    uint64_t sign = UINT64_C(1) << (width - 1);
    uint64_t maximum = is_signed ? sign - 1 : mask;
    uint64_t result = 0;
    bool negative_a, negative_b;
    uint64_t magnitude_a, magnitude_b;
    int error = 0;
    a &= mask;
    /* Preserve the count's own type/range until count validation. */
    if (op == 5 || op == 6) {
        if (ZEO_CHECK(b >= width)) { zeo_number bad = {0, 3}; return bad; }
    } else {
        b &= mask;
    }
    negative_a = is_signed && (a & sign) != 0;
    negative_b = is_signed && (b & sign) != 0;
    magnitude_a = negative_a ? (UINT64_C(0) - a) & mask : a;
    magnitude_b = negative_b ? (UINT64_C(0) - b) & mask : b;
    switch (op) {
        case 0:
            result = (a + b) & mask;
            error = ZEO_CHECK(is_signed ? (negative_a == negative_b && ((result & sign) != 0) != negative_a) : a > mask - b);
            break;
        case 1:
            result = (a - b) & mask;
            error = ZEO_CHECK(is_signed ? (negative_a != negative_b && ((result & sign) != 0) != negative_a) : a < b);
            break;
        case 2: {
            bool negative = negative_a != negative_b;
            uint64_t limit = negative ? sign : maximum;
            uint64_t product = magnitude_a * magnitude_b;
            (void)limit;
            result = (negative ? UINT64_C(0) - product : product) & mask;
            error = ZEO_CHECK(magnitude_b != 0 && magnitude_a > limit / magnitude_b);
            break;
        }
        case 3:
        case 4:
            if (ZEO_CHECK(b == 0)) { error = 2; break; }
            if (op == 3) {
                uint64_t quotient = magnitude_a / magnitude_b;
                result = ((negative_a != negative_b) ? UINT64_C(0) - quotient : quotient) & mask;
                error = ZEO_CHECK(is_signed && a == sign && b == mask);
            } else {
                uint64_t remainder = magnitude_a % magnitude_b;
                result = (negative_a ? UINT64_C(0) - remainder : remainder) & mask;
            }
            break;
        case 5:
            result = (a << b) & mask;
            error = ZEO_CHECK(magnitude_a > ((negative_a ? sign : maximum) >> b));
            break;
        case 6:
            result = a >> b;
            if (negative_a && b != 0) result |= mask ^ (mask >> b);
            break;
        case 7: result = a & b; break;
        case 8: result = a | b; break;
        case 9: result = a ^ b; break;
        case 10:
            result = (UINT64_C(0) - a) & mask;
            error = ZEO_CHECK(is_signed ? a == sign : a != 0);
            break;
        case 11: result = (~a) & mask; break;
    }
    { zeo_number value = {result, error}; return value; }
}

#if ZEO_CHECKED
ZEO_ALWAYS_INLINE zeo_number zeo_number_mode(unsigned op, uint64_t a, uint64_t b,
                                      unsigned width, bool is_signed, unsigned mode) {
    if (mode == 1 && op <= 2) {
        uint64_t bits = op == 0 ? a + b : op == 1 ? a - b : a * b;
        zeo_number value = {bits & zeo_mask(width), 0};
        return value;
    }
    zeo_number value = zeo_calculate(op, a, b, width, is_signed);
    if (mode != 0 && value.error == 1) {
        if (mode == 2) {
            uint64_t mask = zeo_mask(width);
            uint64_t sign = UINT64_C(1) << (width - 1);
            bool negative = (a & sign) != 0;
            if (op == 2) negative = negative != ((b & sign) != 0);
            if (op == 10 || op == 3) negative = false;
            value.bits = is_signed ? (negative ? sign : sign - 1) :
                                    ((op == 1 || op == 10) ? 0 : mask);
        }
        value.error = 0;
    }
    return value;
}

ZEO_ALWAYS_INLINE uint64_t zeo_require_number(zeo_number value, const char *file, int line) {
    if (value.error != 0) {
        zeo_runtime_panic(value.error == 1 ? "Zeo panic: integer overflow\n" :
                          value.error == 2 ? "Zeo panic: division by zero\n" :
                                             "Zeo panic: invalid shift count\n", file, line);
    }
    return value.bits;
}
#endif
