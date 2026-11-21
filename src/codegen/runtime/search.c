/* These helpers return the slice length on a miss. Substring search uses
 * UINTPTR_MAX instead, since the empty needle can match an empty slice. */
#if defined(__AVX2__) || defined(__SSE2__) || defined(_M_X64) || (defined(__aarch64__) && defined(__ARM_NEON)) || defined(__wasm_simd128__)
#if defined(__AVX2__)
typedef __m256i zeo_search_vector;
#define ZEO_SPLAT(x) _mm256_set1_epi8((char)(x))
#define ZEO_LOAD(x) _mm256_loadu_si256((const zeo_search_vector *)(x))
#define ZEO_EQ _mm256_cmpeq_epi8
#define ZEO_AND _mm256_and_si256
#define ZEO_OR _mm256_or_si256
#define ZEO_ANY _mm256_movemask_epi8
#elif defined(__SSE2__) || defined(_M_X64)
typedef __m128i zeo_search_vector;
#define ZEO_SPLAT(x) _mm_set1_epi8((char)(x))
#define ZEO_LOAD(x) _mm_loadu_si128((const zeo_search_vector *)(x))
#define ZEO_EQ _mm_cmpeq_epi8
#define ZEO_AND _mm_and_si128
#define ZEO_OR _mm_or_si128
#define ZEO_ANY _mm_movemask_epi8
#elif defined(__aarch64__) && defined(__ARM_NEON)
typedef uint8x16_t zeo_search_vector;
#define ZEO_SPLAT vdupq_n_u8
#define ZEO_LOAD vld1q_u8
#define ZEO_EQ vceqq_u8
#define ZEO_AND vandq_u8
#define ZEO_OR vorrq_u8
#define ZEO_ANY vmaxvq_u8
#else
typedef v128_t zeo_search_vector;
#define ZEO_SPLAT wasm_i8x16_splat
#define ZEO_LOAD wasm_v128_load
#define ZEO_EQ wasm_i8x16_eq
#define ZEO_AND wasm_v128_and
#define ZEO_OR wasm_v128_or
#define ZEO_ANY wasm_i8x16_bitmask
#endif
#endif

static inline uintptr_t zeo_find_any(zeo_slice input, const uint8_t *keys, unsigned count) {
    uintptr_t i = 0;
#ifdef ZEO_LOAD
    if (input.length >= 32) {
        zeo_search_vector patterns[4];
        for (unsigned j = 0; j < count; ++j) patterns[j] = ZEO_SPLAT(keys[j]);
        while (input.length - i >= sizeof(zeo_search_vector)) {
            zeo_search_vector bytes = ZEO_LOAD(input.data + i);
            zeo_search_vector found = ZEO_EQ(bytes, patterns[0]);
            for (unsigned j = 1; j < count; ++j) found = ZEO_OR(found, ZEO_EQ(bytes, patterns[j]));
            if (ZEO_ANY(found)) break;
            i += sizeof(zeo_search_vector);
        }
    }
#endif
    const uintptr_t ones = UINTPTR_MAX / 255;
    while (input.length - i >= sizeof(uintptr_t)) {
        uintptr_t bytes, found = 0;
        memcpy(&bytes, input.data + i, sizeof(bytes));
        for (unsigned j = 0; j < count; ++j) {
            uintptr_t x = bytes ^ (ones * keys[j]);
            found |= (x - ones) & ~x;
        }
        if (found & (ones * 128)) break;
        i += sizeof(bytes);
    }
    for (; i < input.length; ++i) {
        for (unsigned j = 0; j < count; ++j) if (input.data[i] == keys[j]) return i;
    }
    return input.length;
}

/* Two-Way critical factorization. split is one past the maximal suffix
 * index, allowing the initial sentinel to be represented as zero. */
static inline uintptr_t zeo_max_suffix(zeo_slice needle, bool reverse, uintptr_t *period) {
    uintptr_t split = 0, candidate = 0, offset = 1, p = 1;
    while (offset < needle.length - candidate) {
        uint8_t a = needle.data[candidate + offset], b = needle.data[split + (offset - 1)];
        if (a == b) {
            if (offset == p) { candidate += p; offset = 1; }
            else ++offset;
        } else if (reverse ? a > b : a < b) {
            candidate += offset;
            offset = 1;
            p = candidate - split + 1;
        } else {
            split = ++candidate;
            offset = p = 1;
        }
    }
    *period = p;
    return split;
}

/* Each vector lane is a candidate start. Test both endpoints before
 * comparing the at most 30 interior bytes. */
static inline uintptr_t zeo_find_short(zeo_slice hay, zeo_slice needle) {
    uintptr_t n = needle.length, candidates = hay.length - n + 1, pos = 0;
    uint8_t first = needle.data[0], last = needle.data[n - 1];
#ifdef ZEO_LOAD
    zeo_search_vector a = ZEO_SPLAT(first), b = ZEO_SPLAT(last);
    while (candidates - pos >= sizeof(zeo_search_vector)) {
        zeo_search_vector left = ZEO_LOAD(hay.data + pos);
        zeo_search_vector right = ZEO_LOAD(hay.data + pos + (n - 1));
        if (ZEO_ANY(ZEO_AND(ZEO_EQ(left, a), ZEO_EQ(right, b)))) {
            for (uintptr_t j = 0; j < sizeof(zeo_search_vector); ++j) {
                const uint8_t *p = hay.data + pos + j;
                if (p[0] == first && p[n - 1] == last && !zeo_compare_bytes(p + 1, needle.data + 1, n - 2)) return pos + j;
            }
        }
        pos += sizeof(zeo_search_vector);
    }
#endif
    const uintptr_t ones = UINTPTR_MAX / 255;
    while (candidates - pos >= sizeof(uintptr_t)) {
        uintptr_t left, right;
        memcpy(&left, hay.data + pos, sizeof(left));
        memcpy(&right, hay.data + pos + (n - 1), sizeof(right));
        left ^= ones * first;
        right ^= ones * last;
        if (((left - ones) & ~left & (right - ones) & ~right) & (ones * 128)) {
            for (uintptr_t j = 0; j < sizeof(uintptr_t); ++j) {
                if (!zeo_compare_bytes(hay.data + pos + j, needle.data, n)) return pos + j;
            }
        }
        pos += sizeof(uintptr_t);
    }
    while (pos < candidates) {
        if (hay.data[pos] == first && hay.data[pos + n - 1] == last &&
            !zeo_compare_bytes(hay.data + pos + 1, needle.data + 1, n - 2)) return pos;
        ++pos;
    }
    return UINTPTR_MAX;
}

static inline uintptr_t zeo_index_of(zeo_slice hay, zeo_slice needle) {
    uintptr_t n = needle.length;
    if (!n) return 0;
    if (n > hay.length) return UINTPTR_MAX;
    uintptr_t last = hay.length - n, pos = 0;
    if (n == 1) {
        uintptr_t at = zeo_find_any(hay, needle.data, 1);
        return at == hay.length ? UINTPTR_MAX : at;
    }
    if (n <= 32) return zeo_find_short(hay, needle);

    uintptr_t period, other_period;
    uintptr_t split = zeo_max_suffix(needle, false, &period);
    uintptr_t other = zeo_max_suffix(needle, true, &other_period);
    if (other > split) { split = other; period = other_period; }

    uintptr_t retained = 0;
    if (period <= n - split && zeo_compare_bytes(needle.data, needle.data + period, split) == 0) {
        retained = n - period;
    } else {
        uintptr_t right = n - split;
        period = (split - 1 > right ? split - 1 : right) + 1;
    }
    uintptr_t known = 0;
    while (pos <= last) {
        uintptr_t k = split > known ? split : known;
        while (k < n && needle.data[k] == hay.data[pos + k]) ++k;
        if (k < n) {
            pos += k - split + 1;
            known = 0;
        } else {
            k = split;
            while (k > known && needle.data[k - 1] == hay.data[pos + k - 1]) --k;
            if (k <= known) return pos;
            pos += period;
            known = retained;
        }
    }
    return UINTPTR_MAX;
}

#undef ZEO_SPLAT
#undef ZEO_LOAD
#undef ZEO_EQ
#undef ZEO_OR
#undef ZEO_ANY
#undef ZEO_AND
