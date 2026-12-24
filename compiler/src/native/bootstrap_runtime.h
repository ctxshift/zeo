#ifndef ZDEV_BOOTSTRAP_RUNTIME_H
#define ZDEV_BOOTSTRAP_RUNTIME_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <limits.h>
#if !(defined(__wasm__) && !defined(__wasi__))
#include <string.h>
#endif

#if defined(ZDEV_FLOAT)
#if ZDEV_FLOAT_FAST
#define ZEO_FLOAT_FAST 1
#else
#define ZEO_HAS_FLOAT_ENV 1
#include "float_env.c"
#endif
#include "float.c"
#endif

/* Explicit numeric operations still test for overflow in unchecked builds. */
#define ZEO_CHECKED 1
#define ZEO_CHECK(condition) (condition)
#define ZEO_CALCULATE zeo_calculate
#define ZEO_WIDE_CALCULATE zeo_wide_calculate
#include "integer.c"
#include "wide_integer.c"
#include "conversion.c"
#undef ZEO_WIDE_CALCULATE
#undef ZEO_CALCULATE
#undef ZEO_CHECK
#undef ZEO_CHECKED

/* Only implicit operations use the unchecked arithmetic implementations. */
#if ZDEV_CHECKS
#define zdev_calculate zeo_calculate
#define zdev_wide_calculate zeo_wide_calculate
#else
#define ZEO_CHECKED 0
#define ZEO_CHECK(condition) 0
#define ZEO_CALCULATE zdev_calculate
#define ZEO_WIDE_CALCULATE zdev_wide_calculate
#include "integer.c"
#include "wide_integer.c"
#undef ZEO_WIDE_CALCULATE
#undef ZEO_CALCULATE
#undef ZEO_CHECK
#undef ZEO_CHECKED
#endif

#if defined(_MSC_VER) && defined(_M_ARM64EC)
#include <intrin.h>
#endif
#include "byte_vectors.h"
#if (defined(_M_X64) || defined(__SSE2__)) && !defined(_M_ARM64EC) && !defined(__arm64ec__)
#include <emmintrin.h>
#endif
#include "memory.c"
#include "search.c"
#include "heap.c"
#include "text.c"
#include "text_heap.c"
#include "map.c"
#include "buffer.c"
#include "release.c"
#include "ascii.c"
#include "utf8.c"

typedef struct { uint32_t tag; union { unsigned char empty; } payload; } zdev_error;
typedef struct { uint8_t *data; uintptr_t capacity, length; bool heap; } zdev_vector;

#include "zdev_map.h"

static inline bool zeo_capacity_fits(uintptr_t capacity, uintptr_t offset, uintptr_t length) {
    return offset <= capacity && length <= capacity - offset;
}

static inline void zdev_require(bool condition, const char *reason, const char *file, int line) {
    if (!condition) {
#if defined(__wasm__) && !defined(__wasi__)
        zeo_runtime_panic(reason, file, line);
#else
        char message[128];
        snprintf(message, sizeof message, "Zeo panic: %s\n", reason);
        zeo_runtime_panic(message, file, line);
#endif
    }
}

#if ZDEV_CHECKS
static inline void zdev_number_check(int error, const char *file, int line) {
    zeo_require_number((zeo_number){0, error}, file, line);
}

static inline void zdev_bound(uint64_t index, uintptr_t length, const char *reason,
                              const char *file, int line) {
    zdev_require(index < length, reason, file, line);
}

static inline void zdev_bound_wide(zeo_wide index, uintptr_t length, const char *reason,
                                   const char *file, int line) {
    zdev_require(index.hi == 0 && index.lo < length, reason, file, line);
}

#define zeo_bounds_failure(file, line) zeo_runtime_panic("Zeo panic: array index out of bounds\n", file, line)
#else
#define zdev_number_check(error, file, line) ((void)0)
#define zdev_bound(index, length, reason, file, line) ((void)0)
#define zdev_bound_wide(index, length, reason, file, line) ((void)0)
#define zeo_bounds_failure(file, line) ((void)0)
#endif

static inline void zdev_unreachable(void) {
    zeo_runtime_panic("Zeo panic: unreachable match\n", NULL, 0);
}

static inline bool zdev_ascii(zeo_slice text) {
    for (uintptr_t i = 0; i < text.length; ++i) {
        if (text.data[i] >= 0x80) return false;
    }
    return true;
}

static inline bool zdev_decimal(zeo_slice text, uintptr_t start, uint64_t limit, uint64_t *out) {
    if (start >= text.length) return false;
    uint64_t value = 0;
    for (uintptr_t i = start; i < text.length; ++i) {
        unsigned digit = (unsigned)text.data[i] - '0';
        if (digit > 9 || value > (limit - digit) / 10) return false;
        value = value * 10 + digit;
    }
    *out = value;
    return true;
}

static inline bool zdev_parse_u64(zeo_slice text, uint64_t *out) {
    return zdev_decimal(text, 0, UINT64_MAX, out);
}

static inline bool zdev_parse_i64(zeo_slice text, int64_t *out) {
    bool negative = text.length && text.data[0] == '-';
    uint64_t magnitude;
    if (!zdev_decimal(text, negative, (uint64_t)INT64_MAX + negative, &magnitude)) return false;
    *out = magnitude > INT64_MAX ? INT64_MIN : negative ? -(int64_t)magnitude : (int64_t)magnitude;
    return true;
}

static inline bool zdev_find(zeo_slice text, zeo_slice needle, uintptr_t *offset) {
    if (needle.length > text.length) return false;
    if (needle.length == 0) {
        *offset = 0;
        return true;
    }
    for (uintptr_t i = 0; i <= text.length - needle.length; ++i) {
        if (zeo_compare_bytes(text.data + i, needle.data, needle.length) == 0) {
            *offset = i;
            return true;
        }
    }
    return false;
}

static inline bool zdev_prefix(zeo_slice value, zeo_slice prefix) {
    return prefix.length <= value.length && zeo_compare_bytes(value.data, prefix.data, prefix.length) == 0;
}

static inline bool zdev_suffix(zeo_slice value, zeo_slice suffix) {
    return suffix.length == 0 || (suffix.length <= value.length &&
        zeo_compare_bytes(value.data + (value.length - suffix.length), suffix.data, suffix.length) == 0);
}

static inline bool zdev_vector_init(zdev_vector *out, uintptr_t capacity, size_t item_size) {
    if (capacity > SIZE_MAX / item_size) return false;
    uint8_t *data = calloc(capacity ? capacity : 1, item_size);
    if (!data) return false;
    *out = (zdev_vector){data, capacity, 0, true};
    return true;
}

static inline bool zdev_vector_grow(zdev_vector *vector, uintptr_t capacity, size_t item_size) {
    if (capacity <= vector->capacity) return true;
    if (!vector->heap || capacity > SIZE_MAX / item_size) return false;
    uint8_t *next = realloc(vector->data, capacity * item_size);
    if (!next) return false;
    vector->data = next;
    vector->capacity = capacity;
    return true;
}

static inline bool zdev_vector_push(zdev_vector *vector, const void *item, size_t item_size) {
    if (vector->length == vector->capacity) return false;
    memcpy(vector->data + vector->length * item_size, item, item_size);
    ++vector->length;
    return true;
}

static inline bool zdev_vector_pop(zdev_vector *vector, void *item, size_t item_size) {
    if (vector->length == 0) return false;
    --vector->length;
    memcpy(item, vector->data + vector->length * item_size, item_size);
    return true;
}

#endif
