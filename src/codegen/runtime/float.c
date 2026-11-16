
#include <float.h>
#if defined(__wasm__) && !defined(__wasi__)
#define ZEO_WASI_FLOAT 1
#define fmaf __builtin_fmaf
#define fma __builtin_fma
#elif defined(__wasm32__) && defined(__wasi__)
#include <string.h>
#include <math.h>
#define ZEO_WASI_FLOAT 1
#elif defined(__x86_64__) || defined(_M_X64)
#include <string.h>
#include <math.h>
#define ZEO_WASI_FLOAT 0
#include <fenv.h>
#include <xmmintrin.h>
#else
#error "strict floating-point support requires a validated x86-64 or wasm target"
#endif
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

static void zeo_float_environment(void) {
#if ZEO_WASI_FLOAT
    /* WebAssembly defines nearest/even arithmetic and gradual underflow;
       there is no mutable host floating-point control register to reset. */
#else
    if (fesetenv(FE_DFL_ENV) != 0 || fesetround(FE_TONEAREST) != 0) {
        fputs("Zeo panic: strict floating-point environment unavailable\n", stderr);
        fflush(stderr);
        _Exit(101);
    }
    /* Mask exceptions, use nearest/even, and clear FTZ and DAZ. */
    _mm_setcsr(0x1f80);
#endif
}

#define ZEO_FLOAT(BITS, TYPE, UINT, SIGN, EXPONENT, FRACTION, FMA) \
typedef struct { UINT bits; int error; } zeo_f##BITS##_number; \
static UINT zeo_f##BITS##_bits(TYPE value) { UINT bits; memcpy(&bits, &value, sizeof(bits)); return bits; } \
static TYPE zeo_f##BITS##_literal(UINT bits) { TYPE value; memcpy(&value, &bits, sizeof(value)); return value; } \
static TYPE zeo_f##BITS##_neg(TYPE value) { UINT bits; memcpy(&bits, &value, sizeof(bits)); return zeo_f##BITS##_literal(bits ^ SIGN); } \
static bool zeo_f##BITS##_classify(unsigned op, TYPE value) { \
    UINT bits; memcpy(&bits, &value, sizeof(bits)); \
    if (op == 0) return (bits & EXPONENT) == EXPONENT && (bits & FRACTION) != 0; \
    if (op == 1) return (bits & EXPONENT) == EXPONENT && (bits & FRACTION) == 0; \
    return (bits & SIGN) != 0; \
} \
static TYPE zeo_f##BITS##_fma(TYPE a, TYPE b, TYPE c) { \
    TYPE x = a, y = b, z = c, result = FMA(x, y, z); return result; \
} \
static TYPE zeo_f##BITS##_binary(unsigned op, TYPE a, TYPE b) { \
    TYPE x = a, y = b, result; \
    switch (op) { case 0: result = x + y; break; case 1: result = x - y; break; \
                  case 2: result = x * y; break; default: result = x / y; break; } \
    return result; \
} \
static bool zeo_f##BITS##_compare(unsigned op, TYPE a, TYPE b) { \
    TYPE x = a, y = b; \
    switch (op) { case 0: return x == y; case 1: return x != y; case 2: return x < y; \
                  case 3: return x <= y; case 4: return x > y; default: return x >= y; } \
}
ZEO_FLOAT(32, float, uint32_t, UINT32_C(2147483648), UINT32_C(2139095040), UINT32_C(8388607), fmaf)
ZEO_FLOAT(64, double, uint64_t, UINT64_C(9223372036854775808), UINT64_C(9218868437227405312), UINT64_C(4503599627370495), fma)
#undef ZEO_FLOAT
#ifdef _MSC_VER
#pragma float_control(pop)
#endif
