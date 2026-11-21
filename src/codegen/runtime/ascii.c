#if defined(__AVX2__)
#include <immintrin.h>
#elif defined(__SSE2__) || defined(_M_X64)
#include <emmintrin.h>
#elif defined(__aarch64__) && defined(__ARM_NEON)
#include <arm_neon.h>
#elif defined(__wasm_simd128__)
#include <wasm_simd128.h>
#endif

static inline uintptr_t zeo_ascii_prefix_len(zeo_slice input) {
    uintptr_t i = 0;
#if defined(__AVX2__)
    while (input.length - i >= 32 &&
        !_mm256_movemask_epi8(_mm256_loadu_si256((const __m256i *)(input.data + i)))) i += 32;
#elif defined(__SSE2__) || defined(_M_X64)
    while (input.length - i >= 16 &&
        !_mm_movemask_epi8(_mm_loadu_si128((const __m128i *)(input.data + i)))) i += 16;
#elif defined(__aarch64__) && defined(__ARM_NEON)
    while (input.length - i >= 16 && vmaxvq_u8(vld1q_u8(input.data + i)) < 128) i += 16;
#elif defined(__wasm_simd128__)
    while (input.length - i >= 16 && !wasm_i8x16_bitmask(wasm_v128_load(input.data + i))) i += 16;
#endif
    while (input.length - i >= sizeof(uintptr_t)) {
        uintptr_t word;
        memcpy(&word, input.data + i, sizeof(word));
        if (word & ((UINTPTR_MAX / 255) * 128)) break;
        i += sizeof(word);
    }
    while (i < input.length && input.data[i] < 128) ++i;
    return i;
}
