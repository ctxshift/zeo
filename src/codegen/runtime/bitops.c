#if defined(_MSC_VER) && !defined(__clang__)
#include <intrin.h>
#endif

static inline uint32_t zeo_leading_zeros(uint64_t x, unsigned width) {
    if (!x) return width;
#if defined(__GNUC__) || defined(__clang__)
    return (uint32_t)__builtin_clzll(x) - (64 - width);
#elif defined(_MSC_VER)
    unsigned long bit;
    if (x >> 32) { _BitScanReverse(&bit, (unsigned long)(x >> 32)); return width - 33 - bit; }
    _BitScanReverse(&bit, (unsigned long)x);
    return width - 1 - bit;
#else
    unsigned n = width;
    while (x) { --n; x >>= 1; }
    return n;
#endif
}
static inline uint32_t zeo_trailing_zeros(uint64_t x, unsigned width) {
    if (!x) return width;
#if defined(__GNUC__) || defined(__clang__)
    return (uint32_t)__builtin_ctzll(x);
#elif defined(_MSC_VER)
    unsigned long bit;
    if (_BitScanForward(&bit, (unsigned long)x)) return bit;
    _BitScanForward(&bit, (unsigned long)(x >> 32));
    return 32 + bit;
#else
    unsigned n = 0;
    while (!(x & 1)) { ++n; x >>= 1; }
    return n;
#endif
}
static inline uint32_t zeo_count_ones(uint64_t x, unsigned width) {
    (void)width;
#if defined(__GNUC__) || defined(__clang__)
    return (uint32_t)__builtin_popcountll(x);
#else
    unsigned n = 0;
    while (x) { ++n; x &= x - 1; }
    return n;
#endif
}
static inline uint64_t zeo_byte_swap(uint64_t x, unsigned width) {
#if defined(__GNUC__) || defined(__clang__)
    return __builtin_bswap64(x) >> (64 - width);
#elif defined(_MSC_VER)
    return _byteswap_uint64(x) >> (64 - width);
#else
    uint64_t result = 0;
    for (unsigned i = 0; i < width; i += 8) { result = (result << 8) | (x & 255); x >>= 8; }
    return result;
#endif
}
static inline uint64_t zeo_rotate_left(uint64_t x, uint32_t shift, unsigned width) {
    unsigned n = shift % width;
    return ((x << n) | (x >> ((width - n) % width))) & (UINT64_MAX >> (64 - width));
}
static inline uint64_t zeo_rotate_right(uint64_t x, uint32_t shift, unsigned width) {
    return zeo_rotate_left(x, width - shift % width, width);
}
