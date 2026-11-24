#define ZEO_HAS_FLOAT_ENV 1
#if (defined(__wasm__) && !defined(__wasi__)) || (defined(__wasm32__) && defined(__wasi__))
static inline void zeo_float_environment(void) {
    /* WebAssembly defines nearest/even arithmetic and gradual underflow;
       there is no mutable host floating-point control register to reset. */
}
#elif defined(__x86_64__) || defined(_M_X64)
#include <stdio.h>
#include <stdlib.h>
#include <fenv.h>
#include <xmmintrin.h>
#ifdef _MSC_VER
#pragma float_control(precise, on, push)
#pragma fenv_access(on)
#endif
static inline void zeo_float_environment(void) {
    if (fesetenv(FE_DFL_ENV) != 0 || fesetround(FE_TONEAREST) != 0) {
        fputs("Zeo panic: strict floating-point environment unavailable\n", stderr);
        fflush(stderr);
        _Exit(101);
    }
    /* Mask exceptions, use nearest/even, and clear FTZ and DAZ. */
    _mm_setcsr(0x1f80);
}
#ifdef _MSC_VER
#pragma float_control(pop)
#endif
#else
#error "strict floating-point support requires a validated x86-64 or wasm target"
#endif
