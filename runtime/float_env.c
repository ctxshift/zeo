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
#elif (defined(_M_ARM64) && !defined(_M_ARM64EC)) || \
      (defined(__aarch64__) && ((defined(__linux__) && (defined(__GNUC__) || defined(__clang__))) || \
                              (defined(__ENVIRONMENT_MAC_OS_X_VERSION_MIN_REQUIRED__) && defined(__clang__))))
/* Keep the reset out of line so the compiler schedules it as a call. AArch64
   Clang can move register-only FP arithmetic across inline asm memory clobbers.
   Use ACLE on Apple so dependency validation can rule out assembler file reads. */
#if defined(__APPLE__) && defined(__clang__)
#include <arm_acle.h>
#endif
#if defined(_M_ARM64)
#include <arm64intr.h>
#include <intrin.h>
static __declspec(noinline) void zeo_float_environment(void) {
#else
static __attribute__((noinline)) void zeo_float_environment(void) {
#endif
    const uint64_t rounding_mode = UINT64_C(3) << 22;
    const uint64_t flush_to_zero = UINT64_C(1) << 24;
    const uint64_t exception_traps = (UINT64_C(1) << 15) | (UINT64_C(0x1f) << 8);
    const uint64_t alternate_handling = UINT64_C(3); /* FEAT_AFP: AH and FIZ */
#if defined(_M_ARM64)
    uint64_t fpcr = (uint64_t)_ReadStatusReg(ARM64_FPCR);
#elif defined(__APPLE__) && defined(__clang__)
    uint64_t fpcr = __arm_rsr64("fpcr");
#else
    uint64_t fpcr;
    __asm__ __volatile__("mrs %0, fpcr" : "=r" (fpcr));
#endif
    /* Select nearest/even and gradual underflow, and mask traps. Preserve
       controls unrelated to Zeo's binary32 and binary64 arithmetic. */
    fpcr &= ~(rounding_mode | flush_to_zero | exception_traps | alternate_handling);
#if defined(_M_ARM64)
    _WriteStatusReg(ARM64_FPCR, (__int64)fpcr);
    _WriteStatusReg(ARM64_FPSR, 0);
    __isb(_ARM64_BARRIER_SY);
#elif defined(__APPLE__) && defined(__clang__)
    __arm_wsr64("fpcr", fpcr);
    __arm_wsr64("fpsr", 0);
    __isb(15);
#else
    __asm__ __volatile__("msr fpcr, %0\n\tmsr fpsr, xzr\n\tisb" : : "r" (fpcr) : "memory");
#endif
}
#else
#error "strict floating-point support requires a validated target (x86-64, Arm64 Linux/macOS/Windows, or wasm)"
#endif
